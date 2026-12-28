//! Open, save, recovery and close decisions for each deck. No mutable document
//! references are held while the file picker or save worker runs.

use std::collections::VecDeque;
use std::path::Path;

use lythos_engine::{DocState, EditContext, EngineError, Session, save::SaveRequest};
use serde_json::json;

use crate::{LythosApp, Services, commands::Intent, toast::Toast};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Quit,
    Close(EditContext),
}

#[derive(Default)]
pub struct DocumentManager {
    pub dialog: Option<Dialog>,
    pub quit_confirmed: bool,
    pub(crate) importing: Option<crate::import::Importing>,
    close_after_save: Option<EditContext>,
    pub save_error: Option<String>,
    pub(crate) deferred: Option<crate::commands::DeferredCommand>,
    conflict: Option<(EditContext, SaveRequest)>,
    close_when_idle: bool,
    pub recovery_offer: Vec<lythos_engine::recovery::Entry>,
    failures: VecDeque<(u64, EngineError)>,
    repaint: Option<egui::Context>,
}

impl DocumentManager {
    pub fn confirm_quit(&mut self, ctx: &egui::Context) {
        self.quit_confirmed = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn destination(
        doc: &DocState,
        services: &mut Services,
        as_new: bool,
    ) -> lythos_engine::Result<Option<SaveRequest>> {
        if !as_new && doc.path.is_some() && !doc.imported {
            return Ok(Some(SaveRequest::default()));
        }
        let suggested = format!("{}.lys", doc.title().trim_end_matches(" (imported)"));
        let Some(path) = services.pick_save.as_mut().and_then(|pick| pick(&suggested)) else {
            return Ok(None);
        };
        let mut path = path
            .into_os_string()
            .into_string()
            .map_err(|_| EngineError::Other("Choose a filename that can be represented as UTF-8.".into()))?;
        if !path.to_ascii_lowercase().ends_with(".lys") {
            path.push_str(".lys");
        }
        Ok(Some(SaveRequest::save_as(path)))
    }

    fn poll(&mut self, session: &mut Session) -> Option<EditContext> {
        let mut close = None;
        for completion in session.poll_saves() {
            let uid = completion.context.document;
            if self.close_after_save == Some(completion.context) {
                self.close_after_save = None;
                if completion.result.is_ok() {
                    close = Some(completion.context);
                }
            }
            if let Err(error) = completion.result {
                self.close_when_idle = false;
                // Never turn a conflict at a Save As destination into an
                // invitation to overwrite the document's original file.
                let same = session
                    .document(uid)
                    .and_then(|d| d.path.as_deref())
                    .is_some_and(|path| Path::new(&lythos_engine::io::canonical(path)) == completion.destination);
                let error = if matches!(error, EngineError::DiskConflict) && !same {
                    EngineError::Other(format!(
                        "{} changed during Save As. Choose the destination again.",
                        completion.destination.display()
                    ))
                } else {
                    error
                };
                self.failures.push_back((uid, error));
            }
        }
        close
    }

    pub(crate) fn clear_save_state(&mut self) {
        self.save_error = None;
        self.conflict = None;
    }

    fn record_error(&mut self, session: &Session, uid: u64, error: EngineError) -> String {
        self.conflict = session.document(uid).and_then(|doc| {
            let path = match &error {
                EngineError::DiskConflict => doc.path.clone(),
                EngineError::DestinationExists(path) => Some(path.clone()),
                _ => return None,
            };
            Some((doc.context(), SaveRequest { path, overwrite: true }))
        });
        let message = match session.document(uid) {
            Some(doc) => format!("{} — {error}", doc.title()),
            None => error.to_string(),
        };
        self.save_error = Some(message.clone());
        message
    }

    fn next_failure(&mut self) -> Option<(u64, EngineError)> {
        if self.save_error.is_none() { self.failures.pop_front() } else { None }
    }

    fn overwrite_target(&self, session: &Session) -> Option<(u64, SaveRequest)> {
        let (expected, request) = self.conflict.as_ref()?;
        (session.active()?.context() == *expected).then(|| (expected.document, request.clone()))
    }

    fn enable_recovery(&mut self, session: &mut Session) {
        session.recovery = lythos_engine::recovery::Recovery::with_default_dir();
        if let Some(dir) = session.recovery.dir.clone() {
            self.recovery_offer = lythos_engine::recovery::list(&dir);
        }
    }

    fn discard_first_recovery(&mut self) {
        if let Some(entry) = self.recovery_offer.first().cloned() {
            lythos_engine::recovery::discard(&entry);
            self.recovery_offer.remove(0);
        }
    }

    fn is_picture(path: &Path) -> bool {
        path.extension().and_then(|ext| ext.to_str()).is_some_and(crate::picture::is_extension)
    }

    fn is_openable_drop(path: &Path) -> bool {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        path.is_dir() || [".lys", ".zip", ".html", ".htm"].iter().any(|e| lower.ends_with(e))
    }
}

impl LythosApp {
    /// Transient gestures and edits belong to the outgoing deck. Only the
    /// Code pane keeps separate drafts for each open document.
    pub(crate) fn sync_document(&mut self) {
        if self.renderer.live_uid() == self.session.active().map(|d| d.uid) {
            return;
        }
        self.eq = Default::default();
        self.scene.reset_for_deck();
        self.interaction = Default::default();
        self.edit.reset_for_deck();
        self.docs.deferred = None;
        self.code.retain_open(&self.session);
        self.ui.pane_hidden = true;
        self.ui.picks = Default::default();
        self.ui.section_edit = None;
        self.replace_stage();
    }

