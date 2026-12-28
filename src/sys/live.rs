//! Live readings of the processor, graphics card, memory, fans and motherboard parts, shared by the
//! Live PC page, the Speed score tile and the Hardware page. One background thread reads them about
//! once a second, and only while a page is looking at them, so it costs nothing when unused.

use crate::sys::{gpu::GpuSampler, ps};
use serde::Deserialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Default, Debug)]
pub struct GpuNow {
    pub name: String,
    pub driver: String,
    pub temp: Option<f32>,
    pub util: Option<f32>,
    /// MB
    pub mem_used: Option<f32>,
    pub mem_total: Option<f32>,
    pub power: Option<f32>,
    pub power_limit: Option<f32>,
    pub fan: Option<f32>,
    pub clock: Option<f32>,
    pub mem_clock: Option<f32>,
    /// true when the numbers come from the NVIDIA driver's own tool
    pub nvidia: bool,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Stick {
    pub capacity: u64,
    pub speed: u32,
    pub configured: u32,
    pub maker: String,
    pub part: String,
    pub slot: String,
    pub kind: u32,
}

impl Stick {
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            34 => "DDR5",
            26 => "DDR4",
            24 => "DDR3",
            _ => "RAM",
        }
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Card {
    pub name: String,
    pub driver: String,
    pub date: String,
    pub vram: u64,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Drive {
    pub name: String,
    pub bus: String,
    pub media: String,
    pub size: u64,
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Static {
    pub cpu: String,
    pub socket: String,
    pub cores: u32,
    pub threads: u32,
    pub mhz: u32,
    pub board_maker: String,
    pub board: String,
    pub bios: String,
    pub bios_date: String,
    pub slots: u32,
    pub sticks: Vec<Stick>,
    pub cards: Vec<Card>,
    pub drives: Vec<Drive>,
    pub net: Vec<String>,
    pub bluetooth: Vec<String>,
    pub audio: Vec<String>,
}

impl Static {
    /// "B760" from "TUF GAMING B760-PLUS WIFI": the chipset is part of almost every board's model name.
    pub fn chipset(&self) -> Option<String> {
        let b = self.board.to_uppercase();
        let bytes = b.as_bytes();
        for i in 0..bytes.len().saturating_sub(3) {
            let c = bytes[i] as char;
            let start_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if start_ok && "ZBHXAQW".contains(c) && bytes[i + 1..i + 4].iter().all(|d| d.is_ascii_digit()) {
                let end_ok = bytes.get(i + 4).map(|d| !d.is_ascii_digit()).unwrap_or(true);
                if end_ok {
                    let maker = if self.cpu.to_lowercase().contains("amd") { "AMD" } else { "Intel" };
                    return Some(format!("{maker} {}", &b[i..i + 4]));
                }
            }
        }
        None
    }
}

#[derive(Deserialize, Clone, Default, Debug)]
#[serde(rename_all = "PascalCase", default)]
pub struct Sensor {
    pub label: String,
    /// "Temperature" or "Fan"
    pub kind: String,
    pub value: f32,
    /// "acpi" (Windows' own board sensor) or "lhm" (a sensor tool that is running)
    pub source: String,
}

#[derive(Clone, Default)]
pub struct Now {
    pub stat: Option<Static>,
    pub cores: Vec<f32>,
    pub cpu_total: f32,
    pub cpu_ghz: Option<f32>,
    pub ram_used: u64,
    pub ram_total: u64,
    pub gpus: Vec<GpuNow>,
    pub sensors: Vec<Sensor>,
    pub ticks: u64,
}

impl Now {
    pub fn temps(&self) -> impl Iterator<Item = &Sensor> {
        self.sensors.iter().filter(|s| s.kind == "Temperature")
    }
    pub fn fans(&self) -> impl Iterator<Item = &Sensor> {
        self.sensors.iter().filter(|s| s.kind == "Fan")
    }
    /// Processor temperature from a sensor tool, when one is running (Windows itself has none).
    pub fn cpu_temp(&self) -> Option<f32> {
        self.temps()
            .filter(|s| s.source == "lhm")
            .find(|s| {
                let l = s.label.to_lowercase();
                l.contains("package") || l.contains("tctl") || l.contains("cpu")
            })
            .map(|s| s.value)
    }
}

struct Hub {
    now: Mutex<Now>,
    want: Mutex<Instant>,
    ctx: Mutex<Option<egui::Context>>,
}

static HUB: OnceLock<Hub> = OnceLock::new();

/// The latest readings. Calling this keeps the reader running for a few more seconds and asks
/// egui to draw again when new numbers arrive.
pub fn get(ctx: &egui::Context) -> Now {
    let mut first = false;
    let hub = HUB.get_or_init(|| {
        first = true;
        Hub { now: Mutex::new(Now::default()), want: Mutex::new(Instant::now()), ctx: Mutex::new(None) }
    });
    if first {
        std::thread::spawn(run);
    }
    *hub.want.lock().unwrap() = Instant::now();
    if hub.ctx.lock().unwrap().is_none() {
        *hub.ctx.lock().unwrap() = Some(ctx.clone());
    }
    ctx.request_repaint_after(Duration::from_millis(1000));
    hub.now.lock().unwrap().clone()
}

const STATIC_PS: &str = r#"$p=Get-CimInstance Win32_Processor|select -First 1;$b=Get-CimInstance Win32_BaseBoard|select -First 1;$bi=Get-CimInstance Win32_BIOS|select -First 1;$ma=Get-CimInstance Win32_PhysicalMemoryArray|select -First 1;
$s=@(Get-CimInstance Win32_PhysicalMemory|%{[pscustomobject]@{Capacity=[uint64]$_.Capacity;Speed=[uint32]$_.Speed;Configured=[uint32]$_.ConfiguredClockSpeed;Maker="$($_.Manufacturer)".Trim();Part="$($_.PartNumber)".Trim();Slot="$($_.DeviceLocator)";Kind=[uint32]$_.SMBIOSMemoryType}});
$k='HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}';$mem=@{};Get-ChildItem $k|%{$q=Get-ItemProperty $_.PSPath;if($q.DriverDesc){$mem["$($q.DriverDesc)"]=[uint64]$q.'HardwareInformation.qwMemorySize'}};
$g=@(Get-CimInstance Win32_VideoController|%{[pscustomobject]@{Name="$($_.Name)";Driver="$($_.DriverVersion)";Date=$(if($_.DriverDate){$_.DriverDate.ToString('yyyy-MM-dd')}else{''});Vram=[uint64]$mem["$($_.Name)"]}});
$d=@(Get-PhysicalDisk|%{[pscustomobject]@{Name="$($_.FriendlyName)";Bus="$($_.BusType)";Media="$($_.MediaType)";Size=[uint64]$_.Size}});
$n=@(Get-CimInstance Win32_NetworkAdapter -Filter 'PhysicalAdapter=True'|?{$_.PNPDeviceID -match '^PCI'}|%{"$($_.Name)"});
$bt=@(Get-CimInstance Win32_PnPEntity|?{$_.PNPClass -eq 'Bluetooth' -and $_.PNPDeviceID -match '^USB'}|%{"$($_.Name)"}|select -Unique);
$au=@(Get-CimInstance Win32_SoundDevice|?{$_.Name -notmatch 'Virtual'}|%{"$($_.Name)"}|select -Unique);
[pscustomobject]@{Cpu="$($p.Name)".Trim();Socket="$($p.SocketDesignation)";Cores=[uint32]$p.NumberOfCores;Threads=[uint32]$p.NumberOfLogicalProcessors;Mhz=[uint32]$p.MaxClockSpeed;BoardMaker="$($b.Manufacturer)".Trim();Board="$($b.Product)".Trim();Bios="$($bi.SMBIOSBIOSVersion)";BiosDate=$(if($bi.ReleaseDate){$bi.ReleaseDate.ToString('yyyy-MM-dd')}else{''});Slots=[uint32]$ma.MemoryDevices;Sticks=$s;Cards=$g;Drives=$d;Net=$n;Bluetooth=$bt;Audio=$au}"#;

const SENSOR_PS: &str = r#"$o=@();try{Get-CimInstance -Namespace root/wmi MSAcpi_ThermalZoneTemperature -EA Stop|%{$o+=[pscustomobject]@{Label='Board sensor '+((("$($_.InstanceName)") -split '\\')[-1] -replace '_0$','');Kind='Temperature';Value=[math]::Round($_.CurrentTemperature/10-273.15,1);Source='acpi'}}}catch{};
foreach($ns in 'root/LibreHardwareMonitor','root/OpenHardwareMonitor'){try{Get-CimInstance -Namespace $ns -ClassName Sensor -EA Stop|?{$_.SensorType -in 'Temperature','Fan'}|%{$o+=[pscustomobject]@{Label="$($_.Name)";Kind="$($_.SensorType)";Value=[math]::Round([double]$_.Value,1);Source='lhm'}}}catch{}};
$o"#;

fn nvidia() -> Vec<GpuNow> {
    for e in ["C:\\Windows\\System32\\nvidia-smi.exe", "nvidia-smi.exe"] {
        let Ok(out) = ps::exec(
            e,
            &[
                "--query-gpu=name,driver_version,temperature.gpu,utilization.gpu,memory.used,memory.total,power.draw,power.limit,fan.speed,clocks.gr,clocks.mem",
                "--format=csv,noheader,nounits",
            ],
        ) else {
            continue;
        };
        let f = |s: &str| s.trim().parse::<f32>().ok();
        return out
            .lines()
            .filter_map(|l| {
                let c: Vec<&str> = l.split(',').collect();
                (c.len() >= 11).then(|| GpuNow {
                    name: c[0].trim().into(),
                    driver: c[1].trim().into(),
                    temp: f(c[2]),
                    util: f(c[3]),
                    mem_used: f(c[4]),
                    mem_total: f(c[5]),
                    power: f(c[6]),
                    power_limit: f(c[7]),
                    fan: f(c[8]),
                    clock: f(c[9]),
                    mem_clock: f(c[10]),
                    nvidia: true,
                })
            })
            .collect();
    }
    vec![]
}

/// "% Processor Performance" times the base clock is the live speed Task Manager shows.
struct PerfCounter {
    query: isize,
    counter: isize,
}

impl PerfCounter {
    fn new() -> Option<Self> {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q as *mut isize as _) != 0 {
                return None;
            }
            let path = crate::util::wide("\\Processor Information(_Total)\\% Processor Performance");
            let mut c = 0isize;
            if PdhAddEnglishCounterW(q as _, path.as_ptr(), 0, &mut c as *mut isize as _) != 0 {
                PdhCloseQuery(q as _);
                return None;
            }
            PdhCollectQueryData(q as _);
            Some(Self { query: q, counter: c })
        }
    }

    fn read(&mut self) -> Option<f64> {
        use windows_sys::Win32::System::Performance::*;
        unsafe {
            if PdhCollectQueryData(self.query as _) != 0 {
                return None;
            }
            let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            if PdhGetFormattedCounterValue(self.counter as _, PDH_FMT_DOUBLE | 0x8000, std::ptr::null_mut(), &mut v) != 0 || v.CStatus != 0 {
                return None;
            }
            Some(v.Anonymous.doubleValue)
        }
    }
}

impl Drop for PerfCounter {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::System::Performance::PdhCloseQuery(self.query as _) };
    }
}

