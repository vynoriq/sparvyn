//! Shell helpers: administrator check, restart as administrator, Recycle Bin, Explorer.

use crate::util::wide;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, SHEmptyRecycleBinW, SHFileOperationW, SHQueryRecycleBinW, ShellExecuteW, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    SHFILEOPSTRUCTW, SHQUERYRBINFO,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Starts a second copy of this app with administrator rights. Returns true when Windows accepted.
pub fn relaunch_as_admin(extra_args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let args = wide(extra_args);
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), exe.as_ptr(), args.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
    };
    r as isize > 32
}

/// Sends files or folders to the Recycle Bin, so the user can bring them back.
pub fn recycle(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    // double-NUL terminated list
    let mut buf: Vec<u16> = Vec::new();
    for p in paths {
        buf.extend(p.encode_utf16());
        buf.push(0);
    }
    buf.push(0);
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = buf.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 {
        return Err(format!("Windows could not move it to the Recycle Bin (code {r:#x})"));
    }
    if op.fAnyOperationsAborted != 0 {
        return Err("Some items were not moved (in use or protected)".into());
    }
    Ok(())
}

/// Size and item count of all Recycle Bins.
pub fn recycle_bin_info() -> (u64, u64) {
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
    let r = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    if r == 0 {
        (info.i64Size as u64, info.i64NumItems as u64)
    } else {
        (0, 0)
    }
}

pub fn empty_recycle_bin() -> Result<(), String> {
    let r = unsafe {
        SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND)
    };
    // S_OK, or "already empty"
    if r == 0 || r as u32 == 0x8000_FFFF {
        Ok(())
    } else {
        Err(format!("Windows could not empty the Recycle Bin (code {r:#x})"))
    }
}

/// Opens Explorer with the item selected (or the folder itself).
pub fn reveal(path: &str) {
    let p = std::path::Path::new(path);
    let mut c = std::process::Command::new("explorer.exe");
    if p.is_file() {
        c.raw_arg(format!("/select,\"{path}\""));
    } else {
        c.arg(path);
    }
    let _ = c.spawn();
}

pub fn open(target: &str) {
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .creation_flags(crate::sys::ps::NO_WINDOW)
        .spawn();
}
