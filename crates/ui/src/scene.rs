//! Scene editing in the interface: Camera mode with orbit, pan and dolly,
//! timing, visibility, 3D labels, shots and the card palette. Every control runs one engine
//! command; a gesture shows a live preview in the page and runs its command on release.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Color32, RichText, Stroke, pos2, vec2};
use lythos_engine::cmd::scene::{Authored, CameraEdit, CameraOp, Sample, Sphere};
use lythos_engine::{Command, ShotId, ShotIndex, Target};
use lythos_model::ShotOverride;
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::bridge::{CamSampled, StageCommand};
use crate::colour::{hex, parse_hex};
use crate::pane::row;
use crate::theme::{self, Tokens};
use crate::toast::Toast;

/// The shot time the picture is at when the playhead reads `at`: the page's own clock is raw, and
/// the shot's rate, offset and ceiling turn it into the time that is drawn. A freeze must hold
/// that, not the raw reading.
pub(crate) fn frozen_moment(at: f64, rate: Option<f64>, t_off: Option<f64>, t_max: Option<f64>) -> f64 {
    (at * rate.unwrap_or(1.0) + t_off.unwrap_or(0.0)).min(t_max.unwrap_or(f64::MAX)).max(0.0)
}

#[cfg(test)]
mod freeze_tests {
    use super::frozen_moment;

    #[test]
    fn a_freeze_holds_the_frame_that_is_drawn_not_the_raw_clock() {
        assert!((frozen_moment(2.0, Some(2.0), Some(1.0), None) - 5.0).abs() < 1e-9);
        assert!((frozen_moment(9.0, None, None, Some(4.0)) - 4.0).abs() < 1e-9);
        assert!((frozen_moment(1.5, None, None, None) - 1.5).abs() < 1e-9);
    }
}

/// Which camera tool a drag on the stage uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamTool {
    Orbit,
    Pan,
    Dolly,
}

/// A camera gesture in progress: the movement since the press, in stage pixels, and the wheel.
#[derive(Clone, Debug)]
struct Gesture {
    shot: ShotId,
    op: CameraOp,
    playhead: f64,
    last_wheel: Option<Instant>,
}

#[derive(Clone, Debug)]
struct LabelDrag {
    id: String,
    base: (f64, f64),
    moved: (f64, f64),
}

#[derive(PartialEq)]
pub(crate) enum FrameOrigin {
    Editor,
    Chat,
}

struct FrameRequest {
    id: u64,
    origin: FrameOrigin,
    page: crate::stage::PageId,
    shot: ShotId,
    spheres: Option<Vec<([f64; 3], f64)>>,
}

/// What Scene editing keeps between frames.
#[derive(Default)]
pub struct SceneState {
    pub camera: bool,
    pub tool: Option<CamTool>,
    /// Show label bounds and anchors outside Camera mode.
    pub label_bounds: bool,
    /// The Format Scene pane's tab: Camera, Timing, Show.
    pub pane_tab: usize,
    /// Authored camera samples by shot key, as the page reported them.
    authored: HashMap<String, Authored>,
    sample_asked: Option<(u64, String, Instant)>,
    gesture: Option<Gesture>,
    label_drag: Option<LabelDrag>,
    /// New 3D Label: the group a click will place the label in.
    pub new_label: Option<String>,
    /// The camera on show, from the page.
    pub cam_state: Option<([f64; 3], [f64; 3], f64)>,
    asked_state: Option<Instant>,
    frame: Option<FrameRequest>,
    pub(crate) mcp_eq_fresh: bool,
    pub rebuilding: Option<Instant>,
    pub(crate) next: u64,
}

impl SceneState {
    /// Camera samples and gestures belong to one deck, even if another uses the same shot keys.
    pub(crate) fn cancel_frame(&mut self) {
        self.frame = None;
        self.sample_asked = None;
        self.gesture = None;
    }

    pub(crate) fn reset_for_deck(&mut self) {
        *self = Self { label_bounds: self.label_bounds, pane_tab: self.pane_tab, next: self.next, ..Default::default() };
    }
}

/// The palette variables the reference deck defines, with their defaults.
pub const PALETTE: [(&str, &str, [u8; 3]); 8] = [
    ("--bg", "Background", [0xF1, 0xEA, 0xDB]),
    ("--ink", "Ink", [0x1D, 0x1A, 0x17]),
    ("--soft", "Soft ink", [0x4D, 0x47, 0x40]),
    ("--dim", "Dim ink", [0x7A, 0x71, 0x66]),
    ("--red", "Red", [0xB3, 0x30, 0x1A]),
    ("--red2", "Dark red", [0x8E, 0x1F, 0x0E]),
    ("--teal", "Teal", [0x0F, 0x7F, 0x9C]),
    ("--gold", "Gold", [0x9C, 0x6B, 0x07]),
];

