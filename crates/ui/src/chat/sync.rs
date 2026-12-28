//! Staged workspace unpacking, deck file access, three-way conflict detection and archive sync.

use super::{Chat, Line};
use crate::agent::Agent;
use crate::app::LythosApp;
use serde_json::Value;
use std::path::{Path, PathBuf};

const TEXT_EXT: [&str; 8] = ["js", "mjs", "json", "html", "css", "md", "txt", "svg"];
const MAX_FILE: usize = 1_500_000;
/// Members that are left out of the folder: large vendored code nobody edits.
const SKIP: [&str; 2] = ["lib/three.js", "three.js"];

pub(crate) const GUIDE: &str = include_str!("../deck_guide.md");

pub(super) struct Proposal {
    pub(super) expected: lythos_engine::EditContext,
    pub(super) files: Vec<lythos_engine::cmd::file::MemberChange>,
    pub(super) accepted: Vec<String>,
    pub(super) refused: Vec<(String, Vec<String>)>,
}

fn wanted(member: &str, len: usize) -> bool {
    lythos_archive::validate_path(member).is_ok()
        && !member.contains(':')
        // No hidden files: a deck must not bring settings or hooks for the agent with it.
        && !member.split('/').any(|c| c.starts_with('.'))
        && !SKIP.contains(&member)
        && len <= MAX_FILE
        && Path::new(member).extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_EXT.contains(&e))
}

pub(crate) fn private_workspace() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.prefix("lythos-chat-").tempdir()
}

fn walk(root: &Path, at: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    if at.is_symlink() {
        return Err(std::io::Error::other("The staged directory cannot be a link."));
    }
    for e in std::fs::read_dir(at)? {
        let e = e?;
        let p = e.path();
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(root, &p, out)?;
        } else if ft.is_file() {
            let rel = p.strip_prefix(root).map_err(std::io::Error::other)?;
            let name = rel.to_str().ok_or_else(|| std::io::Error::other("Invalid staged filename"))?;
            out.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
        } else {
            return Err(std::io::Error::other(format!("Cannot use staged link or special file {}", p.display())));
        }
    }
    Ok(())
}

/// Adding or refreshing a single file must respect the same spelling as the
/// initial unpack. A successful lookup alone can also mean a filesystem alias.
fn staged_path(root: &Path, member: &str) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if root.is_symlink() {
        return Err(Error::other("The staged directory cannot be a link."));
    }
    let mut path = root.to_path_buf();
    for part in member.split('/') {
        let child = path.join(part);
        match std::fs::symlink_metadata(&child) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(root.join(member)),
            Err(e) => return Err(e),
            Ok(meta) if meta.is_symlink() => return Err(Error::other("Deck members cannot be links.")),
            Ok(_) => {}
        }
        let mut entries = std::fs::read_dir(&path)?;
        if !entries.any(|entry| entry.is_ok_and(|e| e.file_name() == part)) {
            return Err(Error::other(format!("{member} conflicts with an existing staged path.")));
        }
        path = child;
    }
    Ok(path)
}

