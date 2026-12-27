//! The application: owns the engine session and the stage, runs commands, and draws the window.

use std::sync::Arc;

use egui_wgpu::RenderState;
use lythos_engine::{Request, Session};
use serde_json::{Value, json};

use crate::bridge::{self, Hit, PageMsg, SelState};
use crate::services::Services;
use crate::stage::{KeyMods, PageId, PageRole, StageHost, StageInput, StageKey, StageSize};
use crate::state::UiState;
use crate::texture::StageTexture;
use crate::thumbs::Thumbs;
use crate::toast::Toast;
use lythos_model::Kind;

/// A modal question over the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// Close with unsaved decks.
    Quit,
}

/// A text block being edited in place. The page holds the live text;
/// the engine gets it once, as one undo step, when the edit ends.
#[derive(Clone, Debug)]
pub struct Editing {
    target: lythos_engine::BlockId,
    id: u64,
    pub(crate) rejected: bool,
    pub(crate) browser_only: bool,
    sequence: u64,
    pub slide: usize,
    pub block: usize,
    pub kind: Kind,
    /// The newest content the page reported.
    pub html: String,
    pub dirty: bool,
    pub state: SelState,
    /// The content already given to the engine; a burst is what was typed since.
    pub committed: String,
    pub last_input: std::time::Instant,
    /// After this edit ends, begin editing another block of the same card (Tab).
    next: Option<usize>,
    /// Set once `edit.end` is sent: the edit is finished when the page confirms, or after a wait.
    ending: Option<std::time::Instant>,
}

impl Editing {
    /// Advance the acknowledged text and revision together, only once the edit is accepted.
    fn commit(&mut self, session: &mut Session, live_uid: Option<u64>) -> lythos_engine::Result<()> {
        if self.browser_only {
            Err(lythos_engine::EngineError::Other("This block exceeds 256 KiB. Shorten it or copy the text in sections.".into()))
        } else if live_uid != Some(self.target.context().document.get()) {
            Err(lythos_engine::EngineError::Stale)
        } else if self.kind == Kind::Html {
            session.execute_at(self.target.context(), "block.html", &json!({"slide":self.slide, "block":self.block, "html":self.html}))
        } else {
            let op = lythos_engine::cmd::block::SetBlockText::for_block(self.target, self.html.clone());
            session.execute_typed(self.target.context(), lythos_engine::Command::SetBlockText(op))
        }?;
        let (slide, block) = self.target.position();
        if let Some(d) = session.active()
            && let Some(target) = d.slide_id(slide).and_then(|sl| d.block_id(sl, block))
        {
            self.target = target;
        }
        self.committed.clone_from(&self.html);
        self.dirty = false;
        self.rejected = false;
        Ok(())
    }
}

/// Where a click on the stage landed and when, to tell single, double and triple clicks apart.
#[derive(Clone, Copy)]
struct LastClick {
    at: std::time::Instant,
    x: f32,
    y: f32,
    count: u8,
}

/// See [`LythosApp::press_replay`].
#[derive(Clone, Copy)]
struct PressReplay {
    x: i32,
    y: i32,
    since: std::time::Instant,
}

pub struct LythosApp {
    pub session: Session,
    pub ui: UiState,
    /// Unapplied code edits in other open decks, by document ID.
    pub(crate) code_drafts: std::collections::HashMap<u64, crate::state::CodeDraft>,
    pub services: Services,
    pub toast: Option<Toast>,
    pub dialog: Option<Dialog>,
    pub quit_confirmed: bool,
    pub(crate) framework_host: Arc<craft_host::Host>,
    pub(crate) stage: Box<dyn StageHost>,
    /// The Live page of the active deck: the document's uid it was opened for, and the page.
    pub(crate) live: Option<(u64, PageId)>,
    /// A slide deck whose pages are being drawn, to be imported.
    pub(crate) importing: Option<crate::import::Importing>,
    pub(crate) tex: Option<StageTexture>,
    pub(crate) pointer: Option<(i32, i32)>,
    pub thumbs: Thumbs,
    seed_thumbs: Option<(u64, usize)>,
    /// Why the last save failed, shown until it is dismissed.
    pub save_error: Option<String>,
    save_conflict: Option<u64>,
    crashes: Vec<std::time::Instant>,
    /// Three crashes in a minute: no more automatic recovery.
    pub crash_stopped: bool,
    /// The page says WebGL is not available.
    pub no_webgl: bool,
    /// Command search: the text typed so far while it is open.
    pub palette: Option<String>,
    page_fps: u32,
    window_focused: bool,
    fast_until: Option<std::time::Instant>,
    /// Messages from the page that were unknown, malformed or too large, and so ignored.
    pub dropped_messages: u64,
    /// The font families the live page has declared.
    pub page_fonts: Vec<String>,
    /// A large picture waiting for the user's choice.
    pub big_picture: Option<crate::picture::Large>,
    /// Where the page was when it crashed: the shot and its time, restored when it is ready.
    restore_to: Option<(usize, f64)>,
    /// When the live page was last told to reload, until it says it is ready again.
    reloading_since: Option<std::time::Instant>,
    /// Moves asked of the stage while it was reloading, which the page would have dropped; they
    /// go in once it is ready.
    queued_moves: Vec<Request>,
    /// A save waiting for the focused field to commit: (as new file, frames to wait).
    pending_save: Option<(bool, u8)>,
    /// What a click that ended a text edit landed on: selected when the edit is over.
    after_edit: Option<lythos_engine::Target>,
    pub editing: Option<Editing>,
    edit_id: u64,
    /// An edit to begin when the page has redrawn its block.
    edit_when_drawn: Option<(usize, usize, Option<(i32, i32)>)>,
    /// Text the page was asked to copy; handed to the system clipboard on the next frame.
    pending_clip: Option<String>,
    last_click: Option<LastClick>,
    /// The last primary press outside an edit (time, stage x, y), to catch a double press.
    press_prev: Option<(std::time::Instant, f32, f32)>,
    /// A double press that began an edit: the press is handed to the page once the edit is
    /// ready there, so a drag that follows it selects text as it would in any editor.
    press_replay: Option<PressReplay>,
    /// A press that began inside the edited block is still held, so moves and the release reach
    /// the page even when the pointer leaves the stage.
    edit_press: bool,
    /// The input-method rectangle last sent to the window, so it is sent only when it moves.
    ime_rect: Option<egui::Rect>,
    /// What is under the pointer on the stage, from the rectangles the page reports.
    pub(crate) hover: Option<Hit>,
    pub(crate) drag: Option<crate::drag::Drag>,
    /// Commands that were refused or failed, newest last; the control channel and tests read it.
    pub errors: Vec<String>,
    fonts_installed: bool,
    /// Equations: the LaTeX panel, typesetting jobs, macros and the inline popover.
    pub eq: crate::equation::EqState,
    /// Scene editing: camera mode, gestures, label drags.
    pub scene: crate::scene::SceneState,
    /// Presenting: options, the fullscreen show, hold and the audience window.
    pub present: crate::present::PresentUi,
    /// A PDF or image export under way, or its last result.
    pub(crate) export: Option<crate::export_job::ExportJob>,
    pub(crate) export_note: Option<String>,
    /// Where the stage was drawn last frame, and the page size it was drawn for.
    pub(crate) last_stage: Option<(egui::Rect, StageSize)>,
    /// Copies a previous run left behind, offered on launch.
    pub recovery_offer: Vec<lythos_engine::recovery::Entry>,
    pub bars: crate::bars::BarState,
    /// The chat sidebar: the conversation and the process behind it.
    pub chat: crate::chat::Chat,
}

impl LythosApp {
    pub fn new(stage: Box<dyn StageHost>, services: Services) -> Self {
        LythosApp {
            session: Session::new(),
            ui: UiState::default(),
            code_drafts: Default::default(),
            services,
            toast: None,
            dialog: None,
            quit_confirmed: false,
            framework_host: crate::framework::host(),
            stage,
            live: None,
            importing: None,
            tex: None,
            pointer: None,
            thumbs: Thumbs::default(),
            seed_thumbs: None,
            save_error: None,
            save_conflict: None,
            crashes: Vec::new(),
            crash_stopped: false,
            no_webgl: false,
            palette: None,
            page_fps: 60,
            window_focused: true,
            fast_until: None,
            dropped_messages: 0,
            page_fonts: Vec::new(),
            big_picture: None,
            restore_to: None,
            reloading_since: None,
            queued_moves: Vec::new(),
            pending_save: None,
            after_edit: None,
            editing: None,
            edit_id: 0,
            edit_when_drawn: None,
            pending_clip: None,
            last_click: None,
            press_prev: None,
            press_replay: None,
            edit_press: false,
            ime_rect: None,
            hover: None,
            drag: None,
            errors: Vec::new(),
            fonts_installed: false,
            eq: Default::default(),
            scene: Default::default(),
            present: Default::default(),
            export: None,
            export_note: None,
            last_stage: None,
            recovery_offer: Vec::new(),
            bars: Default::default(),
            chat: Default::default(),
        }
    }

    /// Run a command; a refusal or failure becomes a toast and is recorded, and the deck stays
    /// as it was (the engine guarantees that).
    pub fn run(&mut self, id: &str, params: Value) -> Option<Value> {
        if self.edits_locked() && !allowed_while_locked(id) {
            let msg = "Editing is off while the stage is fullscreen. Press Esc to leave.".to_owned();
            self.errors.push(msg.clone());
            self.toast = Some(Toast::info(msg));
            return None;
        }
        let saving = id == "file.save" || id == "file.save_as";
        if saving {
            self.save_error = None;
            self.save_conflict = None;
        }
        let switching = matches!(id, "file.new" | "file.open" | "file.recover" | "file.close");
        let history = matches!(id, "edit.undo" | "edit.redo");
        if (saving || switching || history || id.starts_with("nav.") || id.starts_with("export.")) && !self.commit_burst() {
            if saving {
                self.save_error = self.errors.last().cloned();
            }
            return None;
        }
        if history && self.editing.is_some() {
            self.end_edit();
            self.finish_edit();
        }
        if saving {
            self.stash_thumbs();
        }
        if id.starts_with("nav.") {
            self.scene.cancel_frame();
        }
        match self.session.execute(id, &params) {
            Ok(v) => Some(v),
            Err(e) => {
                let msg = e.to_string();
                self.errors.push(msg.clone());
                if saving {
                    if matches!(e, lythos_engine::EngineError::DiskConflict) {
                        self.save_conflict = self.session.active().map(|d| d.uid);
                    }
                    self.save_error = Some(msg);
                } else {
                    self.toast = Some(Toast::error(msg));
                }
                None
            }
        }
    }