impl LythosApp {
    fn scene_ready(&self) -> bool {
        self.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene && !d.live.shots.is_empty())
    }

    fn cur_key(&self) -> Option<String> {
        let d = self.session.active()?;
        d.live.shots.get(d.live.cur).map(|s| s.key.clone())
    }

    fn cur_override(&self) -> Option<ShotOverride> {
        let key = self.cur_key()?;
        self.session.active()?.stage.as_ref()?.shots.as_ref()?.get(&key).cloned()
    }

    /// The interval of shot time where the authored camera of `key` moves, from its samples.
    pub fn scene_authored_span(&self, key: &str) -> Option<(f64, f64)> {
        let a = self.scene.authored.get(key)?;
        let settle = a.settle?;
        Some((0.0, settle))
    }

    /// Play or pause the page's animation where it stands: no seeking either way.
    pub fn set_playing(&mut self, playing: bool) {
        self.page_busy();
        if let Some((_, page)) = self.live {
            self.stage.send(page, &json!({ "op": "play", "on": playing }));
        }
    }

    /// Ask the page for what the authored camera of the current shot does.
    fn sample_authored(&mut self) {
        let (Some((_, page)), Some(key)) = (self.live, self.cur_key()) else { return };
        if self.scene.authored.contains_key(&key)
            || self.scene.sample_asked.as_ref().is_some_and(|(_, k, start)| k == &key && start.elapsed().as_secs() < 5)
        {
            return;
        }
        let poster = self.session.active().and_then(|d| d.live.shots.get(d.live.cur)).map_or(7.0, |s| s.poster);
        self.scene.next += 1;
        let id = self.scene.next;
        let shot = self.session.active().map_or(0, |d| d.live.cur);
        self.stage.send(page, &StageCommand::Sample { id, shot, poster }.wire());
        self.scene.sample_asked = Some((id, key, Instant::now()));
    }

    pub fn on_cam_sampled(&mut self, s: CamSampled) {
        let Some((id, key, _)) = &self.scene.sample_asked else { return };
        if *id != s.id || self.cur_key().as_ref() != Some(key) {
            return;
        }
        let Some((_, key, _)) = self.scene.sample_asked.take() else { return };
        let samples = s.samples.into_iter().map(|(t, pos, target)| Sample { t, pos, target }).collect();
        self.scene.authored.insert(key, Authored { samples, settle: Some(s.settle), drift: Some(s.drift) });
    }

    pub fn on_cam_state(&mut self, pos: [f64; 3], target: [f64; 3], fov: f64) {
        self.scene.cam_state = Some((pos, target, fov));
    }

    /// Camera mode on or off. Leaving puts the page's own camera back.
    pub fn set_camera_mode(&mut self, on: bool) {
        if on && self.edits_locked() {
            return;
        }
        if on && !self.scene_ready() {
            self.toast = Some(Toast::info("This deck's engine does not expose its shots."));
            return;
        }
        self.scene.camera = on;
        self.scene.gesture = None;
        if on {
            self.scene.tool.get_or_insert(CamTool::Orbit);
            self.sample_authored();
            self.run("select.clear", json!({}));
        } else if let Some((_, page)) = self.live {
            self.stage.send(page, &StageCommand::ClearPreview.wire());
        }
    }

    fn current_shot(&self) -> Option<ShotId> {
        let d = self.session.active()?;
        d.shot_id(ShotIndex::new(d.live.cur))
    }

    fn camera_edit(&self, g: &Gesture) -> Option<CameraEdit> {
        if self.current_shot().as_ref() != Some(&g.shot) {
            return None;
        }
        let key = g.shot.key();
        let authored =
            if self.cur_override().and_then(|o| o.cam).is_none_or(|c| c.mode != "keys") { Some(self.scene.authored.get(key)?.clone()) } else { None };
        Some(CameraEdit { key: Some(key.to_owned()), playhead: g.playhead, index: None, authored, op: g.op.clone() })
    }

    fn preview_gesture(&mut self) {
        let (Some(g), Some((_, page))) = (self.scene.gesture.as_ref(), self.live) else { return };
        let Some(edit) = self.camera_edit(g) else { return };
        if let Ok((pos, target, fov)) = edit.preview(&self.session) {
            self.stage.send(page, &StageCommand::Preview { pos, target, fov }.wire());
        }
    }

    fn apply_camera(&mut self, g: &Gesture) -> Option<Value> {
        if self.edits_locked() {
            return None;
        }
        let edit = self.camera_edit(g)?;
        match self.session.execute_typed(g.shot.context(), Command::CameraEdit(edit)) {
            Ok(v) => Some(v),
            Err(e) => {
                self.errors.push(e.to_string());
                self.toast = Some(Toast::error(e.to_string()));
                None
            }
        }
    }

    fn commit_gesture(&mut self) {
        let Some(g) = self.scene.gesture.take() else { return };
        match g.op {
            CameraOp::Orbit { dx: 0.0, dy: 0.0 } | CameraOp::Pan { dx: 0.0, dy: 0.0 } | CameraOp::Dolly { delta: 0.0 } => return,
            _ => {}
        }
        if self.apply_camera(&g).is_none()
            && let Some((_, page)) = self.live
        {
            self.stage.send(page, &StageCommand::ClearPreview.wire());
        }
    }

    /// Per-frame scene work: finish a dolly after the wheel rests, refresh the camera readout.
    pub fn scene_pump(&mut self) {
        if self.scene.gesture.as_ref().is_some_and(|g| g.last_wheel.is_some_and(|t| t.elapsed() > Duration::from_millis(250))) {
            self.commit_gesture();
        }
        if self.scene.camera || self.ui.tab == "Scene" {
            if self.scene.camera {
                self.sample_authored();
            }
            if self.scene.asked_state.is_none_or(|t| t.elapsed() > Duration::from_millis(400))
                && let Some((_, page)) = self.live
            {
                self.scene.next += 1;
                let id = self.scene.next;
                self.stage.send(page, &StageCommand::ReadCamera { id }.wire());
                self.scene.asked_state = Some(Instant::now());
            }
        }
    }

    /// Frame Subject: ask the page for the bounds of what the shot shows.
    pub fn frame_subject(&mut self) {
        let show = self.session.active().and_then(|d| d.live.shots.get(d.live.cur)).map(|s| s.show.clone()).unwrap_or_default();
        self.request_frame(FrameOrigin::Editor, show);
    }

    pub(crate) fn request_frame(&mut self, origin: FrameOrigin, show: Vec<String>) -> Option<u64> {
        let (uid, page) = self.live?;
        let shot = self.current_shot()?;
        if shot.context().document.get() != uid {
            return None;
        }
        self.scene.next += 1;
        let id = self.scene.next;
        self.scene.frame = Some(FrameRequest { id, origin, page, shot, spheres: None });
        self.stage.send(page, &StageCommand::Frame { id, show: &show }.wire());
        Some(id)
    }

    fn matches_frame(&self, id: u64) -> bool {
        self.scene.frame.as_ref().is_some_and(|r| {
            r.id == id && self.live == Some((r.shot.context().document.get(), r.page)) && self.current_shot().as_ref() == Some(&r.shot)
        })
    }

    pub(crate) fn take_chat_frame(&mut self, id: u64) -> Result<Option<Vec<([f64; 3], f64)>>, &'static str> {
        if !self.matches_frame(id) || self.scene.frame.as_ref().is_none_or(|r| r.origin != FrameOrigin::Chat) {
            return Err("Framing was canceled because the shot or request changed.");
        }
        if self.scene.frame.as_ref().is_none_or(|r| r.spheres.is_none()) {
            return Ok(None);
        }
        Ok(self.scene.frame.take().and_then(|r| r.spheres))
    }

    pub(crate) fn on_cam_framed(&mut self, id: u64, spheres: Vec<([f64; 3], f64)>) {
        if !self.matches_frame(id) {
            return;
        }
        let Some(request) = self.scene.frame.as_mut() else { return };
        if request.origin == FrameOrigin::Chat {
            request.spheres.get_or_insert(spheres);
            return;
        }
        self.scene.frame = None;
        self.camera_action(CameraOp::Frame { spheres: spheres.into_iter().map(|(c, r)| Sphere { c, r }).collect() });
    }

    fn live_t(&self) -> f64 {
        self.session.active().map_or(0.0, |d| d.live.t)
    }

    fn camera_action(&mut self, op: CameraOp) -> Option<Value> {
        self.sample_authored();
        let g = Gesture { shot: self.current_shot()?, op, playhead: self.live_t(), last_wheel: None };
        if self.camera_edit(&g).is_none() {
            self.toast = Some(Toast::info("Waiting for the camera samples. Try again shortly."));
            return None;
        }
        self.apply_camera(&g)
    }

    /// Compatibility adapter for scripted UI tests.
    pub fn camera_op(&mut self, op: &str, extra: Value) {
        let mut params = extra.as_object().cloned().unwrap_or_default();
        params.insert("op".into(), json!(op));
        match CameraEdit::decode(&Value::Object(params)) {
            Ok(edit) => {
                self.camera_action(edit.op);
            }
            Err(e) => self.toast = Some(Toast::error(e.to_string())),
        }
    }

    /// New 3D Label: the page found where the click landed.
    pub fn on_label_picked(&mut self, local: Option<[f64; 3]>) {
        let Some(group) = self.scene.new_label.take() else { return };
        match local {
            Some(l) => {
                if let Some(r) = self.run("label.add", json!({ "group": group, "local": l })) {
                    let id = r["id"].as_str().unwrap_or("").to_owned();
                    self.run("select.set", json!({ "targets": [{ "kind": "label", "id": id }] }));
                }
            }
            None => self.toast = Some(Toast::info("That click does not reach the ground plane of the group.")),
        }
    }

    /// Stage input in Scene editing. True when it took the frame's pointer input.
    pub(crate) fn scene_input(&mut self, ui: &egui::Ui, rect: egui::Rect, response: &egui::Response, size: crate::stage::StageSize) -> bool {
        let to_stage = |p: egui::Pos2| {
            (f64::from((p.x - rect.min.x) / rect.width() * size.w as f32), f64::from((p.y - rect.min.y) / rect.height() * size.h as f32))
        };
        let k = f64::from(size.w as f32 / rect.width());
        if self.scene.camera {
            return self.camera_input(ui, response, k);
        }
        if let Some(group) = self.scene.new_label.clone() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            if response.clicked()
                && let (Some(p), Some((_, page))) = (response.interact_pointer_pos(), self.live)
            {
                let (x, y) = to_stage(p);
                self.scene.next += 1;
                let id = self.scene.next;
                self.stage.send(page, &json!({ "op": "label.pick", "id": id, "group": group, "x": x, "y": y }));
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.scene.new_label = None;
            }
            return true;
        }
        self.label_drag_input(ui, response, &to_stage)
    }

    fn camera_input(&mut self, ui: &egui::Ui, response: &egui::Response, k: f64) -> bool {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.set_camera_mode(false);
            return true;
        }
        if response.drag_started() {
            let m = ui.input(|i| i.modifiers);
            let Some(shot) = self.current_shot() else {
                return true;
            };
            let op = match (m.shift, self.scene.tool) {
                (true, _) | (_, Some(CamTool::Pan)) => CameraOp::Pan { dx: 0., dy: 0. },
                (_, Some(CamTool::Dolly)) => CameraOp::Dolly { delta: 0. },
                _ => CameraOp::Orbit { dx: 0., dy: 0. },
            };
            self.sample_authored();
            self.scene.gesture = Some(Gesture { shot, op, playhead: self.live_t(), last_wheel: None });
        }
        if response.dragged()
            && let Some(g) = self.scene.gesture.as_mut()
            && g.last_wheel.is_none()
        {
            let d = response.drag_delta();
            match &mut g.op {
                CameraOp::Dolly { delta } => *delta += f64::from(d.y) * k,
                CameraOp::Orbit { dx, dy } | CameraOp::Pan { dx, dy } => {
                    *dx += f64::from(d.x) * k;
                    *dy += f64::from(d.y) * k;
                }
                _ => return true,
            }
            self.preview_gesture();
        }
        if response.drag_stopped() && self.scene.gesture.as_ref().is_some_and(|g| g.last_wheel.is_none()) {
            self.commit_gesture();
        }
        if response.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0.0 {
                self.sample_authored();
                let playhead = self.live_t();
                let Some(shot) = self.current_shot() else {
                    return true;
                };
                let g = self.scene.gesture.get_or_insert(Gesture { shot, op: CameraOp::Dolly { delta: 0. }, playhead, last_wheel: None });
                if let CameraOp::Dolly { delta } = &mut g.op {
                    *delta -= f64::from(wheel);
                    g.last_wheel = Some(Instant::now());
                    self.preview_gesture();
                }
            }
        }
        true
    }

    fn label_drag_input(&mut self, ui: &egui::Ui, response: &egui::Response, to_stage: &dyn Fn(egui::Pos2) -> (f64, f64)) -> bool {
        let Some((_, page)) = self.live else { return false };
        if self.scene.label_drag.is_none() && response.drag_started() {
            let hit = ui.input(|i| i.pointer.press_origin()).map(|o| {
                let (x, y) = to_stage(o);
                self.session.active().map(|d| crate::bridge::hit_test(&d.live.rects, x, y))
            });
            if let Some(Some(crate::bridge::Hit::Element(Target::Label { id }))) = hit {
                let o = self
                    .session
                    .active()
                    .and_then(|d| d.stage.as_ref())
                    .and_then(|s| s.labels.as_ref())
                    .and_then(|l| l.get(&id))
                    .cloned()
                    .unwrap_or_default();
                self.scene.label_drag = Some(LabelDrag { id, base: (o.dx.unwrap_or(0.0), o.dy.unwrap_or(0.0)), moved: (0.0, 0.0) });
            }
        }
        let Some(ld) = self.scene.label_drag.as_mut() else { return false };
        if response.dragged() {
            let d = response.drag_delta();
            let scale = f64::from(self.session.active().map_or(1.0, |d| crate::app::stage_size(d).w as f32) / response.rect.width());
            ld.moved.0 += f64::from(d.x) * scale;
            ld.moved.1 += f64::from(d.y) * scale;
            let (dx, dy) = (ld.base.0 + ld.moved.0, ld.base.1 + ld.moved.1);
            let id = ld.id.clone();
            self.stage.send(page, &json!({ "op": "label.offset", "id": id, "dx": dx, "dy": dy }));
        }
        if response.drag_stopped()
            && let Some(ld) = self.scene.label_drag.take()
        {
            let (dx, dy) = (ld.base.0 + ld.moved.0, ld.base.1 + ld.moved.1);
            if ld.moved != (0.0, 0.0) {
                self.run("label.set", json!({ "id": ld.id, "set": { "dx": (dx * 100.0).round() / 100.0, "dy": (dy * 100.0).round() / 100.0 } }));
            }
        }
        true
    }

    /// What a drag of the orbit tool does, without the pointer: used by the self-test run.
    pub fn orbit_by(&mut self, dx: f64, dy: f64) -> Option<Value> {
        self.camera_action(CameraOp::Orbit { dx, dy })
    }

    /// The label selected, if exactly that.
    /// Only the inset is selected.
    pub fn inset_selected(&self) -> bool {
        matches!(self.session.active().map(|d| d.selection.targets.as_slice()), Some([Target::Inset]))
    }

    pub fn selected_label(&self) -> Option<String> {
        match self.session.active()?.selection.targets.as_slice() {
            [Target::Label { id }] => Some(id.clone()),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- overlays

/// Camera mode's chip and gizmo, and the selected label's box, anchor and leader.
pub fn overlays(app: &LythosApp, painter: &egui::Painter, rect: egui::Rect, size: crate::stage::StageSize, t: &Tokens) {
    let Some(d) = app.session.active() else { return };
    let map = |x: f64, y: f64| pos2(rect.min.x + x as f32 * rect.width() / size.w as f32, rect.min.y + y as f32 * rect.height() / size.h as f32);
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
    // The card is dimmed to half so the subject is visible.
    if let Some(c) = d.live.rects.card {
        let r = egui::Rect::from_min_max(map(c.rect.x, c.rect.y), map(c.rect.x + c.rect.w, c.rect.y + c.rect.h));
        painter.rect_filled(r, 0.0, Color32::from_white_alpha(70));
    }
    let key = d.live.shots.get(d.live.cur).map(|s| s.key.clone()).unwrap_or_default();
    let keys = d.stage.as_ref().and_then(|s| s.shots.as_ref()).and_then(|m| m.get(&key)).and_then(|o| o.cam.as_ref()).and_then(|c| c.keys.clone());
    let label = match keys {
        Some(k) if !k.is_empty() => {
            let ks: Vec<lythos_engine::camera::Key> =
                k.iter().map(|x| lythos_engine::camera::Key { t: x.t, pos: x.pos, target: x.target, linear: false }).collect();
            let i = lythos_engine::camera::key_at(&ks, d.live.t).unwrap_or(0);
            format!("Editing key {} at {:.1} s", i + 1, k[i].t)
        }
        _ => "Camera: authored · edit to convert to keys".to_owned(),
    };
    let chip = egui::Rect::from_min_size(pos2(rect.min.x + 10.0, rect.max.y - 30.0), vec2(310.0, 20.0));
    painter.rect_filled(chip, 4.0, t.accent);
    painter.text(chip.center(), egui::Align2::CENTER_CENTER, label, theme::font(12.0), t.accent_text);
    gizmo(app, painter, rect, t);
}

/// An axis triad top right: X red-orange, Y blue, Z grey, with the mode badge under it.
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
        vec2((v[0] * right[0] + v[1] * right[1] + v[2] * right[2]) as f32, -((v[0] * up[0] + v[1] * up[1] + v[2] * up[2]) as f32)) * 38.0
    };
    painter.circle_filled(origin, 52.0, Color32::from_black_alpha(26));
    for (axis, name, colour) in [
        ([1.0, 0.0, 0.0], "X", Color32::from_rgb(0xE0, 0x60, 0x2A)),
        ([0.0, 1.0, 0.0], "Y", Color32::from_rgb(0x2E, 0x7D, 0xD1)),
        ([0.0, 0.0, 1.0], "Z", Color32::from_rgb(0x80, 0x80, 0x80)),
    ] {
        let end = origin + proj(axis);
        painter.line_segment([origin, end], Stroke::new(2.0, colour));
        painter.text(end + (end - origin).normalized() * 9.0, egui::Align2::CENTER_CENTER, name, theme::bold(11.0), colour);
    }
    painter.text(origin + vec2(0.0, 62.0), egui::Align2::CENTER_CENTER, "CAMERA", theme::bold(10.0), t.text);
}

