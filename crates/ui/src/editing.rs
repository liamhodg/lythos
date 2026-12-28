//! The browser owns the active inline draft. Each accepted typing burst creates one undo step.

use std::time::{Duration, Instant};

use lythos_engine::{EditContext, EngineError, Session, Target};
use lythos_model::Kind;

use crate::bridge::{SelState, StageCommand};
use crate::stage::StageInput;
use crate::{LythosApp, toast::Toast};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditingPhase {
    Active,
    Rejected { browser_only: bool },
    Ending { since: Instant },
}

#[derive(Clone, Debug)]
pub struct Editing {
    context: EditContext,
    pub(crate) id: u64,
    phase: EditingPhase,
    sequence: u64,
    pub slide: usize,
    pub block: usize,
    pub kind: Kind,
    pub html: String,
    pub dirty: bool,
    pub state: SelState,
    /// Last draft accepted by the engine.
    pub committed: String,
    pub last_input: Instant,
    next: Option<usize>,
}

impl Editing {
    pub(crate) fn version(&self) -> (u64, u64) {
        (self.id, self.sequence)
    }

    pub(crate) fn is_rejected(&self) -> bool {
        matches!(self.phase, EditingPhase::Rejected { .. })
    }

    pub(crate) fn is_browser_only(&self) -> bool {
        matches!(self.phase, EditingPhase::Rejected { browser_only: true })
    }

    pub(crate) fn is_ending(&self) -> bool {
        matches!(self.phase, EditingPhase::Ending { .. })
    }

