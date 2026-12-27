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

#[derive(Clone, Debug, serde::Serialize)]
#[serde(untagged)]
pub enum Export {
    Folder { to: String, confirmed: bool },
    Zip { to: String },
    Html { to: String },
}

impl Export {
    pub(super) fn id(&self) -> &'static str {
        match self {
            Self::Folder { .. } => "export.folder",
            Self::Zip { .. } => "export.zip",
            Self::Html { .. } => "export.html",
        }
    }

    pub(super) fn write(&self, s: &mut Session) -> Result<Value> {
        let (Self::Folder { to, .. } | Self::Zip { to } | Self::Html { to }) = self;
        file_access::check_write(to).map_err(EngineError::Other)?;
        let d = s.synced_doc()?;
        let bytes = match self {
            Self::Folder { confirmed, .. } => {
                lythos_archive::convert::export_folder(&d.archive, Path::new(to), *confirmed)?;
                return Ok(json!({ "to": to, "files": d.archive.len() }));
            }
            Self::Zip { .. } => {
                let wrapper = Path::new(to).file_stem().map_or_else(|| "deck".to_owned(), |n| n.to_string_lossy().into_owned());
                lythos_archive::convert::export_zip(&d.archive, &wrapper)?
            }
            Self::Html { .. } => lythos_export::html::standalone(&d.archive).map_err(EngineError::Other)?,
        };
        io::write_file(to, &bytes).map_err(EngineError::Other)?;
        Ok(json!({ "to": to, "bytes": bytes.len() }))
    }
}

fn to(p: &Value, cmd: &str) -> Result<String> {
    p.get("to").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| bad(cmd, "`to` is required"))
}

fn folder(s: &mut Session, p: &Value) -> Result<Value> {
    Export::Folder { to: to(p, "export.folder")?, confirmed: super::bool_or(p, "confirmed", false) }.write(s)
}

fn zip(s: &mut Session, p: &Value) -> Result<Value> {
    Export::Zip { to: to(p, "export.zip")? }.write(s)
}

fn html(s: &mut Session, p: &Value) -> Result<Value> {
    Export::Html { to: to(p, "export.html")? }.write(s)
}