fn write_staged(path: &Path, bytes: &[u8], replace: bool) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| std::io::Error::other("Missing staging directory"))?;
    std::fs::create_dir_all(parent)?;
    // Never truncate a staged file through a hard link.
    let mut next = tempfile::NamedTempFile::new_in(parent)?;
    std::io::Write::write_all(&mut next, bytes)?;
    if replace {
        next.persist(path).map_err(|e| e.error)?;
    } else {
        next.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

impl Chat {
    pub(super) fn unpack(&mut self, d: &lythos_engine::DocState) -> std::io::Result<PathBuf> {
        let guide = (self.agent != Agent::Gemini && !d.archive().contains("AGENTS.md"))
            .then_some(("AGENTS.md", GUIDE.as_bytes()));
        let members = || d.archive().iter().filter(|(member, e)| wanted(member, e.bytes.len()));
        let root = self.root()?;
        let dir = root.join("deck");
        let staged = lythos_archive::convert::stage_members(
            root,
            members().map(|(name, e)| (name, e.bytes.as_ref())).chain(guide),
        )?;
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::rename(staged.path(), &dir)?;
        self.baseline = members().map(|(name, e)| (name.to_owned(), (d.revision(), e.clone()))).collect();
        self.dir = Some(dir.clone());
        Ok(dir)
    }

    pub(crate) fn deck_file(&self, op: &str, args: &Value) -> Result<String, String> {
        let dir = self.dir.as_deref().ok_or("No deck folder.")?;
        if op == "list_deck_files" {
            let mut files = Vec::new();
            walk(dir, dir, &mut files).map_err(|e| e.to_string())?;
            files.retain(|m| wanted(m, 0) && m != "AGENTS.md");
            files.sort();
            return Ok(files.join("\n"));
        }
        let member = args["member"].as_str().ok_or("Give a deck member.")?;
        if !wanted(member, 0) || member.eq_ignore_ascii_case("AGENTS.md") {
            return Err("Use an editable relative deck member.".into());
        }
        let path = staged_path(dir, member).map_err(|e| e.to_string())?;
        let read = || std::fs::read_to_string(&path).map_err(|e| e.to_string());
        if op == "read_deck_file" {
            return read();
        }
        let content = args["content"].as_str().ok_or("Give the new content.")?;
        let next = if let Some(find) = args.get("find") {
            let needle = find.as_str().filter(|s| !s.is_empty()).ok_or("Give a nonempty search fragment.")?;
            let old = read()?;
            if old.matches(needle).count() != 1 {
                return Err("The fragment must occur exactly once. Read the file again.".into());
            }
            old.replacen(needle, content, 1)
        } else {
            content.to_owned()
        };
        if next.len() > MAX_FILE || next.contains('\0') {
            return Err("Expected a text file of at most 1.5 MB.".into());
        }
        let replace = path.try_exists().map_err(|e| e.to_string())?;
        write_staged(&path, next.as_bytes(), replace).map_err(|e| e.to_string())?;
        Ok("Staged. Check the result with a slide tool.".into())
    }

    /// Read each staged member once. A failed scan must never imply deletion.
    pub(super) fn proposal(&self, d: &lythos_engine::DocState) -> Result<Proposal, String> {
        let dir = self.dir.as_deref().ok_or("No staged files.")?;
        if Some(d.uid) != self.uid {
            return Err("Switch back to the deck being edited.".into());
        }
        let mut found = Vec::new();
        walk(dir, dir, &mut found).map_err(|e| format!("Cannot scan staged files: {e}"))?;
        let mut names: std::collections::BTreeSet<_> =
            found.into_iter().filter(|m| wanted(m, 0) && !m.eq_ignore_ascii_case("AGENTS.md")).collect();
        let mut changes = Vec::new();
        for name in &names {
            let path = dir.join(name);
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("Cannot read {name}: {e}"))?;
            if bytes.len() > MAX_FILE || std::str::from_utf8(&bytes).is_err() {
                return Err(format!("{name} must be UTF-8 text of at most 1.5 MB."));
            }
            changes.push((name.clone(), Some(bytes)));
        }
        for name in self.baseline.keys() {
            if !names.remove(name) && !name.eq_ignore_ascii_case("AGENTS.md") {
                changes.push((name.clone(), None));
            }
        }
        let mut batch = Proposal { expected: d.context(), files: vec![], accepted: vec![], refused: vec![] };
        for (name, bytes) in changes {
            let base = self.baseline.get(&name).map(|(_, e)| e.bytes.as_ref());
            let live = d.archive().get(&name).map(|e| e.bytes.as_ref());
            let proposed = bytes.as_deref();
            if proposed == base {
                continue;
            }
            if live != base && live != proposed {
                return Err(format!(
                    "Conflict in {name}. Both versions were kept. Compare the deck with {} and retry or discard.",
                    dir.join(&name).display()
                ));
            }
            if proposed != live {
                if let Some(body) = proposed {
                    if name == "stage.json" {
                        lythos_model::StageData::parse(std::str::from_utf8(body).map_err(|e| e.to_string())?)
                            .map_err(|e| e.to_string())?;
                    }
                    let wrong = lythos_engine::guard::file_problems(&name, live.unwrap_or_default(), body);
                    if !wrong.is_empty() {
                        batch.refused.push((name, wrong));
                        continue;
                    }
                } else if name == "index.html" {
                    return Err("The staged deck is missing index.html.".into());
                }
                batch.files.push(lythos_engine::cmd::file::MemberChange { member: name.clone(), body: bytes });
            }
            batch.accepted.push(name);
        }
        Ok(batch)
    }
}

