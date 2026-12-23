//! The window's regions: title bar, tab row, ribbon, card panel, stage area,
//! bottom strip and status bar, plus the File page.

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use serde_json::json;

use crate::app::LythosApp;
use crate::state::{Strip, size};
use crate::theme::{self, Tokens};

pub fn draw(app: &mut LythosApp, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    if app.ui.backstage {
        crate::backstage::show(app, ui);
        return;
    }
    if app.present.show.as_ref().is_some_and(|s| s.fullscreen) {
        crate::present::draw(app, ui, &t);
        return;
    }
    crate::arrange::painter(app, ui.ctx());
    crate::shell::title_bar(app, ui);
    crate::shell::ribbon(app, ui);
    crate::bars::show(app, ui, &t);
    crate::shell::status_bar(app, ui);
    if app.eq.latex.is_some() && app.session.active().is_some() {
        crate::equation::panel(app, ui, &t);
    } else if app.ui.show_strip && app.session.active().is_some() {
        strip(app, ui, &t);
    }
    let sorter = app.ui.view == crate::state::ViewMode::Sorter;
    if app.ui.show_thumbs && app.session.active().is_some() && !sorter {
        cards_panel(app, ui, &t);
    }
    if sorter {
        crate::sorter::show(app, ui, &t);
        popups(app, ui.ctx(), &t);
        return;
    }
    // The Format pane opens and closes only from its button: selecting or deselecting never
    // moves it. It shows the selected block, else the scene.
    if !app.ui.pane_hidden && app.session.active().is_some() {
        let on_block = crate::pane::target(app).is_some();
        egui::Panel::right(if on_block { "lythos-format" } else { "lythos-scene" })
            .exact_size(332.0)
            .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    crate::shell::pane_visuals(ui, &t);
                    if on_block {
                        crate::pane::show(app, ui, &t);
                    } else {
                        crate::scene::pane(app, ui, &t);
                    }
                })
            });
    }
    if app.ui.elements_open && app.session.active().is_some() {
        egui::Panel::right("lythos-elements")
            .resizable(true)
            .default_size(300.0)
            .size_range(220.0..=640.0)
            .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| {
                crate::shell::pane_visuals(ui, &t);
                crate::scene::elements_panel(app, ui, &t);
            });
    }
    if app.ui.code_open && app.session.active().is_some() {
        egui::Panel::right("lythos-code")
            .resizable(true)
            .default_size(520.0)
            .size_range(320.0..=1100.0)
            .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin::same(12)))
            .show(ui, |ui| {
                crate::shell::pane_visuals(ui, &t);
                crate::code::panel(app, ui, &t);
            });
    }
    if app.ui.chat_open && app.session.active().is_some() {
        egui::Panel::right("lythos-chat")
            .resizable(true)
            .default_size(380.0)
            .size_range(280.0..=800.0)
            .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 4 }))
            .show(ui, |ui| {
                crate::shell::pane_visuals(ui, &t);
                crate::chat::panel(app, ui, &t);
            });
    }
    stage_area(app, ui, &t);
    popups(app, ui.ctx(), &t);
    crate::bars::errors_window(app, ui.ctx(), &t);
    crate::equation::macros_dialog(app, ui.ctx(), &t);
    crate::equation::inline_popover(app, ui.ctx(), &t);
}

