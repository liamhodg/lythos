//! The shot sorter: every shot as a tile, grouped under the cards' sections,
//! wrapping to the window. Click selects (see `picks` for several), double-click or Enter returns to
//! Normal at that shot, dragging a tile onto another moves the picked cards there.

use egui::{Align2, Color32, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use lythos_chrome::theme::{self, Tokens};

use crate::app::LythosApp;

pub const TILE_MIN: f32 = 120.0;
pub const TILE_MAX: f32 = 320.0;

pub fn show(app: &mut LythosApp, ui: &mut Ui, t: &Tokens) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(t.canvas).inner_margin(egui::Margin::symmetric(40, 14))).show(ui, |ui| {
        if app.session.active().is_none() {
            return;
        }
        let w = app.ui.sorter_tile.clamp(TILE_MIN, TILE_MAX);
        let gap = 24.0;
        let cols = (((ui.available_width() + gap) / (w + gap)).floor() as usize).max(1);
        app.list_keys(ui, cols);
        let picked = app.picked_cards();
        let Some(d) = app.session.active() else { return };
        let shots = d.live.shots.clone();
        let cur = d.live.cur;
        if shots.is_empty() {
            ui.label(RichText::new("The shots appear once the stage has started.").font(theme::font(13.0)).color(t.text_dim));
            return;
        }
        let sections = d.text.as_ref().map(crate::cards::sections).unwrap_or_default();
        let name_of =
            |card: usize| sections.iter().find(|s| s.rows.iter().any(|r| r.index == card)).map_or_else(|| "Untitled".to_owned(), |s| s.name.clone());
        let h = w * crate::app::height_over_width(app.session.active());
        // The card each shot belongs to, counting from 0.
        let card_at = |i: usize| shots[..=i].iter().skip(1).filter(|s| !s.same).count();
        let hidden = |key: &str| d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(key)).and_then(|o| o.hidden).unwrap_or(false);
        let hidden: Vec<bool> = shots.iter().map(|sh| hidden(&sh.key)).collect();
        // The heading above a tile: its section's name and size, when a section starts here.
        let mut heads: Vec<Option<String>> = Vec::with_capacity(shots.len());
        let mut i = 0;
        while i < shots.len() {
            let n = name_of(shots[i].card);
            let run = shots[i..].iter().take_while(|x| name_of(x.card) == n).count();
            heads.push(Some(format!("{n} ({run})")));
            heads.extend(std::iter::repeat_n(None, run - 1));
            i += run;
        }
        let mut go: Option<(usize, bool, egui::Modifiers)> = None;
        let mut menu: Option<&'static str> = None;
        let mut drop: Option<usize> = None;
        let mut rects: Vec<Rect> = Vec::with_capacity(shots.len());
        let dragging: Option<usize> = ui.data(|d| d.get_temp(egui::Id::unique("sorter-drag")));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(gap, 8.0);
            for (row, chunk) in shots.chunks(cols).enumerate() {
                ui.horizontal_top(|ui| {
                    for (c, sh) in chunk.iter().enumerate() {
                        let i = row * cols + c;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let (hr, _) = ui.allocate_exact_size(vec2(w, 16.0), Sense::hover());
                            if let Some(head) = heads[i].as_ref() {
                                ui.painter().with_clip_rect(hr).text(
                                    pos2(hr.min.x, hr.center().y),
                                    Align2::LEFT_CENTER,
                                    head,
                                    theme::bold(12.0),
                                    t.text,
                                );
                            }
                            let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Shot {} · {}", i + 1, sh.key)));
                            match app.thumbs.images.get(i).and_then(Option::as_ref) {
                                Some(tex) => {
                                    ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                None => {
                                    ui.painter().rect_filled(r, 2.0, t.card);
                                    ui.painter().text(r.center(), Align2::CENTER_CENTER, &sh.key, theme::font(11.0), t.text_faint);
                                }
                            }
                            if i == cur || (picked.len() > 1 && picked.contains(&card_at(i))) {
                                ui.painter().rect_stroke(r.expand(2.0), CornerRadius::same(5), Stroke::new(2.5, t.accent), StrokeKind::Outside);
                            }
                            if dragging.is_some() && resp.hovered() && dragging != Some(i) {
                                ui.painter().rect_stroke(r.expand(2.0), CornerRadius::same(5), Stroke::new(2.0, t.guide), StrokeKind::Outside);
                            }
                            rects.push(r);
                            ui.painter().text(pos2(r.min.x, r.max.y + 9.0), Align2::LEFT_CENTER, format!("{}", i + 1), theme::font(11.0), t.text_dim);
                            if sh.same {
                                ui.painter().text(
                                    pos2(r.min.x + 22.0, r.max.y + 9.0),
                                    Align2::LEFT_CENTER,
                                    format!("↳ continues card {}", sh.card + 1),
                                    theme::font(11.0),
                                    t.text_dim,
                                );
                            }
                            ui.add_space(14.0);
                            if resp.drag_started() {
                                ui.data_mut(|d| d.insert_temp(egui::Id::unique("sorter-drag"), i));
                            }
                            if resp.drag_stopped() {
                                ui.data_mut(|d| d.remove_temp::<usize>(egui::Id::unique("sorter-drag")));
                                drop = Some(i);
                            }
                            if (resp.secondary_clicked() || resp.drag_started()) && !picked.contains(&card_at(i)) {
                                go = Some((i, false, egui::Modifiers::NONE));
                            }
                            let many = picked.len() > 1 && picked.contains(&card_at(i));
                            if let Some(id) = crate::picks::slide_menu(&resp, many, i == 0, hidden[i]) {
                                menu = Some(id);
                            }
                            let m = ui.input(|i| i.modifiers);
                            if resp.double_clicked() && !(m.shift || m.command || m.ctrl) {
                                go = Some((i, true, m));
                            } else if resp.clicked() {
                                go = Some((i, false, m));
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some((i, open, modifiers)) = go {
            app.pick_click(i, modifiers, false);
            if open {
                app.ui.view = crate::state::ViewMode::Normal;
            }
        }
        if let Some(id) = menu {
            app.slide_menu_action(ui.ctx(), id);
        }
        if let Some(from) = drop
            && let Some(p) = ui.input(|i| i.pointer.interact_pos())
            && let Some(j) = rects.iter().position(|r| r.contains(p))
            && j != from
        {
            // Dropped on a later slide they go after it, on an earlier one before it.
            let cards = app.picked_cards();
            let (here, onto) = (card_at(from), card_at(j));
            if cards.contains(&here) && !cards.contains(&onto) {
                app.move_picked(if onto > here { onto + 1 } else { onto });
            }
        }
    });
}
