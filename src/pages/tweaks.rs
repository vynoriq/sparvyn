//! Privacy and performance tweaks, each a small set of registry values with a plain explanation,
//! plus removal of unwanted built-in apps. Every tweak records the old values and can be undone.

use crate::app::Shared;
use crate::journal::Change;
use crate::sys::reg::{self, Hive, RawVal};
use crate::sys::ps;
use crate::ui::{self, Tone};
use crate::util::Job;
use egui::{RichText, Ui};
use serde::Deserialize;

pub struct Tweak {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub vals: Vec<(Hive, &'static str, &'static str, RawVal)>,
    pub restart: bool,
    pub recommended: bool,
}

const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";

fn d(h: Hive, p: &'static str, n: &'static str, v: u32) -> (Hive, &'static str, &'static str, RawVal) {
    (h, p, n, RawVal::dword(v))
}
fn s(h: Hive, p: &'static str, n: &'static str, v: &str) -> (Hive, &'static str, &'static str, RawVal) {
    (h, p, n, RawVal::sz(v))
}

pub fn tweaks() -> Vec<Tweak> {
    use Hive::*;
    vec![
        Tweak { id: "adid", group: "Privacy", title: "Turn off advertising ID", what: "Apps can't use your ad ID to show you personal ads.", vals: vec![d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo", "Enabled", 0)], restart: false, recommended: true },
        Tweak { id: "tailored", group: "Privacy", title: "Turn off tailored experiences", what: "Microsoft won't use your diagnostic data for tips and ads.", vals: vec![d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 0)], restart: false, recommended: true },
        Tweak { id: "telemetry", group: "Privacy", title: "Send only required diagnostic data", what: "Lowers Windows telemetry to the minimum your Windows edition allows.", vals: vec![d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection", "AllowTelemetry", 1)], restart: false, recommended: true },
        Tweak { id: "activity", group: "Privacy", title: "Turn off activity history", what: "Windows stops keeping a timeline of the apps and files you used.", vals: vec![d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Windows\\System", "PublishUserActivities", 0), d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Windows\\System", "UploadUserActivities", 0)], restart: false, recommended: true },
        Tweak { id: "feedback", group: "Privacy", title: "Stop feedback requests", what: "Windows stops asking you to rate it.", vals: vec![d(Hkcu, "Software\\Microsoft\\Siuf\\Rules", "NumberOfSIUFInPeriod", 0)], restart: false, recommended: true },
        Tweak { id: "lang", group: "Privacy", title: "Hide your language list from websites", what: "Websites can't read your language list to guess who you are.", vals: vec![d(Hkcu, "Control Panel\\International\\User Profile", "HttpAcceptLanguageOptOut", 1)], restart: false, recommended: false },
        Tweak { id: "suggest", group: "Ads and suggestions", title: "No suggested apps or ads in Start and Settings", what: "Stops 'suggested' apps, silent app installs and promotions.", vals: vec![d(Hkcu, CDM, "SystemPaneSuggestionsEnabled", 0), d(Hkcu, CDM, "SilentInstalledAppsEnabled", 0), d(Hkcu, CDM, "SubscribedContent-338388Enabled", 0), d(Hkcu, CDM, "SubscribedContent-338389Enabled", 0), d(Hkcu, CDM, "SubscribedContent-353694Enabled", 0), d(Hkcu, CDM, "SubscribedContent-353696Enabled", 0)], restart: false, recommended: true },
        Tweak { id: "lockads", group: "Ads and suggestions", title: "No tips and ads on the lock screen", what: "Keeps the lock screen picture, removes the 'fun facts' and promotions.", vals: vec![d(Hkcu, CDM, "RotatingLockScreenOverlayEnabled", 0), d(Hkcu, CDM, "SubscribedContent-338387Enabled", 0)], restart: false, recommended: true },
        Tweak { id: "bing", group: "Ads and suggestions", title: "No web results in Start search", what: "Start search looks only on your PC, which is also faster.", vals: vec![d(Hkcu, "Software\\Policies\\Microsoft\\Windows\\Explorer", "DisableSearchBoxSuggestions", 1)], restart: true, recommended: true },
        Tweak { id: "widgets", group: "Ads and suggestions", title: "Turn off news in Widgets", what: "Removes the news and weather feed (and its background work).", vals: vec![d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Dsh", "AllowNewsAndInterests", 0)], restart: true, recommended: false },
        Tweak { id: "copilot", group: "Ads and suggestions", title: "Turn off Windows Copilot", what: "Hides the built-in Copilot sidebar.", vals: vec![d(Hkcu, "Software\\Policies\\Microsoft\\Windows\\WindowsCopilot", "TurnOffWindowsCopilot", 1)], restart: true, recommended: false },
        Tweak { id: "bgapps", group: "Performance", title: "Stop Store apps running in the background", what: "Store apps no longer run when you're not using them. Saves RAM and battery; some live tiles and notifications may wait until you open the app.", vals: vec![d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications", "GlobalUserDisabled", 1)], restart: false, recommended: true },
        Tweak { id: "delay", group: "Performance", title: "No startup delay for apps", what: "Windows normally waits a few seconds before starting your startup apps.", vals: vec![d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize", "StartupDelayInMSec", 0)], restart: false, recommended: false },
        Tweak { id: "menus", group: "Performance", title: "Faster menus", what: "Menus open after 100 ms instead of 400 ms.", vals: vec![s(Hkcu, "Control Panel\\Desktop", "MenuShowDelay", "100")], restart: true, recommended: true },
        Tweak { id: "edgeboost", group: "Performance", title: "Stop Edge running in the background", what: "Edge no longer starts with Windows or stays open after you close it.", vals: vec![d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Edge", "StartupBoostEnabled", 0), d(Hklm, "SOFTWARE\\Policies\\Microsoft\\Edge", "BackgroundModeEnabled", 0)], restart: false, recommended: true },
        Tweak { id: "transp", group: "Performance", title: "Turn off transparency effects", what: "Plain colours instead of see-through panels; a little lighter on old graphics.", vals: vec![d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "EnableTransparency", 0)], restart: false, recommended: false },
        Tweak { id: "gamedvr", group: "Gaming", title: "Turn off background game recording", what: "Xbox Game Bar stops recording your games in the background, which costs frames.", vals: vec![d(Hkcu, "System\\GameConfigStore", "GameDVR_Enabled", 0), d(Hkcu, "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR", "AppCaptureEnabled", 0)], restart: false, recommended: true },
        Tweak { id: "gamemode", group: "Gaming", title: "Windows Game Mode on", what: "Windows gives the game you're playing priority.", vals: vec![d(Hkcu, "Software\\Microsoft\\GameBar", "AutoGameModeEnabled", 1)], restart: false, recommended: true },
        Tweak { id: "hags", group: "Gaming", title: "Hardware-accelerated GPU scheduling", what: "Lets the graphics card manage its own memory. Can lower lag on newer cards; needs a restart.", vals: vec![d(Hklm, "SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers", "HwSchMode", 2)], restart: true, recommended: false },
        Tweak { id: "mouse", group: "Gaming", title: "Turn off mouse acceleration", what: "The pointer moves the same distance for the same hand movement, better for aiming.", vals: vec![s(Hkcu, "Control Panel\\Mouse", "MouseSpeed", "0"), s(Hkcu, "Control Panel\\Mouse", "MouseThreshold1", "0"), s(Hkcu, "Control Panel\\Mouse", "MouseThreshold2", "0")], restart: true, recommended: false },
    ]
}

pub fn is_applied(t: &Tweak) -> bool {
    t.vals.iter().all(|(h, p, n, v)| reg::read(*h, p, n).is_some_and(|cur| cur.same(v)))
}

pub fn apply_changes(t: &Tweak) -> Vec<Change> {
    t.vals
        .iter()
        .filter(|(h, p, n, v)| !reg::read(*h, p, n).is_some_and(|cur| cur.same(v)))
        .map(|(h, p, n, v)| Change::Reg { hive: *h, path: p.to_string(), name: n.to_string(), old: reg::read(*h, p, n), new: Some(v.clone()) })
        .collect()
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Appx {
    pub name: String,
    pub package_full_name: String,
    pub package_family_name: String,
}

/// Built-in apps that can be removed without harming Windows. The Store can install them again.
pub const REMOVABLE: &[(&str, &str, bool)] = &[
    ("Microsoft.BingNews", "News", true),
    ("Microsoft.BingWeather", "Weather", false),
    ("Microsoft.BingSearch", "Bing Search", true),
    ("Microsoft.GetHelp", "Get Help", true),
    ("Microsoft.Getstarted", "Tips", true),
    ("Microsoft.MicrosoftSolitaireCollection", "Solitaire Collection", true),
    ("Microsoft.People", "People", true),
    ("Microsoft.WindowsFeedbackHub", "Feedback Hub", true),
    ("Microsoft.ZuneVideo", "Movies & TV", false),
    ("Microsoft.ZuneMusic", "Media Player (old Groove)", false),
    ("Clipchamp.Clipchamp", "Clipchamp", true),
    ("Microsoft.MicrosoftOfficeHub", "Microsoft 365 (Office) hub", true),
    ("Microsoft.Todos", "Microsoft To Do", false),
    ("Microsoft.PowerAutomateDesktop", "Power Automate", true),
    ("Microsoft.549981C3F5F10", "Cortana", true),
    ("Microsoft.WindowsMaps", "Maps", false),
    ("Microsoft.YourPhone", "Phone Link", false),
    ("Microsoft.OutlookForWindows", "New Outlook", false),
    ("MicrosoftCorporationII.QuickAssist", "Quick Assist", false),
    ("Microsoft.Windows.DevHome", "Dev Home", true),
    ("MicrosoftTeams", "Teams (personal)", false),
    ("Microsoft.MicrosoftStickyNotes", "Sticky Notes", false),
    ("Microsoft.WindowsSoundRecorder", "Sound Recorder", false),
    ("Microsoft.XboxApp", "Xbox Console Companion (old)", false),
    ("Microsoft.MixedReality.Portal", "Mixed Reality Portal", true),
    ("Microsoft.SkypeApp", "Skype", false),
];

#[derive(Default)]
pub struct TweaksPage {
    loaded: bool,
    list: Vec<Tweak>,
    state: Vec<bool>,
    seen_gen: u64,
    apps: Job<Result<Vec<Appx>, String>>,
    installed: Vec<Appx>,
    app_pick: Vec<bool>,
    app_err: Option<String>,
}

impl TweaksPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if !self.loaded || self.seen_gen != sh.gen() {
            if !self.loaded {
                self.list = tweaks();
                self.apps.start(&ctx, |_| ps::list("Get-AppxPackage | select Name,PackageFullName,PackageFamilyName"));
            } else if self.seen_gen != sh.gen() {
                self.apps.start(&ctx, |_| ps::list("Get-AppxPackage | select Name,PackageFullName,PackageFamilyName"));
            }
            self.loaded = true;
            self.seen_gen = sh.gen();
            self.state = self.list.iter().map(is_applied).collect();
        }
        if let Some(r) = self.apps.poll(&ctx) {
            match r {
                Ok(all) => {
                    self.installed = REMOVABLE.iter().filter_map(|(n, _, _)| all.iter().find(|a| a.name.eq_ignore_ascii_case(n)).cloned()).collect();
                    self.app_pick = self.installed.iter().map(|a| REMOVABLE.iter().any(|(n, _, def)| *def && a.name.eq_ignore_ascii_case(n))).collect();
                    self.app_err = None;
                }
                Err(e) => self.app_err = Some(e),
            }
        }
        ui::page_header(ui, "Privacy & debloat", "Switch off tracking, ads and background extras. Each switch says what it does, and every change can be undone.");
        let applied = self.state.iter().filter(|s| **s).count();
        let rec_left: Vec<usize> = self.list.iter().enumerate().filter(|(i, t)| t.recommended && !self.state[*i] && (sh.admin || t.vals.iter().all(|v| v.0 == Hive::Hkcu))).map(|(i, _)| i).collect();
        ui.horizontal(|ui| {
            ui::stat(ui, "Tweaks on", &format!("{applied} of {}", self.list.len()), None);
            ui.vertical(|ui| {
                ui.add_space(10.0);
                if ui.add_enabled(!rec_left.is_empty(), egui::Button::new(ui::semibold(format!("Apply {} recommended", rec_left.len()), 14.0))).clicked() {
                    let ch: Vec<Change> = rec_left.iter().flat_map(|i| apply_changes(&self.list[*i])).collect();
                    sh.apply(&ctx, "Privacy & debloat", "Recommended privacy and speed tweaks", ch, true);
                }
            });
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            let mut group = "";
            for i in 0..self.list.len() {
                let t = &self.list[i];
                if t.group != group {
                    group = t.group;
                    ui.add_space(6.0);
                    ui::section(ui, group);
                }
                let needs_admin = t.vals.iter().any(|v| v.0 == Hive::Hklm);
                let locked = needs_admin && !sh.admin;
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 150.0);
                            ui.horizontal(|ui| {
                                ui.label(ui::semibold(t.title, 14.5));
                                if t.recommended {
                                    ui::pill(ui, "Recommended", Tone::Good);
                                }
                                if t.restart {
                                    ui::pill(ui, "After sign-out", Tone::Muted);
                                }
                                if locked {
                                    ui::pill(ui, "Needs admin", Tone::Muted);
                                }
                            });
                            ui.label(RichText::new(t.what).small().color(p.muted));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut on = self.state[i];
                            let resp = ui.add_enabled(!locked && sh.busy().is_none(), toggle(&mut on));
                            if resp.changed() {
                                if on {
                                    sh.apply(&ctx, "Privacy & debloat", t.title, apply_changes(t), false);
                                } else if let Some(id) = find_entry(sh, t) {
                                    sh.undo(&ctx, id);
                                } else {
                                    sh.info("This was already set before (by Windows or another tool), so there is nothing of ours to undo. Use Undo center for older changes.");
                                }
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            ui::section(ui, "Built-in apps you may not need");
            ui::card(ui, |ui| {
                ui::muted(ui, "Removed only for your account. Each one can be installed again from the Microsoft Store (Undo center opens its page).");
                if self.apps.running() {
                    ui::spinner_line(ui, "Reading installed apps...");
                } else if let Some(e) = &self.app_err {
                    ui::status_line(ui, Tone::Warn, e);
                } else if self.installed.is_empty() {
                    ui::status_line(ui, Tone::Good, "None of the usual extras are installed.");
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for (k, a) in self.installed.iter().enumerate() {
                            let label = REMOVABLE.iter().find(|(n, _, _)| a.name.eq_ignore_ascii_case(n)).map(|x| x.1).unwrap_or(&a.name);
                            ui.checkbox(&mut self.app_pick[k], label);
                        }
                    });
                    let n = self.app_pick.iter().filter(|x| **x).count();
                    if ui.add_enabled(n > 0, egui::Button::new(format!("Remove {n} selected"))).clicked() {
                        let ch: Vec<Change> = self
                            .installed
                            .iter()
                            .zip(&self.app_pick)
                            .filter(|(_, p)| **p)
                            .map(|(a, _)| Change::Appx {
                                full_name: a.package_full_name.clone(),
                                family: a.package_family_name.clone(),
                                display: REMOVABLE.iter().find(|(n, _, _)| a.name.eq_ignore_ascii_case(n)).map(|x| x.1.to_string()).unwrap_or(a.name.clone()),
                            })
                            .collect();
                        sh.apply(&ctx, "Privacy & debloat", &format!("Remove {n} built-in apps"), ch, true);
                    }
                }
            });
        });
    }
}

fn find_entry(sh: &Shared, t: &Tweak) -> Option<u64> {
    let j = sh.journal.lock().ok()?;
    j.active()
        .filter(|e| e.changes.iter().any(|c| matches!(c, Change::Reg { path, name, .. } if t.vals.iter().any(|v| v.1 == path && v.2 == name))))
        .last()
        .map(|e| e.id)
}

/// An on/off switch.
pub fn toggle(on: &mut bool) -> impl egui::Widget + '_ {
    move |ui: &mut Ui| {
        let size = egui::vec2(40.0, 22.0);
        let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        let p = ui::pal(ui);
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let bg = if *on { p.accent } else { p.border };
        let bg = if ui.is_enabled() { bg } else { bg.gamma_multiply(0.5) };
        ui.painter().rect_filled(rect, egui::CornerRadius::same(11), bg);
        let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
        ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8.0, egui::Color32::WHITE);
        resp
    }
}