impl LythosApp {
    fn chat_proposal(&mut self) -> Result<Proposal, String> {
        if self.session.active().map(|d| d.uid) != self.chat.uid {
            return Err("The open deck changed.".into());
        }
        if !self.commit_drafts() {
            return Err("Resolve the unsaved text before applying file changes.".into());
        }
        let d = self.session.synced_doc().map_err(|e| e.to_string())?;
        self.chat.proposal(d)
    }

    #[cfg(test)]
    pub(super) fn chat_problems(&mut self) -> Vec<(String, Vec<String>)> {
        self.chat_proposal().map(|p| p.refused).unwrap_or_else(|e| vec![("deck".to_owned(), vec![e])])
    }

    pub(super) fn chat_check(&mut self) -> Option<String> {
        if let Some(audit) = self.chat.audit.take() {
            return Some(audit);
        }
        let wrong: Vec<String> = self.chat_proposal().ok()?.refused.into_iter().flat_map(|(_, w)| w).collect();
        if wrong.is_empty() || self.chat.sent_back >= 3 {
            return None;
        }
        self.chat.sent_back += 1;
        Some(format!(
            "Lythos will not take these changes. Put them right in your folder, keeping the animation and moving any words into blocks or labels:\n- {}",
            wrong.join("\n- ")
        ))
    }

    /// Pre-tool flush, explicit sync and turn completion commit the same checked bytes.
    fn apply_proposal(&mut self) -> Result<(usize, Vec<String>), String> {
        let batch = self.chat_proposal()?;
        let count = batch.files.len();
        if count != 0 {
            self.end_edit();
            self.finish_edit();
            self.session
                .execute_archive(
                    batch.expected,
                    lythos_engine::cmd::file::ArchiveOperation::Apply {
                        files: batch.files,
                        expected: Some(batch.expected),
                    },
                )
                .map_err(|e| e.to_string())?;
        }
        let d = self.session.doc().map_err(|e| e.to_string())?;
        for name in batch.accepted {
            if let Some(e) = d.archive().get(&name) {
                self.chat.baseline.insert(name, (d.revision(), e.clone()));
            } else {
                self.chat.baseline.remove(&name);
            }
        }
        self.chat.applied += count;
        Ok((count, batch.refused.into_iter().flat_map(|(_, reasons)| reasons).collect()))
    }

    pub(crate) fn chat_sync(&mut self) -> (usize, Vec<String>) {
        match self.apply_proposal() {
            Ok((count, mut refused)) => {
                self.chat.conflict = self.refresh_files().err();
                if let Some(e) = &self.chat.conflict {
                    refused.push(e.clone());
                }
                (count, refused)
            }
            Err(e) => {
                self.chat.conflict = Some(e.clone());
                (0, vec![e])
            }
        }
    }

    pub(crate) fn chat_flush(&mut self) -> Result<(), String> {
        if self.chat.dir.is_some() {
            self.chat_sync();
            if let Some(e) = self.chat.conflict.clone() {
                return Err(e);
            }
        }
        if !self.commit_drafts() {
            return Err("Resolve the pending text edit first.".into());
        }
        self.end_edit();
        self.finish_edit();
        Ok(())
    }

