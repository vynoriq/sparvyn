//! Registry access with values kept as raw bytes, so any change can be written back exactly.

use serde::{Deserialize, Serialize};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hive {
    Hkcu,
    Hklm,
}

impl Hive {
    fn key(self) -> RegKey {
        RegKey::predef(match self {
            Hive::Hkcu => HKEY_CURRENT_USER,
            Hive::Hklm => HKEY_LOCAL_MACHINE,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Hive::Hkcu => "HKCU",
            Hive::Hklm => "HKLM",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawVal {
    pub vtype: u32,
    pub bytes: Vec<u8>,
}

impl RawVal {
    pub fn dword(v: u32) -> Self {
        Self { vtype: 4, bytes: v.to_le_bytes().to_vec() }
    }
    pub fn sz(s: &str) -> Self {
        let mut b: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        b.extend_from_slice(&[0, 0]);
        Self { vtype: 1, bytes: b }
    }
    pub fn binary(b: Vec<u8>) -> Self {
        Self { vtype: 3, bytes: b }
    }
    pub fn as_u32(&self) -> Option<u32> {
        (self.vtype == 4 && self.bytes.len() >= 4).then(|| u32::from_le_bytes([self.bytes[0], self.bytes[1], self.bytes[2], self.bytes[3]]))
    }
    pub fn as_string(&self) -> Option<String> {
        if !(self.vtype == 1 || self.vtype == 2) {
            return None;
        }
        let w: Vec<u16> = self.bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let s = String::from_utf16_lossy(&w);
        Some(s.trim_end_matches('\0').to_string())
    }
    /// Compares meaning, not bytes: "0" and 0 differ, but a trailing NUL does not matter.
    pub fn same(&self, other: &RawVal) -> bool {
        if let (Some(a), Some(b)) = (self.as_u32(), other.as_u32()) {
            return a == b;
        }
        if let (Some(a), Some(b)) = (self.as_string(), other.as_string()) {
            return a == b;
        }
        self.vtype == other.vtype && self.bytes == other.bytes
    }
    pub fn display(&self) -> String {
        if let Some(v) = self.as_u32() {
            return v.to_string();
        }
        if let Some(s) = self.as_string() {
            return format!("\"{s}\"");
        }
        format!("{} bytes", self.bytes.len())
    }
}

fn vt_from(n: u32) -> RegType {
    match n {
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        7 => REG_MULTI_SZ,
        11 => REG_QWORD,
        _ => REG_NONE,
    }
}

pub fn read(h: Hive, path: &str, name: &str) -> Option<RawVal> {
    let k = h.key().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY).ok()?;
    let v = k.get_raw_value(name).ok()?;
    Some(RawVal { vtype: v.vtype as u32, bytes: v.bytes })
}

pub fn read_string(h: Hive, path: &str, name: &str) -> Option<String> {
    read(h, path, name).and_then(|v| v.as_string())
}

pub fn read_u32(h: Hive, path: &str, name: &str) -> Option<u32> {
    read(h, path, name).and_then(|v| v.as_u32())
}

pub fn write(h: Hive, path: &str, name: &str, v: &RawVal) -> Result<(), String> {
    let (k, _) = h
        .key()
        .create_subkey_with_flags(path, KEY_WRITE | KEY_READ | KEY_WOW64_64KEY)
        .map_err(|e| perm_msg(h, e))?;
    k.set_raw_value(name, &RegValue { bytes: v.bytes.clone(), vtype: vt_from(v.vtype) }).map_err(|e| perm_msg(h, e))
}

pub fn delete_value(h: Hive, path: &str, name: &str) -> Result<(), String> {
    match h.key().open_subkey_with_flags(path, KEY_WRITE | KEY_READ | KEY_WOW64_64KEY) {
        Ok(k) => match k.delete_value(name) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(perm_msg(h, e)),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(perm_msg(h, e)),
    }
}

pub fn key_exists(h: Hive, path: &str) -> bool {
    h.key().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY).is_ok()
}

/// Names and values directly under a key.
pub fn values(h: Hive, path: &str) -> Vec<(String, RawVal)> {
    let Ok(k) = h.key().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY) else { return vec![] };
    k.enum_values()
        .flatten()
        .map(|(n, v)| (n, RawVal { vtype: v.vtype as u32, bytes: v.bytes }))
        .collect()
}

pub fn subkeys(h: Hive, path: &str) -> Vec<String> {
    let Ok(k) = h.key().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY) else { return vec![] };
    k.enum_keys().flatten().collect()
}

fn perm_msg(h: Hive, e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::PermissionDenied && h == Hive::Hklm {
        "Needs administrator rights (restart the app as administrator)".into()
    } else {
        e.to_string()
    }
}
