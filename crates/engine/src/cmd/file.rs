//! File and archive commands.

use std::path::Path;

use lythos_archive::{Archive, convert};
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

/// File > New: one of the templates shipped in lythos-web, or `{from: path}`, which keeps that deck's
/// engine and scenes and replaces its slides with one title slide.
fn new(s: &mut Session, p: &Value) -> Result<Value> {
    let now = now_secs();
    let title_slide = json!({ "slide": 1, "layout": "ct", "blocks": [{ "title": "Untitled" }] });
    let archive = match p.get("template") {
        None | Some(Value::Null) => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Value::String(t)) if t == "blank" => from_theme(&lythos_web::THEMES[0], now)?,
        Some(Value::String(t)) => from_theme(lythos_web::theme(t).ok_or_else(|| bad("file.new", "no such template"))?, now)?,
        Some(Value::Object(o)) => {
            let from = o.get("from").and_then(Value::as_str).ok_or_else(|| bad("file.new", "`template.from` is the path of a deck"))?;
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
        Some(_) => return Err(bad("file.new", "`template` is the name of a template, or {from: path}")),
    };
    let title = s.next_untitled();
    let mut doc = DocState::new(archive, Default::default(), None, title, false);
    // One slide over a deck's many scenes is the point of "New from a deck".
    doc.card_check = p.get("template").is_none_or(|t| !t.is_object());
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
    let doc = load(str_of(p, "path", "file.open")?)?;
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
    let d = s.active.and_then(|i| s.docs.get_mut(i)).ok_or(EngineError::NoDocument)?;
    let target = match p.get("path").and_then(Value::as_str) {
        Some(t) => t.to_owned(),
        None => match (&d.path, d.imported) {
            (Some(path), false) => path.clone(),
            _ => return Err(bad("file.save", "this deck has no .lys path yet; give `path`")),
        },
    };
    if !target.to_ascii_lowercase().ends_with(".lys") {
        return Err(bad("file.save", "the path must end in .lys"));
    }
    file_access::check_write(&target).map_err(EngineError::Other)?;
    if s.recovery.owns_path(&target) {
        return Err(bad("file.save", "choose a destination outside the active recovery copies"));
    }
    // Someone else (a second window, a script, a sync tool) changed this very file since it was
    // read or last written here: say so rather than overwrite their work.
    let same_file = d.path.as_deref().is_some_and(|p| io::canonical(p) == io::canonical(&target));
    if same_file
        && !p.get("overwrite").and_then(Value::as_bool).unwrap_or(false)
        && let (Some(was), Some(now)) = (d.disk_stamp, io::file_stamp(&target))
        && was != now
    {
        return Err(EngineError::DiskConflict);
    }
    let now = now_secs();
    let uid = d.uid;
    let cache = s.thumbs.get(&uid);
    d.sync_models()?;
    // Save-only changes must not leak back into the open deck when the write fails.
    let before = d.archive.clone();
    let mut write = || -> Result<()> {
        // Runtime upgrades belong to edits that require them. A routine save
        // must also leave a deck's own equation assets alone.
        if d.is_dirty() {
            super::equation::prune_katex(d)?;
        }
        if let Some(cache) = cache {
            crate::thumbs::store(d, cache, now)?;
        }
        Ok(d.archive.save(Path::new(&target), now)?)
    };
    if let Err(error) = write() {
        d.archive = before;
        return Err(error);
    }
    d.disk_stamp = io::file_stamp(&target);
    d.archive.mark_saved(now);
    d.archive.source = Some(Path::new(&target).to_owned());
    d.path = Some(target.clone());
    d.imported = false;
    d.saved_revision = d.revision;
    let (files, bytes) = (d.archive.len(), d.archive.total_bytes());
    s.recent.touch(&io::canonical(&target), &d.title(), now);
    s.recovery.forget(uid);
    Ok(json!({ "path": target, "files": files, "bytes": bytes }))
}

fn close(s: &mut Session, _: &Value) -> Result<Value> {
    if let Some(i) = s.active_index() {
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

fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.replace")?;
    let bytes = payload(p, "archive.replace")?.ok_or_else(|| bad("archive.replace", "give `from` or `base64`"))?;
    if !s.doc()?.archive.contains(member) {
        return Err(bad("archive.replace", format!("{member} is not in the archive; use archive.add")));
    }
    change(s, "archive.replace", &format!("Replace {member}"), [(member, Some(bytes))])
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.add")?;
    let bytes = payload(p, "archive.add")?.unwrap_or_default();
    if s.doc()?.archive.contains(member) {
        return Err(bad("archive.add", format!("{member} is already in the archive; use archive.replace")));
    }
    change(s, "archive.add", &format!("Add {member}"), [(member, Some(bytes))])
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.remove")?;
    change(s, "archive.remove", &format!("Remove {member}"), [(member, None)])
}

/// Apply a whole batch before reparsing, so intermediate states never affect the selection.
fn change<'a>(s: &mut Session, cmd: &str, label: &str, changes: impl IntoIterator<Item = (&'a str, Option<Vec<u8>>)>) -> Result<Value> {
    s.edit(label, |d| {
        let mut reparse = false;
        for (member, data) in changes {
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
        changes.push((member, data));
    }
    if expected.is_some_and(|e| s.active().map(DocState::context) != Some(e)) {
        return Err(EngineError::Stale);
    }
    let label = match changes.as_slice() {
        [] => return Ok(json!({ "applied": 0 })),
        [(member, _)] => format!("Change {member}"),
        _ => format!("Change {} files", files.len()),
    };
    change(s, "archive.apply", &label, changes)?;
    Ok(json!({ "applied": files.len() }))
}

fn extract(s: &mut Session, p: &Value) -> Result<Value> {
    let member = str_of(p, "member", "archive.extract")?;
    let to = str_of(p, "to", "archive.extract")?;
    let d = s.doc_mut()?;
    d.sync_models()?;
    let e = d.archive.get(member).ok_or_else(|| bad("archive.extract", format!("{member} is not in the archive")))?;
    io::write_file(to, &e.bytes).map_err(EngineError::Other)?;
    Ok(json!({ "member": member, "to": to, "bytes": e.bytes.len() }))
}

/// Open an AutoRecover copy as an unsaved deck: Save goes back to where the deck was saved from,
/// or asks for a path when it never was. The copy is adopted until save or discard, so this needs the
/// authority to delete it and its note, and takes nothing that is not a recovery copy.
fn recover(s: &mut Session, p: &Value) -> Result<Value> {
    let file = str_of(p, "file", "file.recover")?;
    let entry = recovery_entry(s, file)?;
    let mut doc = load(file)?;
    doc.revision += 1;
    doc.path = p.get("original").and_then(Value::as_str).map(str::to_owned);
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
