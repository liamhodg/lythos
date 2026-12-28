//! Scene UI surfaces: stage overlays, camera gizmo, Scene ribbon, palette, inspector pane and 3D elements panel.

use std::time::Duration;

use egui::{Color32, RichText, Stroke, pos2, vec2};
use lythos_engine::cmd::scene::CameraOp;
use lythos_model::ShotOverride;
use serde_json::{Value, json};

use super::{CamTool, PALETTE, frozen_moment};
use crate::app::LythosApp;
use crate::colour::{hex, parse_hex};
use crate::pane::{draft_text, row};
use crate::theme::{self, Tokens};

pub fn overlays(
    app: &LythosApp,
    painter: &egui::Painter,
    rect: egui::Rect,
    size: crate::stage::StageSize,
    t: &Tokens,
) {
    let Some(d) = app.session.active() else { return };
    let map = |x: f64, y: f64| {
        pos2(
            rect.min.x + x as f32 * rect.width() / size.w as f32,
            rect.min.y + y as f32 * rect.height() / size.h as f32,
        )
    };
    if let Some(id) = app.selected_label()
        && let Some(l) = d.live.rects.labels.iter().find(|l| l.id == id)
    {
        let r = egui::Rect::from_min_max(map(l.rect.x, l.rect.y), map(l.rect.x + l.rect.w, l.rect.y + l.rect.h));
        painter.rect_stroke(r.expand(2.0), 3.0, Stroke::new(1.5, t.selection), egui::StrokeKind::Outside);
        if let (Some(ax), Some(ay)) = (l.ax, l.ay) {
            let a = map(ax, ay);
            painter.line_segment([a, r.center()], Stroke::new(1.0, t.selection));
            painter.circle_filled(a, 4.0, t.selection);
        }
    }
    if app.scene.rebuilding.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
        let chip = egui::Rect::from_min_size(pos2(rect.max.x - 110.0, rect.max.y - 30.0), vec2(100.0, 20.0));
        painter.rect_filled(chip, 4.0, t.accent);
        painter.text(chip.center(), egui::Align2::CENTER_CENTER, "Rebuilding…", theme::font(12.0), t.accent_text);
    }
    if !app.scene.camera && !app.scene.label_bounds {
        return;
    }
    for l in &d.live.rects.labels {
        let r = egui::Rect::from_min_max(map(l.rect.x, l.rect.y), map(l.rect.x + l.rect.w, l.rect.y + l.rect.h));
        painter.rect_stroke(r, 2.0, Stroke::new(1.0, t.guide), egui::StrokeKind::Outside);
        if let (Some(ax), Some(ay)) = (l.ax, l.ay) {
            painter.circle_filled(map(ax, ay), 2.5, t.guide);
        }
    }
    if !app.scene.camera {
        return;
    }
    if let Some(c) = d.live.rects.card {
        let r = egui::Rect::from_min_max(map(c.rect.x, c.rect.y), map(c.rect.x + c.rect.w, c.rect.y + c.rect.h));
        painter.rect_filled(r, 0.0, Color32::from_white_alpha(70));
    }
    let keys = d.current_override().and_then(ShotOverride::keyed_camera).and_then(|c| c.keys.as_ref());
    let label = match keys {
        Some(k) => {
            let i = lythos_engine::camera::nearest_key(k, d.live.t).unwrap_or(0);
            format!("Editing key {} at {:.1} s", i + 1, k[i].t)
        }
        _ => "Camera: authored · edit to convert to keys".to_owned(),
    };
    let chip = egui::Rect::from_min_size(pos2(rect.min.x + 10.0, rect.max.y - 30.0), vec2(310.0, 20.0));
    painter.rect_filled(chip, 4.0, t.accent);
    painter.text(chip.center(), egui::Align2::CENTER_CENTER, label, theme::font(12.0), t.accent_text);
    gizmo(app, painter, rect, t);
}