/// The box gallery and the link field, drawn over the stage.
fn popups(app: &mut LythosApp, ctx: &egui::Context, t: &Tokens) {
    if app.ui.gallery_open {
        let mut pick: Option<&'static str> = None;
        let mut close = false;
        let current = crate::pane::target(app).and_then(|p| p.box_kind);
        let area = egui::Area::new(egui::Id::unique("lythos-gallery"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::LEFT_TOP, vec2(300.0, 140.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.label(RichText::new("Boxes from this deck").font(theme::bold(12.0)).color(t.text));
                    ui.add_space(4.0);
                    egui::Grid::new("box-gallery").spacing([8.0, 8.0]).show(ui, |ui| {
                        for (i, k) in lythos_model::BoxKind::ALL.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(110.0, 78.0), Sense::click());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, k.label()));
                            let on = current == Some(*k);
                            ui.painter().rect(
                                r,
                                CornerRadius::same(6),
                                if resp.hovered() { t.hover } else { t.card },
                                Stroke::new(if on { 2.0 } else { 1.0 }, if on { t.accent } else { t.card_border }),
                                StrokeKind::Inside,
                            );
                            paint_box_art(ui.painter(), Rect::from_min_size(r.min + vec2(8.0, 7.0), vec2(94.0, 42.0)), k.id());
                            ui.painter().text(pos2(r.center().x, r.max.y - 12.0), egui::Align2::CENTER_CENTER, k.label(), theme::font(11.0), t.text);
                            if resp.on_hover_text(format!("Insert a {} after the selected block", k.label().to_lowercase())).clicked() {
                                pick = Some(k.id());
                            }
                            if i % 6 == 5 {
                                ui.end_row();
                            }
                        }
                    });
                });
            });
        let _ = area;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if let Some(id) = pick {
            app.run("insert.box", json!({ "kind": id }));
            close = true;
        }
        if close {
            app.ui.gallery_open = false;
        }
    }
    if let Some(mut url) = app.ui.link.clone() {
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Link").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
            ui.label("Address (http://, https:// or mailto:)");
            let r = ui.add(egui::TextEdit::singleline(&mut url).desired_width(320.0).hint_text("https://"));
            r.request_focus();
            ui.horizontal(|ui| {
                apply = ui.button("Apply").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel = ui.button("Cancel").clicked();
            });
        });
        if apply {
            app.run("insert.link", json!({ "href": url.trim() }));
            app.ui.link = None;
        } else if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            app.ui.link = None;
        } else {
            app.ui.link = Some(url);
        }
    }
}

fn strip(app: &mut LythosApp, ui: &mut egui::Ui, t: &Tokens) {
    egui::Panel::bottom("lythos-strip")
        .exact_size(if app.ui.strip == Strip::Notes { app.ui.strip_height.max(66.0) } else { 46.0 })
        .frame(egui::Frame::new().fill(t.canvas).inner_margin(egui::Margin::symmetric(12, 6)))
        .show(ui, |ui| {
            if app.ui.strip == Strip::Notes {
                crate::present::notes(app, ui, t);
            } else {
                crate::timeline::show(app, ui, t);
            }
        });
}

