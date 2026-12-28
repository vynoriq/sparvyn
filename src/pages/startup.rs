//! Startup manager: Run keys, Startup folders, scheduled tasks and auto-start services.
//! Turning an item off uses the same "StartupApproved" switch Windows Task Manager uses,
//! so the item stays in place and can be turned back on at any time.

use crate::app::Shared;
use crate::journal::Change;
use crate::sys::reg::{self, Hive, RawVal};
use crate::sys::ps;
use crate::ui::{self, Tone};
use crate::util::{self, Job};
use egui::{RichText, Ui};
use serde::Deserialize;

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_WOW: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Run,
    Folder,
    Task,
    Service,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Run => "Registry",
            Kind::Folder => "Startup folder",
            Kind::Task => "Scheduled task",
            Kind::Service => "Service",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Impact {
    High,
    Medium,
    Low,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
    pub command: String,
    pub location: String,
    pub enabled: bool,
    pub impact: Impact,
    pub needs_admin: bool,
    pub size: u64,
    // how to switch it
    hive: Hive,
    approved_key: String,
    value_name: String,
    task_path: String,
    delayed: bool,
}

const HEAVY: &[&str] = &[
    "teams", "onedrive", "steam", "epicgames", "discord", "spotify", "adobe", "creative cloud", "dropbox", "googledrive",
    "skype", "zoom", "msedge", "opera", "battle.net", "origin", "eadesktop", "ubisoft", "broadcast", "razer", "armourycrate",
    "icue", "wallpaper", "whatsapp", "telegram", "slack", "docker", "lghub", "nahimic", "outlook", "ollama", "lmstudio",
];

/// Task names such as "OneDrive Startup Task-S-1-5-21-..." carry the account's ID; show them without it.
fn show_name(n: &str) -> &str {
    match n.find("-S-1-5-") {
        Some(k) => n[..k].trim_end(),
        None => n,
    }
}

fn guess_impact(name: &str, exe: &str) -> (Impact, u64) {
    let size = std::fs::metadata(exe).map(|m| m.len()).unwrap_or(0);
    let hay = format!("{} {}", name, exe).to_lowercase();
    let imp = if HEAVY.iter().any(|h| hay.contains(h)) || size > 60 << 20 {
        Impact::High
    } else if size > 8 << 20 {
        Impact::Medium
    } else if size > 0 {
        Impact::Low
    } else {
        Impact::Unknown
    };
    (imp, size)
}

fn approved_enabled(h: Hive, key: &str, name: &str) -> bool {
    match reg::read(h, &format!("{APPROVED}\\{key}"), name) {
        Some(v) if !v.bytes.is_empty() => v.bytes[0] & 1 == 0,
        _ => true,
    }
}

fn filetime_now() -> [u8; 8] {
    // 100 ns ticks since 1601
    let secs = chrono::Utc::now().timestamp() + 11_644_473_600;
    ((secs as u64) * 10_000_000).to_le_bytes()
}

