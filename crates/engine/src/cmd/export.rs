//! Export: the archive as a folder, a zip or one standalone HTML file. The PDF
//! and image exports need the stage to draw each shot, so the interface collects those pages and
//! writes them through `lythos-export`.

use std::path::Path;

use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_doc};
use crate::{EngineError, Result, Session, file_access, io};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "export.folder", "Export Folder", ["File", "Export"], None, "{to: path, confirmed?: bool}", has_doc, folder),
        cmd!(query "export.zip", "Export Zip", ["File", "Export"], None, "{to: path}", has_doc, zip),
        cmd!(query "export.html", "Export Standalone HTML", ["File", "Export"], None, "{to: path}", has_doc, html),
    ]
}

fn to(p: &Value, cmd: &str) -> Result<String> {
    let t = p.get("to").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`to` is required"))?;
    file_access::check_write(t).map_err(EngineError::Other)?;
    Ok(t.to_owned())
}

fn folder(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = to(p, "export.folder")?;
    let d = s.doc_mut()?;
    d.sync_models()?;
    lythos_archive::convert::export_folder(&d.archive, Path::new(&dir), p.get("confirmed").and_then(Value::as_bool).unwrap_or(false))?;
    Ok(json!({ "to": dir, "files": d.archive.len() }))
}

fn zip(s: &mut Session, p: &Value) -> Result<Value> {
    let path = to(p, "export.zip")?;
    let d = s.doc_mut()?;
    d.sync_models()?;
    let wrapper = Path::new(&path).file_stem().map_or_else(|| "deck".to_owned(), |n| n.to_string_lossy().into_owned());
    let bytes = lythos_archive::convert::export_zip(&d.archive, &wrapper)?;
    io::write_file(&path, &bytes).map_err(EngineError::Other)?;
    Ok(json!({ "to": path, "bytes": bytes.len() }))
}

fn html(s: &mut Session, p: &Value) -> Result<Value> {
    let path = to(p, "export.html")?;
    let d = s.doc_mut()?;
    d.sync_models()?;
    let bytes = lythos_export::html::standalone(&d.archive).map_err(EngineError::Other)?;
    io::write_file(&path, &bytes).map_err(EngineError::Other)?;
    Ok(json!({ "to": path, "bytes": bytes.len() }))
}