    /// Whether the current shot has arrived and is waiting to be started (an "On key" shot).
    pub fn shot_waiting(&self) -> bool {
        self.session.active().is_some_and(|d| d.live.ready && d.live.phase == 1 && !d.live.travelling)
    }

    /// A shot that only waits for a key shows nothing that moves: the page paints 10 times a
    /// second, not 60. Any command, key, drag or edit brings it back at once.
    fn throttle_when_idle(&mut self) {
        let Some((_, page)) = self.live else { return };
        let Some(d) = self.session.active() else { return };
        let waiting = d.live.ready && !d.live.travelling && (d.live.phase == 1 || !self.ui.playing && d.live.phase == 2);
        let active = self.drag.is_some() || self.editing.is_some() || self.scene.camera || self.thumbs.page.is_some();
        let busy = self.fast_until.is_some_and(|t| std::time::Instant::now() < t);
        // A window nobody is looking at needs no more than a heartbeat either.
        let unfocused = !self.window_focused;
        let want = if (waiting || unfocused) && !active && !busy { 10 } else { 60 };
        if self.page_fps != want {
            self.page_fps = want;
            self.stage.set_frame_rate(page, want);
        }
    }

    /// How often the window needs a frame when nothing else asks: the page's own pace while it is
    /// throttled.
    pub fn idle_repaint(&self) -> std::time::Duration {
        std::time::Duration::from_millis(if self.page_fps <= 10 { 250 } else { 100 })
    }

    /// Start a show from the current shot (for the self-test).
    pub fn start_show_here(&mut self) {
        self.start_show(crate::present::From::CurrentShot);
    }

    /// Whether the thumbnail page is open now.
    pub fn thumbs_page_open(&self) -> bool {
        self.thumbs.page.is_some()
    }

    pub(crate) fn page_busy(&mut self) {
        self.fast_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
    }

    /// A crashed renderer or GPU process: the page is recreated at the same shot and time. After
    /// three crashes in a minute it stops trying and says so, with a Reload button.
    fn recover_from_crashes(&mut self) {
        let now = std::time::Instant::now();
        let new = self.stage.take_crashes();
        if new.is_empty() {
            return;
        }
        self.crashes.extend(new);
        self.crashes.retain(|t| now.duration_since(*t) < std::time::Duration::from_secs(60));
        if self.crashes.len() >= 3 {
            self.crash_stopped = true;
            return;
        }
        let Some(d) = self.session.active() else { return };
        self.restore_to = Some((d.live.cur, d.live.t));
        self.reload_pages();
    }

    /// Reload after the crash bar's button: the count starts again.
    pub fn restart_after_crashes(&mut self) {
        self.crashes.clear();
        self.crash_stopped = false;
        self.reload_stage();
    }

    /// The commands that can run without parameters, matching `text`, enabled ones first.
    fn palette_matches(&self, text: &str) -> Vec<lythos_engine::CommandInfo> {
        let q = text.trim().to_lowercase();
        let mut v: Vec<lythos_engine::CommandInfo> = self
            .session
            .commands()
            .into_iter()
            .filter(|c| {
                c.enabled
                    && !lythos_engine::cmd::needs_arguments(c.params)
                    && (q.is_empty()
                        || c.label.to_lowercase().contains(&q)
                        || c.id.contains(&q)
                        || c.menu.iter().any(|m| m.to_lowercase().contains(&q)))
            })
            .collect();
        v.sort_by_key(|c| (!c.label.to_lowercase().starts_with(&q), c.label));
        v.truncate(10);
        v
    }

