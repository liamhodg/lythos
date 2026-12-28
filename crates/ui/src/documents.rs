//! Document lifecycle & persistence controller: owns async save orchestration, conflict tracking,
//! recovery offers, large-picture staging, and open/recent path resolution independently of
//! `LythosApp`. Hold no mutable document references while the picker or save worker runs.

use std::collections::VecDeque;
use std::path::Path;

use lythos_engine::{DocState, EditContext, EngineError, Session, save::SaveRequest};
use serde_json::json;

use crate::{Dialog, LythosApp, Services, toast::Toast};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenAction {
    InsertPicture,
    OpenDeck,
}

#[derive(Default)]
pub struct DocumentManager {
    /// Unapplied code edits in other open decks, by document ID.
    pub(crate) code_drafts: std::collections::HashMap<u64, crate::state::CodeDraft>,
    pub(crate) importing: Option<crate::import::Importing>,
    close_after_save: Option<EditContext>,
    pub save_error: Option<String>,
    pub(crate) deferred: Option<crate::commands::DeferredCommand>,
    conflict: Option<(EditContext, SaveRequest)>,
    pub(crate) close_when_idle: bool,
    pub recovery_offer: Vec<lythos_engine::recovery::Entry>,
    pub big_picture: Option<crate::picture::Large>,
    failures: VecDeque<(u64, EngineError)>,
    repaint: Option<egui::Context>,
}

impl DocumentManager {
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

