//! The Format pane: one pane whose title and tabs follow the selection. Text,
//! Box and Picture each have a content tab; every block also has Position and Entrance. Fields
//! commit on Enter or when they lose focus, and each commit is one engine command.

use egui::{RichText, vec2};
use lythos_model::{BoxKind, Kind};
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::theme::{self, Tokens};

/// Which block the pane is about and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneTarget {
    pub slide: usize,
    pub block: usize,
    pub kind: Kind,
    pub box_kind: Option<BoxKind>,
    pub free: bool,
}

pub fn target(app: &LythosApp) -> Option<PaneTarget> {
    let d = app.session.active()?;
    let [lythos_engine::Target::Block { slide, block }] = d.selection.targets.as_slice() else { return None };
    let b = d.block(*slide, *block)?;
    let box_kind = if b.kind() == Kind::Html { b.html.as_deref().and_then(lythos_model::recognise_box) } else { None };
    Some(PaneTarget { slide: *slide, block: *block, kind: b.kind(), box_kind, free: b.box_.is_some() })
}

fn title_of(t: &PaneTarget) -> &'static str {
    match (t.kind, t.box_kind) {
        (Kind::Img, _) => "Format Picture",
        (Kind::Tex, _) => "Format Equation",
        (_, Some(_)) => "Format Box",
        (Kind::Html, None) => "Format Block",
        _ => "Format Text",
    }
}

fn first_tab(t: &PaneTarget) -> &'static str {
    match (t.kind, t.box_kind) {
        (Kind::Img, _) => "Picture",
        (_, Some(_)) => "Box",
        (Kind::Tex, _) => "Maths",
        (Kind::Html, None) => "Block",
        _ => "Text",
    }
}

pub fn show(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(t) = target(app) else { return };
    if lythos_chrome::widgets::pane_title(ui, title_of(&t)) {
        app.ui.pane_hidden = true;
    }
    let mut tab = app.ui.pane_tab;
    if let Some(i) = lythos_chrome::widgets::pill_tabs(ui, &[first_tab(&t), "Position", "Entrance"], tab) {
        tab = i;
    }
    app.ui.pane_tab = tab;
    ui.add_space(6.0);
    match tab {
        1 => position_tab(app, ui, tk, &t),
        2 => entrance_tab(app, ui, tk, &t),
        _ => match (t.kind, t.box_kind) {
            (Kind::Img, _) => picture_tab(app, ui, tk, &t),
            (_, Some(bk)) => box_tab(app, ui, tk, &t, bk),
            (Kind::Tex, _) => crate::equation::pane_tab(app, ui, tk, t.slide, t.block),
            (Kind::Tag | Kind::Title | Kind::Text, _) => crate::format::text_tab(app, ui, tk),
            _ => {}
        },
    }
}

pub(crate) fn row(ui: &mut egui::Ui, tk: &Tokens, label: &str, body: &mut dyn FnMut(&mut egui::Ui, egui::Id)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let l = ui.label(RichText::new(label).font(theme::font(12.0)).color(tk.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| body(ui, l.id));
    });
}

fn block_of<'a>(app: &'a LythosApp, t: &PaneTarget) -> Option<&'a lythos_model::Block> {
    app.session.block(t.slide, t.block)
}

/// How a text field looks and whether it takes input.
#[derive(Clone, Copy)]
struct Look<'a> {
    hint: &'a str,
    width: f32,
    enabled: bool,
}

impl<'a> Look<'a> {
    fn new(hint: &'a str, width: f32) -> Self {
        Look { hint, width, enabled: true }
    }
}

/// A text field that commits when it loses focus and keeps what is typed meanwhile.
fn field(ui: &mut egui::Ui, salt: &'static str, t: &PaneTarget, current: &str, look: Look<'_>, lid: egui::Id) -> Option<String> {
    let (hint, width, enabled) = (look.hint, look.width, look.enabled);
    let id = egui::Id::unique(salt).with((t.slide, t.block));
    let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| current.to_owned());
    let r = ui.add_enabled(enabled, egui::TextEdit::singleline(&mut v).hint_text(hint).desired_width(width)).labelled_by(lid);
    ui.data_mut(|d| d.insert_temp(id, v.clone()));
    if r.lost_focus() && v != current {
        ui.data_mut(|d| d.remove_temp::<String>(id));
        return Some(v);
    }
    if !r.has_focus() {
        ui.data_mut(|d| d.remove_temp::<String>(id));
    }
    None
}

