//! Disk space analyzer: scans a drive or folder on all cores and shows it as a treemap,
//! so the biggest folders and files stand out at once.

use crate::app::Shared;
use crate::journal::Change;
use crate::ui::{self, Tone};
use crate::util::{fmt_bytes, Job};
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Ui, Vec2};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const KEEP_FILES: usize = 40;

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub size: u64,
    pub files: u64,
    pub is_dir: bool,
    /// Several small files grouped into one block.
    pub grouped: bool,
    pub children: Vec<Node>,
}

fn attrs(m: &std::fs::Metadata) -> u32 {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes()
}
const REPARSE: u32 = 0x400;
const OFFLINE: u32 = 0x1000;
const RECALL_ON_OPEN: u32 = 0x40000;
const RECALL_ON_DATA: u32 = 0x400000;

/// Size on this PC: cloud-only files (OneDrive "online-only") count as zero.
fn local_len(m: &std::fs::Metadata) -> u64 {
    let a = attrs(m);
    if a & (OFFLINE | RECALL_ON_DATA | RECALL_ON_OPEN) != 0 { 0 } else { m.len() }
}

fn scan(path: &Path, name: String, counter: &AtomicU64) -> Node {
    let mut files: Vec<(String, u64)> = Vec::new();
    let mut dirs: Vec<(PathBuf, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(path) {
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if attrs(&m) & REPARSE != 0 {
                continue; // junctions and links would count the same data twice
            }
            let n = e.file_name().to_string_lossy().to_string();
            if m.is_dir() {
                dirs.push((e.path(), n));
            } else {
                files.push((n, local_len(&m)));
            }
        }
    }
    counter.fetch_add(files.len() as u64 + 1, Ordering::Relaxed);
    let mut children: Vec<Node> = dirs.par_iter().map(|(p, n)| scan(p, n.clone(), counter)).collect();
    let nfiles = files.len() as u64;
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let rest: Vec<(String, u64)> = if files.len() > KEEP_FILES { files.split_off(KEEP_FILES) } else { vec![] };
    for (n, s) in files {
        children.push(Node { name: n, size: s, files: 1, is_dir: false, grouped: false, children: vec![] });
    }
    if !rest.is_empty() {
        let s: u64 = rest.iter().map(|r| r.1).sum();
        children.push(Node { name: format!("{} smaller files", rest.len()), size: s, files: rest.len() as u64, is_dir: false, grouped: true, children: vec![] });
    }
    children.sort_by(|a, b| b.size.cmp(&a.size));
    let size = children.iter().map(|c| c.size).sum();
    let files = nfiles + children.iter().filter(|c| c.is_dir).map(|c| c.files).sum::<u64>();
    Node { name, size, files, is_dir: true, grouped: false, children }
}

/// Total size of a folder (used by the cleaner for Windows.old).
pub fn quick_size(p: &Path) -> u64 {
    let c = AtomicU64::new(0);
    scan(p, String::new(), &c).size
}

fn squarify(vals: &[f32], r: Rect) -> Vec<Rect> {
    let total: f32 = vals.iter().sum();
    let mut out = vec![Rect::NOTHING; vals.len()];
    if total <= 0.0 || r.width() < 1.0 || r.height() < 1.0 {
        return out;
    }
    let scale = r.area() / total;
    let a: Vec<f32> = vals.iter().map(|v| v * scale).collect();
    let worst = |s: f32, mx: f32, mn: f32, w: f32| (w * w * mx / (s * s)).max(s * s / (w * w * mn.max(1e-6)));
    let mut rect = r;
    let mut i = 0;
    while i < a.len() {
        if a[i] <= 0.0 {
            break;
        }
        let short = rect.width().min(rect.height()).max(1e-3);
        let mut j = i + 1;
        let mut sum = a[i];
        let mut w = worst(sum, a[i], a[i], short);
        while j < a.len() && a[j] > 0.0 {
            let s2 = sum + a[j];
            let w2 = worst(s2, a[i], a[j], short);
            if w2 > w {
                break;
            }
            sum = s2;
            w = w2;
            j += 1;
        }
        if rect.width() >= rect.height() {
            let cw = sum / rect.height();
            let mut y = rect.top();
            for k in i..j {
                let h = a[k] / cw;
                out[k] = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(cw, h));
                y += h;
            }
            rect.min.x += cw;
        } else {
            let rh = sum / rect.width();
            let mut x = rect.left();
            for k in i..j {
                let w_ = a[k] / rh;
                out[k] = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w_, rh));
                x += w_;
            }
            rect.min.y += rh;
        }
        i = j;
    }
    out
}

