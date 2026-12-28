//! Undo center: every change the app made, newest first, each with one-click undo.

use crate::app::Shared;
use crate::ui::{self, Tone};
use egui::{RichText, Ui};

#[derive(Default)]
pub struct UndoPage {
    open: std::collections::HashSet<u64>,
    show_undone: bool,
    rp: crate::util::Job<Result<(), String>>,
}

impl UndoPage {
    pub fn ui(&mut self, ui: &mut Ui, sh: &mut Shared) {
        let ctx = ui.ctx().clone();
        if let Some(r) = self.rp.poll(&ctx) {
            match r {
                Ok(()) => sh.toast(Tone::Good, vec!["Restore point created.".into()]),
                Err(e) => sh.toast(Tone::Warn, vec![format!("No restore point: {e}")]),
            }
        }
        ui::page_header(ui, "Undo center", "Everything this app changed, with the old value it saved. Undo any change on its own.");
        let entries = sh.journal.lock().map(|j| j.entries.clone()).unwrap_or_default();
        let active = entries.iter().filter(|e| !e.undone).count();
        ui.horizontal(|ui| {
            ui::stat(ui, "Active changes", &active.to_string(), None);
            ui::stat(ui, "Undone", &(entries.len() - active).to_string(), Some(Tone::Muted));
            ui.vertical(|ui| {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if self.rp.running() {
                        ui::spinner_line(ui, "Making a restore point...");
                    } else if ui.add_enabled(sh.admin, egui::Button::new("Make a restore point now")).on_disabled_hover_text("Needs administrator rights").clicked() {
                        self.rp.start(&ctx, |_| crate::journal::create_restore_point("Manual restore point"));
                    }
                    if ui.button("Open System Restore").on_hover_text("Windows' own tool to go back to a restore point").clicked() {
                        crate::sys::shell::open("rstrui.exe");
                    }
                    ui.checkbox(&mut self.show_undone, "Show undone");
                });
            });
        });
        ui.add_space(6.0);
        if entries.is_empty() {
            ui::card(ui, |ui| ui::muted(ui, "No changes yet. When you turn something off or apply a tweak, it shows up here."));
            return;
        }
        let mut undo: Option<u64> = None;
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            let p = ui::pal(ui);
            for e in entries.iter().rev() {
                if e.undone && !self.show_undone {
                    continue;
                }
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(ui::semibold(&e.title, 14.5).color(if e.undone { p.muted } else { p.text }));
                                ui::pill(ui, &e.area, Tone::Info);
                                if e.undone {
                                    ui::pill(ui, "Undone", Tone::Muted);
                                }
                            });
                            ui::small(ui, format!("{}  ·  {} change{}", e.time, e.changes.len(), if e.changes.len() == 1 { "" } else { "s" }));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !e.undone && ui.add_enabled(sh.busy().is_none(), egui::Button::new("Undo")).clicked() {
                                undo = Some(e.id);
                            }
                            let o = self.open.contains(&e.id);
                            if ui.small_button(if o { "Hide" } else { "Details" }).clicked() {
                                if o {
                                    self.open.remove(&e.id);
                                } else {
                                    self.open.insert(e.id);
                                }
                            }
                        });
                    });
                    if self.open.contains(&e.id) {
                        for c in &e.changes {
                            ui.label(RichText::new(c.describe()).small().monospace().color(p.muted));
                        }
                    }
                });
                ui.add_space(4.0);
            }
        });
        if let Some(id) = undo {
            sh.undo(&ctx, id);
        }
    }
}
