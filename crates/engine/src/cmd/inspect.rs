//! Read-only queries for automation: what is open, and what is in the archive (File > Info).

use lythos_archive::Origin;
use serde_json::{Value, json};

use super::{CommandSpec, always, cmd, has_doc};
use crate::{DocState, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "inspect.deck", "Deck summary", ["File", "Info"], None, "{} → {title, path, level, files, bytes, slides, unsaved}", always, deck),
        cmd!(query "archive.list", "Archive members", ["File", "Info"], None, "{} → [{path, role, size, state}]", has_doc, list),
    ]
}

/// What a member is, in the words of File > Info.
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
        p if p.ends_with(".png") || p.ends_with(".jpg") || p.ends_with(".jpeg") || p.ends_with(".webp") => "Texture",
        p if p.ends_with(".js") || p.ends_with(".mjs") => "Script · runs when the deck opens",
        p if p.ends_with(".json") => "Data",
        _ => "Other",
    }
}

fn state_name(o: Origin) -> &'static str {
    match o {
        Origin::Original => "Original",
        Origin::Modified => "Modified",
        Origin::Added => "Added by Lythos",
    }
}

pub fn members(d: &DocState) -> Vec<Value> {
    d.archive.iter().map(|(p, e)| json!({ "path": p, "role": role(p), "size": e.bytes.len(), "state": state_name(e.origin) })).collect()
}

fn deck(s: &mut Session, _: &Value) -> Result<Value> {
    let Some(d) = s.active_mut() else { return Ok(Value::Null) };
    d.sync_models()?;
    Ok(json!({
        "title": d.title(),
        "stageError": d.stage_error,
        "path": d.path,
        "imported": d.imported,
        "level": d.level as u8,
        "levelName": d.level.name(),
        "files": d.archive.len(),
        "bytes": d.archive.total_bytes(),
        "slides": d.text.as_ref().map(|t| t.slides.len()),
        "textError": d.text_error,
        "skipped": d.report.skipped.iter().map(|k| k.path.clone()).collect::<Vec<_>>(),
        "unsaved": d.is_dirty(),
    }))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc_mut()?;
    d.sync_models()?;
    Ok(Value::Array(members(d)))
}
