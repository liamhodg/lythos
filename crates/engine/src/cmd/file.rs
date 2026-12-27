//! File and archive commands.

use std::path::Path;

use lythos_archive::{Archive, convert};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, base64_decode, cmd, has_doc, str_of};
use crate::{DocState, EngineError, Result, Session, file_access, io, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "file.new", "New", ["File", "New"], Some("Cmd+N"), "{template: \"parchment\" | \"harbour\" | \"pinboard\" | \"marigold\" | \"bookends\" | {from: path}}", always, new),
        cmd!(noundo "file.open", "Open", ["File", "Open"], Some("Cmd+O"), "{path: .lys | folder | .zip}", always, open),
        cmd!(noundo "file.save", "Save", ["File", "Save"], Some("Cmd+S"), "{path?, overwrite?: bool (save over a file that changed on disk)}", has_doc, save),
        cmd!(noundo "file.recover", "Recover", ["File"], None, "{file: path, original?: path}", always, recover),
        cmd!(noundo "file.save_as", "Save As", ["File", "Save As"], Some("Cmd+Shift+S"), "{path?}", has_doc, save),
        cmd!(noundo "file.close", "Close", ["File"], Some("Cmd+W"), "{}", has_doc, close),
        cmd!("deck.title", "Page Title", ["File", "Export"], None, "{title}", has_doc, page_title),
        cmd!("deck.page_size", "Page Size", ["Design"], None, "{size: \"16:9\" | \"16:10\" | \"4:3\"}", has_doc, page_size),
        cmd!("archive.replace", "Replace member", ["File", "Info"], None, "{member, from: path | base64}", has_doc, replace),
        cmd!("archive.add", "Add file", ["File", "Info"], None, "{member, from?: path | base64}", has_doc, add),
        cmd!(
            "archive.apply",
            "Apply file changes",
            ["File", "Info"],
            None,
            "{files: [{member, base64?, remove?: bool}], expected?: {document, revision}}",
            has_doc,
            apply
        ),
        cmd!("archive.remove", "Remove member", ["File", "Info"], None, "{member}", has_doc, remove),
        cmd!(query "archive.extract", "Extract member", ["File", "Info"], None, "{member, to: path}", has_doc, extract),
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Template {
    Theme(String),
    From { from: String },
}

/// Opening a document works without an active document or an edit context.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum StartDocument {
    New {
        #[serde(skip_serializing_if = "Option::is_none")]
        template: Option<Template>,
    },
    Open {
        path: String,
    },
    Recover {
        file: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        original: Option<String>,
    },
}

impl Session {
    pub fn start_document(&mut self, request: StartDocument) -> Result<Value> {
        match &request {
            StartDocument::New { template } => self.dispatch("file.new", &request, |s, _| create(s, template.as_ref())),
            StartDocument::Open { path } => self.dispatch("file.open", &request, |s, _| open_path(s, path)),
            StartDocument::Recover { file, original } => self.dispatch("file.recover", &request, |s, _| recover_path(s, file, original.as_deref())),
        }
    }
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let template =
        Option::<Template>::deserialize(&p["template"]).map_err(|_| bad("file.new", "`template` is the name of a template, or {from: path}"))?;
    create(s, template.as_ref())
}