    /// Advance the acknowledged text and revision together, only once the edit is accepted.
    fn commit(&mut self, session: &mut Session, live_uid: Option<u64>) -> lythos_engine::Result<()> {
        if self.is_browser_only() {
            Err(EngineError::Other("This block exceeds 256 KiB. Shorten it or copy the text in sections.".into()))
        } else if live_uid != Some(self.context.document) {
            Err(EngineError::Stale)
        } else {
            if self.kind == Kind::Html {
                session.execute_at(
                    self.context,
                    "block.html",
                    &serde_json::json!({"target": {"slide":self.slide,"block":self.block},"html":self.html}),
                )
            } else {
                session.execute_typed(
                    self.context,
                    lythos_engine::cmd::block::SetBlockText::at(self.slide, self.block, self.html.clone()),
                )
            }
        }?;
        self.context = session.doc()?.context();
        self.committed.clone_from(&self.html);
        self.dirty = false;
        if self.is_rejected() {
            self.phase = EditingPhase::Active;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct LastClick {
    at: Instant,
    x: f32,
    y: f32,
    count: u8,
}

#[derive(Clone, Copy)]
pub(crate) struct PressReplay {
    pub x: i32,
    pub y: i32,
    pub since: Instant,
}

#[derive(Default)]
pub struct EditController {
    pub active: Option<Editing>,
    next_id: u64,
    /// What a click that ended a text edit landed on: selected when the edit is over.
    pub(crate) after_edit: Option<Target>,
    pub(crate) edit_when_drawn: Option<(usize, usize, Option<(i32, i32)>)>,
    pub(crate) pending_clip: Option<String>,
    last_click: Option<LastClick>,
    press_prev: Option<(Instant, f32, f32)>,
    /// Replay the second press once the browser has focus so dragging extends the selection.
    pub(crate) press_replay: Option<PressReplay>,
    /// A press that began inside the edited block is still held, so moves and the release reach
    /// the page even when the pointer leaves the stage.
    pub(crate) edit_press: bool,
    pub(crate) ime_rect: Option<egui::Rect>,
}

impl EditController {
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn has_unsaved_draft(&self) -> bool {
        self.active.as_ref().is_some_and(|e| e.dirty)
    }

    pub fn is_editing_block(&self, slide: usize, block: Option<usize>) -> bool {
        self.active.as_ref().is_some_and(|e| e.slide == slide && Some(e.block) == block)
    }

    pub(crate) fn accepts_edit_id(&self, id: u64) -> bool {
        self.active.as_ref().is_some_and(|e| e.id == id)
    }

    pub(crate) fn on_sel_state(&mut self, state: SelState) {
        if let Some(e) = self.active.as_mut() {
            e.state = state;
        }
    }

    /// Track click counts (1, 2, 3) inside an edited block. Returns `(clicks, should_commit_burst)`.
    pub(crate) fn record_click(&mut self, x: f32, y: f32, pressed: bool, now: Instant) -> (u8, bool) {
        if !pressed {
            return (self.last_click.map_or(1, |c| c.count), false);
        }
        let count = match self.last_click {
            Some(c)
                if now.duration_since(c.at).as_millis() < 450
                    && (c.x - x).abs() < 6.0
                    && (c.y - y).abs() < 6.0 =>
            {
                c.count % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some(LastClick { at: now, x, y, count });
        (count, true)
    }

    pub(crate) fn detect_double_press(&mut self, x: f32, y: f32, now: Instant) -> bool {
        let prev = self.press_prev.replace((now, x, y));
        let double = prev.is_some_and(|(t, px, py)| {
            now.duration_since(t).as_millis() < 450 && (px - x).abs() < 6.0 && (py - y).abs() < 6.0
        });
        if double {
            self.press_prev = None;
        }
        double
    }

    pub(crate) fn seed_replay_click(&mut self, x: f32, y: f32, now: Instant) {
        self.last_click = Some(LastClick { at: now, x, y, count: 2 });
    }

    pub(crate) fn reset_for_deck(&mut self) {
        *self = Self { next_id: self.next_id, pending_clip: self.pending_clip.take(), ..Default::default() };
    }
}

impl LythosApp {
    /// Start an inline edit at the click, or at the end for keyboard navigation.
    pub fn begin_edit(&mut self, slide: usize, block: usize, point: Option<(i32, i32)>) {
        if self.renderer.live.is_none() || !self.command_enabled("block.text") {
            return;
        }
        if self.edit.is_active() {
            if !self.commit_burst() {
                return;
            }
            self.end_edit();
            self.finish_edit();
        }
        let Some(d) = self.session.active() else { return };
        let Some(b) = d.block(slide, block) else { return };
        let kind = b.kind();
        if kind == Kind::Tex {
            self.open_latex(slide, block);
            return;
        }
        if kind == Kind::Html && b.html.as_deref().and_then(lythos_engine::cmd::labels::convert).is_some() {
            if self.run("block.convert_labels", json!({"target":{"slide":slide, "block":block}})).is_some() {
                self.edit.edit_when_drawn = Some((slide, block, point));
            }
            return;
        }
        let Some((name, html)) = b.editable_text() else {
            self.toast = Some(Toast::info("Equations and pictures are not edited in place. Use the Format pane."));
            return;
        };
        let context = d.context();
        let html = html.to_owned();
        self.renderer.input(StageInput::Focus(true));
        self.edit.next_id += 1;
        self.renderer.send(&StageCommand::BeginEdit { id: self.edit.next_id, slide, block, kind: name, point });
        self.edit.active = Some(Editing {
            context,
            id: self.edit.next_id,
            phase: EditingPhase::Active,
            sequence: 0,
            slide,
            block,
            kind,
            committed: html.clone(),
            html,
            dirty: false,
            state: SelState { collapsed: true, ..Default::default() },
            last_input: Instant::now(),
            next: None,
        });
        if self.present.opts.hold_while_typing {
            self.auto_hold();
        }
        self.select([Target::Block { slide, block }]);
    }

    /// Advance the sequence even when the page has to keep an oversize draft locally.
    pub(crate) fn handle_text_input(
        &mut self,
        slide: usize,
        block: usize,
        sequence: Option<u64>,
        html: Option<String>,
    ) {
        let Some(e) = self.edit.active.as_mut().filter(|e| e.slide == slide && e.block == block) else { return };
        if let Some(seq) = sequence {
            if seq <= e.sequence {
                return;
            }
            e.sequence = seq;
        }
        let Some(html) = html else {
            e.phase = EditingPhase::Rejected { browser_only: true };
            e.dirty = true;
            self.commit_burst();
            return;
        };
        e.html = html;
        e.dirty = e.html != e.committed;
        e.last_input = Instant::now();
        if e.html.len() > lythos_engine::cmd::block::MAX_BLOCK_HTML {
            e.phase = EditingPhase::Rejected { browser_only: false };
            self.record_edit_error("This block exceeds 256 KiB. Shorten or copy the text before leaving.".into());
        } else if e.is_rejected() {
            e.phase = EditingPhase::Active;
        }
    }

    pub fn commit_burst(&mut self) -> bool {
        let Some(e) = self.edit.active.as_mut().filter(|e| e.dirty) else { return true };
        if let Err(err) = e.commit(&mut self.session, self.renderer.live_uid()) {
            e.phase = EditingPhase::Rejected { browser_only: e.is_browser_only() };
            self.record_edit_error(format!("Text is still unsaved. {err}"));
            return false;
        }
        true
    }

    pub(crate) fn record_edit_error(&mut self, message: String) {
        let repeated =
            self.edit.active.as_ref().is_some_and(Editing::is_rejected) && self.errors.last() == Some(&message);
        if !repeated {
            self.errors.push(message.clone());
        }
        self.toast = Some(Toast::error(message));
    }

    pub fn discard_rejected_draft(&mut self) {
        if self.edit.active.as_ref().is_some_and(Editing::is_rejected) {
            self.edit.active = None;
            self.edit.after_edit = None;
            self.edit.ime_rect = None;
            self.auto_release();
            self.reload_stage();
        }
    }

    /// The page sends its last text.input before acknowledging edit.end.
    pub fn end_edit(&mut self) {
        if self.renderer.live.is_none() {
            self.finish_edit();
            return;
        }
        if self.edit.active.as_ref().is_some_and(Editing::is_rejected) && !self.commit_burst() {
            return;
        }
        if let Some(e) = self.edit.active.as_mut()
            && !e.is_ending()
        {
            e.phase = EditingPhase::Ending { since: Instant::now() };
            self.renderer.send(&StageCommand::EndEdit { id: e.id });
        }
    }

    pub(crate) fn finish_edit(&mut self) {
        if !self.commit_burst() {
            return;
        }
        self.edit.ime_rect = None;
        self.auto_release();
        let Some(e) = self.edit.active.take() else { return };
        if let Some(next) = e.next {
            self.begin_edit(e.slide, next, None);
        } else if let Some(target) = self.edit.after_edit.take() {
            self.select([target]);
        }
    }

    pub(crate) fn edit_neighbour(&mut self, forward: bool) {
        let Some(edit) = self.edit.active.as_mut() else { return };
        let blocks = self
            .session
            .active()
            .and_then(|d| d.slide(edit.slide))
            .map_or(&[][..], |slide| slide.blocks.as_slice());
        let editable = |&i: &usize| blocks[i].editable_text().is_some();
        edit.next = if forward {
            (edit.block.saturating_add(1)..blocks.len()).find(editable)
        } else {
            (0..edit.block.min(blocks.len())).rev().find(editable)
        };
        self.end_edit();
    }

    pub(crate) fn tick_edit(&mut self, now: Instant) {
        let Some(e) = &self.edit.active else { return };
        match e.phase {
            EditingPhase::Active if e.dirty && now.duration_since(e.last_input) > Duration::from_secs(1) => {
                self.commit_burst();
            }
            EditingPhase::Ending { since } if now.duration_since(since) > Duration::from_millis(600) => {
                self.finish_edit()
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::NullStage;
    use serde_json::json;

    fn editing_title() -> LythosApp {
        let mut app = LythosApp::new(Box::new(NullStage::default()), Default::default());
        app.session.execute("file.new", &json!({})).unwrap();
        app.session.execute("insert.text", &json!({"slide": 0, "kind": "text"})).unwrap();
        app.sync_document();
        app.begin_edit(0, 0, None);
        assert!(app.edit.is_active());
        app
    }

    #[test]
    fn burst_commit_writes_once_and_ignores_stale_sequences() {
        let mut app = editing_title();
        let id = app.edit.active.as_ref().unwrap().id;
        assert!(app.edit.accepts_edit_id(id));
        assert!(!app.edit.accepts_edit_id(id + 1));

        app.handle_text_input(0, 0, Some(2), Some("Second".into()));
        app.handle_text_input(0, 0, Some(1), Some("Stale".into()));
        let last = app.edit.active.as_ref().unwrap().last_input;
        let before = app.session.doc().unwrap().revision();
        app.tick_edit(last + Duration::from_millis(500));
        assert!(app.edit.has_unsaved_draft());
        assert_eq!(app.session.doc().unwrap().revision(), before);
        app.tick_edit(last + Duration::from_millis(1200));
        app.tick_edit(last + Duration::from_secs(2));
        assert!(!app.edit.has_unsaved_draft());
        assert_eq!(app.session.doc().unwrap().revision(), before + 1);
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("Second"));
    }

    #[test]
    fn inserting_a_paragraph_commits_the_title_as_a_separate_undo_step() {
        let mut app = editing_title();
        app.handle_text_input(0, 0, Some(1), Some("New title".into()));
        app.run("insert.text", json!({"slide": 0, "kind": "text"})).unwrap();
        assert!(!app.edit.has_unsaved_draft());
        app.run_command("edit.undo");
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("New title"));
        app.run_command("edit.undo");
        assert_ne!(app.session.block(0, 0).unwrap().title.as_deref(), Some("New title"));
    }

    #[test]
    fn a_draft_advances_with_its_own_edits_but_rejects_intervening_changes() {
        let mut app = editing_title();
        for (seq, title) in [(1, "One"), (2, "Two")] {
            app.handle_text_input(0, 0, Some(seq), Some(title.into()));
            assert!(app.commit_burst());
            assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some(title));
        }
        app.session.execute("edit.undo", &json!({})).unwrap();
        app.handle_text_input(0, 0, Some(3), Some("Late".into()));
        assert!(!app.commit_burst());
        assert!(app.edit.has_unsaved_draft());
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("One"));
    }

    #[test]
    fn over_limit_draft_is_rejected_and_recovers_when_shortened() {
        let mut app = editing_title();
        let huge = "x".repeat(lythos_engine::cmd::block::MAX_BLOCK_HTML + 10);
        app.handle_text_input(0, 0, Some(1), Some(huge));
        assert!(!app.errors.is_empty());
        app.end_edit();
        assert!(app.edit.active.as_ref().unwrap().is_rejected());
        app.handle_text_input(0, 0, Some(2), Some("Short".into()));
        assert!(!app.edit.active.as_ref().unwrap().is_rejected());
        app.end_edit();
        assert!(app.edit.active.as_ref().unwrap().is_ending());
        app.handle_text_input(0, 0, Some(3), Some("Final".into()));
        app.tick_edit(Instant::now() + Duration::from_secs(1));
        assert!(!app.edit.is_active());
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("Final"));
    }

    #[test]
    fn neighbour_navigation_and_click_counting_work_independently() {
        let mut app = editing_title();
        let ctrl = &mut app.edit;
        let t0 = Instant::now();
        assert_eq!(ctrl.record_click(10.0, 20.0, true, t0), (1, true));
        assert_eq!(ctrl.record_click(11.0, 20.0, true, t0 + Duration::from_millis(100)), (2, true));
        assert_eq!(ctrl.record_click(11.0, 20.0, true, t0 + Duration::from_millis(200)), (3, true));
        assert_eq!(ctrl.record_click(11.0, 20.0, false, t0 + Duration::from_millis(220)), (3, false));
        assert_eq!(ctrl.record_click(11.0, 20.0, true, t0 + Duration::from_secs(1)), (1, true));

        assert!(!ctrl.detect_double_press(50.0, 50.0, t0));
        assert!(ctrl.detect_double_press(51.0, 51.0, t0 + Duration::from_millis(200)));

        app.edit_neighbour(true);
        assert!(app.edit.active.as_ref().unwrap().is_ending());
        app.finish_edit();
        let e = app.edit.active.as_ref().unwrap();
        assert_eq!((e.slide, e.block), (0, 1));
        app.edit_neighbour(false);
        app.finish_edit();
        app.edit_neighbour(false);
        app.finish_edit();
        assert!(!app.edit.is_active(), "Shift+Tab before the first editable block finishes editing");
    }
}