const COLORS: [Color32; 8] = [
    Color32::from_rgb(0x2E, 0x9C, 0xF0),
    Color32::from_rgb(0x22, 0xC3, 0x8A),
    Color32::from_rgb(0xF2, 0xA0, 0x3D),
    Color32::from_rgb(0xA0, 0x7C, 0xF0),
    Color32::from_rgb(0xEC, 0x6A, 0x8E),
    Color32::from_rgb(0x3F, 0xC6, 0xD0),
    Color32::from_rgb(0xC9, 0xB2, 0x3C),
    Color32::from_rgb(0x7F, 0x92, 0xA8),
];

fn shade(c: Color32, k: f32, dark: bool) -> Color32 {
    let base = if dark { 0.0 } else { 255.0 };
    let mix = |v: u8| (v as f32 * k + base * (1.0 - k)) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

/// Paths the analyzer will not send to the Recycle Bin.
fn protected(p: &str) -> bool {
    let l = p.to_lowercase().trim_end_matches('\\').to_string();
    let sys = crate::util::env("SystemDrive").to_lowercase();
    let user = crate::util::env("USERPROFILE").to_lowercase();
    l.len() <= 3
        || l.starts_with(&format!("{sys}\\windows"))
        || l == format!("{sys}\\program files")
        || l == format!("{sys}\\program files (x86)")
        || l == format!("{sys}\\programdata")
        || l == format!("{sys}\\users")
        || l == user
        || l == format!("{user}\\appdata")
        || l.ends_with("\\pagefile.sys")
        || l.ends_with("\\hiberfil.sys")
        || l.ends_with("\\swapfile.sys")
        || l.contains("\\system volume information")
}

#[derive(Default)]
pub struct DiskPage {
    job: Job<Node>,
    counter: Arc<AtomicU64>,
    root: Option<Node>,
    root_path: String,
    path_input: String,
    stack: Vec<usize>,
    hover: Option<String>,
    confirm: Option<(Vec<usize>, String, u64)>,
    started: Option<std::time::Instant>,
    took: f32,
}

impl DiskPage {
    fn current(&self) -> Option<&Node> {
        let mut n = self.root.as_ref()?;
        for &i in &self.stack {
            n = n.children.get(i)?;
        }
        Some(n)
    }
    fn current_path(&self) -> String {
        let mut p = PathBuf::from(&self.root_path);
        let mut n = self.root.as_ref();
        for &i in &self.stack {
            if let Some(c) = n.and_then(|n| n.children.get(i)) {
                p.push(&c.name);
                n = Some(c);
            }
        }
        p.to_string_lossy().to_string()
    }
    fn start(&mut self, ctx: &egui::Context, path: String) {
        self.root = None;
        self.stack.clear();
        self.root_path = path.clone();
        self.counter = Arc::new(AtomicU64::new(0));
        let c = self.counter.clone();
        self.started = Some(std::time::Instant::now());
        self.job.start(ctx, move |_| scan(Path::new(&path), path.clone(), &c));
    }
    /// Removes a node after it went to the Recycle Bin and fixes the sizes above it.
    fn remove(&mut self, idx_path: &[usize]) {
        let Some(root) = self.root.as_mut() else { return };
        let (last, parents) = idx_path.split_last().unwrap();
        let mut chain: Vec<*mut Node> = vec![root as *mut Node];
        let mut n: &mut Node = root;
        for &i in parents {
            n = &mut n.children[i];
            chain.push(n as *mut Node);
        }
        let removed = n.children.remove(*last);
        for p in chain {
            // SAFETY: each pointer is a distinct node on the path, used one at a time.
            unsafe {
                (*p).size = (*p).size.saturating_sub(removed.size);
                (*p).files = (*p).files.saturating_sub(removed.files);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if self.root.is_none() && !self.job.running() && self.root_path.is_empty() {
            if let Some(p) = crate::util::START_SCAN.get() {
                self.start(&ctx, p.clone());
            }
        }
        if let Some(n) = self.job.poll(&ctx) {
            self.took = self.started.map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
            self.root = Some(n);
        }
        ui::page_header(ui, "Disk space", "See what fills your drive. Big blocks are big folders; click a block to go inside it.");
        // drives
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let mut drives: Vec<(String, u64, u64)> = disks.list().iter().filter(|d| d.total_space() > 0).map(|d| (d.mount_point().to_string_lossy().to_string(), d.total_space(), d.available_space())).collect();
        drives.sort();
        drives.dedup_by(|a, b| a.0 == b.0);
        let pick: std::cell::RefCell<Option<String>> = Default::default();
        let running = self.job.running();
        let cells: Vec<ui::Cell<'_>> = drives.into_iter().map(|(mp, total, free)| -> ui::Cell<'_> {
            let pick = &pick;
            Box::new(move |ui: &mut Ui, w: f32| {
                let used_frac = 1.0 - free as f32 / total as f32;
                ui::cell_card(ui, w, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(ui::semibold(&mp, 16.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add_enabled(!running, egui::Button::new("Scan")).clicked() {
                                *pick.borrow_mut() = Some(mp.clone());
                            }
                        });
                    });
                    let p = ui::pal(ui);
                    let col = if used_frac > 0.9 { p.bad } else if used_frac > 0.8 { p.warn } else { p.accent };
                    ui::bar(ui, used_frac, w - 40.0, col);
                    ui::small(ui, format!("{} free of {}", fmt_bytes(free), fmt_bytes(total)));
                });
            })
        }).collect();
        ui::flow(ui, 230.0, cells);
        if let Some(mp) = pick.into_inner() {
            self.start(&ctx, mp);
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.path_input).hint_text("Or type a folder, e.g. C:\\Users").desired_width(320.0));
            if ui.add_enabled(!self.job.running() && Path::new(self.path_input.trim()).is_dir(), egui::Button::new("Scan folder")).clicked() {
                let p = self.path_input.trim().to_string();
                self.start(&ctx, p);
            }
            if self.job.running() {
                ui::spinner_line(ui, &format!("Scanning {} ... {} items", self.root_path, self.counter.load(Ordering::Relaxed)));
            } else if self.root.is_some() {
                ui::small(ui, format!("Scanned {} items in {:.1} s", self.counter.load(Ordering::Relaxed), self.took));
            }
        });
        ui.add_space(6.0);
        let Some(cur) = self.current().cloned() else {
            if !self.job.running() {
                ui::card(ui, |ui| ui::muted(ui, "Pick a drive above. The scan reads file sizes only and changes nothing."));
            }
            return;
        };
        let cur_path = self.current_path();
        // breadcrumb
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.stack.is_empty(), egui::Button::new(ui::icon(ui::ic::BACK, 13.0))).on_hover_text("Up one level").clicked() {
                self.stack.pop();
            }
            ui.label(ui::semibold(&cur_path, 15.0));
            ui::small(ui, format!("{}  ·  {} files", fmt_bytes(cur.size), cur.files));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Open in Explorer").clicked() {
                    crate::sys::shell::reveal(&cur_path);
                }
            });
        });
        let avail = ui.available_size();
        let list_w = 360.0f32.min(avail.x * 0.38);
        let mut clicked: Option<usize> = None;
        let mut recycle: Option<(usize, String, u64)> = None;
        ui.horizontal_top(|ui| {
            // treemap
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail.x - list_w - 12.0, (avail.y - 8.0).max(200.0)), egui::Sense::click());
            let p = ui::pal(ui);
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, CornerRadius::same(8), p.card);
            let vals: Vec<f32> = cur.children.iter().map(|c| c.size as f32).collect();
            let rects = squarify(&vals, rect.shrink(3.0));
            let pointer = resp.hover_pos();
            self.hover = None;
            for (k, (c, r)) in cur.children.iter().zip(&rects).enumerate() {
                if r.width() < 1.0 || r.height() < 1.0 {
                    continue;
                }
                let base = if c.grouped { Color32::from_gray(140) } else if c.is_dir { COLORS[k % COLORS.len()] } else { Color32::from_rgb(0x8A, 0x96, 0xA6) };
                let hovered = pointer.is_some_and(|pt| r.contains(pt));
                let fill = shade(base, if hovered { 0.95 } else { 0.78 }, p.dark);
                let rr = r.shrink(1.0);
                painter.rect_filled(rr, CornerRadius::same(4), fill);
                // second level, lighter
                if c.is_dir && rr.width() > 60.0 && rr.height() > 50.0 && !c.children.is_empty() {
                    let inner = Rect::from_min_max(rr.min + Vec2::new(4.0, 20.0), rr.max - Vec2::new(4.0, 4.0));
                    let v2: Vec<f32> = c.children.iter().take(60).map(|x| x.size as f32).collect();
                    for (gc, r2) in c.children.iter().zip(squarify(&v2, inner)) {
                        if r2.width() < 2.0 || r2.height() < 2.0 {
                            continue;
                        }
                        painter.rect_filled(r2.shrink(0.75), CornerRadius::same(2), shade(base, if gc.is_dir { 0.6 } else { 0.5 }, p.dark));
                    }
                }
                if rr.width() > 54.0 && rr.height() > 16.0 {
                    let txt = format!("{}  {}", c.name, fmt_bytes(c.size));
                    let col = if p.dark { Color32::from_gray(245) } else { Color32::from_rgb(0x10, 0x18, 0x20) };
                    let galley = painter.layout(txt, egui::FontId::proportional(12.0), col, rr.width() - 8.0);
                    painter.galley(rr.min + Vec2::new(5.0, 3.0), galley, col);
                }
                if hovered {
                    painter.rect_stroke(rr, CornerRadius::same(4), Stroke::new(2.0, p.text), egui::StrokeKind::Inside);
                    let pct = if cur.size > 0 { c.size as f64 * 100.0 / cur.size as f64 } else { 0.0 };
                    self.hover = Some(format!("{}\n{}  ·  {:.1}% of this folder{}", c.name, fmt_bytes(c.size), pct, if c.is_dir { format!("  ·  {} files\nClick to open", c.files) } else { String::new() }));
                    if resp.clicked() && c.is_dir && !c.children.is_empty() {
                        clicked = Some(k);
                    }
                }
            }
            if let Some(h) = &self.hover {
                resp.on_hover_text_at_pointer(h);
            }
            // list
            ui.vertical(|ui| {
                ui.set_width(list_w);
                egui::ScrollArea::vertical().id_salt("disk-list").auto_shrink([false; 2]).max_height(avail.y - 8.0).show(ui, |ui| {
                    let p = ui::pal(ui);
                    for (k, c) in cur.children.iter().enumerate().take(300) {
                        let frac = if cur.size > 0 { c.size as f32 / cur.size as f32 } else { 0.0 };
                        ui.horizontal(|ui| {
                            let col = if c.is_dir { COLORS[k % COLORS.len()] } else { p.muted };
                            ui.label(ui::icon(if c.is_dir { ui::ic::FOLDER } else { '\u{E8A5}' }, 13.0).color(col));
                            let name = if c.is_dir && !c.children.is_empty() {
                                ui.add(egui::Label::new(RichText::new(&c.name)).truncate().sense(egui::Sense::click()))
                            } else {
                                ui.add(egui::Label::new(RichText::new(&c.name).color(if c.grouped { p.muted } else { p.text })).truncate())
                            };
                            if name.clicked() && c.is_dir {
                                clicked = Some(k);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if !c.grouped {
                                    let full = format!("{}\\{}", cur_path.trim_end_matches('\\'), c.name);
                                    ui.menu_button("···", |ui| {
                                        if ui.button("Show in Explorer").clicked() {
                                            crate::sys::shell::reveal(&full);
                                            ui.close_menu();
                                        }
                                        if ui.add_enabled(!protected(&full), egui::Button::new("Move to Recycle Bin")).clicked() {
                                            recycle = Some((k, full.clone(), c.size));
                                            ui.close_menu();
                                        }
                                    });
                                }
                                ui.label(RichText::new(fmt_bytes(c.size)).small());
                            });
                        });
                        ui::bar(ui, frac, list_w - 12.0, if c.is_dir { COLORS[k % COLORS.len()] } else { p.muted });
                    }
                });
            });
        });
        if let Some(k) = clicked {
            self.stack.push(k);
        }
        if let Some((k, full, size)) = recycle {
            let mut ip = self.stack.clone();
            ip.push(k);
            self.confirm = Some((ip, full, size));
        }
        if let Some((ip, full, size)) = self.confirm.clone() {
            let mut close = false;
            egui::Modal::new("disk-recycle".into()).show(&ctx, |ui| {
                ui.set_width(460.0);
                ui.label(ui::semibold("Move to the Recycle Bin?", 18.0));
                ui.label(RichText::new(&full).monospace());
                ui.label(format!("{} will go to the Recycle Bin. You can restore it from there; the space comes back when the Recycle Bin is emptied.", fmt_bytes(size)));
                ui::status_line(ui, Tone::Warn, "Only remove things you know. If a program uses this folder, it may stop working.");
                ui.horizontal(|ui| {
                    if ui::primary(ui, "Move to Recycle Bin").clicked() {
                        sh.apply(&ctx, "Disk space", &format!("Recycle {}", full), vec![Change::Recycle { paths: vec![full.clone()] }], false);
                        if !crate::util::dry_run() {
                            self.remove(&ip);
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm = None;
            }
        }
    }
}