/// A number field in stage pixels; returns the new value when committed.
fn px_field(
    ui: &mut egui::Ui,
    salt: &'static str,
    t: &PaneTarget,
    current: Option<f64>,
    lid: egui::Id,
    enabled: bool,
    range: std::ops::RangeInclusive<f64>,
) -> Option<f64> {
    let id = egui::Id::unique(salt).with((t.slide, t.block));
    let mut v = ui.data_mut(|d| d.get_temp::<f64>(id)).unwrap_or_else(|| current.unwrap_or(0.0));
    let r = ui.add_enabled(enabled, egui::DragValue::new(&mut v).range(range).speed(1.0).max_decimals(1)).labelled_by(lid);
    ui.data_mut(|d| d.insert_temp(id, v));
    if (r.drag_stopped() || r.lost_focus()) && current.is_none_or(|c| (c - v).abs() > 0.05) {
        ui.data_mut(|d| d.remove_temp::<f64>(id));
        return Some(v);
    }
    if !r.dragged() && !r.has_focus() {
        ui.data_mut(|d| d.remove_temp::<f64>(id));
    }
    None
}

// ---------------------------------------------------------------- Position

pub(crate) fn position_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &PaneTarget) {
    let Some(d) = app.session.active() else { return };
    let dm_w = d.stage.as_ref().and_then(|s| s.stage.as_ref()).map_or(1600.0, |s| s.w);
    let dm_h = d.stage.as_ref().and_then(|s| s.stage.as_ref()).map_or(900.0, |s| s.h);
    let rect = d.live.rects.blocks.iter().find(|b| b.index == t.block).map(|b| b.rect);
    let blk = block_of(app, t).cloned().unwrap_or_default();
    let style = blk.style.clone().unwrap_or_default();
    let target = json!({ "slide": t.slide, "block": t.block });
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    ui.label(RichText::new("Position and size").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "Placement", &mut |ui, _| {
        let free = t.free;
        if ui.selectable_label(free, "Free").clicked()
            && !free
            && let Some(r) = rect
        {
            let (x, y, w) = crate::gesture::to_box_percent(r, dm_w, dm_h);
            run.push(("block.box", json!({ "target": target, "box": { "x": x, "y": y, "w": w } })));
        }
        if ui.selectable_label(!free, "In card").clicked() && free {
            run.push(("block.box", json!({ "target": target, "box": null })));
        }
    });
    let (x, y, w, h) = match (&blk.box_, rect) {
        (Some(b), Some(r)) => (b.x / 100.0 * dm_w, b.y / 100.0 * dm_h, b.w / 100.0 * dm_w, Some(r.h)),
        (None, Some(r)) => (r.x, r.y, r.w, Some(r.h)),
        _ => (0.0, 0.0, 0.0, None),
    };
    let free = t.free;
    ui.horizontal(|ui| {
        let lx = ui.label(RichText::new("X").font(theme::font(12.0)).color(tk.text_dim));
        if let Some(v) = px_field(ui, "pos-x", t, Some(x), lx.id, free, -800.0..=2400.0) {
            run.push(("block.box", json!({ "target": target, "box": { "x": v / dm_w * 100.0, "y": y / dm_h * 100.0, "w": w / dm_w * 100.0 } })));
        }
        let ly = ui.label(RichText::new("Y").font(theme::font(12.0)).color(tk.text_dim));
        if let Some(v) = px_field(ui, "pos-y", t, Some(y), ly.id, free, -450.0..=1350.0) {
            run.push(("block.box", json!({ "target": target, "box": { "x": x / dm_w * 100.0, "y": v / dm_h * 100.0, "w": w / dm_w * 100.0 } })));
        }
    });
    ui.horizontal(|ui| {
        let lw = ui.label(RichText::new("W").font(theme::font(12.0)).color(tk.text_dim));
        if let Some(v) = px_field(ui, "pos-w", t, Some(w), lw.id, rect.is_some(), 40.0..=1600.0) {
            if free {
                run.push(("block.box", json!({ "target": target, "box": { "x": x / dm_w * 100.0, "y": y / dm_h * 100.0, "w": v / dm_w * 100.0 } })));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "maxWidth": format!("{v:.1}px") } })));
            }
        }
        ui.label(RichText::new("H").font(theme::font(12.0)).color(tk.text_dim));
        ui.label(RichText::new(h.map_or("auto".into(), |h| format!("auto ({h:.0})"))).font(theme::font(12.0)).color(tk.text_faint));
    });
    let above = style.get("marginTop").and_then(|v| v.strip_suffix("vh")?.parse::<f64>().ok()).map(|vh| vh / 100.0 * dm_h);
    row(ui, tk, "Space above", &mut |ui, lid| {
        if let Some(v) = px_field(ui, "pos-above", t, above, lid, true, 0.0..=600.0) {
            run.push(("block.style", json!({ "target": target, "set": { "marginTop": format!("{v:.1}px") } })));
        }
    });
    for (id, p) in run {
        app.run(id, p);
    }
}

