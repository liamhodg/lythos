//! Window layout and behaviour follow `deckcraft-ui-egui`.

use egui::{Align2, CornerRadius, Rect, Sense, Ui, pos2, vec2};
use lythos_chrome::icons::Icon;
use lythos_chrome::theme::{self, Tokens};
use lythos_chrome::widgets::{RIBBON_H, icon_toggle};

use crate::app::LythosApp;
use crate::state::ViewMode;

pub const TITLE_H: f32 = 38.0;

pub const TABS: [&str; 6] = ["Home", "Insert", "Design", "Scene", "Slide Show", "View"];

fn contextual(app: &LythosApp) -> Vec<&'static str> {
    let mut v = vec![];
    let selected = app.selected_block();
    if crate::equation::equation_target(app).is_some() {
        v.push("Equation");
    } else if selected.is_some() {
        v.push("Text Format");
    }
    if let Some(t) = selected {
        if t.box_kind(app).is_some() {
            v.push("Box Format");
        }
        if t.kind == lythos_model::Kind::Img {
            v.push("Picture Format");
        }
    }
    v
}

fn enabled(app: &LythosApp, id: &str) -> bool {
    app.command_enabled(id)
}

pub fn title_bar(app: &mut LythosApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    egui::Panel::top("title_bar").exact_size(TITLE_H).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let rect = ui.max_rect();
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.min.x + 10.0, rect.min.y),
                    pos2(rect.min.x + 420.0, rect.max.y),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        left.spacing_mut().item_spacing.x = 2.0;
        let has_doc = app.session.active().is_some();
        if icon_toggle(&mut left, Icon::Home, "File", true, false).clicked() {
            app.ui.backstage = true;
        }
        if icon_toggle(
            &mut left,
            Icon::Save,
            if cfg!(target_os = "macos") { "Save (⌘S)" } else { "Save (Ctrl+S)" },
            enabled(app, "file.save"),
            false,
        )
        .clicked()
        {
            app.run_command("file.save");
        }
        if icon_toggle(
            &mut left,
            Icon::Undo,
            if cfg!(target_os = "macos") { "Undo (⌘Z)" } else { "Undo (Ctrl+Z)" },
            enabled(app, "edit.undo"),
            false,
        )
        .clicked()
        {
            app.run_command("edit.undo");
        }
        if icon_toggle(
            &mut left,
            Icon::Redo,
            if cfg!(target_os = "macos") { "Redo (⇧⌘Z)" } else { "Redo (Ctrl+Shift+Z)" },
            enabled(app, "edit.redo"),
            false,
        )
        .clicked()
        {
            app.run_command("edit.redo");
        }
        if icon_toggle(
            &mut left,
            Icon::PlayFromStart,
            "Present from the beginning (F5)",
            has_doc && app.renderer.live.is_some(),
            false,
        )
        .clicked()
        {
            app.start_show(crate::present::From::Beginning);
        }
        let dirty = app.session.active().is_some_and(|d| d.is_dirty()) || app.has_unsaved_draft();
        let title = app
            .session
            .active()
            .map(|d| format!("{}.lys{}", d.title(), if dirty { " — Edited" } else { "" }))
            .unwrap_or_else(|| "Lythos".into());
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, title, theme::font(13.0), t.text);
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.max.x - 320.0, rect.min.y),
                    pos2(rect.max.x - 10.0, rect.max.y),
                ))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        right.spacing_mut().item_spacing.x = 8.0;
        if icon_toggle(&mut right, Icon::Search, "Search commands", true, false).clicked() {
            app.palette = if app.palette.is_some() { None } else { Some(String::new()) };
        }
        if let Some(s) = app.present.show.as_ref() {
            let e = s.started.elapsed().as_secs();
            let live = egui::Button::new(
                egui::RichText::new(format!("● Live {:02}:{:02}", e / 60, e % 60))
                    .font(theme::bold(13.0))
                    .color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(0xD6, 0x39, 0x31))
            .corner_radius(13.0)
            .min_size(vec2(96.0, 26.0));
            if right.add(live).on_hover_text("End the show").clicked() {
                app.end_show();
            }
        } else {
            let pill =
                egui::Button::new(egui::RichText::new("  Present  ").color(t.accent_text).font(theme::bold(13.0)))
                    .fill(t.accent)
                    .corner_radius(13.0)
                    .min_size(vec2(84.0, 26.0));
            if right
                .add_enabled(app.stage_ready(), pill)
                .on_hover_text(if cfg!(target_os = "macos") {
                    "Present from the current shot (⇧F5)"
                } else {
                    "Present from the current shot (Shift+F5)"
                })
                .clicked()
            {
                app.start_show(crate::present::From::CurrentShot);
            }
        }
        let dark = app.ui.brightness == theme::Brightness::Dark;
        if icon_toggle(
            &mut right,
            if dark { Icon::Sparkle } else { Icon::Palette },
            "Light/Dark appearance",
            true,
            false,
        )
        .clicked()
        {
            app.ui.set_theme(usize::from(!dark));
        }
    });
}

