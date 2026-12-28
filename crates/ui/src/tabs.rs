use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Ui, vec2};
use lythos_chrome::icons::Icon;
use lythos_chrome::theme::{self, Tokens};
use lythos_chrome::widgets::{
    big_button, big_button_ex, dropdown, group, icon_toggle, rows, small_button, spinner,
};
use lythos_model::Kind;
use serde_json::{Value, json};

use crate::app::LythosApp;

pub fn show(app: &mut LythosApp, ui: &mut Ui, tab: &str) {
    match tab {
        "Home" => home(app, ui),
        "Insert" => insert(app, ui),
        "Design" => design(app, ui),
        "Scene" => crate::scene::ribbon(app, ui),
        "Slide Show" => crate::present::ribbon(app, ui),
        "View" => view(app, ui),
        "Text Format" => {
            font_group(app, ui);
            paragraph_group(app, ui);
            styles_group(app, ui);
            arrange_group(app, ui);
        }
        "Equation" => crate::equation::ribbon(app, ui),
        "Box Format" => box_format(app, ui),
        "Picture Format" => picture_format(app, ui),
        _ => {}
    }
}

fn ready(app: &LythosApp) -> bool {
    app.stage_ready() && app.session.active().is_some_and(|d| d.text().is_some())
}

fn home(app: &mut LythosApp, ui: &mut Ui) {
    clipboard_group(app, ui);
    shots_group(app, ui);
    font_group(app, ui);
    paragraph_group(app, ui);
    insert_group(app, ui);
    styles_group(app, ui);
    arrange_group(app, ui);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        group(ui, |ui| {
            let (r, _) =
                big_button_ex(ui, Icon::Comment, "Chat", app.session.active().is_some(), false, app.ui.chat_open);
            if r.on_hover_text("Ask for changes to the deck").clicked() {
                app.ui.chat_open = !app.ui.chat_open;
            }
        });
    });
}

fn clipboard_group(app: &mut LythosApp, ui: &mut Ui) {
    group(ui, |ui| {
        let can_paste = (app.session.clipboard.is_some() || app.services.clipboard_image.is_some())
            && app.session.active().is_some();
        let (main, _) = big_button_ex(ui, Icon::Paste, "Paste", can_paste, false, false);
        if main.on_hover_text(if cfg!(target_os = "macos") { "Paste (⌘V)" } else { "Paste (Ctrl+V)" }).clicked()
            && !app.paste_picture()
        {
            app.paste_text("");
        }
        let blocks = app.session.active().is_some_and(|d| d.selection.blocks().next().is_some());
        rows(ui, |ui| {
            if small_button(ui, Icon::Cut, "Cut", blocks, false)
                .on_hover_text(if cfg!(target_os = "macos") { "Cut (⌘X)" } else { "Cut (Ctrl+X)" })
                .clicked()
            {
                app.run_command("edit.cut");
            }
            if small_button(ui, Icon::Copy, "Copy", blocks, false)
                .on_hover_text(if cfg!(target_os = "macos") { "Copy (⌘C)" } else { "Copy (Ctrl+C)" })
                .clicked()
            {
                app.run_command("edit.copy");
            }
            let armed = app.ui.painter.is_some();
            if small_button(
                ui,
                Icon::FormatPainter,
                "Copy style",
                armed || crate::arrange::can_copy_style(app),
                armed,
            )
            .clicked()
            {
                crate::arrange::toggle_painter(app);
            }
        });
    });
}

fn new_slide_button(app: &mut LythosApp, ui: &mut Ui, scene_ready: bool, show_scenes: bool) {
    let (main, arrow) = big_button_ex(ui, Icon::NewSlide, "New Slide", scene_ready, true, false);
    let mut new_from = None;
    let mut new_layout = None;
    if let (true, Some(arrow)) = (scene_ready, arrow.as_ref()) {
        lythos_chrome::widgets::split_menu(&main, arrow, |ui| {
            let Some(d) = app.session.active() else { return };
            if let Some(id) = layout_gallery(ui) {
                new_layout = Some(id);
                ui.close();
            }
            if !show_scenes {
                return;
            }
            ui.separator();
            if let Some(shot) = d.live.current()
                && ui.button("Copy of this shot's scene").clicked()
            {
                new_from = Some(shot.key.clone());
                ui.close();
            }
            ui.separator();
            ui.label(egui::RichText::new("Scene of another shot").weak());
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for shot in &d.live.shots {
                    if ui.button(&shot.key).clicked() {
                        new_from = Some(shot.key.clone());
                        ui.close();
                    }
                }
            });
        });
    }
    if let Some(id) = new_layout {
        app.new_slide(id);
    } else if let Some(base) = new_from {
        app.run("shot.new", json!({ "base": base }));
    } else if main.clicked() {
        app.new_slide("content");
    }
}

