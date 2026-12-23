//! Scene editing: everything is data in `stage.json`, applied by the runtime
//! through the engine hooks. Commands here change that data; the page redraws from it.

use indexmap::IndexMap;
use lythos_model::{CamKey, CamOverride, DeckText, LabelOverride, Level, Patched, ShotOverride, Slide, StageData, Travel, patch_engine};
use serde_json::{Value, json};

use super::layout::adopt;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::camera::{self, Cam, Key};
use crate::{ClippedCard, DocState, EngineError, Request, Result, Session, ShotInfo, SlideClip, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("scene.speed", "Deck Speed", ["Scene", "Timing"], None, "{value: 0.25..3 | null}", has_doc, speed),
        cmd!(
            "shot.set",
            "Shot Timing and Look",
            ["Scene", "Timing"],
            None,
            "{key?, set?: {rate, tOff, tMax, still, poster, scrim, shift, shiftY, show, inset, travel}, unset?: [field]}",
            has_doc,
            shot_set
        ),
        cmd!(
            "camera.edit",
            "Edit Camera",
            ["Scene", "Camera"],
            None,
            "{key?, op: orbit|pan|dolly|axis|frame|set|add_key|delete_key|fov|shift, playhead?, authored?, dx?, dy?, delta?, axis?, spheres?, pos?, target?, fov?, index?, shift?, shiftY?}",
            has_doc,
            camera_edit
        ),
        cmd!(
            "camera.path",
            "Set Camera Path",
            ["Scene", "Camera"],
            None,
            "{key?, keys: [{t, pos: [x, y, z], target: [x, y, z], ease?: smooth|linear}], fov?, shift?, shiftY?}",
            has_doc,
            camera_path
        ),
        cmd!("camera.reset", "Reset to Authored", ["Scene", "Camera"], None, "{key?}", has_doc, camera_reset),
        cmd!(
            "label.set",
            "3D Label",
            ["Scene", "Labels"],
            None,
            "{id, set?: {dx, dy, hidden, delay, cls, text, big, local, on}, unset?: [field]}",
            has_doc,
            label_set
        ),
        cmd!("label.text", "3D Label Text", ["Scene", "Labels"], None, "{text, value}", has_doc, label_text),
        cmd!(
            "label.add",
            "New 3D Label",
            ["Scene", "Labels"],
            None,
            "{text?, group, local: [x, y, z], on?: [key], cls?, big?, delay?}",
            has_doc,
            label_add
        ),
        cmd!("label.delete", "Delete 3D Label", ["Scene", "Labels"], None, "{id}", has_doc, label_delete),
        cmd!(
            "shot.new",
            "New Shot",
            ["Scene", "Shots"],
            None,
            "{base?: $empty | shot key, layout?: title|content|columns|section|centred|title-only|blank}",
            has_doc,
            shot_new
        ),
        cmd!("shot.continue", "Continue Card", ["Scene", "Shots"], None, "{}", has_doc, shot_continue),
        cmd!("shot.duplicate", "Duplicate Shot", ["Scene", "Shots"], None, "{key? | keys?}", has_doc, shot_duplicate),
        cmd!(noundo "shot.copy", "Copy Slides", ["Scene", "Shots"], None, "{key? | keys?} → {text}", has_doc, shot_copy),
        cmd!("shot.cut", "Cut Slides", ["Scene", "Shots"], None, "{key? | keys?} → {text}", has_doc, shot_cut),
        cmd!("shot.paste", "Paste Slides", ["Scene", "Shots"], None, "{text?: copied slides, after?: shot key}", has_doc, shot_paste),
        cmd!("scene.remove_object", "Remove 3D Object", ["Scene"], None, "{name}", has_doc, remove_object),
        cmd!("scene.restore_object", "Restore 3D Object", ["Scene"], None, "{name}", has_doc, restore_object),
        cmd!("shot.hide", "Hide Shot", ["Scene", "Shots"], None, "{key? | keys?, hidden?: bool (default: toggle)}", has_doc, shot_hide),
        cmd!("shot.join", "Join Previous Slide", ["Scene", "Shots"], None, "{key?}", has_doc, shot_join),
        cmd!("shot.delete", "Delete Shot", ["Scene", "Shots"], None, "{key? | keys?}", has_doc, shot_delete),
        cmd!(
            "shot.move",
            "Move Shot",
            ["Scene", "Shots"],
            None,
            "{key? | keys?, to: card position among the slides staying put}",
            has_doc,
            shot_move
        ),
        cmd!("stage.prune", "Remove Unused Overrides", ["File", "Info"], None, "{shots?: [key], labels?: [id]}", has_doc, prune),
        cmd!("design.camera", "Camera Movement", ["Design"], None, "{move: \"fly\" | \"cut\"}", has_doc, design_camera),
        cmd!("design.var", "Card Palette", ["Design"], None, "{name, value | null}", has_doc, design_var),
    ]
}

// ---------------------------------------------------------------- plumbing

fn current_key(d: &DocState) -> Result<String> {
    d.live.shots.get(d.live.cur).map(|s| s.key.clone()).ok_or_else(|| EngineError::Other("the stage has not listed its shots yet".into()))
}

fn key_of(d: &DocState, p: &Value) -> Result<String> {
    match p.get("key").and_then(Value::as_str) {
        Some(k) => Ok(k.to_owned()),
        None => current_key(d),
    }
}

