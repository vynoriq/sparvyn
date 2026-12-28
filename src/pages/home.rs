//! Speed score: measures the PC, keeps every measurement, and compares "before" with "after"
//! so the user sees real proof of what the fixes did.

use crate::app::{Page, Shared};
use crate::sys::{procs, ps};
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes, Job, Progress};
use egui::{Color32, Pos2, RichText, Stroke, Ui, Vec2};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub time: String,
    pub label: String,
    pub score: u32,
    pub boot_ms: Option<u64>,
    pub boot_when: String,
    pub ram_total: u64,
    pub ram_used: u64,
    pub cpu_idle_pct: f32,
    pub processes: u32,
    pub startup_on: u32,
    pub c_total: u64,
    pub c_free: u64,
    pub junk: u64,
    pub disk_write_mbs: f32,
    pub disk_read_mbs: f32,
    pub uptime_h: f32,
}

impl Snapshot {
    pub fn ram_pct(&self) -> f32 {
        if self.ram_total == 0 { 0.0 } else { self.ram_used as f32 * 100.0 / self.ram_total as f32 }
    }
    pub fn c_free_pct(&self) -> f32 {
        if self.c_total == 0 { 0.0 } else { self.c_free as f32 * 100.0 / self.c_total as f32 }
    }
}

/// Score out of 100 and the reasons points were lost.
pub fn score(s: &Snapshot) -> (u32, Vec<(String, i32, Page)>) {
    let mut lost: Vec<(String, i32, Page)> = Vec::new();
    let ram = s.ram_pct();
    if ram > 85.0 {
        lost.push((format!("RAM is {ram:.0}% full while the PC is idle"), 20, Page::Boost));
    } else if ram > 70.0 {
        lost.push((format!("RAM is {ram:.0}% full while the PC is idle"), 12, Page::Boost));
    } else if ram > 55.0 {
        lost.push((format!("RAM is {ram:.0}% full while the PC is idle"), 5, Page::Boost));
    }
    let cpu = s.cpu_idle_pct;
    if cpu > 30.0 {
        lost.push((format!("The processor is {cpu:.0}% busy with nothing open"), 15, Page::Tasks));
    } else if cpu > 15.0 {
        lost.push((format!("The processor is {cpu:.0}% busy with nothing open"), 8, Page::Tasks));
    } else if cpu > 7.0 {
        lost.push((format!("The processor is {cpu:.0}% busy with nothing open"), 3, Page::Tasks));
    }
    let n = s.startup_on;
    if n > 15 {
        lost.push((format!("{n} programs start with Windows"), 15, Page::Startup));
    } else if n > 10 {
        lost.push((format!("{n} programs start with Windows"), 10, Page::Startup));
    } else if n > 6 {
        lost.push((format!("{n} programs start with Windows"), 5, Page::Startup));
    }
    let free = s.c_free_pct();
    if free < 5.0 {
        lost.push((format!("Drive C: has only {free:.0}% free ({})", fmt_bytes(s.c_free)), 20, Page::Disk));
    } else if free < 10.0 {
        lost.push((format!("Drive C: has only {free:.0}% free ({})", fmt_bytes(s.c_free)), 14, Page::Disk));
    } else if free < 20.0 {
        lost.push((format!("Drive C: has {free:.0}% free"), 6, Page::Disk));
    }
    if let Some(b) = s.boot_ms {
        let sec = b as f32 / 1000.0;
        if sec > 90.0 {
            lost.push((format!("Last start-up took {sec:.0} s"), 15, Page::Startup));
        } else if sec > 60.0 {
            lost.push((format!("Last start-up took {sec:.0} s"), 10, Page::Startup));
        } else if sec > 40.0 {
            lost.push((format!("Last start-up took {sec:.0} s"), 5, Page::Startup));
        }
    }
    if s.processes > 300 {
        lost.push((format!("{} programs and background parts are running", s.processes), 8, Page::Tasks));
    } else if s.processes > 220 {
        lost.push((format!("{} programs and background parts are running", s.processes), 4, Page::Tasks));
    }
    if s.junk > 10 << 30 {
        lost.push((format!("{} of junk files can be cleaned", fmt_bytes(s.junk)), 6, Page::Cleaner));
    } else if s.junk > 3 << 30 {
        lost.push((format!("{} of junk files can be cleaned", fmt_bytes(s.junk)), 3, Page::Cleaner));
    }
    let total: i32 = lost.iter().map(|l| l.1).sum();
    ((100 - total).clamp(0, 100) as u32, lost)
}

