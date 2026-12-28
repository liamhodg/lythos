use lythos_archive::Origin;
use serde_json::{Value, json};

use super::{CommandSpec, Requires, cmd, schema};
use crate::{DocState, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("inspect.deck", "Deck summary", &["File", "Info"], schema::empty, deck)
            .noundo()
            .requires(Requires::Nothing),
        cmd("archive.list", "Archive members", &["File", "Info"], schema::empty, list).noundo(),
    ]
}

pub fn role(path: &str) -> &'static str {
    match path {
        "index.html" => "Page",
        "text.json" => "Card text",
        "stage.json" => "Scene overrides",
        "lythos.js" => "Runtime · runs when the deck opens",
        "katex.css" => "Equation fonts",
        "app.js" => "Engine · runs when the deck opens",
        "src/main.js" => "Engine source",
        "exp.json" => "Data",
        "fonts.css" => "Fonts",
        "package.json" => "Build settings",
        "README.md" => "Notes",
        p if p.starts_with("media/") => "Picture",
        p if p.starts_with("fonts/") => "Font",
        p if p.ends_with(".png") || p.ends_with(".jpg") || p.ends_with(".jpeg") || p.ends_with(".webp") => {
            "Texture"
        }
        p if p.ends_with(".js") || p.ends_with(".mjs") => "Script · runs when the deck opens",
        p if p.ends_with(".json") => "Data",
        _ => "Other",
    }
}

pub fn state_name(o: Origin) -> &'static str {
    match o {
        Origin::Original => "Original",
        Origin::Modified => "Modified",
        Origin::Added => "Added by Lythos",
    }
}

pub fn members(d: &DocState) -> Vec<Value> {
    d.archive
        .iter()
        .map(|(p, e)| json!({ "path": p, "role": role(p), "size": e.bytes.len(), "state": state_name(e.origin) }))
        .collect()
}

fn deck(s: &mut Session, _: &Value) -> Result<Value> {
    if s.active().is_none() {
        return Ok(Value::Null);
    }
    let d = s.synced_doc()?;
    let mut info = summary(d);
    info["path"] = json!(d.path);
    info["imported"] = json!(d.imported);
    info["unsaved"] = json!(d.is_dirty());
    info["skipped"] = json!(d.report.skipped.iter().map(|k| &k.path).collect::<Vec<_>>());
    Ok(info)
}

pub(super) fn summary(d: &DocState) -> Value {
    json!({
        "title": d.title(),
        "stageError": d.stage_error,
        "level": d.level as u8,
        "levelName": d.level.name(),
        "files": d.archive.len(),
        "bytes": d.archive.total_bytes(),
        "slides": d.text.as_ref().map(|t| t.slides.len()),
        "textError": d.text_error,
    })
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(Value::Array(members(s.synced_doc()?)))
}
