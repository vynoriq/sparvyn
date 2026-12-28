//! Look and feel: colours for light and dark, Segoe UI from Windows, and small reusable widgets.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Stroke, TextStyle, Ui, Vec2};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub side: Color32,
    pub card: Color32,
    pub card2: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub info: Color32,
}

pub const DARK: Pal = Pal {
    dark: true,
    bg: Color32::from_rgb(0x11, 0x15, 0x1A),
    side: Color32::from_rgb(0x0C, 0x10, 0x14),
    card: Color32::from_rgb(0x19, 0x1F, 0x26),
    card2: Color32::from_rgb(0x20, 0x27, 0x30),
    border: Color32::from_rgb(0x2A, 0x32, 0x3C),
    text: Color32::from_rgb(0xE7, 0xEB, 0xEF),
    muted: Color32::from_rgb(0x8E, 0x99, 0xA6),
    accent: Color32::from_rgb(0x22, 0xC3, 0x8A),
    accent_soft: Color32::from_rgb(0x15, 0x3A, 0x2E),
    on_accent: Color32::from_rgb(0x05, 0x1A, 0x12),
    good: Color32::from_rgb(0x3D, 0xD6, 0x8C),
    warn: Color32::from_rgb(0xF2, 0xB3, 0x3D),
    bad: Color32::from_rgb(0xF0, 0x6A, 0x6A),
    info: Color32::from_rgb(0x5C, 0xA8, 0xF5),
};

pub const LIGHT: Pal = Pal {
    dark: false,
    bg: Color32::from_rgb(0xF3, 0xF5, 0xF7),
    side: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    card2: Color32::from_rgb(0xF5, 0xF7, 0xF9),
    border: Color32::from_rgb(0xE0, 0xE5, 0xEA),
    text: Color32::from_rgb(0x16, 0x1E, 0x27),
    muted: Color32::from_rgb(0x64, 0x6F, 0x7B),
    accent: Color32::from_rgb(0x0E, 0xA2, 0x6E),
    accent_soft: Color32::from_rgb(0xDD, 0xF5, 0xEB),
    on_accent: Color32::WHITE,
    good: Color32::from_rgb(0x12, 0x9E, 0x5C),
    warn: Color32::from_rgb(0xC7, 0x84, 0x0B),
    bad: Color32::from_rgb(0xD6, 0x45, 0x45),
    info: Color32::from_rgb(0x25, 0x75, 0xD0),
};

pub fn pal(ui: &Ui) -> Pal {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new("C:\\Windows\\Fonts");
    let mut load = |key: &str, file: &str| -> bool {
        match std::fs::read(dir.join(file)) {
            Ok(b) => {
                fonts.font_data.insert(key.into(), Arc::new(FontData::from_owned(b)));
                true
            }
            Err(_) => false,
        }
    };
    let ui_ok = load("segoe", "segoeui.ttf");
    let sb_ok = load("segoe-sb", "seguisb.ttf");
    let ic_ok = load("icons", "SegoeIcons.ttf") || load("icons", "segmdl2.ttf");
    if ui_ok {
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    // Fallbacks for program names in Chinese, Japanese, Korean and symbols.
    for (key, file) in [("cjk", "msyh.ttc"), ("jp", "YuGothR.ttc"), ("kr", "malgun.ttf"), ("sym", "seguisym.ttf")] {
        if load(key, file) {
            fonts.families.get_mut(&FontFamily::Proportional).unwrap().push(key.into());
        }
    }
    let mut sb = vec![];
    if sb_ok {
        sb.push("segoe-sb".to_string());
    }
    sb.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("semibold".into()), sb);
    let mut ic = vec![];
    if ic_ok {
        ic.push("icons".to_string());
    }
    ic.extend(fonts.families[&FontFamily::Proportional].clone());
    fonts.families.insert(FontFamily::Name("icons".into()), ic);
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    let p = if dark { DARK } else { LIGHT };
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.extreme_bg_color = if dark { Color32::from_rgb(0x0E, 0x12, 0x16) } else { Color32::from_rgb(0xF7, 0xF8, 0xFA) };
    v.faint_bg_color = p.card2;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    v.override_text_color = Some(p.text);
    for (w, fill) in [
        (&mut v.widgets.noninteractive, p.card),
        (&mut v.widgets.inactive, p.card2),
        (&mut v.widgets.hovered, if dark { Color32::from_rgb(0x2A, 0x33, 0x3E) } else { Color32::from_rgb(0xEA, 0xEE, 0xF2) }),
        (&mut v.widgets.active, if dark { Color32::from_rgb(0x31, 0x3B, 0x47) } else { Color32::from_rgb(0xE0, 0xE6, 0xEC) }),
        (&mut v.widgets.open, p.card2),
    ] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    ctx.set_visuals(v);

    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Name("semibold".into()))),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = Vec2::new(8.0, 7.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.scroll.bar_width = 8.0;
    });
}

pub fn icon(cp: char, size: f32) -> RichText {
    RichText::new(cp.to_string()).font(FontId::new(size, FontFamily::Name("icons".into())))
}

pub fn semibold(t: impl Into<String>, size: f32) -> RichText {
    RichText::new(t.into()).font(FontId::new(size, FontFamily::Name("semibold".into())))
}