#[derive(Deserialize)]
struct BootEv {
    #[serde(rename = "Ms")]
    ms: Option<u64>,
    #[serde(rename = "When")]
    when: Option<String>,
}

fn disk_test(dir: &std::path::Path) -> (f32, f32) {
    use std::io::{Read, Write};
    let path = dir.join(format!("sparvyn-disktest-{}.bin", std::process::id()));
    let data = vec![0x5Au8; 4 << 20];
    let total = 64usize << 20;
    let t = std::time::Instant::now();
    let w = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&path)?;
        for _ in 0..total / data.len() {
            f.write_all(&data)?;
        }
        f.sync_all()
    })();
    let wt = t.elapsed().as_secs_f32();
    let mut r = 0.0;
    if w.is_ok() {
        let t = std::time::Instant::now();
        if let Ok(mut f) = std::fs::File::open(&path) {
            let mut buf = vec![0u8; 4 << 20];
            while let Ok(n) = f.read(&mut buf) {
                if n == 0 {
                    break;
                }
            }
            // a read straight after a write comes from the Windows cache; this is shown as "file system speed"
            r = 64.0 / t.elapsed().as_secs_f32().max(0.001);
        }
    }
    let _ = std::fs::remove_file(&path);
    (if w.is_ok() { 64.0 / wt.max(0.001) } else { 0.0 }, r)
}

pub fn measure(prog: &Progress) -> Snapshot {
    use sysinfo::{Disks, System};
    let mut s = Snapshot { time: util::now_str(), ..Default::default() };
    prog.set("Measuring processor use at rest (3 seconds)...");
    let mut sys = System::new();
    sys.refresh_cpu_usage();
    let mut sum = 0.0;
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        sys.refresh_cpu_usage();
        sum += sys.global_cpu_usage();
    }
    s.cpu_idle_pct = sum / 6.0;
    prog.set("Reading memory and programs...");
    let m = procs::mem_status();
    s.ram_total = m.total;
    s.ram_used = m.total - m.avail;
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    s.processes = sys.processes().len() as u32;
    s.uptime_h = System::uptime() as f32 / 3600.0;
    prog.set("Counting startup programs...");
    s.startup_on = crate::pages::startup::scan_fast().iter().filter(|i| i.enabled).count() as u32;
    let disks = Disks::new_with_refreshed_list();
    let sysdrive = util::env("SystemDrive");
    for d in disks.list() {
        if d.mount_point().to_string_lossy().to_lowercase().starts_with(&sysdrive.to_lowercase()) {
            s.c_total = d.total_space();
            s.c_free = d.available_space();
        }
    }
    prog.set("Looking for junk files...");
    s.junk = crate::pages::cleaner::quick_junk_size();
    prog.set("Testing disk speed (64 MB, removed right after)...");
    let (w, r) = disk_test(&std::env::temp_dir());
    s.disk_write_mbs = w;
    s.disk_read_mbs = r;
    prog.set("Reading the last start-up time...");
    if let Ok(v) = ps::list::<BootEv>("Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-Diagnostics-Performance/Operational';Id=100} -MaxEvents 1 | %{ $x=[xml]$_.ToXml(); [pscustomobject]@{Ms=[uint64](($x.Event.EventData.Data|?{$_.Name -eq 'BootTime'}).'#text'); When=$_.TimeCreated.ToString('yyyy-MM-dd HH:mm')} }") {
        if let Some(b) = v.into_iter().next() {
            s.boot_ms = b.ms.filter(|m| *m > 0);
            s.boot_when = b.when.unwrap_or_default();
        }
    }
    s.score = score(&s).0;
    s
}