    pub(crate) fn chat_refresh(&mut self) {
        if let Err(e) = self.refresh_files() {
            self.chat.conflict = Some(e);
        }
    }

    fn refresh_files(&mut self) -> Result<(), String> {
        let uid = self.chat.uid;
        let Some(dir) = self.chat.dir.clone() else {
            return Ok(());
        };
        if !self.session.active().is_some_and(|d| Some(d.uid) == uid) {
            return Ok(());
        }
        let d = self.session.synced_doc().map_err(|e| e.to_string())?;
        let mut members: std::collections::BTreeSet<String> = self.chat.baseline.keys().cloned().collect();
        members.extend(
            d.archive().iter().filter(|(name, e)| wanted(name, e.bytes.len())).map(|(name, _)| name.to_owned()),
        );
        for member in members {
            let live = d.archive().get(&member);
            if member.eq_ignore_ascii_case("AGENTS.md") || live.is_some_and(|e| !wanted(&member, e.bytes.len())) {
                continue;
            }
            let base = self.chat.baseline.get(&member).map(|(_, e)| &e.bytes);
            if base == live.map(|e| &e.bytes) {
                continue;
            }
            let err = |e: std::io::Error| format!("Cannot refresh {member}. {e}");
            let path = staged_path(&dir, &member).map_err(err)?;
            // A deletion or an independent write in scratch belongs to the agent.
            match (base, path.try_exists().map_err(err)?) {
                (Some(old), true)
                    if std::fs::metadata(&path).map_err(err)?.len() == old.len() as u64
                        && std::fs::read(&path).map_err(err)? == *old => {}
                (None, false) => {}
                _ => continue,
            }
            if let Some(e) = live {
                write_staged(&path, &e.bytes, base.is_some()).map_err(err)?;
                self.chat.baseline.insert(member, (d.revision(), e.clone()));
            } else {
                std::fs::remove_file(&path).map_err(err)?;
                self.chat.baseline.remove(&member);
            }
        }
        Ok(())
    }

    pub(super) fn chat_import(&mut self) {
        // The reply was about one deck; if another is in front now, its files must not go there.
        if self.session.active().map(|d| d.uid) != self.chat.uid {
            self.chat.log.push(Line::Error(
                "The open deck changed during the reply, so its file changes were not applied.".into(),
            ));
            return;
        }
        let (_, refused) = self.chat_sync();
        if !refused.is_empty() {
            self.chat.log.push(Line::Error(refused.join("\n")));
            self.chat.stick = true;
        }
        let ok = self.chat.conflict.is_none();
        // Changes made through the deck tools are not file changes, so there is nothing to say.
        let applied = std::mem::take(&mut self.chat.applied);
        let note = match (applied, ok) {
            (_, false) => "The file changes could not be applied, so they were left out.".to_owned(),
            (0, _) => return,
            (1, _) => "Applied 1 file change. Undo reverts it.".to_owned(),
            (n, _) => format!("Applied {n} file changes. Undo reverts them."),
        };
        self.chat.log.push(Line::Note(note));
        self.chat.stick = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NullStage, Services};
    use serde_json::json;

    fn staged() -> (LythosApp, PathBuf) {
        let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
        app.run("file.new", json!({})).unwrap();
        let d = app.session.doc().unwrap();
        app.chat.uid = Some(d.uid);
        let dir = app.chat.unpack(d).unwrap();
        (app, dir)
    }

    #[test]
    fn conflicting_members_leave_the_previous_chat_workspace_intact() {
        let (mut app, dir) = staged();
        let original = std::fs::read(dir.join("text.json")).unwrap();
        let revision = app.chat.baseline["text.json"].0;
        for member in ["image.svg", "image.svg/name.txt"] {
            app.run("archive.add", json!({"member":member})).unwrap();
        }
        assert!(app.chat.unpack(app.session.doc().unwrap()).is_err());
        assert_eq!(std::fs::read(dir.join("text.json")).unwrap(), original);
        assert_eq!(app.chat.baseline["text.json"].0, revision);
    }

