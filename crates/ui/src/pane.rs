use egui::RichText;
use lythos_engine::{
    Rect,
    cmd::layout::{POSITION_PERCENT, WIDTH_PERCENT},
};
use lythos_model::{BoxKind, Kind};
use serde_json::{Value, json};

use crate::app::{LythosApp, SelectedBlock};
use crate::theme::{self, Tokens};

pub fn show(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(t) = app.selected_block() else { return };
    let box_kind = t.box_kind(app);
    let (title, first_tab) = match (t.kind, box_kind) {
        (Kind::Img, _) => ("Format Picture", "Picture"),
        (Kind::Tex, _) => ("Format Equation", "Maths"),
        (_, Some(_)) => ("Format Box", "Box"),
        (Kind::Html, _) => ("Format Block", "Block"),
        _ => ("Format Text", "Text"),
    };
    if lythos_chrome::widgets::pane_title(ui, title) {
        app.ui.pane_hidden = true;
    }
    let mut tab = app.ui.pane_tab;
    if let Some(i) = lythos_chrome::widgets::pill_tabs(ui, &[first_tab, "Position", "Entrance"], tab) {
        tab = i;
    }
    app.ui.pane_tab = tab;
    ui.add_space(6.0);
    match tab {
        1 => position_tab(app, ui, tk, &t),
        2 => entrance_tab(app, ui, tk, &t),
        _ => match (t.kind, box_kind) {
            (Kind::Img, _) => picture_tab(app, ui, tk, &t),
            (_, Some(bk)) => box_tab(app, ui, tk, &t, bk),
            (Kind::Tex, _) => crate::equation::pane_tab(app, ui, tk, t.slide, t.block),
            (Kind::Tag | Kind::Title | Kind::Text, _) => crate::format::text_tab(app, ui, tk, &t),
            _ => {}
        },
    }
}

pub(crate) fn row(ui: &mut egui::Ui, tk: &Tokens, label: &str, body: impl FnOnce(&mut egui::Ui, egui::Id)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let l = ui.label(RichText::new(label).font(theme::font(12.0)).color(tk.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| body(ui, l.id));
    });
}

/// Keep a draft only while editing. Unfocused fields follow undo and external changes.
pub(crate) fn draft_text(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: &str,
    edit: impl FnOnce(&mut egui::Ui, &mut String) -> egui::Response,
) -> Option<String> {
    let mut text = ui.data_mut(|d| d.remove_temp::<String>(id)).unwrap_or_else(|| current.to_owned());
    let response = edit(ui, &mut text);
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
        None
    } else {
        (response.lost_focus() && text != current).then_some(text)
    }
}

fn field(
    ui: &mut egui::Ui,
    salt: &'static str,
    t: &SelectedBlock,
    current: &str,
    hint: &str,
    width: f32,
    lid: egui::Id,
) -> Option<String> {
    let id = egui::Id::unique(salt).with((t.slide, t.block));
    draft_text(ui, id, current, |ui, v| {
        ui.add(egui::TextEdit::singleline(v).hint_text(hint).desired_width(width)).labelled_by(lid)
    })
}

pub(crate) fn draft_px(
    ui: &mut egui::Ui,
    id: egui::Id,
    current: Option<f64>,
    edit: impl FnOnce(&mut egui::Ui, &mut f64) -> egui::Response,
) -> Option<f64> {
    let mut v = ui.data_mut(|d| d.remove_temp::<f64>(id)).unwrap_or_else(|| current.unwrap_or_default());
    let r = edit(ui, &mut v);
    if r.drag_stopped() || r.lost_focus() {
        return current.is_none_or(|c| (c - v).abs() > 0.05).then_some(v);
    }
    if r.dragged() || r.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, v));
    }
    None
}

