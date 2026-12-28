//! Stage pointer, keyboard, IME, drag and dropped-file input routing.

use std::time::{Duration, Instant};

use lythos_engine::StageDimensions;
use lythos_model::Kind;
use serde_json::json;

use crate::app::LythosApp;
use crate::bridge::{self, Hit, StageCommand};
use crate::documents::{DocumentManager, OpenAction};
use crate::editing::PressReplay;
use crate::stage::{KeyMods, PageId, StageInput, StageKey, StageSize};

/// A gesture and its geometry are only valid on the stage that started it.
#[derive(Default)]
pub(crate) struct StageInteraction {
    pub(crate) hover: Option<Hit>,
    pub(crate) drag: Option<crate::drag::Drag>,
    pub(crate) last_stage: Option<(egui::Rect, StageSize)>,
}

impl LythosApp {
    pub(crate) fn forward_input(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        size: StageSize,
    ) {
        let Some((uid, page)) = self.renderer.live else { return };
        if self.edits_locked() {
            self.play_input(ui, rect, response, size, page);
            return;
        }
        if self.edit.is_active() {
            self.edit_input(ui, rect, size);
            return;
        }
        let to_stage = |p| size.point(rect, p);
        let rects = self.session.document(uid).map(|d| d.live.rects.clone()).unwrap_or_default();
        let selected = self.session.active().is_some_and(|d| !d.selection.targets.is_empty());

        if self.scene_input(ui, rect, response, size) {
            return;
        }
        if self.double_press_edit(ui, rect, response, &to_stage, &rects) {
            return;
        }
        let dims = size.dimensions();
        let handle_radius = f64::from(7.0 / (rect.width() / size.w as f32));
        if self.drag_input(ui, response, &to_stage, dims, handle_radius) {
            return;
        }
        let hover = response.hover_pos().map(to_stage);
        if let (Some((r, handles)), Some((x, y))) = (self.selection_handles(), hover)
            && let Some(h) = crate::gesture::hit_handle(r, handles, x, y, handle_radius)
        {
            use crate::gesture::Handle as H;
            ui.ctx().set_cursor_icon(match h {
                H::Left | H::Right => egui::CursorIcon::ResizeHorizontal,
                H::TopLeft | H::BottomRight => egui::CursorIcon::ResizeNwSe,
                _ => egui::CursorIcon::ResizeNeSw,
            });
        }

        self.renderer.sync_pointer(hover);
        self.interaction.hover = hover.map(|(x, y)| bridge::hit_test(&rects, x, y));
        if matches!(self.interaction.hover, Some(Hit::Element(_) | Hit::Control(_))) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // The second press already opened the equation. The new dock may
        // have moved the stage under the pointer before the button came up.
        if self.eq.swallow_click && !ui.input(|i| i.pointer.primary_down()) {
            self.eq.swallow_click = false;
            return;
        }
        if response.double_clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = to_stage(p);
            if let Hit::Element(lythos_engine::Target::Block { slide, block }) = bridge::hit_test(&rects, x, y) {
                self.begin_edit(slide, block, Some((x.round() as i32, y.round() as i32)));
                return;
            }
        }
        if response.clicked() && self.eq.latex.is_some() {
            self.close_latex();
        }
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = to_stage(p);
            match bridge::hit_test(&rects, x, y) {
                // Ignore the deck’s navigation buttons while editing.
                Hit::Control(_) => {}
                Hit::Element(t) => {
                    let additive = ui.input(|i| i.modifiers.shift);
                    let mut targets = if additive {
                        self.session.active().map(|d| d.selection.targets.clone()).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    if let Some(i) = targets.iter().position(|e| *e == t) {
                        targets.remove(i);
                    } else {
                        targets.push(t);
                    }
                    self.select(targets);
                }
                Hit::Scene if selected => {
                    self.run("select.clear", json!({}));
                }
                Hit::Scene => {}
            }
        }
        self.renderer.scroll(ui.input(|i| i.smooth_scroll_delta));
        if crate::framework::widget_has_keyboard(ui.ctx()) {
            return;
        }
        self.stage_keys(ui, page, selected);
    }

    /// Start on the second press so the user can drag to extend the selection.
    fn double_press_edit(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        to_stage: &dyn Fn(egui::Pos2) -> (f64, f64),
        rects: &lythos_engine::Rects,
    ) -> bool {
        if self.interaction.drag.is_some()
            || !response.hovered()
            || !ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary))
        {
            return false;
        }
        let Some(p) = ui.input(|i| i.pointer.press_origin()).filter(|p| rect.contains(*p)) else {
            return false;
        };
        let (x, y) = to_stage(p);
        let now = Instant::now();
        if !self.edit.detect_double_press(x as f32, y as f32, now) {
            return false;
        }
        let Hit::Element(lythos_engine::Target::Block { slide, block }) = bridge::hit_test(rects, x, y) else {
            return false;
        };
        let (xi, yi) = (x.round() as i32, y.round() as i32);
        self.begin_edit(slide, block, Some((xi, yi)));
        if self.edit.is_active() {
            self.edit.press_replay = Some(PressReplay { x: xi, y: yi, since: now });
            ui.ctx().request_repaint_after(Duration::from_millis(30));
        } else {
            // An equation opens its panel instead; the release must not count as a click that closes it.
            self.eq.swallow_click = self.eq.latex.is_some();
        }
        true
    }

    fn drag_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        to_stage: &dyn Fn(egui::Pos2) -> (f64, f64),
        dims: StageDimensions,
        handle_radius: f64,
    ) -> bool {
        if self.interaction.drag.is_none()
            && response.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.begin_drag(to_stage(origin), handle_radius);
        }
        if self.interaction.drag.is_none() {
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
        self.interaction.hover = None;
        true
    }

    fn stage_shortcuts(&mut self, events: &[egui::Event], selected: bool) {
        let mut pasted_picture = false;
        for ev in events {
            match ev {
                egui::Event::Copy => self.run_command("edit.copy"),
                egui::Event::Cut => self.run_command("edit.cut"),
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command => {
                    pasted_picture = self.paste_picture()
                }
                egui::Event::Paste(t) if !pasted_picture => self.paste_text(t),
                egui::Event::Key { key: egui::Key::D, pressed: true, modifiers, .. }
                    if modifiers.command && selected =>
                {
                    self.run("edit.duplicate", json!({}));
                }
                egui::Event::Key { key: egui::Key::A, pressed: true, modifiers, .. } if modifiers.command => {
                    self.run("edit.select_all", json!({}));
                }
                _ => {}
            }
        }
    }

    pub fn step_slide(&mut self, delta: i32) {
        let Some(d) = self.session.active() else { return };
        let Some(here) = d.live.current().map(|s| s.card) else {
            return;
        };
        let target = if delta > 0 {
            d.visible_shots().find(|(_, s)| s.card > here)
        } else {
            let card = d.visible_shots().filter(|(_, s)| s.card < here).map(|(_, s)| s.card).max();
            card.and_then(|c| d.visible_shots().find(|(_, s)| s.card == c))
        };
        if let Some((shot, _)) = target {
            self.goto_shot(shot, true);
        }
    }

    fn stage_keys(&mut self, ui: &egui::Ui, page: PageId, selected: bool) {
        if self.present.hold {
            return;
        }
        let events = ui.input(|i| i.events.clone());
        if !self.edits_locked() {
            self.stage_shortcuts(&events, selected);
        }
        for ev in events {
            let egui::Event::Key { key, pressed, repeat: false, modifiers, .. } = ev else { continue };
            if modifiers.command || modifiers.ctrl || modifiers.alt {
                continue;
            }
            let Some(k) = stage_key(key) else { continue };
            self.renderer.mark_busy(Instant::now());
            if selected
                && pressed
                && matches!(k, StageKey::Enter)
                && let Some(t) = self.selected_block()
            {
                self.begin_edit(t.slide, t.block, None);
                return;
            }
            if selected {
                match k {
                    StageKey::Escape => {
                        if pressed {
                            self.run("select.clear", json!({}));
                        }
                        continue;
                    }
                    StageKey::Right | StageKey::Left | StageKey::Up | StageKey::Down => {
                        if pressed {
                            let (dx, dy) = match k {
                                StageKey::Right => (1, 0),
                                StageKey::Left => (-1, 0),
                                StageKey::Up => (0, -1),
                                _ => (0, 1),
                            };
                            self.nudge(dx, dy, modifiers.shift);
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
            let mods = KeyMods { shift: modifiers.shift, ..KeyMods::default() };
            self.renderer.host.input(page, StageInput::Key { key: k, down: pressed, mods });
        }
    }

    fn edit_input(&mut self, ui: &egui::Ui, rect: egui::Rect, size: StageSize) {
        let Some((uid, page)) = self.renderer.live else { return };
        let Some(ed) = &self.edit.active else { return };
        let kind = ed.kind;
        if ed.is_ending() || self.eq.popover.is_some() {
            return;
        }
        let to_stage = |p| size.point(rect, p);
        let block_rect =
            self.session.document(uid).and_then(|d| d.live.rects.block(ed.slide, ed.block).map(|b| b.rect));
        if let Some(b) = block_rect {
            let sx = rect.width() / size.w as f32;
            let sy = rect.height() / size.h as f32;
            let at = egui::pos2(rect.min.x + b.x as f32 * sx, rect.min.y + b.y as f32 * sy);
            let r = egui::Rect::from_min_size(at, egui::vec2(b.w as f32 * sx, b.h as f32 * sy));
            // Viewport commands wake the window, so they go out only when something changed.
            if self.edit.ime_rect != Some(r) {
                if self.edit.ime_rect.is_none() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::IMEAllowed(true));
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::IMERect(r));
                self.edit.ime_rect = Some(r);
            }
        }
        if let Some(r) = self.edit.press_replay {
            if r.since.elapsed() < Duration::from_millis(60) {
                ui.ctx().request_repaint_after(Duration::from_millis(20));
                return;
            }
            self.edit.press_replay = None;
            self.edit.seed_replay_click(r.x as f32, r.y as f32, Instant::now());
            self.renderer.host.input(page, StageInput::PointerButton { x: r.x, y: r.y, down: true, clicks: 2 });
            if ui.input(|i| i.pointer.primary_down()) {
                self.edit.edit_press = true;
            } else {
                self.renderer
                    .host
                    .input(page, StageInput::PointerButton { x: r.x, y: r.y, down: false, clicks: 2 });
            }
        }
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        for ev in events {
            match ev {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. }
                    if rect.contains(pos) || self.edit.edit_press =>
                {
                    let (x, y) = to_stage(pos);
                    let inside = block_rect.is_some_and(|r| r.contains(x, y));
                    self.edit.edit_press = pressed && inside;
                    if pressed && !inside {
                        let hit = self.session.document(uid).map(|d| bridge::hit_test(&d.live.rects, x, y));
                        self.edit.after_edit = match hit {
                            Some(Hit::Element(t)) => Some(t),
                            _ => None,
                        };
                        self.end_edit();
                        return;
                    }
                    let (clicks, should_commit) =
                        self.edit.record_click(x as f32, y as f32, pressed, Instant::now());
                    if should_commit {
                        self.commit_burst();
                    }
                    self.renderer.host.input(
                        page,
                        StageInput::PointerButton {
                            x: x.round() as i32,
                            y: y.round() as i32,
                            down: pressed,
                            clicks,
                        },
                    );
                }
                egui::Event::PointerMoved(pos) if rect.contains(pos) || self.edit.edit_press => {
                    let (x, y) = to_stage(pos);
                    let left_down = ui.input(|i| i.pointer.primary_down());
                    self.renderer.host.input(
                        page,
                        StageInput::PointerMove { x: x.round() as i32, y: y.round() as i32, left_down },
                    );
                }
                egui::Event::Text(t) => self.renderer.host.input(page, StageInput::Text(t)),
                egui::Event::Ime(egui::ImeEvent::Commit(t)) => {
                    self.renderer.host.input(page, StageInput::ImeCommit(t))
                }
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    self.renderer.host.input(page, StageInput::Preedit(text))
                }
                egui::Event::Copy => self.renderer.host.send(page, &StageCommand::EditCopy),
                egui::Event::Cut => self.renderer.host.send(page, &StageCommand::EditCut),
                egui::Event::Paste(t) => self.renderer.host.send(page, &StageCommand::EditInsert { text: &t }),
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
                            self.renderer.host.send(page, &StageCommand::EditSelectAll);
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
                            if kind == Kind::Html {
                                self.renderer
                                    .host
                                    .send(page, &StageCommand::EditTab { forward: !modifiers.shift });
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
                        let mods = KeyMods {
                            shift: modifiers.shift,
                            ctrl: modifiers.ctrl,
                            alt: modifiers.alt,
                            command: modifiers.command,
                        };
                        self.renderer.host.input(page, StageInput::Key { key: k, down: pressed, mods });
                    }
                }
                _ => {}
            }
        }
        let dragging = ui.input(|i| i.pointer.primary_down());
        if dragging && let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
            let (x, y) = to_stage(p);
            self.renderer.host.input(
                page,
                StageInput::PointerMove { x: x.round() as i32, y: y.round() as i32, left_down: true },
            );
        }
    }

    fn play_input(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        size: StageSize,
        page: PageId,
    ) {
        self.renderer.sync_pointer(response.hover_pos().map(|p| size.point(rect, p)));
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            let (x, y) = size.point(rect, p);
            let (x, y) = (x.round() as i32, y.round() as i32);
            self.renderer.host.input(page, StageInput::Focus(true));
            self.renderer.host.input(page, StageInput::PointerButton { x, y, down: true, clicks: 1 });
            self.renderer.host.input(page, StageInput::PointerButton { x, y, down: false, clicks: 1 });
        }
        self.renderer.scroll(ui.input(|i| i.smooth_scroll_delta));
        self.stage_keys(ui, page, false);
    }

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

    pub(crate) fn open_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<std::path::PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        // Files dropped on the chat panel go to the chat, whatever they are.
        let on_chat = self.ui.chat_open
            && !dropped.is_empty()
            && self.chat.panel_rect.is_some_and(|r| self.file_pointer(ctx).is_some_and(|p| r.contains(p)));
        if on_chat && !dropped.is_empty() {
            self.chat_attach(dropped);
            return;
        }
        for p in dropped {
            match DocumentManager::classify_open_path(&p, self.session.active().is_some()) {
                OpenAction::InsertPicture => self.insert_picture_path(&p),
                OpenAction::OpenDeck if DocumentManager::is_openable_drop(&p) => {
                    self.run("file.open", json!({ "path": p }));
                }
                OpenAction::OpenDeck => {}
            }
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