fn gizmo(app: &LythosApp, painter: &egui::Painter, rect: egui::Rect, t: &Tokens) {
    let origin = pos2(rect.max.x - 70.0, rect.min.y + 80.0);
    let (right, up) = match app.scene.cam_state {
        Some((p, q, _)) => {
            let f = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            let n = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-9);
            let f = [f[0] / n, f[1] / n, f[2] / n];
            let r = [f[2], 0.0, -f[0]];
            let rn = (r[0] * r[0] + r[2] * r[2]).sqrt().max(1e-9);
            let r = [r[0] / rn, 0.0, r[2] / rn];
            let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
            (r, u)
        }
        None => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    };
    let proj = |v: [f64; 3]| {
        vec2(
            (v[0] * right[0] + v[1] * right[1] + v[2] * right[2]) as f32,
            -((v[0] * up[0] + v[1] * up[1] + v[2] * up[2]) as f32),
        ) * 38.0
    };
    painter.circle_filled(origin, 52.0, Color32::from_black_alpha(26));
    for (axis, name, colour) in [
        ([1.0, 0.0, 0.0], "X", Color32::from_rgb(0xE0, 0x60, 0x2A)),
        ([0.0, 1.0, 0.0], "Y", Color32::from_rgb(0x2E, 0x7D, 0xD1)),
        ([0.0, 0.0, 1.0], "Z", Color32::from_rgb(0x80, 0x80, 0x80)),
    ] {
        let end = origin + proj(axis);
        painter.line_segment([origin, end], Stroke::new(2.0, colour));
        painter.text(
            end + (end - origin).normalized() * 9.0,
            egui::Align2::CENTER_CENTER,
            name,
            theme::bold(11.0),
            colour,
        );
    }
    painter.text(origin + vec2(0.0, 62.0), egui::Align2::CENTER_CENTER, "CAMERA", theme::bold(10.0), t.text);
}

