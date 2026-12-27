use std::collections::BTreeMap;

use egui::Ui;
use serde_json::{Map, Value, json};

use crate::app::{LythosApp, stage_size};

#[derive(Clone, Debug)]
pub struct Painter {
    slide: usize,
    block: usize,
    look: BTreeMap<String, String>,
}

/// Copy style and Arrange ignore labels and other non-block targets.
fn one_block(app: &LythosApp) -> Option<(usize, usize)> {
    let mut blocks = app.session.active()?.selection.blocks();
    let first = blocks.next()?;
    blocks.next().is_none().then_some(first)
}

fn computed(app: &LythosApp, slide: usize, block: usize) -> BTreeMap<String, String> {
    let Some(r) = app.session.active().and_then(|d| d.live.rects.block(slide, block)) else { return BTreeMap::new() };
    let mut look = r.look.clone();
    if let Some(px) = r.font_px {
        look.insert("fontSize".into(), format!("{}px", (px * 100.0).round() / 100.0));
    }
    look
}

pub fn can_copy_style(app: &LythosApp) -> bool {
    app.editing.is_none() && one_block(app).is_some()
}

pub fn toggle_painter(app: &mut LythosApp) {
    if app.ui.painter.take().is_some() {
        return;
    }
    if let Some((slide, block)) = one_block(app) {
        app.ui.painter = Some(Painter { slide, block, look: computed(app, slide, block) });
    }
}

pub fn painter(app: &mut LythosApp, ctx: &egui::Context) {
    let Some(p) = &app.ui.painter else { return };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.ui.painter = None;
        return;
    }
    let Some((slide, block)) = one_block(app) else { return };
    if (slide, block) == (p.slide, p.block) || app.editing.is_some() {
        return;
    }
    // Wait until the page has said what the target looks like now.
    let now = computed(app, slide, block);
    if now.is_empty() && !p.look.is_empty() {
        ctx.request_repaint();
        return;
    }
    let own = app.session.block(slide, block);
    let look: Map<String, Value> = p
        .look
        .iter()
        .filter(|(k, v)| !v.is_empty() && (now.get(*k) != Some(*v) || own.is_some_and(|b| b.style_value(k).is_some())))
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let from = json!({ "slide": p.slide, "block": p.block });
    app.ui.painter = None;
    app.run("format.paint", json!({ "from": from, "target": { "slide": slide, "block": block }, "look": look }));
}

#[derive(Clone, Copy)]
enum Align {
    X(u8),
    Y(u8),
}

fn align(app: &mut LythosApp, how: Align) {
    let Some(d) = app.session.active() else { return };
    let size = stage_size(d);
    let (w, h) = (f64::from(size.w), f64::from(size.h));
    let items: Vec<Value> = d
        .selection
        .blocks()
        .filter_map(|(slide, block)| {
            let r = d.live.rects.block(slide, block)?.rect;
            let placed = d.block(slide, block)?.box_.as_ref();
            let bw = placed.map_or(r.w / w * 100.0, |b| b.w).clamp(2.5, 100.0);
            let (mut x, mut y) = placed.map_or((r.x / w * 100.0, r.y / h * 100.0), |b| (b.x, b.y));
            let place = |side: u8, len: f64| f64::from(side) * (100.0 - len) / 2.0;
            match how {
                Align::X(side) => x = place(side, bw),
                Align::Y(side) => y = place(side, r.h / h * 100.0),
            }
            Some(json!({ "target": { "slide": slide, "block": block }, "box": { "x": x, "y": y, "w": bw } }))
        })
        .collect();
    if !items.is_empty() {
        app.run("block.boxes", json!({ "items": items }));
    }
}

pub fn menu(app: &mut LythosApp, ui: &mut Ui) {
    let one = one_block(app).and_then(|(slide, block)| {
        let blocks = &app.session.active()?.slide(slide)?.blocks;
        Some((slide, block, blocks.len(), blocks.get(block)?.box_.is_some()))
    });
    if let Some((slide, block, len, free)) = one {
        // Placed blocks stack; blocks in the card's flow come one after another.
        let steps: &[(&str, usize, bool)] = &[
            (if free { "Bring to Front" } else { "Move to Bottom" }, len.saturating_sub(1), block + 1 < len),
            (if free { "Bring Forward" } else { "Move Down" }, (block + 1).min(len.saturating_sub(1)), block + 1 < len),
            (if free { "Send Backward" } else { "Move Up" }, block.saturating_sub(1), block > 0),
            (if free { "Send to Back" } else { "Move to Top" }, 0, block > 0),
        ];
        for (label, to, can) in steps {
            if ui.add_enabled(*can, egui::Button::new(*label)).clicked() {
                app.run("block.move", json!({ "target": { "slide": slide, "block": block }, "to": to }));
            }
        }
        ui.separator();
    }
    for (label, how) in [
        ("Align Left", Align::X(0)),
        ("Align Centre", Align::X(1)),
        ("Align Right", Align::X(2)),
        ("Align Top", Align::Y(0)),
        ("Align Middle", Align::Y(1)),
        ("Align Bottom", Align::Y(2)),
    ] {
        if ui.button(label).clicked() {
            align(app, how);
        }
    }
    if let Some((slide, block, _, true)) = one {
        ui.separator();
        if ui.button("Return to Card").clicked() {
            app.run("block.box", json!({ "target": { "slide": slide, "block": block }, "box": null }));
        }
    }
    ui.separator();
    if ui.button("Size and Position…").clicked() {
        app.ui.pane_hidden = false;
    }
}

pub fn replace_picture(app: &mut LythosApp) {
    let Some((slide, block)) = one_block(app) else { return };
    let Some(pick) = app.services.pick_picture.as_mut() else { return };
    let Some(path) = pick() else { return };
    app.run("block.img_replace", json!({ "target": { "slide": slide, "block": block }, "from": path.to_string_lossy() }));
}

pub fn deck_pictures(app: &mut LythosApp, ui: &mut Ui) {
    let pictures: Vec<String> = app
        .run("archive.list", json!({}))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|m| m["path"].as_str())
        .filter(|n| matches!(n.rsplit('.').next().map(str::to_ascii_lowercase).as_deref(), Some("png" | "jpg" | "jpeg" | "gif" | "webp")))
        .map(str::to_owned)
        .collect();
    if pictures.is_empty() {
        ui.add_enabled(false, egui::Button::new("No pictures"));
        return;
    }
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for name in pictures {
            if ui.button(&name).clicked() {
                app.run("insert.picture", json!({ "member": name }));
                ui.close();
            }
        }
    });
}
