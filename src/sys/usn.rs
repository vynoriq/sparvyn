//! Reads every file name on an NTFS drive straight from the change journal's master file table
//! enumeration (FSCTL_ENUM_USN_DATA). This takes seconds even for millions of files.
//! Needs administrator rights, like other fast-search tools.

use crate::util::wide;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;

const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00f4;
const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00b3;
const ERROR_HANDLE_EOF: u32 = 38;

pub struct Rec {
    pub frn: u64,
    pub parent: u64,
    pub name: String,
    pub is_dir: bool,
}

pub fn enumerate(drive: char, mut on_progress: impl FnMut(usize)) -> Result<Vec<Rec>, String> {
    let path = wide(&format!("\\\\.\\{drive}:"));
    let h = unsafe {
        CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(format!("Cannot open drive {drive}: (needs administrator rights)"));
    }
    struct Close(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Close {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    let _c = Close(h);
    // USN_JOURNAL_DATA_V0: id, first, next, lowest valid, max, max size, delta
    let mut jd = [0u64; 7];
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(h, FSCTL_QUERY_USN_JOURNAL, std::ptr::null(), 0, jd.as_mut_ptr() as _, std::mem::size_of_val(&jd) as u32, &mut ret, std::ptr::null_mut())
    };
    if ok == 0 {
        return Err(format!("Drive {drive}: has no change journal (not NTFS?) (error {})", unsafe { GetLastError() }));
    }
    let next_usn = jd[2] as i64;
    // MFT_ENUM_DATA_V0: start frn, low usn, high usn
    #[repr(C)]
    struct Med {
        start: u64,
        low: i64,
        high: i64,
    }
    let mut med = Med { start: 0, low: 0, high: next_usn };
    let mut buf = vec![0u8; 1 << 20];
    let mut out = Vec::with_capacity(1 << 20);
    loop {
        let ok = unsafe {
            DeviceIoControl(h, FSCTL_ENUM_USN_DATA, &med as *const Med as _, std::mem::size_of::<Med>() as u32, buf.as_mut_ptr() as _, buf.len() as u32, &mut ret, std::ptr::null_mut())
        };
        if ok == 0 {
            let e = unsafe { GetLastError() };
            if e == ERROR_HANDLE_EOF {
                break;
            }
            return Err(format!("Reading drive {drive}: failed (error {e})"));
        }
        if ret <= 8 {
            break;
        }
        med.start = u64::from_le_bytes(buf[0..8].try_into().unwrap());
        let mut o = 8usize;
        while o + 60 <= ret as usize {
            let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
            if len == 0 {
                break;
            }
            let major = u16::from_le_bytes(buf[o + 4..o + 6].try_into().unwrap());
            let (frn, parent, attrs, nlen, noff) = if major >= 3 {
                (
                    u64::from_le_bytes(buf[o + 8..o + 16].try_into().unwrap()),
                    u64::from_le_bytes(buf[o + 24..o + 32].try_into().unwrap()),
                    u32::from_le_bytes(buf[o + 68..o + 72].try_into().unwrap()),
                    u16::from_le_bytes(buf[o + 72..o + 74].try_into().unwrap()) as usize,
                    u16::from_le_bytes(buf[o + 74..o + 76].try_into().unwrap()) as usize,
                )
            } else {
                (
                    u64::from_le_bytes(buf[o + 8..o + 16].try_into().unwrap()),
                    u64::from_le_bytes(buf[o + 16..o + 24].try_into().unwrap()),
                    u32::from_le_bytes(buf[o + 52..o + 56].try_into().unwrap()),
                    u16::from_le_bytes(buf[o + 56..o + 58].try_into().unwrap()) as usize,
                    u16::from_le_bytes(buf[o + 58..o + 60].try_into().unwrap()) as usize,
                )
            };
            if o + noff + nlen <= buf.len() {
                let w: Vec<u16> = buf[o + noff..o + noff + nlen].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                out.push(Rec { frn, parent, name: String::from_utf16_lossy(&w), is_dir: attrs & 0x10 != 0 });
            }
            o += len;
        }
        if out.len() % 50_000 < 400 {
            on_progress(out.len());
        }
    }
    Ok(out)
}
