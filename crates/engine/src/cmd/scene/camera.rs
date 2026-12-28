//! Camera planning, path editing, reset and deck-wide camera transition mode.

use lythos_model::{CamKey, CamOverride};
use serde_json::{Value, json};

use super::camera_edit::{Authored, CameraEdit, CameraOp};
use super::{current_key, edit_stage, ensure_scene, key_of, num, round3};
use crate::camera::{self, Cam};
use crate::cmd::typed::TypedCommand;
use crate::cmd::{bad, required, schema};
use crate::{DocState, Request, Result, Session};

fn check_camera(cam: &CamOverride, cmd: &str) -> Result<()> {
    let keys = cam.keys.iter().flatten();
    let values = keys.flat_map(|k| [k.t].into_iter().chain(k.pos).chain(k.target));
    if values.chain(cam.drift.into_iter().flatten()).any(|n| !n.is_finite()) {
        return Err(bad(cmd, "camera values must be finite after rounding"));
    }
    Ok(())
}

fn keyframe(t: f64, pos: camera::Vec3, target: camera::Vec3) -> CamKey {
    CamKey { t: round3(t), pos: round_v(pos), target: round_v(target), ..Default::default() }
}

// Compare at the same millisecond precision that we store on disk.
fn same_time(a: f64, b: f64) -> bool {
    round3((a - b).abs()) < 0.05
}

fn keys_from_authored(a: &Authored) -> Result<CamOverride> {
    if a.samples.is_empty() {
        return Err(bad("camera.edit", "authored.samples must contain a camera"));
    }
    let mut keys: Vec<_> = a.samples.iter().map(|s| keyframe(s.t, s.pos, s.target)).collect();
    keys.sort_by(|x, y| x.t.total_cmp(&y.t));
    keys.dedup_by(|b, a| same_time(a.t, b.t));
    Ok(CamOverride {
        extra: Default::default(),
        mode: "keys".into(),
        keys: Some(keys),
        drift: a.drift.map(round_v),
        fov: None,
    })
}

pub(super) fn round_v(v: [f64; 3]) -> [f64; 3] {
    v.map(round3)
}

pub(super) struct CamPlan {
    pub(super) key: String,
    pub(super) cam: CamOverride,
    pub(super) shift: (Option<f64>, Option<f64>),
    pub(super) index: usize,
}