/// File > New: one of the templates shipped in lythos-web, or `{from: path}`, which keeps that deck's
/// engine and scenes and replaces its slides with one title slide.
fn create(s: &mut Session, template: Option<&Template>) -> Result<Value> {
    let now = now_secs();
    let title_slide = json!({ "slide": 1, "layout": "ct", "blocks": [{ "title": "Untitled" }] });
    let archive = match template {
        None => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Template::Theme(t)) if t == "blank" => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Template::Theme(t)) => from_theme(lythos_web::theme(t).ok_or_else(|| bad("file.new", "no such template"))?, now)?,
        Some(Template::From { from }) => {
            let bytes = io::read_file(from).map_err(EngineError::Other)?;
            let (mut a, _) = Archive::from_bytes(&bytes)?;
            if !a.contains("index.html") {
                return Err(lythos_archive::ArchiveError::NoIndex.into());
            }
            // The slides go; the labels table (the strings the scenes draw) and everything else stay.
            let mut text: serde_json::Map<String, Value> = a.get("text.json").and_then(|e| serde_json::from_slice(&e.bytes).ok()).unwrap_or_default();
            text.insert("slides".into(), json!([title_slide]));
            let body = serde_json::to_vec_pretty(&text).map_err(|e| EngineError::Other(e.to_string()))?;
            a.set("text.json", body, now)?;
            a.source = None;
            a
        }
    };
    let title = s.next_untitled();
    let mut doc = DocState::new(archive, Default::default(), None, title, false);
    // One slide over a deck's many scenes is the point of "New from a deck".
    doc.card_check = !matches!(template, Some(Template::From { .. }));
    let i = s.add_document(doc);
    Ok(summary(s, i))
}

fn from_theme(theme: &lythos_web::Theme, now: u64) -> Result<Archive> {
    let mut a = Archive::default();
    for (name, bytes) in lythos_web::template_files(theme) {
        a.set(name, bytes, now)?;
    }
    Ok(a)
}

fn summary(s: &Session, index: usize) -> Value {
    let d = &s.documents()[index];
    json!({
        "index": index,
        "title": d.title(),
        "level": d.level as u8,
        "levelName": d.level.name(),
        "files": d.archive.len(),
        "bytes": d.archive.total_bytes(),
        "slides": d.text.as_ref().map(|t| t.slides.len()),
        "textError": d.text_error,
        "stageError": d.stage_error,
        "skipped": d.report.skipped.iter().map(|k| json!({"path": k.path, "reason": format!("{:?}", k.reason)})).collect::<Vec<_>>(),
        "strippedWrapper": d.report.stripped_wrapper,
    })
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    open_path(s, str_of(p, "path", "file.open")?)
}

fn open_path(s: &mut Session, path: &str) -> Result<Value> {
    let doc = load(path)?;
    if let Some(path) = &doc.path {
        s.recent.touch(path, &doc.title, now_secs());
    }
    let i = s.add_document(doc);
    Ok(summary(s, i))
}

fn load(path: &str) -> Result<DocState> {
    file_access::check_read(path).map_err(EngineError::Other)?;
    let pth = Path::new(path);
    let (archive, report, imported) = if pth.is_dir() {
        let (archive, report) = convert::import_folder(pth)?;
        (archive, report, true)
    } else {
        let bytes = io::read_file(path).map_err(EngineError::Other)?;
        let ext = pth.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        match ext.as_str() {
            "zip" => {
                let (archive, report) = convert::import_zip(&bytes)?;
                (archive, report, true)
            }
            "html" | "htm" => {
                let members = lythos_export::html::extract(&bytes)
                    .ok_or_else(|| EngineError::Other("This HTML file was not written by Lythos, so it holds no deck to reopen.".into()))?;
                let mut archive = Archive::default();
                let now = now_secs();
                for (path, data) in members {
                    archive.set(&path, data, now)?;
                }
                archive.mark_saved(now);
                (archive, Default::default(), true)
            }
            _ => {
                let (mut archive, report) = Archive::from_bytes(&bytes)?;
                archive.source = Some(pth.to_owned());
                (archive, report, false)
            }
        }
    };
    if !archive.contains("index.html") {
        return Err(lythos_archive::ArchiveError::NoIndex.into());
    }
    let title = pth.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Deck".into());
    let stored = (!imported).then(|| io::canonical(path));
    let mut doc = DocState::new(archive, report, stored, title, imported);
    if !imported {
        doc.disk_stamp = io::file_stamp(path);
    }
    Ok(doc)
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let request = crate::save::SaveRequest::decode(p)?;
    s.save_now(&request)
}

