//! Smart cleaner: temporary files, update leftovers, crash dumps, caches.
//! Only files older than a safe age are removed, files in use are skipped,
//! and browser caches are touched only after the user agrees (never cookies, passwords or history).

use crate::app::Shared;
use crate::sys::shell;
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes, Job};
use egui::{RichText, Ui};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Special {
    None,
    RecycleBin,
    InfoOnly,
}

#[derive(Clone)]
pub struct Cat {
    pub id: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    paths: Vec<String>,
    min_age_h: u64,
    pub needs_admin: bool,
    pub browser: bool,
    pub default_on: bool,
    special: Special,
}

fn cats() -> Vec<Cat> {
    let c = |id, name, desc, paths: &[&str], age, admin, def| Cat {
        id,
        name,
        desc,
        paths: paths.iter().map(|s| s.to_string()).collect(),
        min_age_h: age,
        needs_admin: admin,
        browser: false,
        default_on: def,
        special: Special::None,
    };
    let mut v = vec![
        c("user-temp", "Your temporary files", "Files programs leave in your Temp folder. Only files older than one day.", &["%TEMP%"], 24, false, true),
        c("win-temp", "Windows temporary files", "Windows' own Temp folder. Only files older than one day.", &["%SystemRoot%\\Temp"], 24, true, true),
        c("wu", "Windows Update downloads", "Update files that are already installed. Windows downloads them again if it ever needs them.", &["%SystemRoot%\\SoftwareDistribution\\Download"], 72, true, true),
        c("do", "Delivery Optimization cache", "Update pieces kept to share with other PCs.", &["%SystemRoot%\\ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache"], 24, true, true),
        c("wer", "Error reports", "Reports saved after programs crashed.", &["%ProgramData%\\Microsoft\\Windows\\WER\\ReportArchive", "%ProgramData%\\Microsoft\\Windows\\WER\\ReportQueue", "%LOCALAPPDATA%\\Microsoft\\Windows\\WER"], 0, false, true),
        c("dumps", "Crash dumps", "Memory copies saved when a program or Windows crashed. Only useful to developers.", &["%LOCALAPPDATA%\\CrashDumps", "%SystemRoot%\\Minidump", "%SystemRoot%\\MEMORY.DMP", "%SystemRoot%\\LiveKernelReports"], 0, false, true),
        c("logs", "Old setup logs", "Install and upgrade logs older than two weeks.", &["%SystemRoot%\\Logs\\CBS", "%SystemRoot%\\Panther", "%SystemRoot%\\Logs\\DISM"], 24 * 14, true, false),
        c("shader", "Game shader caches", "DirectX and graphics driver caches. Games rebuild them, so the first start of each game is a little slower.", &["%LOCALAPPDATA%\\D3DSCache", "%LOCALAPPDATA%\\NVIDIA\\DXCache", "%LOCALAPPDATA%\\NVIDIA\\GLCache", "%LOCALAPPDATA%\\AMD\\DxCache", "%LOCALAPPDATA%\\AMD\\DxcCache"], 24 * 7, false, false),
        c("apps", "App caches", "Caches of Discord, Teams, Spotify, Steam's web pages and similar apps. Close those apps first.", &["%APPDATA%\\discord\\Cache", "%APPDATA%\\discord\\Code Cache", "%APPDATA%\\Microsoft\\Teams\\Cache", "%LOCALAPPDATA%\\Spotify\\Data", "%LOCALAPPDATA%\\Steam\\htmlcache\\Cache", "%LOCALAPPDATA%\\Packages\\MSTeams_8wekyb3d8bbwe\\LocalCache\\Microsoft\\MSTeams\\EBWebView\\Default\\Cache"], 24, false, false),
        c("thumbs", "Thumbnail cache", "Small preview pictures Explorer makes again when you open a folder.", &["%LOCALAPPDATA%\\Microsoft\\Windows\\Explorer"], 0, false, false),
    ];
    let mut b = c(
        "browsers",
        "Browser caches",
        "Saved copies of web pages in Chrome, Edge, Brave and Firefox. Only the cache: cookies, passwords, history and tabs are never touched. Close the browsers first.",
        &[
            "%LOCALAPPDATA%\\Google\\Chrome\\User Data\\*\\Cache",
            "%LOCALAPPDATA%\\Google\\Chrome\\User Data\\*\\Code Cache",
            "%LOCALAPPDATA%\\Google\\Chrome\\User Data\\*\\GPUCache",
            "%LOCALAPPDATA%\\Microsoft\\Edge\\User Data\\*\\Cache",
            "%LOCALAPPDATA%\\Microsoft\\Edge\\User Data\\*\\Code Cache",
            "%LOCALAPPDATA%\\Microsoft\\Edge\\User Data\\*\\GPUCache",
            "%LOCALAPPDATA%\\BraveSoftware\\Brave-Browser\\User Data\\*\\Cache",
            "%LOCALAPPDATA%\\BraveSoftware\\Brave-Browser\\User Data\\*\\Code Cache",
            "%LOCALAPPDATA%\\Mozilla\\Firefox\\Profiles\\*\\cache2",
        ],
        0,
        false,
        false,
    );
    b.browser = true;
    v.push(b);
    v.push(Cat { special: Special::RecycleBin, ..c("bin", "Recycle Bin", "Files you deleted earlier. Emptying it cannot be undone.", &[], 0, false, false) });
    v.push(Cat { special: Special::InfoOnly, ..c("old", "Previous Windows installation", "Windows.old keeps the last Windows version for 10 days after an upgrade. Remove it from Settings > System > Storage > Temporary files.", &["%SystemDrive%\\Windows.old"], 0, true, false) });
    v
}