/// Put the hooks into the deck's engine and the runtime next to them. True if the archive changed.
fn ensure_scene(d: &mut DocState) -> Result<bool> {
    if d.level < Level::Scene {
        return Err(EngineError::Other("This deck's engine does not expose its shots, so the Scene tab is off.".into()));
    }
    let mut changed = d.ensure_runtime()?;
    let now = now_secs();
    for path in ["app.js", "src/main.js"] {
        let Some(js) = d.member_str(path) else { continue };
        if let Patched::Applied(new) = patch_engine(js) {
            d.archive.set(path, new.into_bytes(), now)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// One undoable change to `stage.json`. A structural change (shots added, removed or reordered,
/// labels created) reloads the page; any other is sent to it as `stage.set`.
fn edit_stage(s: &mut Session, label: &str, structural: bool, f: impl FnOnce(&DocState, &mut StageData) -> Result<()>) -> Result<()> {
    let installed = s.edit(label, |d| {
        let installed = ensure_scene(d)?;
        let mut st = d.stage.take().unwrap_or_default();
        let r = f(d, &mut st);
        d.stage = Some(st);
        r?;
        d.touch_stage();
        Ok(installed)
    })?;
    s.push_request(if structural || installed { Request::Reload } else { Request::Stage });
    Ok(())
}

fn num(v: &Value, name: &str, lo: f64, hi: f64, cmd: &str) -> Result<f64> {
    let n = v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad(cmd, format!("{name} is a number")))?;
    if !(lo..=hi).contains(&n) {
        return Err(bad(cmd, format!("{name} is between {lo} and {hi}")));
    }
    Ok(round3(n))
}

fn round3(n: f64) -> f64 {
    (n * 1000.0).round() / 1000.0
}

// ---------------------------------------------------------------- speed and shot fields

fn speed(s: &mut Session, p: &Value) -> Result<Value> {
    let v = match p.get("value") {
        Some(Value::Null) | None => None,
        Some(v) => Some(num(v, "speed", 0.25, 3.0, "scene.speed")?).filter(|n| (n - 1.0).abs() > 1e-9),
    };
    edit_stage(s, "Deck speed", false, |_, st| {
        st.speed = v;
        Ok(())
    })?;
    Ok(Value::Null)
}

fn set_shot_field(o: &mut ShotOverride, name: &str, v: &Value) -> Result<()> {
    const C: &str = "shot.set";
    match name {
        "rate" => o.rate = Some(num(v, "rate", 0.1, 10.0, C)?),
        "tOff" => o.t_off = Some(num(v, "tOff", 0.0, 600.0, C)?),
        "tMax" => o.t_max = Some(if v.is_null() { None } else { Some(num(v, "tMax", 0.0, 600.0, C)?) }),
        "still" => o.still = Some(v.as_bool().ok_or_else(|| bad(C, "still is true or false"))?),
        "poster" => o.poster = Some(num(v, "poster", 0.0, 600.0, C)?),
        "scrim" => o.scrim = Some(num(v, "scrim", 0.0, 1.0, C)?),
        "shift" => o.shift = Some(num(v, "shift", -0.5, 0.5, C)?),
        "shiftY" => o.shift_y = Some(num(v, "shiftY", -0.5, 0.5, C)?),
        "show" => {
            let a = v.as_array().ok_or_else(|| bad(C, "show is a list of group names"))?;
            o.show = Some(a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect());
        }
        "inset" => o.inset = Some(v.clone()).filter(|x| x.as_object().is_some_and(|m| !m.is_empty())),
        "travel" => {
            let t = Travel {
                dur: v.get("dur").map(|x| num(x, "travel.dur", 0.1, 30.0, C)).transpose()?,
                lift: v.get("lift").map(|x| num(x, "travel.lift", 0.0, 500.0, C)).transpose()?,
            };
            o.travel = Some(t).filter(|t| t.dur.is_some() || t.lift.is_some());
        }
        other => return Err(bad(C, format!("no shot field {other}"))),
    }
    Ok(())
}

fn unset_shot_field(o: &mut ShotOverride, name: &str) -> Result<()> {
    match name {
        "rate" => o.rate = None,
        "tOff" => o.t_off = None,
        "tMax" => o.t_max = None,
        "still" => o.still = None,
        "poster" => o.poster = None,
        "scrim" => o.scrim = None,
        "shift" => o.shift = None,
        "shiftY" => o.shift_y = None,
        "show" => o.show = None,
        "inset" => o.inset = None,
        "travel" => o.travel = None,
        "cam" => o.cam = None,
        other => return Err(bad("shot.set", format!("no shot field {other}"))),
    }
    Ok(())
}

fn shot_set(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p)?;
    let set = p.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
    let unset: Vec<String> =
        p.get("unset").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    if set.is_empty() && unset.is_empty() {
        return Err(bad("shot.set", "give `set` or `unset`"));
    }
    edit_stage(s, "Shot settings", false, |_, st| {
        let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
        for (k, v) in &set {
            set_shot_field(o, k, v)?;
        }
        for k in &unset {
            unset_shot_field(o, k)?;
        }
        Ok(())
    })?;
    Ok(json!({ "key": key }))
}

// ---------------------------------------------------------------- camera

fn vec3(v: &Value, name: &str) -> Result<[f64; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| bad("camera.edit", format!("{name} is [x, y, z]")))?;
    let mut out = [0.0; 3];
    for (i, x) in a.iter().enumerate() {
        out[i] = x.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("camera.edit", format!("{name} holds numbers")))?;
    }
    Ok(out)
}

/// Keys sampled from the authored camera: at 0, at the settle time and at the poster time.
fn keys_from_authored(a: &Value, poster: f64) -> Result<CamOverride> {
    let list = a.get("samples").and_then(Value::as_array).ok_or_else(|| bad("camera.edit", "`authored` needs samples"))?;
    let mut keys: Vec<CamKey> = Vec::new();
    for sm in list {
        let t = sm.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        keys.push(CamKey { t: round3(t), pos: round_v(vec3(&sm["pos"], "pos")?), target: round_v(vec3(&sm["target"], "target")?), ease: None });
    }
    let _ = poster;
    keys.sort_by(|x, y| x.t.total_cmp(&y.t));
    keys.dedup_by(|b, a| (a.t - b.t).abs() < 0.05);
    let drift = a.get("drift").map(|d| vec3(d, "drift")).transpose()?.map(round_v);
    Ok(CamOverride { mode: "keys".into(), keys: Some(keys), drift, fov: None })
}

fn round_v(v: [f64; 3]) -> [f64; 3] {
    [round3(v[0]), round3(v[1]), round3(v[2])]
}

fn cam_of(k: &CamKey) -> Cam {
    Cam { pos: k.pos, target: k.target }
}

/// What a camera edit would do to a shot, worked out without changing anything.
struct CamPlan {
    key: String,
    cam: CamOverride,
    shift: (Option<f64>, Option<f64>),
    index: usize,
}