fn shots_group(app: &mut LythosApp, ui: &mut Ui) {
    let ready = ready(app);
    let layout = app
        .session
        .active()
        .and_then(|d| d.slide(d.live.current()?.card))
        .map(|s| s.layout.clone())
        .unwrap_or_default();
    let anchor_name = layout
        .split_whitespace()
        .next()
        .and_then(lythos_engine::cmd::layout::card_anchor)
        .map_or("top-left", |(name, _)| name);
    group(ui, |ui| {
        let scene_ready = ready && app.scene_ready();
        new_slide_button(app, ui, scene_ready, true);
        rows(ui, |ui| {
            let slide_open = app.session.active().is_some_and(|d| d.live.current().is_some());
            dropdown(ui, "Card anchor", &format!("Card anchor: {anchor_name}"), 128.0, slide_open, |ui| {
                for (id, _, label) in lythos_engine::cmd::layout::CARD_ANCHORS {
                    if ui.button(label).clicked() {
                        let width =
                            ["small", "narrow"].into_iter().find(|w| layout.contains(w)).unwrap_or("normal");
                        app.run("card.layout", json!({ "anchor": id, "width": width }));
                        ui.close();
                    }
                }
                ui.separator();
                for (label, w) in [("Normal width", "normal"), ("Narrow", "narrow"), ("Small", "small")] {
                    if ui.button(label).clicked() {
                        app.run("card.layout", json!({ "anchor": anchor_name, "width": w }));
                        ui.close();
                    }
                }
            });
            if small_button(ui, Icon::DuplicateSlide, "Duplicate shot", ready, false).clicked() {
                app.slide_command("shot.duplicate");
            }
            if small_button(ui, Icon::Section, "Section", ready, false)
                .on_hover_text("Rename this card's section (its tag)")
                .clicked()
            {
                app.edit_card_tag();
            }
        });
    });
}

fn layout_gallery(ui: &mut Ui) -> Option<&'static str> {
    let mut picked = None;
    let size = egui::vec2(112.0, 63.0);
    egui::Grid::new("slide-layouts").num_columns(3).spacing([10.0, 8.0]).show(ui, |ui| {
        for (n, &(id, name)) in lythos_engine::cmd::scene::LAYOUTS.iter().enumerate() {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let (r, resp) = ui.allocate_exact_size(size, egui::Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                let v = ui.visuals();
                let (ink, line) =
                    (v.text_color(), if resp.hovered() { v.selection.stroke.color } else { v.weak_text_color() });
                let p = ui.painter();
                p.rect_stroke(
                    r,
                    3.0,
                    egui::Stroke::new(if resp.hovered() { 2.0 } else { 1.0 }, line),
                    egui::StrokeKind::Inside,
                );
                // A bar for each box: left, top, width, height as fractions of the slide.
                for &(x, y, w, h) in layout_bars(id) {
                    let at = r.min + egui::vec2(x * size.x, y * size.y);
                    let strong = h > 0.08;
                    p.rect_filled(
                        egui::Rect::from_min_size(at, egui::vec2(w * size.x, h * size.y)),
                        1.0,
                        ink.gamma_multiply(if strong { 0.7 } else { 0.35 }),
                    );
                }
                ui.label(egui::RichText::new(name).size(11.0));
                if resp.clicked() {
                    picked = Some(id);
                }
            });
            if n % 3 == 2 {
                ui.end_row();
            }
        }
    });
    picked
}