fn close(s: &mut Session, _: &Value) -> Result<Value> {
    if let Some(i) = s.active_index() {
        if s.saving(s.documents()[i].uid) {
            return Err(EngineError::SaveBusy);
        }
        s.close_document(i);
    }
    Ok(Value::Null)
}

/// The `<title>` of the deck's page: what a browser tab shows for the exported file.
fn page_title(s: &mut Session, p: &Value) -> Result<Value> {
    let title = str_of(p, "title", "deck.title")?.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err(bad("deck.title", "give a title"));
    }
    if s.doc()?.page_title().as_deref() == Some(title.as_str()) {
        return Ok(Value::Null);
    }
    s.edit("Page title", |d| d.set_page_title(&title))?;
    Ok(Value::Null)
}

fn page_size(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_of(p, "size", "deck.page_size")?;
    let i = crate::PAGE_SIZES.iter().position(|p| p.0 == name).ok_or_else(|| bad("deck.page_size", "`size` is \"16:9\", \"16:10\" or \"4:3\""))?;
    if s.doc()?.page_size() == Some(i) {
        return Ok(Value::Null);
    }
    s.edit("Page size", |d| d.set_page_size(i))?;
    s.push_request(crate::Request::Reload);
    Ok(Value::Null)
}

/// Bytes named by `from` (a path) or `base64`.
pub(super) fn payload(p: &Value, cmd: &str) -> Result<Option<Vec<u8>>> {
    if let Some(path) = p.get("from").and_then(Value::as_str) {
        return io::read_file(path).map(Some).map_err(EngineError::Other);
    }
    if let Some(b) = p.get("base64").and_then(Value::as_str) {
        return base64_decode(b).map(Some).ok_or_else(|| bad(cmd, "`base64` is not valid base64"));
    }
    Ok(None)
}

/// Validated changes use raw bytes. Only an explicit replay consumer needs
/// a materialized base64 string. Diagnostics stream the encoded length.
#[derive(Debug)]
pub struct MemberChange {
    pub member: String,
    pub body: Option<Vec<u8>>,
}

fn serialize_bytes<S: serde::Serializer>(bytes: &[u8], serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.collect_str(&base64::display::Base64Display::new(bytes, &base64::engine::general_purpose::STANDARD))
}

