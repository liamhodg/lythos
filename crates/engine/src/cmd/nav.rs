//! Navigation, time and selection on the stage.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, f64_param, has_doc, has_shots};
use crate::{EngineError, Request, Result, Session, Target};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "nav.goto", "Go to Shot", ["Slide Show"], None, "{shot: index | key, travel?: bool (default true)}", has_shots, goto),
        cmd!(noundo "nav.next", "Next", ["Slide Show"], Some("Right"), "{}", has_shots, |s, _| key(s, "Right")),
        cmd!(noundo "nav.prev", "Previous", ["Slide Show"], Some("Left"), "{}", has_shots, |s, _| key(s, "Left")),
        cmd!(noundo "nav.first", "First Shot", ["Slide Show"], Some("Home"), "{}", has_shots, |s, _| key(s, "Home")),
        cmd!(noundo "nav.last", "Last Shot", ["Slide Show"], Some("End"), "{}", has_shots, |s, _| key(s, "End")),
        cmd!(noundo "time.set", "Set Shot Time", ["Scene"], None, "{t: seconds}", has_shots, time_set),
        cmd!(noundo "select.set", "Select", ["Home"], None, "{targets: [{kind: block, slide, block} | {kind: label, id} | {kind: inset} | {kind: card, slide} | {kind: scene}]}", has_doc, select_set),
        cmd!(noundo "select.clear", "Deselect", ["Home"], Some("Escape"), "{}", has_doc, select_clear),
        cmd!(query "inspect.shot", "Shot details", ["Scene"], None, "{shot?: index} → {key, card, same, poster, show}", has_shots, inspect_shot),
    ]
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum ShotRef {
    Index(crate::ShotIndex),
    Key(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct GoTo {
    pub shot: ShotRef,
    pub travel: bool,
}

fn goto(s: &mut Session, p: &Value) -> Result<Value> {
    let shot = match p.get("shot") {
        Some(Value::Number(_)) => {
            ShotRef::Index(crate::ShotIndex::new(super::usize_param(p, "shot").ok_or_else(|| bad("nav.goto", "`shot` is not a valid index"))?))
        }
        Some(Value::String(k)) => ShotRef::Key(k.clone()),
        _ => return Err(bad("nav.goto", "`shot` is required (an index or a key)")),
    };
    go_to(s, &GoTo { shot, travel: super::bool_or(p, "travel", true) })
}

pub(super) fn go_to(s: &mut Session, op: &GoTo) -> Result<Value> {
    let d = s.doc()?;
    let shot = match &op.shot {
        ShotRef::Index(index) => index.get(),
        ShotRef::Key(k) => d.live.shots.iter().position(|sh| &sh.key == k).ok_or_else(|| bad("nav.goto", format!("no shot named {k}")))?,
    };
    if shot >= d.live.shots.len() {
        return Err(bad("nav.goto", format!("shot {shot} is out of range (0..{})", d.live.shots.len())));
    }
    let travel = op.travel;
    let d = s.doc_mut()?;
    d.selection.shot = shot;
    d.selection.targets.clear();
    s.push_request(Request::Goto { shot, travel });
    Ok(json!({ "shot": shot, "travel": travel }))
}

/// "Next" and "previous" are the deck's own behaviour, forwarded as the original key: a first
/// press starts a waiting shot, a second moves on with camera travel.
fn key(s: &mut Session, name: &'static str) -> Result<Value> {
    s.push_request(Request::Key(name));
    Ok(Value::Null)
}

/// Elapsed shot time in seconds. A typed time can always be sent to the renderer.
#[derive(Clone, Copy, Debug, Serialize)]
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

fn time_set(s: &mut Session, p: &Value) -> Result<Value> {
    let t = f64_param(p, "t").ok_or_else(|| bad("time.set", "`t` is required, in seconds"))?;
    set_time(s, ShotTime::new(t)?)
}

pub(super) fn set_time(s: &mut Session, ShotTime { t }: ShotTime) -> Result<Value> {
    s.push_request(Request::Time { t });
    Ok(json!({ "t": t }))
}

fn select_set(s: &mut Session, p: &Value) -> Result<Value> {
    let raw = p.get("targets").ok_or_else(|| bad("select.set", "`targets` is required"))?;
    let targets: Vec<Target> = Vec::deserialize(raw).map_err(|e| bad("select.set", e.to_string()))?;
    select(s, &targets)
}

pub(super) fn select(s: &mut Session, targets: &[Target]) -> Result<Value> {
    let d = s.doc_mut()?;
    for target in targets {
        match target {
            Target::Block { slide, block } if d.block(*slide, *block).is_none() => {
                return Err(bad("select.set", format!("slide {slide} has no block {block}")));
            }
            Target::Card { slide } if d.slide(*slide).is_none() => return Err(bad("select.set", format!("no slide {slide}"))),
            _ => {}
        }
    }
    d.selection.targets = targets.to_vec();
    Ok(json!({ "selected": d.selection.targets.len() }))
}

fn select_clear(s: &mut Session, _: &Value) -> Result<Value> {
    s.doc_mut()?.selection.targets.clear();
    Ok(Value::Null)
}

fn inspect_shot(s: &mut Session, p: &Value) -> Result<Value> {
    inspect(s, super::opt_usize_param(p, "shot", "inspect.shot")?.map(crate::ShotIndex::new))
}

pub(super) fn inspect(s: &Session, shot: Option<crate::ShotIndex>) -> Result<Value> {
    let d = s.doc()?;
    let i = shot.map_or(d.live.cur, crate::ShotIndex::get);
    let sh = d.live.shots.get(i).ok_or_else(|| EngineError::Other(format!("no shot {i}")))?;
    Ok(json!({ "index": i, "key": sh.key, "card": sh.card, "same": sh.same, "poster": sh.poster, "show": sh.show }))
}
