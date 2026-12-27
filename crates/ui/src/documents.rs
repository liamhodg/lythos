//! Save destinations, pending completions and the window close decision.
//! The engine owns the frozen archives and workers. This controller holds no
//! mutable document references while the native picker or worker runs.
use crate::{Dialog, LythosApp, Services, toast::Toast};
use lythos_engine::{DocState, EngineError, Session, save::SaveRequest};

#[derive(Default)]
pub(crate) struct DocumentSaves {
    pub(crate) deferred: Option<(bool, u8)>,
    pub(crate) conflict: Option<u64>,
    pub(crate) close_when_idle: bool,
    failures: std::collections::VecDeque<(u64, EngineError)>,
    repaint: Option<egui::Context>,
}

impl DocumentSaves {
    fn destination(doc: &DocState, services: &mut Services, as_new: bool) -> lythos_engine::Result<Option<SaveRequest>> {
        if !as_new && doc.path.is_some() && !doc.imported {
            return Ok(Some(SaveRequest::default()));
        }
        let suggested = format!("{}.lys", doc.title().trim_end_matches(" (imported)"));
        let Some(path) = services.pick_save.as_mut().and_then(|pick| pick(&suggested)) else { return Ok(None) };
        let mut path =
            path.into_os_string().into_string().map_err(|_| EngineError::Other("Choose a filename that can be represented as UTF-8.".into()))?;
        if !path.to_ascii_lowercase().ends_with(".lys") {
            path.push_str(".lys");
        }
        Ok(Some(SaveRequest::save_as(path)))
    }

    fn poll(&mut self, session: &mut Session, bars: &mut crate::bars::BarState) {
        for completion in session.poll_saves() {
            let uid = completion.context.document.get();
            match completion.result {
                Ok(_) => {
                    if let Some(doc) = session.document(uid) {
                        bars.written(doc);
                    }
                }
                Err(error) => {
                    self.close_when_idle = false;
                    // Never turn a conflict at a Save As destination into an
                    // invitation to overwrite the document's original file.
                    let same = session
                        .document(uid)
                        .and_then(|d| d.path.as_deref())
                        .is_some_and(|path| std::path::Path::new(&lythos_engine::io::canonical(path)) == completion.destination);
                    let error = if matches!(error, EngineError::DiskConflict) && !same {
                        EngineError::Other(format!("{} changed during Save As. Choose the destination again.", completion.destination.display()))
                    } else {
                        error
                    };
                    self.failures.push_back((uid, error));
                }
            }
        }
    }
}

impl LythosApp {
    fn save_request(&mut self, as_new: bool) -> Option<SaveRequest> {
        let doc = self.session.active()?;
        match DocumentSaves::destination(doc, &mut self.services, as_new) {
            Ok(request) => request,
            Err(error) => {
                self.report_save_error(doc.uid, error);
                None
            }
        }
    }

    /// Blocking compatibility entry point for the scripted harness. Interactive
    /// Save commands use [Self::request_save] and collect the receipt in logic.
    pub fn save(&mut self, as_new: bool) -> bool {
        let Some(request) = self.save_request(as_new) else { return false };
        let result = match request.path {
            Some(path) => self.run("file.save_as", serde_json::json!({"path":path})),
            None => self.run("file.save", serde_json::json!({})),
        };
        if result.is_some() {
            self.bars_saved();
        }
        result.is_some()
    }

    /// True means the job was accepted, not that disk publication succeeded.
    pub fn request_save(&mut self, as_new: bool) -> bool {
        self.schedule_save(as_new, false)
    }

    pub(crate) fn schedule_save(&mut self, as_new: bool, overwrite: bool) -> bool {
        if self.edits_locked() {
            self.toast = Some(Toast::info("Leave fullscreen before saving."));
            return false;
        }
        if !self.commit_drafts() {
            self.save_error = self.errors.last().cloned();
            self.saves.conflict = None;
            return false;
        }
        let Some(doc) = self.session.active() else { return false };
        let uid = doc.uid;
        if self.session.saving(uid) {
            self.toast = Some(Toast::info("Save in progress. Wait for it to finish before saving more edits."));
            return false;
        }
        let Some(mut request) = self.save_request(as_new) else { return false };
        request.overwrite = overwrite;
        self.stash_thumbs();
        self.saves.conflict = None;
        let repaint = self.saves.repaint.clone();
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

    fn report_save_error(&mut self, uid: u64, error: EngineError) {
        self.saves.conflict = matches!(error, EngineError::DiskConflict).then_some(uid);
        let message = match self.session.document(uid) {
            Some(doc) => format!("{} — {error}", doc.title()),
            None => error.to_string(),
        };
        self.errors.push(message.clone());
        self.save_error = Some(message);
    }

    pub(crate) fn pump_saves(&mut self, ctx: &egui::Context) {
        self.saves.repaint.get_or_insert_with(|| ctx.clone());
        self.saves.poll(&mut self.session, &mut self.bars);
        if self.save_error.is_none()
            && let Some((uid, error)) = self.saves.failures.pop_front()
        {
            self.report_save_error(uid, error);
        }
        if !self.session.saves_pending() && std::mem::take(&mut self.saves.close_when_idle) && self.save_error.is_none() && self.commit_drafts() {
            if self.session.documents().iter().any(DocState::is_dirty) {
                self.dialog = Some(Dialog::Quit);
            } else {
                // Go through the normal close handler again in case new input arrives.
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub(crate) fn save_before_quit(&mut self) {
        if !self.commit_drafts() {
            return;
        }
        let original = self.session.active_index();
        self.dialog = None;
        self.saves.close_when_idle = true;
        for i in 0..self.session.documents().len() {
            let d = &self.session.documents()[i];
            if !d.is_dirty() || self.session.saving(d.uid) {
                continue;
            }
            self.session.set_active(i);
            if !self.request_save(false) {
                self.saves.close_when_idle = false;
                break;
            }
        }
        if let Some(i) = original {
            self.session.set_active(i);
        }
    }
}
