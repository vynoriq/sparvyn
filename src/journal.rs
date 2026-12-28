//! The undo journal. Every change the app makes is described first (old value and new value),
//! then applied, then saved to disk, so it can be reversed later with one click.
//! In practice mode the same description is shown but nothing is applied.

use crate::sys::{ps, reg, reg::Hive, reg::RawVal, shell};
use crate::util;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    /// Set (new = Some) or remove (new = None) one registry value. `old` None means it did not exist.
    Reg { hive: Hive, path: String, name: String, old: Option<RawVal>, new: Option<RawVal> },
    /// Turn a scheduled task on or off.
    Task { path: String, name: String, enable: bool },
    /// Switch the active power plan.
    PowerPlan { old: String, new: String, label: String },
    /// Pause a running program (resumed on undo).
    Suspend { pid: u32, name: String },
    /// Remove a built-in Store app for this user. Undo opens its Store page.
    Appx { full_name: String, family: String, display: String },
    /// Export a registry key to a .reg backup, then delete it. Undo imports the backup.
    RegKeyDelete { hive: Hive, path: String, backup: String },
    /// Move files or folders to the Recycle Bin.
    Recycle { paths: Vec<String> },
    /// Change a running program's CPU priority (put back on undo, if the program is still open).
    Priority { pid: u32, name: String, old: u32, new: u32 },
}

impl Change {
    pub fn describe(&self) -> String {
        match self {
            Change::Reg { hive, path, name, old, new } => {
                let o = old.as_ref().map(|v| v.display()).unwrap_or_else(|| "not set".into());
                let n = new.as_ref().map(|v| v.display()).unwrap_or_else(|| "removed".into());
                format!("{}\\{}  [{}]  {} -> {}", hive.label(), path, if name.is_empty() { "(Default)" } else { name }, o, n)
            }
            Change::Task { path, name, enable } => {
                format!("Scheduled task {}{} -> {}", path, name, if *enable { "on" } else { "off" })
            }
            Change::PowerPlan { label, .. } => format!("Power plan -> {label}"),
            Change::Suspend { name, pid } => format!("Pause {name} (process {pid})"),
            Change::Appx { display, .. } => format!("Remove built-in app {display}"),
            Change::RegKeyDelete { hive, path, .. } => format!("Delete registry key {}\\{} (backup kept)", hive.label(), path),
            Change::Priority { pid, name, new, .. } => {
                format!("Give {name} (process {pid}) {} processor priority", if *new == crate::sys::procs::ABOVE_NORMAL_PRIORITY { "above normal" } else { "a different" })
            }
            Change::Recycle { paths } => {
                if paths.len() == 1 {
                    format!("Move to Recycle Bin: {}", paths[0])
                } else {
                    format!("Move {} items to the Recycle Bin", paths.len())
                }
            }
        }
    }

