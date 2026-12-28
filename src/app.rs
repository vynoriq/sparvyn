//! Window layout: sidebar, pages, toasts, and the shared state every page uses.

use crate::journal::{self, Change, Journal, Outcome};
use crate::pages;
use crate::ui::{self, ic, Tone};
use crate::util;
use egui::{Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Page {
    Home,
    Live,
    Startup,
    Cleaner,
    Disk,
    Uninstall,
    Tasks,
    Boost,
    Heavy,
    Tweaks,
    Health,
    Hardware,
    Search,
    Undo,
    Settings,
}

impl Page {
    pub const NAV: [(Page, char, &'static str); 15] = [
        (Page::Home, ic::SPEED, "Speed score"),
        (Page::Live, ic::LIVE, "Live PC"),
        (Page::Startup, ic::POWER, "Startup"),
        (Page::Cleaner, ic::BROOM, "Cleaner"),
        (Page::Disk, ic::DRIVE, "Disk space"),
        (Page::Uninstall, ic::DELETE, "Uninstaller"),
        (Page::Tasks, ic::TASKS, "Task manager"),
        (Page::Boost, ic::GAME, "RAM & Game mode"),
        (Page::Heavy, ic::BOLT, "Heavy apps"),
        (Page::Tweaks, ic::PRIVACY, "Privacy & debloat"),
        (Page::Health, ic::SHIELD, "Safety check"),
        (Page::Hardware, ic::CHIP, "Hardware & updates"),
        (Page::Search, ic::SEARCH, "File search"),
        (Page::Undo, ic::UNDO, "Undo center"),
        (Page::Settings, ic::SETTINGS, "Settings"),
    ];
    pub fn from_arg(s: &str) -> Option<Page> {
        Some(match s.to_lowercase().as_str() {
            "home" | "score" => Page::Home,
            "startup" => Page::Startup,
            "cleaner" => Page::Cleaner,
            "disk" => Page::Disk,
            "uninstall" => Page::Uninstall,
            "tasks" => Page::Tasks,
            "boost" | "game" => Page::Boost,
            "heavy" => Page::Heavy,
            "live" => Page::Live,
            "tweaks" | "privacy" => Page::Tweaks,
            "health" | "safety" => Page::Health,
            "hardware" => Page::Hardware,
            "search" => Page::Search,
            "undo" => Page::Undo,
            "settings" => Page::Settings,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub theme: ThemeMode,
    pub restore_point_first: bool,
    pub practice: bool,
    pub browser_consent: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { theme: ThemeMode::System, restore_point_first: true, practice: false, browser_consent: false }
    }
}

impl Settings {
    fn file() -> std::path::PathBuf {
        util::data_dir().join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::file(), s);
        }
    }
}

pub struct Toast {
    pub tone: Tone,
    pub lines: Vec<String>,
    pub born: f64,
}

/// State every page can read and use.
pub struct Shared {
    pub journal: Arc<Mutex<Journal>>,
    pub admin: bool,
    pub settings: Settings,
    pub goto: Option<Page>,
    toasts: Arc<Mutex<Vec<(Tone, Vec<String>)>>>,
    shown: Vec<Toast>,
    busy: Arc<Mutex<Option<String>>>,
    /// Goes up by one each time a group of changes finishes, so pages know to re-read what they show.
    pub generation: Arc<Mutex<u64>>,
}

impl Shared {
    pub fn toast(&self, tone: Tone, lines: Vec<String>) {
        if let Ok(mut t) = self.toasts.lock() {
            t.push((tone, lines));
        }
    }
    pub fn info(&self, s: impl Into<String>) {
        self.toast(Tone::Info, vec![s.into()]);
    }
    pub fn busy(&self) -> Option<String> {
        self.busy.lock().ok().and_then(|b| b.clone())
    }
    /// The toast queue, for background threads that report on their own.
    pub fn toaster(&self) -> Arc<Mutex<Vec<(Tone, Vec<String>)>>> {
        self.toasts.clone()
    }
    pub fn gen(&self) -> u64 {
        *self.generation.lock().unwrap()
    }

    /// Applies a group of changes on a worker thread, with a restore point first when asked,
    /// and reports the result as a toast. Nothing is applied in practice mode.
    pub fn apply(&self, ctx: &egui::Context, area: &str, title: &str, changes: Vec<Change>, restore_point: bool) {
        if self.busy().is_some() {
            self.info("Please wait, the last change is still running.");
            return;
        }
        let rp = restore_point && self.settings.restore_point_first && !util::dry_run();
        *self.busy.lock().unwrap() = Some(if rp { "Making a restore point first...".into() } else { format!("{title}...") });
        let (journal, toasts, busy, gen) = (self.journal.clone(), self.toasts.clone(), self.busy.clone(), self.generation.clone());
        let (area, title) = (area.to_string(), title.to_string());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut pre = Vec::new();
            if rp {
                match journal::create_restore_point(&format!("Before {title}")) {
                    Ok(()) => pre.push("Restore point created.".to_string()),
                    Err(e) => pre.push(format!("No new restore point ({e}). The undo journal still covers this change.")),
                }
                *busy.lock().unwrap() = Some(format!("{title}..."));
            }
            let Outcome { ok, mut lines, .. } = journal.lock().unwrap().apply(&area, &title, changes);
            lines.extend(pre);
            toasts.lock().unwrap().push((if ok { Tone::Good } else { Tone::Bad }, lines));
            *busy.lock().unwrap() = None;
            *gen.lock().unwrap() += 1;
            ctx.request_repaint();
        });
    }

    pub fn undo(&self, ctx: &egui::Context, id: u64) {
        if self.busy().is_some() {
            return;
        }
        *self.busy.lock().unwrap() = Some("Undoing...".into());
        let (journal, toasts, busy, gen) = (self.journal.clone(), self.toasts.clone(), self.busy.clone(), self.generation.clone());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let Outcome { ok, lines, .. } = journal.lock().unwrap().undo(id);
            toasts.lock().unwrap().push((if ok { Tone::Good } else { Tone::Bad }, lines));
            *busy.lock().unwrap() = None;
            *gen.lock().unwrap() += 1;
            ctx.request_repaint();
        });
    }
}

