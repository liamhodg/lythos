//! 3D label commands: position/visibility overrides, text replacement, creation and deletion.

use lythos_model::{LabelOverride, StageData};
use serde_json::{Value, json};

use super::camera::round_v;
use super::{current_key, edit_stage, ensure_scene, num};
use crate::cmd::{SetUnset, bad, decode, optional, required, schema, str_of, unique_id};
use crate::{DocState, Request, Result, Session};

pub(super) fn label_set_schema() -> Value {
    schema::obj(
        json!({
            "id": schema::str_(), "set": { "type": "object" },
            "unset": { "type": "array", "items": schema::str_() }, "strict": { "type": "boolean", "default": false }
        }),
        &["id"],
        json!([{ "id": "L0", "set": { "hidden": false } }]),
    )
}

pub(super) fn label_text_schema() -> Value {
    schema::obj(
        json!({ "text": schema::str_(), "value": schema::str_() }),
        &["text", "value"],
        json!([{ "text": "Old", "value": "New" }]),
    )
}

pub(super) fn label_add_schema() -> Value {
    schema::obj(
        json!({
            "text": schema::str_(), "group": schema::str_(), "local": schema::vec3(),
            "on": { "type": "array", "items": schema::str_() }, "cls": schema::str_(),
            "big": schema::bool_(), "delay": schema::num()
        }),
        &["group", "local"],
        json!([{ "group": "studio", "local": [0, 1, 0] }]),
    )
}

pub(super) fn label_delete_schema() -> Value {
    schema::obj(
        json!({ "id": { "type": "string", "pattern": "^lys-" } }),
        &["id"],
        json!([{ "id": "lys-label1" }]),
    )
}

fn local(p: &Value, cmd: &str) -> Result<[f64; 3]> {
    let point = round_v(required(p, "local", cmd)?);
    if !point.iter().all(|v| v.is_finite()) {
        return Err(bad(cmd, "local coordinates must be finite after rounding"));
    }
    Ok(point)
}

pub(super) fn label_set(session: &mut Session, params: &Value) -> Result<Value> {
    const CMD: &str = "label.set";
    let id = str_of(params, "id", CMD)?;
    let patch = SetUnset::decode(params, CMD)?;
    let reload = patch.fields().any(|(k, _)| matches!(k, "text" | "group" | "local" | "big" | "on"));
    edit_stage(session, "3D label", reload, |stage| {
        let mut added =
            stage.add_labels.iter_mut().flatten().find(|a| a["id"] == id).and_then(Value::as_object_mut);
        if id.starts_with("lys-") && added.is_none() {
            return Err(bad(CMD, format!("no label {id}")));
        }
        // Both kinds of label use the same overrides in the page and inspector.
        let labels = stage.labels.get_or_insert_default();
        let entry = labels.entry(id.to_owned()).or_default();
        for (name, value) in patch.fields() {
            let number = |lo, hi| value.map(|v| num(v, name, lo, hi, CMD)).transpose();
            match name {
                "dx" => entry.dx = number(-4000.0, 4000.0)?,
                "dy" => entry.dy = number(-4000.0, 4000.0)?,
                "hidden" => entry.hidden = decode(value, name, CMD)?,
                "delay" => entry.delay = number(0.0, 600.0)?,
                "cls" => entry.cls = decode(value, name, CMD)?,
                _ => {
                    let record = added.as_mut().ok_or_else(|| bad(CMD, format!("no label field {name}")))?;
                    let field = match (name, value) {
                        ("text" | "group", Some(v)) if v.is_string() => v.clone(),
                        ("big", Some(v)) if v.is_boolean() => v.clone(),
                        ("on", Some(v)) if v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) => {
                            v.clone()
                        }
                        ("local", Some(_)) => json!(local(&params["set"], CMD)?),
                        ("big" | "on", None) => {
                            record.shift_remove(name);
                            continue;
                        }
                        _ => return Err(bad(CMD, format!("invalid change to label field {name}"))),
                    };
                    record.insert(name.to_owned(), field);
                }
            }
        }
        if *entry == LabelOverride::default() {
            labels.shift_remove(id);
        }
        Ok(())
    })?;
    Ok(json!({ "id": id }))
}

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

pub(super) fn label_text(s: &mut Session, p: &Value) -> Result<Value> {
    let original = str_of(p, "text", "label.text")?;
    let value = str_of(p, "value", "label.text")?;
    if let Some(tok) = dropped_placeholder(original, value) {
        return Err(bad("label.text", format!("the text has to keep {tok}")));
    }
    s.edit("3D label text", |d| {
        let t = d.text_mut()?;
        if value == original {
            t.labels.shift_remove(original);
        } else {
            t.labels.insert(original.to_owned(), value.to_owned());
        }
        d.touch_text();
        Ok(())
    })?;
    // The page reads the table once, when the deck loads.
    s.push_request(Request::Reload);
    Ok(Value::Null)
}

fn new_label_id(st: &StageData, seed: u64) -> String {
    unique_id("lys-", seed, |id| {
        st.add_labels.as_ref().is_some_and(|labels| labels.iter().any(|label| label["id"] == id))
    })
}

pub(super) fn label_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "label.add";
    let group = str_of(p, "group", CMD)?;
    let on = match optional::<Vec<String>>(p, "on", CMD)? {
        Some(list) if !list.is_empty() => list,
        _ => vec![current_key(s.doc()?)?],
    };
    let text = optional::<&str>(p, "text", CMD)?.unwrap_or("Label");
    let mut rec = json!({ "id": "", "text": text, "group": group, "local": local(p, CMD)?, "on": on });
    if let Some(cls) = optional::<&str>(p, "cls", CMD)? {
        rec["cls"] = json!(cls);
    }
    if let Some(big) = optional::<bool>(p, "big", CMD)? {
        rec["big"] = json!(big);
    }
    if let Some(v) = p.get("delay") {
        rec["delay"] = json!(num(v, "delay", 0.0, 600.0, CMD)?);
    }
    let mut id = String::new();
    let seed = s.doc()?.id_seed();
    edit_stage(s, "New 3D label", true, |st| {
        id = new_label_id(st, seed);
        rec["id"] = json!(id);
        st.add_labels.get_or_insert_with(Vec::new).push(rec);
        Ok(())
    })?;
    Ok(json!({ "id": id }))
}

pub(super) fn label_delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id: String = required(p, "id", "label.delete")?;
    if !id.starts_with("lys-") {
        return Err(bad("label.delete", "an authored label cannot be deleted; hide it in this shot instead"));
    }
    edit_stage(s, "Delete 3D label", true, |st| {
        drop_labels(st, &[id]);
        Ok(())
    })?;
    Ok(Value::Null)
}

fn drop_labels(st: &mut StageData, ids: &[String]) {
    for id in ids {
        if id.starts_with("lys-") {
            if let Some(labels) = st.labels.as_mut() {
                labels.shift_remove(id);
            }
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
    drop_labels(d.stage_mut()?, ids);
    Ok(())
}

pub(crate) fn delete_labels(s: &mut Session, ids: &[String]) -> Result<()> {
    let added = ids.iter().any(|id| id.starts_with("lys-"));
    edit_stage(s, "Delete 3D label", added, |st| {
        drop_labels(st, ids);
        Ok(())
    })?;
    s.doc_mut()?.selection.targets.clear();
    Ok(())
}
