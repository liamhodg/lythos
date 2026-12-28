//! Selection groups shots by card and collapses when navigation leaves the selected cards.

use egui::{Event, Key, Modifiers};
use lythos_engine::{ShotInfo, SlideClip};
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::state::ViewMode;

fn heads(shots: &[ShotInfo]) -> Vec<usize> {
    ShotInfo::card_groups(shots).map(|g| g.start).collect()
}

fn card_at(heads: &[usize], i: usize) -> usize {
    heads.partition_point(|&h| h <= i).saturating_sub(1)
}

/// Keep the displayed card boundaries for hit testing even if a click changes the deck.
pub(crate) fn card_lookup(shots: &[ShotInfo]) -> impl Fn(usize) -> usize + use<> {
    let heads = heads(shots);
    move |i| card_at(&heads, i)
}

/// A slide is identified by its first shot, including after a reorder.
#[derive(Clone, Debug, Default)]
pub(crate) struct SlidePicks {
    keys: Vec<String>,
    anchor: Option<String>,
    pub(crate) focused: bool,
}

impl SlidePicks {
    fn cards(&self, shots: &[ShotInfo], heads: &[usize], cur: usize) -> Vec<usize> {
        let here = card_at(heads, cur);
        if heads.is_empty() {
            return Vec::new();
        }
        if !self.keys.contains(&shots[heads[here]].key) {
            return vec![here];
        }
        heads
            .iter()
            .enumerate()
            .filter_map(|(card, &shot)| self.keys.contains(&shots[shot].key).then_some(card))
            .collect()
    }
}

impl LythosApp {
    fn listed(&self) -> (&[ShotInfo], usize) {
        let Some(d) = self.session.active() else {
            return Default::default();
        };
        (&d.live.shots, d.selection.shot.min(d.live.shots.len().saturating_sub(1)))
    }

    pub(crate) fn picked_cards(&self) -> Vec<usize> {
        let (shots, cur) = self.listed();
        self.ui.picks.cards(shots, &heads(shots), cur)
    }

    pub fn picked_slide_keys(&self) -> Vec<String> {
        self.keys_for_cards(self.picked_cards())
    }

    fn keys_for_cards(&self, cards: impl IntoIterator<Item = usize>) -> Vec<String> {
        let (shots, _) = self.listed();
        let heads = heads(shots);
        cards.into_iter().filter_map(|c| heads.get(c).map(|&h| shots[h].key.clone())).collect()
    }

    pub(crate) fn pick_click(&mut self, shot: usize, m: Modifiers, travel: bool) {
        let (shots, cur) = self.listed();
        if shot >= shots.len() {
            return;
        }
        let heads = heads(shots);
        let card = card_at(&heads, shot);
        let mut target = shot;
        let (anchor, cards) = if m.shift {
            let anchor = self
                .ui
                .picks
                .anchor
                .as_ref()
                .filter(|_| self.ui.picks.keys.len() > 1)
                .and_then(|k| heads.iter().position(|&h| shots[h].key == *k))
                .unwrap_or_else(|| card_at(&heads, cur));
            (anchor, (anchor.min(card)..=anchor.max(card)).collect())
        } else if m.command || m.ctrl {
            let mut cards = self.ui.picks.cards(shots, &heads, cur);
            if let Some(at) = cards.iter().position(|&c| c == card) {
                cards.remove(at);
                // Keep a selected slide on screen, preferring the next one.
                let Some(&next) = cards.get(at).or_else(|| cards.last()) else { return };
                target = heads[next];
            } else {
                cards.push(card);
            }
            (card, cards)
        } else {
            (card, vec![card])
        };
        let anchor = shots[heads[anchor]].key.clone();
        let travel = travel && !(m.shift || m.command || m.ctrl);
        if self.goto_shot(target, travel) {
            self.ui.picks.keys = self.keys_for_cards(cards);
            self.ui.picks.anchor = Some(anchor);
        }
    }

    fn pick_step(&mut self, delta: isize, m: Modifiers) {
        let (shots, cur) = self.listed();
        if shots.is_empty() {
            return;
        }
        if m.command || m.ctrl {
            let cards = self.picked_cards();
            let (Some(&first), Some(&last)) = (cards.first(), cards.last()) else { return };
            let count = ShotInfo::card_groups(shots).count();
            let before = match (delta < 0, m.shift) {
                (true, false) => first.saturating_sub(1),
                (true, true) => 0,
                (false, false) => (last + 2).min(count),
                (false, true) => count,
            };
            self.move_picked(before);
        } else if m.shift {
            let heads = heads(shots);
            let card = card_at(&heads, cur).saturating_add_signed(delta).min(heads.len() - 1);
            self.pick_click(heads[card], m, false);
        } else {
            self.pick_click(cur.saturating_add_signed(delta).min(shots.len() - 1), m, false);
        }
    }

    pub(crate) fn new_slide(&mut self, layout: &str) {
        self.run("shot.new", json!({ "base": "$empty", "layout": layout }));
    }

    pub(crate) fn slide_command(&mut self, id: &str) -> Option<Value> {
        let keys = self.picked_slide_keys();
        if keys.is_empty() {
            return None;
        }
        let params = if id == "shot.join" { json!({ "key": keys[0] }) } else { json!({ "keys": keys }) };
        self.run(id, params)
    }

