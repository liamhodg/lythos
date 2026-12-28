//! Camera gestures preview in the browser and commit once on release.

mod ui;

pub use ui::{elements_panel, overlays, palette, pane, pane_wanted, ribbon};

use std::collections::HashMap;
use std::time::{Duration, Instant};

use lythos_engine::camera::Sphere;
use lythos_engine::cmd::scene::{Authored, CameraEdit, CameraOp};
use lythos_engine::{EditContext, Target};
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::bridge::StageCommand;
use crate::toast::Toast;

/// The shot time the picture is at when the playhead reads `at`: the page's own clock is raw, and
/// the shot's rate, offset and ceiling turn it into the time that is drawn. A freeze must hold
/// that, not the raw reading.
pub(crate) fn frozen_moment(at: f64, rate: Option<f64>, t_off: Option<f64>, t_max: Option<f64>) -> f64 {
    (at * rate.unwrap_or(1.0) + t_off.unwrap_or(0.0)).min(t_max.unwrap_or(f64::MAX)).max(0.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CamTool {
    Orbit,
    Pan,
    Dolly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShotId {
    context: EditContext,
    key: String,
}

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
    spheres: Option<Vec<Sphere>>,
}

#[derive(Default)]
pub struct SceneState {
    pub camera: bool,
    pub tool: Option<CamTool>,
    pub label_bounds: bool,
    pub pane_tab: usize,
    authored: HashMap<String, Authored>,
    sample_asked: Option<(u64, String, Instant)>,
    gesture: Option<Gesture>,
    label_drag: Option<LabelDrag>,
    pub new_label: Option<String>,
    pub cam_state: Option<([f64; 3], [f64; 3], f64)>,
    asked_state: Option<Instant>,
    frame: Option<FrameRequest>,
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
        *self = Self {
            label_bounds: self.label_bounds,
            pane_tab: self.pane_tab,
            next: self.next,
            ..Default::default()
        };
    }
}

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
    pub(crate) fn scene_ready(&self) -> bool {
        self.session.active().is_some_and(|d| d.level >= lythos_model::Level::Scene && !d.live.shots.is_empty())
    }

    /// The interval of shot time where the authored camera of `key` moves, from its samples.
    pub fn scene_authored_span(&self, key: &str) -> Option<(f64, f64)> {
        let a = self.scene.authored.get(key)?;
        let settle = a.settle?;
        Some((0.0, settle))
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.renderer.mark_busy(Instant::now());
        if let Some((_, page)) = self.renderer.live {
            self.renderer.host.send(page, &StageCommand::Play { on: playing });
        }
    }

    fn sample_authored(&mut self) {
        let (Some((_, page)), Some(d)) = (self.renderer.live, self.session.active()) else { return };
        let shot = d.live.cur;
        let Some(info) = d.live.current() else { return };
        if self.scene.authored.contains_key(&info.key)
            || self
                .scene
                .sample_asked
                .as_ref()
                .is_some_and(|(_, k, start)| k == &info.key && start.elapsed().as_secs() < 5)
        {
            return;
        }
        self.scene.next += 1;
        let id = self.scene.next;
        self.renderer.host.send(page, &StageCommand::Sample { id, shot, poster: info.poster });
        self.scene.sample_asked = Some((id, info.key.clone(), Instant::now()));
    }

    pub(crate) fn on_cam_sampled(&mut self, request: u64, authored: Authored) {
        let Some((id, key, _)) = &self.scene.sample_asked else {
            return;
        };
        let current = self.session.active().and_then(|d| d.live.current());
        if *id != request || current.is_none_or(|s| s.key != *key) {
            return;
        }
        let Some((_, key, _)) = self.scene.sample_asked.take() else {
            return;
        };
        self.scene.authored.insert(key, authored);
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
        } else if let Some((_, page)) = self.renderer.live {
            self.renderer.host.send(page, &StageCommand::ClearPreview);
        }
    }

    fn shot_id(&self) -> Option<ShotId> {
        let d = self.session.active()?;
        Some(ShotId { context: d.context(), key: d.live.current()?.key.clone() })
    }

    fn camera_edit(&self, g: &Gesture) -> Option<CameraEdit> {
        let d = self.session.active()?;
        if d.context() != g.shot.context || d.live.current()?.key != g.shot.key {
            return None;
        }
        let authored = match d.current_override().and_then(|o| o.keyed_camera()) {
            Some(_) => None,
            None => Some(self.scene.authored.get(&g.shot.key)?.clone()),
        };
        Some(CameraEdit {
            key: Some(g.shot.key.clone()),
            playhead: g.playhead,
            index: None,
            authored,
            op: g.op.clone(),
        })
    }

    fn preview_gesture(&mut self) {
        let (Some(g), Some((_, page))) = (self.scene.gesture.as_ref(), self.renderer.live) else {
            return;
        };
        let Some(edit) = self.camera_edit(g) else { return };
        if let Ok((pos, target, fov)) = edit.preview(&self.session) {
            self.renderer.host.send(page, &StageCommand::Preview { pos, target, fov });
        }
    }

    fn commit_gesture(&mut self) {
        let Some(g) = self.scene.gesture.take() else { return };
        match g.op {
            CameraOp::Orbit { dx: 0.0, dy: 0.0 }
            | CameraOp::Pan { dx: 0.0, dy: 0.0 }
            | CameraOp::Dolly { delta: 0.0 } => return,
            _ => {}
        }
        if self.camera_edit(&g).and_then(|edit| self.run_typed(edit)).is_none()
            && let Some((_, page)) = self.renderer.live
        {
            self.renderer.host.send(page, &StageCommand::ClearPreview);
        }
    }

    pub fn scene_pump(&mut self) {
        if self
            .scene
            .gesture
            .as_ref()
            .is_some_and(|g| g.last_wheel.is_some_and(|t| t.elapsed() > Duration::from_millis(250)))
        {
            self.commit_gesture();
        }
        if self.scene.camera || self.ui.tab == "Scene" {
            if self.scene.camera {
                self.sample_authored();
            }
            if self.scene.asked_state.is_none_or(|t| t.elapsed() > Duration::from_millis(400))
                && let Some((_, page)) = self.renderer.live
            {
                self.scene.next += 1;
                let id = self.scene.next;
                self.renderer.host.send(page, &StageCommand::ReadCamera { id });
                self.scene.asked_state = Some(Instant::now());
            }
        }
    }

    pub fn frame_subject(&mut self) {
        let show = self.session.active().map(|d| d.shown_groups().to_vec()).unwrap_or_default();
        self.request_frame(FrameOrigin::Editor, show);
    }

    pub(crate) fn request_frame(&mut self, origin: FrameOrigin, show: Vec<String>) -> Option<u64> {
        let (uid, page) = self.renderer.live?;
        let shot = self.shot_id()?;
        if shot.context.document != uid {
            return None;
        }
        self.scene.next += 1;
        let id = self.scene.next;
        self.scene.frame = Some(FrameRequest { id, origin, page, shot, spheres: None });
        self.renderer.host.send(page, &StageCommand::Frame { id, show: &show });
        Some(id)
    }

    fn matches_frame(&self, id: u64) -> bool {
        self.scene.frame.as_ref().is_some_and(|r| {
            r.id == id
                && self.renderer.live == Some((r.shot.context.document, r.page))
                && self.shot_id().as_ref() == Some(&r.shot)
        })
    }

    pub(crate) fn take_chat_frame(&mut self, id: u64) -> Result<Option<Vec<Sphere>>, &'static str> {
        if !self.matches_frame(id) || self.scene.frame.as_ref().is_none_or(|r| r.origin != FrameOrigin::Chat) {
            return Err("Framing was canceled because the shot or request changed.");
        }
        if self.scene.frame.as_ref().is_none_or(|r| r.spheres.is_none()) {
            return Ok(None);
        }
        Ok(self.scene.frame.take().and_then(|r| r.spheres))
    }

    pub(crate) fn on_cam_framed(&mut self, id: u64, spheres: Vec<Sphere>) {
        if !self.matches_frame(id) {
            return;
        }
        let Some(request) = self.scene.frame.as_mut() else {
            return;
        };
        if request.origin == FrameOrigin::Chat {
            request.spheres.get_or_insert(spheres);
            return;
        }
        self.scene.frame = None;
        self.camera_action(CameraOp::Frame { spheres });
    }

    fn live_t(&self) -> f64 {
        self.session.active().map_or(0.0, |d| d.live.t)
    }

    fn camera_action(&mut self, op: CameraOp) -> Option<Value> {
        self.sample_authored();
        let g = Gesture { shot: self.shot_id()?, op, playhead: self.live_t(), last_wheel: None };
        let Some(edit) = self.camera_edit(&g) else {
            self.toast = Some(Toast::info("Waiting for the camera samples. Try again shortly."));
            return None;
        };
        self.run_typed(edit)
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

    pub fn on_label_picked(&mut self, local: Option<[f64; 3]>) {
        let Some(group) = self.scene.new_label.take() else {
            return;
        };
        match local {
            Some(l) => {
                if let Some(r) = self.run("label.add", json!({ "group": group, "local": l })) {
                    let id = r["id"].as_str().unwrap_or("").to_owned();
                    self.select([lythos_engine::Target::Label { id }]);
                }
            }
            None => self.toast = Some(Toast::info("That click does not reach the ground plane of the group.")),
        }
    }

    pub(crate) fn scene_input(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: &egui::Response,
        size: crate::stage::StageSize,
    ) -> bool {
        let to_stage = |p| size.point(rect, p);
        let k = f64::from(size.w as f32 / rect.width());
        if self.scene.camera {
            return self.camera_input(ui, response, k);
        }
        if let Some(group) = self.scene.new_label.clone() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            if response.clicked()
                && let (Some(p), Some((_, page))) = (response.interact_pointer_pos(), self.renderer.live)
            {
                let (x, y) = to_stage(p);
                self.scene.next += 1;
                let id = self.scene.next;
                self.renderer.host.send(page, &StageCommand::LabelPick { id, group: &group, x, y });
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
            let Some(shot) = self.shot_id() else {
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
                let Some(shot) = self.shot_id() else {
                    return true;
                };
                let g = self.scene.gesture.get_or_insert(Gesture {
                    shot,
                    op: CameraOp::Dolly { delta: 0. },
                    playhead,
                    last_wheel: None,
                });
                if let CameraOp::Dolly { delta } = &mut g.op {
                    *delta -= f64::from(wheel);
                    g.last_wheel = Some(Instant::now());
                    self.preview_gesture();
                }
            }
        }
        true
    }

    fn label_drag_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        to_stage: &dyn Fn(egui::Pos2) -> (f64, f64),
    ) -> bool {
        let Some((_, page)) = self.renderer.live else {
            return false;
        };
        if self.scene.label_drag.is_none() && response.drag_started() {
            let hit = ui.input(|i| i.pointer.press_origin()).map(|o| {
                let (x, y) = to_stage(o);
                self.session.active().map(|d| crate::bridge::hit_test(&d.live.rects, x, y))
            });
            if let Some(Some(crate::bridge::Hit::Element(Target::Label { id }))) = hit {
                let o = self
                    .session
                    .active()
                    .and_then(|d| d.stage())
                    .and_then(|s| s.labels.as_ref())
                    .and_then(|l| l.get(&id))
                    .cloned()
                    .unwrap_or_default();
                self.scene.label_drag =
                    Some(LabelDrag { id, base: (o.dx.unwrap_or(0.0), o.dy.unwrap_or(0.0)), moved: (0.0, 0.0) });
            }
        }
        let Some(ld) = self.scene.label_drag.as_mut() else {
            return false;
        };
        if response.dragged() {
            let d = response.drag_delta();
            let scale = f64::from(
                self.session.active().map_or(1.0, |d| crate::app::stage_size(d).w as f32) / response.rect.width(),
            );
            ld.moved.0 += f64::from(d.x) * scale;
            ld.moved.1 += f64::from(d.y) * scale;
            let (dx, dy) = (ld.base.0 + ld.moved.0, ld.base.1 + ld.moved.1);
            let id = ld.id.clone();
            self.renderer.host.send(page, &StageCommand::LabelOffset { id: &id, dx, dy });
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

    pub fn orbit_by(&mut self, dx: f64, dy: f64) -> Option<Value> {
        self.camera_action(CameraOp::Orbit { dx, dy })
    }

    /// Only the inset is selected.
    pub fn inset_selected(&self) -> bool {
        matches!(self.session.active().map(|d| d.selection.targets.as_slice()), Some([Target::Inset]))
    }

    pub(crate) fn begin_label(&mut self) {
        let Some(d) = self.session.active() else { return };
        let Some(group) = d.shown_groups().first().or_else(|| d.live.groups.first()) else {
            self.toast = Some(Toast::info("This deck lists no scene groups to place a label in."));
            return;
        };
        self.scene.new_label = Some(group.clone());
        self.set_camera_mode(false);
    }

    /// The label selected, if exactly that.
    pub fn selected_label(&self) -> Option<String> {
        match self.session.active()?.selection.targets.as_slice() {
            [Target::Label { id }] => Some(id.clone()),
            _ => None,
        }
    }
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