pub fn ribbon(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::{big_button_ex, group, rows, small_button, spinner};
    let tk = Tokens::get(ui.ctx());
    let Some(d) = app.session.active().filter(|d| d.level >= lythos_model::Level::Scene) else {
        ui.label(
            RichText::new("This deck's engine does not expose its shots, so the Scene tab is off.")
                .font(theme::font(13.0))
                .color(tk.text_dim),
        );
        return;
    };
    let ready = app.scene_ready();
    let ov = d.current_override().cloned().unwrap_or_default();
    let cur = d.live.current().cloned().unwrap_or_default();
    let has_groups = !d.live.groups.is_empty();
    let has_cam = ov.cam.is_some() || ov.shift.is_some() || ov.shift_y.is_some();
    let on = app.scene.camera;
    let label = |ui: &mut egui::Ui, text: &str| {
        ui.add_sized(
            [62.0, 22.0],
            egui::Label::new(RichText::new(text).font(theme::font(12.0)).color(tk.text_dim)),
        );
    };
    group(ui, |ui| {
        for (icon, name, tool) in [
            (Icon::Rotate, "Orbit", CamTool::Orbit),
            (Icon::Arrange, "Pan", CamTool::Pan),
            (Icon::Zoom, "Dolly", CamTool::Dolly),
        ] {
            let sel = on && app.scene.tool == Some(tool);
            if big_button_ex(ui, icon, name, ready, false, sel)
                .0
                .on_hover_text("Drag the stage; the wheel dollies. Esc leaves Camera mode")
                .clicked()
            {
                if sel {
                    app.set_camera_mode(false);
                } else {
                    app.scene.tool = Some(tool);
                    app.set_camera_mode(true);
                }
            }
        }
        rows(ui, |ui| {
            if small_button(ui, Icon::FitToWindow, "Frame subject", ready, false).clicked() {
                app.set_camera_mode(true);
                app.frame_subject();
            }
            if small_button(ui, Icon::Plus, "Add key", ready, false)
                .on_hover_text("A key at the playhead with the current state")
                .clicked()
            {
                app.camera_action(CameraOp::AddKey);
            }
            if small_button(ui, Icon::ResetSlide, "Reset to authored", has_cam, false).clicked() {
                app.run("camera.reset", json!({}));
            }
        });
    });
    group(ui, |ui| {
        let fov = app.scene.cam_state.map_or(lythos_engine::camera::DEFAULT_FOV, |c| c.2);
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, "Offset X");
                if let Some(v) =
                    spinner(ui, "offx", "Offset X", ov.shift.unwrap_or(0.0), 0.05, "", 58.0).filter(|_| ready)
                {
                    app.camera_action(CameraOp::Shift { shift: Some(v), shift_y: None });
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Offset Y");
                if let Some(v) =
                    spinner(ui, "offy", "Offset Y", ov.shift_y.unwrap_or(0.0), 0.05, "", 58.0).filter(|_| ready)
                {
                    app.camera_action(CameraOp::Shift { shift: None, shift_y: Some(v) });
                }
            });
            ui.horizontal(|ui| {
                label(ui, "FOV");
                if let Some(v) = spinner(ui, "fov", "Field of view", fov.round(), 1.0, "°", 58.0).filter(|_| ready)
                {
                    app.camera_action(CameraOp::Fov { fov: v });
                }
            });
        });
    });
    group(ui, |ui| {
        let pct = app.session.active().and_then(|d| d.stage()).and_then(|s| s.speed).unwrap_or(1.0) * 100.0;
        let still = ov.still.unwrap_or(cur.still);
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, "Deck speed");
                if let Some(v) = spinner(ui, "speed", "Deck speed", pct.round(), 5.0, " %", 64.0).filter(|_| ready)
                    && let Ok(speed) = lythos_engine::cmd::scene::SceneSpeed::new(Some(v / 100.0))
                {
                    app.run_typed(speed);
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Shot rate");
                if let Some(v) =
                    spinner(ui, "rate", "Shot rate", ov.rate.unwrap_or(1.0), 0.1, " ×", 64.0).filter(|_| ready)
                {
                    app.run("shot.set", json!({ "set": { "rate": v } }));
                }
            });
            ui.horizontal(|ui| {
                if lythos_chrome::widgets::segmented(ui, &["On key", "At once"], usize::from(still), ready)
                    .is_some_and(|i| (i == 1) != still)
                {
                    app.run("shot.set", json!({ "set": { "still": !still } }));
                }
            });
        });
    });
    group(ui, |ui| {
        let frozen = ov.t_max.is_some_and(|m| m.is_some());
        let at = app.session.active().map_or(0.0, |d| d.live.t);
        rows(ui, |ui| {
            if small_button(ui, Icon::Pause, "Freeze frame", ready, frozen)
                .on_hover_text("Freeze the shot at its current frame")
                .clicked()
            {
                let t = (frozen_moment(at, ov.rate, ov.t_off, ov.t_max.flatten().or(cur.t_max)) * 100.0).round()
                    / 100.0;
                app.run("shot.set", json!({ "set": { "tOff": t, "tMax": t } }));
            }
            if small_button(ui, Icon::Play, "Unfreeze", frozen || ov.t_off.is_some(), false).clicked() {
                app.run("shot.set", json!({ "unset": ["tOff", "tMax"] }));
            }
            if small_button(ui, Icon::Lock, "Hold camera", ready, false)
                .on_hover_text("Fix the camera at its view now, with no motion")
                .clicked()
            {
                app.set_camera_mode(true);
                app.camera_action(CameraOp::Hold);
            }
        });
    });
    group(ui, |ui| {
        let dur = ov.travel.as_ref().and_then(|t| t.dur);
        let lift = ov.travel.as_ref().and_then(|t| t.lift);
        let poster_at = app.session.active().map_or(0.0, |d| d.live.t);
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, "Travel");
                if let Some(v) =
                    spinner(ui, "tdur", "Travel in", dur.unwrap_or(1.3), 0.1, " s", 72.0).filter(|_| ready)
                {
                    app.run("shot.set", travel(Some(v), lift));
                }
                if dur.is_some() && small_button(ui, Icon::Close, "Auto", true, false).clicked() {
                    app.run("shot.set", json!({ "unset": ["travel"] }));
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Arc");
                if let Some(v) =
                    spinner(ui, "tlift", "Travel arc", lift.unwrap_or(0.0), 1.0, "", 72.0).filter(|_| ready)
                {
                    app.run("shot.set", travel(dur, Some(v)));
                }
            });
            if small_button(ui, Icon::Bookmark, "Set poster to playhead", ready, false).clicked() {
                app.run("shot.set", json!({ "set": { "poster": (poster_at * 10.0).round() / 10.0 } }));
            }
        });
    });
    group(ui, |ui| {
        let inset = ov.inset.clone().unwrap_or(Value::Null);
        let side = if inset.get("hidden").and_then(Value::as_bool).unwrap_or(false) {
            "hidden"
        } else {
            inset.get("side").and_then(Value::as_str).unwrap_or("right")
        };
        rows(ui, |ui| {
            if small_button(ui, Icon::Group, "3D Elements", ready, app.ui.elements_open)
                .on_hover_text("List, hide and delete the 3D objects")
                .clicked()
            {
                app.ui.elements_open = !app.ui.elements_open;
            }
            if small_button(ui, Icon::Layout, "Code", app.session.active().is_some(), app.ui.code_open)
                .on_hover_text("Edit the deck's scripts")
                .clicked()
            {
                app.ui.code_open = !app.ui.code_open;
            }
            lythos_chrome::widgets::dropdown(ui, "Inset", &format!("Inset: {side}"), 150.0, ready, |ui| {
                for (name, v) in [
                    ("Right", json!({ "side": "right" })),
                    ("Left", json!({ "side": "left" })),
                    ("Large", json!({ "big": true })),
                    ("Hidden", json!({ "hidden": true })),
                ] {
                    if ui.button(name).clicked() {
                        app.run("shot.set", json!({ "set": { "inset": v } }));
                        ui.close();
                    }
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Scrim");
                if let Some(v) =
                    spinner(ui, "scrim", "Scrim", (ov.scrim.unwrap_or(0.0) * 100.0).round(), 5.0, " %", 64.0)
                        .filter(|_| ready)
                {
                    app.run("shot.set", json!({ "set": { "scrim": v / 100.0 } }));
                }
            });
        });
    });
    group(ui, |ui| {
        let offsets = app
            .session
            .active()
            .and_then(|d| d.stage())
            .and_then(|s| s.labels.as_ref())
            .map(|l| {
                l.iter()
                    .filter(|(_, o)| o.dx.is_some() || o.dy.is_some())
                    .map(|(k, _)| k.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        rows(ui, |ui| {
            let b = app.scene.label_bounds;
            if small_button(ui, Icon::Guides, "Label bounds", ready, b).clicked() {
                app.scene.label_bounds = !b;
            }
            let armed = app.scene.new_label.is_some();
            if small_button(ui, Icon::Pin, "New 3D label", ready && has_groups, armed)
                .on_hover_text("Click the stage to place it")
                .clicked()
            {
                app.begin_label();
            }
            if small_button(ui, Icon::ResetSlide, "Reset positions", !offsets.is_empty(), false).clicked() {
                for id in offsets {
                    app.run("label.set", json!({ "id": id, "unset": ["dx", "dy"] }));
                }
            }
        });
    });
    let _ = tk;
}

pub fn palette(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::widgets::{group, rows};
    let tk = Tokens::get(ui.ctx());
    let ready = app.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene);
    let vars = app.session.active().and_then(|d| d.stage()).and_then(|s| s.vars.clone()).unwrap_or_default();
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (name, label, default) in crate::colour::deck_colours(app) {
                    let id = egui::Id::unique(("palette", name));
                    let dragged: Option<[u8; 3]> = ui.data(|d| d.get_temp(id));
                    let mut c = dragged.or_else(|| vars.get(name).and_then(|v| parse_hex(v))).unwrap_or(default);
                    let r = ui
                        .add_enabled(ready, |ui: &mut egui::Ui| ui.color_edit_button_srgb(&mut c))
                        .on_hover_text(label);
                    if r.changed() {
                        ui.data_mut(|d| d.insert_temp(id, c));
                    } else if dragged.is_some() && !ui.input(|i| i.pointer.any_down()) {
                        // Applied when the mouse is let go, so a drag is one change.
                        ui.data_mut(|d| d.remove_temp::<[u8; 3]>(id));
                        let value = (c != default).then(|| hex(c));
                        if let Ok(var) = lythos_engine::cmd::scene::DesignVar::new(name, value) {
                            app.run_typed(var);
                        }
                    }
                }
            });
            ui.add_space(2.0);
            ui.label(RichText::new("Card palette").font(theme::font(11.0)).color(tk.text_dim));
        });
        rows(ui, |ui| {
            if lythos_chrome::widgets::small_button(
                ui,
                lythos_chrome::icons::Icon::ResetSlide,
                "Reset palette",
                ready && !vars.is_empty(),
                false,
            )
            .clicked()
            {
                for (name, _, _) in PALETTE {
                    if vars.contains_key(name)
                        && let Ok(var) = lythos_engine::cmd::scene::DesignVar::new(name, None)
                    {
                        app.run_typed(var);
                    }
                }
            }
        });
    });
}