fn px_field(
    ui: &mut egui::Ui,
    salt: &'static str,
    t: &SelectedBlock,
    current: Option<f64>,
    lid: egui::Id,
    enabled: bool,
    range: std::ops::RangeInclusive<f64>,
) -> Option<f64> {
    let id = egui::Id::unique(salt).with((t.slide, t.block));
    draft_px(ui, id, current, |ui, v| {
        ui.add_enabled(enabled, egui::DragValue::new(v).range(range).speed(1.0).max_decimals(1)).labelled_by(lid)
    })
}

pub(crate) fn position_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &SelectedBlock) {
    let Some(d) = app.session.active() else { return };
    let dims = d.stage_dimensions();
    let rect = d.live.rects.block(t.slide, t.block).map(|b| b.rect);
    let Some(blk) = d.block(t.slide, t.block) else { return };
    let target = json!({ "slide": t.slide, "block": t.block });
    let free = t.free;
    let place = |r| ("block.box", json!({ "target": target, "box": dims.placement(r) }));
    let pixels = |range: std::ops::RangeInclusive<f64>, total: f64| {
        range.start() * total / 100.0..=range.end() * total / 100.0
    };
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    ui.label(RichText::new("Position and size").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "Placement", |ui, _| {
        if ui.selectable_label(free, "Free").clicked()
            && !free
            && let Some(r) = rect
        {
            run.push(place(r));
        }
        if ui.selectable_label(!free, "In card").clicked() && free {
            run.push(("block.box", json!({ "target": target, "box": null })));
        }
    });
    let mut r = rect.unwrap_or_default();
    if let Some(b) = &blk.box_ {
        r.x = b.x / 100.0 * dims.w;
        r.y = b.y / 100.0 * dims.h;
        r.w = b.w / 100.0 * dims.w;
    }
    ui.horizontal(|ui| {
        let lx = ui.label(RichText::new("X").font(theme::font(12.0)).color(tk.text_dim));
        if let Some(v) = px_field(ui, "pos-x", t, Some(r.x), lx.id, free, pixels(POSITION_PERCENT, dims.w)) {
            run.push(place(Rect { x: v, ..r }));
        }
        let ly = ui.label(RichText::new("Y").font(theme::font(12.0)).color(tk.text_dim));
        if let Some(v) = px_field(ui, "pos-y", t, Some(r.y), ly.id, free, pixels(POSITION_PERCENT, dims.h)) {
            run.push(place(Rect { y: v, ..r }));
        }
    });
    ui.horizontal(|ui| {
        let lw = ui.label(RichText::new("W").font(theme::font(12.0)).color(tk.text_dim));
        let width = if free { pixels(WIDTH_PERCENT, dims.w) } else { 40.0..=1600.0 };
        if let Some(v) = px_field(ui, "pos-w", t, Some(r.w), lw.id, free || rect.is_some(), width) {
            if free {
                run.push(place(Rect { w: v, ..r }));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "maxWidth": format!("{v:.1}px") } })));
            }
        }
        ui.label(RichText::new("H").font(theme::font(12.0)).color(tk.text_dim));
        ui.label(
            RichText::new(rect.map_or("auto".into(), |r| format!("auto ({:.0})", r.h)))
                .font(theme::font(12.0))
                .color(tk.text_faint),
        );
    });
    let above = blk
        .style_value("marginTop")
        .and_then(|v| v.strip_suffix("vh")?.parse::<f64>().ok())
        .map(|vh| vh / 100.0 * dims.h);
    row(ui, tk, "Space above", |ui, lid| {
        if let Some(v) = px_field(ui, "pos-above", t, above, lid, true, 0.0..=600.0) {
            run.push(("block.style", json!({ "target": target, "set": { "marginTop": format!("{v:.1}px") } })));
        }
    });
    for (id, p) in run {
        app.run(id, p);
    }
}

pub(crate) fn entrance_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &SelectedBlock) {
    let blocks =
        app.session.active().and_then(|d| d.slide(t.slide)).map_or(&[][..], |slide| slide.blocks.as_slice());
    let visible = blocks.iter().enumerate().filter(|(_, block)| block.hidden != Some(true));
    let order = visible.clone().take_while(|(index, _)| *index <= t.block).count();
    let n = visible.count();
    ui.label(RichText::new("Entrance").font(theme::bold(12.0)).color(tk.text));
    ui.label(
        RichText::new(format!("Fade and rise, order {order} of {n}")).font(theme::font(12.0)).color(tk.text_dim),
    );
}