fn plan_camera(d: &DocState, p: &Value) -> Result<CamPlan> {
    let key = key_of(d, p)?;
    let op = p.get("op").and_then(Value::as_str).ok_or_else(|| bad("camera.edit", "`op` is required"))?.to_owned();
    let playhead = p.get("playhead").and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
    let existing = d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&key)).cloned().unwrap_or_default();
    let poster = existing.poster.unwrap_or(7.0);
    let mut cam = match existing.cam.clone() {
        Some(c) if c.mode == "keys" && c.keys.as_ref().is_some_and(|k| !k.is_empty()) => c,
        _ => match p.get("authored") {
            Some(a) => keys_from_authored(a, poster)?,
            None => return Err(bad("camera.edit", "the authored camera has to be sampled first: give `authored`")),
        },
    };
    let fov = cam.fov.unwrap_or(camera::DEFAULT_FOV);
    let interactive = matches!(op.as_str(), "orbit" | "pan" | "dolly" | "axis" | "frame");
    let mut index = 0;
    let mut shift = (existing.shift, existing.shift_y);
    {
        let list = cam.keys.get_or_insert_with(Vec::new);
        let keys_of = |list: &[CamKey]| -> Vec<Key> {
            list.iter().map(|k| Key { t: k.t, pos: k.pos, target: k.target, linear: k.ease.as_deref() == Some("linear") }).collect()
        };
        let mut ks = keys_of(list);
        // A drag starts from the camera the stage shows at the playhead, not from whichever key is
        // nearest: with no key there, one is made from what is on screen first.
        if interactive
            && p.get("index").is_none()
            && !camera::key_at(&ks, playhead).is_some_and(|i| (ks[i].t - playhead).abs() < 0.05)
            && let Some(base) = camera::eval(&ks, cam.drift.unwrap_or([0.0; 3]), playhead)
        {
            list.push(CamKey { t: round3(playhead), pos: round_v(base.pos), target: round_v(base.target), ease: None });
            list.sort_by(|a, b| a.t.total_cmp(&b.t));
            ks = keys_of(list);
        }
        index = p
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < list.len())
            .or_else(|| camera::key_at(&ks, playhead))
            .unwrap_or(index);
        let f = |name: &str| p.get(name).and_then(Value::as_f64).unwrap_or(0.0);
        let cur = list.get(index).map(cam_of);
        let new: Option<Cam> = match op.as_str() {
            "orbit" => cur.map(|c| c.orbit(f("dx"), f("dy"))),
            "pan" => cur.map(|c| c.pan(f("dx"), f("dy"), fov)),
            "dolly" => cur.map(|c| c.dolly(f("delta"))),
            "axis" => cur.map(|c| c.along(p.get("axis").and_then(Value::as_str).and_then(|a| a.chars().next()).unwrap_or('z'))),
            "frame" => {
                let spheres: Vec<([f64; 3], f64)> = p
                    .get("spheres")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|x| Some((vec3(x.get("c")?, "c").ok()?, x.get("r")?.as_f64()?))).collect())
                    .unwrap_or_default();
                cur.and_then(|c| c.frame(&spheres, fov))
            }
            "set" => {
                let pos = p.get("pos").map(|v| vec3(v, "pos")).transpose()?;
                let target = p.get("target").map(|v| vec3(v, "target")).transpose()?;
                cur.map(|c| Cam { pos: pos.unwrap_or(c.pos), target: target.unwrap_or(c.target) })
            }
            "add_key" => {
                let at = round3(playhead);
                let base = camera::eval(&ks, cam.drift.unwrap_or([0.0; 3]), at).ok_or_else(|| bad("camera.edit", "no camera to copy"))?;
                list.push(CamKey { t: at, pos: round_v(base.pos), target: round_v(base.target), ease: None });
                list.sort_by(|a, b| a.t.total_cmp(&b.t));
                index = list.iter().position(|k| (k.t - at).abs() < 1e-9).unwrap_or(0);
                None
            }
            "hold" => {
                // One key at what the camera shows at the playhead: the camera stays there for the whole shot.
                let at = camera::eval(&ks, cam.drift.unwrap_or([0.0; 3]), playhead).ok_or_else(|| bad("camera.edit", "no camera to hold"))?;
                list.clear();
                list.push(CamKey { t: 0.0, pos: round_v(at.pos), target: round_v(at.target), ease: None });
                index = 0;
                cam.drift = None;
                None
            }
            "delete_key" => {
                if list.len() <= 1 {
                    return Err(bad("camera.edit", "a camera needs at least one key; use camera.reset to go back to the authored one"));
                }
                list.remove(index);
                None
            }
            "fov" => {
                cam.fov = Some(num(p.get("fov").unwrap_or(&Value::Null), "fov", 10.0, 90.0, "camera.edit")?)
                    .filter(|f| (f - camera::DEFAULT_FOV).abs() > 1e-9);
                None
            }
            "shift" => {
                if let Some(v) = p.get("shift") {
                    shift.0 = Some(num(v, "shift", -0.5, 0.5, "camera.edit")?);
                }
                if let Some(v) = p.get("shiftY") {
                    shift.1 = Some(num(v, "shiftY", -0.5, 0.5, "camera.edit")?);
                }
                None
            }
            other => return Err(bad("camera.edit", format!("no camera op {other}"))),
        };
        if let Some(n) = new {
            if let Some(k) = list.get_mut(index) {
                k.pos = round_v(n.pos);
                k.target = round_v(n.target);
            }
        } else if matches!(op.as_str(), "orbit" | "pan" | "dolly" | "axis" | "frame" | "set") {
            return Err(bad("camera.edit", "nothing to edit: the camera has no key there or no subject to frame"));
        }
    }
    // Where the last key is moved the camera stays put, rather than carrying on with the authored push-in.
    if interactive && cam.keys.as_ref().is_some_and(|k| index + 1 == k.len()) {
        cam.drift = None;
    }
    Ok(CamPlan { key, cam, shift, index })
}

/// The camera an edit would give, for showing it while a gesture is still going: the edited key's
/// position and target and the field of view. Nothing changes.
pub fn camera_preview(s: &Session, p: &Value) -> Result<([f64; 3], [f64; 3], f64)> {
    let plan = plan_camera(s.doc()?, p)?;
    let k = plan.cam.keys.as_ref().and_then(|k| k.get(plan.index)).ok_or_else(|| bad("camera.edit", "no key"))?;
    Ok((k.pos, k.target, plan.cam.fov.unwrap_or(camera::DEFAULT_FOV)))
}

fn camera_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let CamPlan { key, cam, shift, index } = plan_camera(s.doc()?, p)?;
    let t = cam.keys.as_ref().and_then(|k| k.get(index)).map_or(0.0, |k| k.t);
    edit_stage(s, "Edit camera", false, |_, st| {
        let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
        o.cam = Some(cam);
        o.shift = shift.0;
        o.shift_y = shift.1;
        Ok(())
    })?;
    Ok(json!({ "key": key, "index": index, "t": t }))
}

/// A whole camera in one call: the keys replace whatever the shot had, authored or not, so no
/// sampling of the authored camera is needed. The camera moves smoothly from key to key and stays
/// at the last one.
fn camera_path(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p)?;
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
        let ease = match k.get("ease").and_then(Value::as_str) {
            None | Some("smooth") => None,
            Some("linear") => Some("linear".to_owned()),
            Some(other) => return Err(bad("camera.path", format!("ease is smooth or linear, not {other}"))),
        };
        keys.push(CamKey { t: round3(t), pos: round_v(vec3(&k["pos"], "pos")?), target: round_v(vec3(&k["target"], "target")?), ease });
    }
    keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    if keys.windows(2).any(|w| (w[1].t - w[0].t).abs() < 0.05) {
        return Err(bad("camera.path", "two keys are closer than 0.05 s"));
    }
    let existing = s.doc()?.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&key)).cloned().unwrap_or_default();
    let fov = match p.get("fov") {
        Some(v) => Some(num(v, "fov", 10.0, 90.0, "camera.path")?).filter(|f| (f - camera::DEFAULT_FOV).abs() > 1e-9),
        None => existing.cam.as_ref().and_then(|c| c.fov),
    };
    let shift = match p.get("shift") {
        Some(v) => Some(num(v, "shift", -0.5, 0.5, "camera.path")?),
        None => existing.shift,
    };
    let shift_y = match p.get("shiftY") {
        Some(v) => Some(num(v, "shiftY", -0.5, 0.5, "camera.path")?),
        None => existing.shift_y,
    };
    let n = keys.len();
    edit_stage(s, "Set camera", false, |_, st| {
        let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
        o.cam = Some(CamOverride { mode: "keys".into(), keys: Some(keys), drift: None, fov });
        o.shift = shift;
        o.shift_y = shift_y;
        Ok(())
    })?;
    Ok(json!({ "key": key, "keys": n }))
}

