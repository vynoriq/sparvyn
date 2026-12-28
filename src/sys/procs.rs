//! Process and memory calls that the standard library and sysinfo do not offer.

use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    TOKEN_QUERY,
};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetPriorityClass, OpenProcess, OpenProcessToken, SetPriorityClass, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SUSPEND_RESUME,
};

pub const NORMAL_PRIORITY: u32 = 0x20;
pub const ABOVE_NORMAL_PRIORITY: u32 = 0x8000;

/// A program's CPU priority class (0 when it cannot be read).
pub fn priority(pid: u32) -> u32 {
    match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(h) => unsafe { GetPriorityClass(h.0) },
        Err(_) => 0,
    }
}

pub fn set_priority(pid: u32, class: u32) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION)?;
    if unsafe { SetPriorityClass(h.0, class) } != 0 { Ok(()) } else { Err("Windows did not allow the priority change".into()) }
}

#[link(name = "ntdll")]
extern "system" {
    fn NtSuspendProcess(h: HANDLE) -> i32;
    fn NtResumeProcess(h: HANDLE) -> i32;
    fn NtSetSystemInformation(class: i32, info: *mut c_void, len: u32) -> i32;
}

/// Windows programs that must never be stopped, paused or trimmed by this app.
pub const PROTECTED: &[&str] = &[
    "system", "idle", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe",
    "lsaiso.exe", "svchost.exe", "dwm.exe", "explorer.exe", "fontdrvhost.exe", "memcompression", "msmpeng.exe",
    "securityhealthservice.exe", "audiodg.exe", "sihost.exe", "ctfmon.exe", "conhost.exe", "taskhostw.exe",
    "runtimebroker.exe", "startmenuexperiencehost.exe", "searchhost.exe", "shellexperiencehost.exe", "spoolsv.exe",
    "wudfhost.exe", "nissrv.exe", "mpdefendercoreservice.exe", "smartscreen.exe",
];

pub fn is_protected(name: &str) -> bool {
    let n = name.to_lowercase();
    PROTECTED.iter().any(|p| *p == n)
}

struct H(HANDLE);
impl Drop for H {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn open(pid: u32, access: u32) -> Result<H, String> {
    let h = unsafe { OpenProcess(access, 0, pid) };
    if h.is_null() {
        Err("Windows refused access to this program (it may need administrator rights)".into())
    } else {
        Ok(H(h))
    }
}

pub fn suspend(pid: u32) -> Result<(), String> {
    let h = open(pid, PROCESS_SUSPEND_RESUME)?;
    let s = unsafe { NtSuspendProcess(h.0) };
    if s >= 0 { Ok(()) } else { Err(format!("Could not pause (status {s:#x})")) }
}

pub fn resume(pid: u32) -> Result<(), String> {
    let h = open(pid, PROCESS_SUSPEND_RESUME)?;
    let s = unsafe { NtResumeProcess(h.0) };
    if s >= 0 { Ok(()) } else { Err(format!("Could not resume (status {s:#x})")) }
}

/// Asks Windows to move a program's unused memory pages out of RAM. The program keeps running.
pub fn trim_working_set(pid: u32) -> Result<(), String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA)?;
    if unsafe { K32EmptyWorkingSet(h.0) } != 0 { Ok(()) } else { Err("Windows refused".into()) }
}

fn enable_privilege(name: &str) -> bool {
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let tok = H(tok);
        let mut luid: LUID = std::mem::zeroed();
        let n = crate::util::wide(name);
        if LookupPrivilegeValueW(std::ptr::null(), n.as_ptr(), &mut luid) == 0 {
            return false;
        }
        let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Luid = luid;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        AdjustTokenPrivileges(tok.0, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut()) != 0
            && windows_sys::Win32::Foundation::GetLastError() == 0
    }
}

/// Empties the standby list (cached files Windows keeps in RAM). Needs administrator rights.
pub fn purge_standby_list() -> Result<(), String> {
    if !enable_privilege("SeProfileSingleProcessPrivilege") {
        return Err("Needs administrator rights".into());
    }
    let mut cmd: u32 = 4; // MemoryPurgeStandbyList
    let s = unsafe { NtSetSystemInformation(80, &mut cmd as *mut u32 as *mut c_void, 4) };
    if s >= 0 { Ok(()) } else { Err(format!("Windows refused (status {s:#x})")) }
}

pub struct MemStatus {
    pub load_pct: u32,
    pub total: u64,
    pub avail: u64,
    pub commit_total: u64,
    pub commit_limit: u64,
}

pub fn mem_status() -> MemStatus {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    MemStatus {
        load_pct: m.dwMemoryLoad,
        total: m.ullTotalPhys,
        avail: m.ullAvailPhys,
        commit_total: m.ullTotalPageFile - m.ullAvailPageFile,
        commit_limit: m.ullTotalPageFile,
    }
}