fn expand(p: &str) -> Vec<PathBuf> {
    let full = util::expand_env(p);
    if let Some(star) = full.find("\\*\\") {
        let (base, rest) = (&full[..star], &full[star + 3..]);
        let Ok(rd) = std::fs::read_dir(base) else { return vec![] };
        rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.path().join(rest)).filter(|p| p.exists()).collect()
    } else {
        let pb = PathBuf::from(full);
        if pb.exists() { vec![pb] } else { vec![] }
    }
}

fn is_reparse(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}

/// Files under `root` that are old enough to remove.
fn eligible(root: &Path, min_age: Duration, only_thumbs: bool) -> Vec<(PathBuf, u64)> {
    let now = SystemTime::now();
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    if root.is_file() {
        if let Ok(m) = root.metadata() {
            out.push((root.to_path_buf(), m.len()));
        }
        return out;
    }
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if is_reparse(&m) {
                continue;
            }
            if m.is_dir() {
                if !only_thumbs {
                    stack.push(e.path());
                }
                continue;
            }
            if only_thumbs {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if !(n.starts_with("thumbcache_") || n.starts_with("iconcache_")) {
                    continue;
                }
            }
            let age = m.modified().ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default();
            if age >= min_age {
                out.push((e.path(), m.len()));
            }
        }
    }
    out
}

#[derive(Clone, Default)]
pub struct CatResult {
    pub files: u64,
    pub bytes: u64,
}

fn scan_cat(c: &Cat) -> CatResult {
    match c.special {
        Special::RecycleBin => {
            let (b, n) = shell::recycle_bin_info();
            return CatResult { files: n, bytes: b };
        }
        Special::InfoOnly => {
            let roots: Vec<PathBuf> = c.paths.iter().flat_map(|p| expand(p)).collect();
            let bytes = roots.iter().map(|r| crate::pages::disk::quick_size(r)).sum();
            return CatResult { files: 0, bytes };
        }
        Special::None => {}
    }
    let roots: Vec<PathBuf> = c.paths.iter().flat_map(|p| expand(p)).collect();
    let all: Vec<(PathBuf, u64)> = roots
        .par_iter()
        .flat_map_iter(|r| eligible(r, Duration::from_secs(c.min_age_h * 3600), c.id == "thumbs"))
        .collect();
    CatResult { files: all.len() as u64, bytes: all.iter().map(|x| x.1).sum() }
}

