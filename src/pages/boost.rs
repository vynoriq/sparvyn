//! RAM optimizer and Game / Focus mode. Game mode switches the power plan, turns on Windows Game Mode,
//! pauses chosen background apps and frees RAM; one click puts everything back as it was.

use crate::app::Shared;
use crate::journal::Change;
use crate::sys::reg::{self, Hive, RawVal};
use crate::sys::{procs, ps};
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes, Job};
use egui::{RichText, Ui};

#[derive(Clone, Debug)]
pub struct Plan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

pub fn power_plans() -> Vec<Plan> {
    let Ok(out) = ps::exec("powercfg.exe", &["/list"]) else { return vec![] };
    out.lines()
        .filter_map(|l| {
            let i = l.find("GUID:")?;
            let rest = l[i + 5..].trim();
            let guid = rest.split_whitespace().next()?.to_string();
            let name = rest.split('(').nth(1).and_then(|s| s.split(')').next()).unwrap_or("").to_string();
            Some(Plan { guid, name, active: l.trim_end().ends_with('*') })
        })
        .collect()
}

pub const HIGH: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
pub const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";

#[derive(Clone)]
pub struct Cand {
    pub pid: u32,
    pub name: String,
    pub mem: u64,
    pub pick: bool,
}

/// Background apps that are safe to pause during a game: they are not part of Windows,
/// and pausing them only delays their work (sync, updates, chat).
const PAUSE_DEFAULT: &[&str] = &[
    "onedrive.exe", "ms-teams.exe", "teams.exe", "dropbox.exe", "googledrivefs.exe", "adobe desktop service.exe",
    "creative cloud.exe", "ccxprocess.exe", "acrotray.exe", "skype.exe", "spotify.exe", "epicgameslauncher.exe",
    "eadesktop.exe", "ubisoftconnect.exe", "upc.exe", "msedge.exe", "phoneexperiencehost.exe", "widgets.exe",
];
pub const NEVER_PAUSE: &[&str] = &["discord.exe", "steam.exe", "steamwebhelper.exe", "obs64.exe", "nvcontainer.exe", "nvidia app.exe", "claude.exe"];

fn candidates() -> Vec<Cand> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let me = std::process::id();
    let mut m: std::collections::HashMap<String, Cand> = std::collections::HashMap::new();
    for p in sys.processes().values() {
        let n = p.name().to_string_lossy().to_string();
        let ln = n.to_lowercase();
        let exe = p.exe().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if p.pid().as_u32() == me || procs::is_protected(&n) || exe.contains("\\windows\\") || exe.is_empty() || NEVER_PAUSE.contains(&ln.as_str()) {
            continue;
        }
        let e = m.entry(ln.clone()).or_insert(Cand { pid: p.pid().as_u32(), name: n, mem: 0, pick: PAUSE_DEFAULT.contains(&ln.as_str()) });
        e.mem += p.memory();
    }
    let mut v: Vec<Cand> = m.into_values().filter(|c| c.mem > 40 << 20).collect();
    v.sort_by(|a, b| b.pick.cmp(&a.pick).then(b.mem.cmp(&a.mem)));
    v.truncate(24);
    v
}

/// All process ids of a program name (a browser has many).
pub fn pids_of(name: &str) -> Vec<u32> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes().values().filter(|p| p.name().to_string_lossy().eq_ignore_ascii_case(name)).map(|p| p.pid().as_u32()).collect()
}

pub struct FreeResult {
    pub before: u64,
    pub after: u64,
    pub trimmed: u32,
    pub standby: Option<Result<(), String>>,
}

pub fn free_ram(practice: bool) -> FreeResult {
    let before = procs::mem_status().avail;
    if practice {
        return FreeResult { before, after: before, trimmed: 0, standby: None };
    }
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut trimmed = 0;
    for p in sys.processes().values() {
        let n = p.name().to_string_lossy();
        if procs::is_protected(&n) || p.memory() < 30 << 20 {
            continue;
        }
        if procs::trim_working_set(p.pid().as_u32()).is_ok() {
            trimmed += 1;
        }
    }
    let standby = crate::sys::shell::is_admin().then(procs::purge_standby_list);
    std::thread::sleep(std::time::Duration::from_millis(800));
    FreeResult { before, after: procs::mem_status().avail, trimmed, standby }
}

