//! Multi-document editing session, command dispatch, and transactions.

use serde_json::Value;

use crate::cmd::{self, CommandInfo, CommandSpec, command_specs, find_command};
use crate::doc::{DocState, next_uid};
use crate::guard;
use crate::history::{EditKind, HistoryEntry, ShotState};
use crate::recent;
use crate::recovery;
use crate::save;
use crate::thumbs;
use crate::types::{BlockClip, EditContext, EngineError, LabelInfo, Rects, Request, Result, ShotInfo, SlideClip};

#[derive(Default)]
pub struct Session {
    pub recovery: recovery::Recovery,
    pub recent: recent::Recent,
    pub clipboard: Option<BlockClip>,
    pub slide_clipboard: Option<SlideClip>,
    /// Shot thumbnails the interface has rendered, per document; a save stores them in the deck
    /// (`.lythos/`) so the next open shows them at once.
    pub thumbs: std::collections::HashMap<u64, thumbs::ThumbCache>,
    pub(crate) saves: Vec<save::Pending>,
    docs: Vec<DocState>,
    active: Option<usize>,
    check_text: bool,
    requests: Vec<Request>,
    untitled: usize,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn recovery_tick(&mut self, now: std::time::Instant) -> usize {
        self.recovery.tick(&mut self.docs, now)
    }

    /// Start or collect a background recovery write. True while a worker is active.
    pub fn pump_recovery(&mut self, now: std::time::Instant) -> bool {
        self.recovery.pump(&mut self.docs, now)
    }

    /// Explicitly discarding edits on quit also discards this session's AutoRecover copies.
    pub fn discard_recovery(&mut self) {
        for doc in &self.docs {
            self.recovery.forget(doc.uid);
        }
    }

    pub fn documents(&self) -> &[DocState] {
        &self.docs
    }