/// Junk total for the speed score (categories that are on by default).
pub fn quick_junk_size() -> u64 {
    cats().iter().filter(|c| c.default_on && c.special == Special::None).map(|c| scan_cat(c).bytes).sum()
}

fn clean_cat(c: &Cat) -> (u64, u64, u64) {
    if c.special == Special::RecycleBin {
        let (b, n) = shell::recycle_bin_info();
        return match shell::empty_recycle_bin() {
            Ok(()) => (n, b, 0),
            Err(_) => (0, 0, n),
        };
    }
    if c.special == Special::InfoOnly {
        return (0, 0, 0);
    }
    let roots: Vec<PathBuf> = c.paths.iter().flat_map(|p| expand(p)).collect();
    let mut removed = 0;
    let mut freed = 0;
    let mut skipped = 0;
    for r in &roots {
        for (f, sz) in eligible(r, Duration::from_secs(c.min_age_h * 3600), c.id == "thumbs") {
            match std::fs::remove_file(&f) {
                Ok(()) => {
                    removed += 1;
                    freed += sz;
                }
                Err(_) => skipped += 1,
            }
        }
        if r.is_dir() {
            remove_empty_dirs(r, true);
        }
    }
    (removed, freed, skipped)
}

fn remove_empty_dirs(d: &Path, is_root: bool) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.is_dir() && !is_reparse(&m) {
                    remove_empty_dirs(&e.path(), false);
                }
            }
        }
    }
    if !is_root {
        let _ = std::fs::remove_dir(d);
    }
}