    fn command_search(&mut self, ctx: &egui::Context) {
        let Some(mut text) = self.palette.take() else { return };
        let matches = self.palette_matches(&text);
        let mut chosen: Option<String> = None;
        let mut close = false;
        egui::Window::new("Command search")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
            .fixed_size(egui::vec2(460.0, 0.0))
            .show(ctx, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text("Search commands").desired_width(f32::INFINITY));
                r.request_focus();
                if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    chosen = matches.first().map(|c| c.id.to_owned());
                    close = true;
                }
                ui.add_space(4.0);
                for c in &matches {
                    let keys = c.shortcut.map_or(String::new(), |k| format!("   {k}"));
                    if ui.button(format!("{}{keys}", c.label)).clicked() {
                        chosen = Some(c.id.to_owned());
                        close = true;
                    }
                }
            });
        if close {
            self.palette = None;
        } else {
            self.palette = Some(text);
        }
        if let Some(id) = chosen {
            self.run_command(&id);
        }
    }

    /// Give every card of a section the new name: each card's first tag takes the text.
    pub fn rename_section(&mut self, from: &str, to: &str, cards: &[usize]) {
        let to = to.trim();
        if to.is_empty() || to == from {
            return;
        }
        let html = to.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let targets: Vec<(usize, usize)> = match self.session.active().and_then(|d| d.text.as_ref()) {
            Some(t) => cards.iter().filter_map(|&c| Some((c, crate::cards::naming_tag(t.slides.get(c)?)?.0))).collect(),
            None => return,
        };
        for (slide, block) in targets {
            self.run("block.text", json!({ "target": { "slide": slide, "block": block }, "html": html }));
        }
        if self.ui.collapsed.remove(from) {
            self.ui.collapsed.insert(to.to_owned());
        }
    }

    /// Section: edit the tag of the current card, which names the section it starts.
    pub fn edit_card_tag(&mut self) {
        let Some(d) = self.session.active() else { return };
        let Some(card) = d.live.shots.get(d.live.cur).map(|s| s.card) else { return };
        let Some(block) = d
            .slide(card)
            .and_then(|sl| crate::cards::naming_tag(sl).map(|(i, _)| i).or_else(|| sl.blocks.iter().position(|b| b.kind() == Kind::Tag)))
        else {
            return;
        };
        self.begin_edit(card, block, None);
    }

    /// Per-frame work before drawing: give the browser its turn and keep the stage on the active
    /// deck. Called first in `eframe::App::logic`.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.stage.pump();
        self.import_pump(ctx);
        self.sync_stage();
        self.window_focused = ctx.input(|i| i.focused);
        self.pump_bridge();
        self.throttle_when_idle();
        self.recover_from_crashes();
        self.forward_requests();
        self.advance_thumbs(ctx);
        self.chat_poll(ctx);
        self.equation_pump();
        self.scene_pump();
        self.present_pump(ctx);
        self.export_pump(ctx);
        self.session.recovery_tick(std::time::Instant::now());
        self.bars_pump(ctx);
        self.open_dropped(ctx);
        self.audience_window(ctx);
        // A typing burst ends after a second without input.
        if self
            .editing
            .as_ref()
            .is_some_and(|e| e.ending.is_none() && e.dirty && !e.rejected && e.last_input.elapsed() > std::time::Duration::from_secs(1))
        {
            self.commit_burst();
        }
        // An edit the page never confirmed is finished anyway after a short wait.
        if self.editing.as_ref().and_then(|e| e.ending).is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(600)) {
            self.finish_edit();
        }
    }

    /// Start editing a text block in place. `point` (stage pixels) puts the caret where the user
    /// clicked; without it the caret goes to the end.
    pub fn begin_edit(&mut self, slide: usize, block: usize, point: Option<(i32, i32)>) {
        let Some((_, page)) = self.live else { return };
        if self.edits_locked() {
            return;
        }
        // Finish an edit already under way first, so this block's content is the committed one.
        if self.editing.is_some() {
            if !self.commit_burst() {
                return;
            }
            self.end_edit();
            self.finish_edit();
        }
        let Some(d) = self.session.active() else { return };
        let Some(slide_id) = d.slide_id(lythos_engine::SlideIndex::new(slide)) else { return };
        let Some(target) = d.block_id(slide_id, lythos_engine::BlockIndex::new(block)) else { return };
        let Ok(b) = d.read_block(target) else { return };
        let kind = b.kind();
        // A diagram's SVG words cannot be typed into: they are made into ordinary ones first, and
        // the edit starts once the page has them.
        if kind == Kind::Html && b.html.as_deref().and_then(lythos_engine::cmd::labels::convert).is_some() {
            if self.run("block.convert_labels", serde_json::json!({ "target": { "slide": slide, "block": block } })).is_some() {
                self.edit_when_drawn = Some((slide, block, point));
            }
            return;
        }
        if kind == Kind::Tex {
            self.open_latex(slide, block);
            return;
        }
        if !matches!(kind, Kind::Tag | Kind::Title | Kind::Text | Kind::Html) {
            self.toast = Some(Toast::info("Equations and pictures are not edited in place. Use the Format pane."));
            return;
        }
        let (name, html) = match kind {
            Kind::Tag => ("tag", &b.tag),
            Kind::Title => ("title", &b.title),
            Kind::Html => ("html", &b.html),
            _ => ("text", &b.text),
        };
        let html = html.clone().unwrap_or_default();
        if self.present.opts.hold_while_typing {
            self.auto_hold();
        }
        // The caret only shows in a page that has the browser's focus.
        self.stage.input(page, StageInput::Focus(true));
        self.edit_id += 1;
        let mut msg = json!({ "op": "edit.begin", "editId": self.edit_id, "slide": slide, "block": block, "kind": name });
        if let Some((x, y)) = point {
            msg["x"] = json!(x);
            msg["y"] = json!(y);
        }
        self.stage.send(page, &msg);
        self.run("select.set", json!({ "targets": [{ "kind": "block", "slide": slide, "block": block }] }));
        self.editing = Some(Editing {
            target,
            id: self.edit_id,
            rejected: false,
            browser_only: false,
            sequence: 0,
            slide,
            block,
            kind,
            committed: html.clone(),
            html,
            dirty: false,
            state: SelState { collapsed: true, ..Default::default() },
            last_input: std::time::Instant::now(),
            next: None,
            ending: None,
        });
    }

    /// Leave Text edit. The page sends its last content and confirms; then the text goes to the
    /// engine as one undoable `block.text`.
    pub fn end_edit(&mut self) {
        let Some((_, page)) = self.live else {
            self.finish_edit();
            return;
        };
        if self.editing.as_ref().is_some_and(|e| e.rejected) && !self.commit_burst() {
            return;
        }
        let Some(e) = self.editing.as_mut() else { return };
        if e.ending.is_some() {
            return;
        }
        e.ending = Some(std::time::Instant::now());
        self.stage.send(page, &json!({ "op": "edit.end", "editId":e.id }));
    }

    /// Give the engine what was typed since the last burst, as one undo step. The page already
    /// shows it, so the block being edited is not redrawn.
    pub fn commit_burst(&mut self) -> bool {
        let Some(e) = self.editing.as_mut().filter(|e| e.dirty) else { return true };
        let result = e.commit(&mut self.session, self.live.map(|(uid, _)| uid));
        if let Err(err) = result {
            let message = format!("Text is still unsaved. {err}");
            if !e.rejected || self.errors.last() != Some(&message) {
                self.errors.push(message.clone());
            }
            self.toast = Some(Toast::error(message));
            e.ending = None;
            e.rejected = true;
            return false;
        }
        true
    }

    /// Explicitly abandon a rejected edit, rebuilding the page from the current document.
    pub fn discard_rejected_draft(&mut self) {
        if self.editing.as_ref().is_some_and(|e| e.rejected) {
            self.editing = None;
            self.after_edit = None;
            self.auto_release();
            self.ime_rect = None;
            self.reload_stage();
        }
    }

    pub(crate) fn finish_edit(&mut self) {
        if !self.commit_burst() {
            return;
        }
        self.auto_release();
        self.ime_rect = None;
        let Some(e) = self.editing.take() else { return };
        if let Some(next) = e.next {
            self.begin_edit(e.slide, next, None);
        } else if let Some(t) = self.after_edit.take() {
            self.run("select.set", json!({ "targets": [t] }));
        }
    }

    /// Tab and Shift+Tab: finish this block and edit the next (or previous) text block of the card.
    fn edit_neighbour(&mut self, forward: bool) {
        let Some(edit) = self.editing.as_mut() else { return };
        let blocks = self.session.active().and_then(|d| d.slide(edit.slide)).map_or(&[][..], |slide| slide.blocks.as_slice());
        let editable = |&i: &usize| matches!(blocks[i].kind(), Kind::Tag | Kind::Title | Kind::Text | Kind::Html);
        edit.next = if forward {
            (edit.block.saturating_add(1)..blocks.len()).find(editable)
        } else {
            (0..edit.block.min(blocks.len())).rev().find(editable)
        };
        self.end_edit();
    }

    /// Undo or redo while editing: what was typed is committed first, the edit ends, and the
    /// engine's step is applied (the page redraws the card).
    fn edit_history(&mut self, redo: bool) {
        self.run(if redo { "edit.redo" } else { "edit.undo" }, json!({}));
    }

    /// Copy or cut the selected blocks: onto the app's clipboard and, as marker-prefixed text, the
    /// system's.
    pub fn copy_selection(&mut self, ctx: &egui::Context, cut: bool) {
        if self.session.active().is_none_or(|d| d.selection.targets.is_empty()) {
            return;
        }
        if let Some(out) = self.run(if cut { "edit.cut" } else { "edit.copy" }, json!({}))
            && let Some(t) = out["text"].as_str()
        {
            ctx.copy_text(t.to_owned());
        }
    }

    /// Paste what the system clipboard holds as text: blocks copied from Lythos, else whatever the
    /// app's own clipboard has.
    pub fn paste_text(&mut self, text: &str) {
        if lythos_engine::BlockClip::from_text(text).is_some() {
            self.run("edit.paste", json!({ "text": text }));
        } else if self.session.clipboard.is_some() {
            self.run("edit.paste", json!({}));
        }
    }

    /// Paste a picture from the system clipboard as a free picture. False if there is none.
    pub fn paste_picture(&mut self) -> bool {
        let Some(get) = self.services.clipboard_image.as_mut() else { return false };
        let Some(png) = get() else { return false };
        self.insert_picture_bytes(png, "pasted.png".to_owned());
        true
    }

    pub fn insert_picture_file(&mut self) {
        let Some(pick) = self.services.pick_picture.as_mut() else { return };
        if let Some(p) = pick() {
            self.insert_picture_path(&p);
        }
    }

    /// A picture from a file: inserted, or, when it is large, the user is asked first.
    pub fn insert_picture_path(&mut self, p: &std::path::Path) {
        let path = p.to_string_lossy().into_owned();
        match lythos_engine::io::read_file(&path) {
            Ok(bytes) => {
                let name = p.file_name().map_or_else(|| "picture".to_owned(), |n| n.to_string_lossy().into_owned());
                self.insert_picture_bytes(bytes, name);
            }
            Err(e) => self.toast = Some(Toast::error(e)),
        }
    }

    /// Over 20 MB or 8000 px: offer a 4000 px JPEG, or the picture as it is. Otherwise insert.
    pub fn insert_picture_bytes(&mut self, bytes: Vec<u8>, name: String) {
        if crate::picture::is_large(&bytes) {
            self.big_picture = Some(crate::picture::Large { bytes, name });
            return;
        }
        let b64 = lythos_engine::cmd::base64_encode(&bytes);
        self.run("insert.picture", json!({ "base64": b64, "name": name }));
    }

    /// Drag from one stage point to another as the pointer would (for automation and the
    /// self-test); the same code path as the interface's own gestures.
    pub fn drag_stage(&mut self, from: (f64, f64), to: (f64, f64)) {
        let Some(d) = self.session.active() else { return };
        let size = stage_size(d);
        let dims = crate::drag::Dims { w: f64::from(size.w), h: f64::from(size.h) };
        if !self.begin_drag(from, 8.0) {
            return;
        }
        for i in 1..=6 {
            let f = f64::from(i) / 6.0;
            self.update_drag((from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f), dims, false, false);
        }
        self.finish_drag(dims);
    }

    /// Hand an input event to the live page, as the keyboard or pointer would. For automation and
    /// the self-test; the interface itself goes through `Self::forward_input`.
    pub fn send_stage_input(&mut self, e: StageInput) {
        if let Some((_, page)) = self.live {
            self.stage.input(page, e);
        }
    }

    /// Send a bridge message to the live page.
    pub fn send_stage_message(&mut self, msg: &Value) {
        if let Some((_, page)) = self.live {
            self.stage.send(page, msg);
        }
    }

    /// Bullets or numbering: at the caret while editing, otherwise on the selected paragraph.
    pub fn toggle_list(&mut self, ordered: bool) {
        if self.editing.is_some() {
            self.edit_exec(if ordered { "numbering" } else { "bullets" });
            return;
        }
        let Some(t) = crate::format::text_target(self).filter(|t| t.kind == Kind::Text) else { return };
        let text = self.session.block(t.slide, t.block).and_then(|b| b.text.clone());
        let Some(text) = text else { return };
        let html = lythos_model::html::toggle_list(&text, ordered);
        self.run("block.text", json!({ "target": { "slide": t.slide, "block": t.block }, "html": html }));
    }

    /// Apply inline formatting to the selection of the block being edited.
    pub fn edit_exec(&mut self, cmd: &str) {
        let (Some((_, page)), Some(_)) = (self.live, self.editing.as_ref()) else { return };
        // A formatting command ends the typing burst before it.
        if !self.commit_burst() {
            return;
        }
        self.stage.send(page, &json!({ "op": "exec", "cmd": cmd }));
    }

    /// Colour the selection of the block being edited; "" gives it back its own colour.
    pub fn edit_colour(&mut self, value: &str) {
        let (Some((_, page)), Some(_)) = (self.live, self.editing.as_ref()) else { return };
        if !self.commit_burst() {
            return;
        }
        self.stage.send(page, &json!({ "op": "exec", "cmd": "colour", "value": value }));
    }

    /// Before a save: hand the engine the thumbnails that are current, to be stored in the deck.
    fn stash_thumbs(&mut self) {
        let Some(uid) = self.thumbs.doc else { return };
        if !self.thumbs.images.is_empty() && self.session.document(uid).is_some() {
            self.session.thumbs.insert(uid, self.thumbs.export());
        }
    }

    /// Read what the pages posted and tell the engine.
    fn pump_bridge(&mut self) {
        for (page, raw) in self.stage.drain() {
            let Some(msg) = bridge::parse(&raw) else {
                self.dropped_messages += 1;
                continue;
            };
            let live = self.live.filter(|(_, p)| *p == page).map(|(uid, _)| uid);
            let thumb = self.thumbs.page == Some(page);
            // Background pages can finish renders and report errors, but cannot drive the editor.
            let Some(uid) = live else {
                match msg {
                    PageMsg::Ready { .. } if thumb => self.thumbs.page_ready = true,
                    PageMsg::Ready { shots, .. } => self.export_ready(page, &shots),
                    PageMsg::Settled { id, .. } if thumb => self.thumbs.on_settled(id, self.stage.as_ref()),
                    PageMsg::Settled { id, texts } => self.export_settled(page, id, texts),
                    PageMsg::Error(message) => {
                        self.export_error(page, &message);
                        self.errors.push(message);
                    }
                    PageMsg::NoGl => self.export_error(page, "WebGL is unavailable"),
                    _ => {}
                }
                continue;
            };
            // Browser input/acknowledgments belong to one edit, even when a new
            // edit has already started on the same block.
            if let Some(id) = raw.get("editId").and_then(Value::as_u64)
                && !self.editing.as_ref().is_some_and(|e| e.id == id)
            {
                continue;
            }
            match msg {
                PageMsg::Ready { shots, level, groups, labels, fonts } => {
                    self.scene.cancel_frame();
                    self.page_fonts = fonts;
                    let count = shots.len();
                    self.session.stage_ready(uid, shots, level, groups);
                    self.reloading_since = None;
                    if let Some((shot, t)) = self.restore_to.take() {
                        self.stage.send(page, &json!({ "op": "goto", "shot": shot, "travel": false, "t": t }));
                    }
                    for r in std::mem::take(&mut self.queued_moves) {
                        self.send_move(page, r);
                    }
                    self.session.stage_labels(uid, labels);
                    self.auto_release();
                    self.start_thumbs(uid, count);
                }
                PageMsg::NoGl => self.no_webgl = true,
                PageMsg::Strings(list) => self.session.stage_strings(uid, list),
                PageMsg::Rects(r) => self.session.stage_rects(uid, r),
                PageMsg::Time { shot, t, phase, travelling } => self.session.stage_time(uid, shot, t, phase, travelling),
                PageMsg::Nav { shot } => {
                    self.scene.cancel_frame();
                    if self.commit_burst() {
                        self.session.stage_nav(uid, shot);
                        self.end_edit();
                    } else if let Some(d) = self.session.document(uid) {
                        self.stage.send(page, &json!({"op":"goto","shot":d.selection.shot,"travel":false}));
                    }
                }
                PageMsg::TextLimit { slide, block } => {
                    if let Some(e) = self.editing.as_mut().filter(|e| e.slide == slide && e.block == block) {
                        if let Some(seq) = raw["sequence"].as_u64() {
                            if seq <= e.sequence {
                                continue;
                            }
                            e.sequence = seq;
                        }
                        e.browser_only = true;
                        e.dirty = true;
                        e.ending = None;
                        self.commit_burst();
                    }
                }
                PageMsg::TextInput { slide, block, html } => {
                    if let Some(e) = self.editing.as_mut().filter(|e| e.slide == slide && e.block == block) {
                        if let Some(seq) = raw["sequence"].as_u64() {
                            if seq <= e.sequence {
                                continue;
                            }
                            e.sequence = seq;
                        }
                        e.browser_only = false;
                        e.html = html;
                        e.dirty = e.html != e.committed;
                        e.last_input = std::time::Instant::now();
                        e.rejected = false;
                        if e.html.len() > lythos_engine::cmd::block::MAX_BLOCK_HTML {
                            e.ending = None;
                            e.rejected = true;
                            self.toast = Some(Toast::error("This block exceeds 256 KiB. Shorten or copy the text before leaving."));
                        }
                    }
                }
                PageMsg::SelState(st) => {
                    if let Some(e) = self.editing.as_mut() {
                        e.state = st;
                    }
                }
                PageMsg::Clip { text, .. } => self.pending_clip = Some(text),
                PageMsg::Fullscreen { on } => self.present.want_fullscreen = Some(on),
                PageMsg::TexResult(r) => self.on_tex_result(r),
                PageMsg::CamSampled(s) => self.on_cam_sampled(s),
                PageMsg::CamState { pos, target, fov } => self.on_cam_state(pos, target, fov),
                PageMsg::CamFramed { id, spheres } => self.on_cam_framed(id, spheres),
                PageMsg::LabelPicked(l) => self.on_label_picked(l),
                PageMsg::EditDollar { tex, back } => self.on_dollar(tex, back),
                PageMsg::EditCommit => self.end_edit(),
                PageMsg::EditEnded if self.editing.as_ref().is_some_and(|e| e.ending.is_some()) => self.finish_edit(),
                PageMsg::EditNeighbour { forward } => self.edit_neighbour(forward),
                PageMsg::EditFail(why) => {
                    if self.commit_burst() {
                        self.editing = None;
                    }
                    self.toast = Some(Toast::error(format!("This block cannot be edited in place: {why}")));
                }
                PageMsg::Error(m) => {
                    self.session.stage_error(uid, m.clone());
                    self.errors.push(m);
                }
                _ => {}
            }
        }
    }

    /// The live page has listed the shots: thumbnails stored in the deck and still current are
    /// shown at once, and the thumbnail page opens only for what is left (see `advance_thumbs`).
    fn start_thumbs(&mut self, uid: u64, count: usize) {
        if count == 0 {
            return;
        }
        if let Some(old) = self.thumbs.page.take() {
            self.stage.close(old);
            self.thumbs.page_ready = false;
        }
        // The page reloaded (an edit, a new shot) but it is the same deck: the pictures stay, and
        // only the shots that no longer match what they were drawn under are drawn again.
        if self.thumbs.doc == Some(uid) {
            self.thumbs_follow();
            self.thumbs.resize(count);
            let stale: Vec<usize> = match self.session.document(uid) {
                Some(d) => {
                    let base = lythos_engine::thumbs::base_hash(d);
                    (0..count).filter(|&i| self.thumbs.fingerprint_of(i) != Some(lythos_engine::thumbs::fingerprint_with(base, d, i))).collect()
                }
                None => Vec::new(),
            };
            self.thumbs.mark_stale(stale);
            return;
        }
        self.thumbs.start(count, self.session.document(uid).map_or(0, |d| d.live.cur));
        self.thumbs.doc = Some(uid);
        self.thumbs_follow();
        self.seed_thumbs = Some((uid, count));
    }

    /// Put the pictures in the order the shots are listed in now.
    pub(crate) fn thumbs_follow(&mut self) {
        let Some(d) = self.session.active().filter(|d| self.thumbs.doc == Some(d.uid)) else { return };
        let keys: Vec<String> = d.live.shots.iter().map(|s| s.key.clone()).collect();
        self.thumbs.follow(&keys);
    }

    /// Add a slide after the current one, laid out as `layout` (see `shot.new`).
    pub(crate) fn new_slide(&mut self, layout: &str) {
        if !self.commit_burst() {
            return;
        }
        self.end_edit();
        self.run("shot.new", serde_json::json!({ "base": "$empty", "layout": layout }));
        self.thumbs_follow();
    }

    /// Needs an egui context to make textures, so it runs on the next frame.
    fn seed_thumbs_now(&mut self, ctx: &egui::Context) {
        let Some((uid, count)) = self.seed_thumbs.take() else { return };
        let Some(d) = self.session.document(uid) else { return };
        let stored = lythos_engine::thumbs::stored(d);
        let base = lythos_engine::thumbs::base_hash(d);
        for (i, fp, jpg) in stored {
            if i < count && fp == lythos_engine::thumbs::fingerprint_with(base, d, i) {
                self.thumbs.seed(ctx, i, fp, jpg);
            }
        }
    }

    fn open_thumb_page(&mut self) {
        let Some((uid, _)) = self.live else { return };
        let Some(d) = self.session.document(uid) else { return };
        let size = StageSize { scale: lythos_engine::thumbs::RENDER_SCALE, ..crate::app::stage_size(d) };
        match self.stage.open(uid, &d.archive, PageRole::Thumb, size) {
            Ok(page) => {
                self.thumbs.page = Some(page);
                self.thumbs.page_ready = false;
                // A new page must not take the keyboard from the one being edited.
                if self.editing.is_some()
                    && let Some((_, live)) = self.live
                {
                    self.stage.input(live, StageInput::Focus(true));
                }
            }
            Err(e) => self.errors.push(e),
        }
    }

    /// A deck that carries thumbnails shows them the moment it opens, before its page has loaded
    /// and listed its shots. They are checked against the page afterwards (`start_thumbs`), and
    /// only those that no longer match are drawn again.
    fn show_stored_thumbs(&mut self, ctx: &egui::Context) {
        let Some(d) = self.session.active() else { return };
        let uid = d.uid;
        if self.thumbs.doc == Some(uid) {
            return;
        }
        let stored = lythos_engine::thumbs::stored(d);
        let Some(count) = stored.iter().map(|(i, _, _)| i + 1).max() else { return };
        self.thumbs.start(count, 0);
        self.thumbs.doc = Some(uid);
        for (i, fp, jpg) in stored {
            self.thumbs.seed(ctx, i, fp, jpg);
        }
        self.thumbs.hold();
    }

    fn advance_thumbs(&mut self, ctx: &egui::Context) {
        self.show_stored_thumbs(ctx);
        self.seed_thumbs_now(ctx);
        if self.thumbs.page.is_none() {
            // Opened only while something needs drawing: a second page costs a deck's worth of
            // rendering that the live one would otherwise share.
            if self.live.is_some() && !self.thumbs.images.is_empty() && self.thumbs.wants_page() {
                self.open_thumb_page();
            }
            return;
        }
        let Some(d) = self.session.active() else { return };
        let info = |i: usize| (d.live.shots.get(i).map_or(7.0, |s| s.poster), lythos_engine::thumbs::fingerprint(d, i));
        if self.thumbs.advance(ctx, self.stage.as_mut(), &info) {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        } else if let Some(page) = self.thumbs.page.take() {
            self.stage.close(page);
            self.thumbs.page_ready = false;
        }
    }

    /// A block or card changed. With the runtime in the deck the pages redraw just that block; a
    /// deck still on its own loader reloads. Thumbnails of the shots showing the card are redone
    /// once edits pause.
    fn block_changed(&mut self, slide: usize, block: Option<usize>) {
        let Some(d) = self.session.active_mut() else { return };
        if let Err(e) = d.sync_models() {
            self.toast = Some(Toast::error(format!("Cannot reload the stage. {e}")));
            return;
        }
        let uid = d.uid;
        let msg = d.slide(slide).and_then(|sl| match block {
            Some(b) => sl
                .blocks
                .get(b)
                .and_then(|bl| serde_json::to_value(bl).ok())
                .map(|data| json!({ "op": "block.set", "slide": slide, "block": b, "data": data })),
            None => serde_json::to_value(sl).ok().map(|data| json!({ "op": "card.set", "slide": slide, "data": data })),
        });
        let has_runtime = d.has_runtime();
        let in_session = block.is_some_and(|b| self.editing.as_ref().is_some_and(|e| e.slide == slide && e.block == b));
        let shots: Vec<usize> = d.live.shots.iter().enumerate().filter(|(_, s)| s.card == slide).map(|(i, _)| i).collect();
        let archive = d.archive.clone();
        if in_session {
            // The page already shows this text and holds the caret: publish the archive for later
            // loads and refresh only the thumbnails.
            self.stage.update(uid, &archive);
            if let (Some(m), true, Some(tp)) = (&msg, has_runtime, self.thumbs.page) {
                self.stage.send(tp, m);
            }
            self.thumbs.mark_stale(shots);
            return;
        }
        let (Some(msg), true) = (msg, has_runtime) else {
            // `reload_pages` publishes the archive; the shots showing this card are stale too.
            self.thumbs.mark_stale(shots);
            self.reload_pages();
            return;
        };
        self.stage.update(uid, &archive);
        for p in self.live.iter().map(|(_, p)| *p).chain(self.thumbs.page) {
            self.stage.send(p, &msg);
        }
        self.thumbs.mark_stale(shots);
    }

    /// `stage.json` changed: publish the archive for later loads and tell the pages, which apply
    /// it to the running deck.
    fn stage_changed(&mut self) {
        let Some(d) = self.session.active_mut() else { return };
        if let Err(e) = d.sync_models() {
            self.toast = Some(Toast::error(format!("Cannot reload the stage. {e}")));
            return;
        }
        let (uid, archive, cur) = (d.uid, d.archive.clone(), d.live.cur);
        let msg = json!({ "op": "stage.set", "stage": d.stage.as_ref().and_then(|s| serde_json::to_value(s).ok()).unwrap_or(Value::Null) });
        self.stage.update(uid, &archive);
        for p in self.live.iter().map(|(_, p)| *p).chain(self.thumbs.page) {
            self.stage.send(p, &msg);
        }
        // A deck-wide setting (the palette, say) changes every picture, not just this one.
        let mut stale = vec![cur];
        if let Some(d) = self.session.active() {
            let base = lythos_engine::thumbs::base_hash(d);
            stale.extend(
                (0..d.live.shots.len())
                    .filter(|&i| self.thumbs.fingerprint_of(i).is_some_and(|f| f != lythos_engine::thumbs::fingerprint_with(base, d, i))),
            );
        }
        self.thumbs.mark_stale(stale);
    }

    /// Publish the archive again and reload every page of the active deck.
    fn reload_pages(&mut self) {
        self.scene.cancel_frame();
        let Some(d) = self.session.active_mut() else { return };
        if let Err(e) = d.sync_models() {
            self.toast = Some(Toast::error(format!("Cannot reload the stage. {e}")));
            return;
        }
        let (uid, archive) = (d.uid, d.archive.clone());
        self.scene.rebuilding = Some(std::time::Instant::now());
        self.reloading_since = Some(std::time::Instant::now());
        self.auto_hold();
        self.stage.update(uid, &archive);
        // The page's shape is one of the things a change may have altered.
        if let Some(d) = self.session.active() {
            let size = stage_size(d);
            if let Some((_, p)) = self.live {
                self.stage.resize(p, size);
            }
            if let Some(p) = self.thumbs.page {
                self.stage.resize(p, StageSize { scale: lythos_engine::thumbs::RENDER_SCALE, ..size });
            }
        }
        let pages: Vec<PageId> = self.live.iter().map(|(_, p)| *p).chain(self.thumbs.page).collect();
        for p in pages {
            self.stage.reload(p);
        }
        // The thumbnail page asks again once it is ready.
        self.thumbs.page_ready = false;
    }

    /// Carry out what commands asked of the stage.
    fn forward_requests(&mut self) {
        let Some((_, page)) = self.live else {
            let _ = self.session.take_requests();
            return;
        };
        let requests = self.session.take_requests();
        if !requests.is_empty() {
            self.page_busy();
        }
        // Many undos in one frame ask for many reloads; one is enough, and also swallows the
        // stage updates that the reload makes pointless.
        let mut reloaded = false;
        for r in requests {
            if reloaded && matches!(r, Request::Reload | Request::Stage | Request::Block { .. } | Request::Card { .. }) {
                continue;
            }
            // A page that is reloading drops what it is sent: hold moves until it is back.
            if matches!(r, Request::Goto { .. } | Request::Time { .. } | Request::Key(_))
                && self.reloading_since.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(20))
            {
                self.queued_moves.push(r);
                continue;
            }
            match r {
                Request::Goto { .. } | Request::Time { .. } => self.send_move(page, r),
                Request::Block { slide, block } => self.block_changed(slide, Some(block)),
                Request::Card { slide } => self.block_changed(slide, None),
                Request::Reload => {
                    reloaded = true;
                    self.reload_pages();
                }
                Request::Stage => self.stage_changed(),
                Request::Key(name) => self.press_named_key(name),
            }
        }
        if self.reloading_since.is_none()
            && let Some((slide, block, point)) = self.edit_when_drawn.take()
        {
            self.begin_edit(slide, block, point);
        }
    }

    fn press_named_key(&mut self, name: &str) {
        let key = match name {
            "Right" => StageKey::Right,
            "Left" => StageKey::Left,
            "Home" => StageKey::Home,
            "End" => StageKey::End,
            "Space" => StageKey::Space,
            "Enter" => StageKey::Enter,
            "PageDown" => StageKey::PageDown,
            "PageUp" => StageKey::PageUp,
            _ => return,
        };
        self.press_stage_key(key);
    }

    fn send_move(&mut self, page: PageId, r: Request) {
        match r {
            Request::Goto { shot, travel } => self.stage.send(page, &json!({ "op": "goto", "shot": shot, "travel": travel, "t": 0 })),
            Request::Time { t } => self.stage.send(page, &json!({ "op": "time", "t": t })),
            Request::Key(name) => self.press_named_key(name),
            _ => {}
        }
    }

    /// Open a Live page for the active deck when it changes, and close the page of a deck that
    /// was closed.
    fn sync_stage(&mut self) {
        let active = self.session.active().map(|d| d.uid);
        if self.live.map(|(uid, _)| uid) == active {
            return;
        }
        if let Some((uid, page)) = self.live.take() {
            self.keep_thumbnails(uid);
            self.switch_code(uid, active);
            self.stage.close(page);
            self.tex = None;
        }
        if let Some(page) = self.thumbs.page.take() {
            self.stage.close(page);
        }
        let gap = self.thumbs.gap;
        self.thumbs = Thumbs::default();
        self.thumbs.gap = gap;
        self.hover = None;
        self.editing = None;
        self.forget_half_done_work();
        let Some(d) = self.session.active() else { return };
        let uid = d.uid;
        let size = stage_size(d);
        match self.stage.open(uid, &d.archive, PageRole::Live, size) {
            Ok(page) => self.live = Some((uid, page)),
            Err(e) => {
                self.errors.push(e.clone());
                self.toast = Some(Toast::error(format!("The stage could not start: {e}")));
            }
        }
    }

    /// Everything that was open or under way for the deck that is no longer in front: a LaTeX
    /// panel, a pending equation, a drag, camera mode, a half-made label. Left alone, it would
    /// apply to whichever deck is in front next.
    fn forget_half_done_work(&mut self) {
        self.eq = Default::default();
        self.scene.reset_for_deck();
        self.drag = None;
        self.after_edit = None;
        self.restore_to = None;
        self.reloading_since = None;
        self.queued_moves.clear();
        self.pending_save = None;
        self.big_picture = None;
        self.no_webgl = false;
        self.page_fonts.clear();
        self.ui.pane_hidden = true;
        self.ui.picks.clear();
        self.ui.pick_anchor = None;
        self.ui.pane_focus = false;
        self.ui.section_edit = None;
        self.seed_thumbs = None;
        self.edit_when_drawn = None;
        self.press_replay = None;
        self.edit_press = false;
        self.press_prev = None;
        self.last_click = None;
    }

    /// Hand the pictures of the deck in front to the deck itself before another one takes over.
    fn keep_thumbnails(&mut self, uid: u64) {
        if self.thumbs.doc != Some(uid) || self.thumbs.done() == 0 {
            return;
        }
        let cache = self.thumbs.export();
        if let Some(d) = self.session.document_mut(uid) {
            let _ = lythos_engine::thumbs::store(d, &cache, 0);
        }
    }

    /// Close every page and let the browser finish: called when the window is going away, before
    /// the browser engine is shut down.
    pub fn shutdown_stage(&mut self) {
        if let Some((_, page)) = self.live.take() {
            self.stage.close(page);
        }
        if let Some(page) = self.thumbs.page.take() {
            self.stage.close(page);
        }
        let until = std::time::Instant::now() + std::time::Duration::from_millis(400);
        while std::time::Instant::now() < until {
            self.stage.pump();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// The Live page's newest frame as owned BGRA pixels, for automation and the self-test.
    pub fn capture_stage(&self) -> Option<(u32, u32, Vec<u8>)> {
        let (_, page) = self.live?;
        let mut out = None;
        self.stage.with_frame(page, &mut |f| out = Some((f.w, f.h, f.bgra.to_vec())));
        out
    }

    /// Press and release a key on the stage, as the deck would receive it from the keyboard.
    pub fn press_stage_key(&mut self, key: StageKey) {
        self.page_busy();
        if let Some((_, page)) = self.live {
            self.stage.input(page, StageInput::Key { key, down: true, mods: KeyMods::default() });
            self.stage.input(page, StageInput::Key { key, down: false, mods: KeyMods::default() });
        }
    }

    /// The title bar's centre text: `<file name> — Edited` when there are unsaved changes.
    pub fn window_title(&self) -> String {
        match self.session.active() {
            Some(d) if d.is_dirty() => format!("{} — Edited", d.title()),
            Some(d) => d.title(),
            None => crate::flavor::app_name().to_owned(),
        }
    }

    /// Open a deck, or take a picture, from a path the system gave us (Finder, the Dock).
    pub fn open_path(&mut self, p: &std::path::Path) {
        let lower = p.to_string_lossy().to_ascii_lowercase();
        if [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e)) && self.session.active().is_some() {
            self.insert_picture_path(p);
        } else {
            self.run("file.open", json!({ "path": p }));
        }
    }

    /// A deck from File > Recent. One that is gone is taken off the list, with the reason.
    pub fn open_recent(&mut self, path: &str) -> bool {
        if let Some(d) = self.session.documents().iter().position(|d| d.path.as_deref() == Some(path)) {
            if !self.commit_burst() {
                return false;
            }
            self.session.set_active(d);
            return true;
        }
        if self.run("file.open", json!({ "path": path })).is_some() {
            return true;
        }
        if !std::path::Path::new(path).exists() {
            self.session.recent.remove(path);
        }
        false
    }

    /// Run a command picked from command search: the ones that need a file dialog or a panel
    /// go through the window's own flow, the rest run as they are.
    pub fn run_command(&mut self, id: &str) {
        match id {
            "file.save" => {
                self.save(false);
            }
            "file.save_as" => {
                self.save(true);
            }
            "file.open" => self.open_with_picker(),
            "insert.equation" => self.insert_equation(),
            _ => {
                self.run(id, json!({}));
            }
        }
    }

    /// Design > Add Font.
    pub fn add_font_file(&mut self) {
        let Some(pick) = self.services.pick_font.as_mut() else { return };
        if let Some(p) = pick() {
            self.run("font.add", json!({ "from": p }));
        }
    }

    pub fn open_with_picker(&mut self) {
        let Some(pick) = self.services.pick_open.as_mut() else { return };
        if let Some(p) = pick() {
            self.run("file.open", json!({ "path": p }));
        }
    }

    /// Save (or Save As). Returns whether the deck was written.
    pub fn save(&mut self, as_new: bool) -> bool {
        let Some(d) = self.session.active() else { return false };
        let needs_path = as_new || d.path.is_none() || d.imported;
        let saved = if needs_path {
            let suggested = format!("{}.lys", d.title().trim_end_matches(" (imported)"));
            let Some(pick) = self.services.pick_save.as_mut() else { return false };
            let Some(mut p) = pick(&suggested) else { return false };
            if !p.to_string_lossy().to_ascii_lowercase().ends_with(".lys") {
                let mut name = p.file_name().map(|n| n.to_os_string()).unwrap_or_default();
                name.push(".lys");
                p.set_file_name(name);
            }
            self.run("file.save_as", json!({ "path": p })).is_some()
        } else {
            self.run("file.save", json!({})).is_some()
        };
        if saved {
            self.bars_saved();
        }
        saved
    }

    /// Keys that work anywhere in the window: save, save as, open, undo and redo.
    pub fn global_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers as M};
        if self.dialog.is_some() || self.save_error.is_some() {
            return;
        }
        if self.palette.is_some() {
            // Command search has the keyboard.
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.palette = None;
            }
            return;
        }
        let pressed = |ctx: &egui::Context, m: M, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        // A field in the Format pane holds its value until it loses focus, so a save lets go of
        // it first and writes a couple of frames later.
        if let Some((as_new, frames)) = self.pending_save.take() {
            if frames == 0 {
                self.save(as_new);
            } else {
                self.pending_save = Some((as_new, frames - 1));
                ctx.request_repaint();
            }
        }
        if pressed(ctx, M::COMMAND, Key::Slash) {
            self.palette = if self.palette.is_some() { None } else { Some(String::new()) };
        }
        let want = if pressed(ctx, M::COMMAND | M::SHIFT, Key::S) {
            Some(true)
        } else if pressed(ctx, M::COMMAND, Key::S) {
            Some(false)
        } else {
            None
        };
        if let Some(as_new) = want {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
                self.pending_save = Some((as_new, 2));
                ctx.request_repaint();
            } else {
                self.save(as_new);
            }
        } else if pressed(ctx, M::COMMAND, Key::N) {
            self.run("file.new", json!({ "template": "blank" }));
        } else if pressed(ctx, M::COMMAND, Key::O) {
            self.open_with_picker();
        }
        // Undo and redo belong to the text being typed while there is some; the page keeps its own.
        let typing = self.editing.is_some() || ctx.egui_wants_keyboard_input();
        // The arrow keys move between slides, unless text is being typed, something is selected
        // (the arrows nudge it) or the deck is being presented (the page has the keys then).
        let selected = self.session.active().is_none_or(|d| !d.selection.targets.is_empty());
        if !typing && !selected && !self.presenting() && !self.scene.camera && !self.list_has_keys(ctx) {
            if pressed(ctx, M::NONE, Key::ArrowRight) || pressed(ctx, M::NONE, Key::ArrowDown) {
                self.step_slide(1);
            } else if pressed(ctx, M::NONE, Key::ArrowLeft) || pressed(ctx, M::NONE, Key::ArrowUp) {
                self.step_slide(-1);
            }
        }
        if !typing {
            if pressed(ctx, M::COMMAND | M::SHIFT, Key::Z) || pressed(ctx, M::COMMAND, Key::Y) {
                self.run("edit.redo", json!({}));
            } else if pressed(ctx, M::COMMAND, Key::Z) {
                self.run("edit.undo", json!({}));
            }
        }
    }

    /// Draw one frame of the window. `rs` is the render state of the wgpu backend, used to put
    /// the stage frame in a texture.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: Option<&RenderState>) {
        let ctx = ui.ctx().clone();
        if !self.fonts_installed {
            crate::theme::install_fonts(&ctx);
            // Card text can use symbols the bundled faces lack (arrows, maths); draw a box for
            // those rather than stop. The script-fallback fonts come back with the asset pass.
            ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
            self.fonts_installed = true;
        }
        if self.ui.theme_mode == 2 {
            self.ui.brightness = match ctx.input(|i| i.raw.system_theme) {
                Some(egui::Theme::Dark) => crate::theme::Brightness::Dark,
                _ => crate::theme::Brightness::Light,
            };
        }
        let tokens = if self.ui.brightness == crate::theme::Brightness::Dark { crate::theme::Tokens::dark() } else { crate::theme::Tokens::light() };
        crate::theme::apply(&ctx, &tokens);
        self.present_keys(&ctx);
        self.global_shortcuts(&ctx);
        if let Some(rs) = rs {
            self.upload_stage(rs);
            self.snap_hold(rs);
        }
        if let Some(text) = self.pending_clip.take() {
            ctx.copy_text(text);
        }
        crate::chrome::draw(self, ui);
        crate::toast::show(&mut self.toast, &ctx);
        self.dialogs(&ctx);
    }

    fn upload_stage(&mut self, rs: &RenderState) {
        let Some((_, page)) = self.live else { return };
        if let Some(shared) = self.stage.gpu_frame(page) {
            StageTexture::adopt(&mut self.tex, rs, shared);
            return;
        }
        let dirty = self.stage.take_dirty(page);
        let tex = &mut self.tex;
        self.stage.with_frame(page, &mut |f| {
            let fresh = StageTexture::ensure(tex, rs, f.w, f.h);
            let Some(t) = tex.as_mut() else { return };
            let rect = if fresh { Some([0, 0, f.w, f.h]) } else { dirty };
            if let Some(rect) = rect {
                t.write(rs, f.bgra, rect);
                t.generation = f.generation;
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.recovery_dialog(ctx);
        self.command_search(ctx);
        if let Some(big) = self.big_picture.clone() {
            let mut choice = None;
            egui::Window::new("Large picture").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(
                ctx,
                |ui| {
                    ui.set_max_width(420.0);
                    ui.label(format!("{} is {}.", big.name, big.describe()));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Shrink to 4000 px").clicked() {
                            choice = Some("shrink");
                        }
                        if ui.button("Insert as it is").clicked() {
                            choice = Some("asis");
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some("cancel");
                        }
                    });
                },
            );
            match choice {
                Some("shrink") => {
                    self.big_picture = None;
                    match crate::picture::downscale(&big.bytes) {
                        Some(jpg) => {
                            let stem = big.name.rsplit_once('.').map_or(big.name.as_str(), |(a, _)| a).to_owned();
                            self.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(&jpg), "name": format!("{stem}.jpg") }));
                        }
                        None => {
                            self.toast = Some(Toast::error("This kind of picture cannot be shrunk here. Insert it as it is, or shrink it first."))
                        }
                    }
                }
                Some("asis") => {
                    self.big_picture = None;
                    self.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(&big.bytes), "name": big.name, "as_is": true }));
                }
                Some(_) => self.big_picture = None,
                None => {}
            }
        }
        if let Some(msg) = self.save_error.clone() {
            let changed_on_disk = self.save_conflict.is_some_and(|uid| self.session.active().is_some_and(|d| d.uid == uid));
            let mut then = 0;
            egui::Window::new("Could not save").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(
                ctx,
                |ui| {
                    ui.set_max_width(420.0);
                    ui.label(msg);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if changed_on_disk {
                            if ui.button("Save As").clicked() {
                                then = 1;
                            }
                            if ui.button("Overwrite").clicked() {
                                then = 2;
                            }
                        }
                        if ui.button(if changed_on_disk { "Cancel" } else { "OK" }).clicked() {
                            self.save_error = None;
                        }
                    });
                },
            );
            match then {
                1 => {
                    self.save_error = None;
                    self.save(true);
                }
                2 => {
                    self.save_error = None;
                    if self.run("file.save", json!({ "overwrite": true })).is_some() {
                        self.bars_saved();
                    }
                }
                _ => {}
            }
        }
        if self.dialog != Some(Dialog::Quit) {
            return;
        }
        let name = self.session.documents().iter().find(|d| d.is_dirty()).map(|d| d.title()).unwrap_or_default();
        let mut choice = None;
        egui::Window::new("Unsaved changes").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(
            ctx,
            |ui| {
                ui.label(format!("{name} has changes that are not saved."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some("save");
                    }
                    if ui.button("Don't save").clicked() {
                        choice = Some("discard");
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some("cancel");
                    }
                });
            },
        );
        match choice {
            Some("save") => {
                if !self.commit_burst() {
                    return;
                }
                let n = self.session.documents().len();
                for i in 0..n {
                    self.session.set_active(i);
                    if self.session.active().is_some_and(|d| d.is_dirty()) {
                        self.save(false);
                    }
                }
                if !self.session.documents().iter().any(|d| d.is_dirty()) {
                    self.quit_confirmed = true;
                    self.dialog = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Some("discard") => {
                self.session.discard_recovery();
                self.quit_confirmed = true;
                self.dialog = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some("cancel") => self.dialog = None,
            _ => {}
        }
    }

    /// Pointer and key input over the stage. With nothing selected the stage is
    /// the deck: keys navigate and a click on empty stage advances. Clicking an element selects
    /// it, and Escape or a click on empty stage deselects. `rect` is where the frame is drawn.
    pub(crate) fn forward_input(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, size: StageSize) {
        let Some((uid, page)) = self.live else { return };
        if self.edits_locked() {
            self.play_input(ui, rect, response, size, page);
            return;
        }
        if self.editing.is_some() {
            self.edit_input(ui, rect, size);
            return;
        }
        let to_stage = |p: egui::Pos2| -> (f64, f64) {
            (f64::from((p.x - rect.min.x) / rect.width() * size.w as f32), f64::from((p.y - rect.min.y) / rect.height() * size.h as f32))
        };
        let rects = self.session.document(uid).map(|d| d.live.rects.clone()).unwrap_or_default();
        let selected = self.session.active().is_some_and(|d| !d.selection.targets.is_empty());

        if self.scene_input(ui, rect, response, size) {
            return;
        }
        if self.double_press_edit(ui, rect, response, &to_stage, &rects) {
            return;
        }
        let dims = crate::drag::Dims { w: f64::from(size.w), h: f64::from(size.h) };
        let handle_radius = f64::from(7.0 / (rect.width() / size.w as f32));
        if self.drag_input(ui, response, &to_stage, dims, handle_radius) {
            return;
        }
        if let (Some((r, handles)), Some(p)) = (self.selection_handles(), response.hover_pos()) {
            let (x, y) = to_stage(p);
            if let Some(h) = crate::gesture::hit_handle(r, &handles, x, y, handle_radius) {
                use crate::gesture::Handle as H;
                ui.ctx().set_cursor_icon(match h {
                    H::Left | H::Right => egui::CursorIcon::ResizeHorizontal,
                    H::TopLeft | H::BottomRight => egui::CursorIcon::ResizeNwSe,
                    _ => egui::CursorIcon::ResizeNeSw,
                });
            }
        }

        self.hover = None;
        if let Some(p) = response.hover_pos() {
            let (x, y) = to_stage(p);
            self.hover = Some(bridge::hit_test(&rects, x, y));
            let (xi, yi) = (x.round() as i32, y.round() as i32);
            if self.pointer != Some((xi, yi)) {
                self.pointer = Some((xi, yi));
                self.stage.input(page, StageInput::PointerMove { x: xi, y: yi, left_down: false });
            }
            if matches!(self.hover, Some(Hit::Element(_) | Hit::Control(_))) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else if self.pointer.take().is_some() {
            self.stage.input(page, StageInput::PointerLeave);
        }

        if response.double_clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = to_stage(p);
            if let Hit::Element(lythos_engine::Target::Block { slide, block }) = bridge::hit_test(&rects, x, y) {
                self.begin_edit(slide, block, Some((x.round() as i32, y.round() as i32)));
                // The panel opens on the second press; its release must not count as a click that closes it.
                self.eq.swallow_click = self.eq.latex.is_some();
                return;
            }
        }
        if response.clicked() {
            if std::mem::take(&mut self.eq.swallow_click) {
                // the release of the double-click that opened the panel
            } else if self.eq.latex.is_some() {
                self.close_latex();
            }
        } else if !ui.input(|i| i.pointer.any_down()) {
            self.eq.swallow_click = false;
        }
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = to_stage(p);
            match bridge::hit_test(&rects, x, y) {
                // Editing: the deck's own buttons and a click on empty stage do nothing, so a
                // click never advances the slide. Navigation is by keys, the cards and the timeline.
                Hit::Control(_) => {}
                Hit::Element(t) => {
                    let additive = ui.input(|i| i.modifiers.shift);
                    let mut targets =
                        if additive { self.session.active().map(|d| d.selection.targets.clone()).unwrap_or_default() } else { Vec::new() };
                    if let Some(i) = targets.iter().position(|e| *e == t) {
                        targets.remove(i);
                    } else {
                        targets.push(t);
                    }
                    self.run("select.set", json!({ "targets": targets }));
                }
                Hit::Scene if selected => {
                    self.run("select.clear", json!({}));
                }
                Hit::Scene => {}
            }
        }
        if response.hovered() {
            let d = ui.input(|i| i.smooth_scroll_delta);
            if d != egui::Vec2::ZERO
                && let Some(p) = response.hover_pos()
            {
                let (x, y) = to_stage(p);
                self.stage.input(page, StageInput::Wheel { x: x.round() as i32, y: y.round() as i32, dx: d.x as i32, dy: d.y as i32 });
            }
        }
        // Keys go to the deck unless one of the chrome's own widgets has the keyboard.
        if crate::framework::widget_has_keyboard(ui.ctx()) {
            return;
        }
        if self.present.hold {
            return;
        }
        self.stage_shortcuts(ui, selected);
        self.stage_keys(ui, page, selected, dims);
    }
}