    fn apply(&mut self) -> Result<(), String> {
        match self {
            Change::Reg { hive, path, name, new, .. } => match new {
                Some(v) => reg::write(*hive, path, name, v),
                None => reg::delete_value(*hive, path, name),
            },
            Change::Task { path, name, enable } => {
                let verb = if *enable { "Enable" } else { "Disable" };
                ps::run(&format!(
                    "$ErrorActionPreference='Stop';try{{{verb}-ScheduledTask -TaskPath {} -TaskName {} | Out-Null;'ok'}}catch{{$_.Exception.Message}}",
                    ps::q(path),
                    ps::q(name)
                ))
                .and_then(|o| if o.trim() == "ok" { Ok(()) } else { Err(o.trim().to_string()) })
            }
            Change::PowerPlan { new, .. } => ps::exec("powercfg.exe", &["/setactive", new]).map(|_| ()),
            Change::Suspend { pid, .. } => crate::sys::procs::suspend(*pid),
            Change::Appx { full_name, .. } => ps::run(&format!(
                "$ErrorActionPreference='Stop';try{{Remove-AppxPackage -Package {} ;'ok'}}catch{{$_.Exception.Message}}",
                ps::q(full_name)
            ))
            .and_then(|o| if o.trim() == "ok" { Ok(()) } else { Err(o.trim().to_string()) }),
            Change::RegKeyDelete { hive, path, backup } => {
                let full = format!("{}\\{}", hive.label(), path);
                let dir = util::data_dir().join("reg-backups");
                let _ = std::fs::create_dir_all(&dir);
                let file = dir.join(format!("{}.reg", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
                ps::exec("reg.exe", &["export", &full, &file.to_string_lossy(), "/y"])?;
                *backup = file.to_string_lossy().to_string();
                ps::exec("reg.exe", &["delete", &full, "/f"]).map(|_| ())
            }
            Change::Recycle { paths } => shell::recycle(paths),
            Change::Priority { pid, new, .. } => crate::sys::procs::set_priority(*pid, *new),
        }
    }

    fn undo(&self) -> Result<String, String> {
        match self {
            Change::Reg { hive, path, name, old, .. } => match old {
                Some(v) => reg::write(*hive, path, name, v).map(|_| String::new()),
                None => reg::delete_value(*hive, path, name).map(|_| String::new()),
            },
            Change::Task { path, name, enable } => {
                let mut c = Change::Task { path: path.clone(), name: name.clone(), enable: !*enable };
                c.apply().map(|_| String::new())
            }
            Change::PowerPlan { old, .. } => ps::exec("powercfg.exe", &["/setactive", old]).map(|_| String::new()),
            Change::Suspend { pid, .. } => crate::sys::procs::resume(*pid).map(|_| String::new()),
            Change::Appx { family, display, .. } => {
                shell::open(&format!("ms-windows-store://pdp/?PFN={family}"));
                Ok(format!("{display}: the Microsoft Store page is open, press Get to install it again."))
            }
            Change::RegKeyDelete { backup, .. } => ps::exec("reg.exe", &["import", backup]).map(|_| String::new()),
            // A closed program needs nothing back.
            Change::Priority { pid, old, .. } => Ok(crate::sys::procs::set_priority(*pid, *old).map(|_| String::new()).unwrap_or_default()),
            Change::Recycle { .. } => {
                shell::open("shell:RecycleBinFolder");
                Ok("The Recycle Bin is open: right-click the items and choose Restore.".into())
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub time: String,
    pub area: String,
    pub title: String,
    pub changes: Vec<Change>,
    pub undone: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Journal {
    pub entries: Vec<Entry>,
    #[serde(skip)]
    pub last_restore_point: Option<String>,
}

/// What happened when a group of changes was applied.
pub struct Outcome {
    pub ok: bool,
    pub lines: Vec<String>,
    /// The journal entry that was written, if any.
    pub id: Option<u64>,
}

impl Journal {
    fn file() -> std::path::PathBuf {
        util::data_dir().join("undo-journal.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = Self::file().with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, Self::file());
            }
        }
    }

    /// Applies the changes in order. Stops at the first failure and rolls back the ones already applied.
    pub fn apply(&mut self, area: &str, title: &str, changes: Vec<Change>) -> Outcome {
        if changes.is_empty() {
            return Outcome { ok: true, lines: vec!["Nothing to change.".into()], id: None };
        }
        if util::dry_run() {
            let mut lines = vec![format!("Practice mode: nothing was changed. \"{title}\" would do:")];
            lines.extend(changes.iter().map(|c| format!("  - {}", c.describe())));
            return Outcome { ok: true, lines, id: None };
        }
        let mut done: Vec<Change> = Vec::new();
        for mut c in changes {
            match c.apply() {
                Ok(()) => done.push(c),
                Err(e) => {
                    let mut lines = vec![format!("Could not finish \"{title}\": {} - {e}", c.describe())];
                    for d in done.iter().rev() {
                        if let Err(e2) = d.undo() {
                            lines.push(format!("  Could not roll back {}: {e2}", d.describe()));
                        }
                    }
                    lines.push("Everything already changed was put back.".into());
                    return Outcome { ok: false, lines, id: None };
                }
            }
        }
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let n = done.len();
        self.entries.push(Entry { id, time: util::now_str(), area: area.into(), title: title.into(), changes: done, undone: false });
        self.save();
        Outcome { ok: true, lines: vec![format!("Done: {title} ({n} change{}). You can undo it in Undo center.", if n == 1 { "" } else { "s" })], id: Some(id) }
    }

    pub fn undo(&mut self, id: u64) -> Outcome {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id && !e.undone) else {
            return Outcome { ok: false, lines: vec!["Already undone.".into()], id: None };
        };
        if util::dry_run() {
            return Outcome { ok: true, lines: vec![format!("Practice mode: \"{}\" would be undone.", e.title)], id: None };
        }
        let mut lines = Vec::new();
        let mut ok = true;
        for c in e.changes.iter().rev() {
            match c.undo() {
                Ok(msg) if !msg.is_empty() => lines.push(msg),
                Ok(_) => {}
                Err(err) => {
                    ok = false;
                    lines.push(format!("Could not undo {}: {err}", c.describe()));
                }
            }
        }
        e.undone = true;
        lines.insert(0, format!("Undone: {}", e.title));
        self.save();
        Outcome { ok, lines, id: Some(id) }
    }

    /// The latest change still active for a given registry value, used by pages to show "applied by us".
    pub fn active(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| !e.undone)
    }
}

/// Creates a Windows restore point. Needs administrator rights and System Protection on drive C:.
pub fn create_restore_point(desc: &str) -> Result<(), String> {
    if util::dry_run() {
        return Ok(());
    }
    if !shell::is_admin() {
        return Err("A restore point needs administrator rights.".into());
    }
    let out = ps::run(&format!(
        "$ErrorActionPreference='Stop';try{{Checkpoint-Computer -Description {} -RestorePointType MODIFY_SETTINGS -WarningVariable w 3>$null;if($w){{'warn:'+$w}}else{{'ok'}}}}catch{{'err:'+$_.Exception.Message}}",
        ps::q(desc)
    ))?;
    let o = out.trim();
    if o == "ok" {
        Ok(())
    } else if let Some(w) = o.strip_prefix("warn:") {
        // Windows allows one restore point per 24 hours by default; an earlier one still protects the PC.
        Err(format!("Windows skipped it: {w}"))
    } else {
        Err(o.trim_start_matches("err:").to_string())
    }
}
