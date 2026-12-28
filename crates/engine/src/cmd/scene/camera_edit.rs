use super::{CamPlan, plan_camera};
use crate::{Result, Session, camera::Sphere, cmd::bad};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sample {
    #[serde(default)]
    pub t: f64,
    pub pos: [f64; 3],
    pub target: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Authored {
    pub samples: Vec<Sample>,
    #[serde(default)]
    pub drift: Option<[f64; 3]>,
    #[serde(default)]
    pub settle: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CameraOp {
    Orbit {
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    Pan {
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    Dolly {
        #[serde(default)]
        delta: f64,
    },
    Axis {
        axis: Option<char>,
    },
    Frame {
        spheres: Vec<Sphere>,
    },
    Set {
        pos: Option<[f64; 3]>,
        target: Option<[f64; 3]>,
    },
    AddKey,
    Hold,
    DeleteKey,
    Fov {
        fov: f64,
    },
    Shift {
        shift: Option<f64>,
        #[serde(rename = "shiftY")]
        shift_y: Option<f64>,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub struct CameraEdit {
    pub key: Option<String>,
    #[serde(default)]
    pub playhead: f64,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub authored: Option<Authored>,
    #[serde(flatten)]
    pub op: CameraOp,
}

impl CameraEdit {
    pub fn decode(p: &Value) -> Result<Self> {
        <Self as super::TypedCommand>::decode(p)
    }

    pub fn preview(&self, s: &Session) -> Result<([f64; 3], [f64; 3], f64)> {
        let plan = plan_camera(s.doc()?, self)?;
        let k =
            plan.cam.keys.as_ref().and_then(|k| k.get(plan.index)).ok_or_else(|| bad("camera.edit", "no key"))?;
        Ok((k.pos, k.target, plan.cam.fov.unwrap_or(crate::camera::DEFAULT_FOV)))
    }
}

impl super::TypedCommand for CameraEdit {
    const ID: &'static str = "camera.edit";
    fn decode(p: &Value) -> Result<Self> {
        crate::cmd::optional::<usize>(p, "index", "camera.edit")?;
        Self::deserialize(p).map_err(|e| bad("camera.edit", e.to_string()))
    }

    fn schema() -> Value {
        use crate::cmd::schema;
        let shift = json!({ "type": ["number", "null"], "minimum": -0.5, "maximum": 0.5 });
        let opt_vec = json!({ "anyOf": [schema::vec3(), { "type": "null" }] });
        let sphere = schema::obj(
            json!({ "c": schema::vec3(), "r": { "type": "number", "minimum": 0 } }),
            &["c", "r"],
            Value::Null,
        );
        let sample = schema::obj(
            json!({ "t": schema::num(), "pos": schema::vec3(), "target": schema::vec3() }),
            &["pos", "target"],
            Value::Null,
        );
        let authored = schema::obj(
            json!({ "drift": schema::vec3(), "settle": schema::num(), "samples": { "type": "array", "minItems": 1, "items": sample } }),
            &["samples"],
            Value::Null,
        );
        let ops =
            ["orbit", "pan", "dolly", "axis", "frame", "set", "add_key", "delete_key", "hold", "fov", "shift"];
        let s = schema::obj(
            json!({
                "op": { "enum": ops }, "key": { "type": ["string", "null"] }, "playhead": schema::num(),
                "index": schema::index(), "dx": schema::num(), "dy": schema::num(), "delta": schema::num(),
                "axis": { "enum": ["x", "y", "z", null] }, "fov": schema::range(10.0..=90.0),
                "shift": shift, "shiftY": shift, "pos": opt_vec, "target": opt_vec,
                "spheres": { "type": "array", "minItems": 1, "items": sphere }, "authored": authored
            }),
            &["op"],
            json!([{ "op": "orbit", "key": "intro", "dx": 20.0, "dy": 0.0 }, { "op": "fov", "fov": 20.0 }]),
        );
        schema::with_all_of(
            s,
            json!([
                { "if": { "properties": { "op": { "const": "fov" } } }, "then": { "required": ["fov"] } },
                { "if": { "properties": { "op": { "const": "frame" } } }, "then": { "required": ["spheres"] } }
            ]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let CamPlan { key, cam, shift, index } = plan_camera(s.doc()?, &self)?;
        let t = cam.keys.as_ref().and_then(|k| k.get(index)).map_or(0.0, |k| k.t);
        super::edit_stage(s, "Edit camera", false, |st| {
            let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
            o.cam = Some(cam);
            o.shift = shift.0;
            o.shift_y = shift.1;
            Ok(())
        })?;
        Ok(json!({ "key": key, "index": index, "t": t }))
    }
}