impl Serialize for MemberChange {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Write<'a> {
            member: &'a str,
            #[serde(serialize_with = "serialize_bytes")]
            base64: &'a [u8],
        }
        #[derive(Serialize)]
        struct Remove<'a> {
            member: &'a str,
            remove: bool,
        }
        match &self.body {
            Some(body) => Write { member: &self.member, base64: body }.serialize(serializer),
            None => Remove { member: &self.member, remove: true }.serialize(serializer),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ArchiveOperation {
    Add {
        member: String,
        #[serde(rename = "base64", serialize_with = "serialize_bytes")]
        bytes: Vec<u8>,
    },
    Replace {
        member: String,
        #[serde(rename = "base64", serialize_with = "serialize_bytes")]
        bytes: Vec<u8>,
    },
    Remove {
        member: String,
    },
    Apply {
        files: Vec<MemberChange>,
        #[serde(skip_serializing_if = "Option::is_none")]
        expected: Option<crate::EditContext>,
    },
    Extract {
        member: String,
        to: String,
    },
}

impl ArchiveOperation {
    pub(super) fn id(&self) -> &'static str {
        match self {
            Self::Add { .. } => "archive.add",
            Self::Replace { .. } => "archive.replace",
            Self::Remove { .. } => "archive.remove",
            Self::Apply { .. } => "archive.apply",
            Self::Extract { .. } => "archive.extract",
        }
    }

    pub(super) fn run(self, s: &mut Session) -> Result<Value> {
        let id = self.id();
        match self {
            Self::Add { member, bytes } => {
                if s.doc()?.archive.contains(&member) {
                    return Err(bad(id, format!("{member} is already in the archive; use archive.replace")));
                }
                change(s, id, &format!("Add {member}"), [MemberChange { member, body: Some(bytes) }])
            }
            Self::Replace { member, bytes } => {
                if !s.doc()?.archive.contains(&member) {
                    return Err(bad(id, format!("{member} is not in the archive; use archive.add")));
                }
                change(s, id, &format!("Replace {member}"), [MemberChange { member, body: Some(bytes) }])
            }
            Self::Remove { member } => change(s, id, &format!("Remove {member}"), [MemberChange { member, body: None }]),
            Self::Extract { member, to } => {
                let d = s.synced_doc()?;
                let e = d.archive.get(&member).ok_or_else(|| bad(id, format!("{member} is not in the archive")))?;
                io::write_file(&to, &e.bytes).map_err(EngineError::Other)?;
                Ok(json!({"member":member,"to":to,"bytes":e.bytes.len()}))
            }
            Self::Apply { files, expected } => {
                if let Some(context) = expected {
                    s.require_context(context)?;
                }
                let count = files.len();
                let label = match files.as_slice() {
                    [] => return Ok(json!({"applied":0})),
                    [file] => format!("Change {}", file.member),
                    _ => format!("Change {count} files"),
                };
                change(s, id, &label, files)?;
                Ok(json!({"applied":count}))
            }
        }
    }
}

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.replace")?.to_owned();
    let bytes = payload(p, "archive.replace")?.ok_or_else(|| bad("archive.replace", "give `from` or `base64`"))?;
    ArchiveOperation::Replace { member, bytes }.run(s)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.add")?.to_owned();
    let bytes = payload(p, "archive.add")?.unwrap_or_default();
    ArchiveOperation::Add { member, bytes }.run(s)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    ArchiveOperation::Remove { member: str_of(p, "member", "archive.remove")?.to_owned() }.run(s)
}

/// Apply a whole batch before reparsing, so intermediate states never affect the selection.
fn change(s: &mut Session, cmd: &str, label: &str, changes: impl IntoIterator<Item = MemberChange>) -> Result<Value> {
    s.edit(label, |d| {
        let mut reparse = false;
        for MemberChange { member, body: data } in changes {
            let member = member.as_str();
            match data {
                Some(bytes) => d.archive.set(member, bytes, now_secs())?,
                None if member == "index.html" => return Err(bad(cmd, "index.html cannot be removed; a deck needs its page")),
                None => {
                    d.archive.remove(member).ok_or_else(|| bad(cmd, format!("{member} is not in the archive")))?;
                }
            }
            reparse |= matches!(member, "text.json" | "stage.json" | "app.js" | "src/main.js" | "package.json");
        }
        if reparse {
            d.reparse();
        }
        Ok(())
    })?;
    s.push_request(crate::Request::Reload);
    Ok(Value::Null)
}

#[derive(serde::Deserialize)]
struct FileChange<'a> {
    member: &'a str,
    #[serde(default)]
    remove: bool,
    from: Option<&'a str>,
    base64: Option<&'a str>,
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let expected = p
        .get("expected")
        .map(<crate::EditContext as serde::Deserialize>::deserialize)
        .transpose()
        .map_err(|e| bad("archive.apply", format!("expected: {e}")))?;
    if let Some(context) = expected {
        s.require_context(context)?;
    }
    let files = p.get("files").and_then(Value::as_array).ok_or_else(|| bad("archive.apply", "give `files`"))?;
    let mut changes = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let FileChange { member, remove, from, base64 } =
            <FileChange as serde::Deserialize>::deserialize(f).map_err(|e| bad("archive.apply", format!("files[{i}]: {e}")))?;
        let data = match (remove, from, base64) {
            (true, None, None) => None,
            (false, None, None) if f.get("from").is_none() && f.get("base64").is_none() => Some(Vec::new()),
            (false, Some(path), None) => Some(io::read_file(path).map_err(EngineError::Other)?),
            (false, None, Some(body)) => Some(base64_decode(body).ok_or_else(|| bad("archive.apply", format!("files[{i}].base64 is invalid")))?),
            _ => return Err(bad("archive.apply", format!("files[{i}] must specify one of remove, from or base64"))),
        };
        changes.push(MemberChange { member: member.to_owned(), body: data });
    }
    ArchiveOperation::Apply { files: changes, expected }.run(s)
}

