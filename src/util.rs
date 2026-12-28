//! Small helpers shared by every page.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Product name shown in the window and the sidebar. Change it here only.
pub const APP_NAME: &str = "Sparvyn Pro";

/// Set while taking a `--shot` picture: the mouse is ignored so the picture is not moved by it.
pub static SHOT_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// `--film DIR --frames N`: render the Live PC 3D as a vertical 1080x1920 film, one picture per frame.
pub static FILM: std::sync::OnceLock<(std::path::PathBuf, u32)> = std::sync::OnceLock::new();
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Folder under %LOCALAPPDATA% that holds the undo journal, settings and score history.
pub const DATA_DIR: &str = "Vynoriq\\Sparvyn";

static DRY_RUN: AtomicBool = AtomicBool::new(false);

/// `--query` and `--scan` start options (used for demos and screenshots).
pub static START_QUERY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub static START_SCAN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Practice mode: every change is only described, nothing on the PC is touched.
pub fn dry_run() -> bool {
    DRY_RUN.load(Ordering::Relaxed)
}
pub fn set_dry_run(v: bool) {
    DRY_RUN.store(v, Ordering::Relaxed)
}

pub fn data_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let d = base.join(DATA_DIR);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn fmt_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

pub fn now_str() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// Expands %VARS% in a path the way Explorer does.
pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        if let Some(b) = after.find('%') {
            let name = &after[..b];
            match std::env::var(name) {
                Ok(v) => out.push_str(&v),
                Err(_) => {
                    out.push('%');
                    out.push_str(name);
                    out.push('%');
                }
            }
            rest = &after[b + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Pulls the program path out of a command line such as `"C:\x\a.exe" --min` or `C:\x\a.exe /s`.
pub fn exe_from_command(cmd: &str) -> String {
    let c = expand_env(cmd.trim());
    if let Some(stripped) = c.strip_prefix('"') {
        return stripped.split('"').next().unwrap_or("").to_string();
    }
    let lower = c.to_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd", ".lnk", ".dll"] {
        if let Some(p) = lower.find(ext) {
            return c[..p + ext.len()].to_string();
        }
    }
    c.split_whitespace().next().unwrap_or("").to_string()
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A background job with a progress line, polled from the UI every frame.
pub struct Job<T> {
    slot: Arc<Mutex<Option<T>>>,
    progress: Arc<Mutex<String>>,
    running: bool,
}

#[derive(Clone)]
pub struct Progress(Arc<Mutex<String>>);
impl Progress {
    pub fn set(&self, s: impl Into<String>) {
        if let Ok(mut g) = self.0.lock() {
            *g = s.into();
        }
    }
}

impl<T: Send + 'static> Default for Job<T> {
    fn default() -> Self {
        Self { slot: Arc::new(Mutex::new(None)), progress: Arc::new(Mutex::new(String::new())), running: false }
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn start(&mut self, ctx: &egui::Context, f: impl FnOnce(Progress) -> T + Send + 'static) {
        if self.running {
            return;
        }
        self.running = true;
        let slot = self.slot.clone();
        let prog = Progress(self.progress.clone());
        prog.set("");
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = f(prog);
            if let Ok(mut g) = slot.lock() {
                *g = Some(r);
            }
            ctx.request_repaint();
        });
    }
    /// Returns the result once, when the job has finished.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<T> {
        if !self.running {
            return None;
        }
        let r = self.slot.lock().ok().and_then(|mut g| g.take());
        if r.is_some() {
            self.running = false;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        r
    }
    pub fn running(&self) -> bool {
        self.running
    }
    pub fn progress(&self) -> String {
        self.progress.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// 2022193 -> "2,022,193".
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (k, c) in s.chars().enumerate() {
        if k > 0 && (s.len() - k) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