impl LythosApp {
    /// A second press on a text block within a double-click's time and distance begins the edit
    /// there and then, not when the button comes up, so holding it and dragging selects text.
    /// True when it did, and the frame's input is spent.
    fn double_press_edit(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        to_stage: &dyn Fn(egui::Pos2) -> (f64, f64),
        rects: &lythos_engine::Rects,
    ) -> bool {
        if self.drag.is_some() || !response.hovered() || !ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary)) {
            return false;
        }
        let Some(p) = ui.input(|i| i.pointer.press_origin()).filter(|p| rect.contains(*p)) else { return false };
        let (x, y) = to_stage(p);
        let now = std::time::Instant::now();
        let prev = self.press_prev.replace((now, x as f32, y as f32));
        let double =
            prev.is_some_and(|(t, px, py)| now.duration_since(t).as_millis() < 450 && (px - x as f32).abs() < 6.0 && (py - y as f32).abs() < 6.0);
        if !double {
            return false;
        }
        let Hit::Element(lythos_engine::Target::Block { slide, block }) = bridge::hit_test(rects, x, y) else { return false };
        self.press_prev = None;
        let (xi, yi) = (x.round() as i32, y.round() as i32);
        self.begin_edit(slide, block, Some((xi, yi)));
        if self.editing.is_some() {
            self.press_replay = Some(PressReplay { x: xi, y: yi, since: now });
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
        } else {
            // An equation opens its panel instead; the release must not count as a click that closes it.
            self.eq.swallow_click = self.eq.latex.is_some();
        }
        true
    }

    /// A drag or resize in progress or just starting. True when it took the frame's input.
    fn drag_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        to_stage: &dyn Fn(egui::Pos2) -> (f64, f64),
        dims: crate::drag::Dims,
        handle_radius: f64,
    ) -> bool {
        if self.drag.is_none()
            && response.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.begin_drag(to_stage(origin), handle_radius);
        }
        if self.drag.is_none() {
            return false;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel_drag();
            return true;
        }
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let m = ui.input(|i| i.modifiers);
            self.update_drag(to_stage(p), dims, m.shift, m.command || m.ctrl);
        }
        if response.drag_stopped() {
            self.finish_drag(dims);
        }
        self.hover = None;
        true
    }

    /// Clipboard and block shortcuts on the stage.
    fn stage_shortcuts(&mut self, ui: &egui::Ui, selected: bool) {
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        let mut pasted_picture = false;
        for ev in &events {
            match ev {
                egui::Event::Copy => self.copy_selection(ui.ctx(), false),
                egui::Event::Cut => self.copy_selection(ui.ctx(), true),
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command => pasted_picture = self.paste_picture(),
                egui::Event::Paste(t) if !pasted_picture => self.paste_text(t),
                egui::Event::Key { key: egui::Key::D, pressed: true, modifiers, .. } if modifiers.command && selected => {
                    self.run("edit.duplicate", json!({}));
                }
                egui::Event::Key { key: egui::Key::A, pressed: true, modifiers, .. } if modifiers.command => {
                    self.run("edit.select_all", json!({}));
                }
                _ => {}
            }
        }
    }

    /// Go to the first shot of the next (or previous) slide that is not hidden.
    pub fn step_slide(&mut self, delta: i32) {
        let Some(d) = self.session.active() else { return };
        let hidden = |key: &str| d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(key)).and_then(|o| o.hidden).unwrap_or(false);
        let Some(here) = d.live.shots.get(d.live.cur).map(|s| s.card) else { return };
        let target = if delta > 0 {
            d.live.shots.iter().position(|s| s.card > here && !hidden(&s.key))
        } else {
            let card = d.live.shots.iter().filter(|s| s.card < here && !hidden(&s.key)).map(|s| s.card).max();
            card.and_then(|c| d.live.shots.iter().position(|s| s.card == c && !hidden(&s.key)))
        };
        if let Some(shot) = target {
            self.run("nav.goto", json!({ "shot": shot }));
        }
    }

    /// Keys over the stage: navigation goes to the deck; with a selection they nudge, delete,
    /// deselect or begin editing instead.
    fn stage_keys(&mut self, ui: &egui::Ui, page: PageId, selected: bool, dims: crate::drag::Dims) {
        let keys: Vec<(egui::Key, bool)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed, repeat: false, .. } => Some((*key, *pressed)),
                    _ => None,
                })
                .collect()
        });
        if !keys.is_empty() {
            self.page_busy();
        }
        for (key, pressed) in keys {
            let Some(k) = stage_key(key) else { continue };
            // Selected mode: Enter or F2 edits the selected text block instead of advancing.
            if selected
                && pressed
                && matches!(k, StageKey::Enter)
                && let Some(t) = crate::format::text_target(self)
            {
                self.begin_edit(t.slide, t.block, None);
                return;
            }
            if selected {
                // Selected mode: Escape deselects; the arrows will nudge, so they do not navigate.
                match k {
                    StageKey::Escape => {
                        if pressed {
                            self.run("select.clear", json!({}));
                        }
                        continue;
                    }
                    StageKey::Right | StageKey::Left | StageKey::Up | StageKey::Down => {
                        if pressed {
                            let shift = ui.input(|i| i.modifiers.shift);
                            let (dx, dy) = match k {
                                StageKey::Right => (1, 0),
                                StageKey::Left => (-1, 0),
                                StageKey::Up => (0, -1),
                                _ => (0, 1),
                            };
                            self.nudge(dx, dy, shift, dims);
                        }
                        continue;
                    }
                    StageKey::Backspace | StageKey::Delete => {
                        if pressed {
                            self.run("edit.delete", json!({}));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            self.stage.input(page, StageInput::Key { key: k, down: pressed, mods: KeyMods::default() });
        }
    }

    fn edit_clicks(&mut self, x: f32, y: f32, pressed: bool) -> u8 {
        if !pressed {
            return self.last_click.map_or(1, |c| c.count);
        }
        self.commit_burst();
        let now = std::time::Instant::now();
        let count = match self.last_click {
            Some(c) if now.duration_since(c.at).as_millis() < 450 && (c.x - x).abs() < 6.0 && (c.y - y).abs() < 6.0 => c.count % 3 + 1,
            _ => 1,
        };
        self.last_click = Some(LastClick { at: now, x, y, count });
        count
    }

    /// Input while a block is being edited: the browser owns the caret and the text, so pointer
    /// presses, typed text and editing keys go to the page; Escape, or a press outside the block,
    /// ends the edit.
    fn edit_input(&mut self, ui: &egui::Ui, rect: egui::Rect, size: StageSize) {
        let Some((uid, page)) = self.live else { return };
        let Some(ed) = self.editing.clone() else { return };
        if ed.ending.is_some() || self.eq.popover.is_some() {
            return;
        }
        let to_stage =
            |p: egui::Pos2| -> (f32, f32) { ((p.x - rect.min.x) / rect.width() * size.w as f32, (p.y - rect.min.y) / rect.height() * size.h as f32) };
        let block_rect = self.session.document(uid).and_then(|d| d.live.rects.blocks.iter().find(|b| b.index == ed.block).map(|b| b.rect));
        // Let the system's input methods compose into the stage, with their window by the block.
        if let Some(b) = block_rect {
            let sx = rect.width() / size.w as f32;
            let sy = rect.height() / size.h as f32;
            let at = egui::pos2(rect.min.x + b.x as f32 * sx, rect.min.y + b.y as f32 * sy);
            let r = egui::Rect::from_min_size(at, egui::vec2(b.w as f32 * sx, b.h as f32 * sy));
            // Viewport commands wake the window, so they go out only when something changed.
            if self.ime_rect != Some(r) {
                if self.ime_rect.is_none() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::IMEAllowed(true));
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::IMERect(r));
                self.ime_rect = Some(r);
            }
        }
        // The press that began this edit is given to the page once the edit is ready there, as the
        // second click of a double click: the word under it is selected, and a drag extends that.
        if let Some(r) = self.press_replay {
            if r.since.elapsed() < std::time::Duration::from_millis(60) {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(20));
                return;
            }
            self.press_replay = None;
            self.last_click = Some(LastClick { at: std::time::Instant::now(), x: r.x as f32, y: r.y as f32, count: 2 });
            self.stage.input(page, StageInput::PointerButton { x: r.x, y: r.y, down: true, clicks: 2 });
            if ui.input(|i| i.pointer.primary_down()) {
                self.edit_press = true;
            } else {
                self.stage.input(page, StageInput::PointerButton { x: r.x, y: r.y, down: false, clicks: 2 });
            }
        }
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } if rect.contains(pos) || self.edit_press => {
                    let (x, y) = to_stage(pos);
                    let inside = block_rect.is_some_and(|r| r.contains(f64::from(x), f64::from(y)));
                    self.edit_press = pressed && inside;
                    if pressed && !inside {
                        // A press elsewhere finishes the edit, and what it landed on is selected
                        // once the edit is over, so the click is not lost.
                        let hit = self.session.document(uid).map(|d| bridge::hit_test(&d.live.rects, f64::from(x), f64::from(y)));
                        self.after_edit = match hit {
                            Some(Hit::Element(t)) => Some(t),
                            _ => None,
                        };
                        self.end_edit();
                        return;
                    }
                    let clicks = self.edit_clicks(x, y, pressed);
                    self.stage.input(page, StageInput::PointerButton { x: x.round() as i32, y: y.round() as i32, down: pressed, clicks });
                }
                egui::Event::PointerMoved(pos) if rect.contains(pos) || self.edit_press => {
                    let (x, y) = to_stage(pos);
                    let left_down = ui.input(|i| i.pointer.primary_down());
                    self.stage.input(page, StageInput::PointerMove { x: x.round() as i32, y: y.round() as i32, left_down });
                }
                egui::Event::Text(t) => self.stage.input(page, StageInput::Text(t)),
                egui::Event::Ime(egui::ImeEvent::Commit(t)) => self.stage.input(page, StageInput::ImeCommit(t)),
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => self.stage.input(page, StageInput::Preedit(text)),
                egui::Event::Copy => self.stage.send(page, &json!({ "op": "edit.copy" })),
                egui::Event::Cut => self.stage.send(page, &json!({ "op": "edit.cut" })),
                egui::Event::Paste(t) => self.stage.send(page, &json!({ "op": "edit.insert", "text": t })),
                egui::Event::Key { key, pressed, repeat, modifiers, .. } => {
                    if key == egui::Key::Escape {
                        if pressed {
                            self.end_edit();
                            return;
                        }
                        continue;
                    }
                    let cmd = modifiers.command;
                    if cmd && pressed && !repeat {
                        let exec = match key {
                            egui::Key::B => Some("bold"),
                            egui::Key::I => Some("italic"),
                            egui::Key::U => Some("underline"),
                            _ => None,
                        };
                        if key == egui::Key::M {
                            self.open_inline_popover();
                            continue;
                        }
                        if let Some(c) = exec {
                            self.edit_exec(c);
                            continue;
                        }
                        if key == egui::Key::A {
                            self.stage.send(page, &json!({ "op": "edit.selectAll" }));
                            continue;
                        }
                        if key == egui::Key::Z {
                            self.edit_history(modifiers.shift);
                            return;
                        }
                    }
                    if cmd
                        && !matches!(
                            key,
                            egui::Key::ArrowLeft
                                | egui::Key::ArrowRight
                                | egui::Key::ArrowUp
                                | egui::Key::ArrowDown
                                | egui::Key::Backspace
                                | egui::Key::Delete
                        )
                    {
                        continue;
                    }
                    if key == egui::Key::Tab {
                        if pressed {
                            // A box moves between its own texts first; the page answers when it is past the last.
                            if ed.kind == Kind::Html {
                                self.stage.send(page, &json!({ "op": "edit.tab", "forward": !modifiers.shift }));
                            } else {
                                self.edit_neighbour(!modifiers.shift);
                                return;
                            }
                        }
                        continue;
                    }
                    if let Some(k) = stage_key(key) {
                        // Space and letters arrive as text; the rest of the keys are editing keys.
                        if matches!(k, StageKey::Space | StageKey::F) {
                            continue;
                        }
                        let mods = KeyMods { shift: modifiers.shift, ctrl: modifiers.ctrl, alt: modifiers.alt, command: modifiers.command };
                        self.stage.input(page, StageInput::Key { key: k, down: pressed, mods });
                    }
                }
                _ => {}
            }
        }
        // Keep the drag going when the pointer is held while it moves outside the block.
        let dragging = ui.input(|i| i.pointer.primary_down());
        if dragging && let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
            let (x, y) = to_stage(p);
            self.stage.input(page, StageInput::PointerMove { x: x.round() as i32, y: y.round() as i32, left_down: true });
        }
    }
}