fn layout_bars(id: &str) -> &'static [(f32, f32, f32, f32)] {
    match id {
        "title" => &[(0.15, 0.3, 0.7, 0.16), (0.27, 0.54, 0.46, 0.07), (0.34, 0.72, 0.32, 0.05)],
        "content" => {
            &[(0.08, 0.1, 0.14, 0.07), (0.08, 0.23, 0.45, 0.11), (0.08, 0.42, 0.4, 0.05), (0.08, 0.52, 0.34, 0.05)]
        }
        "columns" => &[
            (0.08, 0.1, 0.14, 0.07),
            (0.08, 0.23, 0.6, 0.11),
            (0.08, 0.44, 0.38, 0.05),
            (0.08, 0.54, 0.32, 0.05),
            (0.54, 0.44, 0.38, 0.05),
            (0.54, 0.54, 0.32, 0.05),
        ],
        "section" => &[(0.42, 0.22, 0.16, 0.07), (0.2, 0.38, 0.6, 0.18), (0.3, 0.66, 0.4, 0.06)],
        "centred" => &[
            (0.43, 0.24, 0.14, 0.07),
            (0.25, 0.38, 0.5, 0.11),
            (0.28, 0.58, 0.44, 0.05),
            (0.33, 0.68, 0.34, 0.05),
        ],
        "title-only" => &[(0.08, 0.1, 0.14, 0.07), (0.08, 0.23, 0.45, 0.11)],
        _ => &[],
    }
}

fn font_families(app: &LythosApp) -> Vec<String> {
    let Some(entry) = app.session.active().and_then(|d| d.archive().get("fonts.css")) else {
        return Vec::new();
    };
    let css = String::from_utf8_lossy(&entry.bytes);
    let mut out: Vec<String> = Vec::new();
    for part in css.split("font-family:").skip(1) {
        let name: String = part
            .trim_start()
            .trim_start_matches(['\'', '"'])
            .chars()
            .take_while(|c| *c != '\'' && *c != '"' && *c != ';')
            .collect();
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn font_group(app: &mut LythosApp, ui: &mut Ui) {
    let sel = app.selected_block();
    let editing = app.edit.is_active();
    let on = sel.is_some() && !editing;
    let st = app.edit.active.as_ref().map(|e| e.state).unwrap_or_default();
    let inline = match app.edit.active.as_ref() {
        Some(e) => matches!(e.kind, Kind::Title | Kind::Text | Kind::Html),
        None => sel.as_ref().is_some_and(|t| matches!(t.kind, Kind::Title | Kind::Text)),
    };
    let size = sel.as_ref().and_then(|t| app.session.active()?.font_px(t.slide, t.block)).map_or(0.0, f64::round);
    let family = sel
        .as_ref()
        .and_then(|t| app.session.block(t.slide, t.block)?.style_value("fontFamily"))
        .map(crate::format::first_family)
        .unwrap_or_default()
        .to_owned();
    let mut cmd: Option<(&'static str, Value)> = None;
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                dropdown(ui, "Font", &family, 130.0, on, |ui| {
                    for f in font_families(app) {
                        if ui.button(&f).clicked() {
                            cmd = Some(("format.font", json!({ "family": f })));
                            ui.close();
                        }
                    }
                });
                if let Some(v) = spinner(ui, "size", "Font size", size, 2.0, "", 46.0).filter(|_| on) {
                    cmd = Some(("format.size", json!({ "px": v })));
                }
                if icon_toggle(ui, Icon::FontGrow, "Grow font", on, false).clicked() {
                    cmd = Some(("format.grow", json!({})));
                }
                if icon_toggle(ui, Icon::FontShrink, "Shrink font", on, false).clicked() {
                    cmd = Some(("format.shrink", json!({})));
                }
            });
            ui.horizontal(|ui| {
                let marks = [
                    (
                        Icon::Bold,
                        "format.bold",
                        if cfg!(target_os = "macos") { "Bold (⌘B)" } else { "Bold (Ctrl+B)" },
                        st.bold,
                    ),
                    (
                        Icon::Italic,
                        "format.italic",
                        if cfg!(target_os = "macos") { "Italic (⌘I)" } else { "Italic (Ctrl+I)" },
                        st.italic,
                    ),
                    (
                        Icon::Underline,
                        "format.underline",
                        if cfg!(target_os = "macos") { "Underline (⌘U)" } else { "Underline (Ctrl+U)" },
                        st.underline,
                    ),
                    (Icon::Superscript, "format.sup", "Superscript", st.sup),
                    (Icon::Subscript, "format.sub", "Subscript", st.sub),
                    (Icon::Strikethrough, "format.strike", "Strikethrough", st.strike),
                ];
                for (icon, id, tip, active) in marks {
                    if icon_toggle(ui, icon, tip, inline, active).clicked() {
                        app.run_command(id);
                    }
                }
                let can = on || (editing && inline);
                let last = app.ui.text_colour.clone().unwrap_or_else(|| "var(--ink)".to_owned());
                let bar = crate::colour::shown(app, &last).unwrap_or(Color32::from_rgb(0x1D, 0x1A, 0x17));
                let (main, arrow) =
                    lythos_chrome::widgets::color_split(ui, Icon::FontColor, "Text colour", bar, can);
                let mut colour = main.clicked().then_some(last);
                if can {
                    egui::Popup::menu(&arrow).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(
                        |ui| {
                            if let Some(v) = crate::colour::menu(app, ui) {
                                colour = Some(v);
                                ui.close();
                            }
                        },
                    );
                }
                if let Some(v) = colour {
                    if !v.is_empty() {
                        app.ui.text_colour = Some(v.clone());
                    }
                    if editing {
                        app.edit_colour(&v);
                    } else if v.is_empty() {
                        cmd = Some(("block.style", json!({ "unset": ["color"] })));
                    } else {
                        cmd = Some(("format.colour", json!({ "value": v })));
                    }
                }
                if icon_toggle(
                    ui,
                    Icon::Equation,
                    if cfg!(target_os = "macos") { "Inline maths (⌘M)" } else { "Inline maths (Ctrl+M)" },
                    inline,
                    st.maths,
                )
                .clicked()
                {
                    app.open_inline_popover();
                }
                if icon_toggle(ui, Icon::ClearFormatting, "Clear formatting", on, false).clicked() {
                    cmd = Some(("format.clear", json!({})));
                }
            });
        });
    });
    if let Some((id, p)) = cmd {
        app.run_on_block(id, p);
    }
}

