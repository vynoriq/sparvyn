//! Advanced task manager: processor, memory, disk and GPU use per program, a process tree,
//! open network connections and listening ports, and "end task" for a whole program tree.

use crate::app::Shared;
use crate::sys::{gpu::GpuSampler, net, procs};
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes};
use egui::{RichText, Ui};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Row {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: String,
    pub cpu: f32,
    pub mem: u64,
    pub disk: u64,
    pub gpu: f32,
    pub conns: u32,
    pub listen: Vec<u16>,
}

#[derive(Clone, Default)]
pub struct Snap {
    pub rows: Vec<Row>,
    pub conns: Vec<net::Conn>,
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub cores: usize,
    pub when: f64,
}

fn sampler(visible: Arc<AtomicBool>, out: Arc<Mutex<Snap>>, ctx: egui::Context) {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
    let mut sys = System::new_with_specifics(RefreshKind::nothing());
    let mut gpu = GpuSampler::new();
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage().with_exe(UpdateKind::OnlyIfNotSet);
    let mut last = std::time::Instant::now();
    loop {
        if !visible.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(300));
            continue;
        }
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        sys.refresh_cpu_usage();
        let dt = last.elapsed().as_secs_f32().max(0.2);
        last = std::time::Instant::now();
        let g = gpu.as_mut().map(|g| g.sample()).unwrap_or_default();
        let conns = net::connections();
        let mut per: HashMap<u32, (u32, Vec<u16>)> = HashMap::new();
        for c in &conns {
            let e = per.entry(c.pid).or_default();
            if c.state == "Connected" {
                e.0 += 1;
            }
            if c.state == "Listening" && !e.1.contains(&c.local_port) {
                e.1.push(c.local_port);
            }
        }
        let cores = sys.cpus().len().max(1);
        let rows: Vec<Row> = sys
            .processes()
            .values()
            .map(|p| {
                let pid = p.pid().as_u32();
                let d = p.disk_usage();
                let (cn, ls) = per.get(&pid).cloned().unwrap_or_default();
                Row {
                    pid,
                    ppid: p.parent().map(|x| x.as_u32()).unwrap_or(0),
                    name: p.name().to_string_lossy().to_string(),
                    exe: p.exe().map(|e| e.to_string_lossy().to_string()).unwrap_or_default(),
                    cpu: p.cpu_usage() / cores as f32,
                    mem: p.memory(),
                    disk: ((d.read_bytes + d.written_bytes) as f32 / dt) as u64,
                    gpu: g.get(&pid).copied().unwrap_or(0.0),
                    conns: cn,
                    listen: ls,
                }
            })
            .collect();
        let m = procs::mem_status();
        {
            let mut o = out.lock().unwrap();
            *o = Snap { rows, conns, cpu: sys.global_cpu_usage(), mem_used: m.total - m.avail, mem_total: m.total, cores, when: 0.0 };
        }
        ctx.request_repaint();
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Col {
    Name,
    #[default]
    Cpu,
    Mem,
    Disk,
    Gpu,
    Net,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Programs,
    Network,
}

#[derive(Default)]
pub struct TasksPage {
    started: bool,
    visible: Arc<AtomicBool>,
    snap: Arc<Mutex<Snap>>,
    sort: Col,
    group: bool,
    filter: String,
    selected: Option<u32>,
    tab: Tab,
    confirm: Option<(u32, String, bool)>,
    only_public: bool,
}

