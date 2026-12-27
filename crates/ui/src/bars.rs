//! Notices under the ribbon: members skipped on open, a text.json that does not
//! parse, a deck that never started, a file changed by another program; and the list of script
//! errors behind the status bar's red dot.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use egui::{Color32, RichText, Ui};
use lythos_chrome::theme::{self, Tokens};
use serde_json::json;

use crate::app::LythosApp;

const NOT_READY: Duration = Duration::from_secs(15);
const DISK_CHECK: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct BarState {
    /// When the stage of each deck was last started, to notice one that never reports ready.
    started: HashMap<u64, Instant>,
    /// The file's modification time as we last wrote or read it.
    disk: HashMap<u64, SystemTime>,
    checked: Option<Instant>,
    /// Decks whose file changed on disk and the user has not answered yet.
    pub changed: Vec<u64>,
    /// Decks whose skipped-members bar was dismissed.
    dismissed: Vec<u64>,
    pub errors_open: bool,
}

impl BarState {
    pub(crate) fn written(&mut self, doc: &lythos_engine::DocState) {
        if let Some((_, time)) = doc.disk_stamp {
            self.disk.insert(doc.uid, time);
        }
        self.changed.retain(|&uid| uid != doc.uid);
    }
}

fn mtime(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl LythosApp {
    /// Per-frame: the start timers and the check for a file changed by another program.
    pub fn bars_pump(&mut self, ctx: &egui::Context) {
        let Some(d) = self.session.active() else { return };
        let uid = d.uid;
        if self.session.saving(uid) {
            return;
        }
        self.bars.started.entry(uid).or_insert_with(Instant::now);
        let Some(path) = d.path.as_deref().filter(|_| !d.imported) else { return };
        let check = ctx.input(|i| i.focused) && self.bars.checked.is_none_or(|c| c.elapsed() > DISK_CHECK);
        if !check && self.bars.disk.contains_key(&uid) {
            return;
        }
        let Some(now) = mtime(path) else { return };
        let previous = self.bars.disk.entry(uid).or_insert(now);
        if check {
            self.bars.checked = Some(Instant::now());
            if *previous != now && !self.bars.changed.contains(&uid) {
                self.bars.changed.push(uid);
            }
        }
    }

    /// Run the on-disk check now, as if the window had just regained focus.
    pub fn bars_pump_for_test(&mut self) {
        self.bars.checked = None;
        let ctx = egui::Context::default();
        ctx.input_mut(|i| i.focused = true);
        self.bars_pump(&ctx);
    }

    /// The deck was just saved to `path`: that write is not a change by someone else.
    pub fn bars_saved(&mut self) {
        let Some(d) = self.session.active() else { return };
        if let Some(time) = d.path.as_deref().and_then(mtime) {
            self.bars.disk.insert(d.uid, time);
        }
        self.bars.changed.retain(|&uid| uid != d.uid);
    }
}

fn bar(ui: &mut Ui, fill: Color32, ink: Color32, text: &str, buttons: &mut dyn FnMut(&mut Ui)) {
    egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(text).font(theme::font(12.0)).color(ink));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| buttons(ui));
        });
    });
}