fn paragraph_group(app: &mut LythosApp, ui: &mut Ui) {
    let sel = app.selected_block();
    let on = sel.is_some() && !app.edit.is_active();
    let st = app.edit.active.as_ref().map(|e| e.state).unwrap_or_default();
    let block = sel.as_ref().and_then(|t| app.session.block(t.slide, t.block));
    let cur = block.and_then(|b| b.style_value("textAlign")).unwrap_or("left");
    let lh = block.and_then(|b| b.style_value("lineHeight")?.parse().ok()).unwrap_or(1.12);
    let bal = block.and_then(|b| b.style_value("textWrap")) == Some("balance");
    let mut cmd: Option<(&'static str, Value)> = None;
    let lists_on = match app.edit.active.as_ref() {
        Some(e) => matches!(e.kind, Kind::Text | Kind::Html),
        None => sel.as_ref().is_some_and(|t| t.kind == Kind::Text),
    };
    let mut list: Option<bool> = None;
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                for (icon, ordered, tip, active) in [
                    (Icon::Bullets, false, "Bullets", st.bullets),
                    (Icon::Numbering, true, "Numbering", st.numbering),
                ] {
                    if icon_toggle(ui, icon, tip, lists_on, active).clicked() {
                        list = Some(ordered);
                    }
                }
                for (icon, v, tip) in [
                    (Icon::AlignLeft, "left", "Align left"),
                    (Icon::AlignCenter, "center", "Centre"),
                    (Icon::AlignRight, "right", "Align right"),
                ] {
                    if icon_toggle(ui, icon, tip, on, cur == v).clicked() {
                        cmd = Some(("format.align", json!({ "value": v })));
                    }
                }
            });
            ui.horizontal(|ui| {
                if let Some(v) = spinner(ui, "lh", "Line height", lh, 0.04, "", 60.0).filter(|_| on) {
                    cmd = Some(("format.line_height", json!({ "value": v })));
                }
                if small_button(ui, Icon::LineSpacing, "Balance", on, bal)
                    .on_hover_text("Balance the lines of a heading")
                    .clicked()
                {
                    cmd = Some(("format.balance", json!({})));
                }
            });
        });
    });
    if let Some((id, p)) = cmd {
        app.run_on_block(id, p);
    }
    if let Some(ordered) = list {
        app.toggle_list(ordered);
    }
}