    /// Flush pending serialization before reading a consistent archive. Live
    /// documents stay borrowed immutably by renderers, exporters and the sidebar.
    ///
    /// ```compile_fail
    /// let mut session = lythos_engine::Session::new();
    /// session.synced_doc().unwrap().archive.remove("index.html");
    /// ```
    pub fn synced_doc(&mut self) -> Result<&DocState> {
        let d = self.doc_mut()?;
        d.sync_models()?;
        Ok(d)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&DocState> {
        self.active.and_then(|i| self.docs.get(i))
    }

    pub fn block(&self, slide: usize, block: usize) -> Option<&lythos_model::Block> {
        self.active()?.block(slide, block)
    }

    pub(crate) fn active_mut(&mut self) -> Option<&mut DocState> {
        self.active.and_then(|i| self.docs.get_mut(i))
    }

    pub fn doc(&self) -> Result<&DocState> {
        self.active().ok_or(EngineError::NoDocument)
    }

    pub(crate) fn doc_mut(&mut self) -> Result<&mut DocState> {
        self.active_mut().ok_or(EngineError::NoDocument)
    }

    pub fn set_active(&mut self, i: usize) {
        if i < self.docs.len() {
            self.active = Some(i);
        }
    }

    pub fn add_document(&mut self, mut d: DocState) -> usize {
        // Cloned fixtures and duplicating a tab must never alias another tab's
        // renderer, recovery owner or outstanding save.
        while self.document(d.uid).is_some() {
            d.uid = next_uid();
        }
        self.docs.push(d);
        let i = self.docs.len() - 1;
        self.active = Some(i);
        i
    }

    /// Close a saved tab. Unsaved work and its recovery copy stay together.
    pub fn close_document(&mut self, i: usize) -> Result<()> {
        if self.docs.get(i).is_some_and(DocState::is_dirty) {
            return Err(EngineError::Other("Save changes before closing, or explicitly discard them.".into()));
        }
        self.discard_document(i)
    }

    /// Close a tab after its owner has explicitly accepted losing unsaved changes.
    pub fn discard_document(&mut self, i: usize) -> Result<()> {
        let doc = self.docs.get(i).ok_or(EngineError::Stale)?;
        if self.saving(doc.uid) {
            return Err(EngineError::SaveBusy);
        }
        let uid = self.docs.remove(i).uid;
        self.recovery.forget(uid);
        self.thumbs.remove(&uid);
        self.active = self.active.and_then(|active| {
            let index = if active > i { active - 1 } else { active };
            self.docs.len().checked_sub(1).map(|last| index.min(last))
        });
        Ok(())
    }

    pub fn document(&self, uid: u64) -> Option<&DocState> {
        self.docs.iter().find(|d| d.uid == uid)
    }

    pub(crate) fn document_mut(&mut self, uid: u64) -> Option<&mut DocState> {
        self.docs.iter_mut().find(|doc| doc.uid == uid)
    }

    pub fn push_request(&mut self, request: Request) {
        self.requests.push(request);
    }

    pub fn pending_requests(&self) -> &[Request] {
        &self.requests
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// Returns false for a closed document or a listing from a superseded reload.
    pub fn stage_ready(&mut self, uid: u64, shots: Vec<ShotInfo>, level: u8, groups: Vec<String>) -> bool {
        let Some(doc) = self.document_mut(uid) else { return false };
        // Only a source change clears a known mapping. A conflicting card count
        // can still disable editing, and a corrected listing can restore it.
        if !doc.live.shots.is_empty()
            && !doc.live.matches_listing(&shots)
            && (!doc.live.ready || (doc.level_note.is_none() && doc.card_mismatch(&shots).is_none()))
        {
            return false;
        }
        doc.live.ready = true;
        doc.live.listed += 1;
        doc.live.shots = shots;
        doc.live.level = level;
        doc.live.groups = groups;
        doc.apply_card_check();
        doc.live.cur = doc.live.cur.min(doc.live.shots.len().saturating_sub(1));
        doc.selection.shot = doc.live.cur;
        true
    }

    pub fn stage_labels(&mut self, uid: u64, labels: Vec<LabelInfo>) {
        if let Some(doc) = self.document_mut(uid) {
            doc.live.labels = labels;
        }
    }

    pub fn stage_strings(&mut self, uid: u64, strings: Vec<String>) {
        if let Some(doc) = self.document_mut(uid) {
            doc.live.strings = strings;
        }
    }

    pub fn stage_nav(&mut self, uid: u64, shot: usize) {
        if let Some(doc) = self.document_mut(uid) {
            doc.live.cur = shot;
            doc.selection.shot = shot;
        }
    }

    pub fn stage_time(&mut self, uid: u64, shot: usize, time: f64, phase: u8, travelling: bool) {
        if let Some(doc) = self.document_mut(uid) {
            doc.live.cur = shot;
            doc.live.t = time;
            doc.live.phase = phase;
            doc.live.travelling = travelling;
        }
    }

    pub fn stage_rects(&mut self, uid: u64, rects: Rects) {
        if let Some(doc) = self.document_mut(uid) {
            doc.live.rects = rects;
        }
    }

    pub fn stage_error(&mut self, uid: u64, message: String) {
        let Some(doc) = self.document_mut(uid) else { return };
        doc.live.errors.push(message);
        let count = doc.live.errors.len();
        if count > 50 {
            doc.live.errors.drain(..count - 50);
        }
    }

    pub fn next_untitled(&mut self) -> String {
        self.untitled += 1;
        format!("Deck {}", self.untitled)
    }

    /// Run a command by id. The deck is never left half-changed: a failed
    /// mutating command restores what it started from.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        self.enabled_command(id)?.run_json(self, params)
    }

    pub(crate) fn enabled_command(&self, id: &str) -> Result<&'static CommandSpec> {
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_owned()))?;
        spec.check_enabled(self).map_err(|why| EngineError::Disabled(id.to_owned(), why))?;
        Ok(spec)
    }

    /// Check the sidebar’s text restrictions inside the transaction so rejection preserves undo and redo.
    pub fn execute_checked_text(&mut self, id: &str, params: &Value) -> Result<Value> {
        let previous = std::mem::replace(&mut self.check_text, true);
        let result = self.execute(id, params);
        self.check_text = previous;
        result
    }

    pub(crate) fn require_context(&self, expected: EditContext) -> Result<()> {
        if self.doc()?.context() != expected {
            return Err(EngineError::Stale);
        }
        Ok(())
    }

    pub fn execute_at(&mut self, expected: EditContext, id: &str, params: &Value) -> Result<Value> {
        self.require_context(expected)?;
        self.execute(id, params)
    }

    pub fn commands(&self) -> Vec<CommandInfo> {
        command_specs().iter().map(|c| c.info(self)).collect()
    }

    pub(crate) fn edit<T>(&mut self, label: &str, apply: impl FnOnce(&mut DocState) -> Result<T>) -> Result<T> {
        self.edit_step(label, EditKind::Ordinary, apply)
    }

    /// Update the archive and its live shot indices together. A second command
    /// may arrive before the host has even started reloading the page.
    pub(crate) fn edit_shots<T>(
        &mut self,
        label: &str,
        apply: impl FnOnce(&mut DocState) -> Result<T>,
    ) -> Result<T> {
        let before_revision = self.doc()?.revision();
        self.doc()?.check_shot_mapping()?;
        let result = self.edit_step(label, EditKind::Structure, |doc| {
            crate::cmd::scene::ensure_scene(doc)?;
            let result = apply(doc)?;
            // Persist the order once, from the same list used by the next edit.
            doc.stage_mut()?.order = Some(doc.live.shots.iter().map(|shot| shot.key.clone()).collect());
            doc.check_shot_mapping()?;
            Ok(result)
        })?;
        let doc = self.doc_mut()?;
        if doc.revision() != before_revision {
            let shot = doc.live.cur;
            doc.selection.shot = shot;
            doc.selection.targets.clear();
            self.push_request(Request::Reload);
            self.push_request(Request::Goto { shot, travel: false });
        }
        Ok(result)
    }

    pub(crate) fn edit_cards<R: IntoIterator<Item = Request>>(
        &mut self,
        label: &str,
        needs_runtime: bool,
        change: impl FnOnce(&mut DocState) -> Result<R>,
    ) -> Result<()> {
        let (requests, reload) = self.edit(label, |doc| {
            let installed = needs_runtime && doc.ensure_runtime()?;
            let requests = change(doc)?;
            doc.touch_text();
            let stylesheet_changed = cmd::equation::sync_katex(doc)?;
            Ok((requests, installed || stylesheet_changed))
        })?;
        if reload {
            self.push_request(Request::Reload);
        } else {
            self.requests.extend(requests);
        }
        Ok(())
    }

    pub(crate) fn edit_step<T>(
        &mut self,
        label: &str,
        kind: EditKind,
        apply: impl FnOnce(&mut DocState) -> Result<T>,
    ) -> Result<T> {
        let check_text = self.check_text;
        let doc = self.doc_mut()?;
        if !matches!(kind, EditKind::Archive) {
            doc.check_editable().map_err(EngineError::Other)?;
        }
        doc.sync_models()?;
        let before_text = check_text.then(|| doc.text.clone().unwrap_or_default());
        let before = doc.snapshot();
        let before_cards = doc.text.as_ref().map(|t| t.slides.len());
        let selection = doc.selection.clone();
        let mut shots = matches!(kind, EditKind::Structure).then(|| ShotState::capture(&doc.live));

        // Serialization and archive limits are part of this edit. Reject before
        // publishing a revision, trimming history or emitting renderer requests.
        let candidate = apply(doc).and_then(|value| {
            if let (Some(previous), Some(updated)) = (&before_text, &doc.text) {
                let problems = guard::deck_problems(previous, updated);
                if !problems.is_empty() {
                    return Err(EngineError::Refused(problems));
                }
            }
            doc.sync_models()?;
            Ok(value)
        });

        match candidate {
            Ok(value) => {
                if doc.archive.same_contents(&before.archive) {
                    // Preserve original shared buffers, mtimes and origins without creating a
                    // phantom undo step or wiping redo history.
                    doc.archive = before.archive;
                    if let Some(previous) = &mut shots {
                        previous.swap(&mut doc.live);
                    }
                    return Ok(value);
                }
                if matches!(kind, EditKind::Archive) && doc.listing_source_changed(&before.archive, before_cards) {
                    shots = Some(ShotState::take(&mut doc.live));
                    doc.apply_card_check();
                }
                if shots.is_some() {
                    doc.live.expect_reload();
                }
                let step = HistoryEntry { label: label.to_owned(), snapshot: before, selection, shots, cost: 0 };
                doc.history.commit(step, &doc.archive, kind);
                doc.revision += 1;
                Ok(value)
            }
            Err(err) => {
                doc.archive = before.archive;
                doc.selection = selection;
                if let Some(previous) = &mut shots {
                    previous.swap(&mut doc.live);
                }
                doc.reparse();
                Err(err)
            }
        }
    }

    pub fn undo(&mut self) -> Result<String> {
        self.move_history(false)
    }

    pub fn redo(&mut self) -> Result<String> {
        self.move_history(true)
    }

    fn move_history(&mut self, redo: bool) -> Result<String> {
        let doc = self.doc_mut()?;
        doc.sync_models()?;
        let mut step = doc.history.take(redo)?;
        let label = step.label.clone();
        let requests = doc.swap_history(&mut step);
        doc.history.moved(step, redo);
        self.requests.extend(requests);
        Ok(label)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod transactions {
    use super::*;

    #[test]
    fn a_failed_mutation_restores_both_models_and_selection_without_clearing_redo() {
        let mut s = Session::new();
        s.execute("file.new", &serde_json::json!({})).unwrap();
        s.execute("block.text", &serde_json::json!({"slide":0,"block":0,"html":"edited"})).unwrap();
        s.undo().unwrap();
        let before = s.doc().unwrap().clone();
        let result: Result<()> = s.edit("fail", |d| {
            d.text_mut()?.slides.clear();
            d.touch_text();
            d.selection.shot = 5;
            Err(EngineError::Other("injected failure".into()))
        });
        assert!(result.is_err());
        let after = s.doc().unwrap();
        assert_eq!(before.selection.shot, after.selection.shot);
        assert_eq!(before.text, after.text);
        assert_eq!(before.context(), after.context());
        assert_eq!(before.history.undo.len(), after.history.undo.len());
        s.redo().unwrap();
    }
}