fn browsers_running() -> Vec<String> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut v: Vec<String> = sys
        .processes()
        .values()
        .filter_map(|p| {
            let n = p.name().to_string_lossy().to_lowercase();
            ["chrome.exe", "msedge.exe", "brave.exe", "firefox.exe"].contains(&n.as_str()).then_some(n)
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

#[derive(Default)]
pub struct CleanerPage {
    cats: Vec<Cat>,
    picked: Vec<bool>,
    results: Vec<Option<CatResult>>,
    scan: Job<Vec<CatResult>>,
    clean: Job<Vec<String>>,
    confirm: bool,
    loaded: bool,
    last_freed: Option<String>,
}

impl CleanerPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if !self.loaded {
            self.loaded = true;
            self.cats = cats();
            self.picked = self.cats.iter().map(|c| c.default_on).collect();
            self.results = vec![None; self.cats.len()];
            let cs = self.cats.clone();
            self.scan.start(&ctx, move |_| cs.par_iter().map(scan_cat).collect());
        }
        if let Some(r) = self.scan.poll(&ctx) {
            self.results = r.into_iter().map(Some).collect();
        }
        if let Some(lines) = self.clean.poll(&ctx) {
            sh.toast(Tone::Good, lines);
            let cs = self.cats.clone();
            self.scan.start(&ctx, move |_| cs.par_iter().map(scan_cat).collect());
        }
        ui::page_header(ui, "Cleaner", "Removes files Windows and your apps make again by themselves. Your documents, photos, passwords and browsing history are never touched.");
        let total: u64 = self
            .cats
            .iter()
            .zip(&self.results)
            .zip(&self.picked)
            .filter(|((c, _), on)| **on && c.special != Special::InfoOnly && (!c.needs_admin || sh.admin) && (!c.browser || sh.settings.browser_consent))
            .filter_map(|((_, r), _)| r.as_ref().map(|r| r.bytes))
            .sum();
        ui.horizontal(|ui| {
            ui::stat(ui, "Selected to clean", &fmt_bytes(total), Some(Tone::Good));
            if let Some(f) = &self.last_freed {
                ui::stat(ui, "Freed last time", f, None);
            }
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let busy = self.scan.running() || self.clean.running();
                    ui.add_enabled_ui(!busy && total > 0, |ui| {
                        if ui::primary(ui, "Clean selected").clicked() {
                            self.confirm = true;
                        }
                    });
                    if ui.add_enabled(!busy, egui::Button::new("Scan again")).clicked() {
                        let cs = self.cats.clone();
                        self.results = vec![None; self.cats.len()];
                        self.scan.start(&ctx, move |_| cs.par_iter().map(scan_cat).collect());
                    }
                    if self.clean.running() {
                        ui::spinner_line(ui, "Cleaning...");
                    } else if self.scan.running() {
                        ui::spinner_line(ui, "Scanning...");
                    }
                });
            });
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            for i in 0..self.cats.len() {
                let c = self.cats[i].clone();
                let locked = (c.needs_admin && !sh.admin) || (c.browser && !sh.settings.browser_consent);
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        if c.special != Special::InfoOnly {
                            ui.add_enabled(!(c.needs_admin && !sh.admin), egui::Checkbox::without_text(&mut self.picked[i]));
                        }
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 170.0);
                            ui.horizontal(|ui| {
                                ui.label(ui::semibold(c.name, 15.0));
                                if c.needs_admin && !sh.admin {
                                    ui::pill(ui, "Needs admin", Tone::Muted);
                                }
                                if c.special == Special::RecycleBin {
                                    ui::pill(ui, "Cannot be undone", Tone::Warn);
                                }
                            });
                            ui.label(RichText::new(c.desc).small().color(p.muted));
                            if c.browser {
                                let mut consent = sh.settings.browser_consent;
                                if ui.checkbox(&mut consent, "I agree to clean browser caches (you may need to wait a little longer the next time pages load)").changed() {
                                    sh.settings.browser_consent = consent;
                                    sh.settings.save();
                                }
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            match &self.results[i] {
                                Some(r) => {
                                    let col = if locked { p.muted } else if r.bytes > 1 << 30 { p.warn } else { p.text };
                                    ui.vertical(|ui| {
                                        ui.label(ui::semibold(fmt_bytes(r.bytes), 16.0).color(col));
                                        if r.files > 0 {
                                            ui::small(ui, format!("{} files", r.files));
                                        }
                                    });
                                }
                                None => {
                                    ui.spinner();
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });

        if self.confirm {
            let mut close = false;
            egui::Modal::new("clean-confirm".into()).show(&ctx, |ui| {
                ui.set_width(440.0);
                ui.label(ui::semibold("Clean these files?", 18.0));
                ui.add_space(4.0);
                ui.label(format!("{} will be deleted for good. These are temporary files that Windows and your apps make again when needed, so nothing you made is lost.", fmt_bytes(total)));
                ui.label("Files that are in use right now are skipped.");
                let running = browsers_running();
                if self.cats.iter().zip(&self.picked).any(|(c, on)| c.browser && *on && sh.settings.browser_consent) && !running.is_empty() {
                    ui::status_line(ui, Tone::Warn, &format!("Close your browser first for a full clean: {}", running.join(", ")));
                }
                if util::dry_run() {
                    ui::status_line(ui, Tone::Info, "Practice mode is on: nothing will be deleted.");
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui::primary(ui, "Clean now").clicked() {
                        let chosen: Vec<Cat> = self
                            .cats
                            .iter()
                            .zip(&self.picked)
                            .filter(|(c, on)| **on && (!c.needs_admin || sh.admin) && (!c.browser || sh.settings.browser_consent))
                            .map(|(c, _)| c.clone())
                            .collect();
                        let practice = util::dry_run();
                        let before_total = total;
                        self.last_freed = None;
                        self.clean.start(&ctx, move |prog| {
                            if practice {
                                return vec![format!("Practice mode: {} would be cleaned. Nothing was deleted.", fmt_bytes(before_total))];
                            }
                            let mut lines = vec![];
                            let (mut fr, mut rm, mut sk) = (0, 0, 0);
                            for c in &chosen {
                                prog.set(format!("Cleaning {}...", c.name));
                                let (r, f, s) = clean_cat(c);
                                rm += r;
                                fr += f;
                                sk += s;
                                if r > 0 {
                                    lines.push(format!("{}: {} freed", c.name, fmt_bytes(f)));
                                }
                            }
                            lines.insert(0, format!("Cleaned {} ({} files). {} files were in use and skipped.", fmt_bytes(fr), rm, sk));
                            lines
                        });
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm = false;
            }
        }
    }
}