fn camera_reset(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p)?;
    edit_stage(s, "Reset to Authored", false, |_, st| {
        if let Some(o) = st.shots.as_mut().and_then(|m| m.get_mut(&key)) {
            o.cam = None;
            o.shift = None;
            o.shift_y = None;
        }
        Ok(())
    })?;
    Ok(json!({ "key": key }))
}

// ---------------------------------------------------------------- labels

fn label_set(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("id").and_then(Value::as_str).ok_or_else(|| bad("label.set", "`id` is required"))?.to_owned();
    let set = p.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
    let unset: Vec<String> =
        p.get("unset").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    let added = id.starts_with("lys-");
    edit_stage(s, "3D label", added, |_, st| {
        if added {
            let rec = st
                .add_labels
                .get_or_insert_with(Vec::new)
                .iter_mut()
                .find(|l| l["id"] == id.as_str())
                .ok_or_else(|| bad("label.set", format!("no label {id}")))?;
            for (k, v) in &set {
                if matches!(k.as_str(), "text" | "cls" | "big" | "delay" | "local" | "on" | "group") {
                    rec[k] = v.clone();
                }
            }
            for k in &unset {
                if let Some(m) = rec.as_object_mut() {
                    m.shift_remove(k);
                }
            }
            return Ok(());
        }
        let o: &mut LabelOverride = st.labels.get_or_insert_with(Default::default).entry(id.clone()).or_default();
        for (k, v) in &set {
            match k.as_str() {
                "dx" => o.dx = Some(round3(num(v, "dx", -4000.0, 4000.0, "label.set")?)),
                "dy" => o.dy = Some(round3(num(v, "dy", -4000.0, 4000.0, "label.set")?)),
                "hidden" => o.hidden = Some(v.as_bool().unwrap_or(false)),
                "delay" => o.delay = Some(num(v, "delay", 0.0, 600.0, "label.set")?),
                "cls" => o.cls = v.as_str().map(str::to_owned),
                other => return Err(bad("label.set", format!("no label field {other}"))),
            }
        }
        for k in &unset {
            match k.as_str() {
                "dx" => o.dx = None,
                "dy" => o.dy = None,
                "hidden" => o.hidden = None,
                "delay" => o.delay = None,
                "cls" => o.cls = None,
                _ => {}
            }
        }
        if *o == LabelOverride::default() {
            st.labels.as_mut().map(|m| m.shift_remove(&id));
        }
        Ok(())
    })?;
    Ok(json!({ "id": id }))
}

/// `{n}` placeholders in `original` that `value` drops.
fn dropped_placeholder(original: &str, value: &str) -> Option<String> {
    let mut rest = original;
    while let Some(a) = rest.find('{') {
        let tail = &rest[a..];
        let b = tail.find('}')?;
        let tok = &tail[..=b];
        if tok[1..tok.len() - 1].chars().all(|c| c.is_ascii_digit()) && tok.len() > 2 && !value.contains(tok) {
            return Some(tok.to_owned());
        }
        rest = &tail[b + 1..];
    }
    None
}

fn label_text(s: &mut Session, p: &Value) -> Result<Value> {
    let original = p.get("text").and_then(Value::as_str).ok_or_else(|| bad("label.text", "`text` is the label's original string"))?.to_owned();
    let value = p.get("value").and_then(Value::as_str).ok_or_else(|| bad("label.text", "`value` is required"))?.to_owned();
    if let Some(tok) = dropped_placeholder(&original, &value) {
        return Err(bad("label.text", format!("the text has to keep {tok}")));
    }
    s.edit("3D label text", |d| {
        let t = d.text_mut()?;
        if value == original {
            t.labels.shift_remove(&original);
        } else {
            t.labels.insert(original.clone(), value);
        }
        d.touch_text();
        Ok(())
    })?;
    // The page reads the table once, when the deck loads.
    s.push_request(Request::Reload);
    Ok(Value::Null)
}

fn new_label_id(st: &StageData, seed: u64) -> String {
    super::unique_id("lys-", seed, |id| st.add_labels.as_ref().is_some_and(|labels| labels.iter().any(|label| label["id"] == id)))
}

fn label_add(s: &mut Session, p: &Value) -> Result<Value> {
    let group = p.get("group").and_then(Value::as_str).ok_or_else(|| bad("label.add", "`group` is required"))?.to_owned();
    let local = vec3(p.get("local").unwrap_or(&Value::Null), "local")?;
    let key = current_key(s.doc()?)?;
    let on: Vec<String> = p
        .get("on")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec![key]);
    let text = p.get("text").and_then(Value::as_str).unwrap_or("Label").to_owned();
    let mut rec = json!({ "id": "", "text": text, "group": group, "local": round_v(local), "on": on });
    for k in ["cls", "big", "delay"] {
        if let Some(v) = p.get(k) {
            rec[k] = v.clone();
        }
    }
    let mut id = String::new();
    let seed = s.doc()?.uid ^ (s.doc()?.revision << 16);
    edit_stage(s, "New 3D label", true, |_, st| {
        id = new_label_id(st, seed);
        rec["id"] = json!(id);
        st.add_labels.get_or_insert_with(Vec::new).push(rec);
        Ok(())
    })?;
    Ok(json!({ "id": id }))
}