fn insert_group(app: &mut LythosApp, ui: &mut Ui) {
    let ready = ready(app);
    group(ui, |ui| {
        if big_button(ui, Icon::TextBox, "Text", ready).clicked() {
            app.run_command("insert.text");
        }
        if big_button(ui, Icon::Equation, "Equation", ready).clicked() {
            app.insert_equation();
        }
        if big_button(ui, Icon::Picture, "Picture", ready && app.services.pick_picture.is_some()).clicked() {
            app.insert_picture_file();
        }
        let (main, arrow) = big_button_ex(ui, Icon::Shapes, "Box", ready, true, app.ui.gallery_open);
        if main.on_hover_text("Boxes from this deck").clicked() || arrow.is_some_and(|a| a.clicked()) {
            app.ui.gallery_open = !app.ui.gallery_open;
        }
        let can = ready && app.scene_ready();
        if big_button(ui, Icon::Pin, "3D Label", can).clicked() {
            app.begin_label();
        }
    });
}

fn styles_group(app: &mut LythosApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let sel = app.selected_block();
    let cur = sel.as_ref().map(|s| s.kind);
    let can = sel.is_some() && !app.edit.is_active() && !matches!(cur, Some(Kind::Tex | Kind::Img));
    let mut pick: Option<&str> = None;
    group(ui, |ui| {
        ui.vertical(|ui| {
            for pair in [
                [("Tag", "tag", Kind::Tag), ("Title", "title", Kind::Title)],
                [("Paragraph", "text", Kind::Text), ("f(x) maths", "maths", Kind::Tex)],
            ] {
                ui.horizontal(|ui| {
                    for (label, id, kind) in pair {
                        let (r, resp) = ui.allocate_exact_size(
                            vec2(78.0, 30.0),
                            if can || id == "maths" { Sense::click() } else { Sense::hover() },
                        );
                        let on = cur == Some(kind);
                        ui.painter().rect(
                            r,
                            CornerRadius::same(6),
                            if resp.hovered() { t.hover } else { t.card },
                            Stroke::new(if on { 2.0 } else { 1.0 }, if on { t.accent } else { t.card_border }),
                            egui::StrokeKind::Inside,
                        );
                        let ink = if can || id == "maths" { t.text } else { t.text_faint };
                        match id {
                            "tag" => {
                                let chip = Rect::from_center_size(r.center(), vec2(40.0, 14.0));
                                ui.painter().rect_filled(chip, 2.0, Color32::from_rgb(0x8E, 0x1F, 0x0E));
                                ui.painter().text(
                                    chip.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "TAG",
                                    theme::font(9.0),
                                    Color32::WHITE,
                                );
                            }
                            "title" => {
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "Title",
                                    egui::FontId::new(15.0, egui::FontFamily::Proportional),
                                    ink,
                                );
                            }
                            "maths" => {
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "f(x)",
                                    egui::FontId::new(13.0, egui::FontFamily::Proportional),
                                    ink,
                                );
                            }
                            _ => {
                                ui.painter().text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    theme::font(11.0),
                                    ink,
                                );
                            }
                        }
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                        if resp.on_hover_text(label).clicked() && !on {
                            pick = Some(id);
                        }
                    }
                });
            }
        });
    });
    match pick {
        Some("maths") => {
            if app.edit.is_active() {
                app.open_inline_popover();
            } else {
                app.insert_equation();
            }
        }
        Some(k) => app.run_on_block("block.kind", json!({ "kind": k })),
        None => {}
    }
}

fn arrange_group(app: &mut LythosApp, ui: &mut Ui) {
    let on = app.session.active().is_some_and(|d| !d.selection.targets.is_empty());
    let pane_open = !app.ui.pane_hidden;
    group(ui, |ui| {
        let (main, arrow) = big_button_ex(ui, Icon::Arrange, "Arrange", on, true, false);
        if let (true, Some(arrow)) = (on, arrow.as_ref()) {
            lythos_chrome::widgets::split_menu(&main, arrow, |ui| crate::arrange::menu(app, ui));
        }
        if big_button_ex(ui, Icon::SelectionPane, "Format Pane", app.session.active().is_some(), false, pane_open)
            .0
            .on_hover_text("Show or hide the Format pane")
            .clicked()
        {
            app.ui.pane_hidden = !app.ui.pane_hidden;
        }
    });
}