fn picture_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &SelectedBlock) {
    let Some(d) = app.session.active() else { return };
    let Some(blk) = d.block(t.slide, t.block) else { return };
    let target = json!({ "slide": t.slide, "block": t.block });
    let path = blk.img.as_deref().unwrap_or_default();
    let natural = d.archive().get(path).and_then(|e| {
        let (w, h) = lythos_model::image_size(&e.bytes)?;
        Some(format!("{w} × {h} px · {}", crate::backstage::human_size(e.bytes.len() as u64)))
    });
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    let mut replace = false;
    ui.label(RichText::new("Picture").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "File", |ui, _| {
        ui.label(RichText::new(path).monospace().size(11.0));
    });
    row(ui, tk, "Original size", |ui, _| {
        ui.label(
            RichText::new(natural.as_deref().unwrap_or("unknown")).font(theme::font(12.0)).color(tk.text_dim),
        );
    });
    row(ui, tk, "Replace", |ui, _| {
        if ui.button("Choose…").clicked() {
            replace = true;
        }
    });
    row(ui, tk, "Fit", |ui, _| {
        let cur = blk.style_value("objectFit").unwrap_or("contain");
        for v in ["cover", "contain"] {
            if ui.selectable_label(cur == v, v).clicked() && cur != v {
                run.push(("block.style", json!({ "target": target, "set": { "objectFit": v } })));
            }
        }
    });
    for (label, salt, key, hint, width) in [
        ("Corner radius", "pic-radius", "borderRadius", "0", 70.0),
        ("Border", "pic-border", "border", "1px solid #888", 130.0),
        ("Shadow", "pic-shadow", "boxShadow", "0 8px 30px #0003", 130.0),
        ("Opacity", "pic-opacity", "opacity", "1", 60.0),
    ] {
        row(ui, tk, label, |ui, lid| {
            let current = blk.style_value(key).unwrap_or_default();
            if let Some(v) = field(ui, salt, t, current, hint, width, lid) {
                let patch = if v.trim().is_empty() {
                    json!({ "target": target, "unset": [key] })
                } else {
                    json!({ "target": target, "set": { (key): v.trim() } })
                };
                run.push(("block.style", patch));
            }
        });
    }
    let alt = blk.alt.as_deref().unwrap_or_default();
    ui.label(RichText::new("Alt text").font(theme::font(12.0)).color(tk.text_dim));
    let id = egui::Id::unique("pic-alt").with((d.uid, t.slide, t.block));
    if let Some(v) = draft_text(ui, id, alt, |ui, v| {
        ui.add(
            egui::TextEdit::multiline(v)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("Describe the picture"),
        )
    }) {
        run.push(("block.alt", json!({ "target": target, "text": v })));
    }
    if ui.button("Reset size").clicked() {
        run.push(("block.place", json!({ "target": target, "unset": ["maxWidth", "width", "height"] })));
    }
    if replace
        && let Some(pick) = app.services.pick_picture.as_mut()
        && let Some(p) = pick()
    {
        run.push(("block.img_replace", json!({ "target": target, "from": p })));
    }
    for (id, p) in run {
        app.run(id, p);
    }
}