fn number(
    ui: &mut egui::Ui,
    lid: egui::Id,
    v: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) -> Option<f64> {
    let mut x = v;
    let r = ui.add(egui::DragValue::new(&mut x).range(range).speed(speed).max_decimals(2)).labelled_by(lid);
    (r.drag_stopped() || (r.lost_focus() && r.changed())).then_some(x)
}

pub fn pane_wanted(app: &LythosApp) -> bool {
    app.scene_ready()
        && (app.ui.tab == "Scene" || app.scene.camera || app.selected_label().is_some() || app.inset_selected())
}

pub fn pane(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    if let Some(id) = app.selected_label() {
        label_pane(app, ui, tk, &id);
        return;
    }
    if app.inset_selected() {
        if lythos_chrome::widgets::pane_title(ui, "Format Plot") {
            app.ui.pane_hidden = true;
        }
        drawn_text_rows(app, ui, tk);
        return;
    }
    if lythos_chrome::widgets::pane_title(ui, "Format Scene") {
        app.ui.pane_hidden = true;
    }
    if let Some(i) =
        lythos_chrome::widgets::pill_tabs(ui, &["Camera", "Timing", "Show", "Text"], app.scene.pane_tab)
    {
        app.scene.pane_tab = i;
    }
    ui.add_space(6.0);
    let Some(d) = app.session.active().filter(|d| d.live.current().is_some()) else { return };
    let o = d.current_override().cloned().unwrap_or_default();
    match app.scene.pane_tab {
        0 => camera_rows(app, ui, tk, &o),
        1 => timing_rows(app, ui, tk, &o),
        3 => drawn_text_rows(app, ui, tk),
        _ => visibility_rows(app, ui, tk, &o),
    }
}