fn history_file() -> std::path::PathBuf {
    util::data_dir().join("score-history.json")
}
pub fn load_history() -> Vec<Snapshot> {
    std::fs::read_to_string(history_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn save_history(h: &[Snapshot]) {
    if let Ok(s) = serde_json::to_string_pretty(h) {
        let _ = std::fs::write(history_file(), s);
    }
}

#[derive(Default)]
pub struct HomePage {
    job: Job<Snapshot>,
    history: Vec<Snapshot>,
    loaded: bool,
    next_label: String,
    base: Option<usize>,
}

fn gauge(ui: &mut Ui, score: Option<u32>, size: f32) {
    let p = ui::pal(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let c = rect.center() + Vec2::new(0.0, size * 0.06);
    let r = size * 0.42;
    let start = 140f32.to_radians();
    let sweep = 260f32.to_radians();
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        let n = 64;
        (0..=n).map(|i| {
            let a = start + sweep * (from + (to - from) * i as f32 / n as f32);
            c + Vec2::new(a.cos(), a.sin()) * r
        }).collect()
    };
    ui.painter().add(egui::Shape::line(arc(0.0, 1.0), Stroke::new(size * 0.07, p.card2)));
    if let Some(s) = score {
        let col = if s >= 80 { p.good } else if s >= 60 { p.warn } else { p.bad };
        ui.painter().add(egui::Shape::line(arc(0.0, s as f32 / 100.0), Stroke::new(size * 0.07, col)));
        ui.painter().text(c - Vec2::new(0.0, size * 0.04), egui::Align2::CENTER_CENTER, s.to_string(), egui::FontId::new(size * 0.30, egui::FontFamily::Name("semibold".into())), p.text);
        let word = if s >= 85 { "Fast" } else if s >= 70 { "Good" } else if s >= 50 { "Slowed down" } else { "Needs care" };
        ui.painter().text(c + Vec2::new(0.0, size * 0.17), egui::Align2::CENTER_CENTER, word, egui::FontId::proportional(size * 0.075), col);
    } else {
        ui.painter().text(c, egui::Align2::CENTER_CENTER, "—", egui::FontId::proportional(size * 0.25), p.muted);
    }
}

fn row(ui: &mut Ui, label: &str, before: String, after: String, better: Option<bool>) {
    let p = ui::pal(ui);
    ui.label(label);
    ui.label(RichText::new(before).color(p.muted));
    ui.label(after);
    match better {
        Some(true) => ui.label(RichText::new("better").color(p.good)),
        Some(false) => ui.label(RichText::new("worse").color(p.bad)),
        None => ui.label(RichText::new("same").color(p.muted)),
    };
    ui.end_row();
}

fn cmp(a: f64, b: f64, lower_is_better: bool, tol: f64) -> Option<bool> {
    if (a - b).abs() <= tol {
        None
    } else {
        Some((b < a) == lower_is_better)
    }
}

pub fn proof_report(a: &Snapshot, b: &Snapshot) -> String {
    let line = |k: &str, x: String, y: String| format!("<tr><td>{k}</td><td>{x}</td><td><b>{y}</b></td></tr>");
    let boot = |s: &Snapshot| s.boot_ms.map(|m| format!("{:.1} s", m as f64 / 1000.0)).unwrap_or("not measured".into());
    format!(
        "<!DOCTYPE html><html><head><meta charset='utf-8'><title>{app} speed proof</title><style>body{{font-family:Segoe UI,Arial;margin:40px;color:#16202a}}table{{border-collapse:collapse;min-width:560px}}td,th{{border-bottom:1px solid #e0e5ea;padding:8px 14px;text-align:left}}h1{{margin-bottom:4px}}.s{{font-size:42px;font-weight:600;color:#0ea26e}}</style></head><body><h1>{app} speed proof</h1><p>Measured on this PC. Before: {} ({}) &nbsp;·&nbsp; After: {} ({})</p><p class='s'>{} → {}</p><table><tr><th></th><th>Before</th><th>After</th></tr>{}{}{}{}{}{}{}{}</table><p style='color:#66717d'>Made with {app} by Vynoriq.</p></body></html>",
        a.time, a.label, b.time, b.label, a.score, b.score,
        line("Speed score", a.score.to_string(), b.score.to_string()),
        line("Last start-up", boot(a), boot(b)),
        line("RAM in use at rest", format!("{:.0}% ({})", a.ram_pct(), fmt_bytes(a.ram_used)), format!("{:.0}% ({})", b.ram_pct(), fmt_bytes(b.ram_used))),
        line("Processor at rest", format!("{:.1}%", a.cpu_idle_pct), format!("{:.1}%", b.cpu_idle_pct)),
        line("Running processes", a.processes.to_string(), b.processes.to_string()),
        line("Startup programs", a.startup_on.to_string(), b.startup_on.to_string()),
        line("Free on C:", fmt_bytes(a.c_free), fmt_bytes(b.c_free)),
        line("Junk files", fmt_bytes(a.junk), fmt_bytes(b.junk)),
        app = util::APP_NAME
    )
}

impl HomePage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if !self.loaded {
            self.loaded = true;
            self.history = load_history();
            self.next_label = if self.history.is_empty() { "Before".into() } else { "After".into() };
            // first run: measure right away, so the user starts with a baseline
            if self.history.is_empty() {
                self.job.start(&ctx, |p| measure(&p));
            }
        }
        if let Some(mut s) = self.job.poll(&ctx) {
            s.label = if self.next_label.trim().is_empty() { "Check".into() } else { self.next_label.trim().to_string() };
            self.history.push(s);
            save_history(&self.history);
            self.next_label = "After".into();
        }
        let latest = self.history.last().cloned();
        ui::page_header(ui, "Speed score", "Measure first, fix, then measure again. The difference is your proof, from this PC, not a promise.");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui::card_w(ui, 340.0, |ui| {
                    ui.vertical_centered(|ui| {
                        gauge(ui, latest.as_ref().map(|s| s.score), 220.0);
                        if let Some(l) = &latest {
                            ui::small(ui, format!("{} · {}", l.label, l.time));
                        } else {
                            ui::small(ui, "No measurement yet");
                        }
                        ui.add_space(6.0);
                        if self.job.running() {
                            ui::spinner_line(ui, &self.job.progress());
                        } else {
                            ui.horizontal(|ui| {
                                ui.label("Name:");
                                ui.add(egui::TextEdit::singleline(&mut self.next_label).desired_width(110.0));
                                if ui::primary(ui, "Measure now").clicked() {
                                    self.job.start(&ctx, |p| measure(&p));
                                }
                            });
                            ui::small(ui, "Close big programs first, so before and after are measured the same way.");
                        }
                    });
                });
                let rest = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_max_width(rest);
                    if let Some(s) = &latest {
                        let ram = s.ram_pct();
                        let f = s.c_free_pct();
                        let lv = crate::sys::live::get(&ctx);
                        let gpu = lv.gpus.first().map(|g| {
                            let mut v = format!("{:.0}%", g.util.unwrap_or(0.0));
                            if let Some(t) = g.temp {
                                v += &format!("  ·  {t:.0} °C");
                            }
                            (v, Some(if g.temp.unwrap_or(0.0) > 80.0 { Tone::Warn } else { Tone::Good }))
                        });
                        let mut tiles = vec![
                            ("RAM in use", format!("{ram:.0}%  ·  {}", fmt_bytes(s.ram_used)), Some(if ram > 70.0 { Tone::Warn } else { Tone::Good })),
                            ("Processor at rest", format!("{:.1}%", s.cpu_idle_pct), Some(if s.cpu_idle_pct > 15.0 { Tone::Warn } else { Tone::Good })),
                            ("Startup programs", s.startup_on.to_string(), Some(if s.startup_on > 10 { Tone::Warn } else { Tone::Good })),
                            ("Free on C:", format!("{}  ·  {f:.0}%", fmt_bytes(s.c_free)), Some(if f < 10.0 { Tone::Bad } else if f < 20.0 { Tone::Warn } else { Tone::Good })),
                            ("Last start-up", s.boot_ms.map(|m| format!("{:.1} s", m as f32 / 1000.0)).unwrap_or_else(|| if sh.admin { "not recorded".into() } else { "needs admin".into() }), None),
                            ("Running processes", s.processes.to_string(), None),
                            ("Junk files", fmt_bytes(s.junk), Some(if s.junk > 3 << 30 { Tone::Warn } else { Tone::Good })),
                            ("Disk write speed", format!("{:.0} MB/s", s.disk_write_mbs), None),
                        ];
                        if let Some((v, tone)) = gpu {
                            tiles.push(("Graphics card now", v, tone));
                            tiles.push(("Processor now", format!("{:.0}%{}", lv.cpu_total, lv.cpu_ghz.map(|g| format!("  ·  {g:.2} GHz")).unwrap_or_default()), None));
                        }
                        ui::stats(ui, 200.0, tiles);
                    }
                });
            });
            ui.add_space(10.0);
            if let Some(s) = &latest {
                let (_, lost) = score(s);
                ui::card(ui, |ui| {
                    ui::section(ui, "What is slowing this PC down");
                    if lost.is_empty() {
                        ui::status_line(ui, Tone::Good, "Nothing important. This PC is in good shape.");
                    }
                    for (why, pts, page) in lost {
                        ui.horizontal(|ui| {
                            ui::status_line(ui, if pts >= 10 { Tone::Bad } else { Tone::Warn }, &why);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("Fix").clicked() {
                                    sh.goto = Some(page);
                                }
                                ui::small(ui, format!("-{pts} points"));
                            });
                        });
                    }
                });
            }
            ui.add_space(10.0);
            if self.history.len() >= 2 {
                let n = self.history.len();
                let base = self.base.unwrap_or_else(|| self.history.iter().position(|h| h.label.eq_ignore_ascii_case("before")).unwrap_or(0)).min(n - 1);
                let a = self.history[base].clone();
                let b = self.history[n - 1].clone();
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui::section(ui, "Before and after");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Save proof report").clicked() {
                                let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
                                let f = dir.join(format!("{} speed proof {}.html", util::APP_NAME, chrono::Local::now().format("%Y-%m-%d %H%M")));
                                match std::fs::write(&f, proof_report(&a, &b)) {
                                    Ok(()) => {
                                        crate::sys::shell::open(&f.to_string_lossy());
                                        sh.info(format!("Saved: {}", f.display()));
                                    }
                                    Err(e) => sh.info(format!("Could not save: {e}")),
                                }
                            }
                            egui::ComboBox::from_id_salt("base").selected_text(format!("Compare from: {} · {}", a.label, a.time)).show_ui(ui, |ui| {
                                for (i, h) in self.history.iter().enumerate().take(n - 1) {
                                    if ui.selectable_label(i == base, format!("{} · {} · {}", h.label, h.time, h.score)).clicked() {
                                        self.base = Some(i);
                                    }
                                }
                            });
                        });
                    });
                    let p = ui::pal(ui);
                    let d = b.score as i32 - a.score as i32;
                    ui.label(ui::semibold(format!("{} → {}   ({}{d} points)", a.score, b.score, if d >= 0 { "+" } else { "" }), 20.0).color(if d > 0 { p.good } else if d < 0 { p.bad } else { p.text }));
                    egui::Grid::new("cmp").num_columns(4).spacing([28.0, 6.0]).striped(true).show(ui, |ui| {
                        ui.label(RichText::new("").small());
                        ui.label(RichText::new(format!("{} ({})", a.label, a.time)).small().color(p.muted));
                        ui.label(RichText::new(format!("{} ({})", b.label, b.time)).small().color(p.muted));
                        ui.label("");
                        ui.end_row();
                        let bt = |s: &Snapshot| s.boot_ms.map(|m| format!("{:.1} s", m as f64 / 1000.0)).unwrap_or("-".into());
                        let bb = match (a.boot_ms, b.boot_ms) {
                            (Some(x), Some(y)) if a.boot_when != b.boot_when => cmp(x as f64, y as f64, true, 1500.0),
                            _ => None,
                        };
                        row(ui, "Start-up time", bt(&a), bt(&b), bb);
                        row(ui, "RAM in use at rest", format!("{} ({:.0}%)", fmt_bytes(a.ram_used), a.ram_pct()), format!("{} ({:.0}%)", fmt_bytes(b.ram_used), b.ram_pct()), cmp(a.ram_used as f64, b.ram_used as f64, true, 150e6));
                        row(ui, "Processor at rest", format!("{:.1}%", a.cpu_idle_pct), format!("{:.1}%", b.cpu_idle_pct), cmp(a.cpu_idle_pct as f64, b.cpu_idle_pct as f64, true, 1.5));
                        row(ui, "Running processes", a.processes.to_string(), b.processes.to_string(), cmp(a.processes as f64, b.processes as f64, true, 3.0));
                        row(ui, "Startup programs", a.startup_on.to_string(), b.startup_on.to_string(), cmp(a.startup_on as f64, b.startup_on as f64, true, 0.0));
                        row(ui, "Free on C:", fmt_bytes(a.c_free), fmt_bytes(b.c_free), cmp(a.c_free as f64, b.c_free as f64, false, 50e6));
                        row(ui, "Junk files", fmt_bytes(a.junk), fmt_bytes(b.junk), cmp(a.junk as f64, b.junk as f64, true, 20e6));
                    });
                    if a.boot_when == b.boot_when && a.boot_ms.is_some() {
                        ui::small(ui, "Start-up time changes only after a restart. Restart the PC and measure again to see it.");
                    }
                });
            }
            ui.add_space(10.0);
            if !self.history.is_empty() {
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui::section(ui, "All measurements");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Clear history").clicked() {
                                self.history.clear();
                                self.base = None;
                                save_history(&self.history);
                            }
                        });
                    });
                    let p = ui::pal(ui);
                    let w = ui.available_width();
                    let h = 90.0;
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::hover());
                    let pts: Vec<Pos2> = self.history.iter().enumerate().map(|(i, s)| {
                        let x = if self.history.len() == 1 { r.center().x } else { r.left() + 10.0 + (w - 20.0) * i as f32 / (self.history.len() - 1) as f32 };
                        Pos2::new(x, r.bottom() - 8.0 - (h - 16.0) * s.score as f32 / 100.0)
                    }).collect();
                    ui.painter().add(egui::Shape::line(pts.clone(), Stroke::new(2.0, p.accent)));
                    for (pt, s) in pts.iter().zip(&self.history) {
                        ui.painter().circle_filled(*pt, 4.0, p.accent);
                        ui.painter().text(*pt - Vec2::new(0.0, 10.0), egui::Align2::CENTER_BOTTOM, s.score.to_string(), egui::FontId::proportional(11.0), p.muted);
                    }
                    let _ = Color32::TRANSPARENT;
                });
            }
        });
    }
}