fn label_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = p.get("id").and_then(Value::as_str).ok_or_else(|| bad("label.delete", "`id` is required"))?.to_owned();
    if !id.starts_with("lys-") {
        return Err(bad("label.delete", "an authored label cannot be deleted; hide it in this shot instead"));
    }
    edit_stage(s, "Delete 3D label", true, |_, st| {
        if let Some(l) = st.add_labels.as_mut() {
            l.retain(|r| r["id"] != id.as_str());
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

fn drop_labels(st: &mut StageData, ids: &[String]) {
    for id in ids {
        if id.starts_with("lys-") {
            if let Some(l) = st.add_labels.as_mut() {
                l.retain(|r| r["id"] != id.as_str());
            }
        } else {
            st.labels.get_or_insert_with(Default::default).entry(id.clone()).or_default().hidden = Some(true);
        }
    }
}

/// Delete labels inside an edit that is already under way. A label made here is removed; one the
/// deck was written with stays in its file and is hidden.
pub(crate) fn remove_labels(d: &mut DocState, ids: &[String]) -> Result<()> {
    ensure_scene(d)?;
    let mut st = d.stage.take().unwrap_or_default();
    drop_labels(&mut st, ids);
    d.stage = Some(st);
    d.touch_stage();
    Ok(())
}

/// Delete on selected labels, as one undo step.
pub(crate) fn delete_labels(s: &mut Session, ids: &[String]) -> Result<()> {
    // As `label.set`: only an added label needs the page reloaded.
    let added = ids.iter().any(|id| id.starts_with("lys-"));
    edit_stage(s, "Delete 3D label", added, |_, st| {
        drop_labels(st, ids);
        Ok(())
    })?;
    s.doc_mut()?.selection.targets.clear();
    Ok(())
}

// ---------------------------------------------------------------- shots

/// The shots of one card: indices into the page's shot list.
fn groups(d: &DocState) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, sh) in d.live.shots.iter().enumerate() {
        match out.last_mut() {
            Some(g) if sh.same => g.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

fn new_shot_key(taken: &dyn Fn(&str) -> bool, seed: u64) -> String {
    super::unique_id("lys-", seed, taken)
}

/// `order` in full: the page's order when `stage.json` has none.
fn full_order(d: &DocState, st: &StageData) -> Vec<String> {
    st.order.clone().unwrap_or_else(|| d.live.shots.iter().map(|s| s.key.clone()).collect())
}

/// The engine shot a key stands on: its own `base` if it was created in Lythos, else itself.
fn root_base(st: &StageData, key: &str) -> String {
    st.shots.as_ref().and_then(|m| m.get(key)).and_then(|o| o.base.clone()).unwrap_or_else(|| key.to_owned())
}

fn insert_slide(d: &mut DocState, at: usize, slide: Slide) -> Result<()> {
    let t = d.text_mut()?;
    t.slides.insert(at.min(t.slides.len()), slide);
    d.touch_text();
    Ok(())
}

fn empty_slide(layout: &str) -> Slide {
    let mut s = Slide { layout: layout.to_owned(), ..Slide::default() };
    s.blocks.push(lythos_model::Block { title: Some(String::new()), ..Default::default() });
    s
}

/// The slide layouts `shot.new` can start a slide with: id and name.
pub const LAYOUTS: &[(&str, &str)] = &[
    ("title", "Title slide"),
    ("content", "Title and text"),
    ("columns", "Two columns"),
    ("section", "Section header"),
    ("centred", "Centred text"),
    ("title-only", "Title only"),
    ("blank", "Blank"),
];

/// What a block is in a slide's design: its kind, or which part of a title slide it is.
fn role(b: &lythos_model::Block) -> Option<&'static str> {
    if b.tag.is_some() {
        return Some("tag");
    }
    if b.title.is_some() {
        return Some("title");
    }
    if b.text.is_some() {
        return Some("text");
    }
    let html = b.html.as_deref()?.trim_start();
    ["mega", "sub", "auth"].into_iter().find(|c| html.starts_with(&format!("<div class=\"{c}\"")))
}

/// The look most of the deck's blocks of this role were given (colour, font, size and so on), so a
/// new one matches. A look only a few of them have is left off.
fn usual_style(t: &DeckText, want: &str) -> Option<IndexMap<String, String>> {
    const LOOK: [&str; 8] = ["color", "fontFamily", "fontSize", "fontWeight", "fontStyle", "letterSpacing", "lineHeight", "textAlign"];
    let like: Vec<_> = t.slides.iter().flat_map(|s| &s.blocks).filter(|b| b.box_.is_none() && role(b) == Some(want)).collect();
    let mut out = IndexMap::new();
    for key in LOOK {
        let mut count: IndexMap<&str, usize> = IndexMap::new();
        for v in like.iter().filter_map(|b| b.style.as_ref()?.get(key)) {
            *count.entry(v.as_str()).or_default() += 1;
        }
        if let Some((v, _)) = count.into_iter().find(|(_, n)| n * 2 > like.len()) {
            out.insert(key.to_owned(), v.to_owned());
        }
    }
    Some(out).filter(|o| !o.is_empty())
}

/// Where the deck's own top-left slides sit: `lt`, `lt narrow` and so on.
fn usual_top_left(t: &DeckText) -> String {
    let mut count: IndexMap<&str, usize> = IndexMap::new();
    for l in t.slides.iter().map(|s| s.layout.as_str()) {
        let mut words = l.split_whitespace();
        if words.next() == Some("lt") && words.all(|w| w != "cols") {
            *count.entry(l).or_default() += 1;
        }
    }
    count.into_iter().max_by_key(|(_, n)| *n).map_or_else(|| "lt".to_owned(), |(l, _)| l.to_owned())
}

/// An empty slide in one of [`LAYOUTS`], dressed like the slides already in the deck. `tag` is the
/// current section's, so the slide joins it.
fn laid_out(t: &DeckText, id: &str, tag: Option<String>) -> Option<Slide> {
    use lythos_model::Block;
    let dress = |mut b: Block| {
        b.style = role(&b).and_then(|r| usual_style(t, r));
        b
    };
    let title = || dress(Block { title: Some(String::new()), ..Default::default() });
    let text = |cls: Option<&str>| dress(Block { text: Some(String::new()), cls: cls.map(str::to_owned), ..Default::default() });
    // The title slide's parts carry the deck's own classes for them.
    let part = |cls: &str| dress(Block { html: Some(format!("<div class=\"{cls}\"></div>")), ..Default::default() });
    let chip = |name: String| dress(Block { tag: Some(name), ..Default::default() });
    let tag = tag.map(chip);
    let top_left = usual_top_left(t);
    let (layout, blocks): (&str, Vec<Block>) = match id {
        "title" => ("ct", vec![part("mega"), part("sub"), part("auth")]),
        "content" => (&top_left, tag.into_iter().chain([title(), text(None)]).collect()),
        "columns" => ("lt cols", tag.into_iter().chain([title(), text(Some("lys-left")), text(Some("lys-right"))]).collect()),
        // A section header starts a section of its own, so its tag is there to be filled in.
        "section" => ("ct", vec![chip(String::new()), part("mega"), part("sub")]),
        "centred" => ("ct", tag.into_iter().chain([title(), text(None)]).collect()),
        "title-only" => (&top_left, tag.into_iter().chain([title()]).collect()),
        "blank" => ("lt", Vec::new()),
        _ => return None,
    };
    Some(Slide { layout: layout.to_owned(), blocks, ..Slide::default() })
}

fn reload_at(s: &mut Session, shot: usize) -> Result<()> {
    let d = s.doc_mut()?;
    d.live.cur = shot;
    d.selection.shot = shot;
    d.selection.targets.clear();
    s.push_request(Request::Reload);
    s.push_request(Request::Goto { shot, travel: false });
    Ok(())
}

fn shot_new(s: &mut Session, p: &Value) -> Result<Value> {
    let base = p.get("base").and_then(Value::as_str).unwrap_or("$empty").to_owned();
    let d = s.doc()?;
    let groups = groups(d);
    let cur = d.live.cur;
    let gi = groups.iter().position(|g| g.contains(&cur)).ok_or_else(|| bad("shot.new", "the stage has not listed its shots yet"))?;
    let after_shot = *groups[gi].last().unwrap_or(&cur);
    let card = d.live.shots[cur].card;
    let layout = if base == "$empty" {
        "ct".to_owned()
    } else {
        let b = d.live.shots.iter().find(|x| x.key == base).ok_or_else(|| bad("shot.new", format!("no shot {base}")))?;
        d.slide(b.card).map_or_else(|| "ct".to_owned(), |sl| sl.layout.clone())
    };
    let slide = match p.get("layout").and_then(Value::as_str) {
        Some(id) => {
            let t = d.text.as_ref().ok_or_else(|| bad("shot.new", "this deck has no card text"))?;
            let tag = t
                .slides
                .get(card)
                .and_then(|sl| sl.blocks.iter().find_map(|b| b.tag.clone().filter(|t| !t.replace("&nbsp;", " ").trim().is_empty())));
            laid_out(t, id, tag).ok_or_else(|| bad("shot.new", format!("no layout {id}")))?
        }
        None => empty_slide(&layout),
    };
    let seed = d.uid ^ (d.revision << 12);
    let mut new_key = String::new();
    s.edit("New shot", |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        let mut order = full_order(dd, &st);
        let taken = |k: &str| order.iter().any(|o| o == k);
        new_key = new_shot_key(&taken, seed);
        let root = if base == "$empty" { base.clone() } else { root_base(&st, &base) };
        let at = (after_shot + 1).min(order.len());
        order.insert(at, new_key.clone());
        st.order = Some(order);
        st.shots
            .get_or_insert_with(Default::default)
            .insert(new_key.clone(), ShotOverride { base: Some(root), same: Some(false), ..Default::default() });
        dd.stage = Some(st);
        dd.touch_stage();
        insert_slide(dd, card + 1, slide)?;
        Ok(())
    })?;
    // The new slide is listed and current at once; the page lists them again when it is back.
    let d = s.doc_mut()?;
    for sh in d.live.shots.iter_mut().filter(|sh| sh.card > card) {
        sh.card += 1;
    }
    let shot = (after_shot + 1).min(d.live.shots.len());
    d.live.shots.insert(shot, ShotInfo { key: new_key.clone(), card: card + 1, poster: 7.0, ..Default::default() });
    reload_at(s, shot)?;
    Ok(json!({ "key": new_key }))
}

fn shot_continue(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?;
    let cur = d.live.cur;
    let key = current_key(d)?;
    let seed = d.uid ^ (d.revision << 12);
    let mut new_key = String::new();
    s.edit("Continue card", |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        let mut order = full_order(dd, &st);
        let taken = |k: &str| order.iter().any(|o| o == k);
        new_key = new_shot_key(&taken, seed);
        let root = root_base(&st, &key);
        order.insert((cur + 1).min(order.len()), new_key.clone());
        st.order = Some(order);
        st.shots
            .get_or_insert_with(Default::default)
            .insert(new_key.clone(), ShotOverride { base: Some(root), same: Some(true), ..Default::default() });
        dd.stage = Some(st);
        dd.touch_stage();
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "key": new_key }))
}

