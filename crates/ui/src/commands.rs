//! One command boundary for keyboard, menu, palette and programmatic UI actions.
//! The engine owns document capabilities. The UI adds focus, draft and fullscreen rules.

use lythos_engine::cmd::nav::{GoTo, SelectTargets, ShotRef};
use lythos_engine::{CommandSpec, Session, Target};
use serde_json::{Value, json};

use crate::{LythosApp, toast::Toast};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Intent {
    Save,
    Switch,
    Close,
    History,
    Slides,
    Insert,
    Navigate,
    Export,
    View,
    Edit,
}

impl Intent {
    fn for_command(id: &str) -> Self {
        match id {
            "file.save" | "file.save_as" => Self::Save,
            "file.new" | "file.open" | "file.recover" => Self::Switch,
            "file.close" => Self::Close,
            "edit.undo" | "edit.redo" => Self::History,
            "shot.set" => Self::Edit,
            _ if id.starts_with("shot.") => Self::Slides,
            _ if id.starts_with("insert.") || id == "block.insert" => Self::Insert,
            "select.clear" | "archive.list" => Self::View,
            _ if id.starts_with("nav.") => Self::Navigate,
            _ if id.starts_with("export.") => Self::Export,
            _ if id.starts_with("inspect.") || id.starts_with("time.") => Self::View,
            _ => Self::Edit,
        }
    }

    fn allowed(self, fullscreen: bool) -> bool {
        !fullscreen || matches!(self, Self::Navigate | Self::View)
    }

    fn commits_drafts(self) -> bool {
        !matches!(self, Self::View | Self::Edit)
    }
}

/// Focused pane fields commit on blur. Never replay a delayed keystroke in another tab.
pub(crate) struct DeferredCommand {
    id: &'static str,
    uid: u64,
    frames: u8,
}

impl LythosApp {
    // Text and equations commit before a transition. Code stays private until Apply.
    pub(crate) fn commit_drafts(&mut self) -> bool {
        self.commit_burst() && self.commit_equation()
    }

    pub(crate) fn document_dirty(&self, doc: &lythos_engine::DocState) -> bool {
        doc.is_dirty() || self.code.dirty(doc)
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.edit.has_unsaved_draft()
            || self.eq.has_draft()
            || self.session.active().is_some_and(|d| self.document_dirty(d))
    }

    pub(crate) fn can_offer(&self, spec: &CommandSpec) -> bool {
        Intent::for_command(spec.id).allowed(self.edits_locked()) && spec.check_enabled(&self.session).is_ok()
    }

    pub(crate) fn command_enabled(&self, id: &str) -> bool {
        lythos_engine::find_command(id).is_some_and(|spec| self.can_offer(spec))
    }

    pub(crate) fn prepare_command(&mut self, intent: Intent) -> bool {
        if !intent.allowed(self.edits_locked()) {
            let msg = "Editing is off while the stage is fullscreen. Press Esc to leave.".to_owned();
            self.errors.push(msg.clone());
            self.toast = Some(Toast::info(msg));
            return false;
        }
        if intent == Intent::Save {
            self.docs.clear_save_state();
        }
        if intent.commits_drafts() && !self.commit_drafts() {
            if intent == Intent::Save {
                self.docs.save_error = self.errors.last().cloned();
            }
            return false;
        }
        if self.edit.is_active()
            && matches!(intent, Intent::History | Intent::Slides | Intent::Insert | Intent::Navigate)
        {
            self.end_edit();
        }
        match intent {
            Intent::History if self.edit.is_active() => self.finish_edit(),
            Intent::Navigate => self.scene.cancel_frame(),
            Intent::Save => self.stash_thumbs(),
            Intent::Close => return self.ready_to_close(),
            _ => {}
        }
        true
    }

    pub fn run(&mut self, id: &str, params: Value) -> Option<Value> {
        self.execute_ui(id, |s| s.execute(id, &params))
    }

    pub fn run_typed<T: lythos_engine::Command>(&mut self, command: T) -> Option<Value> {
        self.execute_ui(T::ID, |s| {
            let ctx = s.doc()?.context();
            s.execute_typed(ctx, command)
        })
    }

    pub(crate) fn goto_shot(&mut self, shot: usize, travel: bool) -> bool {
        self.run_typed(GoTo { shot: ShotRef::Index(shot), travel }).is_some()
    }

    pub(crate) fn select(&mut self, targets: impl Into<Vec<Target>>) {
        self.run_typed(SelectTargets { targets: targets.into() });
    }

    fn execute_ui(
        &mut self,
        id: &str,
        run: impl FnOnce(&mut Session) -> lythos_engine::Result<Value>,
    ) -> Option<Value> {
        let intent = Intent::for_command(id);
        if !self.prepare_command(intent) {
            return None;
        }
        match run(&mut self.session) {
            Ok(v) => {
                if intent == Intent::Slides {
                    self.after_slides(id, &v);
                }
                Some(v)
            }
            Err(e) => {
                if intent == Intent::Save
                    && let Some(doc) = self.session.active()
                {
                    self.report_save_error(doc.uid, e);
                } else {
                    let msg = e.to_string();
                    self.errors.push(msg.clone());
                    self.toast = Some(Toast::error(msg));
                }
                None
            }
        }
    }

