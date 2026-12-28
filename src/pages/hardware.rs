//! Hardware and updates: disk health (SMART through Windows' storage counters), temperatures where
//! Windows exposes them, the graphics card, RAM sticks, drivers with problems, and Windows Update status.

use crate::app::Shared;
use crate::sys::{ps, reg::{self, Hive}};
use crate::ui::{self, Tone};
use crate::util::{fmt_bytes, Job};
use egui::{RichText, Ui};
use serde::Deserialize;

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Disk {
    pub device_id: String,
    pub friendly_name: String,
    pub media_type: String,
    pub bus_type: String,
    pub health_status: String,
    pub size: u64,
    pub temperature: Option<u32>,
    pub temperature_max: Option<u32>,
    pub wear: Option<u32>,
    pub read_errors: Option<u64>,
    pub write_errors: Option<u64>,
    pub power_on_hours: Option<u64>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Gpu {
    pub name: String,
    pub driver: String,
    pub date: String,
    pub temp: Option<f32>,
    pub util: Option<f32>,
    pub mem_used: Option<f32>,
    pub mem_total: Option<f32>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Ram {
    pub capacity: u64,
    pub speed: u32,
    pub configured: u32,
    pub maker: String,
    pub part: String,
    pub slot: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Dev {
    pub name: String,
    pub code: u32,
    pub class: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Drv {
    pub name: String,
    pub class: String,
    pub version: String,
    pub date: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Os {
    pub caption: String,
    pub version: String,
    pub build: String,
    pub installed: String,
    pub hotfixes: Vec<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Upd {
    pub title: String,
    pub size: u64,
    pub driver: bool,
}

#[derive(Clone, Default)]
pub struct Info {
    pub disks: Vec<Disk>,
    pub disk_err: Option<String>,
    pub gpus: Vec<Gpu>,
    pub ram: Vec<Ram>,
    pub problems: Vec<Dev>,
    pub drivers: Vec<Drv>,
    pub os: Os,
    pub reboot_pending: bool,
    pub cpu: String,
    pub temps: Vec<(String, f32)>,
}

fn nvidia() -> Vec<Gpu> {
    let exe = ["C:\\Windows\\System32\\nvidia-smi.exe", "nvidia-smi.exe"];
    for e in exe {
        if let Ok(out) = ps::exec(e, &["--query-gpu=name,driver_version,temperature.gpu,utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"]) {
            return out
                .lines()
                .filter_map(|l| {
                    let c: Vec<&str> = l.split(',').map(|s| s.trim()).collect();
                    (c.len() >= 6).then(|| Gpu {
                        name: c[0].into(),
                        driver: c[1].into(),
                        date: String::new(),
                        temp: c[2].parse().ok(),
                        util: c[3].parse().ok(),
                        mem_used: c[4].parse().ok(),
                        mem_total: c[5].parse().ok(),
                    })
                })
                .collect();
        }
    }
    vec![]
}

pub fn gather(prog: &crate::util::Progress) -> Info {
    let mut i = Info::default();
    prog.set("Disks...");
    match ps::list::<Disk>("$rc=@{}; Get-PhysicalDisk | Get-StorageReliabilityCounter | %{ $rc[$_.DeviceId]=$_ }; Get-PhysicalDisk | %{ $r=$rc[$_.DeviceId]; [pscustomobject]@{DeviceId=$_.DeviceId;FriendlyName=$_.FriendlyName;MediaType=\"$($_.MediaType)\";BusType=\"$($_.BusType)\";HealthStatus=\"$($_.HealthStatus)\";Size=[uint64]$_.Size;Temperature=$r.Temperature;TemperatureMax=$r.TemperatureMax;Wear=$r.Wear;ReadErrors=$r.ReadErrorsTotal;WriteErrors=$r.WriteErrorsTotal;PowerOnHours=$r.PowerOnHours} }") {
        Ok(d) => i.disks = d,
        Err(e) => i.disk_err = Some(e),
    }
    prog.set("Graphics card...");
    let mut g = nvidia();
    if let Ok(vc) = ps::list::<Gpu>("Get-CimInstance Win32_VideoController | %{ [pscustomobject]@{Name=$_.Name;Driver=$_.DriverVersion;Date=$(if($_.DriverDate){$_.DriverDate.ToString('yyyy-MM-dd')}else{''})} }") {
        for v in vc {
            if let Some(n) = g.iter_mut().find(|x| v.name.contains(&x.name) || x.name.contains(&v.name)) {
                n.date = v.date;
            } else {
                g.push(v);
            }
        }
    }
    i.gpus = g;
    prog.set("Memory sticks...");
    i.ram = ps::list("Get-CimInstance Win32_PhysicalMemory | %{ [pscustomobject]@{Capacity=[uint64]$_.Capacity;Speed=[uint32]$_.Speed;Configured=[uint32]$_.ConfiguredClockSpeed;Maker=\"$($_.Manufacturer)\".Trim();Part=\"$($_.PartNumber)\".Trim();Slot=$_.DeviceLocator} }").unwrap_or_default();
    prog.set("Drivers...");
    i.problems = ps::list("Get-CimInstance Win32_PnPEntity | ?{$_.ConfigManagerErrorCode -ne 0 -and $_.ConfigManagerErrorCode -ne 22} | %{ [pscustomobject]@{Name=\"$($_.Name)\";Code=[uint32]$_.ConfigManagerErrorCode;Class=\"$($_.PNPClass)\"} }").unwrap_or_default();
    i.drivers = ps::list("Get-CimInstance Win32_PnPSignedDriver | ?{$_.DeviceClass -in 'DISPLAY','NET','MEDIA','BLUETOOTH','HDC','SCSIADAPTER' -and $_.DriverProviderName -ne 'Microsoft'} | %{ [pscustomobject]@{Name=\"$($_.DeviceName)\";Class=\"$($_.DeviceClass)\";Version=\"$($_.DriverVersion)\";Date=$(if($_.DriverDate){([datetime]$_.DriverDate).ToString('yyyy-MM-dd')}else{''})} } | sort Class,Name -Unique").unwrap_or_default();
    prog.set("Windows version and updates...");
    i.os = ps::one("$o=Get-CimInstance Win32_OperatingSystem; $h=@(Get-HotFix | ?{$_.InstalledOn} | sort InstalledOn -Descending | select -First 5 | %{ \"$($_.HotFixID)  $($_.InstalledOn.ToString('yyyy-MM-dd'))\" }); [pscustomobject]@{Caption=$o.Caption;Version=(Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion').DisplayVersion;Build=$o.BuildNumber;Installed=$o.InstallDate.ToString('yyyy-MM-dd');Hotfixes=$h}").unwrap_or_default();
    i.reboot_pending = reg::key_exists(Hive::Hklm, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired")
        || reg::key_exists(Hive::Hklm, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending");
    let sys = sysinfo::System::new_with_specifics(sysinfo::RefreshKind::nothing().with_cpu(sysinfo::CpuRefreshKind::nothing()));
    i.cpu = sys.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default();
    let comps = sysinfo::Components::new_with_refreshed_list();
    i.temps = comps.list().iter().filter_map(|c| c.temperature().filter(|t| *t > 0.0).map(|t| (c.label().to_string(), t))).collect();
    i
}

fn code_text(c: u32) -> &'static str {
    match c {
        1 => "not set up correctly",
        3 => "driver may be damaged",
        10 => "cannot start",
        12 => "not enough resources",
        14 => "needs a restart",
        18 => "driver needs reinstalling",
        19 => "registry problem",
        24 => "not present or not working",
        28 => "no driver installed",
        31 => "not working properly",
        39 => "driver missing or damaged",
        43 => "stopped after reporting a problem",
        45 => "not connected",
        52 => "driver signature problem",
        _ => "has a problem",
    }
}

#[derive(Default)]
pub struct HardwarePage {
    job: Job<Info>,
    info: Option<Info>,
    upd: Job<Result<Vec<Upd>, String>>,
    updates: Option<Result<Vec<Upd>, String>>,
}

impl HardwarePage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if self.info.is_none() && !self.job.running() {
            self.job.start(&ctx, |p| gather(&p));
        }
        if let Some(i) = self.job.poll(&ctx) {
            self.info = Some(i);
        }
        if let Some(u) = self.upd.poll(&ctx) {
            self.updates = Some(u);
        }
        ui::page_header(ui, "Hardware & updates", "Disk health, temperatures, graphics card, memory, drivers and Windows Update, in one place. Reading only.");
        let Some(i) = self.info.clone() else {
            ui::spinner_line(ui, &self.job.progress());
            return;
        };
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            ui::section(ui, "Disks");
            if let Some(e) = &i.disk_err {
                ui::status_line(ui, Tone::Warn, e);
            }
            let admin = sh.admin;
            let cells: Vec<ui::Cell<'_>> = i.disks.iter().map(|d| -> ui::Cell<'_> { Box::new(move |ui: &mut Ui, w: f32| {
                    ui::cell_card(ui, w, |ui| {
                        ui.label(ui::semibold(&d.friendly_name, 15.0));
                        ui::small(ui, format!("{}  ·  {}  ·  {}", fmt_bytes(d.size), d.media_type, d.bus_type));
                        let tone = match d.health_status.as_str() {
                            "Healthy" => Tone::Good,
                            "Warning" => Tone::Warn,
                            "" => Tone::Muted,
                            _ => Tone::Bad,
                        };
                        ui::status_line(ui, tone, &format!("Health: {}", if d.health_status.is_empty() { "unknown" } else { &d.health_status }));
                        if let Some(t) = d.temperature.filter(|t| *t > 0) {
                            ui.label(format!("Temperature: {t} °C{}", d.temperature_max.filter(|m| *m > 0).map(|m| format!(" (max {m} °C)")).unwrap_or_default()));
                        }
                        if let Some(w) = d.wear {
                            ui.label(format!("Wear: {w}% used of its rated life"));
                        }
                        if let Some(h) = d.power_on_hours.filter(|h| *h > 0) {
                            ui.label(format!("Powered on: {h} hours"));
                        }
                        let errs = d.read_errors.unwrap_or(0) + d.write_errors.unwrap_or(0);
                        if errs > 0 {
                            ui::status_line(ui, Tone::Warn, &format!("{errs} read/write errors recorded"));
                        }
                        if d.temperature.is_none() && d.wear.is_none() && !admin {
                            ui::small(ui, "Temperature and wear need administrator rights.");
                        }
                    });
            }) }).collect();
            ui::flow(ui, 330.0, cells);
            ui.add_space(8.0);
            ui::section(ui, "Processor, graphics and memory");
            let mut cells: Vec<ui::Cell<'_>> = Vec::new();
            cells.push(Box::new(|ui: &mut Ui, w: f32| {
                ui::cell_card(ui, w, |ui| {
                    ui.label(ui::semibold("Processor", 15.0));
                    ui.label(&i.cpu);
                    if i.temps.is_empty() {
                        ui::small(ui, "Windows does not report processor temperature on this PC without the maker's tool.");
                    }
                    for (l, t) in &i.temps {
                        ui.label(format!("{l}: {t:.0} °C"));
                    }
                });
            }));
            for g in &i.gpus {
                cells.push(Box::new(move |ui: &mut Ui, w: f32| {
                    ui::cell_card(ui, w, |ui| {
                        ui.label(ui::semibold(&g.name, 15.0));
                        ui::small(ui, format!("Driver {}{}", g.driver, if g.date.is_empty() { String::new() } else { format!("  ·  {}", g.date) }));
                        if let Some(t) = g.temp {
                            let tone = if t > 85.0 { Tone::Bad } else if t > 75.0 { Tone::Warn } else { Tone::Good };
                            ui::status_line(ui, tone, &format!("Temperature {t:.0} °C"));
                        }
                        if let (Some(u), Some(mu), Some(mt)) = (g.util, g.mem_used, g.mem_total) {
                            ui.label(format!("In use {u:.0}%  ·  video memory {:.1} of {:.1} GB", mu / 1024.0, mt / 1024.0));
                        }
                    });
                }));
            }
            cells.push(Box::new(|ui: &mut Ui, w: f32| {
                ui::cell_card(ui, w, |ui| {
                    let total: u64 = i.ram.iter().map(|r| r.capacity).sum();
                    ui.label(ui::semibold(format!("Memory  {}", fmt_bytes(total)), 15.0));
                    for r in &i.ram {
                        ui.label(RichText::new(format!("{}: {} {} {}  ·  {} MT/s", r.slot, fmt_bytes(r.capacity), r.maker, r.part, if r.configured > 0 { r.configured } else { r.speed })).small());
                    }
                    if let Some(r) = i.ram.first() {
                        if r.configured > 0 && r.speed > r.configured + 200 {
                            ui::status_line(ui, Tone::Info, &format!("RAM runs at {} but is rated {} MT/s. Turning on XMP/EXPO in the BIOS can make it faster.", r.configured, r.speed));
                        }
                    }
                    if i.ram.len() == 1 {
                        ui::small(ui, "One memory stick: a second matching stick (dual channel) is often faster.");
                    }
                });
            }));
            ui::flow(ui, 330.0, cells);
            ui.add_space(8.0);
            ui::section(ui, "Windows Update");
            ui::card(ui, |ui| {
                ui.label(format!("{}  ·  {}  ·  build {}", i.os.caption, i.os.version, i.os.build));
                if i.reboot_pending {
                    ui::status_line(ui, Tone::Warn, "A restart is needed to finish installing updates.");
                }
                if !i.os.hotfixes.is_empty() {
                    ui::small(ui, format!("Latest installed: {}", i.os.hotfixes.join("   ")));
                }
                ui.horizontal(|ui| {
                    if self.upd.running() {
                        ui::spinner_line(ui, "Asking Windows Update (can take a minute)...");
                    } else if ui.button("Check for updates").clicked() {
                        self.upd.start(&ctx, |_| ps::list("$s=New-Object -ComObject Microsoft.Update.Session; $r=$s.CreateUpdateSearcher().Search('IsInstalled=0 and IsHidden=0'); $r.Updates | %{ [pscustomobject]@{Title=$_.Title;Size=[uint64]$_.MaxDownloadSize;Driver=($_.Type -eq 2)} }"));
                    }
                    if ui.button("Open Windows Update").clicked() {
                        crate::sys::shell::open("ms-settings:windowsupdate");
                    }
                });
                match &self.updates {
                    Some(Ok(u)) if u.is_empty() => ui::status_line(ui, Tone::Good, "Windows is up to date."),
                    Some(Ok(u)) => {
                        ui::status_line(ui, Tone::Warn, &format!("{} update(s) waiting. Install them from Windows Update.", u.len()));
                        for x in u {
                            ui.label(RichText::new(format!("{}{}  ·  {}", if x.driver { "Driver: " } else { "" }, x.title, fmt_bytes(x.size))).small());
                        }
                    }
                    Some(Err(e)) => ui::status_line(ui, Tone::Warn, e),
                    None => {}
                }
            });
            ui.add_space(8.0);
            ui::section(ui, "Drivers");
            ui::card(ui, |ui| {
                if i.problems.is_empty() {
                    ui::status_line(ui, Tone::Good, "No devices with driver problems.");
                } else {
                    let mut groups: Vec<(String, u32, usize)> = Vec::new();
                    for d in &i.problems {
                        let n = if d.name.trim().is_empty() { "Unknown device".to_string() } else { d.name.trim().to_string() };
                        match groups.iter_mut().find(|g| g.0 == n && g.1 == d.code) {
                            Some(g) => g.2 += 1,
                            None => groups.push((n, d.code, 1)),
                        }
                    }
                    for (n, code, k) in groups {
                        let count = if k > 1 { format!("{k} × ") } else { String::new() };
                        ui::status_line(ui, Tone::Warn, &format!("{count}{n}: {}", code_text(code)));
                    }
                    ui::small(ui, "Fix: Windows Update > Advanced options > Optional updates, or the device maker's website.");
                }
                ui.add_space(4.0);
                let now = chrono::Local::now().format("%Y").to_string().parse::<i32>().unwrap_or(2026);
                egui::Grid::new("drv").num_columns(4).striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                    for h in ["Device", "Type", "Version", "Date"] {
                        ui.label(RichText::new(h).small().color(p.muted));
                    }
                    ui.end_row();
                    for d in &i.drivers {
                        ui.label(&d.name);
                        ui.label(RichText::new(&d.class).small());
                        ui.label(RichText::new(&d.version).small());
                        let y = d.date.get(..4).and_then(|y| y.parse::<i32>().ok()).unwrap_or(now);
                        ui.label(RichText::new(&d.date).small().color(if now - y >= 3 { p.warn } else { p.text }));
                        ui.end_row();
                    }
                });
                ui::small(ui, "Dates in yellow are three or more years old; check the maker's site for a newer driver.");
            });
            ui.add_space(6.0);
            if ui.button("Read again").clicked() {
                self.info = None;
            }
        });
    }
}