pub(super) fn plan_camera(doc: &DocState, edit: &CameraEdit) -> Result<CamPlan> {
    doc.check_stage()?;
    let key = match &edit.key {
        Some(explicit) => explicit.clone(),
        None => current_key(doc)?,
    };
    if !edit.playhead.is_finite() {
        return Err(bad("camera.edit", "playhead must be finite"));
    }
    let playhead = edit.playhead.max(0.0);
    let op = &edit.op;
    let existing = doc.shot_override(&key);
    let mut cam = match (existing.and_then(|o| o.keyed_camera()), &edit.authored) {
        (Some(cam), _) => cam.clone(),
        (None, Some(authored)) => keys_from_authored(authored)?,
        (None, None) => {
            return Err(bad("camera.edit", "the authored camera has to be sampled first: give `authored`"));
        }
    };
    let fov = cam.fov.unwrap_or(camera::DEFAULT_FOV);
    let interactive = matches!(
        op,
        CameraOp::Orbit { .. }
            | CameraOp::Pan { .. }
            | CameraOp::Dolly { .. }
            | CameraOp::Axis { .. }
            | CameraOp::Frame { .. }
    );
    let mut shift = existing.map(|o| (o.shift, o.shift_y)).unwrap_or_default();
    let keyframes = cam.keys.get_or_insert_default();
    let nearest = camera::nearest_key(keyframes, playhead).ok_or_else(|| bad("camera.edit", "no camera keys"))?;
    if edit.index.is_some_and(|idx| idx >= keyframes.len()) {
        return Err(bad("camera.edit", "index is outside the camera path"));
    }
    let add = matches!(op, CameraOp::AddKey);
    let mut index = if add { nearest } else { edit.index.unwrap_or(nearest) };
    let sample = |keys: &mut [CamKey], t| {
        // Authored files can list keys out of order. Match the runtime.
        keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        camera::eval(keys, cam.drift.unwrap_or_default(), playhead)
            .map(|cam| keyframe(t, cam.pos, cam.target))
            .ok_or_else(|| bad("camera.edit", "no camera to sample"))
    };
    // Both Add Key and a drag start from the visible pose. Reuse a nearby key.
    let at = round3(playhead);
    if (add || interactive && edit.index.is_none()) && !same_time(keyframes[nearest].t, at) {
        let key = sample(keyframes, at)?;
        index = keyframes.partition_point(|k| k.t < at);
        keyframes.insert(index, key);
    }
    let key_at_index = &keyframes[index];
    let current = Cam { pos: key_at_index.pos, target: key_at_index.target };
    let updated_cam = match op {
        CameraOp::Orbit { dx, dy } => Some(current.orbit(*dx, *dy)),
        CameraOp::Pan { dx, dy } => Some(current.pan(*dx, *dy, fov)),
        CameraOp::Dolly { delta } => Some(current.dolly(*delta)),
        CameraOp::Axis { axis } => Some(current.along(axis.unwrap_or('z'))),
        CameraOp::Frame { spheres } => {
            shift = (Some(0.0), Some(0.0));
            if !spheres.iter().all(camera::Sphere::valid) {
                return Err(bad("camera.edit", "invalid framing sphere"));
            }
            Some(current.frame(spheres, fov).ok_or_else(|| bad("camera.edit", "no subject to frame"))?)
        }
        CameraOp::Set { pos, target } => {
            Some(Cam { pos: pos.unwrap_or(current.pos), target: target.unwrap_or(current.target) })
        }
        CameraOp::AddKey => None,
        CameraOp::Hold => {
            *keyframes = vec![sample(keyframes, 0.0)?];
            index = 0;
            cam.drift = None;
            None
        }
        CameraOp::DeleteKey => {
            if keyframes.len() <= 1 {
                return Err(bad(
                    "camera.edit",
                    "a camera needs at least one key; use camera.reset to go back to the authored one",
                ));
            }
            keyframes.remove(index);
            index = index.min(keyframes.len() - 1);
            None
        }
        CameraOp::Fov { fov } => {
            if !(10.0..=90.0).contains(fov) {
                return Err(bad("camera.edit", "fov must be between 10 and 90 degrees"));
            }
            cam.fov = Some(round3(*fov)).filter(|value| (value - camera::DEFAULT_FOV).abs() > 1e-9);
            None
        }
        CameraOp::Shift { shift: x, shift_y: y } => {
            for (input, output) in [(x, &mut shift.0), (y, &mut shift.1)] {
                if let Some(value) = input {
                    if !(-0.5..=0.5).contains(value) {
                        return Err(bad("camera.edit", "shift must be between -0.5 and 0.5"));
                    }
                    *output = Some(round3(*value));
                }
            }
            None
        }
    };
    if let Some(next_cam) = updated_cam {
        keyframes[index].pos = round_v(next_cam.pos);
        keyframes[index].target = round_v(next_cam.target);
    }
    // Moving the final pose stops the authored drift, even for out-of-order files.
    if interactive && keyframes.iter().all(|k| k.t <= keyframes[index].t) {
        cam.drift = None;
    }
    check_camera(&cam, "camera.edit")?;
    Ok(CamPlan { key, cam, shift, index })
}

