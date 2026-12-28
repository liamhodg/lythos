use std::collections::BTreeMap;

use egui::Ui;
use serde_json::{Map, Value, json};

use crate::app::LythosApp;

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
    let Some(r) = app.session.active().and_then(|d| d.live.rects.block(slide, block)) else {
        return BTreeMap::new();
    };
    let mut look = r.look.clone();
    if let Some(px) = r.font_px {
        look.insert("fontSize".into(), format!("{}px", (px * 100.0).round() / 100.0));
    }
    look
}

pub fn can_copy_style(app: &LythosApp) -> bool {
    !app.edit.is_active() && one_block(app).is_some()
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
    if (slide, block) == (p.slide, p.block) || app.edit.is_active() {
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
        .filter(|(k, v)| {
            !v.is_empty() && (now.get(*k) != Some(*v) || own.is_some_and(|b| b.style_value(k).is_some()))
        })
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let from = json!({ "slide": p.slide, "block": p.block });
    app.ui.painter = None;
    app.run("format.paint", json!({ "from": from, "target": { "slide": slide, "block": block }, "look": look }));
}

#[derive(Clone, Copy)]
enum Arrange {
    X(u8),
    Y(u8),
    Nudge(f64, f64),
}

impl LythosApp {
    pub(crate) fn nudge(&mut self, dx: i32, dy: i32, shift: bool) {
        if let Some((t, _)) = self.visible_selection()
            && !t.free
        {
            if dy != 0
                && let Some(to) = t.block.checked_add_signed(dy.signum() as isize)
                && self.session.block(t.slide, to).is_some()
            {
                self.run("block.move", json!({ "target": { "slide": t.slide, "block": t.block }, "to": to }));
            }
            return;
        }
        let step = if shift { 10.0 } else { 1.0 };
        self.arrange(Arrange::Nudge(f64::from(dx) * step, f64::from(dy) * step));
    }

    fn arrange(&mut self, how: Arrange) {
        let Some(d) = self.session.active() else { return };
        let dims = d.stage_dimensions();
        let place = |side: u8, len: f64| f64::from(side) * (100.0 - len) / 2.0;
        let mut items = Vec::new();
        for (slide, block) in d.selection.blocks() {
            let Some(r) = d.live.rects.block(slide, block) else { continue };
            let Some(b) = d.block(slide, block) else { continue };
            // The page can lag a frame behind a keyboard edit.
            let mut at = match &b.box_ {
                Some(b) => lythos_model::BlockBox::new(b.x, b.y, b.w),
                None => dims.placement(r.rect),
            };
            match how {
                Arrange::X(side) => at.x = place(side, at.w),
                Arrange::Y(side) => at.y = place(side, r.rect.h / dims.h * 100.0),
                Arrange::Nudge(dx, dy) => {
                    at.x += dx / dims.w * 100.0;
                    at.y += dy / dims.h * 100.0;
                }
            }
            items.push(json!({ "target": { "slide": slide, "block": block }, "box": at }));
        }
        if matches!(how, Arrange::Nudge(..)) && d.selection.targets.len() == 1 {
            if let Some(item) = items.pop() {
                self.run("block.box", item);
            }
        } else if !items.is_empty() {
            self.run("block.boxes", json!({ "items": items }));
        }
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
            (
                if free { "Bring Forward" } else { "Move Down" },
                (block + 1).min(len.saturating_sub(1)),
                block + 1 < len,
            ),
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
        ("Align Left", Arrange::X(0)),
        ("Align Centre", Arrange::X(1)),
        ("Align Right", Arrange::X(2)),
        ("Align Top", Arrange::Y(0)),
        ("Align Middle", Arrange::Y(1)),
        ("Align Bottom", Arrange::Y(2)),
    ] {
        if ui.button(label).clicked() {
            app.arrange(how);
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
    let Some(pick) = app.services.pick_picture.as_mut() else {
        return;
    };
    let Some(path) = pick() else { return };
    app.run(
        "block.img_replace",
        json!({ "target": { "slide": slide, "block": block }, "from": path.to_string_lossy() }),
    );
}

pub fn deck_pictures(app: &mut LythosApp, ui: &mut Ui) {
    let Some(doc) = app.session.active() else { return };
    let mut picked = None;
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        let mut any = false;
        for (name, _) in doc.archive().iter() {
            if crate::picture::is_extension(name.rsplit('.').next().unwrap_or_default()) {
                any = true;
                if ui.button(name).clicked() {
                    picked = Some(name.to_owned());
                }
            }
        }
        if !any {
            ui.add_enabled(false, egui::Button::new("No pictures"));
        }
    });
    if let Some(name) = picked {
        app.run("insert.picture", json!({ "member": name }));
        ui.close();
    }
}