    /// True means the job was accepted, not that disk publication succeeded.
    pub fn request_save(&mut self, as_new: bool) -> bool {
        let Some(uid) = self.session.active().map(|d| d.uid) else { return false };
        self.prepare_command(Intent::Save) && self.save_document(uid, as_new)
    }

    fn save_document(&mut self, uid: u64, as_new: bool) -> bool {
        let Some(doc) = self.session.document(uid) else { return false };
        if self.session.saving(uid) {
            self.toast = Some(Toast::info("Save in progress. Wait for it to finish before saving more edits."));
            return false;
        }
        match DocumentManager::destination(doc, &mut self.services, as_new) {
            Ok(Some(request)) => self.schedule_save(uid, request),
            Ok(None) => false,
            Err(error) => {
                self.report_save_error(uid, error);
                false
            }
        }
    }

    fn schedule_save(&mut self, uid: u64, request: SaveRequest) -> bool {
        let repaint = self.docs.repaint.clone();
        if let Err(error) = self.session.start_save_for(uid, request, move || {
            if let Some(ctx) = repaint {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }) {
            self.report_save_error(uid, error);
            return false;
        }
        true
    }

    pub(crate) fn report_save_error(&mut self, uid: u64, error: EngineError) {
        let message = self.docs.record_error(&self.session, uid, error);
        self.errors.push(message);
    }

    pub(crate) fn pump_saves(&mut self, ctx: &egui::Context) {
        self.docs.repaint.get_or_insert_with(|| ctx.clone());
        if let Some(saved) = self.docs.poll(&mut self.session)
            && self.session.active().is_some_and(|doc| doc.context() == saved)
            && !self.is_dirty()
            && self.docs.dialog.is_none()
        {
            self.run_command("file.close");
        }
        if let Some((uid, error)) = self.docs.next_failure() {
            self.report_save_error(uid, error);
        }
        if !self.session.saves_pending()
            && std::mem::take(&mut self.docs.close_when_idle)
            && self.docs.save_error.is_none()
        {
            // The host rechecks drafts and edits through ready_to_quit.
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(crate) fn ready_to_quit(&mut self) -> bool {
        if !self.docs.quit_confirmed && !self.commit_drafts() {
            return false;
        }
        if self.session.saves_pending() {
            self.docs.close_when_idle = true;
            return false;
        }
        if !self.docs.quit_confirmed && self.session.documents().iter().any(|d| self.document_dirty(d)) {
            self.docs.dialog = Some(Dialog::Quit);
            return false;
        }
        true
    }

    /// Closing one tab and quitting the application have different ownership.
    /// Bind a tab prompt and its eventual save completion to the same revision.
    pub(crate) fn ready_to_close(&mut self) -> bool {
        let Some(doc) = self.session.active() else { return true };
        if self.docs.dialog.is_some() {
            return false;
        }
        if self.session.saving(doc.uid) {
            self.toast = Some(Toast::info("Wait for this save to finish before closing."));
            return false;
        }
        if self.is_dirty() {
            self.docs.dialog = Some(Dialog::Close(doc.context()));
            return false;
        }
        true
    }

    pub(crate) fn save_error_dialog(&mut self, ctx: &egui::Context) {
        let Some(msg) = self.docs.save_error.clone() else { return };
        let overwrite = self.docs.overwrite_target(&self.session);
        egui::Window::new("Could not save")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(msg);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let dismiss = if let Some((uid, request)) = overwrite {
                        if ui.button("Save As").clicked() {
                            self.request_save(true);
                        }
                        if ui.button("Overwrite").clicked() && self.prepare_command(Intent::Save) {
                            self.schedule_save(uid, request);
                        }
                        "Cancel"
                    } else {
                        "OK"
                    };
                    if ui.button(dismiss).clicked() {
                        self.docs.clear_save_state();
                    }
                });
            });
    }