// ---------------------------------------------------------------- ribbon

/// The Scene tab's groups: tools, numbers, timing, travel, visibility, labels.
pub fn ribbon(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::{big_button_ex, group, rows, small_button, spinner};
    let tk = Tokens::get(ui.ctx());
    if !app.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene) {
        ui.label(RichText::new("This deck's engine does not expose its shots, so the Scene tab is off.").font(theme::font(13.0)).color(tk.text_dim));
        return;
    }
    let ready = app.scene_ready();
    let ov = app.cur_override().unwrap_or_default();
    let cur = app.session.active().and_then(|d| d.live.shots.get(d.live.cur)).cloned().unwrap_or_default();
    let has_cam = ov.cam.is_some() || ov.shift.is_some() || ov.shift_y.is_some();
    let on = app.scene.camera;
    let label = |ui: &mut egui::Ui, text: &str| {
        ui.add_sized([62.0, 22.0], egui::Label::new(RichText::new(text).font(theme::font(12.0)).color(tk.text_dim)));
    };
    group(ui, |ui| {
        for (icon, name, tool) in
            [(Icon::Rotate, "Orbit", CamTool::Orbit), (Icon::Arrange, "Pan", CamTool::Pan), (Icon::Zoom, "Dolly", CamTool::Dolly)]
        {
            let sel = on && app.scene.tool == Some(tool);
            if big_button_ex(ui, icon, name, ready, false, sel).0.on_hover_text("Drag the stage; the wheel dollies. Esc leaves Camera mode").clicked()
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
            if small_button(ui, Icon::Plus, "Add key", ready, false).on_hover_text("A key at the playhead with the current state").clicked() {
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
                if let Some(v) = spinner(ui, "offx", "Offset X", ov.shift.unwrap_or(0.0), 0.05, "", 58.0).filter(|_| ready) {
                    app.camera_action(CameraOp::Shift { shift: Some(v), shift_y: None });
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Offset Y");
                if let Some(v) = spinner(ui, "offy", "Offset Y", ov.shift_y.unwrap_or(0.0), 0.05, "", 58.0).filter(|_| ready) {
                    app.camera_action(CameraOp::Shift { shift: None, shift_y: Some(v) });
                }
            });
            ui.horizontal(|ui| {
                label(ui, "FOV");
                if let Some(v) = spinner(ui, "fov", "Field of view", fov.round(), 1.0, "°", 58.0).filter(|_| ready) {
                    app.camera_action(CameraOp::Fov { fov: v });
                }
            });
        });
    });
    group(ui, |ui| {
        let pct = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.speed).unwrap_or(1.0) * 100.0;
        let still = ov.still.unwrap_or(cur.still);
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                label(ui, "Deck speed");
                if let Some(v) = spinner(ui, "speed", "Deck speed", pct.round(), 5.0, " %", 64.0).filter(|_| ready) {
                    app.run("scene.speed", json!({ "value": (v / 100.0 * 1000.0).round() / 1000.0 }));
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Shot rate");
                if let Some(v) = spinner(ui, "rate", "Shot rate", ov.rate.unwrap_or(1.0), 0.1, " ×", 64.0).filter(|_| ready) {
                    app.run("shot.set", json!({ "set": { "rate": v } }));
                }
            });
            ui.horizontal(|ui| {
                if lythos_chrome::widgets::segmented(ui, &["On key", "At once"], usize::from(still), ready).is_some_and(|i| (i == 1) != still) {
                    app.run("shot.set", json!({ "set": { "still": !still } }));
                }
            });
        });
    });
    group(ui, |ui| {
        let frozen = ov.t_max.is_some_and(|m| m.is_some());
        let at = app.session.active().map_or(0.0, |d| d.live.t);
        rows(ui, |ui| {
            if small_button(ui, Icon::Pause, "Freeze frame", ready, frozen).on_hover_text("Freeze the shot at its current frame").clicked() {
                let t = (frozen_moment(
                    at,
                    ov.rate,
                    ov.t_off,
                    ov.t_max.flatten().or_else(|| app.session.active().and_then(|d| d.live.shots.get(d.live.cur).and_then(|x| x.t_max))),
                ) * 100.0)
                    .round()
                    / 100.0;
                app.run("shot.set", json!({ "set": { "tOff": t, "tMax": t } }));
            }
            if small_button(ui, Icon::Play, "Unfreeze", frozen || ov.t_off.is_some(), false).clicked() {
                app.run("shot.set", json!({ "unset": ["tOff", "tMax"] }));
            }
            if small_button(ui, Icon::Lock, "Hold camera", ready, false).on_hover_text("Fix the camera at its view now, with no motion").clicked() {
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
                if let Some(v) = spinner(ui, "tdur", "Travel in", dur.unwrap_or(1.3), 0.1, " s", 72.0).filter(|_| ready) {
                    app.run("shot.set", json!({ "set": { "travel": { "dur": v, "lift": lift } } }));
                }
                if dur.is_some() && small_button(ui, Icon::Close, "Auto", true, false).clicked() {
                    app.run("shot.set", json!({ "unset": ["travel"] }));
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Arc");
                if let Some(v) = spinner(ui, "tlift", "Travel arc", lift.unwrap_or(0.0), 1.0, "", 72.0).filter(|_| ready) {
                    app.run("shot.set", json!({ "set": { "travel": { "dur": dur, "lift": v } } }));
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
                if let Some(v) = spinner(ui, "scrim", "Scrim", (ov.scrim.unwrap_or(0.0) * 100.0).round(), 5.0, " %", 64.0).filter(|_| ready) {
                    app.run("shot.set", json!({ "set": { "scrim": v / 100.0 } }));
                }
            });
        });
    });
    group(ui, |ui| {
        let groups = app.session.active().map(|d| d.live.groups.clone()).unwrap_or_default();
        let shown = cur.show.clone();
        let offsets = app
            .session
            .active()
            .and_then(|d| d.stage.as_ref())
            .and_then(|s| s.labels.as_ref())
            .map(|l| l.iter().filter(|(_, o)| o.dx.is_some() || o.dy.is_some()).map(|(k, _)| k.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        rows(ui, |ui| {
            let b = app.scene.label_bounds;
            if small_button(ui, Icon::Guides, "Label bounds", ready, b).clicked() {
                app.scene.label_bounds = !b;
            }
            let armed = app.scene.new_label.is_some();
            if small_button(ui, Icon::Pin, "New 3D label", ready && !groups.is_empty(), armed).on_hover_text("Click the stage to place it").clicked()
                && let Some(g) = shown.first().cloned().or_else(|| groups.first().cloned())
            {
                app.scene.new_label = Some(g);
                app.set_camera_mode(false);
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

/// Design > Card palette.
pub fn palette(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::widgets::{group, rows};
    let tk = Tokens::get(ui.ctx());
    let ready = app.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene);
    let vars = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.vars.clone()).unwrap_or_default();
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // The colours this deck defines, as it wrote them.
                for (name, label, default) in crate::colour::deck_colours(app) {
                    let id = egui::Id::unique(("palette", name));
                    let dragged: Option<[u8; 3]> = ui.data(|d| d.get_temp(id));
                    let mut c = dragged.or_else(|| vars.get(name).and_then(|v| parse_hex(v))).unwrap_or(default);
                    let r = ui.add_enabled(ready, |ui: &mut egui::Ui| ui.color_edit_button_srgb(&mut c)).on_hover_text(label);
                    if r.changed() {
                        ui.data_mut(|d| d.insert_temp(id, c));
                    } else if dragged.is_some() && !ui.input(|i| i.pointer.any_down()) {
                        // Applied when the mouse is let go, so a drag is one change.
                        ui.data_mut(|d| d.remove_temp::<[u8; 3]>(id));
                        app.run("design.var", json!({ "name": name, "value": if c == default { Value::Null } else { Value::String(hex(c)) } }));
                    }
                }
            });
            ui.add_space(2.0);
            ui.label(RichText::new("Card palette").font(theme::font(11.0)).color(tk.text_dim));
        });
        rows(ui, |ui| {
            if lythos_chrome::widgets::small_button(ui, lythos_chrome::icons::Icon::ResetSlide, "Reset palette", ready && !vars.is_empty(), false)
                .clicked()
            {
                for (name, _, _) in PALETTE {
                    if vars.contains_key(name) {
                        app.run("design.var", json!({ "name": name, "value": null }));
                    }
                }
            }
        });
    });
}

