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
    tabs: HashMap<u64, Notices>,
    checked: Option<(u64, Instant)>,
    pub errors_open: bool,
}

#[derive(Default)]
struct Notices {
    started: Option<Instant>,
    dismissed: bool,
    change: Option<ExternalChange>,
}

struct ExternalChange {
    base: (u64, SystemTime),
    observed: (u64, SystemTime),
    kept: bool,
}

impl BarState {
    pub fn changed(&self, doc: &lythos_engine::DocState) -> bool {
        self.tabs
            .get(&doc.uid)
            .and_then(|n| n.change.as_ref())
            .is_some_and(|c| !c.kept && Some(c.base) == doc.disk_stamp())
    }
}

impl LythosApp {
    pub fn bars_pump(&mut self, ctx: &egui::Context) {
        let Some(d) = self.session.active() else {
            self.bars.tabs.clear();
            return;
        };
        let uid = d.uid;
        if self.bars.checked.is_none_or(|(last, _)| last != uid) {
            self.bars.tabs.retain(|id, _| self.session.document(*id).is_some());
        }
        let tab = self.bars.tabs.entry(uid).or_default();
        tab.started.get_or_insert_with(Instant::now);
        if self.session.saving(uid)
            || !ctx.input(|i| i.focused)
            || self.bars.checked.is_some_and(|(last, time)| last == uid && time.elapsed() <= DISK_CHECK)
        {
            return;
        }
        self.bars.checked = Some((uid, Instant::now()));
        let (Some(path), Some(base)) = (d.path.as_deref(), d.disk_stamp()) else { return };
        let Some(observed) = lythos_engine::io::file_stamp(path) else { return };
        if observed == base {
            tab.change = None;
        } else if tab.change.as_ref().is_none_or(|c| c.observed != observed || c.base != base) {
            tab.change = Some(ExternalChange { base, observed, kept: false });
        }
    }

    pub fn bars_pump_for_test(&mut self) {
        self.bars.checked = None;
        let ctx = egui::Context::default();
        ctx.input_mut(|i| i.focused = true);
        self.bars_pump(&ctx);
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

pub fn show(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let uid = d.uid;
    let yellow = if t.dark { Color32::from_rgb(0x4A, 0x3E, 0x12) } else { Color32::from_rgb(0xFB, 0xF0, 0xC2) };
    let red = if t.dark { Color32::from_rgb(0x55, 0x1E, 0x1A) } else { Color32::from_rgb(0xF9, 0xD6, 0xD2) };
    let skipped: Vec<String> = d.report.skipped.iter().map(|k| k.path.clone()).collect();
    let text_error = d.text_error().map(str::to_owned);
    let stage_error = d.stage_error().map(str::to_owned);
    let not_started = !d.live.ready
        && app.renderer.live.is_some()
        && app.bars.tabs.get(&uid).and_then(|n| n.started).is_some_and(|s| s.elapsed() > NOT_READY);
    let last_error = d.live.errors.last().cloned();
    let changed = app.bars.changed(d);
    let level_note = d.level_note.clone();
    let skip_bar = !skipped.is_empty() && !app.bars.tabs.get(&uid).is_some_and(|n| n.dismissed);
    let rejected = app.edit.active.as_ref().is_some_and(crate::editing::Editing::is_rejected);
    if !(rejected
        || skip_bar
        || text_error.is_some()
        || stage_error.is_some()
        || not_started
        || changed
        || app.renderer.crash_stopped
        || app.renderer.no_webgl
        || level_note.is_some())
    {
        return;
    }
    egui::Panel::top("lythos-bars").frame(egui::Frame::NONE).show(ui, |ui| {
        if rejected {
            let large = app.edit.active.as_ref().is_some_and(crate::editing::Editing::is_browser_only);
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
                    && let Some(e) = &app.edit.active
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
                    app.bars.tabs.entry(uid).or_default().dismissed=true;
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
        if app.renderer.no_webgl {
            bar(
                ui,
                yellow,
                t.text,
                "WebGL is not available, so the 3D stage cannot draw. Updating your graphics drivers may fix this. Text editing still works.",
                &mut |ui| {
                    if ui.button("Dismiss").clicked() {
                        app.renderer.no_webgl = false;
                    }
                },
            );
        }
        if app.renderer.crash_stopped {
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
                if ui.button("Keep mine").clicked()
                    && let Some(change) = app.bars.tabs.get_mut(&uid).and_then(|n|n.change.as_mut()) {
                    // Acknowledge only the displayed version. Save still checks the original stamp.
                    change.kept = true;
                }
                if ui.button("Reload (loses unsaved edits)").clicked() {
                    app.reload_from_disk();
                }
            });
        }
    });
}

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
        let Some(index) = self.session.active_index() else {
            return;
        };
        let current = &self.session.documents()[index];
        let uid = current.uid;
        if self.session.saving(uid) {
            self.toast = Some(crate::toast::Toast::info("Wait for this save to finish before reloading."));
            return;
        }
        let Some(path) = current.path.as_ref() else { return };
        if self.run("file.open", json!({ "path": path })).is_some() {
            if let Err(error) = self.session.discard_document(index) {
                self.toast = Some(crate::toast::Toast::error(error.to_string()));
                return;
            }
            self.bars.tabs.remove(&uid);
        }
    }

    pub fn reload_stage(&mut self) {
        if let Some(d) = self.session.active() {
            self.bars.tabs.entry(d.uid).or_default().started = Some(Instant::now());
        }
        self.session.push_request(lythos_engine::Request::Reload);
    }
}