fn cards_panel(app: &mut LythosApp, ui: &mut egui::Ui, t: &Tokens) {
    app.list_keys(ui, 1);
    let (sections, shots, cur) = match app.session.active() {
        Some(d) => (d.text.as_ref().map(crate::cards::sections).unwrap_or_default(), d.live.shots.clone(), d.live.cur),
        None => return,
    };
    let picked = app.picked_cards();
    let mut go: Option<(usize, bool, egui::Modifiers)> = None;
    let mut menu: Option<&'static str> = None;
    let mut rename: Option<(String, String, Vec<usize>)> = None;
    // Dragging a slide: the places it can be dropped, as (height, cards before it).
    let drag_id = egui::Id::unique("slide-drag");
    let dragging: Option<usize> = ui.data(|d| d.get_temp(drag_id));
    let mut drops: Vec<(f32, usize)> = Vec::new();
    let mut moved: Option<usize> = None;
    // The number of cards before shot `i`.
    let card_at = |i: usize| shots[..=i].iter().skip(1).filter(|s| !s.same).count();
    let hidden: Vec<bool> = match app.session.active() {
        Some(d) => shots
            .iter()
            .map(|sh| d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&sh.key)).and_then(|o| o.hidden).unwrap_or(false))
            .collect(),
        None => Vec::new(),
    };
    let panel = egui::Panel::left("lythos-cards")
        .default_size(app.ui.thumbs_width)
        .size_range(size::THUMBS_MIN..=size::THUMBS_MAX)
        .resizable(true)
        .frame(egui::Frame::new().fill(t.chrome).inner_margin(egui::Margin::symmetric(8, 6)))
        .show(ui, |ui| {
            if shots.is_empty() {
                text_rows(ui, t, &sections);
                return;
            }
            // Sections follow the cards' tags; a section holds consecutive shots.
            let name_of = |card: usize| {
                sections.iter().find(|s| s.rows.iter().any(|r| r.index == card)).map(|s| s.name.clone()).unwrap_or_else(|| "Untitled".into())
            };
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for (i, sh) in shots.iter().enumerate() {
                let n = name_of(sh.card);
                match groups.last_mut() {
                    Some((g, v)) if *g == n => v.push(i),
                    _ => groups.push((n, vec![i])),
                }
            }
            if app.thumbs.remaining() > 0 {
                ui.label(RichText::new(format!("Thumbnails {} of {}", app.thumbs.done(), shots.len())).font(theme::font(11.0)).color(t.text_faint));
            }
            let row_w = (ui.available_width() - 34.0).clamp(120.0, 190.0);
            let row_h = row_w * crate::app::height_over_width(app.session.active());
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // Near the top or bottom edge a drag scrolls the list.
                if dragging.is_some()
                    && let Some(p) = ui.input(|i| i.pointer.interact_pos())
                {
                    let view = ui.clip_rect();
                    let near = 32.0;
                    let push = (view.min.y + near - p.y).max(0.0) - (p.y - (view.max.y - near)).max(0.0);
                    if push != 0.0 {
                        ui.scroll_with_delta(vec2(0.0, push.clamp(-near, near) * 0.4));
                        ui.ctx().request_repaint();
                    }
                }
                for (name, idx) in &groups {
                    let closed = app.ui.collapsed.contains(name);
                    let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                    hresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} ({})", idx.len())));
                    let c = pos2(hr.min.x + 7.0, hr.center().y);
                    let chev = if closed {
                        [c + vec2(-2.5, -4.0), c + vec2(2.5, 0.0), c + vec2(-2.5, 4.0)]
                    } else {
                        [c + vec2(-4.0, -2.5), c + vec2(0.0, 2.5), c + vec2(4.0, -2.5)]
                    };
                    ui.painter().add(egui::Shape::line(chev.to_vec(), Stroke::new(1.4, t.text_dim)));
                    let editing_this = app.ui.section_edit.as_ref().is_some_and(|(orig, _)| orig == name);
                    if editing_this {
                        let mut done = false;
                        let mut cancel = false;
                        if let Some((_, buf)) = app.ui.section_edit.as_mut() {
                            let er = egui::Rect::from_min_max(pos2(hr.min.x + 16.0, hr.min.y + 1.0), pos2(hr.max.x, hr.max.y - 1.0));
                            let te = ui.put(er, egui::TextEdit::singleline(buf).font(theme::font(12.0)).desired_width(er.width()));
                            if !te.has_focus() && !te.lost_focus() {
                                te.request_focus();
                            }
                            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                            if esc {
                                cancel = true;
                            } else if te.lost_focus() {
                                done = true;
                            }
                        }
                        if cancel {
                            app.ui.section_edit = None;
                        } else if done && let Some((orig, new)) = app.ui.section_edit.take() {
                            let cards: Vec<usize> = idx.iter().map(|&i| shots[i].card).collect();
                            rename = Some((orig, new, cards));
                        }
                        ui.add_space(6.0);
                        continue;
                    }
                    ui.painter().text(
                        pos2(hr.min.x + 20.0, hr.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("{name}  ({})", idx.len()),
                        theme::font(12.0),
                        t.text_dim,
                    );
                    if hresp.double_clicked() && name != "Untitled" {
                        app.ui.section_edit = Some((name.clone(), name.clone()));
                    } else if hresp.clicked() {
                        if closed {
                            app.ui.collapsed.remove(name);
                        } else {
                            app.ui.collapsed.insert(name.clone());
                        }
                    }
                    if closed {
                        if let (Some(&first), Some(&last)) = (idx.first(), idx.last()) {
                            drops.push((hr.min.y, card_at(first)));
                            drops.push((hr.max.y, card_at(last) + 1));
                        }
                        continue;
                    }
                    for &i in idx {
                        ui.horizontal(|ui| {
                            let gutter = if shots[i].same { "·".to_owned() } else { format!("{}", i + 1) };
                            ui.add_sized([18.0, row_h], egui::Label::new(RichText::new(gutter).font(theme::font(11.0)).color(t.text_faint)));
                            let (rect, resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::click_and_drag());
                            // A slide goes between cards, not between the shots of one card.
                            if !shots[i].same {
                                drops.push((rect.min.y - 3.0, card_at(i)));
                            }
                            if shots.get(i + 1).is_none_or(|s| !s.same) {
                                drops.push((rect.max.y + 3.0, card_at(i) + 1));
                            }
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Slide {}", i + 1)));
                            if resp.drag_started_by(egui::PointerButton::Primary) {
                                ui.data_mut(|d| d.insert_temp(drag_id, i));
                            }
                            match app.thumbs.images.get(i).and_then(Option::as_ref) {
                                Some(tex) => {
                                    ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                None => {
                                    ui.painter().rect_filled(rect, 3.0, t.card);
                                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &shots[i].key, theme::font(11.0), t.text_faint);
                                }
                            }
                            if hidden.get(i).copied().unwrap_or(false) {
                                ui.painter().rect_filled(rect, 0.0, t.chrome.gamma_multiply(0.72));
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Hidden", theme::font(12.0), t.text);
                            }
                            if dragging.is_some_and(|from| {
                                from < shots.len()
                                    && (card_at(from) == card_at(i) || (picked.contains(&card_at(from)) && picked.contains(&card_at(i))))
                            }) {
                                ui.painter().rect_filled(rect, 3.0, t.chrome.gamma_multiply(0.6));
                            }
                            if i == cur || (picked.len() > 1 && picked.contains(&card_at(i))) {
                                ui.painter().rect_stroke(rect.expand(2.0), 4.0, Stroke::new(2.5, t.accent), StrokeKind::Outside);
                            }
                            let resp = resp.on_hover_text(format!("Shot {} · {}", i + 1, shots[i].key));
                            // A right click or drag on a slide outside the selection picks it alone.
                            if (resp.secondary_clicked() || resp.drag_started_by(egui::PointerButton::Primary)) && !picked.contains(&card_at(i)) {
                                go = Some((i, false, egui::Modifiers::NONE));
                            }
                            let many = picked.len() > 1 && picked.contains(&card_at(i));
                            let is_hidden = hidden.get(i).copied().unwrap_or(false);
                            if let Some(id) = crate::picks::slide_menu(&resp, many, i == 0, is_hidden) {
                                menu = Some(id);
                            }
                            let m = ui.input(|i| i.modifiers);
                            if resp.double_clicked() && !(m.shift || m.command || m.ctrl) {
                                go = Some((i, false, m));
                            } else if resp.clicked() {
                                go = Some((i, true, m));
                            }
                        });
                        ui.add_space(4.0);
                    }
                    ui.add_space(6.0);
                }
                // Where the dragged slide would land, and a small copy of it under the pointer.
                let Some(from) = dragging.filter(|&f| f < shots.len()) else { return };
                let Some(p) = ui.input(|i| i.pointer.interact_pos()) else { return };
                let view = ui.clip_rect();
                let target =
                    drops.iter().filter(|_| view.x_range().contains(p.x)).min_by(|a, b| (a.0 - p.y).abs().total_cmp(&(b.0 - p.y).abs())).copied();
                let here = card_at(from);
                // Several slides can be gathered up anywhere; one alone is already where it is.
                let several = picked.len() > 1 && picked.contains(&here);
                if let Some((y, before)) = target
                    && (several || (before != here && before != here + 1))
                {
                    let x = ui.min_rect().min.x + 22.0;
                    ui.painter().hline(x..=x + row_w, y, Stroke::new(3.0, t.accent));
                }
                let ghost = egui::Rect::from_center_size(p, vec2(row_w, row_h) * 0.6);
                let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, drag_id));
                match app.thumbs.images.get(from).and_then(Option::as_ref) {
                    Some(tex) => {
                        let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        painter.image(tex.id(), ghost, uv, Color32::from_white_alpha(200));
                    }
                    None => {
                        painter.rect_filled(ghost, 3.0, t.card);
                    }
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                let (released, cancelled) = ui.input(|i| (i.pointer.any_released(), i.key_pressed(egui::Key::Escape)));
                if released
                    && !cancelled
                    && let Some((_, before)) = target
                {
                    moved = Some(before);
                }
                if released || cancelled {
                    ui.data_mut(|d| d.remove_temp::<usize>(drag_id));
                }
            });
        });
    // The button came up where the list could not see it.
    if dragging.is_some() && !ui.input(|i| i.pointer.any_down()) {
        ui.data_mut(|d| d.remove_temp::<usize>(drag_id));
    }
    // Pressing in the pane gives it the keys; pressing anywhere else takes them back.
    if ui.input(|i| i.pointer.any_pressed()) && !egui::Popup::is_any_open(ui.ctx()) {
        app.ui.pane_focus = ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| panel.response.rect.contains(p));
    }
    if let Some((shot, travel, modifiers)) = go {
        app.pick_click(shot, modifiers, travel);
    }
    if let Some(before) = moved {
        app.move_picked(before);
    }
    if let Some(id) = menu {
        app.slide_menu_action(ui.ctx(), id);
    }
    if let Some((orig, new, cards)) = rename {
        app.rename_section(&orig, &new, &cards);
    }
}