fn stage_key(key: egui::Key) -> Option<StageKey> {
    use egui::Key as K;
    Some(match key {
        K::ArrowRight => StageKey::Right,
        K::ArrowLeft => StageKey::Left,
        K::Space => StageKey::Space,
        K::Enter => StageKey::Enter,
        K::F => StageKey::F,
        K::Home => StageKey::Home,
        K::End => StageKey::End,
        K::Escape => StageKey::Escape,
        K::PageDown => StageKey::PageDown,
        K::PageUp => StageKey::PageUp,
        K::Backspace => StageKey::Backspace,
        K::Delete => StageKey::Delete,
        K::ArrowUp => StageKey::Up,
        K::ArrowDown => StageKey::Down,
        K::Tab => StageKey::Tab,
        _ => return None,
    })
}

pub(crate) fn height_over_width(d: Option<&lythos_engine::DocState>) -> f32 {
    let s = d.map_or_else(StageSize::default, stage_size);
    s.h as f32 / s.w as f32
}

/// The stage size of a deck: `stage.json`'s `stage`, else 1600 × 900, at the default scale.
pub fn stage_size(d: &lythos_engine::DocState) -> StageSize {
    let base = StageSize::default();
    match d.stage.as_ref().and_then(|s| s.stage.as_ref()) {
        Some(s) if s.w >= 100.0 && s.h >= 100.0 => StageSize { w: s.w as u32, h: s.h as u32, ..base },
        _ => base,
    }
}