#[derive(Default)]
pub struct BoostPage {
    loaded: bool,
    plans: Vec<Plan>,
    cands: Vec<Cand>,
    use_plan: bool,
    use_gamemode: bool,
    use_pause: bool,
    use_free: bool,
    free: Job<FreeResult>,
    last_free: Option<String>,
    top: Vec<(String, u64)>,
    refresh_at: f64,
}

impl BoostPage {
    fn reload(&mut self) {
        self.plans = power_plans();
        self.cands = candidates();
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let mut m: std::collections::HashMap<String, u64> = Default::default();
        for p in sys.processes().values() {
            *m.entry(p.name().to_string_lossy().to_string()).or_default() += p.memory();
        }
        let mut v: Vec<(String, u64)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.truncate(8);
        self.top = v;
    }

    fn active_game_mode(sh: &Shared) -> Option<(u64, String)> {
        let j = sh.journal.lock().ok()?;
        j.active().filter(|e| e.area == "Game mode").last().map(|e| (e.id, e.time.clone()))
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        if !self.loaded {
            self.loaded = true;
            self.use_plan = true;
            self.use_gamemode = true;
            self.use_pause = true;
            self.use_free = true;
            self.reload();
        }
        if now > self.refresh_at {
            self.refresh_at = now + 5.0;
            if !self.free.running() && self.loaded {
                let mut sys = sysinfo::System::new();
                sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                let mut m: std::collections::HashMap<String, u64> = Default::default();
                for p in sys.processes().values() {
                    *m.entry(p.name().to_string_lossy().to_string()).or_default() += p.memory();
                }
                let mut v: Vec<(String, u64)> = m.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                v.truncate(8);
                self.top = v;
            }
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
        if let Some(r) = self.free.poll(&ctx) {
            let gained = r.after as i64 - r.before as i64;
            let mut lines = vec![if util::dry_run() {
                "Practice mode: RAM was not touched.".to_string()
            } else {
                format!("Free RAM: {} → {} ({}{})", fmt_bytes(r.before), fmt_bytes(r.after), if gained >= 0 { "+" } else { "-" }, fmt_bytes(gained.unsigned_abs()))
            }];
            if r.trimmed > 0 {
                lines.push(format!("Asked {} programs to give back unused memory.", r.trimmed));
            }
            match r.standby {
                Some(Ok(())) => lines.push("Cleared the standby cache.".into()),
                Some(Err(e)) => lines.push(format!("Standby cache: {e}")),
                None => {}
            }
            self.last_free = Some(lines[0].clone());
            sh.toast(Tone::Good, lines);
        }
        let m = procs::mem_status();
        ui::page_header(ui, "RAM & Game mode", "Free memory when the PC feels heavy, and give a game or focused work the whole PC, then put everything back with one click.");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let half = (ui.available_width() - 12.0) / 2.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui::card(ui, |ui| {
                        ui::section(ui, "Memory");
                        let p = ui::pal(ui);
                        let used = m.total - m.avail;
                        ui.label(ui::semibold(format!("{}% in use", m.load_pct), 26.0).color(if m.load_pct > 85 { p.bad } else if m.load_pct > 70 { p.warn } else { p.good }));
                        ui::bar(ui, m.load_pct as f32 / 100.0, half - 40.0, if m.load_pct > 85 { p.bad } else { p.accent });
                        ui::small(ui, format!("{} used, {} free of {}", fmt_bytes(used), fmt_bytes(m.avail), fmt_bytes(m.total)));
                        ui::small(ui, format!("Committed (RAM + page file): {} of {}", fmt_bytes(m.commit_total), fmt_bytes(m.commit_limit)));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if self.free.running() {
                                ui::spinner_line(ui, "Freeing RAM...");
                            } else if ui::primary(ui, "Free up RAM").clicked() {
                                let pr = util::dry_run();
                                self.free.start(&ctx, move |_| free_ram(pr));
                            }
                        });
                        if let Some(l) = &self.last_free {
                            ui::small(ui, format!("Last time: {l}"));
                        }
                        ui::small(ui, "Programs keep running. Windows moves their unused memory out of RAM and clears its file cache. The real long-term fix is fewer programs at startup.");
                        if !sh.admin {
                            ui::small(ui, "As administrator the standby cache is cleared too.");
                        }
                    });
                    ui.add_space(8.0);
                    ui::card(ui, |ui| {
                        ui::section(ui, "Biggest memory users");
                        let p = ui::pal(ui);
                        let max = self.top.first().map(|t| t.1).unwrap_or(1).max(1);
                        for (n, b) in &self.top {
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(egui::vec2(170.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.set_width(170.0);
                                    ui.add(egui::Label::new(n.as_str()).truncate());
                                });
                                ui::bar(ui, *b as f32 / max as f32, half - 290.0, p.info);
                                ui.label(RichText::new(fmt_bytes(*b)).small());
                            });
                        }
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(half);
                    self.game_mode(ui, sh, &ctx);
                });
            });
        });
    }

    fn game_mode(&mut self, ui: &mut Ui, sh: &mut Shared, ctx: &egui::Context) {
        let active = Self::active_game_mode(sh);
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(ui::icon(ui::ic::GAME, 20.0));
                ui::section(ui, "Game / Focus mode");
                if active.is_some() {
                    ui::pill(ui, "ON", Tone::Good);
                }
            });
            if let Some((id, since)) = &active {
                ui::status_line(ui, Tone::Good, &format!("On since {since}. Background apps are paused until you stop it."));
                ui.add_space(6.0);
                if ui::primary(ui, "Stop and put everything back").clicked() {
                    sh.undo(ctx, *id);
                }
                return;
            }
            let p = ui::pal(ui);
            let cur = self.plans.iter().find(|p| p.active).cloned();
            let target = self.plans.iter().find(|p| p.guid == ULTIMATE).or_else(|| self.plans.iter().find(|p| p.guid == HIGH)).cloned();
            let same = matches!((&target, &cur), (Some(t), Some(c)) if t.guid == c.guid);
            ui.add_enabled_ui(target.is_some() && !same, |ui| {
                ui.checkbox(&mut self.use_plan, match (&target, &cur) {
                    (Some(t), Some(_)) if same => format!("Power plan: already {}", t.name),
                    (Some(t), Some(c)) => format!("Power plan: {} → {}", c.name, t.name),
                    _ => "Power plan: High performance (not available on this PC)".into(),
                });
            });
            ui.checkbox(&mut self.use_gamemode, "Turn on Windows Game Mode");
            ui.checkbox(&mut self.use_free, "Free up RAM when starting");
            ui.checkbox(&mut self.use_pause, "Pause these background apps:");
            if self.use_pause {
                ui.indent("cands", |ui| {
                    if self.cands.is_empty() {
                        ui::small(ui, "No big background apps are running.");
                    }
                    for c in &mut self.cands {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.pick, &c.name);
                            ui.label(RichText::new(fmt_bytes(c.mem)).small().color(p.muted));
                        });
                    }
                    if ui.small_button("Refresh list").clicked() {
                        self.cands = candidates();
                    }
                    ui::small(ui, "Paused apps stay open but do nothing until Game mode stops. Don't pause the app you want to use, or voice chat.");
                });
            }
            ui.add_space(6.0);
            if ui::primary(ui, "Start Game mode").clicked() {
                let mut changes = Vec::new();
                if self.use_plan {
                    if let (Some(t), Some(c)) = (&target, &cur) {
                        if t.guid != c.guid {
                            changes.push(Change::PowerPlan { old: c.guid.clone(), new: t.guid.clone(), label: t.name.clone() });
                        }
                    }
                }
                if self.use_gamemode {
                    let path = "Software\\Microsoft\\GameBar";
                    let old = reg::read(Hive::Hkcu, path, "AutoGameModeEnabled");
                    if old.as_ref().and_then(|v| v.as_u32()) != Some(1) {
                        changes.push(Change::Reg { hive: Hive::Hkcu, path: path.into(), name: "AutoGameModeEnabled".into(), old, new: Some(RawVal::dword(1)) });
                    }
                }
                if self.use_pause {
                    for c in self.cands.iter().filter(|c| c.pick) {
                        for pid in pids_of(&c.name) {
                            changes.push(Change::Suspend { pid, name: c.name.clone() });
                        }
                    }
                }
                if self.use_free {
                    let pr = util::dry_run();
                    self.free.start(ctx, move |_| free_ram(pr));
                }
                if changes.is_empty() {
                    sh.info("Nothing to change: the PC is already set up for games.");
                } else {
                    sh.apply(ctx, "Game mode", "Game mode", changes, false);
                }
            }
        });
        ui.add_space(8.0);
        ui::card(ui, |ui| {
            ui::section(ui, "Power plans on this PC");
            for pl in &self.plans {
                ui.horizontal(|ui| {
                    ui.label(&pl.name);
                    if pl.active {
                        ui::pill(ui, "Active", Tone::Good);
                    }
                });
            }
            ui::small(ui, "Game mode switches the plan only while it runs.");
        });
    }
}