/// Every string the page draws in this shot that is not a 3D label (those have their own pane):
/// plot titles, legends, axis labels and tick labels. The deck looks each up in the text table,
/// so a replacement here applies wherever the string is drawn.
fn drawn_text_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let mut strings = d
        .live
        .strings
        .iter()
        .filter(|s| !s.trim().is_empty() && !d.live.labels.iter().any(|l| l.text == **s))
        .peekable();
    ui.label(RichText::new("Text drawn in this shot").font(theme::bold(12.0)).color(tk.text));
    if strings.peek().is_none() {
        ui.label(RichText::new("No text to edit in this shot.").font(theme::font(11.0)).color(tk.text_faint));
        return;
    }
    let mut change = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for s in strings {
            let shown = d.text().and_then(|t| t.labels.get(s)).unwrap_or(s);
            let id = egui::Id::unique("drawn-text").with((d.uid, s));
            let lid = ui.label(RichText::new(s).font(theme::font(10.0)).color(tk.text_faint)).id;
            if let Some(v) = draft_text(ui, id, shown, |ui, v| {
                ui.add(egui::TextEdit::singleline(v).desired_width(f32::INFINITY)).labelled_by(lid)
            }) {
                change = Some((s.clone(), v));
            }
            ui.add_space(2.0);
        }
    });
    if let Some((text, value)) = change {
        app.run("label.text", json!({ "text": text, "value": value }));
    }
}