// ---------------------------------------------------------------- the Format Scene pane

/// A number the user edits; `Some` when committed.
fn number(ui: &mut egui::Ui, lid: egui::Id, v: f64, range: std::ops::RangeInclusive<f64>, speed: f64) -> Option<f64> {
    let mut x = v;
    let r = ui.add(egui::DragValue::new(&mut x).range(range).speed(speed).max_decimals(2)).labelled_by(lid);
    (r.drag_stopped() || (r.lost_focus() && r.changed())).then_some(x)
}

/// What the pane is about when nothing on a card is selected.
pub fn pane_wanted(app: &LythosApp) -> bool {
    app.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene && !d.live.shots.is_empty())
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
    if let Some(i) = lythos_chrome::widgets::pill_tabs(ui, &["Camera", "Timing", "Show", "Text"], app.scene.pane_tab) {
        app.scene.pane_tab = i;
    }
    ui.add_space(6.0);
    let Some(_key) = app.cur_key() else { return };
    let o = app.cur_override().unwrap_or_default();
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
    let table = d.text.as_ref().map(|t| t.labels.clone()).unwrap_or_default();
    let label_texts: Vec<String> = d.live.labels.iter().map(|l| l.text.clone()).collect();
    let strings: Vec<String> = d.live.strings.iter().filter(|s| !label_texts.contains(s) && !s.trim().is_empty()).cloned().collect();
    ui.label(RichText::new("Text drawn in this shot").font(theme::bold(12.0)).color(tk.text));
    if strings.is_empty() {
        ui.label(RichText::new("No text to edit in this shot.").font(theme::font(11.0)).color(tk.text_faint));
        return;
    }
    let mut change: Option<(String, String)> = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for s in &strings {
            let shown = table.get(s).cloned().unwrap_or_else(|| s.clone());
            let id = egui::Id::unique("drawn-text").with(s);
            let mut v = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
            let lid = ui.label(RichText::new(s).font(theme::font(10.0)).color(tk.text_faint)).id;
            let r = ui.add(egui::TextEdit::singleline(&mut v).desired_width(f32::INFINITY)).labelled_by(lid);
            ui.data_mut(|d| d.insert_temp(id, v.clone()));
            if r.lost_focus() && v != shown {
                ui.data_mut(|d| d.remove_temp::<String>(id));
                change = Some((s.clone(), v));
            } else if !r.has_focus() {
                ui.data_mut(|d| d.remove_temp::<String>(id));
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
    let keys = o.cam.as_ref().is_some_and(|c| c.mode == "keys");
    row(ui, tk, "Mode", &mut |ui, _| {
        if let Some(i) = lythos_chrome::widgets::segmented(ui, &["Authored", "Keys"], usize::from(keys), true) {
            if i == 0 && keys {
                app.run("camera.reset", json!({}));
            } else if i == 1 && !keys {
                app.camera_action(CameraOp::Fov { fov: app.scene.cam_state.map_or(lythos_engine::camera::DEFAULT_FOV, |c| c.2) });
            }
        }
    });
    if let Some(c) = o.cam.as_ref().filter(|c| c.mode == "keys") {
        let playhead = app.session.active().map_or(0.0, |d| d.live.t);
        let ks: Vec<lythos_engine::camera::Key> = c
            .keys
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|k| lythos_engine::camera::Key { t: k.t, pos: k.pos, target: k.target, linear: false })
            .collect();
        let active = lythos_engine::camera::key_at(&ks, playhead);
        egui::Frame::new().fill(tk.card).stroke(egui::Stroke::new(1.0, tk.card_border)).corner_radius(5).inner_margin(egui::Margin::same(4)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                for (i, k) in c.keys.iter().flatten().enumerate() {
                    let on = active == Some(i);
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), egui::Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Key {} at {:.1} s", i + 1, k.t)));
                    if on {
                        ui.painter().rect_filled(r, 4.0, tk.selected);
                    }
                    let font = egui::FontId::monospace(11.0);
                    ui.painter().text(pos2(r.min.x + 6.0, r.center().y), egui::Align2::LEFT_CENTER, format!("{:.1} s", k.t), font.clone(), tk.text);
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
                    if resp.clicked() {
                        app.run("time.set", json!({ "t": k.t }));
                    }
                }
            },
        );
    }
    if let Some((pos, target, fov)) = app.scene.cam_state {
        let mut set: Option<CameraOp> = None;
        for (name, axis_label) in [("pos", "Position"), ("target", "Target")] {
            let cur = if name == "pos" { pos } else { target };
            row(ui, tk, axis_label, &mut |ui, _| {
                let mut v = cur;
                let mut changed = false;
                for (i, c) in v.iter_mut().enumerate().rev() {
                    let r = ui.add(egui::DragValue::new(c).speed(0.1).max_decimals(2)).on_hover_text(["X", "Y", "Z"][i]);
                    changed |= r.drag_stopped() || (r.lost_focus() && r.changed());
                }
                if changed {
                    set = Some(CameraOp::Set { pos: (name == "pos").then_some(v), target: (name == "target").then_some(v) });
                }
            });
        }
        let dist = ((pos[0] - target[0]).powi(2) + (pos[1] - target[1]).powi(2) + (pos[2] - target[2]).powi(2)).sqrt();
        row(ui, tk, "Distance", &mut |ui, _| {
            ui.label(RichText::new(format!("{dist:.2}")).font(theme::font(12.0)).color(tk.text));
        });
        if let Some(s) = set {
            app.camera_action(s);
        }
        row(ui, tk, "Field of view", &mut |ui, lid| {
            if let Some(v) = number(ui, lid, fov, 10.0..=90.0, 0.5) {
                app.camera_action(CameraOp::Fov { fov: v });
            }
        });
    }
    row(ui, tk, "Offset X", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.shift.unwrap_or(0.0), -0.5..=0.5, 0.005) {
            app.camera_action(CameraOp::Shift { shift: Some(v), shift_y: None });
        }
    });
    row(ui, tk, "Offset Y", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.shift_y.unwrap_or(0.0), -0.5..=0.5, 0.005) {
            app.camera_action(CameraOp::Shift { shift: None, shift_y: Some(v) });
        }
    });
}