impl TasksPage {
    pub fn set_visible(&self, v: bool) {
        self.visible.store(v, Ordering::Relaxed);
    }

    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.started = true;
            self.group = true;
            self.only_public = true;
            self.visible.store(true, Ordering::Relaxed);
            let (v, s, c) = (self.visible.clone(), self.snap.clone(), ctx.clone());
            std::thread::spawn(move || sampler(v, s, c));
        }
        let snap = self.snap.lock().unwrap().clone();
        ui::page_header(ui, "Task manager", "What is using your processor, memory, disk, graphics card and network right now. Updates every 1.5 seconds.");
        let gpu_total: f32 = snap.rows.iter().map(|r| r.gpu).fold(0.0, f32::max);
        let mp = if snap.mem_total > 0 { snap.mem_used as f32 * 100.0 / snap.mem_total as f32 } else { 0.0 };
        ui::stats(ui, 170.0, vec![
            ("Processor", format!("{:.0}%", snap.cpu), Some(if snap.cpu > 80.0 { Tone::Warn } else { Tone::Good })),
            ("Memory", format!("{mp:.0}%  ·  {}", fmt_bytes(snap.mem_used)), Some(if mp > 85.0 { Tone::Warn } else { Tone::Good })),
            ("Busiest GPU use", format!("{gpu_total:.0}%"), None),
            ("Processes", snap.rows.len().to_string(), None),
            ("Internet connections", snap.conns.iter().filter(|c| c.remote_public).count().to_string(), None),
        ]);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.selectable_label(self.tab == Tab::Programs, "Programs").clicked() {
                self.tab = Tab::Programs;
            }
            if ui.selectable_label(self.tab == Tab::Network, "Network and ports").clicked() {
                self.tab = Tab::Network;
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(200.0));
            if self.tab == Tab::Programs {
                ui.checkbox(&mut self.group, "Group by program");
            } else {
                ui.checkbox(&mut self.only_public, "Only internet (hide local)");
            }
        });
        ui.add_space(4.0);
        let names: HashMap<u32, String> = snap.rows.iter().map(|r| (r.pid, r.name.clone())).collect();
        match self.tab {
            Tab::Programs => self.programs(ui, &snap),
            Tab::Network => self.network(ui, &snap, &names),
        }
        self.dialog(&ctx, sh, &snap);
    }

    fn programs(&mut self, ui: &mut Ui, snap: &Snap) {
        let f = self.filter.to_lowercase();
        // group by program name (like Task Manager's "Apps") or flat
        let mut rows: Vec<(Row, u32)> = if self.group {
            let mut m: HashMap<String, (Row, u32)> = HashMap::new();
            for r in &snap.rows {
                let e = m.entry(r.name.to_lowercase()).or_insert_with(|| (Row { name: r.name.clone(), exe: r.exe.clone(), pid: r.pid, ppid: r.ppid, ..Default::default() }, 0));
                e.0.cpu += r.cpu;
                e.0.mem += r.mem;
                e.0.disk += r.disk;
                e.0.gpu = e.0.gpu.max(r.gpu);
                e.0.conns += r.conns;
                e.0.listen.extend(&r.listen);
                e.1 += 1;
            }
            m.into_values().collect()
        } else {
            snap.rows.iter().map(|r| (r.clone(), 1)).collect()
        };
        rows.retain(|(r, _)| f.is_empty() || r.name.to_lowercase().contains(&f) || r.exe.to_lowercase().contains(&f) || r.pid.to_string() == f);
        match self.sort {
            Col::Name => rows.sort_by(|a, b| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase())),
            Col::Cpu => rows.sort_by(|a, b| b.0.cpu.total_cmp(&a.0.cpu)),
            Col::Mem => rows.sort_by(|a, b| b.0.mem.cmp(&a.0.mem)),
            Col::Disk => rows.sort_by(|a, b| b.0.disk.cmp(&a.0.disk)),
            Col::Gpu => rows.sort_by(|a, b| b.0.gpu.total_cmp(&a.0.gpu)),
            Col::Net => rows.sort_by(|a, b| b.0.conns.cmp(&a.0.conns)),
        }
        let p = ui::pal(ui);
        let total_w = ui.available_width();
        let detail_w = 300.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(total_w - detail_w - 14.0);
                egui::ScrollArea::vertical().id_salt("procs").auto_shrink([false; 2]).show(ui, |ui| {
                    egui::Grid::new("pg").num_columns(6).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                        for (c, l) in [(Col::Name, "Name"), (Col::Cpu, "Processor"), (Col::Mem, "Memory"), (Col::Disk, "Disk"), (Col::Gpu, "GPU"), (Col::Net, "Connections")] {
                            let t = if self.sort == c { RichText::new(format!("{l} ↓")).color(p.accent).small() } else { RichText::new(l).color(p.muted).small() };
                            if ui.add(egui::Label::new(t).sense(egui::Sense::click())).clicked() {
                                self.sort = c;
                            }
                        }
                        ui.end_row();
                        for (r, n) in rows.iter().take(400) {
                            let sel = self.selected == Some(r.pid);
                            let label = if *n > 1 { format!("{}  ({n})", r.name) } else { r.name.clone() };
                            if ui.allocate_ui_with_layout(egui::vec2(280.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.set_min_width(280.0); ui.add(egui::Label::new(RichText::new(label).color(if sel { p.accent } else { p.text })).truncate().sense(egui::Sense::click())) }).inner.clicked() {
                                self.selected = Some(r.pid);
                            }
                            let heat = |v: f32| if v > 50.0 { p.bad } else if v > 15.0 { p.warn } else { p.text };
                            ui.label(RichText::new(format!("{:.1}%", r.cpu)).color(heat(r.cpu)));
                            ui.label(fmt_bytes(r.mem));
                            ui.label(if r.disk > 0 { format!("{}/s", fmt_bytes(r.disk)) } else { "0".into() });
                            ui.label(RichText::new(format!("{:.0}%", r.gpu)).color(heat(r.gpu)));
                            ui.label(if r.conns > 0 { r.conns.to_string() } else { String::new() });
                            ui.end_row();
                        }
                    });
                });
            });
            ui.vertical(|ui| {
                ui.set_width(detail_w);
                self.details(ui, snap);
            });
        });
    }

    fn details(&mut self, ui: &mut Ui, snap: &Snap) {
        let Some(pid) = self.selected else {
            ui::card(ui, |ui| ui::muted(ui, "Click a program to see its details."));
            return;
        };
        let Some(r) = snap.rows.iter().find(|r| r.pid == pid).cloned() else {
            ui::card(ui, |ui| ui::muted(ui, "This program has closed."));
            return;
        };
        let kids = descendants(snap, pid);
        ui::card(ui, |ui| {
            ui.label(ui::semibold(&r.name, 16.0));
            ui::small(ui, format!("Process {}  ·  started by {}", r.pid, snap.rows.iter().find(|x| x.pid == r.ppid).map(|x| x.name.as_str()).unwrap_or("Windows")));
            if !r.exe.is_empty() {
                ui.add(egui::Label::new(RichText::new(&r.exe).small()).wrap());
            }
            ui.add_space(4.0);
            ui.label(format!("Processor {:.1}%  ·  Memory {}", r.cpu, fmt_bytes(r.mem)));
            ui.label(format!("GPU {:.0}%  ·  Disk {}/s", r.gpu, fmt_bytes(r.disk)));
            if !r.listen.is_empty() {
                let mut ports = r.listen.clone();
                ports.sort();
                ui.label(format!("Listening on ports: {}", ports.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")));
            }
            if !kids.is_empty() {
                ui::small(ui, format!("It started {} other process{}.", kids.len(), if kids.len() == 1 { "" } else { "es" }));
            }
            ui.add_space(6.0);
            let protected = procs::is_protected(&r.name) || r.pid <= 4;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!protected, egui::Button::new("End task")).clicked() {
                    self.confirm = Some((pid, r.name.clone(), false));
                }
                if !kids.is_empty() && ui.add_enabled(!protected, egui::Button::new("End task tree")).clicked() {
                    self.confirm = Some((pid, r.name.clone(), true));
                }
                if !r.exe.is_empty() && ui.button("File location").clicked() {
                    crate::sys::shell::reveal(&r.exe);
                }
            });
            if protected {
                ui::small(ui, "This is part of Windows, so it cannot be ended here.");
            }
        });
        let mine: Vec<&net::Conn> = snap.conns.iter().filter(|c| c.pid == pid && c.state == "Connected").take(12).collect();
        if !mine.is_empty() {
            ui.add_space(6.0);
            ui::card(ui, |ui| {
                ui::section(ui, "Connected to");
                for c in mine {
                    ui.label(RichText::new(format!("{}:{}", c.remote, c.remote_port)).small().monospace());
                }
            });
        }
    }

    fn network(&mut self, ui: &mut Ui, snap: &Snap, names: &HashMap<u32, String>) {
        let p = ui::pal(ui);
        let f = self.filter.to_lowercase();
        let mut list: Vec<&net::Conn> = snap
            .conns
            .iter()
            .filter(|c| c.state == "Connected" || c.state == "Listening")
            .filter(|c| !self.only_public || c.remote_public || c.listening_public)
            .filter(|c| f.is_empty() || names.get(&c.pid).is_some_and(|n| n.to_lowercase().contains(&f)) || c.remote.contains(&f) || c.local_port.to_string() == f)
            .collect();
        list.sort_by(|a, b| a.state.cmp(b.state).then(names.get(&a.pid).cmp(&names.get(&b.pid))));
        ui::small(ui, "Listening ports that are open to the network let other computers connect to that program. Check that you know each one.");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            egui::Grid::new("net").num_columns(5).striped(true).spacing([18.0, 5.0]).show(ui, |ui| {
                for h in ["Program", "State", "Local", "Remote", "Process"] {
                    ui.label(RichText::new(h).small().color(p.muted));
                }
                ui.end_row();
                for c in list.iter().take(600) {
                    ui.label(names.get(&c.pid).cloned().unwrap_or_else(|| "?".into()));
                    if c.listening_public {
                        ui.label(RichText::new("Open to network").color(p.warn));
                    } else {
                        ui.label(c.state);
                    }
                    ui.label(RichText::new(format!("{}:{}", c.local, c.local_port)).monospace().small());
                    ui.label(RichText::new(if c.remote_port > 0 { format!("{}:{}", c.remote, c.remote_port) } else { String::new() }).monospace().small());
                    ui.label(RichText::new(c.pid.to_string()).small().color(p.muted));
                    ui.end_row();
                }
            });
        });
    }

    fn dialog(&mut self, ctx: &egui::Context, sh: &mut Shared, snap: &Snap) {
        let Some((pid, name, tree)) = self.confirm.clone() else { return };
        let mut close = false;
        egui::Modal::new("kill".into()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(ui::semibold(format!("End {name}?"), 18.0));
            ui.label(if tree { "The program and everything it started will close. Unsaved work in them is lost." } else { "The program will close right away. Unsaved work in it is lost." });
            ui.horizontal(|ui| {
                if ui::primary(ui, "End now").clicked() {
                    let mut pids = vec![pid];
                    if tree {
                        pids.extend(descendants(snap, pid));
                    }
                    if util::dry_run() {
                        sh.info(format!("Practice mode: {} process(es) of {name} would be ended.", pids.len()));
                    } else {
                        let mut sys = sysinfo::System::new();
                        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                        let mut ended = 0;
                        // children first, so they cannot restart their parent
                        for p in pids.iter().rev() {
                            if let Some(pr) = sys.process(sysinfo::Pid::from_u32(*p)) {
                                if !procs::is_protected(&pr.name().to_string_lossy()) && pr.kill() {
                                    ended += 1;
                                }
                            }
                        }
                        sh.toast(if ended > 0 { Tone::Good } else { Tone::Bad }, vec![format!("Ended {ended} of {} process(es) of {name}.", pids.len())]);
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

fn descendants(snap: &Snap, pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut stack = vec![pid];
    while let Some(p) = stack.pop() {
        for r in &snap.rows {
            if r.ppid == p && r.pid != p && !out.contains(&r.pid) && r.pid != pid {
                out.push(r.pid);
                stack.push(r.pid);
            }
        }
    }
    out
}