fn box_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &SelectedBlock, bk: BoxKind) {
    let Some(blk) = app.session.block(t.slide, t.block) else {
        return;
    };
    let html = blk.html.as_deref().unwrap_or_default();
    let target = json!({ "slide": t.slide, "block": t.block });
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    ui.label(RichText::new("Box").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "Kind", |ui, _| {
        ui.label(RichText::new(bk.label()).font(theme::font(12.0)).color(tk.text_dim));
    });
    let border = blk.style_value("border").unwrap_or_default();
    let outline = border.split_whitespace().next_back();
    let width = border.split_whitespace().next().and_then(|w| w.strip_suffix("px")?.parse::<f64>().ok());
    for (label, salt, prop, current, hint) in [
        ("Fill", "box-fill", "fill", blk.style_value("background"), "#FFF8EE"),
        ("Outline", "box-outline", "outline", outline, "#8E1F0E"),
        ("Corner radius", "box-radius", "radius", blk.style_value("borderRadius"), "10px"),
        ("Shadow", "box-shadow", "shadow", blk.style_value("boxShadow"), "0 8px 30px #0003"),
        ("Padding", "box-pad", "padding", blk.style_value("padding"), "11px 16px"),
    ] {
        row(ui, tk, label, |ui, lid| {
            if let Some(v) =
                field(ui, salt, t, current.unwrap_or_default(), hint, 120.0, lid).filter(|v| !v.trim().is_empty())
            {
                run.push(("box.set", json!({ "target": target, "prop": prop, "value": v.trim() })));
            }
        });
        if prop == "outline" {
            row(ui, tk, "Outline width", |ui, lid| {
                if let Some(v) = px_field(ui, "box-ow", t, Some(width.unwrap_or(1.5)), lid, true, 0.0..=20.0) {
                    run.push(("box.set", json!({ "target": target, "prop": "outlineWidth", "value": v })));
                }
            });
        }
    }
    ui.add_space(6.0);
    ui.label(RichText::new("Parts").font(theme::bold(12.0)).color(tk.text));
    let parts = lythos_model::box_parts(html);
    let sp = lythos_model::split_box(html);
    let items = sp.as_ref().and_then(|s| lythos_model::box_items(bk, s));
    let sel_id = egui::Id::unique("box-part").with((t.slide, t.block));
    let mut sel: usize = ui.data_mut(|d| d.get_temp(sel_id)).unwrap_or(0);
    egui::Frame::new().stroke(egui::Stroke::new(1.0, tk.card_border)).inner_margin(egui::Margin::same(4)).show(
        ui,
        |ui| {
            for (i, p) in parts.iter().enumerate() {
                let r = ui.selectable_label(sel == i, format!("{} · {}", p.role, p.summary));
                if r.clicked() {
                    sel = i;
                }
            }
        },
    );
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
    ui.horizontal(|ui| {
        let has_items = items.is_some();
        // The index of the item a part belongs to (a definition's term and definition are one item).
        let item_ix = items.as_ref().and_then(|g| g.iter().position(|r| r.contains(&sel)));
        if ui
            .add_enabled(has_items, egui::Button::new("Add item"))
            .on_disabled_hover_text("This kind of box has no repeating items")
            .clicked()
        {
            run.push(("box.item_add", json!({ "target": target })));
        }
        if ui.add_enabled(item_ix.is_some(), egui::Button::new("Remove")).clicked()
            && let Some(i) = item_ix
        {
            run.push(("box.item_remove", json!({ "target": target, "index": i })));
        }
        if ui.add_enabled(item_ix.is_some_and(|i| i > 0), egui::Button::new("Up")).clicked()
            && let Some(i) = item_ix
        {
            run.push(("box.item_move", json!({ "target": target, "index": i, "to": i - 1 })));
        }
        if ui
            .add_enabled(
                item_ix.is_some_and(|i| items.as_ref().is_some_and(|g| i + 1 < g.len())),
                egui::Button::new("Down"),
            )
            .clicked()
            && let Some(i) = item_ix
        {
            run.push(("box.item_move", json!({ "target": target, "index": i, "to": i + 1 })));
        }
    });
    for (id, p) in run {
        app.run(id, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfocused_fields_follow_the_document_after_undo() {
        egui::__run_test_ui(|ui| {
            let id = egui::Id::unique("field");
            for current in ["edited", "original"] {
                let commit = draft_text(ui, id, current, |ui, value| {
                    assert_eq!(value, current);
                    ui.text_edit_singleline(value)
                });
                assert!(commit.is_none());
            }
        });
    }
}