    pub(crate) fn poll(&mut self, session: &mut Session) -> Option<EditContext> {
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

    pub(crate) fn record_error(&mut self, session: &Session, uid: u64, error: EngineError) -> String {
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

    pub(crate) fn next_failure(&mut self) -> Option<(u64, EngineError)> {
        if self.save_error.is_none() { self.failures.pop_front() } else { None }
    }

    pub(crate) fn is_conflict_for(&self, session: &Session) -> bool {
        self.conflict
            .as_ref()
            .is_some_and(|(expected, _)| session.active().is_some_and(|d| d.context() == *expected))
    }

    pub(crate) fn enable_recovery(&mut self, session: &mut Session) {
        session.recovery = lythos_engine::recovery::Recovery::with_default_dir();
        if let Some(dir) = session.recovery.dir.clone() {
            self.recovery_offer = lythos_engine::recovery::list(&dir);
        }
    }

    pub(crate) fn discard_first_recovery(&mut self) {
        if let Some(entry) = self.recovery_offer.first().cloned() {
            lythos_engine::recovery::discard(&entry);
            self.recovery_offer.remove(0);
        }
    }

    pub fn window_title(session: &Session, has_unsaved_draft: bool) -> String {
        match session.active() {
            Some(d) if d.is_dirty() || has_unsaved_draft => format!("{} — Edited", d.title()),
            Some(d) => d.title(),
            None => crate::flavor::app_name().to_owned(),
        }
    }

    pub(crate) fn classify_open_path(path: &Path, has_active_doc: bool) -> OpenAction {
        if has_active_doc
            && path.to_string_lossy().rsplit_once('.').is_some_and(|(_, ext)| crate::picture::is_extension(ext))
        {
            OpenAction::InsertPicture
        } else {
            OpenAction::OpenDeck
        }
    }

    pub(crate) fn is_openable_drop(path: &Path) -> bool {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        path.is_dir() || [".lys", ".zip", ".html", ".htm"].iter().any(|e| lower.ends_with(e))
    }

    pub(crate) fn reset_for_deck(&mut self) {
        self.deferred = None;
        self.big_picture = None;
    }
}

impl LythosApp {
    fn save_request(&mut self, as_new: bool) -> Option<SaveRequest> {
        let doc = self.session.active()?;
        match DocumentManager::destination(doc, &mut self.services, as_new) {
            Ok(request) => request,
            Err(error) => {
                self.report_save_error(doc.uid, error);
                None
            }
        }
    }

    /// True means the job was accepted, not that disk publication succeeded.
    pub fn request_save(&mut self, as_new: bool) -> bool {
        if !self.prepare_command(crate::commands::Intent::Save) {
            return false;
        }
        let Some(doc) = self.session.active() else { return false };
        let uid = doc.uid;
        if self.session.saving(uid) {
            self.toast = Some(Toast::info("Save in progress. Wait for it to finish before saving more edits."));
            return false;
        }
        let Some(request) = self.save_request(as_new) else { return false };
        self.schedule_save(uid, request)
    }

    /// Confirm exactly the destination and document displayed by the dialog.
    pub(crate) fn confirm_overwrite(&mut self) {
        let Some((expected, request)) = self.docs.conflict.take() else { return };
        if self.prepare_command(crate::commands::Intent::Save)
            && self.session.active().is_some_and(|d| d.context() == expected)
        {
            self.schedule_save(expected.document, request);
        }
    }

    fn schedule_save(&mut self, uid: u64, request: SaveRequest) -> bool {
        self.stash_thumbs();
        self.docs.clear_save_state();
        let repaint = self.docs.repaint.clone();
        if let Err(error) = self.session.start_save_with_notify(request, move || {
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
            && self.session.active().is_some_and(|doc| doc.context() == saved && !doc.is_dirty())
            && !self.has_unsaved_draft()
            && self.dialog.is_none()
        {
            self.run_command("file.close");
        }
        if let Some((uid, error)) = self.docs.next_failure() {
            self.report_save_error(uid, error);
        }
        if !self.session.saves_pending()
            && std::mem::take(&mut self.docs.close_when_idle)
            && self.docs.save_error.is_none()
            && self.commit_drafts()
        {
            if self.has_unsaved_documents() {
                self.dialog = Some(Dialog::Quit);
            } else {
                // Go through the normal close handler again in case new input arrives.
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Closing one tab and quitting the application have different ownership.
    /// Bind a tab prompt and its eventual save completion to the same revision.
    pub(crate) fn ready_to_close(&mut self) -> bool {
        let Some(doc) = self.session.active() else { return true };
        if self.dialog.is_some() {
            return false;
        }
        if self.session.saving(doc.uid) {
            self.toast = Some(Toast::info("Wait for this save to finish before closing."));
            return false;
        }
        if doc.is_dirty() || self.has_unsaved_draft() {
            self.dialog = Some(Dialog::Close(doc.context()));
            return false;
        }
        true
    }

    fn unapplied_code(&self, dialog: Dialog) -> bool {
        self.ui.code.is_dirty()
            || (dialog == Dialog::Quit
                && self
                    .docs
                    .code_drafts
                    .iter()
                    .any(|(&uid, draft)| self.session.document(uid).is_some() && draft.is_dirty()))
    }

    pub(crate) fn has_unsaved_documents(&self) -> bool {
        self.session.documents().iter().any(DocState::is_dirty) || self.unapplied_code(Dialog::Quit)
    }

    pub(crate) fn unsaved_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog else { return };
        let message = match dialog {
            Dialog::Close(expected) => {
                let Some(doc) = self.session.active().filter(|d| d.context() == expected) else {
                    self.dialog = None;
                    return;
                };
                format!("Save changes to “{}” before closing?", doc.title())
            }
            Dialog::Quit => "Save changes to all edited decks before quitting?".to_owned(),
        };
        let code = self.unapplied_code(dialog);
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
        self.dialog = None;
        if (!save && !discard) || !self.commit_drafts() {
            return;
        }
        match dialog {
            Dialog::Close(expected) => {
                if self.session.active().is_none_or(|d| d.context() != expected) {
                    return;
                }
                if save {
                    if self.request_save(false) {
                        self.docs.close_after_save = Some(expected);
                    }
                } else if let Err(error) =
                    self.session.execute_at(expected, "file.close", &json!({"discard":true}))
                {
                    self.record_edit_error(error.to_string());
                }
            }
            Dialog::Quit if save => self.save_before_quit(),
            Dialog::Quit => {
                self.session.discard_recovery();
                self.quit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn save_before_quit(&mut self) {
        if !self.commit_drafts() {
            return;
        }
        let original = self.session.active_index();
        self.dialog = None;
        self.docs.close_when_idle = true;
        for i in 0..self.session.documents().len() {
            let d = &self.session.documents()[i];
            if !d.is_dirty() || self.session.saving(d.uid) {
                continue;
            }
            self.session.set_active(i);
            if !self.request_save(false) {
                self.docs.close_when_idle = false;
                break;
            }
        }
        if let Some(i) = original {
            self.session.set_active(i);
        }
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
        DocumentManager::window_title(&self.session, self.has_unsaved_draft())
    }

    pub fn open_path(&mut self, p: &Path) {
        match DocumentManager::classify_open_path(p, self.session.active().is_some()) {
            OpenAction::InsertPicture => self.insert_picture_path(p),
            OpenAction::OpenDeck => {
                self.run("file.open", json!({ "path": p }));
            }
        }
    }

    pub fn open_recent(&mut self, path: &str) -> bool {
        if let Some(d) = self.session.documents().iter().position(|d| d.path.as_deref() == Some(path)) {
            if !self.prepare_command(crate::commands::Intent::Switch) {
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
    use std::path::PathBuf;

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
        let mut s = Session::new();
        assert_eq!(DocumentManager::window_title(&s, false), crate::flavor::app_name());
        s.execute("file.new", &json!({})).unwrap();
        let clean = DocumentManager::window_title(&s, false);
        assert!(!clean.ends_with("— Edited"));
        assert!(DocumentManager::window_title(&s, true).ends_with("— Edited"));

        assert_eq!(DocumentManager::classify_open_path(Path::new("photo.PNG"), true), OpenAction::InsertPicture);
        assert_eq!(DocumentManager::classify_open_path(Path::new("photo.PNG"), false), OpenAction::OpenDeck);
        assert_eq!(DocumentManager::classify_open_path(Path::new("talk.lys"), true), OpenAction::OpenDeck);
        assert!(DocumentManager::is_openable_drop(Path::new("talk.lys")));
        assert!(!DocumentManager::is_openable_drop(Path::new("readme.txt")));

        let mut docs = DocumentManager::default();
        let uid = s.doc().unwrap().uid;
        let msg = docs.record_error(&s, uid, EngineError::DiskConflict);
        assert!(msg.contains(&clean));
        assert!(docs.is_conflict_for(&s));
        docs.clear_save_state();
        assert!(!docs.is_conflict_for(&s));
        let _ = PathBuf::new();
    }
}