impl LythosApp {
    /// Turn AutoRecover on, writing under the app's data folder, and offer what a previous run left.
    pub fn enable_recovery(&mut self) {
        self.session.recovery = lythos_engine::recovery::Recovery::with_default_dir();
        if let Some(dir) = self.session.recovery.dir.clone() {
            self.recovery_offer = lythos_engine::recovery::list(&dir);
        }
    }

    fn recovery_dialog(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.recovery_offer.first().cloned() else { return };
        let (mut recover, mut discard) = (false, false);
        egui::Window::new("Recover unsaved changes")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!("Lythos closed with unsaved changes to “{}”.", entry.title));
                if let Some(o) = &entry.original {
                    ui.label(egui::RichText::new(format!("It was saved at {o}; saving the recovered deck writes there.")).weak());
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
                self.recovery_offer.remove(0);
            }
        } else if discard {
            lythos_engine::recovery::discard(&entry);
            self.recovery_offer.remove(0);
        }
    }
}

/// Commands that only move around, so they work while the stage is fullscreen.
fn allowed_while_locked(id: &str) -> bool {
    id.starts_with("nav.") || id.starts_with("time.") || id.starts_with("inspect.") || id == "select.clear" || id == "archive.list"
}

impl LythosApp {
    /// Fullscreen is for presenting: nothing on the deck can be changed until it is left.
    pub fn edits_locked(&self) -> bool {
        self.present.show.as_ref().is_some_and(|s| s.fullscreen)
    }