    fn palette_matches(&self, text: &str) -> Vec<&'static CommandSpec> {
        let q = text.trim().to_lowercase();
        let mut v: Vec<_> = lythos_engine::command_specs()
            .iter()
            .filter(|c| {
                self.can_offer(c)
                    && (!c.needs_arguments() || matches!(c.id, "file.open" | "file.save_as"))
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

    pub(crate) fn command_search(&mut self, ctx: &egui::Context) {
        let Some(mut text) = self.palette.take() else { return };
        let matches = self.palette_matches(&text);
        let mut chosen = None;
        let mut close = false;
        egui::Window::new("Command search")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
            .fixed_size(egui::vec2(460.0, 0.0))
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text("Search commands")
                        .desired_width(f32::INFINITY),
                );
                r.request_focus();
                if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    chosen = matches.first().map(|c| c.id);
                    close = true;
                }
                ui.add_space(4.0);
                for c in &matches {
                    let keys = c.shortcut.map_or(String::new(), |k| format!("   {k}"));
                    if ui.button(format!("{}{keys}", c.label)).clicked() {
                        chosen = Some(c.id);
                        close = true;
                    }
                }
            });
        self.palette = (!close).then_some(text);
        if let Some(id) = chosen {
            self.run_command(id);
        }
    }

    pub(crate) fn run_on_block(&mut self, id: &str, mut params: Value) {
        if !self.edit.is_active()
            && let Some(t) = self.selected_block()
        {
            params["target"] = json!({ "slide": t.slide, "block": t.block });
            self.run(id, params);
        }
    }

    pub fn run_command(&mut self, id: &str) {
        match id {
            "file.save" | "file.save_as" => {
                self.request_save(id == "file.save_as");
            }
            "file.open" => self.open_with_picker(),
            _ if lythos_engine::cmd::block::inline_tag(id).is_some() => {
                if self.edit.is_active() {
                    self.edit_exec(&id["format.".len()..]);
                } else {
                    self.run_on_block(id, json!({}));
                }
            }
            "format.maths" if self.edit.is_active() => self.open_inline_popover(),
            _ if id.starts_with("format.") || id.starts_with("align.") => {
                if self.edit.is_active() {
                    // These change the whole block: hand over what was typed first.
                    if !self.commit_burst() {
                        return;
                    }
                    self.end_edit();
                }
                if self.session.active().is_some_and(|d| d.selection.targets.is_empty()) {
                    return;
                }
                if let Some(value) = id.strip_prefix("align.") {
                    self.run("format.align", json!({ "value": value }));
                } else {
                    self.run(id, json!({}));
                }
            }
            "shot.new" => self.new_slide("content"),
            "edit.copy" | "edit.cut" | "shot.copy" | "shot.cut" => {
                let result = if id.starts_with("shot.") {
                    self.slide_command(id)
                } else if self.session.active().is_some_and(|d| !d.selection.targets.is_empty()) {
                    self.run(id, json!({}))
                } else {
                    return;
                };
                if let Some(mut out) = result
                    && let Value::String(text) = out["text"].take()
                {
                    self.edit.pending_clip = Some(text);
                }
            }
            "shot.duplicate" | "shot.hide" | "shot.join" | "shot.delete" => {
                self.slide_command(id);
            }
            "shot.paste" => self.paste_slides(None),
            "insert.text" => {
                self.run(id, json!({ "kind": "text", "free": true }));
            }
            "insert.picture" => self.insert_picture_file(),
            "insert.box" => self.ui.gallery_open = true,
            "insert.link" => self.ui.link = Some(String::new()),
            "insert.equation" => self.insert_equation(),
            _ => {
                self.run(id, json!({}));
            }
        }
    }

    pub fn global_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers as M};
        if self.docs.dialog.is_some() || self.docs.save_error.is_some() {
            return;
        }
        if self.palette.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.palette = None;
            }
            return;
        }
        let pressed = |m: M, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if let Some(mut pending) = self.docs.deferred.take()
            && self.session.active().is_some_and(|d| d.uid == pending.uid)
        {
            if pending.frames == 0 {
                self.run_command(pending.id);
            } else {
                pending.frames -= 1;
                self.docs.deferred = Some(pending);
                ctx.request_repaint();
            }
        }
        // Deferred file commands still advance on frames without keyboard input.
        if !ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))) {
            return;
        }
        let triggered =
            |id: &str| crate::menu::binding(id).is_some_and(|key| ctx.input_mut(|i| i.consume_shortcut(&key)));
        if triggered("command.search") {
            self.palette = Some(String::new());
        }
        if let Some(id) = crate::menu::FILE_SHORTCUTS.into_iter().find(|id| triggered(id)) {
            if let Some(focus) = ctx.memory(|m| m.focused())
                && let Some(doc) = self.session.active()
            {
                // LaTeX commits through the typesetter, independently of focus.
                if focus != crate::equation::latex_source_id() {
                    ctx.memory_mut(|m| m.surrender_focus(focus));
                }
                self.docs.deferred = Some(DeferredCommand { id, uid: doc.uid, frames: 2 });
                ctx.request_repaint();
            } else {
                self.run_command(id);
            }
        }
        // Undo and redo belong to the text being typed while there is some; the page keeps its own.
        let typing = self.edit.is_active() || ctx.egui_wants_keyboard_input();
        let selected = self.session.active().is_none_or(|d| !d.selection.targets.is_empty());
        if !typing && !selected && !self.presenting() && !self.scene.camera && !self.list_has_keys(ctx) {
            if pressed(M::NONE, Key::ArrowRight) || pressed(M::NONE, Key::ArrowDown) {
                self.step_slide(1);
            } else if pressed(M::NONE, Key::ArrowLeft) || pressed(M::NONE, Key::ArrowUp) {
                self.step_slide(-1);
            }
        }
        if !typing {
            if triggered("edit.redo") || pressed(M::COMMAND, Key::Y) {
                self.run_command("edit.redo");
            } else if triggered("edit.undo") {
                self.run_command("edit.undo");
            }
        }
    }
}
