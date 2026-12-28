//! TCP and UDP connection tables with the owning process id (like `netstat -ano`, without a console).

use std::net::{Ipv4Addr, Ipv6Addr};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};

#[derive(Clone, Debug)]
pub struct Conn {
    pub proto: &'static str,
    pub local: String,
    pub local_port: u16,
    pub remote: String,
    pub remote_port: u16,
    pub state: &'static str,
    pub pid: u32,
    pub listening_public: bool,
    pub remote_public: bool,
}

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn port_at(b: &[u8], o: usize) -> u16 {
    // stored in network byte order in the low 16 bits
    u16::from_be_bytes([b[o], b[o + 1]])
}

fn state_name(s: u32) -> &'static str {
    match s {
        1 => "Closed",
        2 => "Listening",
        3 => "SYN sent",
        4 => "SYN received",
        5 => "Connected",
        6 => "FIN wait 1",
        7 => "FIN wait 2",
        8 => "Close wait",
        9 => "Closing",
        10 => "Last ACK",
        11 => "Time wait",
        12 => "Delete",
        _ => "",
    }
}

fn is_public_v4(a: Ipv4Addr) -> bool {
    !(a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast())
}
fn is_public_v6(a: Ipv6Addr) -> bool {
    let s = a.segments();
    !(a.is_loopback() || a.is_unspecified() || (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xfe00) == 0xfc00 || a.is_multicast())
}

fn table(tcp: bool, af: u32) -> Vec<u8> {
    let mut size: u32 = 0;
    unsafe {
        if tcp {
            GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, af, TCP_TABLE_OWNER_PID_ALL, 0);
        } else {
            GetExtendedUdpTable(std::ptr::null_mut(), &mut size, 0, af, UDP_TABLE_OWNER_PID, 0);
        }
    }
    for _ in 0..3 {
        let mut buf = vec![0u8; size as usize + 4096];
        let mut sz = buf.len() as u32;
        let r = unsafe {
            if tcp {
                GetExtendedTcpTable(buf.as_mut_ptr() as _, &mut sz, 0, af, TCP_TABLE_OWNER_PID_ALL, 0)
            } else {
                GetExtendedUdpTable(buf.as_mut_ptr() as _, &mut sz, 0, af, UDP_TABLE_OWNER_PID, 0)
            }
        };
        if r == 0 {
            buf.truncate(sz as usize);
            return buf;
        }
        size = sz;
    }
    vec![]
}

pub fn connections() -> Vec<Conn> {
    let mut out = Vec::new();
    // TCP v4: rows of 6 u32 after a u32 count
    let b = table(true, AF_INET);
    if b.len() >= 4 {
        let n = u32_at(&b, 0) as usize;
        for i in 0..n {
            let o = 4 + i * 24;
            if o + 24 > b.len() {
                break;
            }
            let st = u32_at(&b, o);
            let la = Ipv4Addr::from(u32_at(&b, o + 4).to_le_bytes());
            let ra = Ipv4Addr::from(u32_at(&b, o + 12).to_le_bytes());
            out.push(Conn {
                proto: "TCP",
                local: la.to_string(),
                local_port: port_at(&b, o + 8),
                remote: ra.to_string(),
                remote_port: port_at(&b, o + 16),
                state: state_name(st),
                pid: u32_at(&b, o + 20),
                listening_public: st == 2 && !la.is_loopback(),
                remote_public: st == 5 && is_public_v4(ra),
            });
        }
    }
    // TCP v6: 16+4+4+16+4+4+4+4 = 56 bytes
    let b = table(true, AF_INET6);
    if b.len() >= 4 {
        let n = u32_at(&b, 0) as usize;
        for i in 0..n {
            let o = 4 + i * 56;
            if o + 56 > b.len() {
                break;
            }
            let la = Ipv6Addr::from(<[u8; 16]>::try_from(&b[o..o + 16]).unwrap());
            let ra = Ipv6Addr::from(<[u8; 16]>::try_from(&b[o + 24..o + 40]).unwrap());
            let st = u32_at(&b, o + 48);
            out.push(Conn {
                proto: "TCP6",
                local: la.to_string(),
                local_port: port_at(&b, o + 20),
                remote: ra.to_string(),
                remote_port: port_at(&b, o + 44),
                state: state_name(st),
                pid: u32_at(&b, o + 52),
                listening_public: st == 2 && !la.is_loopback(),
                remote_public: st == 5 && is_public_v6(ra),
            });
        }
    }
    // UDP v4: 12 bytes
    let b = table(false, AF_INET);
    if b.len() >= 4 {
        let n = u32_at(&b, 0) as usize;
        for i in 0..n {
            let o = 4 + i * 12;
            if o + 12 > b.len() {
                break;
            }
            let la = Ipv4Addr::from(u32_at(&b, o).to_le_bytes());
            out.push(Conn {
                proto: "UDP",
                local: la.to_string(),
                local_port: port_at(&b, o + 4),
                remote: String::new(),
                remote_port: 0,
                state: "",
                pid: u32_at(&b, o + 8),
                listening_public: false,
                remote_public: false,
            });
        }
    }
    out
}