pub fn ribbon(app: &mut LythosApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let ctx_tabs = contextual(app);
    if !TABS.contains(&app.ui.tab) && !ctx_tabs.contains(&app.ui.tab) {
        app.ui.tab = "Home";
    }
    let h = 28.0 + RIBBON_H + 20.0;
    egui::Panel::top("ribbon").exact_size(h).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let rect = ui.max_rect();
        let mut x = rect.min.x + 12.0;
        let y = rect.min.y + 2.0;
        let all: Vec<(&str, bool)> = std::iter::once(("File", false))
            .chain(TABS.iter().map(|s| (*s, false)))
            .chain(ctx_tabs.iter().map(|s| (*s, true)))
            .collect();
        for (name, is_ctx) in all {
            let font = theme::font(13.0);
            let w = ui.fonts_mut(|f| f.layout_no_wrap(name.to_string(), font.clone(), t.text).size().x) + 18.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(w, 24.0));
            let resp = ui.interact(r, ui.scope_id().with(("tab", name)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            let active = app.ui.tab == name && name != "File";
            if resp.hovered() && !active {
                ui.painter().rect_filled(r.shrink2(vec2(2.0, 2.0)), CornerRadius::same(4), t.hover);
            }
            let col = if is_ctx { t.contextual } else { t.text };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                name,
                if active { theme::bold(13.0) } else { font },
                col,
            );
            if active {
                let uw = (w - 20.0).max(16.0);
                ui.painter().rect_filled(
                    Rect::from_center_size(pos2(r.center().x, r.max.y - 1.0), vec2(uw, 3.0)),
                    CornerRadius::same(1),
                    t.accent,
                );
            }
            if resp.clicked() {
                if name == "File" {
                    app.ui.backstage = true;
                } else {
                    app.ui.tab =
                        TABS.iter().chain(ctx_tabs.iter()).find(|n| **n == name).copied().unwrap_or("Home");
                }
            }
            x += w + 2.0;
        }
        let card = Rect::from_min_max(
            pos2(rect.min.x + 8.0, rect.min.y + 30.0),
            pos2(rect.max.x - 8.0, rect.min.y + 30.0 + RIBBON_H + 10.0),
        );
        ui.painter().rect_filled(card.translate(vec2(0.0, 1.0)), CornerRadius::same(10), t.card_border);
        ui.painter().rect_filled(card, CornerRadius::same(10), t.card);
        let inner =
            Rect::from_min_size(pos2(card.min.x + 10.0, card.min.y + 5.0), vec2(card.width() - 20.0, RIBBON_H));
        let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        sui.set_clip_rect(inner.expand2(vec2(0.0, 3.0)));
        let tab = app.ui.tab;
        egui::ScrollArea::horizontal()
            .id_salt(("ribbon_scroll", tab))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .show(&mut sui, |ui| {
                ui.set_min_height(RIBBON_H);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    crate::tabs::show(app, ui, tab);
                });
            });
    });
}

