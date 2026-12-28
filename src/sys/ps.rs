//! Runs Windows PowerShell without a console window and reads its JSON output.
//! Used for the parts of Windows that only expose cmdlets or WMI (Defender, disks, tasks, apps).

use serde::de::DeserializeOwned;
use std::os::windows::process::CommandExt;
use std::process::Command;

pub const NO_WINDOW: u32 = 0x0800_0000;

const PRELUDE: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8;$ErrorActionPreference='SilentlyContinue';$ProgressPreference='SilentlyContinue';";

pub fn run(script: &str) -> Result<String, String> {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"])
        .arg(format!("{PRELUDE}{script}"))
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("PowerShell could not start: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').to_string();
    if !out.status.success() && text.trim().is_empty() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "PowerShell failed".into() } else { err });
    }
    Ok(text)
}

/// Runs `expr` and returns its items as a list (an empty list when nothing comes back).
pub fn list<T: DeserializeOwned>(expr: &str) -> Result<Vec<T>, String> {
    let script = format!("$r=@({expr});ConvertTo-Json -InputObject $r -Depth 4 -Compress");
    let text = run(&script)?;
    let t = text.trim();
    if t.is_empty() {
        return Ok(vec![]);
    }
    serde_json::from_str(t).map_err(|e| format!("Unexpected answer from Windows: {e}"))
}

/// Runs `expr` and returns one object.
pub fn one<T: DeserializeOwned>(expr: &str) -> Result<T, String> {
    let text = run(&format!("$__r = & {{ {expr} }}; ConvertTo-Json -InputObject $__r -Depth 4 -Compress"))?;
    serde_json::from_str(text.trim()).map_err(|e| format!("Unexpected answer from Windows: {e}"))
}

/// Quotes a value for use inside a single-quoted PowerShell string.
pub fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Runs a program and waits for it, without a console window.
pub fn exec(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("{program} could not start: {e}"))?;
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        Ok(s)
    } else {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if e.is_empty() { s.trim().to_string() } else { e })
    }
}
