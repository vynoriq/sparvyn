//! Heavy app mode: gives big programs (CAD, BIM, planning, photo/video, 3D, code, game engines and the
//! Vynoriq suite) the whole PC while they run, shows plainly what is holding them back, and puts every
//! change back by itself when the program closes.
//!
//! What a boost does, each step through the undo journal:
//! - frees RAM before the program starts (nothing to undo: programs simply reload what they need),
//! - switches to the High / Ultimate performance power plan,
//! - asks Windows to run the program on the strongest graphics card (Settings > Display > Graphics),
//! - gives the program "above normal" processor priority (never "high" or "realtime", which can freeze Windows),
//! - pauses chosen background apps (sync, chat, music, launchers) until the program closes.

use crate::app::Shared;
use crate::journal::{Change, Journal};
use crate::pages::boost;
use crate::sys::reg::{self, Hive, RawVal};
use crate::sys::{gpu::GpuSampler, procs, ps, shell};
use crate::ui::{self, Tone};
use crate::util::{self, fmt_bytes, Job};
use egui::{RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const AREA: &str = "Heavy app";
const GPU_KEY: &str = "Software\\Microsoft\\DirectX\\UserGpuPreferences";

// ---------------------------------------------------------------- catalog

struct Cat {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    exe: &'static str,
    globs: &'static [&'static str],
    ram: u32,
    vram: u32,
    /// Background programs whose name contains one of these words belong to this program and are never paused.
    keep: &'static [&'static str],
}

const CATALOG: &[Cat] = &[
    Cat { id: "autocad", name: "AutoCAD", kind: "Design and CAD", exe: "acad.exe", globs: &["%ProgramFiles%\\Autodesk\\AutoCAD*\\acad.exe"], ram: 16, vram: 4, keep: &["autodesk", "adsk", "acad"] },
    Cat { id: "revit", name: "Revit", kind: "Design and CAD", exe: "revit.exe", globs: &["%ProgramFiles%\\Autodesk\\Revit*\\Revit.exe"], ram: 16, vram: 4, keep: &["autodesk", "adsk", "revit"] },
    Cat { id: "3dsmax", name: "3ds Max", kind: "3D and rendering", exe: "3dsmax.exe", globs: &["%ProgramFiles%\\Autodesk\\3ds Max*\\3dsmax.exe"], ram: 16, vram: 4, keep: &["autodesk", "adsk", "3dsmax"] },
    Cat { id: "sketchup", name: "SketchUp", kind: "Design and CAD", exe: "sketchup.exe", globs: &["%ProgramFiles%\\SketchUp\\SketchUp*\\SketchUp.exe"], ram: 8, vram: 2, keep: &["sketchup"] },
    Cat { id: "p6", name: "Primavera P6", kind: "Planning", exe: "pm.exe", globs: &["%ProgramFiles%\\Oracle\\Primavera P6\\P6 Professional\\*\\PM.exe", "%ProgramFiles%\\Oracle\\Primavera P6\\P6 Professional\\PM.exe", "%ProgramFiles(x86)%\\Oracle\\Primavera P6\\P6 Professional\\PM.exe"], ram: 8, vram: 0, keep: &["oracle", "primavera", "java", "sqlservr"] },
    Cat { id: "photoshop", name: "Photoshop", kind: "Photo and design", exe: "photoshop.exe", globs: &["%ProgramFiles%\\Adobe\\Adobe Photoshop*\\Photoshop.exe"], ram: 16, vram: 2, keep: &["adobe", "creative cloud", "ccx", "node.exe", "coresync", "cclibrary"] },
    Cat { id: "illustrator", name: "Illustrator", kind: "Photo and design", exe: "illustrator.exe", globs: &["%ProgramFiles%\\Adobe\\Adobe Illustrator*\\Support Files\\Contents\\Windows\\Illustrator.exe"], ram: 16, vram: 2, keep: &["adobe", "creative cloud", "ccx", "node.exe", "coresync", "cclibrary"] },
    Cat { id: "premiere", name: "Premiere Pro", kind: "Video", exe: "adobe premiere pro.exe", globs: &["%ProgramFiles%\\Adobe\\Adobe Premiere Pro*\\Adobe Premiere Pro.exe"], ram: 16, vram: 4, keep: &["adobe", "creative cloud", "ccx", "node.exe", "coresync", "dynamiclink", "cclibrary"] },
    Cat { id: "aftereffects", name: "After Effects", kind: "Video", exe: "afterfx.exe", globs: &["%ProgramFiles%\\Adobe\\Adobe After Effects*\\Support Files\\AfterFX.exe"], ram: 16, vram: 4, keep: &["adobe", "creative cloud", "ccx", "node.exe", "coresync", "dynamiclink", "aerender", "cclibrary"] },
    Cat { id: "resolve", name: "DaVinci Resolve", kind: "Video", exe: "resolve.exe", globs: &["%ProgramFiles%\\Blackmagic Design\\DaVinci Resolve\\Resolve.exe"], ram: 16, vram: 4, keep: &["blackmagic", "resolve", "fusion", "fairlight"] },
    Cat { id: "blender", name: "Blender", kind: "3D and rendering", exe: "blender.exe", globs: &["%ProgramFiles%\\Blender Foundation\\Blender*\\blender.exe"], ram: 16, vram: 4, keep: &["blender"] },
    Cat { id: "vs", name: "Visual Studio", kind: "Code", exe: "devenv.exe", globs: &["%ProgramFiles%\\Microsoft Visual Studio\\*\\*\\Common7\\IDE\\devenv.exe"], ram: 16, vram: 0, keep: &["msbuild", "servicehub", "vbcscompiler", "devenv", "perfwatson", "vshost", "cl.exe", "link.exe"] },
    Cat { id: "androidstudio", name: "Android Studio", kind: "Code", exe: "studio64.exe", globs: &["%ProgramFiles%\\Android\\Android Studio\\bin\\studio64.exe", "%LOCALAPPDATA%\\Programs\\Android Studio\\bin\\studio64.exe"], ram: 16, vram: 0, keep: &["java", "gradle", "adb", "emulator", "qemu", "studio", "kotlin"] },
    Cat { id: "unreal", name: "Unreal Editor", kind: "Game engines", exe: "unrealeditor.exe", globs: &["%ProgramFiles%\\Epic Games\\UE_*\\Engine\\Binaries\\Win64\\UnrealEditor.exe"], ram: 32, vram: 8, keep: &["unreal", "epic", "shadercompile", "crashreport"] },
    Cat { id: "unity", name: "Unity Editor", kind: "Game engines", exe: "unity.exe", globs: &["%ProgramFiles%\\Unity\\Hub\\Editor\\*\\Editor\\Unity.exe"], ram: 16, vram: 4, keep: &["unity"] },
];