    pub(crate) fn after_slides(&mut self, id: &str, out: &Value) {
        if matches!(id, "shot.duplicate" | "shot.paste") {
            self.ui.picks.keys = out["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(str::to_owned))
                .collect();
        } else if matches!(id, "shot.delete" | "shot.cut") {
            self.ui.picks.keys.clear();
        }
        if let Some(d) = self.session.active().filter(|d| self.thumbs.doc == Some(d.uid)) {
            self.thumbs.follow(&d.live.shots);
        }
    }

    pub(crate) fn paste_slides(&mut self, text: Option<&str>) {
        let ours = text.is_some_and(|t| SlideClip::from_text(t).is_some());
        if let Some(t) = text.filter(|t| !ours && lythos_engine::BlockClip::from_text(t).is_some()) {
            self.paste_text(t);
            return;
        }
        if !ours && self.session.slide_clipboard.is_none() {
            return;
        }
        let Some(after) = self.picked_slide_keys().pop() else {
            return;
        };
        let params = match text.filter(|_| ours) {
            Some(t) => json!({ "text": t, "after": after }),
            None => json!({ "after": after }),
        };
        self.run("shot.paste", params);
    }

    pub(crate) fn move_picked(&mut self, before: usize) {
        let cards = self.picked_cards();
        let to = before - cards.iter().filter(|&&c| c < before).count();
        let keys = self.keys_for_cards(cards);
        if self.run("shot.move", json!({ "keys": keys, "to": to })).is_some() {
            self.ui.picks.keys = keys;
        }
    }

    pub(crate) fn list_has_keys(&self, ctx: &egui::Context) -> bool {
        (self.ui.view == ViewMode::Sorter
            || (self.ui.view == ViewMode::Normal && self.ui.show_thumbs && self.ui.picks.focused))
            && !self.edit.is_active()
            && !self.ui.backstage
            && !self.presenting()
            && !self.scene.camera
            && self.palette.is_none()
            && !crate::framework::widget_has_keyboard(ctx)
    }

    pub(crate) fn list_keys(&mut self, ui: &egui::Ui, cols: usize) {
        if !self.list_has_keys(ui.ctx()) {
            return;
        }
        let mut events = ui.input_mut(|i| std::mem::take(&mut i.events));
        let row = cols.max(1) as isize;
        events.retain(|event| {
            match event {
                Event::Copy => self.run_command("shot.copy"),
                Event::Cut => self.run_command("shot.cut"),
                Event::Paste(t) => self.paste_slides(Some(t)),
                Event::Key { key, pressed, modifiers: m, .. } => {
                    let cmd = m.command || m.ctrl;
                    let (shots, cur) = self.listed();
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
                        if *pressed {
                            self.pick_step(step, *m);
                        }
                        return false;
                    }
                    match key {
                        Key::Delete | Key::Backspace => {
                            if *pressed {
                                self.slide_command("shot.delete");
                            }
                        }
                        Key::Enter if !*pressed => {}
                        Key::Enter if self.ui.view == ViewMode::Sorter => {
                            self.goto_shot(cur, false);
                            self.ui.view = ViewMode::Normal;
                        }
                        Key::Enter => {
                            self.new_slide("content");
                            self.ui.picks.keys.clear();
                        }
                        Key::D if cmd => {
                            if *pressed {
                                self.slide_command("shot.duplicate");
                            }
                        }
                        Key::A if cmd => {
                            if *pressed {
                                self.ui.picks.keys =
                                    ShotInfo::card_groups(shots).map(|g| shots[g.start].key.clone()).collect();
                            }
                        }
                        // On macOS, Ctrl also works. Elsewhere these arrive as clipboard events.
                        Key::C | Key::X | Key::V if m.ctrl && !m.command => {
                            if *pressed {
                                self.run_command(match key {
                                    Key::V => "shot.paste",
                                    Key::X => "shot.cut",
                                    _ => "shot.copy",
                                });
                            }
                        }
                        _ => return true,
                    }
                }
                _ => return true,
            }
            false
        });
        ui.input_mut(|i| i.events = events);
    }
}

pub(crate) fn slide_menu(
    response: &egui::Response,
    many: bool,
    first: bool,
    hidden: bool,
) -> Option<&'static str> {
    let mut chosen = None;
    let s = if many { "s" } else { "" };
    response.context_menu(|ui| {
        let mut item = |ui: &mut egui::Ui, on: bool, label: String, id: &'static str| {
            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                chosen = Some(id);
                ui.close();
            }
        };
        item(ui, true, "Cut".into(), "shot.cut");
        item(ui, true, "Copy".into(), "shot.copy");
        item(ui, true, "Paste".into(), "shot.paste");
        ui.separator();
        item(ui, true, format!("Duplicate slide{s}"), "shot.duplicate");
        item(ui, true, format!("{} slide{s}", if hidden { "Show" } else { "Hide" }), "shot.hide");
        item(ui, !first && !many, "Join previous slide".into(), "shot.join");
        ui.separator();
        item(ui, true, format!("Delete slide{s}"), "shot.delete");
    });
    chosen
}
