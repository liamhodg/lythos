//! Typed camera edits shared by gesture previews, commits, and JSON adapters.
use super::{CamPlan, plan_camera};
use crate::{EditContext, Result, Session, cmd::bad};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sample {
    #[serde(default)]
    pub t: f64,
    pub pos: [f64; 3],
    pub target: [f64; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Authored {
    pub samples: Vec<Sample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sphere {
    pub c: [f64; 3],
    pub r: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CameraEdit {
    pub key: Option<String>,
    #[serde(default)]
    pub playhead: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authored: Option<Authored>,
    #[serde(flatten)]
    pub op: CameraOp,
}

impl CameraEdit {
    pub fn decode(p: &Value) -> Result<Self> {
        Self::deserialize(p).map_err(|e| bad("camera.edit", e.to_string()))
    }

    pub fn schema() -> Value {
        let num = json!({"type":"number"});
        let vec3 = json!({"type":"array","items":num,"minItems":3,"maxItems":3});
        let shift = json!({"type":["number","null"],"minimum":-0.5,"maximum":0.5});
        let optional_vec = json!({"anyOf":[vec3,{"type":"null"}]});
        json!({"type":"object","required":["op"],"properties":{
            "op":{"enum":["orbit","pan","dolly","axis","frame","set","add_key","delete_key","hold","fov","shift"]},
            "key":{"type":["string","null"]},"playhead":num,"index":{"type":"integer","minimum":0},
            "dx":num,"dy":num,"delta":num,"axis":{"enum":["x","y","z",null]},
            "fov":{"type":"number","minimum":10,"maximum":90},"shift":shift,"shiftY":shift,
            "pos":optional_vec,"target":optional_vec,
            "spheres":{"type":"array","minItems":1,"items":{"type":"object","required":["c","r"],"properties":{"c":vec3,"r":{"type":"number","minimum":0}}}},
            "authored":{"type":"object","required":["samples"],"properties":{"drift":vec3,"settle":num,
                "samples":{"type":"array","minItems":1,"items":{"type":"object","required":["pos","target"],"properties":{"t":num,"pos":vec3,"target":vec3}}}}}
        },"allOf":[
            {"if":{"properties":{"op":{"const":"fov"}}},"then":{"required":["fov"]}},
            {"if":{"properties":{"op":{"const":"frame"}}},"then":{"required":["spheres"]}}
        ],"examples":[{"op":"orbit","key":"intro","dx":20.0,"dy":0.0},{"op":"fov","fov":20.0}]})
    }

    pub fn preview(&self, s: &Session) -> Result<([f64; 3], [f64; 3], f64)> {
        let plan = plan_camera(s.doc()?, self)?;
        let k = plan.cam.keys.as_ref().and_then(|k| k.get(plan.index)).ok_or_else(|| bad("camera.edit", "no key"))?;
        Ok((k.pos, k.target, plan.cam.fov.unwrap_or(crate::camera::DEFAULT_FOV)))
    }

    pub fn execute(&self, s: &mut Session, context: EditContext) -> Result<Value> {
        s.require_context(context)?;
        s.dispatch("camera.edit", self, |s, _| self.apply(s))
    }

    pub(super) fn apply(&self, s: &mut Session) -> Result<Value> {
        let CamPlan { key, cam, shift, index } = plan_camera(s.doc()?, self)?;
        let t = cam.keys.as_ref().and_then(|k| k.get(index)).map_or(0.0, |k| k.t);
        super::edit_stage(s, "Edit camera", false, |_, st| {
            let o = st.shots.get_or_insert_with(Default::default).entry(key.clone()).or_default();
            o.cam = Some(cam);
            o.shift = shift.0;
            o.shift_y = shift.1;
            Ok(())
        })?;
        Ok(json!({ "key": key, "index": index, "t": t }))
    }
}
