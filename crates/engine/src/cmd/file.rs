use std::path::Path;

use lythos_archive::{Archive, convert};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::typed::TypedCommand;
use super::{CommandSpec, Requires, bad, base64_decode, cmd, schema, str_of, typed};
use crate::save::SaveRequest;
use crate::{DocState, EngineError, Result, Session, file_access, io, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("file.new", "New", &["File", "New"], new_schema, new)
            .shortcut("Cmd+N")
            .noundo()
            .requires(Requires::Nothing),
        cmd("file.open", "Open", &["File", "Open"], open_schema, open)
            .shortcut("Cmd+O")
            .noundo()
            .requires(Requires::Nothing),
        cmd("file.save", "Save", &["File", "Save"], || SaveRequest::schema(false), save)
            .shortcut("Cmd+S")
            .noundo(),
        cmd("file.recover", "Recover", &["File"], recover_schema, recover).noundo().requires(Requires::Nothing),
        cmd("file.save_as", "Save As", &["File", "Save As"], || SaveRequest::schema(true), save_as)
            .shortcut("Cmd+Shift+S")
            .noundo(),
        cmd("file.close", "Close", &["File"], close_schema, close).shortcut("Cmd+W").noundo(),
        typed::<DeckTitle>("Page Title", &["File", "Export"]),
        typed::<PageSize>("Page Size", &["Design"]),
        cmd("archive.replace", "Replace member", &["File", "Info"], ArchiveOperation::replace_schema, replace),
        cmd("archive.add", "Add file", &["File", "Info"], ArchiveOperation::add_schema, add),
        cmd("archive.apply", "Apply file changes", &["File", "Info"], ArchiveOperation::apply_schema, apply),
        cmd("archive.remove", "Remove member", &["File", "Info"], ArchiveOperation::remove_schema, remove),
        cmd("archive.extract", "Extract member", &["File", "Info"], ArchiveOperation::extract_schema, extract)
            .noundo(),
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Template {
    Theme(String),
    From { from: String },
}

fn new_schema() -> Value {
    let themes: Vec<_> = lythos_web::THEMES.iter().map(|theme| theme.id).chain(["blank"]).collect();
    let from_deck = schema::obj(json!({ "from": schema::str_() }), &["from"], Value::Null);
    let template = json!({ "oneOf": [{ "enum": themes }, from_deck, { "type": "null" }] });
    schema::obj(json!({ "template": template }), &[], json!([{}, { "template": "harbour" }]))
}

fn open_schema() -> Value {
    schema::obj(json!({ "path": schema::str_() }), &["path"], json!([{ "path": "deck.lys" }]))
}

fn recover_schema() -> Value {
    schema::obj(
        json!({ "file": schema::str_(), "original": { "type": ["string", "null"] } }),
        &["file"],
        json!([{ "file": "backup.lys" }]),
    )
}

fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let template = Option::<Template>::deserialize(&p["template"])
        .map_err(|_| bad("file.new", "`template` is the name of a template, or {from: path}"))?;
    create(s, template.as_ref())
}

fn create(s: &mut Session, template: Option<&Template>) -> Result<Value> {
    let now = now_secs();
    let title_slide = json!({ "slide": 1, "layout": "ct", "blocks": [{ "title": "Untitled" }] });
    let archive = match template {
        None => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Template::Theme(t)) if t == "blank" => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Template::Theme(t)) => {
            from_theme(lythos_web::theme(t).ok_or_else(|| bad("file.new", "no such template"))?, now)?
        }
        Some(Template::From { from }) => {
            let bytes = io::read_file(from).map_err(EngineError::Other)?;
            let (mut a, _) = Archive::from_bytes(&bytes)?;
            if !a.contains("index.html") {
                return Err(lythos_archive::ArchiveError::NoIndex.into());
            }
            // The slides go; the labels table (the strings the scenes draw) and everything else stay.
            let mut text: serde_json::Map<String, Value> =
                a.get("text.json").and_then(|e| serde_json::from_slice(&e.bytes).ok()).unwrap_or_default();
            text.insert("slides".into(), json!([title_slide]));
            let body = serde_json::to_vec_pretty(&text).map_err(|e| EngineError::Other(e.to_string()))?;
            a.set("text.json", body, now)?;
            a.source = None;
            a
        }
    };
    let title = s.next_untitled();
    let mut doc = DocState::new(archive, Default::default(), None, title, false);
    if matches!(template, Some(Template::From { .. })) {
        // Keep the one title card and the runtime's persisted shot list in sync.
        if doc.level >= lythos_model::Level::Scene {
            super::scene::template_title(&mut doc)?;
            doc.sync_models()?;
        }
        crate::thumbs::store(&mut doc, &Default::default(), now)?;
    }
    Ok(add_document(s, doc))
}

