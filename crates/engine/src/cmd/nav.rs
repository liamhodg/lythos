//! Navigation, time and selection on the stage.

use serde::Deserialize;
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

fn goto(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let shot = match p.get("shot") {
        Some(Value::Number(n)) => n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("nav.goto", "`shot` is not a valid index"))?,
        Some(Value::String(k)) => d.live.shots.iter().position(|sh| &sh.key == k).ok_or_else(|| bad("nav.goto", format!("no shot named {k}")))?,
        _ => return Err(bad("nav.goto", "`shot` is required (an index or a key)")),
    };
    if shot >= d.live.shots.len() {
        return Err(bad("nav.goto", format!("shot {shot} is out of range (0..{})", d.live.shots.len())));
    }
    let travel = p.get("travel").and_then(Value::as_bool).unwrap_or(true);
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

fn time_set(s: &mut Session, p: &Value) -> Result<Value> {
    let t = f64_param(p, "t").ok_or_else(|| bad("time.set", "`t` is required, in seconds"))?;
    if t < 0.0 {
        return Err(bad("time.set", "`t` cannot be negative"));
    }
    s.push_request(Request::Time { t });
    Ok(json!({ "t": t }))
}

fn select_set(s: &mut Session, p: &Value) -> Result<Value> {
    let raw = p.get("targets").ok_or_else(|| bad("select.set", "`targets` is required"))?;
    let targets: Vec<Target> = Vec::deserialize(raw).map_err(|e| bad("select.set", e.to_string()))?;
    let d = s.doc_mut()?;
    for target in &targets {
        match target {
            Target::Block { slide, block } if d.block(*slide, *block).is_none() => {
                return Err(bad("select.set", format!("slide {slide} has no block {block}")));
            }
            Target::Card { slide } if d.slide(*slide).is_none() => return Err(bad("select.set", format!("no slide {slide}"))),
            _ => {}
        }
    }
    d.selection.targets = targets;
    Ok(json!({ "selected": d.selection.targets.len() }))
}

fn select_clear(s: &mut Session, _: &Value) -> Result<Value> {
    s.doc_mut()?.selection.targets.clear();
    Ok(Value::Null)
}

fn inspect_shot(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.doc()?;
    let i = super::opt_usize_param(p, "shot", "inspect.shot")?.unwrap_or(d.live.cur);
    let sh = d.live.shots.get(i).ok_or_else(|| EngineError::Other(format!("no shot {i}")))?;
    Ok(json!({ "index": i, "key": sh.key, "card": sh.card, "same": sh.same, "poster": sh.poster, "show": sh.show }))
}