pub struct App {
    page: Page,
    shared: Shared,
    logo: Option<egui::TextureHandle>,
    dark: bool,
    home: pages::home::HomePage,
    startup: pages::startup::StartupPage,
    cleaner: pages::cleaner::CleanerPage,
    disk: pages::disk::DiskPage,
    uninstall: pages::uninstall::UninstallPage,
    tasks: pages::tasks::TasksPage,
    boost: pages::boost::BoostPage,
    heavy: pages::heavy::HeavyPage,
    live: pages::livepc::LivePage,
    tweaks: pages::tweaks::TweaksPage,
    health: pages::health::HealthPage,
    hardware: pages::hardware::HardwarePage,
    search: pages::search::SearchPage,
    undo: pages::undo::UndoPage,
    settings: pages::settings::SettingsPage,
    /// `--shot file.png --wait 6`: save a picture of the window after a few seconds, then close.
    pub shot: Option<(std::path::PathBuf, f64, bool)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Page, force_dark: Option<bool>) -> Self {
        ui::install_fonts(&cc.egui_ctx);
        let mut settings = Settings::load();
        if let Some(d) = force_dark {
            settings.theme = if d { ThemeMode::Dark } else { ThemeMode::Light };
        }
        if settings.practice {
            util::set_dry_run(true);
        }
        let dark = match settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => cc.egui_ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(true),
        };
        ui::apply_theme(&cc.egui_ctx, dark);
        let logo = image::load_from_memory(include_bytes!("../assets/icon_256.png")).ok().map(|img| {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            cc.egui_ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::LINEAR)
        });
        let shared = Shared {
            journal: Arc::new(Mutex::new(Journal::load())),
            admin: crate::sys::shell::is_admin(),
            settings,
            goto: None,
            toasts: Arc::new(Mutex::new(Vec::new())),
            shown: Vec::new(),
            busy: Arc::new(Mutex::new(None)),
            generation: Arc::new(Mutex::new(0)),
        };
        pages::heavy::start(&cc.egui_ctx, &shared);
        Self {
            page: start,
            shared,
            logo,
            dark,
            home: Default::default(),
            startup: Default::default(),
            cleaner: Default::default(),
            disk: Default::default(),
            uninstall: Default::default(),
            tasks: Default::default(),
            heavy: Default::default(),
            live: Default::default(),
            boost: Default::default(),
            tweaks: Default::default(),
            health: Default::default(),
            hardware: Default::default(),
            search: Default::default(),
            undo: Default::default(),
            settings: Default::default(),
            shot: None,
        }
    }

    fn handle_shot(&mut self, ctx: &egui::Context) {
        let Some((path, wait, asked)) = self.shot.clone() else { return };
        let t = ctx.input(|i| i.time);
        if !asked && t > wait {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            self.shot = Some((path.clone(), wait, true));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let img = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
        });
        if let Some(img) = img {
            let [w, h] = img.size;
            let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                let _ = buf.save(&path);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        let p = if self.dark { ui::DARK } else { ui::LIGHT };
        egui::SidePanel::left("nav")
            .exact_width(228.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.side).inner_margin(Margin::symmetric(12, 14)).stroke(Stroke::new(1.0, p.border)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(t) = &self.logo {
                        ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(38.0)).corner_radius(CornerRadius::same(8)));
                    }
                    ui.vertical(|ui| {
                        ui.add_space(1.0);
                        ui.label(ui::semibold(util::APP_NAME, 17.0).color(p.text));
                        ui.label(RichText::new("Speed and care for Windows").small().color(p.muted));
                    });
                });
                ui.add_space(14.0);
                for (pg, cp, label) in Page::NAV {
                    if pg == Page::Undo {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(4.0);
                    }
                    let sel = self.page == pg;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), egui::Sense::click());
                    let bg = if sel {
                        p.accent_soft
                    } else if resp.hovered() {
                        p.card2
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
                    if sel {
                        let bar = egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, 18.0));
                        ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
                    }
                    let fg = if sel { p.accent } else { p.text };
                    ui.painter().text(
                        rect.left_center() + Vec2::new(14.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        cp,
                        egui::FontId::new(15.0, egui::FontFamily::Name("icons".into())),
                        if sel { p.accent } else { p.muted },
                    );
                    ui.painter().text(
                        rect.left_center() + Vec2::new(40.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::new(14.0, if sel { egui::FontFamily::Name("semibold".into()) } else { egui::FontFamily::Proportional }),
                        fg,
                    );
                    if pg == Page::Undo {
                        let n = self.shared.journal.lock().map(|j| j.active().count()).unwrap_or(0);
                        if n > 0 {
                            ui.painter().text(
                                rect.right_center() - Vec2::new(10.0, 0.0),
                                egui::Align2::RIGHT_CENTER,
                                n.to_string(),
                                egui::FontId::proportional(12.0),
                                p.muted,
                            );
                        }
                    }
                    if resp.clicked() {
                        self.page = pg;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(RichText::new(format!("v{}  ·  by Vynoriq", util::APP_VERSION)).small().color(p.muted));
                    if util::dry_run() {
                        ui::pill(ui, "Practice mode: nothing is changed", Tone::Warn);
                    }
                    if !self.shared.admin {
                        if ui.add(egui::Button::new(RichText::new("Restart as administrator").small()).corner_radius(CornerRadius::same(6))).on_hover_text("Some fixes (services, system tweaks, restore points, fast search) need administrator rights").clicked()
                            && crate::sys::shell::relaunch_as_admin("")
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    } else {
                        ui::pill(ui, "Administrator", Tone::Good);
                    }
                });
            });
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Ok(mut q) = self.shared.toasts.lock() {
            for (tone, lines) in q.drain(..) {
                self.shared.shown.push(Toast { tone, lines, born: now });
            }
        }
        self.shared.shown.retain(|t| now - t.born < 9.0 + t.lines.len() as f64 * 0.8);
        if let Some(b) = self.shared.busy() {
            egui::Area::new("busy".into()).anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0)).show(ctx, |ui| {
                let p = ui::pal(ui);
                egui::Frame::new().fill(p.card).stroke(Stroke::new(1.0, p.accent)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(b);
                    });
                });
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        if self.shared.shown.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        egui::Area::new("toasts".into()).anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0)).show(ctx, |ui| {
            let p = ui::pal(ui);
            let mut close = None;
            for (i, t) in self.shared.shown.iter().enumerate() {
                let c = ui::tone_color(&p, t.tone);
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, c))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(460.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                for (k, l) in t.lines.iter().take(14).enumerate() {
                                    if k == 0 {
                                        ui.label(RichText::new(l).color(c).strong());
                                    } else {
                                        ui.label(RichText::new(l).small());
                                    }
                                }
                                if t.lines.len() > 14 {
                                    ui.label(RichText::new(format!("... and {} more", t.lines.len() - 14)).small());
                                }
                            });
                            if ui.small_button("✕").clicked() {
                                close = Some(i);
                            }
                        });
                    });
                ui.add_space(6.0);
            }
            if let Some(i) = close {
                self.shared.shown.remove(i);
            }
        });
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        pages::heavy::on_exit();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // theme can change from Settings
        let want_dark = match self.shared.settings.theme {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => ctx.system_theme().map(|t| t == egui::Theme::Dark).unwrap_or(self.dark),
        };
        if want_dark != self.dark {
            self.dark = want_dark;
            ui::apply_theme(ctx, want_dark);
        }
        if let Some(g) = self.shared.goto.take() {
            self.page = g;
        }
        self.sidebar(ctx);
        let p = if self.dark { ui::DARK } else { ui::LIGHT };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(Margin { left: 26, right: 26, top: 18, bottom: 10 })).show(ctx, |ui| {
            let sh = &mut self.shared;
            match self.page {
                Page::Home => self.home.ui(ui, sh),
                Page::Startup => self.startup.ui(ui, sh),
                Page::Cleaner => self.cleaner.ui(ui, sh),
                Page::Disk => self.disk.ui(ui, sh),
                Page::Uninstall => self.uninstall.ui(ui, sh),
                Page::Tasks => self.tasks.ui(ui, sh),
                Page::Boost => self.boost.ui(ui, sh),
                Page::Heavy => self.heavy.ui(ui, sh),
                Page::Live => self.live.ui(ui, sh),
                Page::Tweaks => self.tweaks.ui(ui, sh),
                Page::Health => self.health.ui(ui, sh),
                Page::Hardware => self.hardware.ui(ui, sh),
                Page::Search => self.search.ui(ui, sh),
                Page::Undo => self.undo.ui(ui, sh),
                Page::Settings => self.settings.ui(ui, sh),
            }
        });
        self.tasks.set_visible(self.page == Page::Tasks);
        self.toasts(ctx);
        self.handle_shot(ctx);
    }
}
