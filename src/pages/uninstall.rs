//! Full uninstaller: runs the program's own uninstaller, then finds what it left behind
//! (folders and registry keys) and removes those too. Folders go to the Recycle Bin and
//! registry keys are backed up to a .reg file first, so both can be brought back.

use crate::app::Shared;
use crate::journal::Change;
use crate::sys::reg::{self, Hive};
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes, Job};
use egui::{RichText, Ui};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct App {
    pub key_hive: Hive,
    pub key_path: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub size: u64,
    pub date: String,
    pub location: String,
    pub uninstall: String,
    pub quiet: String,
    pub store: bool,
}

const UNINST: [(Hive, &str); 3] = [
    (Hive::Hklm, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    (Hive::Hklm, "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    (Hive::Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
];

pub fn list_apps() -> Vec<App> {
    let mut v = Vec::new();
    for (h, base) in UNINST {
        for k in reg::subkeys(h, base) {
            let path = format!("{base}\\{k}");
            let get = |n: &str| reg::read_string(h, &path, n).unwrap_or_default();
            let name = get("DisplayName");
            if name.trim().is_empty() || reg::read_u32(h, &path, "SystemComponent") == Some(1) || !get("ParentKeyName").is_empty() {
                continue;
            }
            let uninstall = get("UninstallString");
            if uninstall.is_empty() {
                continue;
            }
            let mut date = get("InstallDate");
            if date.len() == 8 {
                date = format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]);
            }
            let mut location = get("InstallLocation").trim_matches('"').to_string();
            if location.is_empty() {
                let icon = get("DisplayIcon");
                let exe = util::exe_from_command(icon.split(',').next().unwrap_or(""));
                if let Some(parent) = std::path::Path::new(&exe).parent() {
                    if exe.to_lowercase().contains("program files") {
                        location = parent.to_string_lossy().to_string();
                    }
                }
            }
            v.push(App {
                key_hive: h,
                key_path: path.clone(),
                publisher: get("Publisher"),
                version: get("DisplayVersion"),
                size: reg::read_u32(h, &path, "EstimatedSize").unwrap_or(0) as u64 * 1024,
                date,
                location,
                quiet: get("QuietUninstallString"),
                store: false,
                uninstall,
                name,
            });
        }
    }
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v.dedup_by(|a, b| a.name == b.name && a.version == b.version);
    v
}

