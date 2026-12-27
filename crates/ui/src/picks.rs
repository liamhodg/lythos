//! The slide list's selection and keys (the thumbnail pane and the sorter): several slides picked
//! with Shift or Cmd/Ctrl, then cut, copied, pasted, duplicated, hidden, moved or deleted together.
//!
//! A card is picked, not a shot. The picks count only while the current slide is among them, so
//! going elsewhere (the timeline, the menu) leaves just the slide showing selected.

use egui::{Event, Key, Modifiers};
use lythos_engine::{ShotInfo, SlideClip};
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::state::ViewMode;

/// The first shot of every card.
fn heads(shots: &[ShotInfo]) -> Vec<usize> {
    (0..shots.len()).filter(|&i| i == 0 || !shots[i].same).collect()
}

/// Which card, counting from 0, shot `i` belongs to.
fn card_at(heads: &[usize], i: usize) -> usize {
    heads.iter().rposition(|&h| h <= i).unwrap_or(0)
}

impl LythosApp {
    /// The shots, and the one last gone to: what was clicked counts at once, before the page has
    /// reported that it is there.
    fn listed(&self) -> (Vec<ShotInfo>, usize) {
        let Some(d) = self.session.active() else { return Default::default() };
        (d.live.shots.clone(), d.selection.shot.min(d.live.shots.len().saturating_sub(1)))
    }

    /// The picked cards, as positions among the cards, in order.
    pub(crate) fn picked_cards(&self) -> Vec<usize> {
        let (shots, cur) = self.listed();
        if shots.is_empty() {
            return Vec::new();
        }
        let heads = heads(&shots);
        let here = card_at(&heads, cur);
        let mut out: Vec<usize> = self.ui.picks.iter().filter_map(|k| heads.iter().position(|&h| shots[h].key == *k)).collect();
        out.sort_unstable();
        out.dedup();
        if out.contains(&here) { out } else { vec![here] }
    }

    /// The first shot's key of every picked card.
    pub fn picked_slide_keys(&self) -> Vec<String> {
        let (shots, _) = self.listed();
        let heads = heads(&shots);
        self.picked_cards().into_iter().filter_map(|c| heads.get(c).map(|&h| shots[h].key.clone())).collect()
    }

    fn set_picks(&mut self, cards: &[usize]) {
        let (shots, _) = self.listed();
        let heads = heads(&shots);
        self.ui.picks = cards.iter().filter_map(|&c| heads.get(c).map(|&h| shots[h].key.clone())).collect();
    }

    fn show_shot(&mut self, shot: usize) {
        self.run("nav.goto", json!({ "shot": shot, "travel": false }));
    }

    /// Something chosen from a slide's right-click menu.
    pub(crate) fn slide_menu_action(&mut self, ctx: &egui::Context, id: &str) {
        match id {
            "cut" => self.copy_slides(ctx, true),
            "copy" => self.copy_slides(ctx, false),
            "paste" => self.paste_slides(None),
            _ => self.slide_command(id),
        }
    }

    /// Pick from the card the range started at through shot `shot`, and show it.
    fn pick_through(&mut self, shot: usize) {
        let (shots, cur) = self.listed();
        let heads = heads(&shots);
        // The anchor holds only while there is a range growing from it.
        let anchor = self
            .ui
            .pick_anchor
            .as_ref()
            .filter(|_| self.ui.picks.len() > 1)
            .and_then(|k| heads.iter().position(|&h| shots[h].key == *k))
            .unwrap_or_else(|| card_at(&heads, cur));
        self.ui.pick_anchor = heads.get(anchor).map(|&h| shots[h].key.clone());
        let to = card_at(&heads, shot);
        self.show_shot(shot);
        let range: Vec<usize> = (anchor.min(to)..=anchor.max(to)).collect();
        self.set_picks(&range);
    }

    /// A click on shot `i` in a list: alone, with Shift for a range, with Cmd or Ctrl to add or
    /// take away one.
    pub(crate) fn pick_click(&mut self, i: usize, m: Modifiers, travel: bool) {
        if !self.commit_drafts() {
            return;
        }
        self.end_edit();
        let (shots, _) = self.listed();
        let heads = heads(&shots);
        let card = card_at(&heads, i);
        if m.shift {
            self.pick_through(i);
        } else if m.command || m.ctrl {
            let mut cards = self.picked_cards();
            if let Some(at) = cards.iter().position(|&c| c == card) {
                if cards.len() == 1 {
                    return;
                }
                cards.remove(at);
                // The slide showing is always one of the picked ones.
                if let Some(&next) = cards.iter().find(|&&c| c > card).or_else(|| cards.last()) {
                    self.show_shot(heads[next]);
                }
            } else {
                cards.push(card);
                self.show_shot(i);
            }
            self.set_picks(&cards);
            self.ui.pick_anchor = shots.get(i).map(|s| s.key.clone());
        } else {
            self.run("nav.goto", json!({ "shot": i, "travel": travel }));
            self.set_picks(&[card]);
            self.ui.pick_anchor = heads.get(card).map(|&h| shots[h].key.clone());
        }
    }