fn camera_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, o: &ShotOverride) {
    ui.label(RichText::new("Camera").font(theme::bold(12.0)).color(tk.text));
    let keys = o.keyed_camera().and_then(|c| c.keys.as_deref());
    row(ui, tk, "Mode", |ui, _| {
        if let Some(i) =
            lythos_chrome::widgets::segmented(ui, &["Authored", "Keys"], usize::from(keys.is_some()), true)
        {
            if i == 0 && keys.is_some() {
                app.run("camera.reset", json!({}));
            } else if i == 1 && keys.is_none() {
                app.camera_action(CameraOp::Fov {
                    fov: app.scene.cam_state.map_or(lythos_engine::camera::DEFAULT_FOV, |c| c.2),
                });
            }
        }
    });
    if let Some(keys) = keys {
        let playhead = app.session.active().map_or(0.0, |d| d.live.t);
        let active = lythos_engine::camera::nearest_key(keys, playhead);
        egui::Frame::new()
            .fill(tk.card)
            .stroke(egui::Stroke::new(1.0, tk.card_border))
            .corner_radius(5)
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, k) in keys.iter().enumerate() {
                    let on = active == Some(i);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), egui::Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Key {} at {:.1} s", i + 1, k.t),
                        )
                    });
                    if on {
                        ui.painter().rect_filled(r, 4.0, tk.selected);
                    }
                    let font = egui::FontId::monospace(11.0);
                    ui.painter().text(
                        pos2(r.min.x + 6.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("{:.1} s", k.t),
                        font.clone(),
                        tk.text,
                    );
                    ui.painter().text(
                        pos2(r.min.x + 52.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("{:.1}, {:.1}, {:.1}", k.pos[0], k.pos[1], k.pos[2]),
                        font.clone(),
                        tk.text_dim,
                    );
                    ui.painter().text(
                        pos2(r.max.x - 8.0, r.center().y),
                        egui::Align2::RIGHT_CENTER,
                        k.ease.clone().unwrap_or_else(|| "smooth".into()),
                        font,
                        tk.text_faint,
                    );
                    if resp.clicked()
                        && let Ok(time) = lythos_engine::cmd::nav::ShotTime::new(k.t)
                    {
                        app.run_typed(time);
                    }
                }
            });
    }
    if let Some((pos, target, fov)) = app.scene.cam_state {
        let mut set: Option<CameraOp> = None;
        for (name, axis_label) in [("pos", "Position"), ("target", "Target")] {
            let cur = if name == "pos" { pos } else { target };
            row(ui, tk, axis_label, |ui, _| {
                let mut v = cur;
                let mut changed = false;
                for (i, c) in v.iter_mut().enumerate().rev() {
                    let r = ui
                        .add(egui::DragValue::new(c).speed(0.1).max_decimals(2))
                        .on_hover_text(["X", "Y", "Z"][i]);
                    changed |= r.drag_stopped() || (r.lost_focus() && r.changed());
                }
                if changed {
                    set = Some(CameraOp::Set {
                        pos: (name == "pos").then_some(v),
                        target: (name == "target").then_some(v),
                    });
                }
            });
        }
        let dist =
            ((pos[0] - target[0]).powi(2) + (pos[1] - target[1]).powi(2) + (pos[2] - target[2]).powi(2)).sqrt();
        row(ui, tk, "Distance", |ui, _| {
            ui.label(RichText::new(format!("{dist:.2}")).font(theme::font(12.0)).color(tk.text));
        });
        if let Some(s) = set {
            app.camera_action(s);
        }
        row(ui, tk, "Field of view", |ui, lid| {
            if let Some(v) = number(ui, lid, fov, 10.0..=90.0, 0.5) {
                app.camera_action(CameraOp::Fov { fov: v });
            }
        });
    }
    row(ui, tk, "Offset X", |ui, lid| {
        if let Some(v) = number(ui, lid, o.shift.unwrap_or(0.0), -0.5..=0.5, 0.005) {
            app.camera_action(CameraOp::Shift { shift: Some(v), shift_y: None });
        }
    });
    row(ui, tk, "Offset Y", |ui, lid| {
        if let Some(v) = number(ui, lid, o.shift_y.unwrap_or(0.0), -0.5..=0.5, 0.005) {
            app.camera_action(CameraOp::Shift { shift: None, shift_y: Some(v) });
        }
    });
}

fn travel(dur: Option<f64>, lift: Option<f64>) -> Value {
    let travel = lythos_model::Travel { dur, lift, ..Default::default() };
    json!({ "set": { "travel": travel } })
}

fn timing_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, o: &ShotOverride) {
    ui.label(RichText::new("Timing").font(theme::bold(12.0)).color(tk.text));
    let cur = app.session.active().and_then(|d| d.live.current()).cloned().unwrap_or_default();
    let speed = app.session.active().and_then(|d| d.stage()).and_then(|s| s.speed).unwrap_or(1.0) * 100.0;
    row(ui, tk, "Deck speed", |ui, lid| {
        if let Some(v) = number(ui, lid, speed, 25.0..=300.0, 1.0)
            && let Ok(speed) = lythos_engine::cmd::scene::SceneSpeed::new(Some(v / 100.0))
        {
            app.run_typed(speed);
        }
    });
    row(ui, tk, "Shot rate", |ui, lid| {
        if let Some(v) = number(ui, lid, o.rate.unwrap_or(1.0), 0.1..=10.0, 0.05) {
            app.run("shot.set", json!({ "set": { "rate": v } }));
        }
    });
    row(ui, tk, "Starts", |ui, _| {
        let still = o.still.unwrap_or(cur.still);
        if let Some(i) = lythos_chrome::widgets::segmented(ui, &["On key", "At once"], usize::from(still), true)
            && (i == 1) != still
        {
            app.run("shot.set", json!({ "set": { "still": i == 1 } }));
        }
    });
    row(ui, tk, "Start offset", |ui, lid| {
        if let Some(v) = number(ui, lid, o.t_off.unwrap_or(0.0), 0.0..=600.0, 0.1) {
            app.run("shot.set", json!({ "set": { "tOff": v } }));
        }
    });
    row(ui, tk, "Stop at", |ui, lid| {
        let stop = o.t_max.unwrap_or(cur.t_max);
        if stop.is_some() && ui.small_button("Run on").clicked() {
            app.run("shot.set", json!({ "set": { "tMax": null } }));
        }
        if let Some(v) = number(ui, lid, stop.unwrap_or(0.0), 0.0..=600.0, 0.1) {
            app.run("shot.set", json!({ "set": { "tMax": v } }));
        }
    });
    row(ui, tk, "Travel in", |ui, lid| {
        if let Some(v) = number(ui, lid, o.travel.as_ref().and_then(|t| t.dur).unwrap_or(1.3), 0.1..=30.0, 0.05) {
            app.run("shot.set", travel(Some(v), o.travel.as_ref().and_then(|t| t.lift)));
        }
    });
    row(ui, tk, "Poster", |ui, lid| {
        if let Some(v) = number(ui, lid, o.poster.unwrap_or(cur.poster), 0.0..=600.0, 0.1) {
            app.run("shot.set", json!({ "set": { "poster": v } }));
        }
    });
}