pub(super) fn camera_path(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p, "camera.path")?;
    let list = p
        .get("keys")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 32)
        .ok_or_else(|| bad("camera.path", "`keys` is a list of 1 to 32 keys"))?;
    let mut keys: Vec<CamKey> = Vec::new();
    for k in list {
        let t = k
            .get("t")
            .and_then(Value::as_f64)
            .filter(|t| t.is_finite() && *t >= 0.0)
            .ok_or_else(|| bad("camera.path", "each key has a time `t` of 0 or more"))?;
        let ease = match crate::cmd::optional::<&str>(k, "ease", "camera.path")? {
            None | Some("smooth") => None,
            Some("linear") => Some("linear".to_owned()),
            Some(other) => return Err(bad("camera.path", format!("ease is smooth or linear, not {other}"))),
        };
        let pos = required(k, "pos", "camera.path")?;
        let target = required(k, "target", "camera.path")?;
        keys.push(CamKey { ease, ..keyframe(t, pos, target) });
    }
    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    if keys.windows(2).any(|w| same_time(w[1].t, w[0].t)) {
        return Err(bad("camera.path", "two keys are closer than 0.05 s"));
    }
    let n = keys.len();
    edit_stage(s, "Set camera", false, |st| {
        let o = st.shots.get_or_insert_default().entry(key.clone()).or_default();
        let cam = o.cam.get_or_insert_default();
        cam.mode = "keys".into();
        cam.keys = Some(keys);
        cam.drift = None;
        if let Some(v) = p.get("fov") {
            cam.fov =
                Some(num(v, "fov", 10.0, 90.0, "camera.path")?).filter(|f| (f - camera::DEFAULT_FOV).abs() > 1e-9);
        }
        for (name, value) in [("shift", &mut o.shift), ("shiftY", &mut o.shift_y)] {
            if let Some(v) = p.get(name) {
                *value = Some(num(v, name, -0.5, 0.5, "camera.path")?);
            }
        }
        check_camera(cam, "camera.path")
    })?;
    Ok(json!({ "key": key, "keys": n }))
}

pub(super) fn camera_reset(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p, "camera.reset")?;
    edit_stage(s, "Reset to Authored", false, |st| {
        if let Some(o) = st.shots.as_mut().and_then(|m| m.get_mut(&key)) {
            o.cam = None;
            o.shift = None;
            o.shift_y = None;
        }
        Ok(())
    })?;
    Ok(json!({ "key": key }))
}

pub(super) fn camera_path_schema() -> Value {
    let keyframe = schema::obj(
        json!({ "t": { "type": "number", "minimum": 0 }, "pos": schema::vec3(), "target": schema::vec3(), "ease": { "enum": ["smooth", "linear"] } }),
        &["t", "pos", "target"],
        Value::Null,
    );
    schema::obj(
        json!({
            "key": schema::str_(),
            "keys": { "type": "array", "items": keyframe, "minItems": 1, "maxItems": 32 },
            "fov": schema::range(10.0..=90.0),
            "shift": schema::range(-0.5..=0.5),
            "shiftY": schema::range(-0.5..=0.5)
        }),
        &["keys"],
        json!([{ "keys": [{ "t": 0, "pos": [0, 2, 10], "target": [0, 0, 0] }] }]),
    )
}

pub(super) fn camera_reset_schema() -> Value {
    schema::obj(json!({ "key": schema::str_() }), &[], json!([{}]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesignCamera {
    mode: &'static str,
}

impl DesignCamera {
    pub fn fly() -> Self {
        Self { mode: "fly" }
    }

    pub fn cut() -> Self {
        Self { mode: "cut" }
    }
}

impl TypedCommand for DesignCamera {
    const ID: &'static str = "design.camera";

    fn decode(p: &Value) -> Result<Self> {
        match p.get("move").and_then(Value::as_str) {
            Some("cut") => Ok(Self::cut()),
            Some("fly") => Ok(Self::fly()),
            _ => Err(bad(Self::ID, "`move` is \"fly\" or \"cut\"")),
        }
    }

    fn schema() -> Value {
        schema::obj(json!({ "move": { "enum": ["fly", "cut"] } }), &["move"], json!([{ "move": "fly" }]))
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let cut = self.mode == "cut";
        s.doc()?.check_stage()?;
        if s.doc()?.stage.as_ref().is_some_and(|st| st.camera.as_deref() == Some("cut")) == cut {
            return Ok(Value::Null);
        }
        s.edit("Camera movement", |d| {
            ensure_scene(d)?;
            d.stage_mut()?.camera = cut.then(|| "cut".to_owned());
            Ok(())
        })?;
        s.push_request(Request::Reload);
        Ok(Value::Null)
    }
}