    /// Move the slide showing by the arrow keys; `extend` takes whole cards into the selection.
    fn pick_step(&mut self, delta: isize, extend: bool) {
        let (shots, cur) = self.listed();
        if shots.is_empty() {
            return;
        }
        let last = shots.len() - 1;
        if extend {
            let heads = heads(&shots);
            let card = card_at(&heads, cur).saturating_add_signed(delta).min(heads.len() - 1);
            self.pick_through(heads[card]);
        } else {
            let to = cur.saturating_add_signed(delta).min(last);
            self.pick_click(to, Modifiers::NONE, false);
        }
    }

    /// Run `shot.delete`, `shot.hide`, `shot.duplicate` or `shot.join` on the picked slides.
    pub(crate) fn slide_command(&mut self, id: &str) {
        let keys = self.picked_slide_keys();
        if keys.is_empty() {
            return;
        }
        if !self.commit_drafts() {
            return;
        }
        self.end_edit();
        let params = if id == "shot.join" { json!({ "key": keys[0] }) } else { json!({ "keys": keys }) };
        let out = self.run(id, params);
        self.after_slides(id, out);
    }

    fn after_slides(&mut self, id: &str, out: Option<Value>) {
        let Some(out) = out else { return };
        // What was just made is what is selected.
        if matches!(id, "shot.duplicate" | "shot.paste") {
            self.ui.picks = out["keys"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(str::to_owned)).collect();
        } else if matches!(id, "shot.delete" | "shot.cut") {
            self.ui.picks.clear();
        }
        self.thumbs_follow();
    }

    /// Copy or cut the picked slides, onto the app's clipboard and as text onto the system's.
    pub(crate) fn copy_slides(&mut self, ctx: &egui::Context, cut: bool) {
        let keys = self.picked_slide_keys();
        if keys.is_empty() {
            return;
        }
        if !self.commit_drafts() {
            return;
        }
        self.end_edit();
        let id = if cut { "shot.cut" } else { "shot.copy" };
        let out = self.run(id, json!({ "keys": keys }));
        if let Some(t) = out.as_ref().and_then(|o| o["text"].as_str()) {
            ctx.copy_text(t.to_owned());
        }
        self.after_slides(id, out);
    }

    /// Paste slides after the picked ones. Copied blocks go onto the slide showing instead.
    pub(crate) fn paste_slides(&mut self, text: Option<&str>) {
        let ours = text.is_some_and(|t| SlideClip::from_text(t).is_some());
        if let Some(t) = text.filter(|t| !ours && lythos_engine::BlockClip::from_text(t).is_some()) {
            self.paste_text(t);
            return;
        }
        if !ours && self.session.slide_clipboard.is_none() {
            return;
        }
        let Some(after) = self.picked_slide_keys().pop() else { return };
        if !self.commit_drafts() {
            return;
        }
        self.end_edit();
        let params = match text.filter(|_| ours) {
            Some(t) => json!({ "text": t, "after": after }),
            None => json!({ "after": after }),
        };
        let out = self.run("shot.paste", params);
        self.after_slides("shot.paste", out);
    }

    /// Move the picked cards so that they land before the card now at `before`.
    pub(crate) fn move_picked(&mut self, before: usize) {
        let cards = self.picked_cards();
        let to = before - cards.iter().filter(|&&c| c < before).count();
        let keys = self.picked_slide_keys();
        if !self.commit_drafts() {
            return;
        }
        self.end_edit();
        self.run("shot.move", json!({ "keys": keys, "to": to }));
        self.ui.picks = keys;
        self.thumbs_follow();
    }

    /// Whether the keyboard belongs to a list of slides.
    pub(crate) fn list_has_keys(&self, ctx: &egui::Context) -> bool {
        (self.ui.view == ViewMode::Sorter || (self.ui.view == ViewMode::Normal && self.ui.show_thumbs && self.ui.pane_focus))
            && self.editing.is_none()
            && !self.ui.backstage
            && !self.presenting()
            && !self.scene.camera
            && self.palette.is_none()
            && !crate::framework::widget_has_keyboard(ctx)
    }