    pub(crate) fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.docs.dialog else { return };
        let (message, code) = match dialog {
            Dialog::Close(expected) => {
                let Some(doc) = self.session.active().filter(|d| d.context() == expected) else {
                    self.docs.dialog = None;
                    return;
                };
                (format!("Save changes to “{}” before closing?", doc.title()), self.code.dirty(doc))
            }
            Dialog::Quit => (
                "Save changes to all edited decks before quitting?".to_owned(),
                self.session.documents().iter().any(|d| self.code.dirty(d)),
            ),
        };
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Unsaved changes");
            ui.label(message);
            if code {
                ui.label("There are unapplied changes in the Code pane. Cancel and apply them before saving, or discard them.");
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                save = ui.add_enabled(!code, egui::Button::new("Save")).clicked();
                discard = ui.button("Don't save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if !save && !discard && !cancel && !modal.should_close() {
            return;
        }
        self.docs.dialog = None;
        if save && !self.prepare_command(Intent::Save) {
            return;
        }
        match dialog {
            Dialog::Close(_) if save => {
                // A late text commit can advance the revision we just displayed.
                let Some(saved) = self.session.active().map(DocState::context) else { return };
                if self.save_document(saved.document, false) {
                    self.docs.close_after_save = Some(saved);
                }
            }
            Dialog::Close(expected) if discard => {
                if let Err(error) = self.session.execute_at(expected, "file.close", &json!({"discard":true})) {
                    self.record_edit_error(error.to_string());
                }
            }
            Dialog::Quit if save => self.save_before_quit(),
            Dialog::Quit if discard => {
                self.session.discard_recovery();
                self.docs.confirm_quit(ctx);
            }
            _ => {}
        }
    }

    fn save_before_quit(&mut self) {
        let targets: Vec<_> = self
            .session
            .documents()
            .iter()
            .filter(|d| d.is_dirty() && !self.session.saving(d.uid))
            .map(|d| d.uid)
            .collect();
        self.docs.close_when_idle = targets.into_iter().all(|uid| self.save_document(uid, false));
    }

    pub fn enable_recovery(&mut self) {
        self.docs.enable_recovery(&mut self.session);
    }

