#![windows_subsystem = "windows"]
//! An all-in-one PC speed and care toolkit for Windows 10 and 11.
//! Every change is explained, logged with its old value, and can be undone with one click.

mod app;
mod journal;
mod pages;
mod sys;
mod ui;
mod util;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut start = app::Page::Home;
    let mut force_dark = None;
    let mut shot: Option<std::path::PathBuf> = None;
    let mut wait = 6.0f64;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--practice" | "--dry-run" => util::set_dry_run(true),
            "--dark" => force_dark = Some(true),
            "--light" => force_dark = Some(false),
            "--shot" if i + 1 < args.len() => {
                i += 1;
                shot = Some(args[i].clone().into());
            }
            "--query" if i + 1 < args.len() => {
                i += 1;
                let _ = util::START_QUERY.set(args[i].clone());
            }
            "--scan" if i + 1 < args.len() => {
                i += 1;
                let _ = util::START_SCAN.set(args[i].clone());
            }
            "--film" if i + 1 < args.len() => {
                i += 1;
                let frames = args.iter().position(|a| a == "--frames").and_then(|k| args.get(k + 1)).and_then(|v| v.parse().ok()).unwrap_or(600);
                let _ = std::fs::create_dir_all(&args[i]);
                let _ = util::FILM.set((args[i].clone().into(), frames));
                start = app::Page::Live;
                util::SHOT_MODE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            "--wait" if i + 1 < args.len() => {
                i += 1;
                wait = args[i].parse().unwrap_or(6.0);
            }
            "--page" if i + 1 < args.len() => {
                i += 1;
                if let Some(p) = app::Page::from_arg(&args[i]) {
                    start = p;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let practice_forced = util::dry_run();

    let icon = image::load_from_memory(include_bytes!("../assets/icon_256.png")).ok().map(|img| {
        let rgba = img.to_rgba8();
        egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
    });
    let mut vp = egui::ViewportBuilder::default()
        .with_title(util::APP_NAME)
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([980.0, 640.0]);
    if let Some(ic) = icon {
        vp = vp.with_icon(ic);
    }
    let opts = eframe::NativeOptions { viewport: vp, ..Default::default() };
    eframe::run_native(
        util::APP_NAME,
        opts,
        Box::new(move |cc| {
            let mut a = app::App::new(cc, start, force_dark);
            if shot.is_some() {
                util::SHOT_MODE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            a.shot = shot.map(|p| (p, wait, false));
            if practice_forced {
                util::set_dry_run(true);
            }
            Ok(Box::new(a))
        }),
    )
}