#[derive(Clone, Debug)]
pub struct Leftover {
    pub what: String,
    pub path: String,
    pub size: u64,
    pub is_reg: bool,
    pub hive: Hive,
    pub pick: bool,
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Names too general to ever match on their own.
const GENERIC: &[&str] = &[
    "microsoft", "windows", "common files", "commonfiles", "packages", "temp", "programs", "google", "intel", "nvidia",
    "nvidiacorporation", "amd", "realtek", "asus", "apple", "adobe", "mozilla", "python", "java", "oracle", "dell", "hp",
    "lenovo", "steam", "valve", "vynoriq", "the", "inc", "llc", "ltd", "corporation", "software", "app", "apps", "tools",
];

fn strip_version(name: &str) -> String {
    // "7-Zip 24.08 (x64)" -> "7-Zip"
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while let Some(w) = words.last() {
        let w2 = w.trim_matches(|c| c == '(' || c == ')');
        if w2.chars().next().is_some_and(|c| c.is_ascii_digit()) || ["x64", "x86", "64-bit", "32-bit", "(x64)", "(x86)", "-"].contains(&w2.to_lowercase().as_str()) {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
}

/// Looks for what an app left behind. Matching is strict: a folder must carry the app's own name
/// (or be its install folder), never just the publisher's.
pub fn find_leftovers(app: &App) -> Vec<Leftover> {
    let base = strip_version(&app.name);
    let n = norm(&base);
    let pubn = norm(&app.publisher);
    let mut out = Vec::new();
    if n.len() < 3 || GENERIC.contains(&n.as_str()) {
        return out;
    }
    let mut seen = std::collections::HashSet::new();
    let mut add_dir = |p: PathBuf, what: &str, out: &mut Vec<Leftover>| {
        let s = p.to_string_lossy().to_string();
        if p.is_dir() && seen.insert(s.to_lowercase()) {
            out.push(Leftover { what: what.into(), size: crate::pages::disk::quick_size(&p), path: s, is_reg: false, hive: Hive::Hkcu, pick: true });
        }
    };
    if !app.location.is_empty() {
        let p = PathBuf::from(&app.location);
        let ln = norm(&p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        // only when the install folder itself is named after the app
        if ln.contains(&n) || n.contains(&ln) && ln.len() >= 4 {
            add_dir(p, "Install folder", &mut out);
        }
    }
    let roots = [
        (util::env("ProgramFiles"), "Program folder"),
        (util::env("ProgramFiles(x86)"), "Program folder"),
        (util::env("ProgramData"), "Shared app data"),
        (util::env("APPDATA"), "Your settings (Roaming)"),
        (util::env("LOCALAPPDATA"), "Your app data (Local)"),
        (format!("{}\\Programs", util::env("LOCALAPPDATA")), "Program folder"),
        (format!("{}\\Microsoft\\Windows\\Start Menu\\Programs", util::env("APPDATA")), "Start menu folder"),
        (format!("{}\\Microsoft\\Windows\\Start Menu\\Programs", util::env("ProgramData")), "Start menu folder"),
    ];
    for (root, what) in roots {
        if root.is_empty() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            if !e.path().is_dir() {
                continue;
            }
            let dn = norm(&e.file_name().to_string_lossy());
            if dn == n {
                add_dir(e.path(), what, &mut out);
            } else if !pubn.is_empty() && dn == pubn && !GENERIC.contains(&pubn.as_str()) {
                // Publisher\AppName
                if let Ok(rd2) = std::fs::read_dir(e.path()) {
                    for e2 in rd2.flatten() {
                        if e2.path().is_dir() && norm(&e2.file_name().to_string_lossy()) == n {
                            add_dir(e2.path(), what, &mut out);
                        }
                    }
                }
            }
        }
    }
    // registry
    let mut add_key = |h: Hive, path: String, what: &str, out: &mut Vec<Leftover>| {
        if reg::key_exists(h, &path) {
            out.push(Leftover { what: what.into(), path: path.clone(), size: 0, is_reg: true, hive: h, pick: true });
        }
    };
    for h in [Hive::Hkcu, Hive::Hklm] {
        for k in reg::subkeys(h, "Software") {
            let kn = norm(&k);
            if kn == n {
                add_key(h, format!("Software\\{k}"), "Settings in the registry", &mut out);
            } else if !pubn.is_empty() && kn == pubn && !GENERIC.contains(&pubn.as_str()) {
                for k2 in reg::subkeys(h, &format!("Software\\{k}")) {
                    if norm(&k2) == n {
                        add_key(h, format!("Software\\{k}\\{k2}"), "Settings in the registry", &mut out);
                    }
                }
            }
        }
    }
    add_key(app.key_hive, app.key_path.clone(), "Uninstall entry (left in the app list)", &mut out);
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Size,
    Date,
}

impl Default for Sort {
    fn default() -> Self {
        Sort::Name
    }
}

enum Stage {
    Confirm(App),
    Running(App),
    Leftovers(App, Vec<Leftover>),
}

#[derive(Default)]
pub struct UninstallPage {
    apps: Vec<App>,
    load: Job<Vec<App>>,
    loaded: bool,
    filter: String,
    sort: Sort,
    stage: Option<Stage>,
    run: Job<(Result<i32, String>, Vec<Leftover>)>,
    scan: Job<Vec<Leftover>>,
}

impl UninstallPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if !self.loaded {
            self.loaded = true;
            self.load.start(&ctx, |_| list_apps());
        }
        if let Some(a) = self.load.poll(&ctx) {
            self.apps = a;
        }
        if let Some((res, lo)) = self.run.poll(&ctx) {
            if let Some(Stage::Running(app)) = self.stage.take() {
                match res {
                    Ok(code) => sh.info(format!("{} uninstaller finished (code {code}). Now checking what it left behind.", app.name)),
                    Err(e) => sh.toast(Tone::Bad, vec![format!("{}: {e}", app.name)]),
                }
                self.stage = Some(Stage::Leftovers(app, lo));
            }
        }
        if let Some(lo) = self.scan.poll(&ctx) {
            if let Some(Stage::Leftovers(_, l)) = &mut self.stage {
                *l = lo;
            }
        }
        ui::page_header(ui, "Uninstaller", "Removes a program with its own uninstaller, then cleans the folders and settings it leaves behind.");
        ui.horizontal(|ui| {
            ui::stat(ui, "Installed programs", &self.apps.len().to_string(), None);
            ui::stat(ui, "Total size (reported)", &fmt_bytes(self.apps.iter().map(|a| a.size).sum()), None);
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Search programs").desired_width(260.0));
            ui.label("Sort:");
            for (s, l) in [(Sort::Name, "Name"), (Sort::Size, "Size"), (Sort::Date, "Install date")] {
                if ui.selectable_label(self.sort == s, l).clicked() {
                    self.sort = s;
                }
            }
            if self.load.running() {
                ui.spinner();
            } else if ui.button("Refresh").clicked() {
                self.load.start(&ctx, |_| list_apps());
            }
        });
        ui.add_space(4.0);
        let mut list: Vec<&App> = self.apps.iter().filter(|a| {
            let f = self.filter.to_lowercase();
            f.is_empty() || a.name.to_lowercase().contains(&f) || a.publisher.to_lowercase().contains(&f)
        }).collect();
        match self.sort {
            Sort::Size => list.sort_by(|a, b| b.size.cmp(&a.size)),
            Sort::Date => list.sort_by(|a, b| b.date.cmp(&a.date)),
            Sort::Name => {}
        }
        let mut pick: Option<(App, bool)> = None;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            egui::Grid::new("apps").num_columns(5).striped(true).spacing([18.0, 8.0]).min_col_width(60.0).show(ui, |ui| {
                for h in ["Program", "Publisher", "Size", "Installed", ""] {
                    ui.label(RichText::new(h).small().color(p.muted));
                }
                ui.end_row();
                for a in &list {
                    ui.vertical(|ui| {
                        ui.set_max_width(380.0);
                        ui.add(egui::Label::new(RichText::new(&a.name).strong()).truncate());
                        if !a.version.is_empty() {
                            ui::small(ui, &a.version);
                        }
                    });
                    ui.allocate_ui_with_layout(egui::vec2(170.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.set_min_width(170.0); ui.add(egui::Label::new(RichText::new(&a.publisher).color(p.muted)).truncate()) });
                    ui.label(if a.size > 0 { fmt_bytes(a.size) } else { "-".into() });
                    ui.label(RichText::new(&a.date).color(p.muted));
                    ui.horizontal(|ui| {
                        let locked = a.key_hive == Hive::Hklm && !sh.admin;
                        if ui.add_enabled(!locked, egui::Button::new("Uninstall")).on_disabled_hover_text("Restart as administrator to remove programs installed for all users").clicked() {
                            pick = Some(((*a).clone(), true));
                        }
                        if ui.small_button("Leftovers").on_hover_text("Only look for leftovers, without running the uninstaller").clicked() {
                            pick = Some(((*a).clone(), false));
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some((a, full)) = pick {
            if full {
                self.stage = Some(Stage::Confirm(a));
            } else {
                let a2 = a.clone();
                self.stage = Some(Stage::Leftovers(a, vec![]));
                self.scan.start(&ctx, move |_| find_leftovers(&a2));
            }
        }
        self.dialogs(&ctx, sh);
    }

    fn dialogs(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let mut next: Option<Option<Stage>> = None;
        match &mut self.stage {
            None => {}
            Some(Stage::Confirm(app)) => {
                let app = app.clone();
                egui::Modal::new("un-confirm".into()).show(ctx, |ui| {
                    ui.set_width(470.0);
                    ui.label(ui::semibold(format!("Uninstall {}?", app.name), 18.0));
                    ui.label("Step 1: the program's own uninstaller opens. Follow its steps.");
                    ui.label("Step 2: this app looks for folders and settings it left behind, and you choose what to remove.");
                    if sh.settings.restore_point_first && sh.admin {
                        ui::small(ui, "A Windows restore point is made first.");
                    }
                    if util::dry_run() {
                        ui::status_line(ui, Tone::Info, "Practice mode: the uninstaller will not run; only the leftover search is shown.");
                    }
                    ui.horizontal(|ui| {
                        if ui::primary(ui, "Start").clicked() {
                            let a2 = app.clone();
                            let practice = util::dry_run();
                            let rp = sh.settings.restore_point_first && sh.admin;
                            self.run.start(ctx, move |prog| {
                                let code = if practice {
                                    Ok(0)
                                } else {
                                    if rp {
                                        prog.set("Making a restore point...");
                                        let _ = crate::journal::create_restore_point(&format!("Before removing {}", a2.name));
                                    }
                                    prog.set("Waiting for the uninstaller...");
                                    run_uninstaller(&a2)
                                };
                                prog.set("Looking for leftovers...");
                                (code, find_leftovers(&a2))
                            });
                            next = Some(Some(Stage::Running(app.clone())));
                        }
                        if ui.button("Cancel").clicked() {
                            next = Some(None);
                        }
                    });
                });
            }
            Some(Stage::Running(app)) => {
                let name = app.name.clone();
                egui::Modal::new("un-run".into()).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(ui::semibold(format!("Removing {name}"), 18.0));
                    ui::spinner_line(ui, &self.run.progress());
                    ui::small(ui, "If the uninstaller window is behind this one, find it on the taskbar.");
                });
            }
            Some(Stage::Leftovers(app, items)) => {
                let app = app.clone();
                egui::Modal::new("un-left".into()).show(ctx, |ui| {
                    ui.set_width(620.0);
                    ui.label(ui::semibold(format!("Leftovers of {}", app.name), 18.0));
                    if self.scan.running() {
                        ui::spinner_line(ui, "Searching folders and registry...");
                    } else if items.is_empty() {
                        ui::status_line(ui, Tone::Good, "Nothing left behind was found.");
                    } else {
                        ui::muted(ui, "Folders go to the Recycle Bin. Registry keys are saved to a backup file first. Both can be undone in Undo center.");
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for it in items.iter_mut() {
                                ui.horizontal(|ui| {
                                    let locked = (it.is_reg && it.hive == Hive::Hklm && !sh.admin)
                                        || (!it.is_reg && !sh.admin && !it.path.to_lowercase().starts_with(&util::env("USERPROFILE").to_lowercase()));
                                    if locked {
                                        it.pick = false;
                                    }
                                    ui.add_enabled(!locked, egui::Checkbox::without_text(&mut it.pick));
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(if it.is_reg { format!("{}\\{}", it.hive.label(), it.path) } else { it.path.clone() }).monospace());
                                        ui::small(ui, format!("{}{}{}", it.what, if it.size > 0 { format!("  ·  {}", fmt_bytes(it.size)) } else { String::new() }, if locked { "  ·  needs admin" } else { "" }));
                                    });
                                });
                            }
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let chosen: Vec<Leftover> = items.iter().filter(|i| i.pick).cloned().collect();
                        if ui.add_enabled(!chosen.is_empty(), egui::Button::new("Remove selected")).clicked() {
                            let mut changes = Vec::new();
                            let folders: Vec<String> = chosen.iter().filter(|c| !c.is_reg).map(|c| c.path.clone()).collect();
                            if !folders.is_empty() {
                                changes.push(Change::Recycle { paths: folders });
                            }
                            for c in chosen.iter().filter(|c| c.is_reg) {
                                changes.push(Change::RegKeyDelete { hive: c.hive, path: c.path.clone(), backup: String::new() });
                            }
                            sh.apply(ctx, "Uninstaller", &format!("Remove leftovers of {}", app.name), changes, false);
                            next = Some(None);
                        }
                        if ui.button("Close").clicked() {
                            next = Some(None);
                        }
                    });
                });
            }
        }
        if let Some(n) = next {
            let reload = matches!(n, None);
            self.stage = n;
            if reload && !util::dry_run() {
                self.load.start(ctx, |_| list_apps());
            }
        }
    }
}

fn run_uninstaller(a: &App) -> Result<i32, String> {
    let cmd = if a.uninstall.to_lowercase().contains("msiexec") {
        // show the normal Windows Installer dialog, not a silent removal
        a.uninstall.replace("/I{", "/X{").replace("/i{", "/X{")
    } else {
        a.uninstall.clone()
    };
    let st = std::process::Command::new("cmd")
        .raw_arg(format!("/C \"{cmd}\""))
        .creation_flags(crate::sys::ps::NO_WINDOW)
        .status()
        .map_err(|e| format!("The uninstaller could not start: {e}"))?;
    // Many uninstallers copy themselves to Temp, start that copy and exit at once.
    // Wait (up to 15 minutes) until no uninstaller-like program is still running.
    let loc = a.location.to_lowercase();
    let mut sys = sysinfo::System::new();
    for _ in 0..900 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let busy = sys.processes().values().any(|p| {
            let n = p.name().to_string_lossy().to_lowercase();
            let exe = p.exe().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            n.starts_with("au_") || n.starts_with("un_") || n.starts_with("unins") || n == "uninstall.exe" || n == "uninst.exe"
                || (!loc.is_empty() && exe.starts_with(&loc))
                || (n == "msiexec.exe" && p.parent().is_some_and(|pp| pp.as_u32() == std::process::id()))
        });
        if !busy {
            break;
        }
    }
    Ok(st.code().unwrap_or(-1))
}