/// Registry and Startup-folder entries only: quick, no PowerShell. Used by the speed score too.
pub fn scan_fast() -> Vec<Item> {
    let mut out = Vec::new();
    for (h, path, key, needs_admin) in [
        (Hive::Hkcu, RUN, "Run", false),
        (Hive::Hklm, RUN, "Run", true),
        (Hive::Hklm, RUN_WOW, "Run32", true),
    ] {
        for (name, v) in reg::values(h, path) {
            if name.is_empty() {
                continue;
            }
            let cmd = v.as_string().unwrap_or_default();
            let exe = util::exe_from_command(&cmd);
            let (impact, size) = guess_impact(&name, &exe);
            out.push(Item {
                kind: Kind::Run,
                enabled: approved_enabled(h, key, &name),
                location: format!("{}\\{}", h.label(), path),
                command: cmd,
                name: name.clone(),
                impact,
                size,
                needs_admin,
                hive: h,
                approved_key: key.into(),
                value_name: name,
                task_path: String::new(),
                delayed: false,
            });
        }
    }
    let user = std::path::PathBuf::from(util::env("APPDATA")).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
    let common = std::path::PathBuf::from(util::env("ProgramData")).join("Microsoft\\Windows\\Start Menu\\Programs\\StartUp");
    for (h, dir, needs_admin) in [(Hive::Hkcu, user, false), (Hive::Hklm, common, true)] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().to_string();
            if file.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = e.path().to_string_lossy().to_string();
            let (impact, size) = guess_impact(&file, &full);
            out.push(Item {
                kind: Kind::Folder,
                enabled: approved_enabled(h, "StartupFolder", &file),
                name: file.trim_end_matches(".lnk").to_string(),
                command: full,
                location: dir.to_string_lossy().to_string(),
                impact: if impact == Impact::Low { Impact::Unknown } else { impact },
                size,
                needs_admin,
                hive: h,
                approved_key: "StartupFolder".into(),
                value_name: file,
                task_path: String::new(),
                delayed: false,
            });
        }
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PsTask {
    path: Option<String>,
    name: Option<String>,
    state: Option<String>,
    exec: Option<String>,
    trig: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PsSvc {
    name: Option<String>,
    display_name: Option<String>,
    state: Option<String>,
    path_name: Option<String>,
    delayed_auto_start: Option<bool>,
}

pub fn scan_all() -> (Vec<Item>, Vec<String>) {
    let mut items = scan_fast();
    let mut errs = Vec::new();
    let tasks: Result<Vec<PsTask>, String> = ps::list(
        "Get-ScheduledTask | ?{$_.TaskPath -notlike '\\Microsoft\\*'} | %{ [pscustomobject]@{Path=$_.TaskPath;Name=$_.TaskName;State=\"$($_.State)\";Exec=(($_.Actions|%{\"$($_.Execute) $($_.Arguments)\".Trim()}) -join ' | ');Trig=(($_.Triggers|%{$_.CimClass.CimClassName -replace 'MSFT_Task','' -replace 'Trigger',''}) -join ', ')} }",
    );
    match tasks {
        Ok(ts) => {
            for t in ts {
                let exec = t.exec.unwrap_or_default();
                let exe = util::exe_from_command(&exec);
                let name = t.name.unwrap_or_default();
                let (impact, size) = guess_impact(&name, &exe);
                let trig = t.trig.unwrap_or_default();
                // tasks that only run on a timer matter less at sign-in
                let at_start = trig.contains("Logon") || trig.contains("Boot");
                items.push(Item {
                    kind: Kind::Task,
                    enabled: t.state.as_deref() != Some("Disabled"),
                    command: exec,
                    location: format!("Task Scheduler{}  ·  runs: {}", t.path.clone().unwrap_or_default(), if trig.is_empty() { "on demand".into() } else { trig.clone() }),
                    impact: if at_start { impact } else { Impact::Low.max(impact) },
                    size,
                    needs_admin: false,
                    hive: Hive::Hkcu,
                    approved_key: String::new(),
                    value_name: String::new(),
                    task_path: t.path.unwrap_or_default(),
                    delayed: false,
                    name,
                });
            }
        }
        Err(e) => errs.push(format!("Scheduled tasks: {e}")),
    }
    let svcs: Result<Vec<PsSvc>, String> = ps::list(
        "Get-CimInstance Win32_Service -Filter \"StartMode='Auto'\" | select Name,DisplayName,State,PathName,DelayedAutoStart",
    );
    match svcs {
        Ok(ss) => {
            for s in ss {
                let path = s.path_name.unwrap_or_default();
                let lower = path.to_lowercase();
                // Windows' own services stay out of the list: switching them off is not a speed fix.
                if lower.contains("\\windows\\") || lower.is_empty() {
                    continue;
                }
                let exe = util::exe_from_command(&path);
                let name = s.name.unwrap_or_default();
                let (impact, size) = guess_impact(&name, &exe);
                items.push(Item {
                    kind: Kind::Service,
                    enabled: true,
                    command: path,
                    location: format!("Service \"{name}\" · {}", s.state.unwrap_or_default()),
                    name: s.display_name.unwrap_or_else(|| name.clone()),
                    impact: if impact == Impact::High { Impact::Medium } else { impact },
                    size,
                    needs_admin: true,
                    hive: Hive::Hklm,
                    approved_key: String::new(),
                    value_name: name,
                    task_path: String::new(),
                    delayed: s.delayed_auto_start.unwrap_or(false),
                });
            }
        }
        Err(e) => errs.push(format!("Services: {e}")),
    }
    // also auto-start services that were already set to manual by us stay visible through the undo center
    items.sort_by(|a, b| b.enabled.cmp(&a.enabled).then(a.impact.cmp(&b.impact)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    (items, errs)
}

/// The change that turns one item on or off.
pub fn toggle_change(it: &Item, enable: bool) -> Vec<Change> {
    match it.kind {
        Kind::Run | Kind::Folder => {
            let key = format!("{APPROVED}\\{}", it.approved_key);
            let old = reg::read(it.hive, &key, &it.value_name);
            let mut b = vec![if enable { 2u8 } else { 3u8 }, 0, 0, 0];
            b.extend_from_slice(&if enable { [0u8; 8] } else { filetime_now() });
            vec![Change::Reg { hive: it.hive, path: key, name: it.value_name.clone(), old, new: Some(RawVal::binary(b)) }]
        }
        Kind::Task => vec![Change::Task { path: it.task_path.clone(), name: it.name.clone(), enable }],
        Kind::Service => {
            let key = format!("SYSTEM\\CurrentControlSet\\Services\\{}", it.value_name);
            let old = reg::read(Hive::Hklm, &key, "Start");
            vec![Change::Reg { hive: Hive::Hklm, path: key, name: "Start".into(), old, new: Some(RawVal::dword(if enable { 2 } else { 3 })) }]
        }
    }
}

fn delay_change(it: &Item) -> Vec<Change> {
    let key = format!("SYSTEM\\CurrentControlSet\\Services\\{}", it.value_name);
    let old = reg::read(Hive::Hklm, &key, "DelayedAutostart");
    vec![Change::Reg { hive: Hive::Hklm, path: key, name: "DelayedAutostart".into(), old, new: Some(RawVal::dword(1)) }]
}

#[derive(Default)]
pub struct StartupPage {
    job: Job<(Vec<Item>, Vec<String>)>,
    items: Vec<Item>,
    errs: Vec<String>,
    loaded: bool,
    seen_gen: u64,
    filter: String,
    show: Option<Kind>,
}

impl StartupPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if (!self.loaded || self.seen_gen != sh.gen()) && !self.job.running() {
            self.loaded = true;
            self.seen_gen = sh.gen();
            self.job.start(&ctx, |_| scan_all());
        }
        if let Some((i, e)) = self.job.poll(&ctx) {
            self.items = i;
            self.errs = e;
        }
        ui::page_header(ui, "Startup", "Programs that start with Windows slow down sign-in and use RAM all day. Turn off what you don't need right away; nothing is deleted.");
        let on = self.items.iter().filter(|i| i.enabled).count();
        let high = self.items.iter().filter(|i| i.enabled && i.impact == Impact::High).count();
        ui.horizontal(|ui| {
            ui::stat(ui, "Turned on", &on.to_string(), None);
            ui::stat(ui, "Start at sign-in", &self.items.iter().filter(|i| i.enabled && matches!(i.kind, Kind::Run | Kind::Folder)).count().to_string(), None);
            ui::stat(ui, "High impact, still on", &high.to_string(), Some(if high > 0 { Tone::Warn } else { Tone::Good }));
            ui::stat(ui, "Turned off", &(self.items.len() - on).to_string(), Some(Tone::Muted));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter by name").desired_width(220.0));
            for (k, l) in [(None, "All"), (Some(Kind::Run), "Registry"), (Some(Kind::Folder), "Folders"), (Some(Kind::Task), "Tasks"), (Some(Kind::Service), "Services")] {
                if ui.selectable_label(self.show == k, l).clicked() {
                    self.show = k;
                }
            }
            if self.job.running() {
                ui.spinner();
            } else if ui.button("Refresh").clicked() {
                self.loaded = false;
            }
        });
        for e in &self.errs {
            ui::status_line(ui, Tone::Warn, e);
        }
        ui.add_space(6.0);
        let f = self.filter.to_lowercase();
        let mut act: Option<(usize, u8)> = None;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            for (idx, it) in self.items.iter().enumerate() {
                if self.show.is_some() && self.show != Some(it.kind) {
                    continue;
                }
                if !f.is_empty() && !it.name.to_lowercase().contains(&f) && !it.command.to_lowercase().contains(&f) {
                    continue;
                }
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 260.0);
                            ui.horizontal(|ui| {
                                ui.label(ui::semibold(show_name(&it.name), 15.0).color(if it.enabled { p.text } else { p.muted }));
                                match it.impact {
                                    Impact::High => ui::pill(ui, "High impact", Tone::Bad),
                                    Impact::Medium => ui::pill(ui, "Medium impact", Tone::Warn),
                                    Impact::Low => ui::pill(ui, "Low impact", Tone::Good),
                                    Impact::Unknown => ui::pill(ui, "Impact unknown", Tone::Muted),
                                }
                                ui::pill(ui, it.kind.label(), Tone::Info);
                                if it.delayed {
                                    ui::pill(ui, "Delayed start", Tone::Muted);
                                }
                                if !it.enabled {
                                    ui::pill(ui, "Off", Tone::Muted);
                                }
                            });
                            ui.label(RichText::new(&it.command).small().color(p.muted)).on_hover_text(&it.location);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let locked = it.needs_admin && !sh.admin;
                            ui.add_enabled_ui(!locked, |ui| {
                                if it.enabled {
                                    if ui::secondary(ui, "Turn off").clicked() {
                                        act = Some((idx, 0));
                                    }
                                    if it.kind == Kind::Service && !it.delayed && ui.button("Delay").on_hover_text("Start it a little after sign-in instead of during it").clicked() {
                                        act = Some((idx, 2));
                                    }
                                } else if ui.button("Turn on").clicked() {
                                    act = Some((idx, 1));
                                }
                            });
                            if locked {
                                ui::pill(ui, "Needs admin", Tone::Muted);
                            }
                            if ui.small_button("Folder").on_hover_text("Show the program in Explorer").clicked() {
                                let exe = util::exe_from_command(&it.command);
                                crate::sys::shell::reveal(&exe);
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
            if self.items.is_empty() && self.job.running() {
                ui::spinner_line(ui, "Reading startup programs, tasks and services...");
            }
        });
        if let Some((i, a)) = act {
            let it = self.items[i].clone();
            let ctx = ui.ctx().clone();
            match a {
                0 => sh.apply(&ctx, "Startup", &format!("Turn off {} at startup", show_name(&it.name)), toggle_change(&it, false), it.kind == Kind::Service),
                1 => sh.apply(&ctx, "Startup", &format!("Turn on {} at startup", show_name(&it.name)), toggle_change(&it, true), false),
                _ => sh.apply(&ctx, "Startup", &format!("Delay {} at startup", show_name(&it.name)), delay_change(&it), false),
            }
        }
    }
}
