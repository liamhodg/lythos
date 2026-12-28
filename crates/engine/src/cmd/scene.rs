mod camera;
mod camera_edit;
mod labels;
mod shots;

pub use camera::DesignCamera;
pub use camera_edit::{Authored, CameraEdit, CameraOp, Sample};
pub(crate) use labels::{delete_labels, remove_labels};
pub use shots::LAYOUTS;

use camera::{CamPlan, plan_camera};
use lythos_model::{Level, Patched, ShotOverride, StageData, Travel, patch_engine};
use serde_json::{Value, json};

use super::typed::TypedCommand;
use super::{CommandSpec, Requires, bad, cmd, optional, required, schema, typed};
use crate::{DocState, EngineError, Request, Result, Session, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    let shot = |id, label, schema, run| cmd(id, label, &["Scene", "Shots"], schema, run).requires(Requires::Shots);
    vec![
        typed::<SceneSpeed>("Deck Speed", &["Scene", "Timing"]),
        cmd("shot.set", "Shot Timing and Look", &["Scene", "Timing"], shot_set_schema, shot_set),
        typed::<CameraEdit>("Edit Camera", &["Scene", "Camera"]),
        cmd(
            "camera.path",
            "Set Camera Path",
            &["Scene", "Camera"],
            camera::camera_path_schema,
            camera::camera_path,
        ),
        cmd(
            "camera.reset",
            "Reset to Authored",
            &["Scene", "Camera"],
            camera::camera_reset_schema,
            camera::camera_reset,
        ),
        cmd("label.set", "3D Label", &["Scene", "Labels"], labels::label_set_schema, labels::label_set),
        cmd("label.text", "3D Label Text", &["Scene", "Labels"], labels::label_text_schema, labels::label_text),
        cmd("label.add", "New 3D Label", &["Scene", "Labels"], labels::label_add_schema, labels::label_add)
            .requires(Requires::Shots),
        cmd(
            "label.delete",
            "Delete 3D Label",
            &["Scene", "Labels"],
            labels::label_delete_schema,
            labels::label_delete,
        ),
        shot("shot.new", "New Shot", shots::shot_new_schema, shots::shot_new).shortcut("Cmd+Shift+N"),
        shot("shot.continue", "Continue Card", schema::empty, shots::shot_continue),
        shot("shot.duplicate", "Duplicate Shot", shots::shot_keys_schema, shots::shot_duplicate),
        shot("shot.copy", "Copy Slides", shots::shot_keys_schema, shots::shot_copy).noundo(),
        shot("shot.cut", "Cut Slides", shots::shot_keys_schema, shots::shot_cut),
        shot("shot.paste", "Paste Slides", shots::shot_paste_schema, shots::shot_paste),
        cmd("scene.remove_object", "Remove 3D Object", &["Scene"], shots::object_schema, shots::remove_object)
            .requires(Requires::Shots),
        cmd("scene.restore_object", "Restore 3D Object", &["Scene"], shots::object_schema, shots::restore_object),
        shot("shot.hide", "Hide Shot", shots::shot_hide_schema, shots::shot_hide).shortcut("Cmd+Shift+H"),
        shot("shot.join", "Join Previous Slide", shots::shot_key_schema, shots::shot_join),
        shot("shot.delete", "Delete Shot", shots::shot_keys_schema, shots::shot_delete),
        shot("shot.move", "Move Shot", shots::shot_move_schema, shots::shot_move),
        typed::<StagePrune>("Remove Unused Overrides", &["File", "Info"]),
        typed::<DesignCamera>("Camera Movement", &["Design"]),
        typed::<DesignVar>("Card Palette", &["Design"]),
    ]
}

fn current_key(d: &DocState) -> Result<String> {
    d.live
        .current()
        .map(|s| s.key.clone())
        .ok_or_else(|| EngineError::Other("the stage has not listed its shots yet".into()))
}

fn key_of(d: &DocState, p: &Value, cmd: &str) -> Result<String> {
    match optional(p, "key", cmd)? {
        Some(k) => Ok(k),
        None => current_key(d),
    }
}

/// Preserve the first known scene. A script can supply the original order
/// only at playback, so give those decks an explicit blank title shot.
pub(super) fn template_title(doc: &mut DocState) -> Result<()> {
    ensure_scene(doc)?;
    let stage = doc.stage_mut()?;
    let shots = stage.shots.get_or_insert_default();
    let first = match stage.order.take().and_then(|order| order.into_iter().next()) {
        Some(key) => key,
        None => {
            let key = super::unique_id("lys-", 0, |key| shots.contains_key(key));
            shots.insert(key.clone(), ShotOverride { base: Some("$empty".into()), ..Default::default() });
            key
        }
    };
    let title = shots.entry(first.clone()).or_default();
    title.hidden = None;
    title.same = Some(false);
    stage.order = Some(vec![first]);
    Ok(())
}