    /// Stage input while fullscreen: the deck as a browser plays it. Clicks and keys go to the
    /// page; nothing is selected, dragged or typed into.
    fn play_input(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, size: StageSize, page: PageId) {
        let to_stage = |p: egui::Pos2| -> (i32, i32) {
            (((p.x - rect.min.x) / rect.width() * size.w as f32).round() as i32, ((p.y - rect.min.y) / rect.height() * size.h as f32).round() as i32)
        };
        if let Some(p) = response.hover_pos() {
            let (x, y) = to_stage(p);
            if self.pointer != Some((x, y)) {
                self.pointer = Some((x, y));
                self.stage.input(page, StageInput::PointerMove { x, y, left_down: false });
            }
        } else if self.pointer.take().is_some() {
            self.stage.input(page, StageInput::PointerLeave);
        }
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = to_stage(p);
            self.stage.input(page, StageInput::Focus(true));
            self.stage.input(page, StageInput::PointerButton { x, y, down: true, clicks: 1 });
            self.stage.input(page, StageInput::PointerButton { x, y, down: false, clicks: 1 });
        }
        if response.hovered() {
            let d = ui.input(|i| i.smooth_scroll_delta);
            if d != egui::Vec2::ZERO
                && let Some(p) = response.hover_pos()
            {
                let (x, y) = to_stage(p);
                self.stage.input(page, StageInput::Wheel { x, y, dx: d.x as i32, dy: d.y as i32 });
            }
        }
        if self.present.hold {
            return;
        }
        let dims = crate::drag::Dims { w: f64::from(size.w), h: f64::from(size.h) };
        self.stage_keys(ui, page, false, dims);
    }
}