pub fn status_bar(app: &mut LythosApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    egui::Panel::bottom("status").exact_size(28.0).frame(egui::Frame::NONE.fill(t.chrome)).show(ui, |ui| {
        let rect = ui.max_rect();
        let Some(d) = app.session.active() else {
            let mut l = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(
                        pos2(rect.min.x + 14.0, rect.min.y),
                        pos2(rect.max.x, rect.max.y),
                    ))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            l.label(egui::RichText::new("No deck open").font(theme::font(12.0)).color(t.text_dim));
            return;
        };
        let n = d.text().map_or(0, |t| t.slides.len());
        let shots = d.live.shots.len();
        // A hidden slide counts as deleted: the slide counter skips it.
        let mut hidden: std::collections::BTreeSet<_> = d.live.shots.iter().map(|s| s.card).collect();
        for (_, shot) in d.visible_shots() {
            hidden.remove(&shot.card);
        }
        let n = n.saturating_sub(hidden.len());
        let left = match d.live.current() {
            Some(sh) if d.shot_hidden(&sh.key) => format!("Shot {} of {shots} · Slide hidden", d.live.cur + 1),
            Some(sh) => format!(
                "Shot {} of {shots} · Slide {} of {n}",
                d.live.cur + 1,
                sh.card + 1 - hidden.range(..sh.card).count()
            ),
            None => format!("{n} cards"),
        };
        let kb = d.archive().total_bytes() as f64 / 1_048_576.0;
        let unsaved = if let Some(elapsed) = app.session.save_elapsed(d.uid) {
            if elapsed.as_secs() >= 30 { " · still saving, waiting for disk" } else { " · saving…" }
        } else if d.is_dirty() || app.has_unsaved_draft() {
            " · unsaved"
        } else {
            ""
        };
        let file = format!("{} files · {kb:.1} MB{unsaved}", d.archive().len());
        let level =
            if d.level < lythos_model::Level::Scene { format!(" · {}", d.level.name()) } else { String::new() };
        let mut l = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.min.x + 14.0, rect.min.y),
                    pos2(rect.max.x - 430.0, rect.max.y),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        l.spacing_mut().item_spacing.x = 24.0;
        l.label(egui::RichText::new(&left).font(theme::font(12.0)).color(t.text_dim));
        let file_resp = l
            .add(
                egui::Label::new(
                    egui::RichText::new(format!("{file}{level}")).font(theme::font(12.0)).color(t.text_dim),
                )
                .sense(Sense::click()),
            )
            .on_hover_text("File > Info");
        if file_resp.clicked() {
            app.ui.backstage = true;
        }
        if let Some(status) = app.session.recovery.status(d.uid) {
            let last = status
                .last_success
                .map(|time| format!("Backup {}s ago", lythos_engine::now_secs().saturating_sub(time)));
            if let Some(error) = &status.error {
                l.colored_label(egui::Color32::from_rgb(0xD6, 0x39, 0x31), "Backup failed")
                    .on_hover_text(format!("{error}\n{}", last.as_deref().unwrap_or("No backup yet")));
            } else if let Some(last) = last {
                l.label(egui::RichText::new(last).font(theme::font(12.0)).color(t.text_dim));
            }
        }
        let n_errors = app.session.active().map_or(0, |d| d.live.errors.len());
        if n_errors > 0 {
            let dot = l
                .add(
                    egui::Label::new(
                        egui::RichText::new(format!("● {n_errors}"))
                            .font(theme::font(12.0))
                            .color(egui::Color32::from_rgb(0xD6, 0x39, 0x31)),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Script errors from the page");
            if dot.clicked() {
                app.bars.errors_open = true;
            }
        }
        if let Some(msg) = app.errors.last().filter(|_| app.toast.is_some()) {
            l.label(egui::RichText::new(msg).font(theme::font(12.0)).color(t.accent));
        }
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.max.x - 420.0, rect.min.y),
                    pos2(rect.max.x - 10.0, rect.max.y),
                ))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        right.spacing_mut().item_spacing.x = 4.0;
        let pill = |ui: &mut Ui, label: &str, on: bool| -> bool {
            let b = egui::Button::new(egui::RichText::new(label).font(theme::font(12.0)).color(if on {
                t.text
            } else {
                t.text_dim
            }))
            .fill(if on { t.selected } else { egui::Color32::TRANSPARENT })
            .corner_radius(4.0)
            .frame(on);
            ui.add(b).clicked()
        };
        let cur = app.ui.zoom.unwrap_or(app.ui.fit_scale);
        if pill(&mut right, "+", false) {
            app.ui.zoom_by(1.1);
        }
        right.label(
            egui::RichText::new(format!("{}%", (cur * 100.0).round())).font(theme::font(12.0)).color(t.text_dim),
        );
        if pill(&mut right, "−", false) {
            app.ui.zoom_by(1.0 / 1.1);
        }
        right.add_space(10.0);
        let sorter = app.ui.view == ViewMode::Sorter;
        if pill(&mut right, "Sorter", sorter) {
            app.ui.view = ViewMode::Sorter;
        }
        if pill(&mut right, "Normal", !sorter) {
            app.ui.view = ViewMode::Normal;
        }
        right.add_space(10.0);
        let notes = app.ui.strip == crate::state::Strip::Notes;
        if pill(&mut right, "Notes", notes) {
            app.ui.strip = crate::state::Strip::Notes;
            app.ui.show_strip = true;
        }
        if pill(&mut right, "Timeline", !notes) {
            app.ui.strip = crate::state::Strip::Timeline;
            app.ui.show_strip = true;
        }
    });
}

pub fn pane_visuals(ui: &mut Ui, t: &Tokens) {
    let v = ui.visuals_mut();
    v.text_edit_bg_color = Some(t.card);
    v.extreme_bg_color = t.card;
    v.widgets.inactive.bg_fill = t.card;
    v.widgets.inactive.weak_bg_fill = t.card;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.card_border);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, t.border);
}