pub(crate) fn ensure_scene(doc: &mut DocState) -> Result<bool> {
    doc.check_stage()?;
    if doc.level < Level::Scene {
        return Err(EngineError::Other(
            "This deck's engine does not expose its shots, so the Scene tab is off.".into(),
        ));
    }
    let mut changed = doc.ensure_runtime()?;
    let now = now_secs();
    for path in ["app.js", "src/main.js"] {
        let Some(source) = doc.member_str(path) else { continue };
        if let Patched::Applied(patched) = patch_engine(source) {
            doc.archive.set(path, patched.into_bytes(), now)?;
            changed = true;
        }
    }
    Ok(changed)
}

/// One undoable change to `stage.json`. A structural change (shots added, removed or reordered,
/// labels created) reloads the page; any other is sent to it as `stage.set`.
fn edit_stage(
    session: &mut Session,
    label: &str,
    structural: bool,
    apply: impl FnOnce(&mut StageData) -> Result<()>,
) -> Result<()> {
    let installed = session.edit(label, |doc| {
        let installed = ensure_scene(doc)?;
        apply(doc.stage_mut()?)?;
        Ok(installed)
    })?;
    let request = if structural || installed { Request::Reload } else { Request::Stage };
    session.push_request(request);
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

#[derive(Clone, Copy, Debug)]
pub struct SceneSpeed {
    value: Option<f64>,
}

impl SceneSpeed {
    pub fn new(value: Option<f64>) -> Result<Self> {
        let value = match value {
            None => None,
            Some(n) if n.is_finite() && (0.25..=3.0).contains(&n) => {
                Some(round3(n)).filter(|v| (v - 1.0).abs() > 1e-9)
            }
            Some(_) => return Err(bad("scene.speed", "speed is between 0.25 and 3")),
        };
        Ok(Self { value })
    }
}

impl TypedCommand for SceneSpeed {
    const ID: &'static str = "scene.speed";

    fn decode(p: &Value) -> Result<Self> {
        Self::new(required(p, "value", Self::ID)?)
    }

    fn schema() -> Value {
        schema::obj(
            json!({ "value": { "oneOf": [schema::range(0.25..=3.0), { "type": "null" }] } }),
            &["value"],
            json!([{ "value": 1.0 }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        edit_stage(s, "Deck speed", false, |st| {
            st.speed = self.value;
            Ok(())
        })?;
        Ok(Value::Null)
    }
}

fn shot_set_schema() -> Value {
    let s = schema::obj(
        json!({
            "key": schema::str_(),
            "set": { "type": "object" },
            "unset": { "type": "array", "items": schema::str_() },
            "strict": { "type": "boolean", "default": false }
        }),
        &[],
        json!([{ "set": { "still": true } }]),
    );
    schema::with_all_of(s, json!([schema::non_empty_patch()]))
}

fn shot_field(o: &mut ShotOverride, name: &str, value: Option<&Value>) -> Result<()> {
    const CMD: &str = "shot.set";
    let number = |lo, hi| value.map(|v| num(v, name, lo, hi, CMD)).transpose();
    match name {
        "rate" => o.rate = number(0.1, 10.0)?,
        "tOff" => o.t_off = number(0.0, 600.0)?,
        "tMax" if value == Some(&Value::Null) => o.t_max = Some(None),
        "tMax" => o.t_max = number(0.0, 600.0)?.map(Some),
        "still" => o.still = super::decode(value, name, CMD)?,
        "poster" => o.poster = number(0.0, 600.0)?,
        "scrim" => o.scrim = number(0.0, 1.0)?,
        "shift" => o.shift = number(-0.5, 0.5)?,
        "shiftY" => o.shift_y = number(-0.5, 0.5)?,
        "show" => o.show = super::decode(value, name, CMD)?,
        "cam" if value.is_none() => o.cam = None,
        "inset" => {
            o.inset = match value {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => (!map.is_empty()).then(|| Value::Object(map.clone())),
                _ => return Err(bad(CMD, "inset is an object or null")),
            }
        }
        "travel" => {
            o.travel = match value {
                None | Some(Value::Null) => None,
                Some(Value::Object(map)) => {
                    let dur = map.get("dur").map(|v| num(v, "travel.dur", 0.1, 30.0, CMD)).transpose()?;
                    let lift = map.get("lift").map(|v| num(v, "travel.lift", 0.0, 500.0, CMD)).transpose()?;
                    let extra = o.travel.take().map(|t| t.extra).unwrap_or_default();
                    (dur.is_some() || lift.is_some()).then_some(Travel { extra, dur, lift })
                }
                _ => return Err(bad(CMD, "travel is an object or null")),
            }
        }
        _ => return Err(bad(CMD, format!("no shot field {name}"))),
    }
    Ok(())
}

fn shot_set(s: &mut Session, p: &Value) -> Result<Value> {
    let key = key_of(s.doc()?, p, "shot.set")?;
    let patch = super::SetUnset::decode(p, "shot.set")?;
    if patch.is_empty() {
        return Err(bad("shot.set", "give `set` or `unset`"));
    }
    edit_stage(s, "Shot settings", false, |st| {
        let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
        for (k, v) in patch.fields() {
            shot_field(o, k, v)?;
        }
        Ok(())
    })?;
    Ok(json!({ "key": key }))
}

#[derive(Clone, Debug)]
pub struct DesignVar {
    name: String,
    value: Option<String>,
}

impl DesignVar {
    pub fn new(name: &str, value: Option<String>) -> Result<Self> {
        if !name.starts_with("--") || name.len() <= 2 {
            return Err(bad("design.var", "`name` is a CSS variable such as --red"));
        }
        Ok(Self { name: name.to_owned(), value })
    }
}

impl TypedCommand for DesignVar {
    const ID: &'static str = "design.var";

    fn decode(p: &Value) -> Result<Self> {
        Self::new(required(p, "name", Self::ID)?, required(p, "value", Self::ID)?)
    }

    fn schema() -> Value {
        schema::obj(
            json!({ "name": { "type": "string", "minLength": 3, "pattern": "^--.+" }, "value": { "type": ["string", "null"] } }),
            &["name", "value"],
            json!([{ "name": "--accent", "value": "#b3301a" }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        edit_stage(s, "Card palette", false, |st| {
            let vars = st.vars.get_or_insert_with(Default::default);
            match &self.value {
                Some(v) => {
                    vars.insert(self.name.clone(), v.clone());
                }
                None => {
                    vars.shift_remove(&self.name);
                }
            }
            Ok(())
        })?;
        Ok(Value::Null)
    }
}

pub fn problems(doc: &DocState) -> (Vec<String>, Vec<String>) {
    let Some(stage) = doc.stage.as_ref() else {
        return (vec![], vec![]);
    };
    if doc.live.shots.is_empty() {
        return (vec![], vec![]);
    }
    let missing_shots = stage
        .shots
        .as_ref()
        .map(|shots| {
            shots.keys().filter(|key| !doc.live.shots.iter().any(|live| &live.key == *key)).cloned().collect()
        })
        .unwrap_or_default();
    let missing_labels = stage
        .labels
        .as_ref()
        .map(|labels| {
            labels.keys().filter(|key| !doc.live.labels.iter().any(|live| &live.id == *key)).cloned().collect()
        })
        .unwrap_or_default();
    (missing_shots, missing_labels)
}

#[derive(Clone, Debug)]
pub struct StagePrune {
    shots: Vec<String>,
    labels: Vec<String>,
}

impl StagePrune {
    pub fn new(shots: Vec<String>, labels: Vec<String>) -> Result<Self> {
        if shots.is_empty() && labels.is_empty() {
            return Err(bad("stage.prune", "name `shots` or `labels` to remove"));
        }
        Ok(Self { shots, labels })
    }
}

impl TypedCommand for StagePrune {
    const ID: &'static str = "stage.prune";

    fn decode(p: &Value) -> Result<Self> {
        Self::new(
            optional(p, "shots", Self::ID)?.unwrap_or_default(),
            optional(p, "labels", Self::ID)?.unwrap_or_default(),
        )
    }

    fn schema() -> Value {
        let arr = json!({ "type": "array", "items": schema::str_() });
        let s = schema::obj(
            json!({ "shots": arr, "labels": arr }),
            &[],
            json!([{ "shots": ["removed-shot"] }, { "labels": ["removed-label"] }]),
        );
        schema::with_any_of(
            s,
            json!([
                { "required": ["shots"], "properties": { "shots": { "minItems": 1 } } },
                { "required": ["labels"], "properties": { "labels": { "minItems": 1 } } }
            ]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        edit_stage(s, "Remove unused overrides", false, |st| {
            if let Some(m) = st.shots.as_mut() {
                for k in &self.shots {
                    m.shift_remove(k);
                }
            }
            if let Some(m) = st.labels.as_mut() {
                for k in &self.labels {
                    m.shift_remove(k);
                }
            }
            Ok(())
        })?;
        Ok(json!({ "removed": self.shots.len() + self.labels.len() }))
    }
}
