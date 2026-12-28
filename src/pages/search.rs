//! Fast file search. As administrator it reads the NTFS file table of every fixed drive in seconds
//! and then finds files by name while you type. Without administrator rights it walks the drive instead.

use crate::app::Shared;
use crate::sys::usn;
use crate::ui::{self, Tone};
use crate::util::{fmt_bytes, Job, Progress};
use egui::{RichText, Ui};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const NO_PARENT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Ent {
    start: u32,
    len: u16,
    is_dir: bool,
    parent: u32,
}

#[derive(Default)]
pub struct Index {
    names: String,
    lower: String,
    ents: Vec<Ent>,
    roots: Vec<(u32, String)>, // first entry index of each drive and its root, e.g. "C:"
    pub built_in: f32,
    pub method: String,
    pub errors: Vec<String>,
}

impl Index {
    fn push(&mut self, name: &str, is_dir: bool, parent: u32) -> u32 {
        let start = self.names.len() as u32;
        self.names.push_str(name);
        self.lower.push_str(&name.to_lowercase());
        // lowercase can change byte length for a few scripts; keep both in step
        while self.lower.len() < self.names.len() {
            self.lower.push(' ');
        }
        while self.names.len() < self.lower.len() {
            self.names.push(' ');
        }
        self.ents.push(Ent { start, len: (self.names.len() as u32 - start).min(u16::MAX as u32) as u16, is_dir, parent });
        (self.ents.len() - 1) as u32
    }
    fn name(&self, i: u32) -> &str {
        let e = self.ents[i as usize];
        &self.names[e.start as usize..e.start as usize + e.len as usize]
    }
    fn lname(&self, i: u32) -> &str {
        let e = self.ents[i as usize];
        &self.lower[e.start as usize..e.start as usize + e.len as usize]
    }
    fn root_of(&self, i: u32) -> &str {
        let mut r = "";
        for (first, root) in &self.roots {
            if i >= *first {
                r = root;
            }
        }
        r
    }
    pub fn path(&self, i: u32) -> String {
        let mut parts = vec![self.name(i).to_string()];
        let mut p = self.ents[i as usize].parent;
        let mut guard = 0;
        while p != NO_PARENT && guard < 256 {
            parts.push(self.name(p).to_string());
            p = self.ents[p as usize].parent;
            guard += 1;
        }
        parts.push(self.root_of(i).to_string());
        parts.reverse();
        parts.join("\\")
    }
    pub fn len(&self) -> usize {
        self.ents.len()
    }
}

fn fixed_drives() -> Vec<char> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut v: Vec<char> = disks
        .list()
        .iter()
        .filter(|d| !d.is_removable() && d.file_system().to_string_lossy().eq_ignore_ascii_case("ntfs"))
        .filter_map(|d| d.mount_point().to_string_lossy().chars().next())
        .collect();
    v.sort();
    v.dedup();
    v
}

fn build_usn(prog: &Progress) -> Index {
    let t = std::time::Instant::now();
    let mut idx = Index { method: "NTFS file table".into(), ..Default::default() };
    for d in fixed_drives() {
        let recs = match usn::enumerate(d, |n| prog.set(format!("Reading drive {d}: ... {n} names"))) {
            Ok(r) => r,
            Err(e) => {
                // No change journal on this drive (error 1179) or not readable: walk its folders instead.
                if e.contains("1179") {
                    walk_into(&mut idx, d, prog);
                    idx.method = "NTFS file table + folder walk".into();
                } else {
                    idx.errors.push(e);
                }
                continue;
            }
        };
        let first = idx.ents.len() as u32;
        idx.roots.push((first, format!("{d}:")));
        let mut map: HashMap<u64, u32> = HashMap::with_capacity(recs.len());
        for (k, r) in recs.iter().enumerate() {
            map.insert(r.frn, first + k as u32);
        }
        for r in &recs {
            idx.push(&r.name, r.is_dir, NO_PARENT);
        }
        for (k, r) in recs.iter().enumerate() {
            idx.ents[first as usize + k].parent = map.get(&r.parent).copied().unwrap_or(NO_PARENT);
        }
    }
    idx.built_in = t.elapsed().as_secs_f32();
    idx
}

struct Local {
    name: String,
    is_dir: bool,
    parent: u32,
}