fn from_theme(theme: &lythos_web::Theme, now: u64) -> Result<Archive> {
    let mut a = Archive::default();
    for (name, bytes) in lythos_web::template_files(theme) {
        a.set(name, bytes, now)?;
    }
    Ok(a)
}

fn add_document(s: &mut Session, doc: DocState) -> Value {
    let mut info = super::inspect::summary(&doc);
    info["skipped"] = json!(
        doc.report
            .skipped
            .iter()
            .map(|k| json!({
                "path": k.path, "reason": format!("{:?}", k.reason)
            }))
            .collect::<Vec<_>>()
    );
    info["strippedWrapper"] = json!(doc.report.stripped_wrapper);
    info["index"] = json!(s.add_document(doc));
    info
}

fn open(s: &mut Session, p: &Value) -> Result<Value> {
    open_path(s, str_of(p, "path", "file.open")?)
}

fn open_path(s: &mut Session, path: &str) -> Result<Value> {
    let doc = load(path)?;
    if let Some(path) = &doc.path {
        s.recent.touch(path, &doc.title, now_secs());
    }
    Ok(add_document(s, doc))
}

fn load(path: &str) -> Result<DocState> {
    file_access::check_read(path).map_err(EngineError::Other)?;
    let pth = Path::new(path);
    let mut disk_stamp = None;
    let (mut archive, report, imported) = if pth.is_dir() {
        let (archive, report) = convert::import_folder(pth)?;
        (archive, report, true)
    } else {
        let (bytes, stamp) = io::read_stamped(path).map_err(EngineError::Other)?;
        let ext = pth.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        match ext.as_str() {
            "zip" => {
                let (archive, report) = convert::import_zip(&bytes)?;
                (archive, report, true)
            }
            "html" | "htm" => {
                let members = lythos_export::html::extract(&bytes).ok_or_else(|| {
                    EngineError::Other(
                        "This HTML file was not written by Lythos, so it holds no deck to reopen.".into(),
                    )
                })?;
                let mut archive = Archive::default();
                let now = now_secs();
                for (path, data) in members {
                    archive.set(&path, data, now)?;
                }
                archive.mark_saved(now);
                (archive, Default::default(), true)
            }
            _ => {
                let (archive, report) = Archive::from_bytes(&bytes)?;
                disk_stamp = stamp;
                (archive, report, false)
            }
        }
    };
    if !archive.contains("index.html") {
        return Err(lythos_archive::ArchiveError::NoIndex.into());
    }
    let title = pth.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Deck".into());
    archive.source = Some(pth.to_owned());
    let stored = (!imported).then(|| io::canonical(path));
    let mut doc = DocState::new(archive, report, stored, title, imported);
    doc.disk_stamp = disk_stamp;
    Ok(doc)
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    s.save_now(&SaveRequest::decode(p)?)
}

fn save_as(s: &mut Session, p: &Value) -> Result<Value> {
    str_of(p, "path", "file.save_as")?;
    save(s, p)
}

fn close_schema() -> Value {
    schema::closed(schema::obj(json!({ "discard": schema::bool_() }), &[], json!([{}])))
}