impl LythosApp {
    /// Where the pointer is while files are dragged in. The window system sends no moves during a
    /// drag, so the host is asked.
    pub(crate) fn file_pointer(&mut self, ctx: &egui::Context) -> Option<egui::Pos2> {
        let global = self.services.cursor.as_mut().and_then(|f| f());
        let inner = ctx.input(|i| i.viewport().inner_rect);
        match (global, inner) {
            (Some((x, y)), Some(inner)) => {
                let zoom = ctx.zoom_factor();
                Some(egui::pos2(x / zoom - inner.min.x, y / zoom - inner.min.y))
            }
            _ => ctx.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos())),
        }
    }

    /// A file dropped on the window opens as if chosen in File > Open.
    fn open_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        // Files dropped on the chat panel go to the chat, whatever they are.
        let on_chat =
            self.ui.chat_open && !dropped.is_empty() && self.chat.panel_rect.is_some_and(|r| self.file_pointer(ctx).is_some_and(|p| r.contains(p)));
        if on_chat && !dropped.is_empty() {
            self.chat_attach(dropped);
            return;
        }
        for p in dropped {
            let lower = p.to_string_lossy().to_ascii_lowercase();
            if [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e)) && self.session.active().is_some() {
                self.insert_picture_path(&p);
            } else if p.is_dir() || lower.ends_with(".lys") || lower.ends_with(".zip") || lower.ends_with(".html") || lower.ends_with(".htm") {
                self.run("file.open", json!({ "path": p }));
            }
        }
    }
}