fn group_of(d: &DocState, p: &Value, cmd: &str) -> Result<(usize, Vec<usize>)> {
    let key = key_of(d, p)?;
    let shot = d.live.shots.iter().position(|x| x.key == key).ok_or_else(|| bad(cmd, format!("no shot {key}")))?;
    let gs = groups(d);
    let gi = gs.iter().position(|g| g.contains(&shot)).ok_or_else(|| bad(cmd, "no such card"))?;
    Ok((gi, gs[gi].clone()))
}

/// The cards named by `keys` (or `key`, or the current shot), as positions in [`groups`].
fn picked(d: &DocState, p: &Value, cmd: &str) -> Result<Vec<usize>> {
    let Some(keys) = p.get("keys").and_then(Value::as_array) else { return Ok(vec![group_of(d, p, cmd)?.0]) };
    let mut out = Vec::new();
    for k in keys {
        out.push(group_of(d, &json!({ "key": k }), cmd)?.0);
    }
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        return Err(bad(cmd, "`keys` names no slide"));
    }
    Ok(out)
}

/// The listed shots' keys for the cards at `picks`, in playback order.
fn keys_of(d: &DocState, picks: &[usize]) -> Vec<String> {
    let gs = groups(d);
    picks.iter().filter_map(|&g| gs.get(g)).flatten().map(|&i| d.live.shots[i].key.clone()).collect()
}

fn collect_slides(s: &mut Session, p: &Value, cmd: &str) -> Result<SlideClip> {
    let d = s.doc_mut()?;
    d.sync_models()?;
    let picks = picked(d, p, cmd)?;
    let gs = groups(d);
    let st = d.stage.clone().unwrap_or_default();
    let mut clip = SlideClip { deck: d.uid, ..Default::default() };
    for g in picks {
        let card = d.live.shots[gs[g][0]].card;
        let slide = d.slide(card).cloned().ok_or_else(|| bad(cmd, "no such card"))?;
        for img in slide.blocks.iter().filter_map(|b| b.img.as_ref()) {
            if let Some(e) = d.archive.get(img)
                && !clip.media.iter().any(|(p, _)| p == img)
            {
                clip.media.push((img.clone(), e.bytes.to_vec()));
            }
        }
        let shots = gs[g]
            .iter()
            .map(|&i| {
                let sh = &d.live.shots[i];
                let mut o = st.shots.as_ref().and_then(|m| m.get(&sh.key)).cloned().unwrap_or_default();
                o.base = Some(root_base(&st, &sh.key));
                o.same = Some(sh.same);
                o
            })
            .collect();
        clip.cards.push(ClippedCard { slide, shots });
    }
    Ok(clip)
}