fn close(s: &mut Session, p: &Value) -> Result<Value> {
    let discard = super::optional::<bool>(p, "discard", "file.close")?.unwrap_or(false);
    if let Some(i) = s.active_index() {
        if discard {
            s.discard_document(i)?;
        } else {
            s.close_document(i)?;
        }
    }
    Ok(Value::Null)
}

#[derive(Clone, Debug)]
pub struct DeckTitle {
    title: String,
}

impl DeckTitle {
    pub fn new(raw: &str) -> Result<Self> {
        let title = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() {
            return Err(bad("deck.title", "give a title"));
        }
        Ok(Self { title })
    }
}

impl TypedCommand for DeckTitle {
    const ID: &'static str = "deck.title";

    fn decode(p: &Value) -> Result<Self> {
        Self::new(str_of(p, "title", Self::ID)?)
    }

    fn schema() -> Value {
        schema::obj(
            json!({ "title": { "type": "string", "minLength": 1, "pattern": "\\S" } }),
            &["title"],
            json!([{ "title": "My Talk" }]),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        if s.doc()?.page_title().as_deref() == Some(self.title.as_str()) {
            return Ok(Value::Null);
        }
        s.edit("Page title", |d| d.set_page_title(&self.title))?;
        Ok(Value::Null)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PageSize {
    index: usize,
}

impl PageSize {
    pub fn parse(name: &str) -> Result<Self> {
        let index = crate::PAGE_SIZES
            .iter()
            .position(|p| p.0 == name)
            .ok_or_else(|| bad("deck.page_size", "`size` is \"16:9\", \"16:10\" or \"4:3\""))?;
        Ok(Self { index })
    }
}

impl TypedCommand for PageSize {
    const ID: &'static str = "deck.page_size";

    fn decode(p: &Value) -> Result<Self> {
        Self::parse(str_of(p, "size", Self::ID)?)
    }

    fn schema() -> Value {
        let sizes: Vec<&str> = crate::PAGE_SIZES.iter().map(|entry| entry.0).collect();
        schema::obj(json!({ "size": { "enum": sizes } }), &["size"], json!([{ "size": "16:9" }]))
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        if s.doc()?.page_size() == Some(self.index) {
            return Ok(Value::Null);
        }
        s.edit("Page size", |d| d.set_page_size(self.index))?;
        s.push_request(crate::Request::Reload);
        Ok(Value::Null)
    }
}

pub(super) fn payload(p: &Value, cmd: &str) -> Result<Option<Vec<u8>>> {
    match (super::optional::<&str>(p, "from", cmd)?, super::optional::<&str>(p, "base64", cmd)?) {
        (Some(path), None) => io::read_file(path).map(Some).map_err(EngineError::Other),
        (None, Some(body)) => {
            base64_decode(body).map(Some).ok_or_else(|| bad(cmd, "`base64` is not valid base64"))
        }
        (None, None) => Ok(None),
        _ => Err(bad(cmd, "give either `from` or `base64`")),
    }
}

/// A missing body removes the member. An empty body writes an empty file.
#[derive(Debug)]
pub struct MemberChange {
    pub member: String,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug)]
pub enum ArchiveOperation {
    Add { member: String, bytes: Vec<u8> },
    Replace { member: String, bytes: Vec<u8> },
    Remove { member: String },
    Apply { files: Vec<MemberChange>, expected: Option<crate::EditContext> },
    Extract { member: String, to: String },
}

impl ArchiveOperation {
    fn add_schema() -> Value {
        let mut item = schema::closed(schema::obj(
            json!({ "member": schema::str_(), "from": schema::str_(), "base64": schema::str_() }),
            &["member"],
            json!([{ "member": "notes.txt", "base64": "aGk=" }]),
        ));
        item["not"] = json!({"required": ["from", "base64"]});
        item
    }

    fn replace_schema() -> Value {
        schema::with_any_of(Self::add_schema(), json!([{ "required": ["from"] }, { "required": ["base64"] }]))
    }

    fn remove_schema() -> Value {
        schema::closed(schema::obj(
            json!({ "member": schema::str_() }),
            &["member"],
            json!([{ "member": "notes.txt" }]),
        ))
    }

    fn extract_schema() -> Value {
        schema::obj(
            json!({ "member": schema::str_(), "to": schema::str_() }),
            &["member", "to"],
            json!([{ "member": "index.html", "to": "page.html" }]),
        )
    }

    fn apply_schema() -> Value {
        let mut item = Self::add_schema();
        item["properties"]["remove"] = schema::bool_();
        let remove = json!({"required":["remove"],"properties":{"remove":{"const":true}}});
        let body = json!({"anyOf":[{"required":["from"]},{"required":["base64"]}]});
        item["anyOf"] = json!([remove, body]);
        item["not"] = json!({"anyOf":[{"required":["from","base64"]},{"allOf":[remove, body]}]});
        let expected = schema::closed(schema::obj(
            json!({ "document": schema::index(), "revision": schema::index() }),
            &["document", "revision"],
            Value::Null,
        ));
        schema::closed(schema::obj(
            json!({ "files": { "type": "array", "items": item }, "expected": expected }),
            &["files"],
            json!([{ "files": [{ "member": "notes.txt", "base64": "aGk=" }] }]),
        ))
    }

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
            Self::Remove { member } => {
                change(s, id, &format!("Remove {member}"), [MemberChange { member, body: None }])
            }
            Self::Extract { member, to } => {
                s.check_export_destination(&to)?;
                let d = s.synced_doc()?;
                let e =
                    d.archive.get(&member).ok_or_else(|| bad(id, format!("{member} is not in the archive")))?;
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
fn change(
    s: &mut Session,
    cmd: &str,
    label: &str,
    changes: impl IntoIterator<Item = MemberChange>,
) -> Result<Value> {
    s.edit_step(label, crate::history::EditKind::Archive, |d| {
        let mut reparse = false;
        for MemberChange { member, body: data } in changes {
            let member = member.as_str();
            match data {
                Some(bytes) => d.archive.set(member, bytes, now_secs())?,
                None if member == "index.html" => {
                    return Err(bad(cmd, "index.html cannot be removed; a deck needs its page"));
                }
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

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "archive.apply";
    if let Some(context) = super::optional(p, "expected", CMD)? {
        s.require_context(context)?;
    }
    let files = p["files"].as_array().ok_or_else(|| bad(CMD, "give `files`"))?;
    let mut changes = Vec::with_capacity(files.len());
    for (i, file) in files.iter().enumerate() {
        let member = str_of(file, "member", CMD)?.to_owned();
        let remove = super::optional::<bool>(file, "remove", CMD)?.unwrap_or(false);
        let body = match (remove, file.get("from").is_some() || file.get("base64").is_some()) {
            (true, false) => None,
            (false, true) => payload(file, CMD)?,
            _ => return Err(bad(CMD, format!("files[{i}] must specify exactly one of remove, from or base64"))),
        };
        changes.push(MemberChange { member, body });
    }
    ArchiveOperation::Apply { files: changes, expected: None }.run(s)
}

fn extract(s: &mut Session, p: &Value) -> Result<Value> {
    ArchiveOperation::Extract {
        member: str_of(p, "member", "archive.extract")?.to_owned(),
        to: str_of(p, "to", "archive.extract")?.to_owned(),
    }
    .run(s)
}

/// Open an AutoRecover copy as an unsaved deck: Save goes back to where the deck was saved from,
/// or asks for a path when it never was. The copy is adopted until save or discard, so this needs the
/// authority to delete it and its note, and takes nothing that is not a recovery copy.
fn recover(s: &mut Session, p: &Value) -> Result<Value> {
    let original = super::optional::<Option<&str>>(p, "original", "file.recover")?.flatten();
    recover_path(s, str_of(p, "file", "file.recover")?, original)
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
    Ok(add_document(s, doc))
}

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