    pub(crate) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.docs.recovery_offer.first().cloned() else {
            return;
        };
        let (mut recover, mut discard) = (false, false);
        egui::Window::new("Recover unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!("Lythos closed with unsaved changes to “{}”.", entry.title));
                if let Some(o) = &entry.original {
                    ui.label(
                        egui::RichText::new(format!(
                            "It was saved at {o}; saving the recovered deck writes there."
                        ))
                        .weak(),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    recover = ui.button("Recover").clicked();
                    discard = ui.button("Discard").clicked();
                });
            });
        if recover {
            let file = entry.file.clone();
            if self.run("file.recover", json!({ "file": file, "original": entry.original })).is_some() {
                self.docs.recovery_offer.remove(0);
            }
        } else if discard {
            self.docs.discard_first_recovery();
        }
    }

    pub fn window_title(&self) -> String {
        match self.session.active() {
            Some(d) if self.is_dirty() => format!("{} — Edited", d.title()),
            Some(d) => d.title(),
            None => crate::flavor::app_name().to_owned(),
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_file(path, false);
    }

    pub(crate) fn open_file(&mut self, path: &Path, dropped: bool) {
        if self.session.active().is_some() && DocumentManager::is_picture(path) {
            self.insert_picture_path(path);
        } else if !dropped || DocumentManager::is_openable_drop(path) {
            self.run("file.open", json!({ "path": path }));
        }
    }

    pub fn open_recent(&mut self, path: &str) -> bool {
        if let Some(d) = self.session.documents().iter().position(|d| d.path.as_deref() == Some(path)) {
            if !self.prepare_command(Intent::Switch) {
                return false;
            }
            self.session.set_active(d);
            return true;
        }
        if self.run("file.open", json!({ "path": path })).is_some() {
            return true;
        }
        if !Path::new(path).exists() {
            self.session.recent.remove(path);
        }
        false
    }

    pub fn add_font_file(&mut self) {
        let Some(pick) = self.services.pick_font.as_mut() else {
            return;
        };
        if let Some(p) = pick() {
            self.run("font.add", json!({ "from": p }));
        }
    }

    pub fn open_with_picker(&mut self) {
        let Some(pick) = self.services.pick_open.as_mut() else {
            return;
        };
        if let Some(p) = pick() {
            self.run("file.open", json!({ "path": p }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_adds_lys_extension_and_reuses_existing_non_imported_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let picked = dir.path().join("talk");
        let mut services =
            Services { pick_save: Some(Box::new(move |_| Some(picked.clone()))), ..Default::default() };

        let req = DocumentManager::destination(s.doc().unwrap(), &mut services, false).unwrap().unwrap();
        assert!(req.path.as_deref().unwrap().ends_with("talk.lys"));

        s.execute("file.save_as", &json!({"path": dir.path().join("saved.lys")})).unwrap();
        let req = DocumentManager::destination(s.doc().unwrap(), &mut services, false).unwrap().unwrap();
        assert_eq!(req.path, None, "saving an already-saved deck writes in place without prompting");
    }

    #[test]
    fn window_title_reflects_dirty_and_draft_state_and_open_paths_classify_correctly() {
        let mut app = LythosApp::new(Box::new(crate::NullStage::default()), Services::default());
        assert_eq!(app.window_title(), crate::flavor::app_name());
        app.run("file.new", json!({})).unwrap();
        let clean = app.window_title();
        assert!(!clean.ends_with("— Edited"));
        app.code_draft().unwrap().buf = "unapplied".into();
        assert!(app.window_title().ends_with("— Edited"));

        assert!(DocumentManager::is_picture(Path::new("photo.PNG")));
        assert!(!DocumentManager::is_picture(Path::new("talk.lys")));
        assert!(DocumentManager::is_openable_drop(Path::new("talk.lys")));
        assert!(!DocumentManager::is_openable_drop(Path::new("readme.txt")));

        let (docs, s) = (&mut app.docs, &app.session);
        let uid = s.doc().unwrap().uid;
        let msg = docs.record_error(s, uid, EngineError::DiskConflict);
        assert!(msg.contains(&clean));
        assert!(docs.overwrite_target(s).is_some());
        docs.clear_save_state();
        assert!(docs.overwrite_target(s).is_none());
    }
}