/// Put the clipped slides after the card at position `after`; the first of them becomes current.
fn insert_clip(s: &mut Session, clip: &SlideClip, after: usize, label: &str, cmd: &str) -> Result<Vec<String>> {
    let d = s.doc()?;
    let gs = groups(d);
    let last = *gs.get(after).and_then(|g| g.last()).ok_or_else(|| bad(cmd, "the stage has not listed its shots yet"))?;
    let after_key = d.live.shots[last].key.clone();
    let card = d.live.shots[last].card;
    // Another deck's scenes are not here: its slides arrive over an empty one.
    let here = clip.deck == d.uid;
    let st = d.stage.clone().unwrap_or_default();
    let known: Vec<String> = d.live.shots.iter().map(|x| root_base(&st, &x.key)).collect();
    let seed = d.uid ^ (d.revision << 12);
    let mut made: Vec<(String, bool, usize)> = Vec::new();
    s.edit(label, |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        let mut order = full_order(dd, &st);
        let mut at = order.iter().position(|k| *k == after_key).map_or(order.len(), |i| i + 1);
        for (c, clipped) in clip.cards.iter().enumerate() {
            for (n, shot) in clipped.shots.iter().enumerate() {
                let taken = |x: &str| order.iter().any(|o| o == x) || st.shots.as_ref().is_some_and(|m| m.contains_key(x));
                let key = new_shot_key(&taken, seed.wrapping_add(made.len() as u64));
                let mut o = shot.clone();
                if !here && o.base.as_ref().is_none_or(|b| !known.contains(b)) {
                    o.base = Some("$empty".into());
                }
                let same = n > 0 && o.same.unwrap_or(true);
                o.same = Some(same);
                st.shots.get_or_insert_with(Default::default).insert(key.clone(), o);
                order.insert(at, key.clone());
                at += 1;
                made.push((key, same, card + 1 + c));
            }
        }
        st.order = Some(order);
        dd.stage = Some(st);
        dd.touch_stage();
        for (c, clipped) in clip.cards.iter().enumerate() {
            let mut slide = clipped.slide.clone();
            let seed = dd.uid ^ (dd.revision << 20) ^ (c as u64) << 8;
            for (n, b) in slide.blocks.iter_mut().enumerate() {
                let had_id = b.id.is_some();
                let mut fresh = adopt(dd, b.clone(), &clip.media, seed.wrapping_add(n as u64))?;
                if !had_id {
                    fresh.id = None;
                }
                *b = fresh;
            }
            insert_slide(dd, card + 1 + c, slide)?;
        }
        Ok(())
    })?;
    // The new slides are listed at once; the page lists them again when it is back.
    let d = s.doc_mut()?;
    for sh in d.live.shots.iter_mut().filter(|sh| sh.card > card) {
        sh.card += clip.cards.len();
    }
    let first = (last + 1).min(d.live.shots.len());
    for (n, (key, same, card)) in made.iter().enumerate() {
        d.live.shots.insert(first + n, ShotInfo { key: key.clone(), card: *card, same: *same, poster: 7.0, ..Default::default() });
    }
    d.live.cur = first;
    d.selection.shot = first;
    d.selection.targets.clear();
    s.push_request(Request::Reload);
    s.push_request(Request::Goto { shot: first, travel: false });
    Ok(made.into_iter().map(|m| m.0).collect())
}

fn shot_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.copy")?;
    let text = clip.to_text();
    s.slide_clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

fn shot_cut(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.cut")?;
    let text = clip.to_text();
    // Deleting can be refused (a deck keeps one card): the clipboard changes only if it is not.
    shot_delete(s, p)?;
    s.slide_clipboard = Some(clip);
    Ok(json!({ "text": text }))
}

fn shot_paste(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = match p.get("text").and_then(Value::as_str) {
        Some(t) => SlideClip::from_text(t).ok_or_else(|| bad("shot.paste", "the text is not slides copied from Lythos"))?,
        None => s.slide_clipboard.clone().ok_or_else(|| bad("shot.paste", "nothing to paste"))?,
    };
    if clip.cards.is_empty() {
        return Err(bad("shot.paste", "nothing to paste"));
    }
    let d = s.doc()?;
    let after = match p.get("after").and_then(Value::as_str) {
        Some(k) => group_of(d, &json!({ "key": k }), "shot.paste")?.0,
        None => group_of(d, &Value::Null, "shot.paste")?.0,
    };
    let keys = insert_clip(s, &clip, after, "Paste slides", "shot.paste")?;
    Ok(json!({ "keys": keys }))
}

fn shot_duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let clip = collect_slides(s, p, "shot.duplicate")?;
    let after = picked(s.doc()?, p, "shot.duplicate")?.last().copied().unwrap_or(0);
    let keys = insert_clip(s, &clip, after, "Duplicate shot", "shot.duplicate")?;
    Ok(json!({ "keys": keys }))
}

fn remove_object(s: &mut Session, p: &Value) -> Result<Value> {
    let name = super::str_of(p, "name", "scene.remove_object")?.to_owned();
    if !s.doc()?.live.groups.contains(&name) {
        return Err(bad("scene.remove_object", format!("the scene has no object named {name}")));
    }
    edit_stage(s, "Remove 3D object", false, |_, st| {
        let r = st.removed.get_or_insert_with(Default::default);
        if !r.contains(&name) {
            r.push(name.clone());
        }
        Ok(())
    })?;
    Ok(json!({ "removed": name }))
}

fn restore_object(s: &mut Session, p: &Value) -> Result<Value> {
    let name = super::str_of(p, "name", "scene.restore_object")?.to_owned();
    edit_stage(s, "Restore 3D object", false, |_, st| {
        if let Some(r) = st.removed.as_mut() {
            r.retain(|x| x != &name);
            if r.is_empty() {
                st.removed = None;
            }
        }
        Ok(())
    })?;
    Ok(json!({ "restored": name }))
}

fn shot_hide(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let keys = keys_of(d, &picked(d, p, "shot.hide")?);
    let now_hidden = d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&keys[0])).and_then(|o| o.hidden).unwrap_or(false);
    let hide = p.get("hidden").and_then(Value::as_bool).unwrap_or(!now_hidden);
    edit_stage(s, if hide { "Hide shot" } else { "Show shot" }, false, |_, st| {
        let m = st.shots.get_or_insert_with(Default::default);
        for k in &keys {
            let o = m.entry(k.clone()).or_default();
            o.hidden = if hide { Some(true) } else { None };
        }
        Ok(())
    })?;
    Ok(json!({ "hidden": hide, "shots": keys }))
}

/// The slide takes over the previous slide's text: its shot continues that card, and its own card
/// text is dropped. Undo brings it back.
fn shot_join(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let (gi, group) = group_of(d, p, "shot.join")?;
    if gi == 0 {
        return Err(bad("shot.join", "the first slide has nothing before it to join"));
    }
    let card = d.live.shots[group[0]].card;
    let first = d.live.shots[group[0]].key.clone();
    s.edit("Join slide", |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        st.shots.get_or_insert_with(Default::default).entry(first.clone()).or_default().same = Some(true);
        dd.stage = Some(st);
        dd.touch_stage();
        let t = dd.text_mut()?;
        if card < t.slides.len() {
            t.slides.remove(card);
        }
        dd.touch_text();
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "joined": first }))
}

fn shot_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let picks = picked(d, p, "shot.delete")?;
    let gs = groups(d);
    if picks.len() >= gs.len() {
        return Err(bad("shot.delete", "a deck keeps at least one card"));
    }
    let mut cards: Vec<usize> = picks.iter().map(|&g| d.live.shots[gs[g][0]].card).collect();
    cards.sort_unstable();
    cards.dedup();
    let keys = keys_of(d, &picks);
    s.edit("Delete shot", |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        let mut order = full_order(dd, &st);
        order.retain(|k| !keys.contains(k));
        st.order = Some(order);
        if let Some(m) = st.shots.as_mut() {
            for k in &keys {
                if m.get(k).is_some_and(|o| o.base.is_some()) {
                    m.shift_remove(k);
                }
            }
        }
        dd.stage = Some(st);
        dd.touch_stage();
        let t = dd.text_mut()?;
        for &card in cards.iter().rev() {
            if card < t.slides.len() {
                t.slides.remove(card);
            }
        }
        dd.touch_text();
        Ok(())
    })?;
    // What is listed follows at once, so that a paste straight after counts cards rightly.
    let d = s.doc_mut()?;
    let cur = d.live.shots.iter().take(d.live.cur).filter(|x| !keys.contains(&x.key)).count();
    d.live.shots.retain(|x| !keys.contains(&x.key));
    for sh in &mut d.live.shots {
        sh.card -= cards.iter().filter(|&&c| c < sh.card).count();
    }
    let shot = cur.min(d.live.shots.len().saturating_sub(1));
    reload_at(s, shot)?;
    Ok(json!({ "deleted": keys }))
}