    #[test]
    fn staged_file_tools_preserve_distinct_names_and_reject_aliases() {
        let (app, dir) = staged();
        let write =
            |name, content| app.chat.deck_file("write_deck_file", &json!({"member":name,"content":content}));
        write("art/Logo.svg", "first").unwrap();
        let alias = dir.join("art/logo.svg").exists();
        assert_eq!(write("art/logo.svg", "second").is_err(), alias);
        assert_eq!(std::fs::read(dir.join("art/Logo.svg")).unwrap(), b"first");
        if !alias {
            assert_eq!(std::fs::read(dir.join("art/logo.svg")).unwrap(), b"second");
        }
        assert!(write("art//Logo.svg", "invalid").is_err());
        let copy = dir.join("backup.svg");
        std::fs::hard_link(dir.join("art/Logo.svg"), &copy).unwrap();
        write("art/Logo.svg", "updated").unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), b"first");
    }

    #[test]
    fn only_safe_text_members_are_unpacked() {
        assert!(wanted("scenes/a.js", 10));
        assert!(wanted("text.json", 10));
        assert!(!wanted("../x.js", 10));
        assert!(!wanted("/etc/x.js", 10));
        assert!(!wanted("lib/three.js", 10));
        assert!(!wanted(".lythos/thumb-0.jpg", 10));
        assert!(!wanted("fonts/a.woff2", 10));
        assert!(!wanted("big.js", MAX_FILE + 1));
    }

    #[test]
    fn refusing_sidebar_markup_preserves_the_authors_redo_and_pending_effects() {
        let (mut app, _) = staged();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Author"})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        let before = app.session.doc().unwrap().clone();
        let requests = app.session.pending_requests().to_vec();
        let response = app.mcp_call(&json!({"name":"run_command","arguments":{"command":"block.text",
            "params":{"slide":0,"block":0,"html":"<span style='color:red'>Agent</span>"}}}));
        assert_eq!(response["isError"], true, "{response}");
        let d = app.session.doc().unwrap();
        assert_eq!(d.text(), before.text());
        assert_eq!(d.selection, before.selection);
        assert_eq!(d.context(), before.context());
        assert_eq!(d.history().undo.len(), before.history().undo.len());
        assert_eq!(d.history().redo.len(), 1);
        assert_eq!(app.session.pending_requests(), requests);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("Author"));
    }

    #[test]
    fn untouched_scratch_follows_manual_add_remove_and_undo() {
        let (mut app, dir) = staged();
        app.run("archive.add", json!({"member":"manual.txt","base64":"YWJj"})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        let path = dir.join("manual.txt");
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert!(!path.exists());
        assert!(!app.chat.baseline.contains_key("manual.txt"));
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
    }

    #[test]
    fn conflicting_changes_never_partially_apply_and_retry_is_one_step() {
        let (mut app, dir) = staged();
        let path = dir.join("text.json");
        let base = std::fs::read_to_string(&path).unwrap();
        let proposal = base.replace("Untitled", "Agent");
        std::fs::write(&path, &proposal).unwrap();
        std::fs::write(dir.join("added.txt"), "independent").unwrap();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
        assert!(app.chat_flush().unwrap_err().contains("Conflict in text.json"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), proposal);
        let d = app.session.doc().unwrap();
        assert_eq!(d.block(0, 0).unwrap().title.as_deref(), Some("Manual"));
        assert!(!d.archive().contains("added.txt"));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (2, vec![]));
        assert_eq!(app.chat_sync(), (0, vec![]));
        app.run("edit.undo", json!({})).unwrap();
        let d = app.session.doc().unwrap();
        assert!(!d.archive().contains("added.txt"));
        assert_eq!(d.block(0, 0).unwrap().title.as_deref(), Some("Untitled"));
    }

    #[test]
    fn deletes_creations_wrong_tab_and_failed_scans_do_not_overwrite_the_deck() {
        for member in ["text.json", "new.txt"] {
            let (mut app, dir) = staged();
            if member == "text.json" {
                std::fs::remove_file(dir.join(member)).unwrap();
                app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
            } else {
                std::fs::write(dir.join(member), "Agent").unwrap();
                app.run("archive.add", json!({"member":member})).unwrap();
            }
            let before = app.session.doc().unwrap().context();
            assert!(app.chat_flush().is_err());
            std::fs::rename(&dir, dir.with_file_name("away")).unwrap();
            assert!(app.chat_flush().unwrap_err().contains("scan"));
            assert_eq!(app.session.doc().unwrap().context(), before);
            app.run("file.new", json!({})).unwrap();
            assert!(app.chat_flush().is_err());
            assert!(!app.session.doc().unwrap().is_dirty());
        }
    }

    #[test]
    fn independent_files_and_identical_changes_converge_without_extra_history() {
        let (mut app, dir) = staged();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
        std::fs::write(dir.join("new.txt"), "a").unwrap();
        assert_eq!(app.chat_sync(), (1, vec![]));
        assert!(std::fs::read_to_string(dir.join("text.json")).unwrap().contains("Manual"));
        app.run("archive.replace", json!({"member":"new.txt","base64":"Yg=="})).unwrap();
        std::fs::write(dir.join("new.txt"), "b").unwrap();
        let before = app.session.doc().unwrap().context();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert_eq!(app.session.doc().unwrap().context(), before);
    }

    #[test]
    fn chat_typesets_before_editing_and_never_uses_the_equation_panel() {
        let (mut app, _) = staged();
        app.logic(&egui::Context::default());
        let before = app.session.doc().unwrap().context();
        let begin = json!({"name":"_eq_begin","arguments":{"slide":0,"tex":"x"}});
        let request = app.mcp_call(&begin);
        assert_eq!(app.session.doc().unwrap().context(), before, "a request cannot insert a placeholder");
        let id = request["texId"].as_u64().unwrap();
        let finish = |id| json!({"name":"_eq_end","arguments":{"texId":id,"slide":0,"tex":"x"}});
        let result = |id, outcome| crate::bridge::TexResult { id, outcome, ms: 1.0, pos: None, len: 0 };
        assert!(app.eq.latex.is_none());
        assert!(app.mcp_call(&finish(id)).is_null());
        app.on_tex_result(result(id, Err("bad input".into())));
        assert_eq!(app.mcp_call(&finish(id))["isError"], true);
        assert_eq!(app.session.doc().unwrap().context(), before);

        let id = app.mcp_call(&begin)["texId"].as_u64().unwrap();
        app.on_tex_result(result(id, Ok("<i>x</i>".into())));
        let reply = app.mcp_call(&finish(id));
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(app.mcp_call(&finish(id))["isError"], true);
        let s = app.session.doc().unwrap().slide(0).unwrap();
        let block = s.blocks.iter().position(|b| b.tex.as_deref() == Some("x")).unwrap();
        app.chat_refresh();
        let edit = json!({"name":"_eq_begin","arguments":{"slide":0,"block":block,"tex":"y"}});
        let finish = |id| json!({"name":"_eq_end","arguments":{"texId":id,"slide":0,"block":block,"tex":"y"}});
        let id = app.mcp_call(&edit)["texId"].as_u64().unwrap();
        app.on_tex_result(result(id, Ok("<i>y</i>".into())));
        let edited = app.mcp_call(&finish(id));
        assert_eq!(edited["isError"], false, "{edited}");
        let b = app.session.block(0, block).unwrap();
        assert_eq!(b.tex.as_deref(), Some("y"));
        assert!(b.html.as_ref().unwrap().contains("<i>y</i>"));

        app.chat_refresh();
        let id = app.mcp_call(&edit)["texId"].as_u64().unwrap();
        app.on_tex_result(result(id, Ok("<i>y</i>".into())));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.mcp_call(&finish(id))["isError"], true, "late reply after undo");
        assert_eq!(app.session.block(0, block).unwrap().tex.as_deref(), Some("x"));
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.doc().unwrap().slide(0).unwrap().blocks.iter().all(|b| b.tex.is_none()));
    }

    #[test]
    fn inserting_before_the_open_equation_keeps_the_panel_on_its_original_block() {
        let (mut app, _) = staged();
        app.logic(&egui::Context::default());
        let b = app.run("insert.equation", json!({"slide":0})).unwrap()["block"].as_u64().unwrap() as usize;
        app.open_latex(0, b);
        app.run("select.set", json!({"targets":[{"kind":"block","slide":0,"block":0}]})).unwrap();
        app.chat_refresh();
        let request = app.mcp_call(&json!({"name":"_eq_begin","arguments":{"slide":0,"tex":"x"}}));
        let id = request["texId"].as_u64().unwrap();
        app.on_tex_result(crate::bridge::TexResult { id, outcome: Ok("x".into()), ms: 1.0, pos: None, len: 0 });
        let insert = json!({"name":"_eq_end","arguments":{"texId":id,"slide":0,"tex":"x"}});
        assert_eq!(app.mcp_call(&insert)["isError"], false);
        let panel = app.eq.latex.as_mut().unwrap();
        assert_eq!(panel.block, b + 1);
        panel.source = "y".into();
        app.close_latex();
        assert_eq!(app.session.block(0, b + 1).unwrap().tex.as_deref(), Some("y"));
        assert_eq!(app.session.block(0, 1).unwrap().tex.as_deref(), Some("x"));
    }

    #[test]
    fn framing_matches_origin_lens_request_and_page() {
        let (mut app, _) = staged();
        let ctx = egui::Context::default();
        app.logic(&ctx);
        let uid = app.session.doc().unwrap().uid;
        app.session.stage_ready(
            uid,
            vec![lythos_engine::ShotInfo {
                key: "intro".into(),
                show: vec!["studio".into()],
                ..Default::default()
            }],
            3,
            vec![],
        );
        app.run("camera.path", json!({"keys":[{"t":0,"pos":[0,0,50],"target":[0,0,0]}],"fov":20,"shiftY":0.2}))
            .unwrap();
        app.frame_subject();
        let old = app.scene.next;
        let ask = app.mcp_call(&json!({"name":"_frame_ask","arguments":{}}));
        let id = ask["frameId"].as_u64().unwrap();
        let apply = json!({"name":"_frame_apply","arguments":{"frameId":id,"shift":0,"push":0,"dir":[0,0,1]}});
        let revision = app.session.doc().unwrap().revision();
        app.on_cam_framed(id, vec![lythos_engine::camera::Sphere { c: [0.0; 3], r: 1.0 }]);
        app.on_cam_framed(old, vec![lythos_engine::camera::Sphere { c: [42.0; 3], r: 1.0 }]);
        assert_eq!(app.mcp_call(&apply)["isError"], false);
        assert_eq!(app.mcp_call(&apply)["isError"], true);
        let d = app.session.doc().unwrap();
        assert_eq!(d.revision(), revision + 1);
        let shot = &d.stage().unwrap().shots.as_ref().unwrap()["intro"];
        let cam = shot.cam.as_ref().unwrap();
        assert_eq!(cam.fov, Some(20.0));
        assert_eq!(shot.shift_y, Some(0.0));
        let z = cam.keys.as_ref().unwrap()[0].pos[2];
        assert!((1.0 / (z * 10.0_f64.to_radians().tan()) - 0.818).abs() < 0.001);
        app.frame_subject();
        let late = app.scene.next;
        app.run("file.new", json!({})).unwrap();
        app.logic(&ctx);
        app.on_cam_framed(late, vec![lythos_engine::camera::Sphere { c: [1.0; 3], r: 1.0 }]);
        assert!(!app.session.doc().unwrap().is_dirty());
    }
}
