use std::path::Path;

use serde_json::{Value, json};

use super::{CommandSpec, cmd, schema};
use crate::{EngineError, Result, Session, io};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("export.folder", "Export Folder", &["File", "Export"], folder_schema, folder).noundo(),
        cmd("export.zip", "Export Zip", &["File", "Export"], zip_schema, zip).noundo(),
        cmd("export.html", "Export Standalone HTML", &["File", "Export"], html_schema, html).noundo(),
    ]
}

impl Session {
    /// Exports and extracted members must never replace an open document.
    pub fn check_export_destination(&self, to: &str) -> Result<()> {
        let destination = self.write_target(to)?;
        for doc in self.documents() {
            let source = doc.path.as_deref().or_else(|| doc.archive.source.as_deref()?.to_str());
            if source.is_some_and(|p| Path::new(&io::canonical(p)) == destination) {
                return Err(EngineError::Other("Choose a destination other than an open deck.".into()));
            }
        }
        Ok(())
    }
}

fn folder_schema() -> Value {
    schema::obj(
        json!({ "to": schema::str_(), "confirmed": { "type": "boolean", "default": false } }),
        &["to"],
        json!([{ "to": "presentation" }]),
    )
}

fn zip_schema() -> Value {
    schema::obj(json!({ "to": schema::str_() }), &["to"], json!([{ "to": "presentation.zip" }]))
}

fn html_schema() -> Value {
    schema::obj(json!({ "to": schema::str_() }), &["to"], json!([{ "to": "presentation.html" }]))
}

fn folder(s: &mut Session, p: &Value) -> Result<Value> {
    let confirmed = super::optional(p, "confirmed", "export.folder")?.unwrap_or(false);
    let to = super::str_of(p, "to", "export.folder")?;
    s.check_export_destination(to)?;
    if confirmed {
        for (member, _) in s.doc()?.archive.iter() {
            s.check_export_destination(&Path::new(to).join(member).to_string_lossy())?;
        }
    }
    let d = s.synced_doc()?;
    lythos_archive::convert::export_folder(&d.archive, Path::new(to), confirmed)?;
    Ok(json!({ "to": to, "files": d.archive.len() }))
}

fn zip(s: &mut Session, p: &Value) -> Result<Value> {
    let to = super::str_of(p, "to", "export.zip")?;
    s.check_export_destination(to)?;
    let wrapper =
        Path::new(to).file_stem().map_or_else(|| "deck".to_owned(), |n| n.to_string_lossy().into_owned());
    write(to, lythos_archive::convert::export_zip(&s.synced_doc()?.archive, &wrapper)?)
}

fn html(s: &mut Session, p: &Value) -> Result<Value> {
    let to = super::str_of(p, "to", "export.html")?;
    s.check_export_destination(to)?;
    write(to, lythos_export::html::standalone(&s.synced_doc()?.archive).map_err(EngineError::Other)?)
}

fn write(to: &str, bytes: Vec<u8>) -> Result<Value> {
    io::write_file(to, &bytes).map_err(EngineError::Other)?;
    Ok(json!({ "to": to, "bytes": bytes.len() }))
}