/// Sync, chat, music and launchers: pausing them only delays their work while a heavy program runs.
const HEAVY_PAUSE: &[&str] = &[
    "onedrive.exe", "dropbox.exe", "googledrivefs.exe", "ms-teams.exe", "teams.exe", "skype.exe", "spotify.exe",
    "epicgameslauncher.exe", "eadesktop.exe", "ubisoftconnect.exe", "upc.exe", "battle.net.exe", "phoneexperiencehost.exe",
    "widgets.exe", "whatsapp.exe", "telegram.exe", "slack.exe", "zoom.exe",
];

// ---------------------------------------------------------------- profiles

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Opts {
    pub free_ram: bool,
    pub plan: bool,
    pub gpu: bool,
    pub priority: bool,
    pub pause: bool,
    /// Boost by itself when the program is opened (while this app is open).
    pub auto: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { free_ram: true, plan: true, gpu: true, priority: true, pause: true, auto: false }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// Lower-case program file names that belong to it.
    pub exes: Vec<String>,
    pub path: Option<String>,
    pub ram: u32,
    pub vram: u32,
    pub custom: bool,
    #[serde(default)]
    pub keep: Vec<String>,
    #[serde(default)]
    pub opts: Opts,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    custom: Vec<Profile>,
    opts: HashMap<String, Opts>,
}

fn saved_file() -> PathBuf {
    util::data_dir().join("heavy-apps.json")
}

fn save(profiles: &[Profile]) {
    let s = Saved {
        custom: profiles.iter().filter(|p| p.custom).cloned().collect(),
        opts: profiles.iter().filter(|p| !p.custom).map(|p| (p.id.clone(), p.opts)).collect(),
    };
    if let Ok(t) = serde_json::to_string_pretty(&s) {
        let _ = std::fs::write(saved_file(), t);
    }
}

/// Expands a path pattern where any folder level may hold one `*`.
fn expand(pattern: &str) -> Vec<PathBuf> {
    let p = util::expand_env(pattern);
    let mut parts = p.split('\\');
    let Some(first) = parts.next() else { return vec![] };
    let mut cur = vec![PathBuf::from(format!("{first}\\"))];
    for seg in parts {
        let mut next = Vec::new();
        for base in &cur {
            if let Some(star) = seg.find('*') {
                let (pre, post) = (seg[..star].to_lowercase(), seg[star + 1..].to_lowercase());
                if let Ok(rd) = std::fs::read_dir(base) {
                    for e in rd.flatten() {
                        let n = e.file_name().to_string_lossy().to_lowercase();
                        if n.starts_with(&pre) && n.ends_with(&post) && n.len() >= pre.len() + post.len() {
                            next.push(e.path());
                        }
                    }
                }
            } else {
                let c = base.join(seg);
                if c.exists() {
                    next.push(c);
                }
            }
        }
        cur = next;
        if cur.is_empty() {
            break;
        }
    }
    cur
}

fn app_path(exe: &str) -> Option<String> {
    for h in [Hive::Hklm, Hive::Hkcu] {
        if let Some(v) = reg::read_string(h, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}"), "") {
            let v = v.trim().trim_matches('"').to_string();
            if v.to_lowercase().ends_with(".exe") && Path::new(&v).exists() {
                return Some(v);
            }
        }
    }
    None
}

fn find_cat(c: &Cat) -> Option<String> {
    let mut found: Vec<PathBuf> = c.globs.iter().flat_map(|g| expand(g)).filter(|p| p.is_file()).collect();
    found.sort();
    // the newest version usually sorts last ("AutoCAD 2025" after "AutoCAD 2024")
    found.pop().map(|p| p.to_string_lossy().to_string()).or_else(|| app_path(c.exe))
}