fn text_rows(ui: &mut egui::Ui, t: &Tokens, sections: &[crate::cards::Section]) {
    if sections.is_empty() {
        ui.label(RichText::new("This deck has no editable card text.").font(theme::font(12.0)).color(t.text_dim));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for s in sections {
            ui.label(RichText::new(format!("{}  ({})", s.name, s.rows.len())).font(theme::bold(12.0)).color(t.text_dim));
            for r in &s.rows {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{:>2}", r.index + 1)).font(theme::font(11.0)).color(t.text_faint));
                    ui.add(egui::Label::new(RichText::new(&r.title).font(theme::font(12.0)).color(t.text)).truncate());
                });
            }
            ui.add_space(6.0);
        }
    });
}

fn stage_area(app: &mut LythosApp, ui: &mut egui::Ui, t: &Tokens) {
    stage_area_in(app, ui, t, size::STAGE_MARGIN);
}

/// The stage with `margin` around it: the editor's, or none when it fills the display.
pub(crate) fn stage_area_in(app: &mut LythosApp, ui: &mut egui::Ui, t: &Tokens, margin: f32) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(t.canvas)).show(ui, |ui| {
        let Some(d) = app.session.active() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Open a .lys deck from File to begin.").font(theme::font(14.0)).color(t.text_dim));
            });
            return;
        };
        let size_px = app.live_size_now(d);
        let avail = ui.available_rect_before_wrap().shrink(margin);
        if avail.width() < 10.0 || avail.height() < 10.0 {
            return;
        }
        let aspect = size_px.w as f32 / size_px.h as f32;
        let (mut w, mut h) =
            if avail.width() / avail.height() > aspect { (avail.height() * aspect, avail.height()) } else { (avail.width(), avail.width() / aspect) };
        app.ui.fit_scale = w / size_px.w as f32;
        if let Some(z) = app.ui.zoom {
            w = size_px.w as f32 * z;
            h = size_px.h as f32 * z;
        }
        let rect = egui::Rect::from_center_size(avail.center(), vec2(w, h));
        // A fixed id: an automatic one counts the widgets laid out before the stage, and when that
        // count changes mid-gesture (a pane opens as the press selects a block) egui no longer
        // knows the widget being dragged and never reports its release.
        ui.advance_cursor_after_rect(rect);
        let response = ui.interact(rect, ui.scope_id().with("lythos-stage-input"), Sense::click_and_drag());
        crate::framework::host_canvas(ui.ctx(), false);
        let painter = ui.painter();
        painter.rect_filled(rect.translate(vec2(0.0, 1.0)), 0.0, Color32::from_black_alpha(40));
        match &app.tex {
            Some(tex) => {
                painter.image(tex.id, rect, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, 0.0, Color32::from_rgb(0xF1, 0xEA, 0xDB));
                let msg = if app.live.is_some() { "Starting the stage…" } else { "The stage is not running." };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, msg, theme::font(16.0), Color32::DARK_GRAY);
            }
        }
        if margin > 0.0 {
            painter.rect_stroke(rect, 0.0, Stroke::new(1.0, t.border), StrokeKind::Outside);
        }
        app.last_stage = Some((rect, size_px));
        overlays(app, ui, rect, size_px, t);
        app.forward_input(ui, rect, &response, size_px);
    });
}