pub mod ic {
    pub const HOME: char = '\u{E80F}';
    pub const SPEED: char = '\u{EC4A}';
    pub const POWER: char = '\u{E7E8}';
    pub const BROOM: char = '\u{EA99}';
    pub const DRIVE: char = '\u{EDA2}';
    pub const DELETE: char = '\u{E74D}';
    pub const TASKS: char = '\u{E9D9}';
    pub const GAME: char = '\u{E7FC}';
    pub const SHIELD: char = '\u{EA18}';
    pub const HEART: char = '\u{E95E}';
    pub const CHIP: char = '\u{E950}';
    pub const SEARCH: char = '\u{E721}';
    pub const UNDO: char = '\u{E7A7}';
    pub const SETTINGS: char = '\u{E713}';
    pub const PRIVACY: char = '\u{E72E}';
    pub const WARN: char = '\u{E7BA}';
    pub const OK: char = '\u{E930}';
    pub const INFO: char = '\u{E946}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const REFRESH: char = '\u{E72C}';
    pub const ADMIN: char = '\u{E7EF}';
    pub const BACK: char = '\u{E72B}';
    pub const MEMORY: char = '\u{E964}';
    pub const BOLT: char = '\u{E945}';
    pub const LIVE: char = '\u{E7F4}';
}

/// A rounded card with a title line.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| add(ui)).inner
        })
        .inner
}

/// A card with a fixed width.
pub fn card_w<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(w);
            ui.vertical(|ui| {
                ui.set_width(w);
                add(ui)
            })
            .inner
        })
        .inner
}

pub fn page_header(ui: &mut Ui, title: &str, sub: &str) {
    let p = pal(ui);
    ui.add_space(4.0);
    ui.label(semibold(title, 24.0).color(p.text));
    if !sub.is_empty() {
        ui.label(RichText::new(sub).color(p.muted));
    }
    ui.add_space(10.0);
}

pub fn section(ui: &mut Ui, t: &str) {
    let p = pal(ui);
    ui.label(semibold(t, 15.5).color(p.text));
}

pub fn muted(ui: &mut Ui, t: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(t.into()).color(p.muted));
}

pub fn small(ui: &mut Ui, t: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(t.into()).small().color(p.muted));
}

pub fn primary(ui: &mut Ui, t: &str) -> egui::Response {
    let p = pal(ui);
    ui.add(
        egui::Button::new(semibold(t, 14.0).color(p.on_accent))
            .fill(p.accent)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

pub fn secondary(ui: &mut Ui, t: &str) -> egui::Response {
    ui.add(egui::Button::new(t).corner_radius(CornerRadius::same(7)).min_size(Vec2::new(0.0, 32.0)))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Info,
    Muted,
}

pub fn tone_color(p: &Pal, t: Tone) -> Color32 {
    match t {
        Tone::Good => p.good,
        Tone::Warn => p.warn,
        Tone::Bad => p.bad,
        Tone::Info => p.info,
        Tone::Muted => p.muted,
    }
}

/// A small coloured label such as "High impact" or "Needs admin".
pub fn pill(ui: &mut Ui, t: &str, tone: Tone) {
    let p = pal(ui);
    let c = tone_color(&p, tone);
    let bg = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), if p.dark { 40 } else { 30 });
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(9)).inner_margin(Margin::symmetric(8, 1)).show(ui, |ui| {
        ui.label(RichText::new(t).small().color(c));
    });
}

/// A big number with a caption, for the stat rows at the top of pages.
pub fn stat(ui: &mut Ui, label: &str, value: &str, tone: Option<Tone>) {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_width(150.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(label).small().color(p.muted));
                let c = tone.map(|t| tone_color(&p, t)).unwrap_or(p.text);
                ui.label(semibold(value, 22.0).color(c));
            });
        });
}

pub type Cell<'a> = Box<dyn FnOnce(&mut Ui, f32) + 'a>;

/// Lays cells out in rows of equal width, as many per row as fit (at least `min_w` wide each).
/// Each cell gets the inner width it may use.
pub fn flow(ui: &mut Ui, min_w: f32, cells: Vec<Cell<'_>>) {
    let gap = 10.0;
    let avail = ui.available_width();
    let n = (((avail + gap) / (min_w + gap)).floor() as usize).max(1);
    let w = ((avail - gap * (n as f32 - 1.0)) / n as f32).floor();
    let mut it = cells.into_iter().peekable();
    while it.peek().is_some() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for _ in 0..n {
                if let Some(c) = it.next() {
                    c(ui, w);
                }
            }
        });
        ui.add_space(3.0);
    }
}

/// A card that fills one `flow` cell.
pub fn cell_card<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_w(ui, w - 34.0, add)
}

/// A row of stat tiles that wraps cleanly.
pub fn stats(ui: &mut Ui, min_w: f32, items: Vec<(&str, String, Option<Tone>)>) {
    let cells: Vec<Cell<'_>> = items
        .into_iter()
        .map(|(l, v, t)| -> Cell<'_> {
            Box::new(move |ui: &mut Ui, w: f32| {
                let p = pal(ui);
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(w - 30.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(l).small().color(p.muted));
                            let c = t.map(|t| tone_color(&p, t)).unwrap_or(p.text);
                            ui.add(egui::Label::new(semibold(v, 22.0).color(c)).truncate());
                        });
                    });
            })
        })
        .collect();
    flow(ui, min_w, cells);
}

/// A thin horizontal bar, 0..1.
pub fn bar(ui: &mut Ui, frac: f32, width: f32, color: Color32) {
    let p = pal(ui);
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), egui::Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(3), p.card2);
    let mut f = r;
    f.set_width(r.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, CornerRadius::same(3), color);
}

pub fn status_line(ui: &mut Ui, tone: Tone, text: &str) {
    let p = pal(ui);
    let (cp, c) = match tone {
        Tone::Good => (ic::OK, p.good),
        Tone::Warn => (ic::WARN, p.warn),
        Tone::Bad => (ic::WARN, p.bad),
        _ => (ic::INFO, p.info),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(icon(cp, 14.0).color(c));
        ui.label(text);
    });
}

pub fn spinner_line(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        muted(ui, text);
    });
}