fn extract(s: &mut Session, p: &Value) -> Result<Value> {
    ArchiveOperation::Extract { member: str_of(p, "member", "archive.extract")?.to_owned(), to: str_of(p, "to", "archive.extract")?.to_owned() }
        .run(s)
}

/// Open an AutoRecover copy as an unsaved deck: Save goes back to where the deck was saved from,
/// or asks for a path when it never was. The copy is adopted until save or discard, so this needs the
/// authority to delete it and its note, and takes nothing that is not a recovery copy.
fn recover(s: &mut Session, p: &Value) -> Result<Value> {
    recover_path(s, str_of(p, "file", "file.recover")?, super::str_param(p, "original"))
}

fn recover_path(s: &mut Session, file: &str, original: Option<&str>) -> Result<Value> {
    let entry = recovery_entry(s, file)?;
    let mut doc = load(file)?;
    doc.revision += 1;
    doc.path = original.map(str::to_owned);
    doc.imported = doc.path.is_none();
    doc.title = entry.title.trim_end_matches(" (imported)").to_owned();
    doc.disk_stamp = doc.path.as_deref().and_then(|path| original_stamp(&entry, path));
    doc.archive.source = doc.path.as_ref().map(std::path::PathBuf::from);
    s.recovery.adopt(doc.uid, entry);
    let i = s.add_document(doc);
    Ok(summary(s, i))
}

/// The note beside the recovery copy at `file`, once it is certain both may be removed.
fn recovery_entry(s: &Session, file: &str) -> Result<crate::recovery::Entry> {
    let lys = Path::new(file);
    let note = lys.with_extension("json");
    file_access::check_write_path(lys).map_err(EngineError::Other)?;
    file_access::check_write_path(&note).map_err(EngineError::Other)?;
    let refuse = || bad("file.recover", format!("{file} is not a recovery copy"));
    let bytes = io::read_file(&note.to_string_lossy()).map_err(|_| refuse())?;
    let entry: crate::recovery::Entry = serde_json::from_slice(&bytes).map_err(|_| refuse())?;
    let real = |p: &Path| io::canonical(&p.to_string_lossy());
    let in_folder = s.recovery.dir.as_deref().is_none_or(|dir| lys.parent().is_some_and(|p| real(p) == real(dir)));
    if !file.ends_with(".lys")
        || real(&entry.file) != real(lys)
        || !in_folder
        || real(&entry.file.with_extension("json")) != real(&note)
        || entry.bytes.is_some_and(|len| io::file_stamp(file).is_none_or(|(n, _)| n != len))
    {
        return Err(refuse());
    }
    Ok(entry)
}

/// What the deck at `original` looked like when the copy was taken. A stamp nothing matches makes
/// Save ask before it writes over a file that has changed since, or one the copy was not made from.
fn original_stamp(entry: &crate::recovery::Entry, original: &str) -> Option<(u64, std::time::SystemTime)> {
    let changed = Some((u64::MAX, std::time::UNIX_EPOCH));
    if entry.original.as_deref() != Some(original) {
        return changed;
    }
    if entry.stamp.is_some() {
        return entry.stamp;
    }
    // A note from before stamps were recorded: unchanged if the file is older than the copy.
    let now = io::file_stamp(original)?;
    let older = now.1.duration_since(std::time::UNIX_EPOCH).is_ok_and(|t| t.as_secs() <= entry.written);
    if older { Some(now) } else { changed }
}