fn insert(app: &mut LythosApp, ui: &mut Ui) {
    let ready = ready(app);
    let scene = ready && app.scene_ready();
    group(ui, |ui| {
        new_slide_button(app, ui, scene, false);
        rows(ui, |ui| {
            if small_button(ui, Icon::AddAnimation, "Continue card", scene, false).clicked() {
                app.run("shot.continue", json!({}));
            }
            if small_button(ui, Icon::DuplicateSlide, "Duplicate", scene, false).clicked() {
                app.slide_command("shot.duplicate");
            }
        });
    });
    group(ui, |ui| {
        for (icon, label, kind, free) in [
            (Icon::Bookmark, "Tag", "tag", false),
            (Icon::WordArt, "Title", "title", false),
            (Icon::AlignLeft, "Paragraph", "text", false),
            (Icon::TextBox, "Text Box", "text", true),
        ] {
            if big_button(ui, icon, label, ready).clicked() {
                app.run("insert.text", json!({ "kind": kind, "free": free }));
            }
        }
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Equation, "Equation", ready).clicked() {
            app.insert_equation();
        }
        let editing = app.edit.is_active();
        rows(ui, |ui| {
            if small_button(ui, Icon::InkToMath, "Inline maths", editing, false)
                .on_hover_text(if cfg!(target_os = "macos") {
                    "⌘M, in a title or paragraph being edited"
                } else {
                    "Ctrl+M, in a title or paragraph being edited"
                })
                .clicked()
            {
                app.open_inline_popover();
            }
            if small_button(ui, Icon::Symbol, "Symbol", ready, false)
                .on_hover_text("Insert an equation, with its symbol gallery")
                .clicked()
            {
                app.insert_equation();
            }
        });
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Picture, "Picture", ready && app.services.pick_picture.is_some()).clicked() {
            app.insert_picture_file();
        }
        rows(ui, |ui| {
            let from = small_button(ui, Icon::Folder, "From archive", ready, false)
                .on_hover_text("Pictures already in this deck");
            if ready {
                egui::Popup::menu(&from).show(|ui| crate::arrange::deck_pictures(app, ui));
            }
            if small_button(ui, Icon::ChangePicture, "Replace texture", ready, false)
                .on_hover_text("Replace a scene texture with another picture")
                .clicked()
            {
                app.ui.backstage_page = crate::backstage::Page::Info;
                app.ui.backstage = true;
            }
        });
    });
    group(ui, |ui| {
        let open = app.ui.gallery_open;
        if big_button_ex(ui, Icon::Layout, "Boxes", ready, false, open)
            .0
            .on_hover_text("Boxes from this deck")
            .clicked()
        {
            app.ui.gallery_open = !open;
        }
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Pin, "3D Label", scene).on_hover_text("Click the stage to place it").clicked() {
            app.begin_label();
        }
        let can_link = ready && app.selected_block().is_some_and(|x| matches!(x.kind, Kind::Title | Kind::Text));
        if big_button(ui, Icon::Link, "Link", can_link)
            .on_hover_text("Select a title or paragraph first")
            .clicked()
        {
            app.ui.link = Some(String::new());
        }
    });
}

fn format_pane_button(app: &mut LythosApp, ui: &mut Ui) {
    let open = !app.ui.pane_hidden;
    if big_button_ex(ui, Icon::SelectionPane, "Format Pane", true, false, open).0.clicked() {
        app.ui.pane_hidden = !app.ui.pane_hidden;
    }
}

fn box_format(app: &mut LythosApp, ui: &mut Ui) {
    let Some(t) = app.selected_block() else { return };
    let target = json!({ "slide": t.slide, "block": t.block });
    group(ui, |ui| {
        if big_button(ui, Icon::Plus, "Add\nitem", true).clicked() {
            app.run("box.item_add", json!({ "target": target }));
        }
        if big_button(ui, Icon::DeleteSlide, "Remove\nitem", true).clicked() {
            app.run("box.item_remove", json!({ "target": target }));
        }
        format_pane_button(app, ui);
    });
}

fn picture_format(app: &mut LythosApp, ui: &mut Ui) {
    if app.selected_block().is_none() {
        return;
    }
    group(ui, |ui| {
        if big_button(ui, Icon::ChangePicture, "Replace\npicture", app.services.pick_picture.is_some()).clicked() {
            crate::arrange::replace_picture(app);
        }
        format_pane_button(app, ui);
    });
}