fn walk(dir: &Path, parent: u32, out: &mut Vec<Local>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let is_dir = ft.is_dir();
        out.push(Local { name: e.file_name().to_string_lossy().to_string(), is_dir, parent });
        if is_dir {
            let me = (out.len() - 1) as u32;
            walk(&e.path(), me, out);
        }
    }
}

fn build_walk(drive: char, prog: &Progress) -> Index {
    let t = std::time::Instant::now();
    let mut idx = Index { method: format!("folder walk of {drive}: (restart as administrator for all drives in seconds)"), ..Default::default() };
    walk_into(&mut idx, drive, prog);
    idx.built_in = t.elapsed().as_secs_f32();
    idx
}

fn walk_into(idx: &mut Index, drive: char, prog: &Progress) {
    prog.set(format!("Walking drive {drive}: ..."));
    let root = format!("{drive}:\\");
    let tops: Vec<(String, bool, std::path::PathBuf)> = std::fs::read_dir(&root)
        .map(|rd| rd.flatten().filter_map(|e| e.file_type().ok().filter(|f| !f.is_symlink()).map(|f| (e.file_name().to_string_lossy().to_string(), f.is_dir(), e.path()))).collect())
        .unwrap_or_default();
    let parts: Vec<Vec<Local>> = tops
        .par_iter()
        .map(|(_, is_dir, p)| {
            let mut v = Vec::new();
            if *is_dir {
                walk(p, NO_PARENT, &mut v);
            }
            v
        })
        .collect();
    idx.roots.push((idx.ents.len() as u32, format!("{drive}:")));
    for ((name, is_dir, _), part) in tops.iter().zip(parts) {
        let top = idx.push(name, *is_dir, NO_PARENT);
        let offset = idx.ents.len() as u32;
        for l in part {
            let parent = if l.parent == NO_PARENT { top } else { l.parent + offset };
            idx.push(&l.name, l.is_dir, parent);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Kind {
    #[default]
    All,
    Folders,
    Docs,
    Pics,
    Video,
    Audio,
    Archives,
    Programs,
}

impl Kind {
    fn exts(self) -> &'static [&'static str] {
        match self {
            Kind::Docs => &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv", "odt", "rtf"],
            Kind::Pics => &["jpg", "jpeg", "png", "gif", "webp", "heic", "bmp", "tif", "tiff", "raw", "cr2", "nef", "arw", "dng", "psd", "svg"],
            Kind::Video => &["mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "ts"],
            Kind::Audio => &["mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma"],
            Kind::Archives => &["zip", "rar", "7z", "tar", "gz", "iso", "cab"],
            Kind::Programs => &["exe", "msi", "msix", "appx", "bat", "cmd", "ps1"],
            _ => &[],
        }
    }
}

#[derive(Default)]
pub struct SearchPage {
    build: Job<Index>,
    index: Option<Arc<Index>>,
    query: String,
    last_query: String,
    kind: Kind,
    last_kind: Kind,
    results: Vec<(u32, Option<u64>)>,
    total_hits: usize,
    took_ms: f32,
}

impl SearchPage {
    fn run_search(&mut self) {
        let Some(idx) = self.index.clone() else { return };
        let q = self.query.trim().to_lowercase();
        self.results.clear();
        self.total_hits = 0;
        if q.is_empty() {
            return;
        }
        let t = std::time::Instant::now();
        let words: Vec<String> = q.split_whitespace().map(|w| w.to_string()).collect();
        let exts = self.kind.exts();
        let kind = self.kind;
        let hits: Vec<u32> = (0..idx.len() as u32)
            .into_par_iter()
            .filter(|&i| {
                let n = idx.lname(i);
                if kind == Kind::Folders && !idx.ents[i as usize].is_dir {
                    return false;
                }
                if !exts.is_empty() && (idx.ents[i as usize].is_dir || !exts.iter().any(|e| n.rsplit('.').next() == Some(*e))) {
                    return false;
                }
                words.iter().all(|w| {
                    if let Some(suffix) = w.strip_prefix('*') {
                        n.ends_with(suffix)
                    } else {
                        n.contains(w.as_str())
                    }
                })
            })
            .collect();
        self.total_hits = hits.len();
        // exact-start matches first, then shorter names
        let first = &words[0];
        let mut hits = hits;
        hits.par_sort_by_key(|&i| {
            let n = idx.lname(i);
            (!n.starts_with(first.trim_start_matches('*')), n.len())
        });
        self.results = hits.into_iter().take(1000).map(|i| (i, None)).collect();
        for r in self.results.iter_mut().take(200) {
            if !idx.ents[r.0 as usize].is_dir {
                r.1 = std::fs::metadata(idx.path(r.0)).ok().map(|m| m.len());
            }
        }
        self.took_ms = t.elapsed().as_secs_f32() * 1000.0;
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if self.index.is_none() && !self.build.running() {
            let admin = sh.admin;
            self.build.start(&ctx, move |p| {
                if admin {
                    let i = build_usn(&p);
                    if i.len() > 0 {
                        return i;
                    }
                }
                let sd = crate::util::env("SystemDrive").chars().next().unwrap_or('C');
                build_walk(sd, &p)
            });
        }
        if let Some(i) = self.build.poll(&ctx) {
            self.index = Some(Arc::new(i));
            self.last_query.clear();
            if self.query.is_empty() {
                if let Some(q) = crate::util::START_QUERY.get() {
                    self.query = q.clone();
                }
            }
        }
        ui::page_header(ui, "File search", "Find any file by name while you type. Tip: several words must all match; *.mp4 finds names ending in .mp4.");
        let resp = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Type part of a file name...").desired_width(f32::INFINITY).font(egui::FontId::proportional(18.0)).margin(egui::Margin::symmetric(12, 10)));
        if self.index.is_some() && !resp.has_focus() && self.query.is_empty() {
            resp.request_focus();
        }
        ui.horizontal(|ui| {
            for (k, l) in [(Kind::All, "All"), (Kind::Folders, "Folders"), (Kind::Docs, "Documents"), (Kind::Pics, "Pictures"), (Kind::Video, "Videos"), (Kind::Audio, "Music"), (Kind::Archives, "Archives"), (Kind::Programs, "Programs")] {
                if ui.selectable_label(self.kind == k, l).clicked() {
                    self.kind = k;
                }
            }
        });
        ui.horizontal(|ui| {
            if self.build.running() {
                ui::spinner_line(ui, &format!("Building the index... {}", self.build.progress()));
            } else if let Some(i) = self.index.clone() {
                ui::small(ui, format!("{} names indexed in {:.1} s · {}", crate::util::thousands(i.len() as u64), i.built_in, i.method));
                if ui.small_button("Rebuild index").clicked() {
                    self.index = None;
                }
            }
        });
        if let Some(i) = &self.index {
            for e in &i.errors {
                ui::status_line(ui, Tone::Warn, e);
            }
        }
        if self.index.is_some() && (self.query != self.last_query || self.kind != self.last_kind) {
            self.last_query = self.query.clone();
            self.last_kind = self.kind;
            self.run_search();
        }
        if !self.query.trim().is_empty() {
            ui::small(ui, format!("{} found in {:.0} ms{}", self.total_hits, self.took_ms, if self.total_hits > 1000 { " (showing the first 1000)" } else { "" }));
        }
        ui.add_space(4.0);
        let Some(idx) = self.index.clone() else { return };
        let p = ui::pal(ui);
        let row_h = 24.0;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show_rows(ui, row_h, self.results.len(), |ui, range| {
            for k in range {
                let (i, size) = self.results[k];
                let is_dir = idx.ents[i as usize].is_dir;
                let path = idx.path(i);
                let parent = Path::new(&path).parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.set_height(row_h - 4.0);
                    ui.label(ui::icon(if is_dir { ui::ic::FOLDER } else { '\u{E8A5}' }, 13.0).color(if is_dir { p.warn } else { p.muted }));
                    let r = ui.add(egui::Label::new(RichText::new(idx.name(i)).strong()).sense(egui::Sense::click()));
                    if r.double_clicked() {
                        crate::sys::shell::open(&path);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Open").clicked() {
                            crate::sys::shell::open(&path);
                            ui.close_menu();
                        }
                        if ui.button("Show in Explorer").clicked() {
                            crate::sys::shell::reveal(&path);
                            ui.close_menu();
                        }
                        if ui.button("Copy path").clicked() {
                            ui.ctx().copy_text(path.clone());
                            ui.close_menu();
                        }
                    });
                    let w = (ui.available_width() - 90.0).max(40.0);
                    ui.allocate_ui_with_layout(egui::vec2(w, row_h - 4.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&parent).small().color(p.muted)).truncate());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(s) = size {
                            ui.label(RichText::new(fmt_bytes(s)).small());
                        }
                    });
                });
            }
        });
    }
}