fn shot_move(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let picks = picked(d, p, "shot.move")?;
    let gs = groups(d);
    let staying: Vec<usize> = (0..gs.len()).filter(|g| !picks.contains(g)).collect();
    let to = p
        .get("to")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n <= staying.len())
        .ok_or_else(|| bad("shot.move", "`to` is a card position that exists"))?;
    if staying.iter().take(to).chain(&picks).chain(staying.iter().skip(to)).copied().eq(0..gs.len()) {
        return Ok(Value::Null);
    }
    let card_of = |g: usize| d.live.shots[gs[g][0]].card;
    let cards: Vec<usize> = picks.iter().map(|&g| card_of(g)).collect();
    let all: Vec<String> = d.live.shots.iter().map(|x| x.key.clone()).collect();
    let moved = keys_of(d, &picks);
    // They go before the first shot of the card now at `to` among those staying, else at the end.
    let before = staying.get(to).map(|&g| (all[gs[g][0]].clone(), card_of(g)));
    let end = staying.last().and_then(|&g| gs[g].last()).map(|&i| all[i].clone());
    s.edit("Move shot", |dd| {
        ensure_scene(dd)?;
        let mut st = dd.stage.take().unwrap_or_default();
        let mut order: Vec<String> = full_order(dd, &st).into_iter().filter(|k| !moved.contains(k)).collect();
        let pos = match &before {
            Some((key, _)) => order.iter().position(|k| k == key).unwrap_or(0),
            None => end.as_ref().and_then(|e| order.iter().position(|k| k == e)).map_or(order.len(), |i| i + 1),
        };
        for (n, k) in moved.iter().enumerate() {
            order.insert(pos + n, k.clone());
        }
        st.order = Some(order);
        dd.stage = Some(st);
        dd.touch_stage();
        let t = dd.text_mut()?;
        let mut taken = Vec::new();
        for &card in cards.iter().rev() {
            if card < t.slides.len() {
                taken.insert(0, t.slides.remove(card));
            }
        }
        let at = before.as_ref().map_or(t.slides.len(), |(_, c)| c - cards.iter().filter(|&&x| x < *c).count()).min(t.slides.len());
        t.slides.splice(at..at, taken);
        dd.touch_text();
        Ok(())
    })?;
    // The listed shots follow at once, so anything run or drawn before the page is back agrees
    // with the deck; the moved slide stays the current one.
    let d = s.doc_mut()?;
    let order = d.stage.as_ref().and_then(|st| st.order.clone()).unwrap_or_default();
    let mut cards: Vec<usize> = d.live.shots.iter().map(|x| x.card).collect();
    cards.dedup();
    d.live.shots.sort_by_key(|x| order.iter().position(|k| *k == x.key).unwrap_or(usize::MAX));
    let mut n = 0;
    for i in 0..d.live.shots.len() {
        if i > 0 && !d.live.shots[i].same {
            n += 1;
        }
        d.live.shots[i].card = cards.get(n).copied().unwrap_or(n);
    }
    let shot = d.live.shots.iter().position(|x| moved.first() == Some(&x.key)).unwrap_or(0);
    reload_at(s, shot)?;
    Ok(json!({ "moved": moved }))
}

// ---------------------------------------------------------------- camera

fn design_camera(s: &mut Session, p: &Value) -> Result<Value> {
    let cut = match p.get("move").and_then(Value::as_str) {
        Some("cut") => true,
        Some("fly") => false,
        _ => return Err(bad("design.camera", "`move` is \"fly\" or \"cut\"")),
    };
    if s.doc()?.stage.as_ref().is_some_and(|st| st.camera.as_deref() == Some("cut")) == cut {
        return Ok(Value::Null);
    }
    // The page learns of it from the runtime, so a deck carrying an older one is brought up to date.
    s.edit("Camera movement", |d| {
        ensure_scene(d)?;
        d.refresh_runtime()?;
        let mut st = d.stage.take().unwrap_or_default();
        st.camera = cut.then(|| "cut".to_owned());
        d.stage = Some(st);
        d.touch_stage();
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(Value::Null)
}

// ---------------------------------------------------------------- palette

fn design_var(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| n.starts_with("--") && n.len() > 2)
        .ok_or_else(|| bad("design.var", "`name` is a CSS variable such as --red"))?
        .to_owned();
    let value = p.get("value").and_then(Value::as_str).map(str::to_owned);
    edit_stage(s, "Card palette", false, |_, st| {
        let vars = st.vars.get_or_insert_with(Default::default);
        match &value {
            Some(v) => {
                vars.insert(name.clone(), v.clone());
            }
            None => {
                vars.shift_remove(&name);
            }
        }
        Ok(())
    })?;
    Ok(Value::Null)
}

/// Overrides in `stage.json` that name a shot or label the running deck does not have.
pub fn problems(d: &DocState) -> (Vec<String>, Vec<String>) {
    let Some(st) = d.stage.as_ref() else { return (vec![], vec![]) };
    if d.live.shots.is_empty() {
        return (vec![], vec![]);
    }
    let shots = st.shots.as_ref().map(|m| m.keys().filter(|k| !d.live.shots.iter().any(|s| &s.key == *k)).cloned().collect()).unwrap_or_default();
    let labels = st.labels.as_ref().map(|m| m.keys().filter(|k| !d.live.labels.iter().any(|l| &l.id == *k)).cloned().collect()).unwrap_or_default();
    (shots, labels)
}

fn prune(s: &mut Session, p: &Value) -> Result<Value> {
    let list = |k: &str| -> Vec<String> {
        p.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default()
    };
    let (shots, labels) = (list("shots"), list("labels"));
    if shots.is_empty() && labels.is_empty() {
        return Err(bad("stage.prune", "name `shots` or `labels` to remove"));
    }
    edit_stage(s, "Remove unused overrides", false, |_, st| {
        if let Some(m) = st.shots.as_mut() {
            for k in &shots {
                m.shift_remove(k);
            }
        }
        if let Some(m) = st.labels.as_mut() {
            for k in &labels {
                m.shift_remove(k);
            }
        }
        Ok(())
    })?;
    Ok(json!({ "removed": shots.len() + labels.len() }))
}