fn design(app: &mut LythosApp, ui: &mut Ui) {
    crate::scene::palette(app, ui);
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.label(
                egui::RichText::new("Page size").font(theme::font(12.0)).color(Tokens::get(ui.ctx()).text_dim),
            );
            let current = app.session.active().and_then(lythos_engine::DocState::page_size);
            let names = lythos_engine::PAGE_SIZES.map(|p| p.0);
            if let Some(i) =
                lythos_chrome::widgets::segmented(ui, &names, current.unwrap_or(usize::MAX), current.is_some())
                && let Ok(size) = lythos_engine::cmd::file::PageSize::parse(names[i])
            {
                app.run_typed(size);
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.label(egui::RichText::new("Camera").font(theme::font(12.0)).color(Tokens::get(ui.ctx()).text_dim));
            let d = app.session.active();
            let ready = d.is_some_and(|d| d.level >= lythos_model::Level::Scene);
            // A deck with its own way of moving is left showing neither until one is chosen.
            let current = match d {
                Some(d) if d.stage().is_some_and(|s| s.camera.as_deref() == Some("cut")) => 1,
                Some(d) if d.page_size().is_some() => 0,
                _ => usize::MAX,
            };
            if let Some(i) = lythos_chrome::widgets::segmented(ui, &["Fly", "Cut"], current, ready) {
                let cam = if i == 1 {
                    lythos_engine::cmd::scene::DesignCamera::cut()
                } else {
                    lythos_engine::cmd::scene::DesignCamera::fly()
                };
                app.run_typed(cam);
            }
        });
    });
    group(ui, |ui| {
        if big_button(ui, Icon::Fonts, "Add Font", ready(app) && app.services.pick_font.is_some())
            .on_hover_text("woff2, woff, ttf or otf")
            .clicked()
        {
            app.add_font_file();
        }
    });
}

fn view(app: &mut LythosApp, ui: &mut Ui) {
    use crate::state::{Strip, UiState};
    use lythos_chrome::widgets::check_item;
    let normal = app.ui.view == crate::state::ViewMode::Normal;
    group(ui, |ui| {
        if big_button_ex(ui, Icon::ViewNormal, "Normal", true, false, normal).0.clicked() {
            app.ui.view = crate::state::ViewMode::Normal;
        }
        if big_button_ex(ui, Icon::ViewSorter, "Shot Sorter", true, false, !normal).0.clicked() {
            app.ui.view = crate::state::ViewMode::Sorter;
        }
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            if check_item(ui, "Thumbnails", true, app.ui.show_thumbs).clicked() {
                app.ui.show_thumbs = !app.ui.show_thumbs;
            }
            if check_item(ui, "Format pane", true, !app.ui.pane_hidden).clicked() {
                app.ui.pane_hidden = !app.ui.pane_hidden;
            }
            if check_item(ui, "Timeline", true, app.ui.show_strip && app.ui.strip == Strip::Timeline).clicked() {
                app.ui.toggle_strip(Strip::Timeline);
            }
        });
        rows(ui, |ui| {
            if check_item(ui, "Notes", true, app.ui.show_strip && app.ui.strip == Strip::Notes).clicked() {
                app.ui.toggle_strip(Strip::Notes);
            }
            if check_item(ui, "Card outline", true, app.ui.card_outline).clicked() {
                app.ui.card_outline = !app.ui.card_outline;
            }
            if check_item(ui, "Safe margin", true, app.ui.safe_margin).clicked() {
                app.ui.safe_margin = !app.ui.safe_margin;
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            if small_button(ui, Icon::FitToWindow, "Fit", true, app.ui.zoom.is_none()).clicked() {
                app.ui.zoom = None;
            }
            if small_button(ui, Icon::ZoomGlass, "100 %", true, false).clicked() {
                app.ui.zoom = Some(1.0);
            }
        });
        rows(ui, |ui| {
            if small_button(ui, Icon::ZoomIn, "Zoom in", true, false).clicked() {
                app.ui.zoom_by(1.25);
            }
            if small_button(ui, Icon::ZoomOut, "Zoom out", true, false).clicked() {
                app.ui.zoom_by(1.0 / 1.25);
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            if let Some(i) = lythos_chrome::widgets::segmented(ui, &UiState::THEMES, app.ui.theme_mode, true) {
                app.ui.set_theme(i);
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            if check_item(ui, "Snap to card", true, app.ui.snap_card).clicked() {
                app.ui.snap_card = !app.ui.snap_card;
            }
            if check_item(ui, "Snap to centre", true, app.ui.snap_centre).clicked() {
                app.ui.snap_centre = !app.ui.snap_centre;
            }
            if check_item(ui, "Snap to blocks", true, app.ui.snap_blocks).clicked() {
                app.ui.snap_blocks = !app.ui.snap_blocks;
            }
        });
    });
}
