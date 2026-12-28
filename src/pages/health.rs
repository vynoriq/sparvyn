//! Safety check: the checks of Vynoriq's read-only "PC Safety Check" script, built in.
//! Defender, fake system programs, miners and remote-access tools, Remote Desktop, firewall,
//! UAC, unknown internet connections, open ports, odd startup entries, odd scheduled tasks, accounts.

use crate::app::{Page, Shared};
use crate::journal::Change;
use crate::sys::reg::{self, Hive, RawVal};
use crate::sys::{net, ps};
use crate::ui::{self, Tone};
use crate::util::{Job, Progress};
use egui::{RichText, Ui};
use serde::Deserialize;

#[derive(Clone)]
pub enum Fix {
    None,
    Changes(String, Vec<Change>),
    Goto(Page),
    QuickScan,
}

#[derive(Clone)]
pub struct Finding {
    pub area: &'static str,
    pub tone: Tone,
    pub title: String,
    pub detail: Vec<String>,
    pub fix: Fix,
}

fn f(area: &'static str, tone: Tone, title: impl Into<String>) -> Finding {
    Finding { area, tone, title: title.into(), detail: vec![], fix: Fix::None }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Mp {
    antivirus_enabled: Option<bool>,
    real_time_protection_enabled: Option<bool>,
    is_tamper_protected: Option<bool>,
    sig: Option<String>,
    scan: Option<String>,
    threats: Vec<String>,
    excl: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Fw {
    name: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Task {
    name: String,
    exec: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    name: String,
    last: Option<String>,
}

const SYS_NAMES: &[&str] = &[
    "svchost", "runtimebroker", "dllhost", "fontdrvhost", "conhost", "csrss", "lsass", "services", "winlogon", "taskhostw",
    "sihost", "smss", "wininit", "spoolsv", "dwm", "ctfmon", "audiodg",
];
const REMOTE_MINER: &[&str] = &[
    "anydesk", "teamviewer", "rustdesk", "ultraviewer", "ammyy", "chromoting", "remoting_host", "vnc", "splashtop",
    "screenconnect", "connectwise", "radmin", "ngrok", "frpc", "cloudflared", "xmrig", "nicehash", "miner", "nbminer",
    "t-rex", "lolminer", "phoenixminer",
];
const KNOWN_NET: &[&str] = &[
    "chrome", "msedge", "firefox", "opera", "brave", "claude", "steam", "steamwebhelper", "svchost", "system", "msmpeng",
    "onedrive", "olk", "outlook", "teams", "ms-teams", "searchhost", "explorer", "lsass", "wmiprvse", "spoolsv", "code",
    "discord", "spotify", "whatsapp", "msedgewebview2", "nvcontainer", "nvidia", "epicgameslauncher", "githubdesktop",
    "git", "gh", "node", "python", "pcpro", "sparvyn", "phoneexperiencehost", "widgets", "startmenuexperiencehost",
];

pub fn run_checks(prog: &Progress) -> Vec<Finding> {
    let mut out = Vec::new();
    prog.set("Microsoft Defender...");
    let mp: Result<Mp, String> = ps::one(
        "$s=Get-MpComputerStatus; $t=@(Get-MpThreatDetection | ?{$_.InitialDetectionTime -gt (Get-Date).AddDays(-30)} | %{ \"$($_.InitialDetectionTime.ToString('yyyy-MM-dd')): $($_.Resources -join '; ')\" }); $e=@((Get-MpPreference).ExclusionPath | ?{$_ -and $_ -notlike 'N/A*'}); [pscustomobject]@{AntivirusEnabled=$s.AntivirusEnabled;RealTimeProtectionEnabled=$s.RealTimeProtectionEnabled;IsTamperProtected=$s.IsTamperProtected;Sig=\"$($s.AntivirusSignatureLastUpdated)\";Scan=\"$($s.QuickScanEndTime)\";Threats=$t;Excl=$e}",
    );
    match mp {
        Ok(m) if m.antivirus_enabled.is_some() => {
            let mut x = if m.antivirus_enabled == Some(true) && m.real_time_protection_enabled == Some(true) {
                f("Defender", Tone::Good, "Antivirus and real-time protection are on")
            } else {
                let mut x = f("Defender", Tone::Bad, "Antivirus or real-time protection is off");
                x.detail.push("Open Windows Security > Virus & threat protection and turn it back on.".into());
                x
            };
            x.detail.push(format!("Signatures updated: {}", m.sig.unwrap_or_default()));
            x.detail.push(format!("Last quick scan: {}", m.scan.filter(|s| !s.is_empty()).unwrap_or("never".into())));
            x.fix = Fix::QuickScan;
            out.push(x);
            if m.is_tamper_protected == Some(false) {
                out.push(f("Defender", Tone::Warn, "Tamper Protection is off"));
            }
            if m.threats.is_empty() {
                out.push(f("Defender", Tone::Good, "No threats found in the last 30 days"));
            } else {
                let mut x = f("Defender", Tone::Warn, format!("{} threat(s) found in the last 30 days", m.threats.len()));
                x.detail = m.threats;
                out.push(x);
            }
            if !m.excl.is_empty() {
                let mut x = f("Defender", Tone::Warn, format!("{} folder(s) are skipped by the antivirus", m.excl.len()));
                x.detail = m.excl;
                x.detail.push("Make sure you trust each one. Malware often adds itself here.".into());
                out.push(x);
            }
        }
        _ => out.push(f("Defender", Tone::Warn, "Could not read Defender (another antivirus may be in charge)")),
    }

    prog.set("Programs that pretend to be Windows...");
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let mut fakes = Vec::new();
    let mut remote = Vec::new();
    for p in sys.processes().values() {
        let n = p.name().to_string_lossy().to_lowercase();
        let stem = n.trim_end_matches(".exe");
        let exe = p.exe().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        let el = exe.to_lowercase();
        if SYS_NAMES.contains(&stem) && !exe.is_empty() {
            let ok = ["\\windows\\system32\\", "\\windows\\syswow64\\", "\\windows\\systemapps\\", "\\windows\\winsxs\\"].iter().any(|d| el.contains(d)) && el.starts_with(&format!("{}\\windows\\", crate::util::env("SystemDrive").to_lowercase()));
            if !ok {
                fakes.push(format!("{} runs from {}", n, exe));
            }
        }
        if REMOTE_MINER.iter().any(|r| stem.contains(r)) {
            remote.push(format!("{} ({})", n, if exe.is_empty() { "path hidden" } else { &exe }));
        }
    }
    fakes.sort();
    fakes.dedup();
    remote.sort();
    remote.dedup();
    if fakes.is_empty() {
        out.push(f("Programs", Tone::Good, "No Windows program names running from unusual folders"));
    } else {
        let mut x = f("Programs", Tone::Bad, "A program uses a Windows name but runs from the wrong folder");
        x.detail = fakes;
        x.detail.push("This is a common trick of hidden miners. Run a full Defender scan.".into());
        x.fix = Fix::QuickScan;
        out.push(x);
    }
    if remote.is_empty() {
        out.push(f("Programs", Tone::Good, "No remote-control tool or miner is running"));
    } else {
        let mut x = f("Programs", Tone::Warn, "Remote-control tool or miner running");
        x.detail = remote;
        x.detail.push("If you didn't start it yourself, someone may have access to this PC.".into());
        x.fix = Fix::Goto(Page::Tasks);
        out.push(x);
    }

    prog.set("Remote Desktop and firewall...");
    let ts = "System\\CurrentControlSet\\Control\\Terminal Server";
    if reg::read_u32(Hive::Hklm, ts, "fDenyTSConnections") == Some(1) {
        out.push(f("Remote access", Tone::Good, "Remote Desktop is off"));
    } else {
        let mut x = f("Remote access", Tone::Warn, "Remote Desktop is on");
        x.detail.push("Turn it off if you don't connect to this PC from another computer.".into());
        x.fix = Fix::Changes("Turn off Remote Desktop".into(), vec![Change::Reg { hive: Hive::Hklm, path: ts.into(), name: "fDenyTSConnections".into(), old: reg::read(Hive::Hklm, ts, "fDenyTSConnections"), new: Some(RawVal::dword(1)) }]);
        out.push(x);
    }
    let ra = "System\\CurrentControlSet\\Control\\Remote Assistance";
    if reg::read_u32(Hive::Hklm, ra, "fAllowToGetHelp") == Some(1) {
        let mut x = f("Remote access", Tone::Warn, "Remote Assistance invitations are allowed");
        x.fix = Fix::Changes("Turn off Remote Assistance".into(), vec![Change::Reg { hive: Hive::Hklm, path: ra.into(), name: "fAllowToGetHelp".into(), old: reg::read(Hive::Hklm, ra, "fAllowToGetHelp"), new: Some(RawVal::dword(0)) }]);
        out.push(x);
    } else {
        out.push(f("Remote access", Tone::Good, "Remote Assistance is off"));
    }
    match ps::list::<Fw>("Get-NetFirewallProfile | %{ [pscustomobject]@{Name=$_.Name;Enabled=[bool]$_.Enabled} }") {
        Ok(v) if !v.is_empty() => {
            let off: Vec<String> = v.iter().filter(|p| !p.enabled).map(|p| p.name.clone()).collect();
            if off.is_empty() {
                out.push(f("Network", Tone::Good, "Windows Firewall is on for all networks"));
            } else {
                let mut x = f("Network", Tone::Bad, format!("Windows Firewall is off for: {}", off.join(", ")));
                x.detail.push("Turn it on in Windows Security > Firewall & network protection.".into());
                out.push(x);
            }
        }
        _ => out.push(f("Network", Tone::Muted, "Could not read the firewall state")),
    }
    let pol = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System";
    if reg::read_u32(Hive::Hklm, pol, "EnableLUA") == Some(0) {
        out.push(f("Accounts", Tone::Bad, "User Account Control (UAC) is turned off"));
    } else if reg::read_u32(Hive::Hklm, pol, "ConsentPromptBehaviorAdmin") == Some(0) {
        out.push(f("Accounts", Tone::Warn, "UAC never asks before programs make changes"));
    } else {
        out.push(f("Accounts", Tone::Good, "User Account Control asks before changes"));
    }

    prog.set("Internet connections and open ports...");
    let conns = net::connections();
    let name_of = |pid: u32| sys.process(sysinfo::Pid::from_u32(pid)).map(|p| p.name().to_string_lossy().to_string()).unwrap_or_else(|| format!("process {pid}"));
    let mut unknown: Vec<String> = conns
        .iter()
        .filter(|c| c.remote_public)
        .filter_map(|c| {
            let n = name_of(c.pid);
            let stem = n.to_lowercase().trim_end_matches(".exe").to_string();
            (!KNOWN_NET.iter().any(|k| stem == *k || stem.starts_with(k))).then(|| format!("{n} → {}:{}", c.remote, c.remote_port))
        })
        .collect();
    unknown.sort();
    unknown.dedup_by(|a, b| a.split(" → ").next() == b.split(" → ").next());
    if unknown.is_empty() {
        out.push(f("Network", Tone::Good, "Only common apps are talking to the internet"));
    } else {
        let mut x = f("Network", Tone::Info, format!("{} other app(s) are talking to the internet", unknown.len()));
        x.detail = unknown;
        x.detail.push("This is normal for apps you use. Look up any name you don't know.".into());
        x.fix = Fix::Goto(Page::Tasks);
        out.push(x);
    }
    let mut open: Vec<String> = conns
        .iter()
        .filter(|c| c.listening_public && !c.local.starts_with("127.") && c.local != "::1")
        .filter_map(|c| {
            let n = name_of(c.pid);
            let l = n.to_lowercase();
            (!["system", "svchost.exe", "lsass.exe", "wininit.exe", "services.exe", "spoolsv.exe"].contains(&l.as_str()) && c.pid > 4)
                .then(|| format!("Port {}  {}", c.local_port, n))
        })
        .collect();
    open.sort();
    open.dedup();
    if open.is_empty() {
        out.push(f("Network", Tone::Good, "No extra apps accept connections from the network"));
    } else {
        let mut x = f("Network", Tone::Info, format!("{} app port(s) accept connections from the network", open.len()));
        x.detail = open;
        out.push(x);
    }

    prog.set("Startup entries and scheduled tasks...");
    let odd: Vec<String> = crate::pages::startup::scan_fast()
        .into_iter()
        .filter(|i| {
            let c = i.command.to_lowercase();
            c.contains("\\appdata\\local\\temp\\") || c.contains("\\users\\public\\") || (c.contains("\\programdata\\") && c.matches('\\').count() <= 2)
        })
        .map(|i| format!("{} = {}", i.name, i.command))
        .collect();
    if odd.is_empty() {
        out.push(f("Startup", Tone::Good, "No startup entries in unusual folders"));
    } else {
        let mut x = f("Startup", Tone::Warn, "Startup entries from unusual folders");
        x.detail = odd;
        x.fix = Fix::Goto(Page::Startup);
        out.push(x);
    }
    match ps::list::<Task>("Get-ScheduledTask | ?{$_.TaskPath -notlike '\\Microsoft\\*' -and $_.State -ne 'Disabled'} | %{ [pscustomobject]@{Name=$_.TaskName;Exec=(($_.Actions|%{\"$($_.Execute) $($_.Arguments)\".Trim()}) -join ' | ')} }") {
        Ok(ts) => {
            let re = |a: &str| {
                let a = a.to_lowercase();
                a.contains("\\temp\\") || a.contains("\\users\\public\\") || (a.contains("powershell") && (a.contains("-enc") || a.contains("-encodedcommand"))) || a.contains("mshta") || (a.contains("regsvr32") && a.contains("http")) || a.contains("bitsadmin")
            };
            let bad: Vec<String> = ts.iter().filter(|t| re(&t.exec)).map(|t| format!("{} → {}", t.name, t.exec)).collect();
            if bad.is_empty() {
                out.push(f("Startup", Tone::Good, format!("{} scheduled task(s) from other companies, none look suspicious", ts.len())));
            } else {
                let mut x = f("Startup", Tone::Bad, "Suspicious scheduled task");
                x.detail = bad;
                x.fix = Fix::Goto(Page::Startup);
                out.push(x);
            }
        }
        Err(_) => out.push(f("Startup", Tone::Muted, "Could not read scheduled tasks")),
    }

    prog.set("Accounts...");
    if let Ok(us) = ps::list::<User>("Get-LocalUser | ?{$_.Enabled} | %{ [pscustomobject]@{Name=$_.Name;Last=\"$($_.LastLogon)\"} }") {
        let mut x = f("Accounts", Tone::Info, format!("{} active account(s) on this PC", us.len()));
        x.detail = us.iter().map(|u| format!("{}  (last sign-in {})", u.name, u.last.clone().filter(|s| !s.is_empty()).unwrap_or("never".into()))).collect();
        x.detail.push("Make sure you know every account.".into());
        out.push(x);
    }
    out
}

#[derive(Default)]
pub struct HealthPage {
    job: Job<Vec<Finding>>,
    items: Vec<Finding>,
    ran: bool,
    seen_gen: u64,
    open: std::collections::HashSet<usize>,
}

impl HealthPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if (!self.ran || (self.seen_gen != sh.gen() && !self.items.is_empty())) && !self.job.running() {
            self.ran = true;
            self.seen_gen = sh.gen();
            self.job.start(&ctx, |p| run_checks(&p));
        }
        if let Some(v) = self.job.poll(&ctx) {
            self.items = v;
        }
        ui::page_header(ui, "Safety check", "Looks for signs of hacking, remote access and hidden miners. Reading only; nothing changes unless you press a fix.");
        let warn = self.items.iter().filter(|i| i.tone == Tone::Warn || i.tone == Tone::Bad).count();
        ui.horizontal(|ui| {
            if self.job.running() {
                ui::stat(ui, "Checking", "...", None);
            } else if warn == 0 {
                ui::stat(ui, "Result", "No signs of hacking", Some(Tone::Good));
            } else {
                ui::stat(ui, "Things to look at", &warn.to_string(), Some(Tone::Warn));
            }
            ui::stat(ui, "Checks run", &self.items.len().to_string(), None);
            ui.vertical(|ui| {
                ui.add_space(10.0);
                if self.job.running() {
                    ui::spinner_line(ui, &self.job.progress());
                } else if ui.button("Check again").clicked() {
                    self.job.start(&ctx, |p| run_checks(&p));
                }
            });
        });
        ui.add_space(6.0);
        let mut todo: Option<Fix> = None;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            let mut order: Vec<usize> = (0..self.items.len()).collect();
            let rank = |t: Tone| match t {
                Tone::Bad => 0,
                Tone::Warn => 1,
                Tone::Info => 2,
                Tone::Muted => 3,
                Tone::Good => 4,
            };
            order.sort_by_key(|&i| rank(self.items[i].tone));
            for i in order {
                let it = &self.items[i];
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui::status_line(ui, it.tone, &it.title);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui::small(ui, it.area);
                            match &it.fix {
                                Fix::Changes(label, _) => {
                                    if ui.add_enabled(sh.admin, egui::Button::new(label.as_str())).on_disabled_hover_text("Needs administrator rights").clicked() {
                                        todo = Some(it.fix.clone());
                                    }
                                }
                                Fix::Goto(_) => {
                                    if ui.button("Open").clicked() {
                                        todo = Some(it.fix.clone());
                                    }
                                }
                                Fix::QuickScan => {
                                    if ui.button("Quick scan").on_hover_text("Starts a Microsoft Defender quick scan").clicked() {
                                        todo = Some(it.fix.clone());
                                    }
                                }
                                Fix::None => {}
                            }
                            if !it.detail.is_empty() {
                                let open = self.open.contains(&i);
                                if ui.small_button(if open { "Hide" } else { "Details" }).clicked() {
                                    if open {
                                        self.open.remove(&i);
                                    } else {
                                        self.open.insert(i);
                                    }
                                }
                            }
                        });
                    });
                    if self.open.contains(&i) {
                        for d in &it.detail {
                            ui.label(RichText::new(d).small().color(p.muted));
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });
        match todo {
            Some(Fix::Changes(label, ch)) => sh.apply(&ctx, "Safety check", &label, ch, false),
            Some(Fix::Goto(pg)) => sh.goto = Some(pg),
            Some(Fix::QuickScan) => {
                if crate::util::dry_run() {
                    sh.info("Practice mode: a Defender quick scan would start.");
                } else {
                    use std::os::windows::process::CommandExt;
                    let _ = std::process::Command::new("powershell.exe")
                        .args(["-NoProfile", "-Command", "Start-MpScan -ScanType QuickScan"])
                        .creation_flags(crate::sys::ps::NO_WINDOW)
                        .spawn();
                    sh.info("Defender quick scan started. Windows Security will show the result.");
                }
            }
            _ => {}
        }
    }
}