/// Outlines over the frame: the element under the pointer, and the selection. They are drawn by
/// egui, so they are never part of the page's frame.
fn overlays(app: &LythosApp, ui: &egui::Ui, rect: egui::Rect, size: crate::stage::StageSize, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let map = |r: lythos_engine::Rect| {
        let sx = rect.width() / size.w as f32;
        let sy = rect.height() / size.h as f32;
        egui::Rect::from_min_size(pos2(rect.min.x + r.x as f32 * sx, rect.min.y + r.y as f32 * sy), vec2(r.w as f32 * sx, r.h as f32 * sy))
    };
    let painter = ui.painter_at(rect);
    if let Some(crate::bridge::Hit::Element(target)) = &app.hover
        && !d.selection.targets.contains(target)
        && let Some(r) = crate::bridge::rect_of(&d.live.rects, target)
    {
        painter.rect_stroke(map(r), 0.0, Stroke::new(1.0, t.accent), StrokeKind::Outside);
    }
    if let Some(e) = &app.editing
        && let Some(b) = d.live.rects.blocks.iter().find(|b| b.index == e.block)
    {
        let r = map(b.rect);
        painter.rect_stroke(r, 0.0, Stroke::new(2.0, t.accent), StrokeKind::Outside);
        let chip = egui::Rect::from_min_size(pos2(r.min.x, (r.min.y - 22.0).max(rect.min.y)), vec2(170.0, 18.0));
        painter.rect_filled(chip, 4.0, t.accent);
        painter.text(chip.center(), egui::Align2::CENTER_CENTER, "Text edit · Esc to finish", theme::font(11.0), t.accent_text);
    }
    // Handles on a selected block, and the card's dashed outline when the card is selected.
    if app.editing.is_none()
        && app.drag.is_none()
        && let Some((r, handles)) = app.selection_handles()
    {
        let sr = map(r);
        painter.rect_stroke(sr, 0.0, Stroke::new(1.0, t.selection), StrokeKind::Outside);
        for h in handles {
            let (hx, hy) = h.point(r);
            let c = map(lythos_engine::Rect { x: hx, y: hy, w: 0.0, h: 0.0 }).min;
            painter.circle(c, 4.5, t.handle_fill, Stroke::new(1.0, t.handle_stroke));
        }
    }
    if app.ui.safe_margin {
        dashed_rect(&painter, rect.shrink2(vec2(rect.width() * 0.05, rect.height() * 0.05)), Stroke::new(1.0, t.guide));
    }
    let card_selected = d.selection.targets.iter().any(|x| matches!(x, lythos_engine::Target::Card { .. }));
    if (card_selected || (app.ui.card_outline && !app.presenting()))
        && let Some(c) = d.live.rects.card
    {
        let cr = map(c.rect);
        dashed_rect(&painter, cr, Stroke::new(1.0, t.selection));
        let chip = egui::Rect::from_min_size(pos2(cr.min.x, (cr.min.y - 20.0).max(rect.min.y)), vec2(190.0, 16.0));
        if card_selected {
            painter.rect_filled(chip, 3.0, t.selection);
            let layout = d.slide(c.slide).map(|s| s.layout.clone()).unwrap_or_default();
            painter.text(chip.center(), egui::Align2::CENTER_CENTER, format!("Card · {layout}"), theme::font(10.5), Color32::WHITE);
        }
    }
    crate::scene::overlays(app, &painter, rect, size, t);
    // A gesture in progress: guides, the drop line, a ghost of what is moving and its numbers.
    match &app.drag {
        Some(crate::drag::Drag::Move(m)) if m.moved => {
            if let Some(x) = m.guides.0 {
                let p = map(lythos_engine::Rect { x, y: 0.0, w: 0.0, h: 0.0 }).min.x;
                painter.line_segment([pos2(p, rect.min.y), pos2(p, rect.max.y)], Stroke::new(1.0, t.guide));
            }
            if let Some(y) = m.guides.1 {
                let p = map(lythos_engine::Rect { x: 0.0, y, w: 0.0, h: 0.0 }).min.y;
                painter.line_segment([pos2(rect.min.x, p), pos2(rect.max.x, p)], Stroke::new(1.0, t.guide));
            }
            if !m.free
                && !m.detach
                && let Some(drop) = m.drop
                && let Some(y) = crate::gesture::insertion_line_y(&m.blocks, m.block, drop)
            {
                let ly = map(lythos_engine::Rect { x: 0.0, y, w: 0.0, h: 0.0 }).min.y;
                let (a, b) = (map(m.card.unwrap_or(m.orig)).min.x, map(m.card.unwrap_or(m.orig)).max.x);
                painter.line_segment([pos2(a, ly), pos2(b, ly)], Stroke::new(2.5, t.accent));
            }
            let ghost = map(m.preview);
            painter.rect_stroke(ghost, 0.0, Stroke::new(1.5, t.accent), StrokeKind::Outside);
            let (dx, dy) = (m.preview.x - m.orig.x, m.preview.y - m.orig.y);
            for (_, r) in &m.others {
                painter.rect_stroke(
                    map(lythos_engine::Rect { x: r.x + dx, y: r.y + dy, ..*r }),
                    0.0,
                    Stroke::new(1.5, t.accent),
                    StrokeKind::Outside,
                );
            }
            if m.detach {
                chip_at(&painter, ghost, "Release to place freely", t);
            } else if m.free {
                chip_at(&painter, ghost, &format!("x {:.0}  y {:.0}", m.preview.x, m.preview.y), t);
            }
        }
        Some(crate::drag::Drag::Resize(r)) if r.moved => {
            let ghost = map(r.preview);
            painter.rect_stroke(ghost, 0.0, Stroke::new(1.5, t.accent), StrokeKind::Outside);
            let label = match (r.handle.is_corner(), r.orig_font) {
                (true, Some(f)) if matches!(r.kind, lythos_model::Kind::Title | lythos_model::Kind::Text | lythos_model::Kind::Tag) => {
                    format!("{:.0} px", f * r.preview.w / r.orig.w)
                }
                _ => format!("w {:.0}", r.preview.w),
            };
            chip_at(&painter, ghost, &label, t);
        }
        Some(crate::drag::Drag::Marquee(m)) if m.moved => {
            let area = map(m.rect);
            painter.rect_filled(area, 0.0, t.selection.gamma_multiply(0.12));
            painter.rect_stroke(area, 0.0, Stroke::new(1.0, t.selection), StrokeKind::Inside);
            for target in crate::drag::touched(&d.live.rects, m.rect) {
                if let Some(r) = crate::bridge::rect_of(&d.live.rects, &target) {
                    painter.rect_stroke(map(r), 0.0, Stroke::new(1.5, t.selection), StrokeKind::Outside);
                }
            }
        }
        Some(crate::drag::Drag::Card(c)) if c.moved => {
            dashed_rect(&painter, map(c.preview), Stroke::new(1.5, t.accent));
        }
        _ => {}
    }
    for target in &d.selection.targets {
        if app.editing.is_some() || matches!(target, lythos_engine::Target::Card { .. }) {
            break;
        }
        if let Some(r) = crate::bridge::rect_of(&d.live.rects, target) {
            painter.rect_stroke(map(r), 0.0, Stroke::new(1.5, t.selection), StrokeKind::Outside);
        }
    }
}