fn run() {
    let hub = HUB.get().unwrap();
    let mut sys = sysinfo::System::new();
    let mut perf = PerfCounter::new();
    let mut sampler: Option<GpuSampler> = None;
    let mut tick: u64 = 0;
    let mut have_nvidia = true;
    // the slow PowerShell readings run on their own threads, so the live numbers never wait for them
    std::thread::spawn(|| {
        let hub = HUB.get().unwrap();
        for _ in 0..5 {
            if let Ok(s) = ps::one::<Static>(STATIC_PS) {
                hub.now.lock().unwrap().stat = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
    std::thread::spawn(|| {
        let hub = HUB.get().unwrap();
        loop {
            if hub.want.lock().unwrap().elapsed() < Duration::from_secs(4) {
                let s: Vec<Sensor> = ps::list::<Sensor>(SENSOR_PS).unwrap_or_default();
                hub.now.lock().unwrap().sensors = s.into_iter().filter(|s| s.value > 0.0 && (s.kind == "Fan" || s.value < 130.0)).collect();
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    loop {
        if hub.want.lock().unwrap().elapsed() > Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(400));
            continue;
        }
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let cores: Vec<f32> = sys.cpus().iter().map(|c| c.cpu_usage()).collect();
        let total = sys.global_cpu_usage();
        let mhz = hub.now.lock().unwrap().stat.as_ref().map(|s| s.mhz).unwrap_or(0);
        let ghz = perf.as_mut().and_then(|p| p.read()).filter(|_| mhz > 0).map(|pct| (pct / 100.0 * mhz as f64 / 1000.0) as f32);
        let mut gpus = if have_nvidia { nvidia() } else { vec![] };
        if gpus.is_empty() {
            have_nvidia = tick < 3; // keep trying a few times, then stop asking
            if sampler.is_none() {
                sampler = GpuSampler::new();
            }
            let util = sampler.as_mut().map(|s| {
                s.sample();
                s.total
            });
            let cards = hub.now.lock().unwrap().stat.as_ref().map(|s| s.cards.clone()).unwrap_or_default();
            gpus = cards
                .iter()
                .map(|c| GpuNow {
                    name: c.name.clone(),
                    driver: c.driver.clone(),
                    util,
                    mem_total: (c.vram > 0).then(|| c.vram as f32 / 1048576.0),
                    ..Default::default()
                })
                .collect();
        }
        {
            let mut n = hub.now.lock().unwrap();
            n.cores = cores;
            n.cpu_total = total;
            n.cpu_ghz = ghz;
            n.ram_used = sys.used_memory();
            n.ram_total = sys.total_memory();
            n.gpus = gpus;
            n.ticks = tick;
        }
        if let Some(c) = hub.ctx.lock().unwrap().as_ref() {
            c.request_repaint();
        }
        tick += 1;
        std::thread::sleep(Duration::from_millis(900));
    }
}