/// Installed Vynoriq apps, read from the Windows list of installed programs.
fn vynoriq_apps() -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    let roots = [
        (Hive::Hklm, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (Hive::Hklm, "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (Hive::Hkcu, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    ];
    for (h, root) in roots {
        for k in reg::subkeys(h, root) {
            let key = format!("{root}\\{k}");
            let publisher = reg::read_string(h, &key, "Publisher").unwrap_or_default();
            if !publisher.to_lowercase().contains("vynoriq") {
                continue;
            }
            let Some(name) = reg::read_string(h, &key, "DisplayName") else { continue };
            let icon = reg::read_string(h, &key, "DisplayIcon").unwrap_or_default();
            let icon = icon.split(',').next().unwrap_or("").trim().trim_matches('"').to_string();
            let mut exe = (icon.to_lowercase().ends_with(".exe") && Path::new(&icon).exists() && !icon.to_lowercase().contains("unins")).then_some(icon);
            if exe.is_none() {
                if let Some(loc) = reg::read_string(h, &key, "InstallLocation") {
                    exe = std::fs::read_dir(loc.trim_matches('"')).ok().and_then(|rd| {
                        rd.flatten()
                            .map(|e| e.path())
                            .find(|p| p.extension().map(|x| x.eq_ignore_ascii_case("exe")).unwrap_or(false) && !p.to_string_lossy().to_lowercase().contains("unins"))
                            .map(|p| p.to_string_lossy().to_string())
                    });
                }
            }
            let Some(exe) = exe else { continue };
            let file = Path::new(&exe).file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
            if file.is_empty() || out.iter().any(|p| p.exes.contains(&file)) {
                continue;
            }
            let mut short = name.split(" version ").next().unwrap_or(&name).trim().to_string();
            // "Vynoriq Commercial 3.0.1" -> "Vynoriq Commercial"
            if let Some((head, last)) = short.rsplit_once(' ') {
                if last.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) && last.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    short = head.to_string();
                }
            }
            out.push(Profile {
                id: format!("vynoriq-{file}"),
                name: short,
                kind: "Vynoriq apps".into(),
                exes: vec![file],
                path: Some(exe),
                ram: 8,
                vram: 0,
                custom: false,
                keep: vec!["vynoriq".into()],
                opts: Opts::default(),
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn load_profiles() -> Vec<Profile> {
    let saved: Saved = std::fs::read_to_string(saved_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut v: Vec<Profile> = CATALOG
        .iter()
        .map(|c| Profile {
            id: c.id.into(),
            name: c.name.into(),
            kind: c.kind.into(),
            exes: vec![c.exe.into()],
            path: find_cat(c),
            ram: c.ram,
            vram: c.vram,
            custom: false,
            keep: c.keep.iter().map(|s| s.to_string()).collect(),
            opts: Opts::default(),
        })
        .collect();
    v.extend(vynoriq_apps());
    v.extend(saved.custom);
    for p in &mut v {
        if let Some(o) = saved.opts.get(&p.id) {
            p.opts = *o;
        }
    }
    v
}

pub fn custom_profile(path: &str) -> Profile {
    let file = Path::new(path).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let stem = Path::new(path).file_stem().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| file.clone());
    // the folder under Program Files names the maker, whose helper programs must keep running
    let lower = path.to_lowercase();
    let maker = lower
        .split('\\')
        .skip_while(|s| !s.starts_with("program files") && *s != "programs")
        .nth(1)
        .map(|s| s.to_string())
        .unwrap_or_default();
    Profile {
        id: format!("custom-{}", file.to_lowercase()),
        name: stem,
        kind: "Added by you".into(),
        exes: vec![file.to_lowercase()],
        path: Some(path.to_string()),
        ram: 8,
        vram: 0,
        custom: true,
        keep: if maker.is_empty() { vec![] } else { vec![maker] },
        opts: Opts::default(),
    }
}

// ---------------------------------------------------------------- shared state and the watcher

pub struct Session {
    pub id: String,
    pub name: String,
    pub exes: Vec<String>,
    pub entry: Option<u64>,
    pub practice: bool,
    pub since: String,
    started: Instant,
    boosted: HashSet<u32>,
    priority: bool,
    gone: u32,
    /// The program has been seen running at least once.
    seen: bool,
    pub planned: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Live {
    pub cpu_pc: f32,
    pub cpu_app: f32,
    pub ram_load: u32,
    pub ram_total: u64,
    pub app_ram: u64,
    pub commit: (u64, u64),
    pub gpu_app: f32,
    pub gpu_total: Option<f32>,
    pub vram: Option<(f32, f32)>,
    pub disk_app: u64,
    pub c_free: (u64, u64),
    pub diag: Vec<(Tone, String)>,
}

#[derive(Default)]
pub struct Core {
    pub profiles: Vec<Profile>,
    pub loaded: bool,
    pub session: Option<Session>,
    pub live: Option<Live>,
    pub running: HashSet<String>,
    pub starting: Option<String>,
}

struct Env {
    ctx: egui::Context,
    journal: Arc<Mutex<Journal>>,
    toasts: Arc<Mutex<Vec<(Tone, Vec<String>)>>>,
}

static CORE: OnceLock<Arc<Mutex<Core>>> = OnceLock::new();
static ENV: OnceLock<Env> = OnceLock::new();

pub fn core() -> Arc<Mutex<Core>> {
    CORE.get_or_init(Default::default).clone()
}

fn toast(tone: Tone, lines: Vec<String>) {
    if let Some(e) = ENV.get() {
        e.toasts.lock().unwrap().push((tone, lines));
        e.ctx.request_repaint();
    }
}

/// Starts the background watcher. Called once when the app opens.
pub fn start(ctx: &egui::Context, sh: &Shared) {
    if ENV.set(Env { ctx: ctx.clone(), journal: sh.journal.clone(), toasts: sh.toaster() }).is_err() {
        return;
    }
    std::thread::spawn(|| {
        let profiles = load_profiles();
        {
            let c = core();
            let mut c = c.lock().unwrap();
            c.profiles = profiles;
            c.loaded = true;
        }
        recover_left_over();
        watch();
    });
}

/// A boost from an earlier run that was never put back (the app was closed or crashed): put it back now
/// unless its program is still open.
fn recover_left_over() {
    let Some(env) = ENV.get() else { return };
    let ids: Vec<(u64, String)> = env.journal.lock().unwrap().active().filter(|e| e.area == AREA).map(|e| (e.id, e.title.clone())).collect();
    for (id, title) in ids {
        let o = env.journal.lock().unwrap().undo(id);
        toast(if o.ok { Tone::Info } else { Tone::Warn }, {
            let mut l = vec![format!("Put back a boost left from last time: {title}")];
            l.extend(o.lines.into_iter().skip(1));
            l
        });
    }
}

fn watch() {
    let mut sys = sysinfo::System::new();
    let kind = sysinfo::ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage().with_exe(sysinfo::UpdateKind::OnlyIfNotSet);
    let mut gpu = GpuSampler::new();
    let mut prev_running: HashSet<String> = HashSet::new();
    let mut tick: u64 = 0;
    let mut vram: Option<(f32, f32, f32)> = None;
    let interval = 2.0f32;
    loop {
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, kind);
        sys.refresh_cpu_usage();
        let gmap = gpu.as_mut().map(|g| g.sample()).unwrap_or_default();
        let cores = sys.cpus().len().max(1) as f32;
        let mut by_name: HashMap<String, Vec<u32>> = HashMap::new();
        for p in sys.processes().values() {
            by_name.entry(p.name().to_string_lossy().to_lowercase()).or_default().push(p.pid().as_u32());
        }
        let running: HashSet<String> = by_name.keys().cloned().collect();
        let c = core();
        let mut end: Option<(Option<u64>, bool, String, Vec<u32>)> = None;
        let mut auto_start: Option<Profile> = None;
        {
            let mut co = c.lock().unwrap();
            let has_session = co.session.is_some();
            if has_session {
                if tick % 3 == 0 {
                    vram = nvidia_now();
                }
                let sess = co.session.as_mut().unwrap();
                let pids: Vec<u32> = sess.exes.iter().filter_map(|e| by_name.get(e)).flatten().copied().collect();
                if pids.is_empty() {
                    // a program that is still starting gets a minute and a half; one that was open and closed does not
                    if sess.seen || sess.started.elapsed() > Duration::from_secs(90) {
                        sess.gone += 1;
                    }
                    if sess.gone >= 2 {
                        end = Some((sess.entry, sess.practice, sess.name.clone(), vec![]));
                    }
                } else {
                    sess.gone = 0;
                    sess.seen = true;
                    if sess.priority && !sess.practice {
                        for pid in &pids {
                            if sess.boosted.insert(*pid) {
                                let _ = procs::set_priority(*pid, procs::ABOVE_NORMAL_PRIORITY);
                            }
                        }
                    }
                }
                if end.is_none() && !pids.is_empty() {
                    let name = sess.name.clone();
                    let set: HashSet<u32> = pids.iter().copied().collect();
                    co.live = Some(measure(&sys, &set, &gmap, cores, vram, &name, interval));
                }
            } else {
                co.live = None;
                if co.starting.is_none() {
                    for p in &co.profiles {
                        if p.opts.auto && p.exes.iter().any(|e| running.contains(e) && !prev_running.contains(e)) && tick > 0 {
                            auto_start = Some(p.clone());
                            break;
                        }
                    }
                }
            }
            co.running = running.clone();
            if end.is_some() {
                co.session = None;
                co.live = None;
            }
        }
        if let Some((entry, practice, name, _)) = end {
            finish(entry, practice, &format!("{name} closed."));
        }
        if let Some(p) = auto_start {
            begin(p, false, None);
        }
        prev_running = running;
        tick += 1;
        if let Some(e) = ENV.get() {
            e.ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_secs_f32(interval));
    }
}

/// (memory used MB, memory total MB, use %) of the first NVIDIA card.
fn nvidia_now() -> Option<(f32, f32, f32)> {
    for e in ["C:\\Windows\\System32\\nvidia-smi.exe", "nvidia-smi.exe"] {
        if let Ok(out) = ps::exec(e, &["--query-gpu=memory.used,memory.total,utilization.gpu", "--format=csv,noheader,nounits"]) {
            let c: Vec<f32> = out.lines().next()?.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            if c.len() >= 3 {
                return Some((c[0], c[1], c[2]));
            }
        }
    }
    None
}

fn c_drive() -> (u64, u64) {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .find(|d| d.mount_point().to_string_lossy().eq_ignore_ascii_case("C:\\"))
        .map(|d| (d.available_space(), d.total_space()))
        .unwrap_or((0, 0))
}

fn measure(sys: &sysinfo::System, pids: &HashSet<u32>, gmap: &HashMap<u32, f32>, cores: f32, vram: Option<(f32, f32, f32)>, name: &str, interval: f32) -> Live {
    let m = procs::mem_status();
    let mut l = Live { cpu_pc: sys.global_cpu_usage(), ram_load: m.load_pct, ram_total: m.total, commit: (m.commit_total, m.commit_limit), c_free: c_drive(), ..Default::default() };
    let mut others_mem: HashMap<String, u64> = HashMap::new();
    let mut others_cpu: HashMap<String, f32> = HashMap::new();
    for p in sys.processes().values() {
        let pid = p.pid().as_u32();
        if pids.contains(&pid) {
            l.cpu_app += p.cpu_usage() / cores;
            l.app_ram += p.memory();
            l.gpu_app = l.gpu_app.max(gmap.get(&pid).copied().unwrap_or(0.0));
            let d = p.disk_usage();
            l.disk_app += ((d.read_bytes + d.written_bytes) as f32 / interval) as u64;
        } else {
            let n = p.name().to_string_lossy().to_string();
            *others_mem.entry(n.clone()).or_default() += p.memory();
            *others_cpu.entry(n).or_default() += p.cpu_usage() / cores;
        }
    }
    if let Some((u, t, g)) = vram {
        l.vram = Some((u, t));
        l.gpu_total = Some(g);
    }
    let top_mem = others_mem.into_iter().filter(|(n, _)| !n.eq_ignore_ascii_case("memory compression")).max_by_key(|x| x.1);
    let top_cpu = others_cpu.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
    let mut d: Vec<(Tone, String)> = Vec::new();
    if l.ram_load >= 90 {
        let who = top_mem.map(|(n, b)| format!(" The biggest other program is {n} ({}).", fmt_bytes(b))).unwrap_or_default();
        d.push((Tone::Bad, format!("Memory is {}% full, so Windows is moving parts of {name} to the disk and it stutters. Close programs you are not using.{who}", l.ram_load)));
    } else if l.ram_load >= 80 {
        d.push((Tone::Warn, format!("Memory is {}% full. A bigger project may slow down soon.", l.ram_load)));
    }
    if l.commit.1 > 0 && l.commit.0 as f64 / l.commit.1 as f64 > 0.9 {
        d.push((Tone::Bad, "Memory plus page file is almost used up. Save your work: the program can crash on the next big step.".into()));
    }
    if l.cpu_pc >= 90.0 {
        if l.cpu_app >= 55.0 {
            d.push((Tone::Info, format!("{name} is using the whole processor. That is normal while it renders, exports or calculates.")));
        } else if let Some((n, c)) = &top_cpu {
            d.push((Tone::Warn, format!("Other programs are keeping the processor busy. The busiest is {n} ({c:.0}%).")));
        }
    }
    if let Some((u, t)) = l.vram {
        if t > 0.0 && u / t >= 0.92 {
            d.push((Tone::Warn, format!("Video memory is almost full ({:.1} of {:.1} GB). Lower the viewport or texture quality, or close browsers and other programs that use the graphics card.", u / 1024.0, t / 1024.0)));
        }
    }
    if l.gpu_app >= 95.0 {
        d.push((Tone::Info, "The graphics card is fully used by this program. That is normal while it renders or plays back.".into()));
    }
    if l.disk_app >= 150 << 20 {
        d.push((Tone::Info, format!("{name} is reading and writing {}/s. Keep projects and caches on the fastest SSD.", fmt_bytes(l.disk_app))));
    }
    if l.c_free.1 > 0 && (l.c_free.0 as f64 / l.c_free.1 as f64) < 0.05 {
        d.push((Tone::Bad, format!("Drive C: has only {} free. Autosave, cache and temp files need room there.", fmt_bytes(l.c_free.0))));
    }
    if d.is_empty() {
        d.push((Tone::Good, format!("Nothing is holding {name} back right now.")));
    }
    l.diag = d;
    l
}

/// Background apps that can be paused for this program, with whether they are picked by default.
pub fn pause_candidates(p: &Profile) -> Vec<(String, u64, bool)> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let me = std::process::id();
    let mut m: HashMap<String, (String, u64)> = HashMap::new();
    for pr in sys.processes().values() {
        let n = pr.name().to_string_lossy().to_string();
        let ln = n.to_lowercase();
        let exe = pr.exe().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if pr.pid().as_u32() == me
            || procs::is_protected(&n)
            || exe.is_empty()
            || exe.contains("\\windows\\")
            || boost::NEVER_PAUSE.contains(&ln.as_str())
            || p.exes.contains(&ln)
            || p.keep.iter().any(|k| ln.contains(k.as_str()) || exe.contains(k.as_str()))
            || ln.contains("msedgewebview2")
        {
            continue;
        }
        let e = m.entry(ln).or_insert((n, 0));
        e.1 += pr.memory();
    }
    let mut v: Vec<(String, u64, bool)> = m.into_iter().map(|(ln, (n, b))| (n, b, HEAVY_PAUSE.contains(&ln.as_str()))).filter(|c| c.2 || c.1 > 60 << 20).collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)));
    v.truncate(20);
    v
}

fn launch(path: &str) -> Result<(), String> {
    if !Path::new(path).exists() {
        return Err(format!("{path} is not there any more"));
    }
    // From an administrator window, start it through Explorer so the program runs as the normal user.
    let r = if shell::is_admin() {
        std::process::Command::new("explorer.exe").arg(path).spawn()
    } else {
        std::process::Command::new(path).current_dir(Path::new(path).parent().unwrap_or(Path::new("C:\\"))).spawn()
    };
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Starts a boost on a worker thread. `launch_it` opens the program first; `picks` are the apps to pause
/// (None = the usual sync, chat and launcher apps).
pub fn begin(p: Profile, launch_it: bool, picks: Option<Vec<String>>) {
    {
        let c = core();
        let mut co = c.lock().unwrap();
        if co.session.is_some() || co.starting.is_some() {
            drop(co);
            toast(Tone::Info, vec!["Another program is boosted right now. Stop it first.".into()]);
            return;
        }
        co.starting = Some(format!("Getting the PC ready for {}...", p.name));
    }
    std::thread::spawn(move || {
        let practice = util::dry_run();
        let mut lines: Vec<String> = Vec::new();
        let o = p.opts;
        if o.free_ram {
            let r = boost::free_ram(practice);
            if !practice {
                lines.push(format!("Free RAM before start: {} → {}", fmt_bytes(r.before), fmt_bytes(r.after)));
            }
        }
        let mut launched = false;
        let running_now = |p: &Profile| -> Vec<(u32, String)> {
            p.exes.iter().flat_map(|e| boost::pids_of(e).into_iter().map(move |pid| (pid, e.clone()))).collect()
        };
        if launch_it && running_now(&p).is_empty() {
            match (&p.path, practice) {
                (Some(path), false) => match launch(path) {
                    Ok(()) => launched = true,
                    Err(e) => lines.push(format!("Could not open {}: {e}", p.name)),
                },
                (Some(_), true) => lines.push(format!("Practice mode: {} was not opened.", p.name)),
                (None, _) => lines.push(format!("{} was not found on this PC.", p.name)),
            }
        }
        // wait for it to show up (up to 90 seconds)
        let mut pids = running_now(&p);
        if launched {
            let t = Instant::now();
            while pids.is_empty() && t.elapsed() < Duration::from_secs(90) {
                std::thread::sleep(Duration::from_millis(700));
                pids = running_now(&p);
            }
        }
        let mut changes = Vec::new();
        if o.plan {
            let plans = boost::power_plans();
            let cur = plans.iter().find(|x| x.active).cloned();
            let target = plans.iter().find(|x| x.guid == boost::ULTIMATE).or_else(|| plans.iter().find(|x| x.guid == boost::HIGH)).cloned();
            if let (Some(t), Some(c)) = (target, cur) {
                if t.guid != c.guid {
                    changes.push(Change::PowerPlan { old: c.guid, new: t.guid, label: t.name });
                }
            }
        }
        if o.gpu {
            if let Some(path) = &p.path {
                let old = reg::read(Hive::Hkcu, GPU_KEY, path);
                let want = "GpuPreference=2;";
                if old.as_ref().and_then(|v| v.as_string()).map(|s| s.contains("GpuPreference=2")) != Some(true) {
                    changes.push(Change::Reg { hive: Hive::Hkcu, path: GPU_KEY.into(), name: path.clone(), old, new: Some(RawVal::sz(want)) });
                }
            }
        }
        if o.priority && !pids.is_empty() {
            for (pid, name) in &pids {
                let old = procs::priority(*pid);
                if old == procs::NORMAL_PRIORITY {
                    changes.push(Change::Priority { pid: *pid, name: name.clone(), old, new: procs::ABOVE_NORMAL_PRIORITY });
                }
            }
        }
        if o.pause {
            let names: Vec<String> = picks.unwrap_or_else(|| pause_candidates(&p).into_iter().filter(|c| c.2).map(|c| c.0).collect());
            for n in names {
                for pid in boost::pids_of(&n) {
                    changes.push(Change::Suspend { pid, name: n.clone() });
                }
            }
        }
        let planned: Vec<String> = changes.iter().map(|c| c.describe()).collect();
        let title = format!("Heavy app mode: {}", p.name);
        let env = ENV.get().expect("started");
        let out = if changes.is_empty() {
            crate::journal::Outcome { ok: true, lines: vec![format!("{} is ready: the PC was already set up for it.", p.name)], id: None }
        } else {
            env.journal.lock().unwrap().apply(AREA, &title, changes)
        };
        let ok = out.ok;
        lines.splice(0..0, out.lines);
        let c = core();
        {
            let mut co = c.lock().unwrap();
            co.starting = None;
            if ok {
                co.session = Some(Session {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    exes: p.exes.clone(),
                    entry: out.id,
                    practice,
                    since: chrono::Local::now().format("%H:%M").to_string(),
                    started: Instant::now(),
                    boosted: pids.iter().map(|x| x.0).collect(),
                    priority: o.priority,
                    gone: 0,
                    seen: !pids.is_empty(),
                    planned,
                });
            }
        }
        if ok {
            lines.push(format!("Everything goes back by itself when {} closes.", p.name));
        }
        toast(if ok { Tone::Good } else { Tone::Bad }, lines);
    });
}

fn finish(entry: Option<u64>, practice: bool, why: &str) {
    let Some(env) = ENV.get() else { return };
    let mut lines = vec![why.to_string()];
    match (entry, practice) {
        (_, true) => lines.push("Practice mode: the power plan, graphics setting, priority and paused apps would now be put back.".into()),
        (Some(id), false) => {
            let o = env.journal.lock().unwrap().undo(id);
            lines.push(if o.ok { "Everything is back as it was: power plan, graphics setting, priority and paused apps.".into() } else { "Some changes could not be put back:".into() });
            lines.extend(o.lines.into_iter().skip(1));
        }
        (None, false) => lines.push("Nothing needed putting back.".into()),
    }
    toast(Tone::Good, lines);
}

/// Stops the boost now, while the program keeps running.
pub fn stop() {
    let c = core();
    let s = c.lock().unwrap().session.take();
    if let Some(s) = s {
        if !s.practice {
            for pid in &s.boosted {
                if procs::priority(*pid) == procs::ABOVE_NORMAL_PRIORITY {
                    let _ = procs::set_priority(*pid, procs::NORMAL_PRIORITY);
                }
            }
        }
        c.lock().unwrap().live = None;
        let name = s.name.clone();
        std::thread::spawn(move || finish(s.entry, s.practice, &format!("Stopped the boost for {name}.")));
    }
}

/// Called when the app closes: paused apps must never stay paused.
pub fn on_exit() {
    let c = core();
    let s = c.lock().unwrap().session.take();
    if let (Some(s), Some(env)) = (s, ENV.get()) {
        if let (Some(id), false) = (s.entry, s.practice) {
            let _ = env.journal.lock().unwrap().undo(id);
        }
    }
}

// ---------------------------------------------------------------- checks

#[derive(Clone, Default)]
pub struct Checks {
    ram_total: u64,
    vram_gb: Option<f32>,
    gpu_name: String,
    page_auto: bool,
    page_mb: u64,
    page_peak: u64,
    page_where: String,
    c: (u64, u64),
    plan: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PageInfo {
    auto: Option<bool>,
    size: Option<u64>,
    peak: Option<u64>,
    #[serde(rename = "Where")]
    where_: Option<String>,
}

fn run_checks() -> Checks {
    let m = procs::mem_status();
    let mut k = Checks { ram_total: m.total, c: c_drive(), ..Default::default() };
    if let Some((_, t, _)) = nvidia_now() {
        k.vram_gb = Some(t / 1024.0);
    }
    k.gpu_name = ps::exec("C:\\Windows\\System32\\nvidia-smi.exe", &["--query-gpu=name", "--format=csv,noheader"]).ok().and_then(|s| s.lines().next().map(|l| l.trim().to_string())).unwrap_or_default();
    if let Ok(pi) = ps::one::<PageInfo>(
        "$u=@(Get-CimInstance Win32_PageFileUsage);[pscustomobject]@{Auto=[bool](Get-CimInstance Win32_ComputerSystem).AutomaticManagedPagefile;Size=[uint64](($u|Measure-Object AllocatedBaseSize -Sum).Sum);Peak=[uint64](($u|Measure-Object PeakUsage -Sum).Sum);Where=(($u|ForEach-Object Name) -join ', ')}",
    ) {
        k.page_auto = pi.auto.unwrap_or(false);
        k.page_mb = pi.size.unwrap_or(0);
        k.page_peak = pi.peak.unwrap_or(0);
        k.page_where = pi.where_.unwrap_or_default();
    }
    k.plan = boost::power_plans().into_iter().find(|p| p.active).map(|p| p.name).unwrap_or_default();
    k
}

fn gb(b: u64) -> u32 {
    ((b as f64) / (1u64 << 30) as f64).round() as u32
}

// ---------------------------------------------------------------- page

#[derive(Default)]
pub struct HeavyPage {
    checks: Job<Checks>,
    k: Option<Checks>,
    show_all: bool,
    edit: Option<String>,
    picks: Vec<(String, u64, bool)>,
    pick_dialog: Job<Option<String>>,
    path_input: String,
}

impl HeavyPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if self.k.is_none() && !self.checks.running() {
            self.checks.start(&ctx, |_| run_checks());
        }
        if let Some(k) = self.checks.poll(&ctx) {
            self.k = Some(k);
        }
        if let Some(Some(path)) = self.pick_dialog.poll(&ctx) {
            self.add_custom(&path, sh);
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
        let c = core();
        ui::page_header(ui, "Heavy apps", "Give big programs like AutoCAD, Revit, Primavera, Photoshop, Premiere or Blender the whole PC while they run. Everything goes back by itself when you close them.");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            self.live_card(ui, &c);
            self.checks_card(ui, sh);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui::section(ui, "Programs");
                ui.add_space(12.0);
                ui.checkbox(&mut self.show_all, "Show programs not found on this PC");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.pick_dialog.running() {
                        ui.spinner();
                    } else if ui::secondary(ui, "Add a program...").clicked() {
                        self.pick_dialog.start(&ctx, |_| pick_exe());
                    }
                });
            });
            let (profiles, running, busy, sess_id) = {
                let co = c.lock().unwrap();
                (co.profiles.clone(), co.running.clone(), co.session.is_some() || co.starting.is_some(), co.session.as_ref().map(|s| s.id.clone()))
            };
            if profiles.is_empty() {
                ui::spinner_line(ui, "Looking for installed programs...");
                return;
            }
            let ram_total = self.k.as_ref().map(|k| k.ram_total).unwrap_or(0);
            let vram = self.k.as_ref().and_then(|k| k.vram_gb);
            let mut kinds: Vec<String> = Vec::new();
            for p in &profiles {
                if !kinds.contains(&p.kind) {
                    kinds.push(p.kind.clone());
                }
            }
            let action: std::cell::RefCell<Option<(String, &'static str)>> = Default::default();
            for kind in kinds {
                let list: Vec<&Profile> = profiles.iter().filter(|p| p.kind == kind && (self.show_all || p.path.is_some())).collect();
                if list.is_empty() {
                    continue;
                }
                ui.add_space(4.0);
                ui.label(RichText::new(&kind).color(ui::pal(ui).muted));
                let cells: Vec<ui::Cell<'_>> = list
                    .into_iter()
                    .map(|p| -> ui::Cell<'_> {
                        let act = &action;
                        let is_running = p.exes.iter().any(|e| running.contains(e));
                        let boosted = sess_id.as_deref() == Some(p.id.as_str());
                        Box::new(move |ui: &mut Ui, w: f32| {
                            ui::cell_card(ui, w, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(ui::semibold(&p.name, 15.0));
                                    if boosted {
                                        ui::pill(ui, "Boosted", Tone::Good);
                                    } else if is_running {
                                        ui::pill(ui, "Open", Tone::Info);
                                    } else if p.path.is_none() {
                                        ui::pill(ui, "Not found", Tone::Muted);
                                    }
                                    if p.opts.auto {
                                        ui::pill(ui, "Auto", Tone::Info);
                                    }
                                });
                                let need_ok = ram_total == 0 || gb(ram_total) + 1 >= p.ram;
                                let mut need = format!("Suggested: {} GB RAM", p.ram);
                                if p.vram > 0 {
                                    need.push_str(&format!(" · {} GB video memory", p.vram));
                                }
                                let vram_ok = p.vram == 0 || vram.map(|v| v + 0.5 >= p.vram as f32).unwrap_or(true);
                                ui.label(RichText::new(need).small().color(if need_ok && vram_ok { ui::pal(ui).muted } else { ui::pal(ui).warn }));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if boosted {
                                        if ui::secondary(ui, "Stop boost").clicked() {
                                            *act.borrow_mut() = Some((p.id.clone(), "stop"));
                                        }
                                    } else {
                                        ui.add_enabled_ui(!busy && p.path.is_some(), |ui| {
                                            if is_running {
                                                if ui::primary(ui, "Boost now").clicked() {
                                                    *act.borrow_mut() = Some((p.id.clone(), "boost"));
                                                }
                                            } else if ui::primary(ui, "Open boosted").clicked() {
                                                *act.borrow_mut() = Some((p.id.clone(), "launch"));
                                            }
                                        });
                                    }
                                    if ui::secondary(ui, "Options").clicked() {
                                        *act.borrow_mut() = Some((p.id.clone(), "edit"));
                                    }
                                });
                            });
                        })
                    })
                    .collect();
                ui::flow(ui, 300.0, cells);
            }
            if let Some((id, what)) = action.into_inner() {
                let Some(p) = profiles.iter().find(|p| p.id == id).cloned() else { return };
                match what {
                    "stop" => stop(),
                    "boost" => begin(p, false, None),
                    "launch" => begin(p, true, None),
                    _ => {
                        self.picks = pause_candidates(&p);
                        self.edit = Some(id);
                    }
                }
            }
            ui.add_space(8.0);
            ui::small(ui, "Not listed? Use Add a program and pick its .exe file, or paste its path here:");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.path_input).hint_text("C:\\Program Files\\...\\program.exe").desired_width(420.0));
                let ok = self.path_input.trim().to_lowercase().ends_with(".exe") && Path::new(self.path_input.trim().trim_matches('"')).is_file();
                if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
                    let path = self.path_input.trim().trim_matches('"').to_string();
                    self.add_custom(&path, sh);
                    self.path_input.clear();
                }
            });
        });
        self.edit_modal(&ctx, &c);
    }

    fn add_custom(&mut self, path: &str, sh: &Shared) {
        let c = core();
        let mut co = c.lock().unwrap();
        let p = custom_profile(path);
        if co.profiles.iter().any(|x| x.exes == p.exes) {
            sh.info(format!("{} is already in the list.", p.name));
            return;
        }
        sh.info(format!("Added {}. Press Options to choose what its boost does.", p.name));
        co.profiles.push(p);
        save(&co.profiles);
    }

    fn live_card(&mut self, ui: &mut Ui, c: &Arc<Mutex<Core>>) {
        let (starting, sess, live) = {
            let co = c.lock().unwrap();
            (co.starting.clone(), co.session.as_ref().map(|s| (s.name.clone(), s.since.clone(), s.practice, s.planned.clone())), co.live.clone())
        };
        if let Some(t) = starting {
            ui::card(ui, |ui| ui::spinner_line(ui, &t));
            ui.add_space(8.0);
            return;
        }
        let Some((name, since, practice, planned)) = sess else { return };
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(ui::icon(ui::ic::SPEED, 20.0).color(ui::pal(ui).accent));
                ui.label(ui::semibold(format!("{name} is boosted"), 18.0));
                ui::pill(ui, &format!("since {since}"), Tone::Good);
                if practice {
                    ui::pill(ui, "Practice: nothing was changed", Tone::Warn);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui::secondary(ui, "Stop and put everything back").clicked() {
                        stop();
                    }
                });
            });
            match &live {
                None => ui::spinner_line(ui, &format!("Waiting for {name} to start...")),
                Some(l) => {
                    let ram_t = if l.ram_load >= 90 { Tone::Bad } else if l.ram_load >= 80 { Tone::Warn } else { Tone::Good };
                    let mut items = vec![
                        ("Processor (whole PC)", format!("{:.0}%", l.cpu_pc), Some(if l.cpu_pc >= 90.0 { Tone::Warn } else { Tone::Good })),
                        ("Processor used by it", format!("{:.0}%", l.cpu_app), None),
                        ("Memory used by it", fmt_bytes(l.app_ram), None),
                        ("Memory (whole PC)", format!("{}%", l.ram_load), Some(ram_t)),
                        ("Graphics card used by it", format!("{:.0}%", l.gpu_app), None),
                    ];
                    if let Some((u, t)) = l.vram {
                        let pct = if t > 0.0 { u / t } else { 0.0 };
                        items.push(("Video memory", format!("{:.1} of {:.0} GB", u / 1024.0, t / 1024.0), Some(if pct >= 0.92 { Tone::Warn } else { Tone::Good })));
                    }
                    items.push(("Disk use by it", format!("{}/s", fmt_bytes(l.disk_app)), None));
                    let cf = if l.c_free.1 > 0 { l.c_free.0 as f64 / l.c_free.1 as f64 } else { 1.0 };
                    items.push(("Free on C:", fmt_bytes(l.c_free.0), Some(if cf < 0.05 { Tone::Bad } else if cf < 0.1 { Tone::Warn } else { Tone::Good })));
                    ui::stats(ui, 170.0, items);
                    ui.add_space(4.0);
                    ui.label(ui::semibold("What is slowing it down", 15.0));
                    for (t, s) in &l.diag {
                        ui::status_line(ui, *t, s);
                    }
                }
            }
            if !planned.is_empty() {
                ui.collapsing(format!("What this boost changed ({})", planned.len()), |ui| {
                    for s in &planned {
                        ui::small(ui, s.as_str());
                    }
                });
            }
        });
        ui.add_space(8.0);
    }

    fn checks_card(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(ui::semibold("Is this PC ready for heavy work?", 16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.checks.running() && ui.small_button("Check again").clicked() {
                        self.k = None;
                    }
                });
            });
            let Some(k) = &self.k else {
                ui::spinner_line(ui, "Checking memory, graphics card, page file and drive C:...");
                return;
            };
            ui::status_line(ui, Tone::Good, &format!("Memory: {} GB{}", gb(k.ram_total), if gb(k.ram_total) < 16 { ". Most CAD, video and 3D programs want 16 GB or more." } else { "." }));
            match k.vram_gb {
                Some(v) => ui::status_line(ui, if v < 4.0 { Tone::Warn } else { Tone::Good }, &format!("Graphics card: {} with {:.0} GB video memory.", if k.gpu_name.is_empty() { "NVIDIA" } else { &k.gpu_name }, v)),
                None => ui::status_line(ui, Tone::Muted, "Graphics card memory could not be read (it is shown for NVIDIA cards)."),
            }
            let (free, total) = k.c;
            let frac = if total > 0 { free as f64 / total as f64 } else { 1.0 };
            if frac < 0.10 || free < 30 << 30 {
                let pf = if k.page_where.to_lowercase().contains("c:") { ", and Windows needs room there for the page file" } else { "" };
                ui::status_line(ui, Tone::Bad, &format!("Drive C: has only {} free. Heavy programs keep cache, autosave and temp files on C:{pf}. Aim for at least 30 GB free.", fmt_bytes(free)));
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    if ui.small_button("Open Cleaner").clicked() {
                        sh.goto = Some(crate::app::Page::Cleaner);
                    }
                    if ui.small_button("See what fills C:").clicked() {
                        sh.goto = Some(crate::app::Page::Disk);
                    }
                });
            } else {
                ui::status_line(ui, Tone::Good, &format!("Drive C: has {} free.", fmt_bytes(free)));
            }
            if k.page_mb == 0 && !k.page_auto {
                ui::status_line(ui, Tone::Bad, "There is no page file. Big projects can crash when memory runs out.");
            } else if k.page_auto {
                ui::status_line(ui, Tone::Good, &format!("Page file: managed by Windows ({} now, {} at most so far{}).", fmt_bytes(k.page_mb << 20), fmt_bytes(k.page_peak << 20), if k.page_where.is_empty() { String::new() } else { format!(", on {}", k.page_where) }));
            } else if k.page_mb < 8192 {
                ui::status_line(ui, Tone::Warn, &format!("Page file is fixed at {}. That is small for big projects; letting Windows manage it is safer.", fmt_bytes(k.page_mb << 20)));
            } else {
                ui::status_line(ui, Tone::Good, &format!("Page file: fixed at {}.", fmt_bytes(k.page_mb << 20)));
            }
            if !k.page_auto || k.page_mb == 0 {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    if ui.small_button("Open page file settings").clicked() {
                        let _ = std::process::Command::new("SystemPropertiesPerformance.exe").spawn();
                    }
                    ui::small(ui, "Advanced tab > Virtual memory > Change. Windows asks for a restart after this change, so this app does not change it for you.");
                });
            }
            if !k.plan.is_empty() {
                ui::status_line(ui, Tone::Info, &format!("Power plan now: {}. A boost switches to High performance only while the program runs.", k.plan));
            }
        });
    }

    fn edit_modal(&mut self, ctx: &egui::Context, c: &Arc<Mutex<Core>>) {
        let Some(id) = self.edit.clone() else { return };
        let Some(mut p) = c.lock().unwrap().profiles.iter().find(|p| p.id == id).cloned() else {
            self.edit = None;
            return;
        };
        let before = p.opts;
        let mut close = false;
        let mut remove = false;
        let mut boost_now: Option<bool> = None;
        egui::Modal::new("heavy-edit".into()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(ui::semibold(format!("{}: what the boost does", p.name), 18.0));
            match &p.path {
                Some(path) => ui::small(ui, path.as_str()),
                None => ui::small(ui, "Not found on this PC."),
            }
            ui.add_space(6.0);
            let o = &mut p.opts;
            opt(ui, &mut o.free_ram, "Free up RAM before it starts", "Other programs give back memory they are not using. Nothing to undo.");
            opt(ui, &mut o.plan, "Use the High performance power plan", "The processor stays at full speed instead of saving power. Put back when the program closes.");
            opt(ui, &mut o.gpu, "Run it on the strongest graphics card", "Same as Settings > Display > Graphics > High performance. Matters on laptops with two graphics chips. Put back when it closes.");
            opt(ui, &mut o.priority, "Give it above-normal processor priority", "It gets the processor first when other programs want it too. Never \"high\" or \"realtime\", which can freeze Windows.");
            opt(ui, &mut o.pause, "Pause background apps while it runs", "They stay open but wait until the program closes.");
            if o.pause {
                ui.indent("picks", |ui| {
                    if self.picks.is_empty() {
                        ui::small(ui, "No background apps to pause right now.");
                    }
                    for (n, b, pick) in &mut self.picks {
                        ui.horizontal(|ui| {
                            ui.checkbox(pick, n.as_str());
                            ui.label(RichText::new(fmt_bytes(*b)).small().color(ui::pal(ui).muted));
                        });
                    }
                    ui::small(ui, "Helpers of this program (licence, sync, render services) are never listed here.");
                });
            }
            ui.separator();
            opt(ui, &mut o.auto, "Boost by itself when I open it", "While this app is open (it can sit in the background), a boost starts when the program starts and stops when it closes.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui::primary(ui, "Save").clicked() {
                    close = true;
                }
                if p.path.is_some() && ui::secondary(ui, "Save and open boosted").clicked() {
                    close = true;
                    boost_now = Some(true);
                }
                if ui::secondary(ui, "Cancel").clicked() {
                    p.opts = before;
                    self.edit = None;
                }
                if p.custom {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Remove from list").clicked() {
                            remove = true;
                        }
                    });
                }
            });
        });
        if self.edit.is_none() {
            return;
        }
        if close || remove {
            let mut co = c.lock().unwrap();
            if remove {
                co.profiles.retain(|x| x.id != id);
            } else if let Some(x) = co.profiles.iter_mut().find(|x| x.id == id) {
                x.opts = p.opts;
            }
            save(&co.profiles);
            drop(co);
            self.edit = None;
            if let Some(l) = boost_now {
                let picks = self.picks.iter().filter(|x| x.2).map(|x| x.0.clone()).collect();
                begin(p, l, Some(picks));
            }
        }
    }
}

fn opt(ui: &mut Ui, v: &mut bool, title: &str, help: &str) {
    ui.checkbox(v, RichText::new(title).strong());
    ui.horizontal(|ui| {
        ui.add_space(26.0);
        ui.label(RichText::new(help).small().color(ui::pal(ui).muted));
    });
    ui.add_space(2.0);
}

/// Windows' own file picker, through PowerShell (no extra library).
fn pick_exe() -> Option<String> {
    let out = ps::run(
        "Add-Type -AssemblyName System.Windows.Forms;$f=New-Object System.Windows.Forms.Form -Property @{TopMost=$true};$d=New-Object System.Windows.Forms.OpenFileDialog;$d.Title='Pick the program';$d.Filter='Programs (*.exe)|*.exe';$d.InitialDirectory=$env:ProgramFiles;if($d.ShowDialog($f) -eq 'OK'){$d.FileName}",
    )
    .ok()?;
    let p = out.trim().to_string();
    (!p.is_empty()).then_some(p)
}
