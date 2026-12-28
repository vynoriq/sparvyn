//! Settings and about.

use crate::app::{Shared, ThemeMode};
use crate::ui::{self, Tone};
use crate::util;
use egui::Ui;

#[derive(Default)]
pub struct SettingsPage;

impl SettingsPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        ui::page_header(ui, "Settings", "");
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui::card(ui, |ui| {
                ui::section(ui, "Look");
                ui.horizontal(|ui| {
                    for (m, l) in [(ThemeMode::System, "Same as Windows"), (ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")] {
                        if ui.selectable_label(sh.settings.theme == m, l).clicked() {
                            sh.settings.theme = m;
                            sh.settings.save();
                        }
                    }
                });
            });
            ui.add_space(8.0);
            ui::card(ui, |ui| {
                ui::section(ui, "Safety");
                if ui.checkbox(&mut sh.settings.restore_point_first, "Make a Windows restore point before big changes").changed() {
                    sh.settings.save();
                }
                ui::small(ui, "Needs administrator rights and System Protection on drive C:. Windows makes at most one every 24 hours; the undo journal covers every change either way.");
                let mut practice = util::dry_run();
                if ui.checkbox(&mut practice, "Practice mode: show what would change, but change nothing").changed() {
                    util::set_dry_run(practice);
                    sh.settings.practice = practice;
                    sh.settings.save();
                }
                if ui.checkbox(&mut sh.settings.browser_consent, "Allow the cleaner to empty browser caches").changed() {
                    sh.settings.save();
                }
            });
            ui.add_space(8.0);
            ui::card(ui, |ui| {
                ui::section(ui, "Rights");
                if sh.admin {
                    ui::status_line(ui, Tone::Good, "Running as administrator: every feature is available.");
                } else {
                    ui::status_line(ui, Tone::Info, "Running as a normal user. Services, system tweaks, restore points, Windows' own temp folders and instant search of all drives need administrator rights.");
                    if ui.button("Restart as administrator").clicked() && crate::sys::shell::relaunch_as_admin("") {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            });
            ui.add_space(8.0);
            ui::card(ui, |ui| {
                ui::section(ui, "About");
                ui.label(format!("{} {} by Vynoriq", util::APP_NAME, util::APP_VERSION));
                ui::small(ui, "Free and open source under the MIT or Apache-2.0 licence. Works offline; sends nothing anywhere.");
                ui.horizontal(|ui| {
                    if ui.link("vynoriq.com").clicked() {
                        crate::sys::shell::open("https://vynoriq.com");
                    }
                    if ui.link("Data folder").clicked() {
                        crate::sys::shell::reveal(&util::data_dir().to_string_lossy());
                    }
                });
            });
        });
    }
}