fn timing_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, o: &ShotOverride) {
    ui.label(RichText::new("Timing").font(theme::bold(12.0)).color(tk.text));
    let cur = app.session.active().and_then(|d| d.live.shots.get(d.live.cur)).cloned().unwrap_or_default();
    let speed = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.speed).unwrap_or(1.0) * 100.0;
    let mut set: Option<(&str, Value)> = None;
    let mut speed_set: Option<f64> = None;
    row(ui, tk, "Deck speed", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, speed, 25.0..=300.0, 1.0) {
            speed_set = Some(v / 100.0);
        }
    });
    row(ui, tk, "Shot rate", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.rate.unwrap_or(1.0), 0.1..=10.0, 0.05) {
            set = Some(("rate", json!(v)));
        }
    });
    row(ui, tk, "Starts", &mut |ui, _| {
        let still = o.still.unwrap_or(cur.still);
        if let Some(i) = lythos_chrome::widgets::segmented(ui, &["On key", "At once"], usize::from(still), true)
            && (i == 1) != still
        {
            set = Some(("still", json!(i == 1)));
        }
    });
    row(ui, tk, "Start offset", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.t_off.unwrap_or(0.0), 0.0..=600.0, 0.1) {
            set = Some(("tOff", json!(v)));
        }
    });
    row(ui, tk, "Stop at", &mut |ui, lid| {
        let stop = o.t_max.unwrap_or(cur.t_max);
        if stop.is_some() && ui.small_button("Run on").clicked() {
            set = Some(("tMax", Value::Null));
        }
        if let Some(v) = number(ui, lid, stop.unwrap_or(0.0), 0.0..=600.0, 0.1) {
            set = Some(("tMax", json!(v)));
        }
    });
    row(ui, tk, "Travel in", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.travel.as_ref().and_then(|t| t.dur).unwrap_or(1.3), 0.1..=30.0, 0.05) {
            set = Some(("travel", json!({ "dur": v, "lift": o.travel.as_ref().and_then(|t| t.lift) })));
        }
    });
    row(ui, tk, "Poster", &mut |ui, lid| {
        if let Some(v) = number(ui, lid, o.poster.unwrap_or(cur.poster), 0.0..=600.0, 0.1) {
            set = Some(("poster", json!(v)));
        }
    });
    if let Some(v) = speed_set {
        app.run("scene.speed", json!({ "value": (v * 1000.0).round() / 1000.0 }));
    }
    if let Some((k, v)) = set {
        app.run("shot.set", json!({ "set": { k: v } }));
    }
}