/// The bars, as a panel under the ribbon. Nothing is drawn when there is nothing to say.
pub fn show(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let uid = d.uid;
    let yellow = if t.dark { Color32::from_rgb(0x4A, 0x3E, 0x12) } else { Color32::from_rgb(0xFB, 0xF0, 0xC2) };
    let red = if t.dark { Color32::from_rgb(0x55, 0x1E, 0x1A) } else { Color32::from_rgb(0xF9, 0xD6, 0xD2) };
    let skipped: Vec<String> = d.report.skipped.iter().map(|k| k.path.clone()).collect();
    let text_error = d.text_error.clone();
    let stage_error = d.stage_error.clone();
    let not_started = !d.live.ready && app.live.is_some() && app.bars.started.get(&uid).is_some_and(|s| s.elapsed() > NOT_READY);
    let last_error = d.live.errors.last().cloned();
    let changed = app.bars.changed.contains(&uid);
    let level_note = d.level_note.clone();
    let skip_bar = !skipped.is_empty() && !app.bars.dismissed.contains(&uid);
    let rejected = app.editing.as_ref().is_some_and(|e| e.rejected);
    if !(rejected
        || skip_bar
        || text_error.is_some()
        || stage_error.is_some()
        || not_started
        || changed
        || app.crash_stopped
        || app.no_webgl
        || level_note.is_some())
    {
        return;
    }
    egui::Panel::top("lythos-bars").frame(egui::Frame::NONE).show(ui, |ui| {
        if rejected {
            let large = app.editing.as_ref().is_some_and(|e| e.browser_only);
            let message = if large {
                "Draft exceeds 256 KiB. Shorten it or copy it in sections before leaving."
            } else {
                "Draft unsaved. Copy your changes before discarding them."
            };
            bar(ui, red, t.text, message, &mut |ui| {
                if ui.button("Discard draft").clicked() {
                    app.discard_rejected_draft();
                }
                if !large
                    && ui.button("Copy draft").clicked()
                    && let Some(e) = &app.editing
                {
                    ui.ctx().copy_text(e.html.clone());
                }
            });
        }
        if skip_bar {
            let list = skipped.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            let more = if skipped.len() > 4 { format!(" and {} more", skipped.len() - 4) } else { String::new() };
            bar(ui, yellow, t.text, &format!("{} members were skipped: {list}{more}. They are not written on save.", skipped.len()), &mut |ui| {
                if ui.button("Dismiss").clicked() {
                    app.bars.dismissed.push(uid);
                }
                if ui.button("Show in File > Info").clicked() {
                    app.ui.backstage = true;
                }
            });
        }
        if let Some(e) = &stage_error {
            bar(ui, yellow, t.text, &format!("{e}. Scene editing is disabled. The original bytes will be saved."), &mut |ui| {
                if ui.button("Extract stage.json…").clicked() {
                    crate::chrome::extract_member(app, "stage.json");
                }
                if ui.button("Reset scene overrides").on_hover_text("Remove the damaged stage.json. Undo restores it.").clicked() {
                    app.run("archive.remove", serde_json::json!({"member": "stage.json"}));
                }
            });
        }
        if let Some(e) = &text_error {
            bar(ui, yellow, t.text, &format!("text.json could not be read: {e}. The deck is open with no card editing."), &mut |ui| {
                if ui.button("Extract text.json…").clicked() {
                    crate::chrome::extract_member(app, "text.json");
                }
            });
        }
        if let Some(note) = &level_note {
            bar(ui, yellow, t.text, &format!("{note}. The deck is play-only: nothing on its cards can be edited."), &mut |_| {});
        }
        if app.no_webgl {
            bar(
                ui,
                yellow,
                t.text,
                "WebGL is not available, so the 3D stage cannot draw. Updating your graphics drivers may fix this. Text editing still works.",
                &mut |ui| {
                    if ui.button("Dismiss").clicked() {
                        app.no_webgl = false;
                    }
                },
            );
        }
        if app.crash_stopped {
            bar(ui, red, t.text, "The stage's renderer keeps crashing, so it has been stopped. Your deck is safe in memory.", &mut |ui| {
                if ui.button("Reload").clicked() {
                    app.restart_after_crashes();
                }
            });
        }
        if not_started {
            let why = last_error.map_or_else(String::new, |e| format!(" Last console error: {e}"));
            bar(ui, red, t.text, &format!("The deck did not start.{why}"), &mut |ui| {
                if ui.button("Reload").clicked() {
                    app.reload_stage();
                }
            });
        }
        if changed {
            bar(ui, yellow, t.text, "This file was changed by another program.", &mut |ui| {
                if ui.button("Keep mine").clicked() {
                    app.bars_saved();
                }
                if ui.button("Reload (loses unsaved edits)").clicked() {
                    app.reload_from_disk();
                }
            });
        }
    });
}

/// The script errors the page raised, newest last (the last 50).
pub fn errors_window(app: &mut LythosApp, ctx: &egui::Context, t: &Tokens) {
    if !app.bars.errors_open {
        return;
    }
    let errors: Vec<String> = app.session.active().map(|d| d.live.errors.clone()).unwrap_or_default();
    let mut open = true;
    egui::Window::new("Script errors").open(&mut open).default_width(560.0).show(ctx, |ui| {
        if errors.is_empty() {
            ui.label("None.");
        }
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for e in errors.iter().rev().take(50) {
                ui.label(RichText::new(e).font(egui::FontId::monospace(11.5)).color(t.text));
            }
        });
        ui.label(RichText::new("The stage keeps its last good frame.").font(theme::font(11.0)).color(t.text_dim));
    });
    app.bars.errors_open = open;
}

impl LythosApp {
    /// Keep the open copy until its replacement has loaded successfully.
    pub fn reload_from_disk(&mut self) {
        let Some(index) = self.session.active_index() else { return };
        let current = &self.session.documents()[index];
        let uid = current.uid;
        if self.session.saving(uid) {
            self.toast = Some(crate::toast::Toast::info("Wait for this save to finish before reloading."));
            return;
        }
        let Some(path) = current.path.as_ref() else { return };
        if self.run("file.open", json!({ "path": path })).is_some() {
            self.session.close_document(index);
            self.bars.changed.retain(|&id| id != uid);
            self.bars_saved();
        }
    }

    /// Start the stage page again, at the same shot.
    pub fn reload_stage(&mut self) {
        if let Some(d) = self.session.active() {
            self.bars.started.insert(d.uid, Instant::now());
        }
        self.session.push_request(lythos_engine::Request::Reload);
    }
}