    /// The keys of a slide list; `cols` is how many slides make a row. What is handled here goes
    /// no further.
    pub(crate) fn list_keys(&mut self, ui: &egui::Ui, cols: usize) {
        if !self.list_has_keys(ui.ctx()) {
            return;
        }
        let sorter = self.ui.view == ViewMode::Sorter;
        let events = ui.input(|i| i.events.clone());
        let mut taken = vec![false; events.len()];
        for (n, ev) in events.iter().enumerate() {
            taken[n] = true;
            match ev {
                Event::Copy => self.copy_slides(ui.ctx(), false),
                Event::Cut => self.copy_slides(ui.ctx(), true),
                Event::Paste(t) => self.paste_slides(Some(t)),
                Event::Key { key, pressed, modifiers: m, .. } => {
                    let (shots, cur) = self.listed();
                    let heads = heads(&shots);
                    let cmd = m.command || m.ctrl;
                    let row = cols.max(1) as isize;
                    let step = match key {
                        Key::ArrowLeft => Some(-1),
                        Key::ArrowRight => Some(1),
                        Key::ArrowUp => Some(-row),
                        Key::ArrowDown => Some(row),
                        Key::Home => Some(-(shots.len() as isize)),
                        Key::End => Some(shots.len() as isize),
                        _ => None,
                    };
                    if let Some(step) = step {
                        if !*pressed {
                        } else if cmd {
                            // Cmd or Ctrl with an arrow carries the picked slides; with Shift, to the end.
                            let cards = self.picked_cards();
                            let (Some(&first), Some(&last)) = (cards.first(), cards.last()) else { continue };
                            let before = match (step < 0, m.shift) {
                                (true, false) => first.saturating_sub(1),
                                (true, true) => 0,
                                (false, false) => (last + 2).min(heads.len()),
                                (false, true) => heads.len(),
                            };
                            self.move_picked(before);
                        } else if !shots.is_empty() {
                            self.pick_step(step, m.shift);
                        }
                        continue;
                    }
                    match key {
                        Key::Delete | Key::Backspace => {
                            if *pressed {
                                self.slide_command("shot.delete");
                            }
                        }
                        Key::Enter => {
                            if !*pressed {
                            } else if sorter {
                                self.show_shot(cur);
                                self.ui.view = ViewMode::Normal;
                            } else {
                                self.new_slide("content");
                                self.ui.picks.clear();
                            }
                        }
                        Key::D if cmd => {
                            if *pressed {
                                self.slide_command("shot.duplicate");
                            }
                        }
                        Key::A if cmd => {
                            if *pressed {
                                let all: Vec<usize> = (0..heads.len()).collect();
                                self.set_picks(&all);
                            }
                        }
                        // On a Mac, Ctrl does what Cmd does; elsewhere these arrive as the events above.
                        Key::C | Key::X | Key::V if m.ctrl && !m.command => {
                            if *pressed {
                                match key {
                                    Key::V => self.paste_slides(None),
                                    k => self.copy_slides(ui.ctx(), *k == Key::X),
                                }
                            }
                        }
                        _ => taken[n] = false,
                    }
                }
                _ => taken[n] = false,
            }
        }
        if taken.contains(&true) {
            let mut n = 0;
            ui.input_mut(|i| {
                i.events.retain(|_| {
                    let keep = !taken.get(n).copied().unwrap_or(false);
                    n += 1;
                    keep
                });
            });
        }
    }
}

/// A slide's right-click menu. `many`: several slides are picked. Returns what was chosen, for
/// [`LythosApp::slide_menu_action`].
pub(crate) fn slide_menu(response: &egui::Response, many: bool, first: bool, hidden: bool) -> Option<&'static str> {
    let mut chosen = None;
    let s = if many { "s" } else { "" };
    response.context_menu(|ui| {
        let mut item = |ui: &mut egui::Ui, on: bool, label: String, id: &'static str| {
            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                chosen = Some(id);
                ui.close();
            }
        };
        item(ui, true, "Cut".into(), "cut");
        item(ui, true, "Copy".into(), "copy");
        item(ui, true, "Paste".into(), "paste");
        ui.separator();
        item(ui, true, format!("Duplicate slide{s}"), "shot.duplicate");
        item(ui, true, format!("{} slide{s}", if hidden { "Show" } else { "Hide" }), "shot.hide");
        item(ui, !first && !many, "Join previous slide".into(), "shot.join");
        ui.separator();
        item(ui, true, format!("Delete slide{s}"), "shot.delete");
    });
    chosen
}