fn visibility_rows(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, o: &ShotOverride) {
    ui.label(RichText::new("Show").font(theme::bold(12.0)).color(tk.text));
    let (groups, shown) = app
        .session
        .active()
        .map_or((vec![], vec![]), |d| (d.live.groups.clone(), d.live.shots.get(d.live.cur).map(|s| s.show.clone()).unwrap_or_default()));
    let mut now = o.show.clone().unwrap_or(shown);
    let before = now.clone();
    ui.horizontal_wrapped(|ui| {
        for g in &groups {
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
    row(ui, tk, "Scrim", &mut |ui, lid| {
        let r = ui.add(egui::DragValue::new(&mut scrim).range(0.0..=100.0).suffix(" %")).labelled_by(lid);
        if r.drag_stopped() || (r.lost_focus() && r.changed()) {
            app.run("shot.set", json!({ "set": { "scrim": scrim / 100.0 } }));
        }
    });
    row(ui, tk, "Inset", &mut |ui, _| {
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
    let info = app.session.active().and_then(|d| d.live.labels.iter().find(|l| l.id == id).cloned());
    let Some(info) = info else {
        ui.label(RichText::new(id).font(theme::font(12.0)).color(tk.text_dim));
        return;
    };
    let ov = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.labels.as_ref()).and_then(|l| l.get(id)).cloned().unwrap_or_default();
    let added = info.added;
    let shown =
        app.session.active().and_then(|d| d.text.as_ref()).and_then(|t| t.labels.get(&info.text).cloned()).unwrap_or_else(|| info.text.clone());
    let sharing = app.session.active().map_or(1, |d| d.live.labels.iter().filter(|l| l.text == info.text).count());
    let edit_id = egui::Id::unique("label-text").with(id);
    let mut v = ui.data_mut(|d| d.get_temp::<String>(edit_id)).unwrap_or_else(|| shown.clone());
    let lid = ui.label(RichText::new("Text").font(theme::font(12.0)).color(tk.text_dim)).id;
    let r = ui.add(egui::TextEdit::multiline(&mut v).desired_width(f32::INFINITY).desired_rows(2)).labelled_by(lid);
    ui.data_mut(|d| d.insert_temp(edit_id, v.clone()));
    if r.lost_focus() && v != shown {
        ui.data_mut(|d| d.remove_temp::<String>(edit_id));
        if added {
            app.run("label.set", json!({ "id": id, "set": { "text": v } }));
        } else {
            app.run("label.text", json!({ "text": info.text, "value": v }));
        }
    } else if !r.has_focus() {
        ui.data_mut(|d| d.remove_temp::<String>(edit_id));
    }
    if !added && sharing > 1 {
        ui.label(
            RichText::new(format!("{sharing} labels share this text; changing it changes all of them.")).font(theme::font(11.0)).color(tk.text_faint),
        );
    }
    let mut set: Option<Value> = None;
    row(ui, tk, "Style", &mut |ui, _| {
        let cur = ov.cls.clone().unwrap_or_else(|| info.cls.clone());
        let base = cur.split_whitespace().find(|c| matches!(*c, "e" | "c" | "g" | "tick" | "title")).unwrap_or("").to_owned();
        egui::ComboBox::from_id_salt(("label-style", id)).selected_text(if base.is_empty() { "Pill" } else { &base }).show_ui(ui, |ui| {
            for (name, cls) in
                [("Pill", ""), ("Red italic (e)", "e"), ("Teal italic (c)", "c"), ("Gold italic (g)", "g"), ("Tick", "tick"), ("Title", "title")]
            {
                if ui.selectable_label(base == cls, name).clicked() {
                    set = Some(json!({ "cls": cls }));
                }
            }
        });
    });
    row(ui, tk, "Appears at (s)", &mut |ui, lid| {
        if let Some(x) = number(ui, lid, ov.delay.unwrap_or(info.delay), 0.0..=600.0, 0.1) {
            set = Some(json!({ "delay": x }));
        }
    });
    row(ui, tk, "Hide in this shot", &mut |ui, _| {
        let mut h = ov.hidden.unwrap_or(false);
        if ui.checkbox(&mut h, "").changed() {
            set = Some(json!({ "hidden": h }));
        }
    });
    row(ui, tk, "Offset (px)", &mut |ui, _| {
        ui.label(RichText::new(format!("{:.0}, {:.0}", ov.dx.unwrap_or(0.0), ov.dy.unwrap_or(0.0))).font(theme::font(12.0)).color(tk.text));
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

/// The 3D Elements sidebar: every object of the scene, to show in this shot or delete from the deck.
pub fn elements_panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::{icons::Icon, widgets::small_button};
    let ready = app.scene_ready();
    let ov = app.cur_override().unwrap_or_default();
    let cur = app.session.active().and_then(|d| d.live.shots.get(d.live.cur)).cloned().unwrap_or_default();
    let removed: Vec<String> = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|st| st.removed.clone()).unwrap_or_default();
    let groups: Vec<String> =
        app.session.active().map(|d| d.live.groups.iter().filter(|g| !removed.contains(g)).cloned().collect()).unwrap_or_default();
    let mut now: Vec<String> = ov.show.clone().unwrap_or_else(|| cur.show.clone()).into_iter().filter(|g| !removed.contains(g)).collect();
    ui.horizontal(|ui| {
        ui.label(RichText::new("3D Elements").font(theme::bold(14.0)).color(tk.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, Icon::Close, "Close", true, false).clicked() {
                app.ui.elements_open = false;
            }
        });
    });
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