fn visibility_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, o: &ShotOverride) {
    ui.label(RichText::new("Show").font(theme::bold(12.0)).color(tk.text));
    let Some(d) = app.session.active() else { return };
    let before = d.shown_groups();
    let mut now = before.to_vec();
    ui.horizontal_wrapped(|ui| {
        for g in &d.live.groups {
            let on = now.contains(g);
            let label = if on { format!("✓ {g}") } else { g.clone() };
            let b = egui::Button::new(RichText::new(label).font(theme::font(12.0)).color(tk.text))
                .fill(if on { tk.selected } else { egui::Color32::TRANSPARENT })
                .corner_radius(5.0)
                .min_size(vec2(0.0, 22.0));
            let r = ui.add(b);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, g));
            if r.clicked() {
                if on {
                    now.retain(|x| x != g);
                } else {
                    now.push(g.clone());
                }
            }
        }
    });
    if now != before {
        app.run("shot.set", json!({ "set": { "show": now } }));
    }
    let mut scrim = o.scrim.unwrap_or(0.0) * 100.0;
    row(ui, tk, "Scrim", |ui, lid| {
        let r = ui.add(egui::DragValue::new(&mut scrim).range(0.0..=100.0).suffix(" %")).labelled_by(lid);
        if r.drag_stopped() || (r.lost_focus() && r.changed()) {
            app.run("shot.set", json!({ "set": { "scrim": scrim / 100.0 } }));
        }
    });
    row(ui, tk, "Inset", |ui, _| {
        let cur = o.inset.clone().unwrap_or(Value::Null);
        let side = cur.get("side").and_then(Value::as_str).unwrap_or("right");
        let hidden = cur.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        let idx = if hidden { 2 } else { usize::from(side == "left") };
        if let Some(i) = lythos_chrome::widgets::segmented(ui, &["Right", "Left", "Hidden"], idx, true) {
            let v = [json!({ "side": "right" }), json!({ "side": "left" }), json!({ "hidden": true })][i].clone();
            app.run("shot.set", json!({ "set": { "inset": v } }));
        }
    });
}

