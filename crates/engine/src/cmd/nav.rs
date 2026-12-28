use serde::Deserialize;
use serde_json::{Value, json};

use super::typed::TypedCommand;
use super::{CommandSpec, Requires, bad, cmd, optional, required, schema, typed};
use crate::{EngineError, Request, Result, Session, Target};

pub fn specs() -> Vec<CommandSpec> {
    let navigation = |id, label, shortcut, run| {
        cmd(id, label, &["Slide Show"], schema::empty, run).shortcut(shortcut).noundo().requires(Requires::Shots)
    };
    vec![
        typed::<GoTo>("Go to Shot", &["Slide Show"]).noundo().requires(Requires::Shots),
        navigation("nav.next", "Next", "Right", |s, _| key(s, "Right")),
        navigation("nav.prev", "Previous", "Left", |s, _| key(s, "Left")),
        navigation("nav.first", "First Shot", "Home", |s, _| key(s, "Home")),
        navigation("nav.last", "Last Shot", "End", |s, _| key(s, "End")),
        typed::<ShotTime>("Set Shot Time", &["Scene"]).noundo().requires(Requires::Shots),
        typed::<SelectTargets>("Select", &["Home"]).noundo(),
        cmd("select.clear", "Deselect", &["Home"], schema::empty, select_clear).shortcut("Escape").noundo(),
        typed::<InspectShot>("Shot details", &["Scene"]).noundo().requires(Requires::Shots),
    ]
}

#[derive(Clone, Debug)]
pub enum ShotRef {
    Index(usize),
    Key(String),
}

#[derive(Clone, Debug)]
pub struct GoTo {
    pub shot: ShotRef,
    pub travel: bool,
}

impl TypedCommand for GoTo {
    const ID: &'static str = "nav.goto";

    fn decode(p: &Value) -> Result<Self> {
        let shot = match p.get("shot") {
            Some(Value::Number(_)) => ShotRef::Index(required(p, "shot", Self::ID)?),
            Some(Value::String(k)) => ShotRef::Key(k.clone()),
            _ => return Err(bad(Self::ID, "`shot` is required (an index or a key)")),
        };
        Ok(Self { shot, travel: optional(p, "travel", Self::ID)?.unwrap_or(true) })
    }

    fn schema() -> Value {
        schema::obj(
            json!({ "shot": { "oneOf": [schema::index(), schema::str_()] }, "travel": { "type": "boolean", "default": true } }),
            &["shot"],
            json!([{ "shot": 0, "travel": false }, { "shot": "intro" }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let d = s.doc()?;
        let shot = match &self.shot {
            ShotRef::Index(index) => *index,
            ShotRef::Key(k) => d
                .live
                .shots
                .iter()
                .position(|sh| &sh.key == k)
                .ok_or_else(|| bad("nav.goto", format!("no shot named {k}")))?,
        };
        if shot >= d.live.shots.len() {
            return Err(bad("nav.goto", format!("shot {shot} is out of range (0..{})", d.live.shots.len())));
        }
        let travel = self.travel;
        let d = s.doc_mut()?;
        d.selection.shot = shot;
        d.selection.targets.clear();
        s.push_request(Request::Goto { shot, travel });
        Ok(json!({ "shot": shot, "travel": travel }))
    }
}

/// "Next" and "previous" are the deck's own behaviour, forwarded as the original key: a first
/// press starts a waiting shot, a second moves on with camera travel.
fn key(s: &mut Session, name: &'static str) -> Result<Value> {
    s.push_request(Request::Key(name));
    Ok(Value::Null)
}

#[derive(Clone, Copy, Debug)]
pub struct ShotTime {
    t: f64,
}

impl ShotTime {
    pub fn new(seconds: f64) -> Result<Self> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(bad("time.set", "`t` must be finite and non-negative"));
        }
        Ok(Self { t: seconds })
    }
    pub fn seconds(self) -> f64 {
        self.t
    }
}

impl TypedCommand for ShotTime {
    const ID: &'static str = "time.set";

    fn decode(p: &Value) -> Result<Self> {
        Self::new(required(p, "t", Self::ID)?)
    }

    fn schema() -> Value {
        schema::obj(json!({ "t": { "type": "number", "minimum": 0 } }), &["t"], json!([{ "t": 2.5 }]))
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let t = self.t;
        s.push_request(Request::Time { t });
        Ok(json!({ "t": t }))
    }
}

#[derive(Clone, Debug)]
pub struct SelectTargets {
    pub targets: Vec<Target>,
}

impl TypedCommand for SelectTargets {
    const ID: &'static str = "select.set";

    fn decode(p: &Value) -> Result<Self> {
        let raw = p.get("targets").ok_or_else(|| bad(Self::ID, "`targets` is required"))?;
        let targets: Vec<Target> = Vec::deserialize(raw).map_err(|e| bad(Self::ID, e.to_string()))?;
        Ok(Self { targets })
    }

    fn schema() -> Value {
        let item = json!({
            "type": "object",
            "properties": { "slide": schema::index(), "block": schema::index(), "id": schema::str_(), "kind": schema::str_() },
            "required": ["kind"],
            "oneOf": [
                { "properties": { "kind": { "const": "block" } }, "required": ["slide", "block"] },
                { "properties": { "kind": { "const": "label" } }, "required": ["id"] },
                { "properties": { "kind": { "const": "card" } }, "required": ["slide"] },
                { "properties": { "kind": { "enum": ["scene", "inset"] } } }
            ]
        });
        schema::obj(
            json!({ "targets": { "type": "array", "items": item } }),
            &["targets"],
            json!([{ "targets": [{ "kind": "block", "slide": 0, "block": 0 }] }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let d = s.doc_mut()?;
        for target in &self.targets {
            match target {
                Target::Block { slide, block } if d.block(*slide, *block).is_none() => {
                    return Err(bad("select.set", format!("slide {slide} has no block {block}")));
                }
                Target::Card { slide } if d.slide(*slide).is_none() => {
                    return Err(bad("select.set", format!("no slide {slide}")));
                }
                _ => {}
            }
        }
        d.selection.targets = self.targets;
        Ok(json!({ "selected": d.selection.targets.len() }))
    }
}

fn select_clear(s: &mut Session, _: &Value) -> Result<Value> {
    s.doc_mut()?.selection.targets.clear();
    Ok(Value::Null)
}

#[derive(Clone, Copy, Debug)]
pub struct InspectShot {
    pub shot: Option<usize>,
}

impl TypedCommand for InspectShot {
    const ID: &'static str = "inspect.shot";

    fn decode(p: &Value) -> Result<Self> {
        Ok(Self { shot: optional(p, "shot", Self::ID)? })
    }

    fn schema() -> Value {
        schema::obj(json!({ "shot": schema::index() }), &[], json!([{}, { "shot": 0 }]))
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let d = s.doc()?;
        let i = self.shot.unwrap_or(d.live.cur);
        let sh = d.live.shots.get(i).ok_or_else(|| EngineError::Other(format!("no shot {i}")))?;
        Ok(
            json!({ "index": i, "key": sh.key, "card": sh.card, "same": sh.same, "poster": sh.poster, "show": sh.show }),
        )
    }
}