// ---------------------------------------------------------------- Entrance

pub(crate) fn entrance_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &PaneTarget) {
    let blocks = app.session.active().and_then(|d| d.slide(t.slide)).map_or(&[][..], |slide| slide.blocks.as_slice());
    let visible = blocks.iter().enumerate().filter(|(_, block)| block.hidden != Some(true));
    let order = visible.clone().take_while(|(index, _)| *index <= t.block).count();
    let n = visible.count();
    ui.label(RichText::new("Entrance").font(theme::bold(12.0)).color(tk.text));
    ui.label(RichText::new(format!("Fade and rise, order {order} of {n}")).font(theme::font(12.0)).color(tk.text_dim));
}

// ---------------------------------------------------------------- Picture

fn picture_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &PaneTarget) {
    let Some(blk) = block_of(app, t).cloned() else { return };
    let style = blk.style.clone().unwrap_or_default();
    let target = json!({ "slide": t.slide, "block": t.block });
    let path = blk.img.clone().unwrap_or_default();
    let natural = app.session.active().and_then(|d| d.archive.get(&path)).and_then(|e| lythos_model::image_size(&e.bytes));
    let bytes = app.session.active().and_then(|d| d.archive.get(&path)).map_or(0, |e| e.bytes.len());
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    let mut replace = false;
    ui.label(RichText::new("Picture").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "File", &mut |ui, _| {
        ui.label(RichText::new(&path).monospace().size(11.0));
    });
    row(ui, tk, "Original size", &mut |ui, _| {
        let s = natural.map_or("unknown".into(), |(w, h)| format!("{w} × {h} px · {}", crate::backstage::human_size(bytes as u64)));
        ui.label(RichText::new(s).font(theme::font(12.0)).color(tk.text_dim));
    });
    row(ui, tk, "Replace", &mut |ui, _| {
        if ui.button("Choose…").clicked() {
            replace = true;
        }
    });
    row(ui, tk, "Fit", &mut |ui, _| {
        let cur = style.get("objectFit").map(String::as_str).unwrap_or("contain");
        for v in ["cover", "contain"] {
            if ui.selectable_label(cur == v, v).clicked() && cur != v {
                run.push(("block.style", json!({ "target": target, "set": { "objectFit": v } })));
            }
        }
    });
    let radius = style.get("borderRadius").cloned().unwrap_or_default();
    row(ui, tk, "Corner radius", &mut |ui, lid| {
        if let Some(v) = field(ui, "pic-radius", t, &radius, Look::new("0", 70.0), lid) {
            if v.trim().is_empty() {
                run.push(("block.style", json!({ "target": target, "unset": ["borderRadius"] })));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "borderRadius": v.trim() } })));
            }
        }
    });
    let border = style.get("border").cloned().unwrap_or_default();
    row(ui, tk, "Border", &mut |ui, lid| {
        if let Some(v) = field(ui, "pic-border", t, &border, Look::new("1px solid #888", 130.0), lid) {
            if v.trim().is_empty() {
                run.push(("block.style", json!({ "target": target, "unset": ["border"] })));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "border": v.trim() } })));
            }
        }
    });
    let shadow = style.get("boxShadow").cloned().unwrap_or_default();
    row(ui, tk, "Shadow", &mut |ui, lid| {
        if let Some(v) = field(ui, "pic-shadow", t, &shadow, Look::new("0 8px 30px #0003", 130.0), lid) {
            if v.trim().is_empty() {
                run.push(("block.style", json!({ "target": target, "unset": ["boxShadow"] })));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "boxShadow": v.trim() } })));
            }
        }
    });
    let opacity = style.get("opacity").cloned().unwrap_or_default();
    row(ui, tk, "Opacity", &mut |ui, lid| {
        if let Some(v) = field(ui, "pic-opacity", t, &opacity, Look::new("1", 60.0), lid) {
            if v.trim().is_empty() {
                run.push(("block.style", json!({ "target": target, "unset": ["opacity"] })));
            } else {
                run.push(("block.style", json!({ "target": target, "set": { "opacity": v.trim() } })));
            }
        }
    });
    let alt = blk.alt.clone().unwrap_or_default();
    ui.label(RichText::new("Alt text").font(theme::font(12.0)).color(tk.text_dim));
    let id = egui::Id::unique("pic-alt").with((t.slide, t.block));
    let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| alt.clone());
    let r = ui.add(egui::TextEdit::multiline(&mut v).desired_rows(2).desired_width(f32::INFINITY).hint_text("Describe the picture"));
    ui.data_mut(|d| d.insert_temp(id, v.clone()));
    if r.lost_focus() && v != alt {
        run.push(("block.alt", json!({ "target": target, "text": v })));
        ui.data_mut(|d| d.remove_temp::<String>(id));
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

// ---------------------------------------------------------------- Box

fn box_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, t: &PaneTarget, bk: BoxKind) {
    let Some(blk) = block_of(app, t).cloned() else { return };
    let style = blk.style.clone().unwrap_or_default();
    let html = blk.html.clone().unwrap_or_default();
    let target = json!({ "slide": t.slide, "block": t.block });
    let mut run: Vec<(&'static str, Value)> = Vec::new();
    ui.label(RichText::new("Box").font(theme::bold(12.0)).color(tk.text));
    row(ui, tk, "Kind", &mut |ui, _| {
        ui.label(RichText::new(bk.label()).font(theme::font(12.0)).color(tk.text_dim));
    });
    let set_prop = |ui: &mut egui::Ui,
                    label: &str,
                    salt: &'static str,
                    prop: &'static str,
                    current: String,
                    hint: &str,
                    run: &mut Vec<(&'static str, Value)>| {
        row(ui, tk, label, &mut |ui, lid| {
            if let Some(v) = field(ui, salt, t, &current, Look::new(hint, 120.0), lid).filter(|v| !v.trim().is_empty()) {
                run.push(("box.set", json!({ "target": target, "prop": prop, "value": v.trim() })));
            }
        });
    };
    set_prop(ui, "Fill", "box-fill", "fill", style.get("background").cloned().unwrap_or_default(), "#FFF8EE", &mut run);
    let outline_colour = style.get("border").and_then(|b| b.split_whitespace().last().map(str::to_owned)).unwrap_or_default();
    set_prop(ui, "Outline", "box-outline", "outline", outline_colour, "#8E1F0E", &mut run);
    let width = style.get("border").and_then(|b| b.split_whitespace().next().and_then(|w| w.strip_suffix("px")?.parse::<f64>().ok()));
    row(ui, tk, "Outline width", &mut |ui, lid| {
        if let Some(v) = px_field(ui, "box-ow", t, Some(width.unwrap_or(1.5)), lid, true, 0.0..=20.0) {
            run.push(("box.set", json!({ "target": target, "prop": "outlineWidth", "value": v })));
        }
    });
    set_prop(ui, "Corner radius", "box-radius", "radius", style.get("borderRadius").cloned().unwrap_or_default(), "10px", &mut run);
    set_prop(ui, "Shadow", "box-shadow", "shadow", style.get("boxShadow").cloned().unwrap_or_default(), "0 8px 30px #0003", &mut run);
    set_prop(ui, "Padding", "box-pad", "padding", style.get("padding").cloned().unwrap_or_default(), "11px 16px", &mut run);
    ui.add_space(6.0);
    ui.label(RichText::new("Parts").font(theme::bold(12.0)).color(tk.text));
    let parts = lythos_model::box_parts(&html);
    let sp = lythos_model::split_box(&html);
    let items = sp.as_ref().and_then(|s| lythos_model::box_items(bk, s));
    let sel_id = egui::Id::unique("box-part").with((t.slide, t.block));
    let mut sel: usize = ui.data_mut(|d| d.get_temp(sel_id)).unwrap_or(0);
    egui::Frame::new().stroke(egui::Stroke::new(1.0, tk.card_border)).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
        for (i, p) in parts.iter().enumerate() {
            let r = ui.selectable_label(sel == i, format!("{} · {}", p.role, p.summary));
            if r.clicked() {
                sel = i;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
    ui.horizontal(|ui| {
        let has_items = items.is_some();
        // The index of the item a part belongs to (a definition's term and definition are one item).
        let item_ix = items.as_ref().and_then(|g| g.iter().position(|r| r.contains(&sel)));
        if ui.add_enabled(has_items, egui::Button::new("Add item")).on_disabled_hover_text("This kind of box has no repeating items").clicked() {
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
        if ui.add_enabled(item_ix.is_some_and(|i| items.as_ref().is_some_and(|g| i + 1 < g.len())), egui::Button::new("Down")).clicked()
            && let Some(i) = item_ix
        {
            run.push(("box.item_move", json!({ "target": target, "index": i, "to": i + 1 })));
        }
    });
    let _ = vec2(0.0, 0.0);
    for (id, p) in run {
        app.run(id, p);
    }
}