fn label_pane(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, id: &str) {
    if lythos_chrome::widgets::pane_title(ui, "Format Label") {
        app.ui.pane_hidden = true;
    }
    let Some(d) = app.session.active() else { return };
    let Some(info) = d.live.labels.iter().find(|l| l.id == id).cloned() else {
        ui.label(RichText::new(id).font(theme::font(12.0)).color(tk.text_dim));
        return;
    };
    let ov = d.stage().and_then(|s| s.labels.as_ref()?.get(id)).cloned().unwrap_or_default();
    let added = info.added;
    let shown = d.text().and_then(|t| t.labels.get(&info.text)).unwrap_or(&info.text);
    let sharing = d.live.labels.iter().filter(|l| l.text == info.text).count();
    let edit_id = egui::Id::unique("label-text").with((d.uid, id));
    let lid = ui.label(RichText::new("Text").font(theme::font(12.0)).color(tk.text_dim)).id;
    if let Some(v) = draft_text(ui, edit_id, shown, |ui, v| {
        ui.add(egui::TextEdit::multiline(v).desired_width(f32::INFINITY).desired_rows(2)).labelled_by(lid)
    }) {
        if added {
            app.run("label.set", json!({ "id": id, "set": { "text": v } }));
        } else {
            app.run("label.text", json!({ "text": info.text, "value": v }));
        }
    }
    if !added && sharing > 1 {
        ui.label(
            RichText::new(format!("{sharing} labels share this text; changing it changes all of them."))
                .font(theme::font(11.0))
                .color(tk.text_faint),
        );
    }
    let mut set: Option<Value> = None;
    row(ui, tk, "Style", |ui, _| {
        let cur = ov.cls.clone().unwrap_or_else(|| info.cls.clone());
        let base = cur
            .split_whitespace()
            .find(|c| matches!(*c, "e" | "c" | "g" | "tick" | "title"))
            .unwrap_or("")
            .to_owned();
        egui::ComboBox::from_id_salt(("label-style", id))
            .selected_text(if base.is_empty() { "Pill" } else { &base })
            .show_ui(ui, |ui| {
                for (name, cls) in [
                    ("Pill", ""),
                    ("Red italic (e)", "e"),
                    ("Teal italic (c)", "c"),
                    ("Gold italic (g)", "g"),
                    ("Tick", "tick"),
                    ("Title", "title"),
                ] {
                    if ui.selectable_label(base == cls, name).clicked() {
                        set = Some(json!({ "cls": cls }));
                    }
                }
            });
    });
    row(ui, tk, "Appears at (s)", |ui, lid| {
        if let Some(x) = number(ui, lid, ov.delay.unwrap_or(info.delay), 0.0..=600.0, 0.1) {
            set = Some(json!({ "delay": x }));
        }
    });
    row(ui, tk, "Hide in this shot", |ui, _| {
        let mut h = ov.hidden.unwrap_or(false);
        if ui.checkbox(&mut h, "").changed() {
            set = Some(json!({ "hidden": h }));
        }
    });
    row(ui, tk, "Offset (px)", |ui, _| {
        ui.label(
            RichText::new(format!("{:.0}, {:.0}", ov.dx.unwrap_or(0.0), ov.dy.unwrap_or(0.0)))
                .font(theme::font(12.0))
                .color(tk.text),
        );
        if ui.small_button("Reset").clicked() {
            set = Some(json!({ "reset_offset": true }));
        }
    });
    if let Some(s) = set {
        if s.get("reset_offset").is_some() {
            app.run("label.set", json!({ "id": id, "unset": ["dx", "dy"] }));
        } else {
            app.run("label.set", json!({ "id": id, "set": s }));
        }
    }
}

pub fn elements_panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::{icons::Icon, widgets::small_button};
    let ready = app.scene_ready();
    ui.horizontal(|ui| {
        ui.label(RichText::new("3D Elements").font(theme::bold(14.0)).color(tk.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, Icon::Close, "Close", true, false).clicked() {
                app.ui.elements_open = false;
            }
        });
    });
    let Some(d) = app.session.active() else { return };
    let removed = d.stage().and_then(|st| st.removed.clone()).unwrap_or_default();
    let groups: Vec<_> = d.live.groups.iter().filter(|g| !removed.contains(g)).cloned().collect();
    let mut now: Vec<_> = d.shown_groups().iter().filter(|g| !removed.contains(g)).cloned().collect();
    ui.add_space(6.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for g in &groups {
            ui.horizontal(|ui| {
                let mut c = now.contains(g);
                if ui.add_enabled(ready, egui::Checkbox::new(&mut c, g)).changed() {
                    if c {
                        now.push(g.clone());
                    } else {
                        now.retain(|x| x != g);
                    }
                    app.run("shot.set", json!({ "set": { "show": now.clone() } }));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if small_button(ui, Icon::DeleteSlide, "Delete", ready, false).clicked() {
                        app.run("scene.remove_object", json!({ "name": g }));
                    }
                });
            });
        }
        if !removed.is_empty() {
            ui.separator();
            for g in &removed {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(g).font(theme::font(12.0)).color(tk.text_dim).strikethrough());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if small_button(ui, Icon::Undo, "Restore", ready, false).clicked() {
                            app.run("scene.restore_object", json!({ "name": g }));
                        }
                    });
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_one_travel_field_omits_the_other_when_automatic() {
        let mut s = lythos_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        let uid = s.doc().unwrap().uid;
        s.stage_ready(uid, vec![lythos_engine::ShotInfo { key: "intro".into(), ..Default::default() }], 3, vec![]);
        for (dur, lift) in [(Some(1.2), None), (None, Some(3.0)), (Some(1.2), Some(3.0))] {
            s.execute("shot.set", &travel(dur, lift)).unwrap();
            let t = s.doc().unwrap().shot_override("intro").unwrap().travel.as_ref().unwrap();
            assert_eq!((t.dur, t.lift), (dur, lift));
        }
    }
}