fn dashed_rect(painter: &egui::Painter, r: egui::Rect, stroke: Stroke) {
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        painter.extend(egui::Shape::dashed_line(&[w[0], w[1]], stroke, 5.0, 3.0));
    }
}

fn chip_at(painter: &egui::Painter, near: egui::Rect, text: &str, t: &Tokens) {
    let chip = egui::Rect::from_min_size(pos2(near.min.x, near.max.y + 6.0), vec2(150.0, 16.0));
    painter.rect_filled(chip, 3.0, t.accent);
    painter.text(chip.center(), egui::Align2::CENTER_CENTER, text, theme::font(10.5), t.accent_text);
}

/// A small picture of what a box looks like, for the gallery.
fn paint_box_art(p: &egui::Painter, r: Rect, id: &str) {
    let red = Color32::from_rgb(0x8E, 0x1F, 0x0E);
    let ink = Color32::from_rgb(0x4D, 0x47, 0x40);
    let cream = Color32::from_rgb(0xF4, 0xEC, 0xDC);
    let bar =
        |p: &egui::Painter, x: f32, y: f32, w: f32, h: f32, c: Color32| p.rect_filled(Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)), 1.5, c);
    p.rect_filled(r, 4.0, cream);
    match id {
        "thmb" => {
            bar(p, 6.0, 6.0, 82.0, 9.0, red);
            bar(p, 10.0, 21.0, 74.0, 3.0, ink);
            bar(p, 10.0, 28.0, 60.0, 3.0, ink);
        }
        "box" => {
            p.rect_stroke(Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(78.0, 26.0)), 8.0, Stroke::new(1.5, red), StrokeKind::Inside);
        }
        "stats" => {
            for (i, x) in [10.0, 52.0].into_iter().enumerate() {
                for y in [8.0, 24.0] {
                    bar(p, x, y, 30.0, 4.0, if i == 0 { red } else { ink });
                    bar(p, x, y + 6.0, 24.0, 3.0, ink);
                }
            }
        }
        "nums" => {
            for x in [8.0, 36.0, 64.0] {
                bar(p, x, 10.0, 22.0, 22.0, Color32::from_rgb(0x1D, 0x1A, 0x17));
            }
        }
        "feat" | "papers" | "xg" => {
            let n = if id == "xg" { 3.0 } else { 2.0 };
            for i in 0..(n as usize) {
                let w = 78.0 / n - 4.0;
                let x = 8.0 + i as f32 * (w + 6.0);
                p.rect_stroke(Rect::from_min_size(r.min + vec2(x, 8.0), vec2(w, 26.0)), 3.0, Stroke::new(1.0, ink), StrokeKind::Inside);
                bar(p, x + 4.0, 12.0, w - 8.0, 3.0, red);
                bar(p, x + 4.0, 19.0, w - 8.0, 3.0, ink);
            }
        }
        "tbl" => {
            for y in [9.0, 18.0, 27.0] {
                for x in [10.0, 38.0, 64.0] {
                    bar(p, x, y, 22.0, 4.0, if y == 9.0 { red } else { ink });
                }
            }
        }
        "code" => {
            p.rect_stroke(Rect::from_min_size(r.min + vec2(14.0, 11.0), vec2(66.0, 20.0)), 8.0, Stroke::new(1.0, ink), StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, "$ pip", egui::FontId::monospace(10.0), red);
        }
        "dl" => {
            for y in [9.0, 20.0, 31.0] {
                bar(p, 8.0, y, 16.0, 4.0, red);
                bar(p, 30.0, y, 56.0, 4.0, ink);
            }
        }
        "leg" => {
            for y in [9.0, 24.0] {
                p.circle_filled(r.min + vec2(14.0, y + 3.0), 4.0, if y < 10.0 { Color32::from_rgb(0x0F, 0x7F, 0x9C) } else { red });
                bar(p, 26.0, y + 1.0, 56.0, 4.0, ink);
            }
        }
        _ => {
            p.rect_stroke(Rect::from_center_size(r.center(), vec2(48.0, 18.0)), 9.0, Stroke::new(1.5, red), StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, "Venue", theme::font(10.0), red);
        }
    }
}

/// Extract one archive member to a place the user picks.
pub(crate) fn extract_member(app: &mut LythosApp, member: &str) {
    let name = member.rsplit('/').next().unwrap_or(member).to_owned();
    let Some(pick) = app.services.pick_save.as_mut() else { return };
    if let Some(p) = pick(&name) {
        app.run("archive.extract", json!({ "member": member, "to": p }));
    }
}
