#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod equations;
mod errors;
mod export;
mod fonts;
mod newdeck;
mod recovery;
mod save;
mod scene;
mod stress;
mod typed;

use lythos_engine::file_access::{AutomationRoots, confine};
use lythos_engine::{EngineError, Session};
use serde_json::{Value, json};
use std::path::PathBuf;

fn fixture() -> String {
    format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR"))
}

fn fixture_with(s: &mut Session, change: impl FnOnce(&mut lythos_engine::DocState)) {
    let mut deck = s.doc().unwrap().clone();
    change(&mut deck);
    s.discard_document(s.active_index().unwrap()).unwrap();
    s.add_document(deck);
}

fn opened() -> Session {
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": fixture() })).unwrap();
    s
}

fn member(s: &mut Session, m: &str) -> Value {
    let l = s.execute("archive.list", &json!({})).unwrap();
    l.as_array().unwrap().iter().find(|r| r["path"] == m).cloned().unwrap_or(Value::Null)
}

#[test]
fn opening_the_fixture_reports_what_it_found() {
    let mut s = Session::new();
    let r = s.execute("file.open", &json!({ "path": fixture() })).unwrap();
    assert_eq!(r["files"], 12);
    assert_eq!(r["slides"], 30);
    assert_eq!(r["level"], 3, "src/main.js and package.json are present, so the code level");
    assert!(r["skipped"].as_array().unwrap().is_empty());
    let d = s.execute("inspect.deck", &json!({})).unwrap();
    assert_eq!(d["title"], "free-decompression-v3");
    assert_eq!(d["unsaved"], false);
}

#[test]
fn archive_list_gives_roles_and_states() {
    let mut s = opened();
    assert_eq!(member(&mut s, "text.json")["role"], "Card text");
    assert_eq!(member(&mut s, "app.js")["role"], "Engine · runs when the deck opens");
    assert_eq!(member(&mut s, "hessian.png")["role"], "Texture");
    assert_eq!(member(&mut s, "text.json")["state"], "Original");
}

#[test]
fn save_as_then_reopen_keeps_every_member() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("copy.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let mut s2 = Session::new();
    let r = s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(r["files"], 12);
    assert_eq!(r["slides"], 30);
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(fixture()).unwrap());
}

#[test]
fn editing_makes_the_deck_unsaved_and_save_clears_it() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("t.lys");
    s.execute("archive.add", &json!({ "member": "notes/a.txt", "base64": "aGk=" })).unwrap();
    assert_eq!(s.execute("inspect.deck", &json!({})).unwrap()["unsaved"], true);
    assert_eq!(member(&mut s, "notes/a.txt")["state"], "Added by Lythos");
    s.execute("file.save", &json!({ "path": out })).unwrap();
    assert_eq!(s.execute("inspect.deck", &json!({})).unwrap()["unsaved"], false);
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(member(&mut s2, "notes/a.txt")["size"], 2);
}

#[test]
fn undo_and_redo_restore_the_exact_bytes() {
    let mut s = opened();
    let before = member(&mut s, "README.md");
    s.execute("archive.replace", &json!({ "member": "README.md", "base64": "bmV3" })).unwrap();
    assert_eq!(member(&mut s, "README.md")["size"], 3);
    assert_eq!(member(&mut s, "README.md")["state"], "Modified");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(member(&mut s, "README.md"), before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(member(&mut s, "README.md")["size"], 3);
    let h = s.execute("edit.history", &json!({})).unwrap();
    assert_eq!(h["undo"], json!(["Replace README.md"]));
}

#[test]
fn a_new_edit_clears_redo() {
    let mut s = opened();
    s.execute("archive.add", &json!({ "member": "a.txt" })).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.execute("edit.redo", &json!({})).is_ok());
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("archive.add", &json!({ "member": "b.txt" })).unwrap();
    assert!(matches!(s.execute("edit.redo", &json!({})), Err(EngineError::Disabled(..))));
}

#[test]
fn a_failed_edit_changes_nothing_and_records_no_step() {
    let mut s = opened();
    let e = s.execute("archive.replace", &json!({ "member": "nope.txt", "base64": "aGk=" }));
    assert!(matches!(e, Err(EngineError::BadParams { .. })));
    assert!(matches!(s.execute("edit.undo", &json!({})), Err(EngineError::Disabled(..))));
    assert_eq!(s.execute("inspect.deck", &json!({})).unwrap()["unsaved"], false);
    let e = s.execute("archive.add", &json!({ "member": "../escape.txt" }));
    assert!(e.is_err(), "unsafe member paths are refused");
}

#[test]
fn replacing_text_json_with_bad_json_drops_the_level_and_undo_brings_it_back() {
    let mut s = opened();
    // "{ nope" in base64
    s.execute("archive.replace", &json!({ "member": "text.json", "base64": "eyBub3Bl" })).unwrap();
    let d = s.execute("inspect.deck", &json!({})).unwrap();
    assert_eq!(d["level"], 0);
    assert!(d["textError"].as_str().unwrap().contains("text.json"));
    s.execute("edit.undo", &json!({})).unwrap();
    let d = s.execute("inspect.deck", &json!({})).unwrap();
    assert_eq!(d["level"], 3);
    assert_eq!(d["slides"], 30);
    assert!(d["textError"].is_null());
}

#[test]
fn index_html_cannot_be_removed_but_other_members_can_and_undo_returns_them() {
    let mut s = opened();
    assert!(s.execute("archive.remove", &json!({ "member": "index.html" })).is_err());
    s.execute("archive.remove", &json!({ "member": "levy.png" })).unwrap();
    assert!(member(&mut s, "levy.png").is_null());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!member(&mut s, "levy.png").is_null());
}

#[test]
fn commands_are_disabled_with_a_reason_when_nothing_is_open() {
    let mut s = Session::new();
    for id in ["file.save", "archive.list", "edit.undo"] {
        match s.execute(id, &json!({})) {
            Err(EngineError::Disabled(c, why)) => assert_eq!((c.as_str(), why.is_empty()), (id, false)),
            other => panic!("{id}: {other:?}"),
        }
    }
    assert!(matches!(s.execute("no.such", &json!({})), Err(EngineError::UnknownCommand(_))));
    let info = s.commands();
    assert!(info.iter().any(|c| c.id == "file.open" && c.enabled));
    assert!(info.iter().any(|c| c.id == "file.save" && !c.enabled && c.disabled_reason.is_some()));
}

#[test]
fn save_needs_a_lys_path_for_imported_decks() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened();
    let folder = dir.path().join("talk");
    let a = &s.doc().unwrap().archive();
    lythos_archive::convert::export_folder(a, &folder, false).unwrap();
    let mut s2 = Session::new();
    let r = s2.execute("file.open", &json!({ "path": folder })).unwrap();
    assert_eq!(r["files"], 12);
    assert!(s2.execute("inspect.deck", &json!({})).unwrap()["title"].as_str().unwrap().ends_with("(imported)"));
    assert!(s2.execute("file.save", &json!({})).is_err(), "no .lys path yet");
    assert!(s2.execute("file.save", &json!({ "path": dir.path().join("x.txt") })).is_err(), "must end in .lys");
    s2.execute("file.save", &json!({ "path": dir.path().join("x.lys") })).unwrap();
    assert!(!s2.execute("inspect.deck", &json!({})).unwrap()["title"].as_str().unwrap().contains("imported"));
    let _ = s.execute("file.close", &json!({}));
}

#[test]
fn opening_a_non_deck_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bad.lys");
    std::fs::write(&p, vec![9u8; 4096]).unwrap();
    let mut s = Session::new();
    let e = s.execute("file.open", &json!({ "path": p })).unwrap_err().to_string();
    assert!(e.contains("tar"), "{e}");
    assert!(s.documents().is_empty());
    let g = dir.path().join("gz.lys");
    std::fs::write(&g, [0x1f, 0x8b, 8, 0, 0, 0, 0, 0]).unwrap();
    assert!(s.execute("file.open", &json!({ "path": g })).unwrap_err().to_string().contains("gunzip"));
}

#[test]
fn listing_members_leaves_history_and_the_current_revision_alone() {
    let mut s = opened();
    let before = observe(&s);
    s.execute("archive.list", &json!({})).unwrap();
    assert_eq!(observe(&s), before);
    s.execute("archive.add", &json!({ "member": "j.txt" })).unwrap();
    assert_eq!(s.doc().unwrap().history().undo.len(), 1);
}

#[test]
fn undo_history_is_capped_at_200_steps() {
    let mut s = opened();
    for i in 0..230 {
        s.execute("archive.add", &json!({ "member": format!("f{i}.txt") })).unwrap();
    }
    assert_eq!(s.doc().unwrap().history().undo.len(), 200);
}

#[test]
fn history_shares_the_byte_budget_between_undo_and_redo() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    fixture_with(&mut s, |d| d.set_history_byte_limit(8));
    for i in 0..5 {
        s.execute("archive.add", &json!({"member":format!("{i}.txt"),"base64":"YWJjZGVm"})).unwrap();
    }
    assert_eq!(s.doc().unwrap().history().undo.len(), 5);
    for _ in 0..5 {
        s.undo().unwrap();
        let h = s.doc().unwrap().history();
        assert!(h.undo.iter().chain(&h.redo).map(|e| e.cost).sum::<u64>() <= 8);
        assert!(!h.redo.is_empty());
    }
    s.redo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.archive().contains("0.txt"));
    assert_eq!(doc.history().redo.len(), 0);
}

#[test]
fn pending_text_edits_count_toward_the_undo_byte_budget() {
    let mut s = opened();
    fixture_with(&mut s, |d| d.set_history_byte_limit(1));
    for title in ["First", "Second", "Third"] {
        s.execute("block.text", &json!({"target": {"slide": 6, "block": 1}, "html": title})).unwrap();
    }
    assert_eq!(s.doc().unwrap().history().undo.len(), 1);
    s.undo().unwrap();
    assert_eq!(s.block(6, 1).unwrap().title.as_deref(), Some("Second"));
}

#[test]
fn automation_roots_confine_open_and_extract() {
    let allowed = tempfile::tempdir().unwrap();
    let inside = allowed.path().join("in.lys");
    std::fs::copy(fixture(), &inside).unwrap();
    let roots = AutomationRoots::new(&[allowed.path().to_path_buf()], &[allowed.path().to_path_buf()]).unwrap();
    confine(roots.as_ref(), || {
        let mut s = Session::new();
        assert!(s.execute("file.open", &json!({ "path": fixture() })).is_err(), "outside the read root");
        s.execute("file.open", &json!({ "path": inside })).unwrap();
        let outside: PathBuf = std::env::temp_dir().join("lythos-engine-outside.txt");
        assert!(s.execute("archive.extract", &json!({ "member": "README.md", "to": outside })).is_err());
        s.execute("archive.extract", &json!({ "member": "README.md", "to": allowed.path().join("r.md") }))
            .unwrap();
        assert!(allowed.path().join("r.md").exists());
    });
}

use lythos_engine::{Request, ShotInfo};

fn with_shots() -> (Session, u64) {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    let shots: Vec<ShotInfo> = (0..5)
        .map(|i| ShotInfo {
            key: format!("k{i}"),
            same: i == 3,
            card: if i < 3 { i } else { i - 1 },
            poster: 7.0,
            ..Default::default()
        })
        .collect();
    s.stage_ready(uid, shots, 2, vec!["st".into()]);
    (s, uid)
}

#[test]
fn navigation_is_disabled_until_the_stage_reports_its_shots() {
    let mut s = opened();
    match s.execute("nav.goto", &json!({ "shot": 1 })) {
        Err(EngineError::Disabled(_, why)) => assert!(why.contains("shots"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(s.take_requests().is_empty());
}

#[test]
fn goto_queues_a_request_and_validates_the_shot() {
    let (mut s, _) = with_shots();
    s.execute("nav.goto", &json!({ "shot": 2 })).unwrap();
    s.execute("nav.goto", &json!({ "shot": "k4", "travel": false })).unwrap();
    assert_eq!(
        s.take_requests(),
        [Request::Goto { shot: 2, travel: true }, Request::Goto { shot: 4, travel: false }]
    );
    assert!(s.take_requests().is_empty(), "requests are taken once");
    assert!(matches!(s.execute("nav.goto", &json!({ "shot": 9 })), Err(EngineError::BadParams { .. })));
    assert!(matches!(s.execute("nav.goto", &json!({ "shot": "nope" })), Err(EngineError::BadParams { .. })));
    assert!(matches!(s.execute("nav.goto", &json!({ "shot": -1 })), Err(EngineError::BadParams { .. })));
    assert!(matches!(s.execute("nav.goto", &json!({})), Err(EngineError::BadParams { .. })));
    assert!(s.execute("inspect.shot", &json!({"shot": -1})).is_err());
    assert!(s.execute("insert.text", &json!({"slide": -1, "kind":"text"})).is_err());
    assert!(!s.doc().unwrap().is_dirty());
    assert_eq!(s.doc().unwrap().selection.shot, 4, "a failed goto leaves the current shot alone");
}

#[test]
fn next_and_previous_are_the_decks_own_keys() {
    let (mut s, _) = with_shots();
    for id in ["nav.next", "nav.prev", "nav.first", "nav.last"] {
        s.execute(id, &json!({})).unwrap();
    }
    assert_eq!(
        s.take_requests(),
        [Request::Key("Right"), Request::Key("Left"), Request::Key("Home"), Request::Key("End")]
    );
}

#[test]
fn the_page_can_move_the_current_shot_itself() {
    let (mut s, uid) = with_shots();
    s.stage_nav(uid, 3);
    assert_eq!(s.doc().unwrap().selection.shot, 3);
    s.stage_time(uid, 3, 1.5, 2, false);
    assert_eq!(s.doc().unwrap().live.t, 1.5);
    let r = s.execute("inspect.shot", &json!({})).unwrap();
    assert_eq!((r["key"].as_str(), r["same"].as_bool(), r["card"].as_u64()), (Some("k3"), Some(true), Some(2)));
}

#[test]
fn time_set_rejects_a_negative_time() {
    let (mut s, _) = with_shots();
    s.execute("time.set", &json!({ "t": 2.5 })).unwrap();
    assert_eq!(s.take_requests(), [Request::Time { t: 2.5 }]);
    assert!(s.execute("time.set", &json!({ "t": -1 })).is_err());
    assert!(s.execute("time.set", &json!({})).is_err());
}

#[test]
fn selecting_a_block_checks_it_exists_and_goto_clears_it() {
    let (mut s, _) = with_shots();
    s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 2 }] })).unwrap();
    assert_eq!(s.doc().unwrap().selection.targets.len(), 1);
    assert!(
        s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 99 }] })).is_err()
    );
    assert!(
        s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 99, "block": 0 }] })).is_err()
    );
    assert!(s.execute("select.set", &json!({ "targets": [{ "kind": "card", "slide": 99 }] })).is_err());
    assert_eq!(s.doc().unwrap().selection.targets.len(), 1, "a refused selection changes nothing");
    s.execute("nav.goto", &json!({ "shot": 1 })).unwrap();
    assert!(s.doc().unwrap().selection.targets.is_empty());
    s.execute("select.set", &json!({ "targets": [{ "kind": "scene" }] })).unwrap();
    s.execute("select.clear", &json!({})).unwrap();
    assert!(s.doc().unwrap().selection.targets.is_empty());
}

#[test]
fn page_errors_are_kept_but_only_the_last_fifty() {
    let (mut s, uid) = with_shots();
    for i in 0..60 {
        s.stage_error(uid, format!("e{i}"));
    }
    let e = &s.doc().unwrap().live.errors;
    assert_eq!(
        (e.len(), e.first().map(String::as_str), e.last().map(String::as_str)),
        (50, Some("e10"), Some("e59"))
    );
}

fn title_of(s: &Session, slide: usize, block: usize) -> serde_json::Value {
    serde_json::to_value(&s.doc().unwrap().text().unwrap().slides[slide].blocks[block]).unwrap()
}

fn members(s: &mut Session) -> std::collections::BTreeMap<String, (u64, String)> {
    s.execute("archive.list", &json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["path"].as_str().unwrap().to_owned(),
                (m["size"].as_u64().unwrap(), m["state"].as_str().unwrap().to_owned()),
            )
        })
        .collect()
}

fn bytes_of(s: &Session, m: &str) -> Vec<u8> {
    s.doc().unwrap().archive().get(m).unwrap().bytes.to_vec()
}

const T: (u64, u64) = (6, 1); // slide 7's title block

#[test]
fn retitling_changes_only_text_json_and_assigns_a_block_id() {
    let mut s = opened();
    let before = members(&mut s);
    s.execute(
        "block.text",
        &json!({ "target": { "slide": T.0, "block": T.1 }, "html": "Stieltjes <i>transforms</i> &amp; inverses" }),
    )
    .unwrap();
    let b = title_of(&s, 6, 1);
    assert_eq!(b["title"], "Stieltjes <i>transforms</i> &amp; inverses");
    let id = b["id"].as_str().unwrap();
    assert!(id.len() == 6 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{id}");
    s.execute("inspect.deck", &json!({})).unwrap(); // syncs the model into the archive
    let after = members(&mut s);
    let changed: Vec<_> =
        after.iter().filter(|(k, v)| before.get(*k) != Some(v)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(changed, ["text.json"], "a reworded title changes only text.json: {changed:?}");
    assert_eq!(s.take_requests(), [Request::Block { slide: 6, block: 1 }]);
}

#[test]
fn text_is_normalised_on_the_way_in() {
    let mut s = opened();
    s.execute(
        "block.text",
        &json!({ "target": { "slide": 6, "block": 1 }, "html": "<div onclick=\"x()\">a</div><div>b<script>bad()</script></div><font>c</font>" }),
    )
    .unwrap();
    assert_eq!(title_of(&s, 6, 1)["title"], "a<br>b<br>c", "a div boundary becomes a line break");
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 0 }, "html": "A <b>tag</b>" })).unwrap();
    assert_eq!(title_of(&s, 6, 0)["tag"], "A tag", "tags are plain text");
}

#[test]
fn block_ids_can_name_a_target() {
    let mut s = opened();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "One" })).unwrap();
    let id = title_of(&s, 6, 1)["id"].as_str().unwrap().to_owned();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": id }, "html": "Two" })).unwrap();
    assert_eq!(title_of(&s, 6, 1)["title"], "Two");
    assert!(
        s.execute("block.text", &json!({ "target": { "slide": 6, "block": "zzzzzz" }, "html": "x" })).is_err()
    );
}

#[test]
fn the_reference_acceptance_edits_persist_and_touch_exactly_three_members() {
    let original = std::fs::read(fixture()).unwrap();
    let (orig_archive, _) = lythos_archive::Archive::from_bytes(&original).unwrap();
    let mut s = opened();
    s.execute(
        "block.text",
        &json!({ "target": { "slide": 6, "block": 1 }, "html": "<i>Stieltjes</i> transform, restated" }),
    )
    .unwrap();
    s.execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontSize": "60px" } }))
        .unwrap();
    assert!(s.take_requests().contains(&Request::Reload), "installing the runtime reloads the page");
    assert_eq!(title_of(&s, 6, 1)["style"]["fontSize"], "3.75vw");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("edited.lys");
    s.execute("file.save", &json!({ "path": out })).unwrap();

    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    let b = title_of(&s2, 6, 1);
    assert_eq!(b["title"], "<i>Stieltjes</i> transform, restated");
    assert_eq!(b["style"]["fontSize"], "3.75vw");

    let (saved, _) = lythos_archive::Archive::open(&out).unwrap();
    let differ: Vec<&str> = saved
        .iter()
        .filter(|(p, e)| orig_archive.get(p).is_none_or(|o| o.bytes != e.bytes))
        .map(|(p, _)| p)
        .collect();
    let mut differ = differ;
    differ.sort_unstable();
    assert_eq!(differ, ["index.html", "lythos.js", "text.json"]);
    let html = String::from_utf8(saved.get("index.html").unwrap().bytes.to_vec()).unwrap();
    assert!(html.contains("<script src=\"lythos.js\"></script>") && !html.contains("fetch('text.json')"));
}

#[test]
fn two_hundred_undos_return_every_member_to_the_original_bytes() {
    let original = std::fs::read(fixture()).unwrap();
    let (orig_archive, _) = lythos_archive::Archive::from_bytes(&original).unwrap();
    let mut s = opened();
    for i in 0..200 {
        match i % 4 {
            0 => s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": format!("Edit {i}") })).unwrap(),
            1 => s.execute("format.italic", &json!({ "target": { "slide": 6, "block": 1 } })).unwrap(),
            2 => s
                .execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontSize": format!("{}px", 40 + i % 20) } }))
                .unwrap(),
            _ => s.execute("format.bold", &json!({ "target": { "slide": 6, "block": 4 } })).unwrap(),
        };
    }
    assert_eq!(s.doc().unwrap().history().undo.len(), 200);
    for _ in 0..200 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    let d = s.doc().unwrap();
    assert_eq!(d.archive().len(), orig_archive.len(), "the runtime files are gone again");
    for (p, e) in orig_archive.iter() {
        assert_eq!(d.archive().get(p).unwrap().bytes, e.bytes, "{p}");
    }
    assert_eq!(bytes_of(&s, "text.json"), orig_archive.get("text.json").unwrap().bytes.to_vec());
}

#[test]
fn a_failed_style_edit_installs_nothing() {
    let mut s = opened();
    let e =
        s.execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontSize": "5px" } }));
    assert!(matches!(e, Err(EngineError::BadParams { .. })));
    assert!(
        !s.doc().unwrap().archive().contains("lythos.js"),
        "the runtime install was rolled back with the edit"
    );
    assert_eq!(
        bytes_of(&s, "index.html"),
        std::fs::read(fixture())
            .map(|f| lythos_archive::Archive::from_bytes(&f).unwrap().0.get("index.html").unwrap().bytes.to_vec())
            .unwrap()
    );
    assert!(title_of(&s, 6, 1)["id"].is_null(), "no id was assigned either");
    assert!(matches!(s.execute("edit.undo", &json!({})), Err(EngineError::Disabled(..))));
}

#[test]
fn style_values_are_checked_and_stored_in_viewport_units() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 1 });
    for (set, ok) in [
        (json!({ "fontSize": "5px" }), false),
        (json!({ "fontSize": "401px" }), false),
        (json!({ "fontSize": "huge" }), false),
        (json!({ "width": "30px" }), false),
        (json!({ "opacity": 1.5 }), false),
        (json!({ "color": "red; background: url(x)" }), false),
        (json!({ "behavior": "x" }), false),
        (json!({ "fontSize": "52px" }), true),
        (json!({ "marginTop": "45px" }), true),
        (json!({ "width": "400px", "opacity": 0.5 }), true),
    ] {
        assert_eq!(s.execute("block.style", &json!({ "target": t, "set": set })).is_ok(), ok, "{set}");
    }
    let st = &title_of(&s, 6, 1)["style"];
    assert_eq!(st["fontSize"], "3.25vw");
    assert_eq!(st["marginTop"], "5vh");
    assert_eq!(st["width"], "25vw");
    s.execute("block.style", &json!({ "target": t, "unset": ["fontSize", "marginTop", "width", "opacity"] }))
        .unwrap();
    assert!(title_of(&s, 6, 1)["style"].is_null(), "an empty style object is not written");
}

#[test]
fn format_toggles_wrap_and_unwrap_the_whole_block() {
    let mut s = opened();
    let t = json!({ "target": { "slide": 6, "block": 4 } });
    let before = title_of(&s, 6, 4)["text"].as_str().unwrap().to_owned();
    s.execute("format.italic", &t).unwrap();
    assert_eq!(title_of(&s, 6, 4)["text"], format!("<i>{before}</i>"));
    s.execute("format.bold", &t).unwrap();
    assert!(title_of(&s, 6, 4)["text"].as_str().unwrap().starts_with("<b><i>"));
    s.execute("format.italic", &t).unwrap();
    s.execute("format.bold", &t).unwrap();
    assert_eq!(title_of(&s, 6, 4)["text"], before, "toggling back leaves the text as it was");
    assert!(
        s.execute("format.bold", &json!({ "target": { "slide": 6, "block": 0 } })).is_err(),
        "a tag is plain text"
    );
    assert!(
        s.execute("format.bold", &json!({ "target": { "slide": 6, "block": 2 } })).is_err(),
        "an html block keeps its markup"
    );
}

#[test]
fn toggling_whole_block_marks_preserves_separate_phrases_and_nested_spans() {
    let mut s = opened();
    let target = json!({ "slide": 6, "block": 4 });
    for (cmd, original, marked) in [
        ("format.bold", "<b>α</b> and <b>β</b>", "<b><b>α</b> and <b>β</b></b>"),
        ("format.maths", r#"<span class="x">x</span>"#, r#"<span class="m"><span class="x">x</span></span>"#),
    ] {
        s.execute("block.text", &json!({ "target": target, "html": original })).unwrap();
        s.execute(cmd, &target).unwrap();
        assert_eq!(title_of(&s, 6, 4)["text"], marked);
        s.execute(cmd, &target).unwrap();
        assert_eq!(title_of(&s, 6, 4)["text"], original);
    }
}

#[test]
fn format_acts_on_the_selected_block_when_no_target_is_given() {
    let mut s = opened();
    assert!(s.execute("format.italic", &json!({})).is_err(), "nothing selected");
    s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
    s.execute("format.italic", &json!({})).unwrap();
    assert!(title_of(&s, 6, 1)["title"].as_str().unwrap().starts_with("<i>"));
}

#[test]
fn grow_and_shrink_step_through_the_sizes() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 1 });
    s.execute("format.size", &json!({ "target": t, "px": 52 })).unwrap();
    s.execute("format.grow", &json!({ "target": t })).unwrap();
    assert_eq!(title_of(&s, 6, 1)["style"]["fontSize"], "3.75vw", "52 grows to 60");
    s.execute("format.shrink", &json!({ "target": t })).unwrap();
    s.execute("format.shrink", &json!({ "target": t })).unwrap();
    assert_eq!(title_of(&s, 6, 1)["style"]["fontSize"], "3vw", "60 shrinks to 52 then 48");
    s.execute("format.size", &json!({ "target": t, "px": 20 })).unwrap();
    for expected in [18.0, 16.0] {
        s.execute("format.shrink", &json!({ "target": t })).unwrap();
        assert_eq!(s.doc().unwrap().font_px(6, 1).unwrap().round(), expected);
    }
    s.execute("format.size", &json!({ "target": t, "px": 120 })).unwrap();
    assert!(s.execute("format.grow", &json!({ "target": t })).is_err(), "already the largest");
    assert!(
        s.execute("format.grow", &json!({ "target": { "slide": 6, "block": 4 } })).is_err(),
        "unknown size needs `from`"
    );
    s.execute("format.grow", &json!({ "target": { "slide": 6, "block": 4 }, "from": 23 })).unwrap();
    assert_eq!(title_of(&s, 6, 4)["style"]["fontSize"], "1.5vw", "from 23 grows to 24");
}

#[test]
fn paragraph_and_colour_commands_write_style_keys() {
    let mut s = opened();
    let t = json!({ "target": { "slide": 6, "block": 4 } });
    s.execute("format.align", &json!({ "target": t["target"], "value": "center" })).unwrap();
    s.execute("format.line_height", &json!({ "target": t["target"], "value": 1.12 })).unwrap();
    s.execute("format.colour", &json!({ "target": t["target"], "value": "#1D1A17" })).unwrap();
    s.execute("format.font", &json!({ "target": t["target"], "family": "TeX Gyre Schola" })).unwrap();
    s.execute("format.smallcaps", &t).unwrap();
    s.execute("format.balance", &t).unwrap();
    let st = title_of(&s, 6, 4)["style"].clone();
    assert_eq!(
        (st["textAlign"].as_str(), st["lineHeight"].as_str(), st["color"].as_str()),
        (Some("center"), Some("1.12"), Some("#1D1A17"))
    );
    assert_eq!((st["fontVariant"].as_str(), st["textWrap"].as_str()), (Some("small-caps"), Some("balance")));
    assert!(s.execute("format.align", &json!({ "target": t["target"], "value": "justify" })).is_err());
    s.execute("format.smallcaps", &t).unwrap();
    assert!(title_of(&s, 6, 4)["style"]["fontVariant"].is_null(), "small caps toggles off");
    s.execute("format.clear", &t).unwrap();
    assert!(title_of(&s, 6, 4)["style"].is_null());
}

#[test]
fn kind_conversions_keep_the_words() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 1 });
    s.execute("block.kind", &json!({ "target": t, "kind": "text" })).unwrap();
    let b = title_of(&s, 6, 1);
    assert_eq!((b["text"].as_str(), b["title"].is_null()), (Some("Stieltjes transform and its inverse"), true));
    s.execute("block.kind", &json!({ "target": t, "kind": "html" })).unwrap();
    assert_eq!(title_of(&s, 6, 1)["html"], "<p class=\"p\">Stieltjes transform and its inverse</p>");
    s.execute("block.kind", &json!({ "target": t, "kind": "title" })).unwrap();
    assert_eq!(title_of(&s, 6, 1)["title"], "Stieltjes transform and its inverse");
    assert!(s.execute("block.kind", &json!({ "target": t, "kind": "banana" })).is_err());
}

#[test]
fn html_blocks_edit_as_markup_with_scripts_removed() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 2 });
    s.execute(
        "block.html",
        &json!({ "target": t, "html": "<div class=\"eq\" onclick=\"x()\">E<script>bad()</script></div>" }),
    )
    .unwrap();
    assert_eq!(title_of(&s, 6, 2)["html"], "<div class=\"eq\">E</div>");
    assert!(
        s.execute("block.html", &json!({ "target": { "slide": 6, "block": 1 }, "html": "x" })).is_err(),
        "a title is not an html block"
    );
}

#[test]
fn an_unrecognised_loader_refuses_styles_but_not_text() {
    let mut s = opened();
    let page = String::from_utf8(bytes_of(&s, "index.html"))
        .unwrap()
        .replace("fetch('text.json')", "fetch('other.json')");
    s.execute(
        "archive.replace",
        &json!({ "member": "index.html", "base64": lythos_engine::cmd::base64_encode(page.as_bytes()) }),
    )
    .unwrap();
    let e = s
        .execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "color": "red" } }))
        .unwrap_err()
        .to_string();
    assert!(e.contains("loader is not recognised"), "{e}");
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Still works" })).unwrap();
}

#[test]
fn a_deck_that_already_has_the_runtime_edits_blocks_in_place() {
    let mut s = opened();
    s.execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "color": "#B3301A" } }))
        .unwrap();
    let _ = s.take_requests();
    s.execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontWeight": "700" } }))
        .unwrap();
    assert_eq!(
        s.take_requests(),
        [Request::Block { slide: 6, block: 1 }],
        "the runtime is already there, so no reload"
    );
}

#[test]
fn undo_and_redo_tell_the_stage_what_changed() {
    let mut s = opened();
    s.execute("block.style", &json!({ "target": { "slide": 6, "block": 1 }, "set": { "color": "#B3301A" } }))
        .unwrap();
    let _ = s.take_requests();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Changed" })).unwrap();
    let _ = s.take_requests();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.take_requests(), [Request::Card { slide: 6 }], "only the card the undo changed is redrawn");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.take_requests(), [Request::Card { slide: 6 }]);
    s.execute("edit.undo", &json!({})).unwrap();
    let _ = s.take_requests();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.take_requests(), [Request::Reload]);
}

fn slide_blocks(s: &Session, slide: usize) -> Vec<serde_json::Value> {
    s.doc().unwrap().text().unwrap().slides[slide]
        .blocks
        .iter()
        .map(|b| serde_json::to_value(b).unwrap())
        .collect()
}

fn layout_of(s: &Session, slide: usize) -> String {
    s.doc().unwrap().text().unwrap().slides[slide].layout.clone()
}

/// A valid 8 x 4 PNG header with a little payload; enough for the engine, which reads only the header.
fn png_b64(w: u32, h: u32) -> String {
    let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    v.extend(w.to_be_bytes());
    v.extend(h.to_be_bytes());
    v.extend([8, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    lythos_engine::cmd::base64_encode(&v)
}

#[test]
fn card_anchors_and_widths_write_the_layout_string() {
    let mut s = opened();
    assert_eq!(layout_of(&s, 6), "lt narrow");
    s.execute("card.layout", &json!({ "slide": 6, "anchor": "bottom-right", "width": "small" })).unwrap();
    assert_eq!(layout_of(&s, 6), "rb small");
    s.execute("card.layout", &json!({ "slide": 6, "anchor": "centre" })).unwrap();
    assert_eq!(layout_of(&s, 6), "ct");
    assert!(!s.doc().unwrap().has_runtime(), "no runtime is needed for the deck's own anchors");
    assert!(s.execute("card.layout", &json!({ "slide": 6, "anchor": "middle" })).is_err());
    assert!(s.execute("card.layout", &json!({ "slide": 6, "anchor": "lt", "width": "huge" })).is_err());
    assert!(s.execute("card.layout", &json!({ "slide": 99, "anchor": "lt" })).is_err());
    s.execute("card.layout", &json!({ "slide": 6, "anchor": "top-right" })).unwrap();
    assert!(s.doc().unwrap().has_runtime(), "the `rt` rule comes with the runtime");
}

#[test]
fn a_card_can_be_placed_and_returned_and_its_notes_touch_only_text_json() {
    let mut s = opened();
    s.execute("card.box", &json!({ "slide": 6, "box": { "x": 5.126, "y": 10, "w": 40 } })).unwrap();
    let b = serde_json::to_value(&s.doc().unwrap().text().unwrap().slides[6]).unwrap();
    assert_eq!(
        (b["box"]["x"].as_f64(), b["box"]["w"].as_f64()),
        (Some(5.13), Some(40.0)),
        "positions are rounded to 0.01"
    );
    assert!(s.execute("card.box", &json!({ "slide": 6, "box": { "w": 1 } })).is_err());
    s.execute("card.box", &json!({ "slide": 6, "box": null })).unwrap();
    assert!(serde_json::to_value(&s.doc().unwrap().text().unwrap().slides[6]).unwrap().get("box").is_none());
    let mut t = opened();
    let before = members(&mut t);
    t.execute("card.notes", &json!({ "slide": 6, "text": "Pause on the inset before moving on." })).unwrap();
    t.execute("inspect.deck", &json!({})).unwrap();
    let after = members(&mut t);
    let changed: Vec<_> =
        after.iter().filter(|(k, v)| before.get(*k) != Some(v)).map(|(k, _)| k.as_str()).collect();
    assert_eq!(changed, ["text.json"]);
    assert!(t.take_requests().is_empty(), "notes are never shown on the stage");
}

#[test]
fn text_blocks_insert_after_the_selection_and_become_the_selection() {
    let mut s = opened();
    let n = slide_blocks(&s, 6).len();
    s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
    let r = s.execute("insert.text", &json!({ "slide": 6, "kind": "text" })).unwrap();
    assert_eq!(r["block"], 2, "after the selected block");
    let blocks = slide_blocks(&s, 6);
    assert_eq!(blocks.len(), n + 1);
    assert_eq!(blocks[2]["text"], "Text");
    assert!(blocks[2]["id"].as_str().is_some_and(|i| i.len() == 6));
    assert_eq!(s.doc().unwrap().selection.targets, [lythos_engine::Target::Block { slide: 6, block: 2 }]);
    assert_eq!(s.take_requests().last(), Some(&Request::Card { slide: 6 }));
    s.execute("insert.text", &json!({ "slide": 6, "kind": "title", "free": true })).unwrap();
    let blocks = slide_blocks(&s, 6);
    assert_eq!(blocks[3]["box"]["w"], 40.0, "a free block starts placed");
    assert!(s.execute("insert.text", &json!({ "slide": 6, "kind": "banana" })).is_err());
}

#[test]
fn every_box_kind_inserts_as_a_recognised_html_block() {
    let mut s = opened();
    for k in lythos_model::BoxKind::ALL {
        let before = slide_blocks(&s, 18).len();
        s.execute("insert.box", &json!({ "slide": 18, "kind": k.id() })).unwrap();
        let blocks = slide_blocks(&s, 18);
        assert_eq!(blocks.len(), before + 1, "{}", k.id());
        let html = blocks.iter().rev().find_map(|b| b["html"].as_str()).unwrap();
        assert_eq!(lythos_model::recognise_box(html), Some(k), "{}", k.id());
    }
    assert!(s.execute("insert.box", &json!({ "slide": 18, "kind": "nope" })).is_err());
    assert!(!s.doc().unwrap().has_runtime(), "boxes are the deck's own markup: no runtime needed");
}

#[test]
fn blocks_delete_and_one_undo_brings_them_all_back() {
    let mut s = opened();
    let original = bytes_of(&s, "text.json");
    let n = slide_blocks(&s, 6).len();
    s.execute("block.delete", &json!({ "targets": [{ "slide": 6, "block": 2 }, { "slide": 6, "block": 4 }] }))
        .unwrap();
    assert_eq!(slide_blocks(&s, 6).len(), n - 2);
    assert!(s.doc().unwrap().selection.targets.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("inspect.deck", &json!({})).unwrap();
    assert_eq!(bytes_of(&s, "text.json"), original);
    assert!(s.execute("block.delete", &json!({ "targets": [] })).is_err());
    assert!(s.execute("block.delete", &json!({ "targets": [{ "slide": 6, "block": 99 }] })).is_err());
}

#[test]
fn dragging_a_paragraph_above_another_block_reorders_the_blocks() {
    let mut s = opened();
    let before: Vec<_> = slide_blocks(&s, 6).iter().map(|b| b["html"].clone()).collect();
    s.execute("block.move", &json!({ "target": { "slide": 6, "block": 4 }, "to": 2 })).unwrap();
    let after = slide_blocks(&s, 6);
    assert!(after[2]["text"].as_str().unwrap().starts_with("The spectrum"));
    assert_eq!(after[3]["html"], before[2], "the equation moved down one place");
    assert_eq!(s.doc().unwrap().selection.targets, [lythos_engine::Target::Block { slide: 6, block: 2 }]);
    assert!(s.execute("block.move", &json!({ "target": { "slide": 6, "block": 4 }, "to": 99 })).is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(slide_blocks(&s, 6)[4]["text"].as_str().unwrap().chars().take(3).collect::<String>(), "The");
}

#[test]
fn free_placement_is_checked_rounded_and_reversible() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 4 });
    s.execute("block.box", &json!({ "target": t, "box": { "x": 62.5, "y": 12.004, "w": 30 } })).unwrap();
    assert_eq!(slide_blocks(&s, 6)[4]["box"], json!({ "x": 62.5, "y": 12.0, "w": 30.0 }));
    for bad_box in [
        json!({ "x": 1, "y": 1, "w": 1 }),
        json!({ "x": 500, "y": 1, "w": 20 }),
        json!({ "x": 1, "y": 1 }),
        json!("x"),
    ] {
        assert!(s.execute("block.box", &json!({ "target": t, "box": bad_box })).is_err(), "{bad_box}");
    }
    s.execute("block.box", &json!({ "target": t, "box": null })).unwrap();
    assert!(slide_blocks(&s, 6)[4].get("box").is_none());
}

#[test]
fn a_pasted_png_becomes_a_free_picture_that_survives_save_and_reopen() {
    let mut s = opened();
    let r = s
        .execute(
            "insert.picture",
            &json!({ "slide": 6, "base64": png_b64(800, 400), "name": "Spectrum Plot.png" }),
        )
        .unwrap();
    assert_eq!(r["member"], "media/spectrum-plot.png");
    let b = slide_blocks(&s, 6)[r["block"].as_u64().unwrap() as usize].clone();
    assert_eq!(b["img"], "media/spectrum-plot.png");
    assert!(b["box"]["w"].as_f64().unwrap() >= 5.0, "a free picture");
    assert!(b["html"].as_str().unwrap().contains("src=\"media/spectrum-plot.png\""));
    assert!(s.doc().unwrap().has_runtime(), "pictures need the runtime");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("pic.lys");
    s.execute("file.save", &json!({ "path": out })).unwrap();
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    let list = members(&mut s2);
    assert!(
        list.contains_key("media/spectrum-plot.png"),
        "listed under media/: {:?}",
        list.keys().collect::<Vec<_>>()
    );
    assert_eq!(list["media/spectrum-plot.png"].1, "Original");
    assert!(slide_blocks(&s2, 6).iter().any(|b| b["img"] == "media/spectrum-plot.png"));
}

#[test]
fn pictures_are_checked_named_apart_and_sized_from_their_header() {
    let mut s = opened();
    let a = s
        .execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(1600, 900), "name": "a.png" }))
        .unwrap();
    let b =
        s.execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(10, 10), "name": "a.png" })).unwrap();
    assert_eq!((a["member"].as_str(), b["member"].as_str()), (Some("media/a.png"), Some("media/a-2.png")));
    let wide = &slide_blocks(&s, 6)[a["block"].as_u64().unwrap() as usize];
    assert_eq!(wide["box"]["w"], 40.0, "a large picture starts at 40% of the stage");
    assert!(
        s.execute(
            "insert.picture",
            &json!({ "slide": 6, "base64": lythos_engine::cmd::base64_encode(b"not an image") })
        )
        .unwrap_err()
        .to_string()
        .contains("not a PNG")
    );
    assert!(
        s.execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(9000, 10) }))
            .unwrap_err()
            .to_string()
            .contains("8000")
    );
    assert!(
        s.execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(9000, 10), "as_is": true })).is_ok()
    );
    assert!(s.execute("insert.picture", &json!({ "slide": 6 })).is_err());
}

#[test]
fn undoing_a_picture_insert_removes_the_media_member_too() {
    let mut s = opened();
    let original = std::fs::read(fixture()).unwrap();
    s.execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(100, 100), "name": "p.png" })).unwrap();
    assert!(s.doc().unwrap().archive().contains("media/p.png"));
    s.execute("edit.undo", &json!({})).unwrap();
    let d = s.doc().unwrap();
    assert!(!d.archive().contains("media/p.png") && !d.archive().contains("lythos.js"));
    let (orig, _) = lythos_archive::Archive::from_bytes(&original).unwrap();
    for (p, e) in orig.iter() {
        assert_eq!(d.archive().get(p).unwrap().bytes, e.bytes, "{p}");
    }
}

#[test]
fn a_picture_can_be_replaced_and_only_a_picture() {
    let mut s = opened();
    let r = s
        .execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(100, 50), "name": "one.png" }))
        .unwrap();
    let t = json!({ "slide": 6, "block": r["block"] });
    s.execute("block.img_replace", &json!({ "target": t, "base64": png_b64(60, 60), "name": "two.png" })).unwrap();
    let b = slide_blocks(&s, 6)[r["block"].as_u64().unwrap() as usize].clone();
    assert_eq!(b["img"], "media/two.png");
    assert!(
        b["html"].as_str().unwrap().contains("media/two.png") && !b["html"].as_str().unwrap().contains("one.png")
    );
    assert!(
        s.execute("block.img_replace", &json!({ "target": { "slide": 6, "block": 1 }, "base64": png_b64(1, 1) }))
            .is_err()
    );
}

#[test]
fn links_need_a_safe_scheme_and_a_text_block() {
    let mut s = opened();
    let t = json!({ "slide": 6, "block": 4 });
    s.execute("insert.link", &json!({ "target": t, "href": "https://example.com/a?b=1&c=2" })).unwrap();
    let text = slide_blocks(&s, 6)[4]["text"].as_str().unwrap().to_owned();
    assert!(text.starts_with("<a href=\"https://example.com/a?b=1&amp;c=2\">"), "{text}");
    assert!(s.execute("insert.link", &json!({ "target": t, "href": "javascript:alert(1)" })).is_err());
    assert!(
        s.execute("insert.link", &json!({ "target": { "slide": 6, "block": 2 }, "href": "https://e.com" }))
            .is_err(),
        "an html block is not text"
    );
}

#[test]
fn box_style_and_items_edit_a_recognised_box() {
    let mut s = opened();
    s.execute("insert.box", &json!({ "slide": 18, "kind": "stats" })).unwrap();
    let idx = s.doc().unwrap().text().unwrap().slides[18].blocks.len() - 1;
    let t = json!({ "slide": 18, "block": idx });
    s.execute("box.item_add", &json!({ "target": t })).unwrap();
    let html = slide_blocks(&s, 18)[idx]["html"].as_str().unwrap().to_owned();
    assert_eq!(lythos_model::split_box(&html).unwrap().children.len(), 5);
    s.execute("box.item_move", &json!({ "target": t, "index": 0, "to": 4 })).unwrap();
    s.execute("box.item_remove", &json!({ "target": t, "index": 0 })).unwrap();
    assert!(s.execute("box.item_remove", &json!({ "target": t, "index": 9 })).is_err());
    s.execute("box.set", &json!({ "target": t, "prop": "fill", "value": "#FFF8EE" })).unwrap();
    s.execute("box.set", &json!({ "target": t, "prop": "outlineWidth", "value": 2 })).unwrap();
    s.execute("box.set", &json!({ "target": t, "prop": "radius", "value": "10px" })).unwrap();
    let st = &slide_blocks(&s, 18)[idx]["style"];
    assert_eq!((st["background"].as_str(), st["border"].as_str()), (Some("#FFF8EE"), Some("2px solid #8E1F0E")));
    assert!(s.execute("box.set", &json!({ "target": t, "prop": "sparkle", "value": 1 })).is_err());
    assert!(
        s.execute("box.set", &json!({ "target": { "slide": 6, "block": 2 }, "prop": "fill", "value": "#fff" }))
            .is_err()
    );
    assert!(s.execute("box.item_add", &json!({ "target": { "slide": 6, "block": 2 } })).is_err());
}

#[test]
fn copy_cut_and_paste_carry_blocks_and_their_pictures_to_another_card() {
    let mut s = opened();
    let r = s
        .execute("insert.picture", &json!({ "slide": 6, "base64": png_b64(200, 100), "name": "fig.png" }))
        .unwrap();
    s.execute(
        "select.set",
        &json!({ "targets": [{ "kind": "block", "slide": 6, "block": r["block"] }, { "kind": "block", "slide": 6, "block": 1 }] }),
    )
    .unwrap();
    let out = s.execute("edit.copy", &json!({})).unwrap();
    let text = out["text"].as_str().unwrap().to_owned();
    assert!(text.starts_with(lythos_engine::CLIP_MARKER));
    let before = slide_blocks(&s, 7).len();
    s.execute("edit.paste", &json!({ "slide": 7 })).unwrap();
    let blocks = slide_blocks(&s, 7);
    assert_eq!(blocks.len(), before + 2);
    let pasted_ids: Vec<_> = blocks.iter().rev().take(2).map(|b| b["id"].as_str().unwrap().to_owned()).collect();
    let originals: Vec<_> =
        slide_blocks(&s, 6).iter().filter_map(|b| b["id"].as_str().map(str::to_owned)).collect();
    assert!(pasted_ids.iter().all(|i| !originals.contains(i)), "pasted blocks get new ids");
    let mut t = opened();
    t.execute("edit.paste", &json!({ "slide": 3, "text": text })).unwrap();
    assert!(t.doc().unwrap().archive().contains("media/fig.png"));
    assert!(t.execute("edit.paste", &json!({ "slide": 3, "text": "just some words" })).is_err());
    let mut u = opened();
    assert!(u.execute("edit.paste", &json!({ "slide": 3 })).is_err(), "nothing on this session's clipboard");
}

#[test]
fn cut_removes_what_it_copies_and_duplicate_offsets_free_blocks() {
    let mut s = opened();
    let n = slide_blocks(&s, 6).len();
    s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
    s.execute("edit.cut", &json!({})).unwrap();
    assert_eq!(slide_blocks(&s, 6).len(), n - 1);
    s.execute("edit.paste", &json!({ "slide": 6 })).unwrap();
    assert_eq!(slide_blocks(&s, 6).len(), n);
    s.execute("block.box", &json!({ "target": { "slide": 6, "block": 1 }, "box": { "x": 10, "y": 10, "w": 30 } }))
        .unwrap();
    s.execute("select.set", &json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
    s.execute("edit.duplicate", &json!({})).unwrap();
    let b = slide_blocks(&s, 6);
    assert_eq!(b[2]["box"]["x"], 11.0, "a duplicate of a free block is moved 16 stage pixels");
    assert_eq!(b[1]["title"], b[2]["title"]);
    assert_ne!(b[1]["id"], b[2]["id"]);
    assert!(s.execute("edit.duplicate", &json!({})).is_ok());
    s.execute("select.clear", &json!({})).unwrap();
    assert!(s.execute("edit.duplicate", &json!({})).is_err() && s.execute("edit.copy", &json!({})).is_err());
}

#[test]
fn select_all_picks_every_block_of_the_current_card() {
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    let shots: Vec<ShotInfo> =
        (0..8).map(|i| ShotInfo { key: format!("k{i}"), card: i, poster: 7.0, ..Default::default() }).collect();
    s.stage_ready(uid, shots, 2, vec![]);
    s.stage_nav(uid, 6);
    let r = s.execute("edit.select_all", &json!({})).unwrap();
    assert_eq!(r["selected"], slide_blocks(&s, 6).len());
    assert_eq!(s.doc().unwrap().selection.targets.len(), slide_blocks(&s, 6).len());
}

#[test]
fn grow_and_shrink_start_from_the_size_the_page_reports_when_the_block_has_no_style() {
    use lythos_engine::{BlockRect, CardRect, Rect};
    let mut s = opened();
    let uid = s.doc().unwrap().uid;
    s.stage_ready(
        uid,
        (0..30).map(|card| ShotInfo { key: card.to_string(), card, ..Default::default() }).collect(),
        2,
        vec![],
    );
    let rect = Rect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
    s.stage_rects(
        uid,
        lythos_engine::Rects::for_card(
            0,
            CardRect { slide: 6, rect },
            vec![BlockRect { index: 1, rect, font_px: Some(48.6), look: Default::default() }],
        ),
    );
    s.execute("format.grow", &json!({ "target": { "slide": 6, "block": 1 } })).unwrap();
    let px = s.doc().unwrap().text().unwrap().slides[6].blocks[1].style.as_ref().unwrap()["fontSize"].clone();
    assert!(px.ends_with("vw"), "{px}");
    // 48.6 px steps up to 52 px (3.25vw on a 1600 px stage), not from the 32 px default.
    let grew_px = s.doc().unwrap().font_px(6, 1).unwrap();
    assert!((grew_px - 52.0).abs() < 0.2, "expected step up from 48.6 px to ~52 px, got {grew_px} ({px})");
}

#[test]
fn formatting_a_selection_the_text_no_longer_has_is_refused_not_a_crash() {
    let mut s = opened();
    let slide = 6;
    let last = s.doc().unwrap().text().unwrap().slides[slide].blocks.len() - 1;
    let select = json!({ "targets": [{ "kind": "block", "slide": slide, "block": last }] });
    s.execute("select.set", &select).unwrap();
    let kept = s.doc().unwrap().selection.clone();
    let mut text = s.doc().unwrap().text().cloned().unwrap();
    text.slides[slide].blocks.truncate(1);
    s.execute("archive.replace", &json!({ "member": "text.json", "base64": lythos_engine::cmd::base64_encode(text.to_json().unwrap().as_bytes()) }))
        .unwrap();
    assert!(s.doc().unwrap().selection.targets.is_empty(), "the selection went with the block");
    assert!(s.execute("format.bold", &json!({})).is_err());
    fixture_with(&mut s, |d| d.selection = kept);
    assert!(s.execute("format.bold", &json!({})).is_err());
    s.execute("edit.delete", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides[slide].blocks.len(), 1, "nothing else was deleted");
}

#[test]
fn undoing_label_text_redraws_the_page() {
    let mut s = opened();
    s.execute("label.text", &json!({ "text": "Motivation", "value": "Why" })).unwrap();
    for step in ["edit.undo", "edit.redo"] {
        s.take_requests();
        s.execute(step, &json!({})).unwrap();
        assert!(s.take_requests().iter().any(|r| matches!(r, lythos_engine::Request::Reload)), "{step}");
    }
}

#[test]
fn the_page_title_can_be_changed_and_is_what_the_export_shows() {
    let mut s = opened();
    let before = s.doc().unwrap().page_title().unwrap();
    s.execute("deck.title", &json!({ "title": "  Data <&>\n Science " })).unwrap();
    assert_eq!(s.doc().unwrap().page_title().as_deref(), Some("Data <&> Science"));
    let html = String::from_utf8(lythos_export::html::standalone(s.doc().unwrap().archive()).unwrap()).unwrap();
    assert!(html.contains("<title>Data &lt;&amp;&gt; Science</title>"));
    assert!(s.execute("deck.title", &json!({ "title": "   " })).is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().page_title(), Some(before));
}

#[test]
fn a_new_deck_has_a_fixed_page_whose_shape_can_be_chosen() {
    let mut s = Session::new();
    s.execute("file.new", &json!({ "template": "blank" })).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.page_size(), Some(0));
    s.execute("deck.page_size", &json!({ "size": "4:3" })).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.page_size(), Some(2));
    assert_eq!(d.stage().and_then(|x| x.stage.as_ref()).map(|x| (x.w, x.h)), Some((1200.0, 900.0)));
    s.execute("edit.undo", &json!({})).unwrap();
    let d = s.active().unwrap();
    assert_eq!(d.page_size(), Some(0));
    assert!(d.stage().and_then(|x| x.stage.as_ref()).is_none());
    assert!(s.execute("deck.page_size", &json!({ "size": "2:1" })).is_err());
}

#[test]
fn every_template_makes_a_deck_in_its_own_colours_and_face() {
    for theme in &lythos_web::THEMES {
        let mut s = Session::new();
        s.execute("file.new", &json!({ "template": theme.id })).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.page_size(), Some(0), "{}", theme.name);
        let member = |m: &str| String::from_utf8(d.archive().get(m).unwrap().bytes.to_vec()).unwrap();
        let page = member("index.html");
        assert_eq!(page.matches(":root{").count(), 1, "{}", theme.name);
        assert!(!page.contains("/*theme:"), "{}", theme.name);
        if theme.id != "parchment" {
            assert!(
                !page.contains("241,234,219") && !page.contains("#8E1F0E"),
                "{} keeps none of the first look's colours",
                theme.name
            );
        }
        let body = page.split("--body:").nth(1).unwrap().split([',', '}']).next().unwrap();
        assert!(member("fonts.css").contains(&format!("font-family:'{body}'")), "{}: {body}", theme.name);
    }
}

#[test]
fn the_camera_can_be_told_to_cut_between_slides() {
    let mut s = Session::new();
    s.execute("file.new", &json!({ "template": "harbour" })).unwrap();
    s.execute("design.camera", &json!({ "move": "cut" })).unwrap();
    let camera = |s: &Session| s.active().unwrap().stage().and_then(|x| x.camera.clone());
    assert_eq!(camera(&s).as_deref(), Some("cut"));
    s.execute("design.camera", &json!({ "move": "fly" })).unwrap();
    assert_eq!(camera(&s), None);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(camera(&s).as_deref(), Some("cut"));
    assert!(s.execute("design.camera", &json!({ "move": "spin" })).is_err());
}

#[test]
fn the_unit_converter_leaves_embedded_data_alone() {
    for theme in &lythos_web::THEMES {
        let mut s = Session::new();
        s.execute("file.new", &json!({ "template": theme.id })).unwrap();
        let page =
            String::from_utf8(s.active().unwrap().archive().get("index.html").unwrap().bytes.to_vec()).unwrap();
        assert!(page.contains(r"var G=/url\([^)]*\)|(\d)(vw|vh)\b/g"), "{}", theme.name);
    }
}

#[test]
fn closing_an_earlier_tab_keeps_the_same_deck_and_drops_only_its_own_cache() {
    let mut s = Session::new();
    for _ in 0..3 {
        s.execute("file.new", &json!({})).unwrap();
        s.thumbs.insert(s.doc().unwrap().uid, Default::default());
    }
    s.set_active(1);
    let active = s.doc().unwrap().uid;
    s.close_document(0).unwrap();
    assert_eq!(s.doc().unwrap().uid, active);
    assert_eq!(s.thumbs.len(), 2);
    assert!(s.thumbs.contains_key(&active));
}

#[test]
fn a_failed_file_batch_preserves_the_selection_and_contents() {
    let mut s = opened();
    s.execute("select.set", &json!({"targets": [{"kind":"block","slide":6,"block":1}]})).unwrap();
    let selection = s.doc().unwrap().selection.clone();
    let files = json!([{"member":"text.json","remove":true},{"member":"missing","remove":true}]);
    assert!(s.execute("archive.apply", &json!({"files":files})).is_err());
    let doc = s.doc().unwrap();
    assert_eq!(doc.selection, selection);
    assert!(doc.text().is_some() && !doc.is_dirty());
}

#[test]
fn archive_changes_refresh_editability_and_reload_the_stage() {
    use lythos_model::Level;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("archive.replace", &json!({"member":"app.js","base64":""})).unwrap();
    assert_eq!(s.doc().unwrap().level, Level::Text);
    s.undo().unwrap();
    for member in ["src/main.js", "package.json"] {
        s.execute("archive.add", &json!({"member":member})).unwrap();
    }
    assert_eq!(s.doc().unwrap().level, Level::Code);
    s.take_requests();
    s.execute("archive.remove", &json!({"member":"package.json"})).unwrap();
    assert_eq!(s.doc().unwrap().level, Level::Scene);
    assert_eq!(s.take_requests(), [Request::Reload]);
}

/// Synchronize a private copy so an observation never flushes the real document.
#[derive(Debug, PartialEq)]
struct Observation {
    members: std::collections::BTreeMap<String, Vec<u8>>,
    selection: lythos_engine::Selection,
    history: (usize, usize),
    revisions: (u64, u64),
    requests: Vec<lythos_engine::Request>,
}

fn observe(s: &Session) -> Observation {
    let d = s.doc().unwrap();
    let archive = d.synced_archive().unwrap();
    Observation {
        members: archive.iter().map(|(path, e)| (path.to_owned(), e.bytes.to_vec())).collect(),
        selection: d.selection.clone(),
        history: (d.history().undo.len(), d.history().redo.len()),
        revisions: (d.revision(), d.saved_revision()),
        requests: s.pending_requests().to_vec(),
    }
}

#[test]
fn rejected_edits_preserve_redo_and_queued_effects() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("block.text", &json!({"slide":0,"block":0,"html":"edited"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let before = observe(&s);
    assert!(
        s.execute(
            "archive.apply",
            &json!({"files":[{"member":"first","base64":""},{"member":"index.html","remove":true}]})
        )
        .is_err()
    );
    assert_eq!(observe(&s), before);
}

#[test]
fn damaged_stage_is_preserved_until_an_explicit_undoable_repair() {
    for (body, why) in [(&b"{broken"[..], "valid JSON"), (b"\xff", "UTF-8"), (br#"{"lythos":2}"#, "unsupported")] {
        let mut s = Session::new();
        s.execute("file.new", &json!({})).unwrap();
        s.execute("archive.add", &json!({"member":"stage.json","base64":lythos_engine::cmd::base64_encode(body)}))
            .unwrap();
        assert!(s.doc().unwrap().stage_error().unwrap().contains(why));
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"Kept"})).unwrap();
        for (cmd, p) in [
            ("design.camera", json!({"move":"cut"})),
            ("deck.page_size", json!({"size":"4:3"})),
            ("deck.macros", json!({"macros":null})),
        ] {
            let before = observe(&s);
            assert_eq!(s.execute(cmd, &p).unwrap_err().code(), "malformed_member");
            assert_eq!(observe(&s), before);
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("kept.lys");
        s.execute("file.save_as", &json!({"path":path})).unwrap();
        s.execute("file.open", &json!({"path":path})).unwrap();
        assert_eq!(&s.doc().unwrap().archive().get("stage.json").unwrap().bytes[..], body);
        assert_eq!(s.block(0, 0).unwrap().title.as_deref(), Some("Kept"));
        s.execute("archive.remove", &json!({"member":"stage.json"})).unwrap();
        s.execute("design.camera", &json!({"move":"cut"})).unwrap();
        for _ in 0..2 {
            s.execute("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(&s.doc().unwrap().archive().get("stage.json").unwrap().bytes[..], body);
    }
}

#[test]
fn typed_text_and_legacy_targets_share_validation_and_effects() {
    use lythos_engine::cmd::block::SetBlockText;
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let context = s.doc().unwrap().context();
    let edit = || SetBlockText::at(0, 0, "First".into());
    s.execute_typed(context, edit()).unwrap();
    let id = s.block(0, 0).unwrap().id.clone().unwrap();
    let before = observe(&s);
    assert_eq!(s.execute_typed(context, edit()).unwrap_err().code(), "stale_revision");
    for p in [
        json!({"html":"x"}),
        json!({"slide":0,"block":1,"html":"x"}),
        json!({"slide":0,"block":0,"html":"x".repeat(262145)}),
    ] {
        assert!(s.execute("block.text", &p).is_err());
    }
    assert_eq!(before, observe(&s));
    for target in [json!({"slide":0,"block":0}), json!({"slide":0,"block":id})] {
        for nested in [false, true] {
            let mut p = if nested { json!({"target":target}) } else { target.clone() };
            p["html"] = json!("<div>A</div><div>B</div>");
            s.execute("block.text", &p).unwrap();
            assert_eq!(s.block(0, 0).unwrap().title.as_deref(), Some("A<br>B"));
            assert_eq!(s.doc().unwrap().history().undo.last().unwrap().label, "Edit text");
            assert_eq!(s.pending_requests().last(), Some(&lythos_engine::Request::Block { slide: 0, block: 0 }));
        }
    }
}

#[test]
fn generated_ids_resolve_in_a_fresh_session() {
    let mut first = Session::new();
    let mut second = Session::new();
    for s in [&mut first, &mut second] {
        s.execute("file.new", &json!({})).unwrap();
        let uid = s.doc().unwrap().uid;
        s.stage_ready(uid, vec![ShotInfo { key: "intro".into(), ..Default::default() }], 2, vec![]);
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"First"})).unwrap();
    }
    assert_ne!(first.doc().unwrap().uid, second.doc().unwrap().uid);
    let block = first.block(0, 0).unwrap().id.clone().unwrap();
    let mut both = |id: &str, params: serde_json::Value| {
        let result = first.execute(id, &params).unwrap();
        assert_eq!(second.execute(id, &params).unwrap(), result);
        result
    };
    both("block.text", json!({"slide":0,"block":block,"html":"Second"}));
    let shot = both("shot.new", json!({}));
    both("shot.hide", json!({"key":shot["key"]}));
    let label = both("label.add", json!({"group":"studio","local":[0,1,0]}));
    both("label.set", json!({"id":label["id"],"set":{"text":"Updated"}}));
    assert_eq!(first.doc().unwrap().text(), second.doc().unwrap().text());
    assert_eq!(first.doc().unwrap().stage(), second.doc().unwrap().stage());
    let apply = json!({"expected":first.doc().unwrap().context(),"files":[{"member":"notes","base64":"YWJj"}]});
    assert_eq!(second.execute("archive.apply", &apply).unwrap_err().code(), "stale_revision");
    first.execute("archive.apply", &apply).unwrap();
    assert_eq!(first.execute("archive.apply", &apply).unwrap_err().code(), "stale_revision");
    assert_eq!(&first.doc().unwrap().archive().get("notes").unwrap().bytes[..], b"abc");
}

#[test]
fn tab_switch_rejects_an_edit_for_the_previous_document() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let context = s.doc().unwrap().context();
    s.execute("file.new", &json!({})).unwrap();
    let before = observe(&s);
    let edit = lythos_engine::cmd::block::SetBlockText::at(0, 0, "First".into());
    assert!(matches!(s.execute_typed(context, edit), Err(EngineError::Stale)));
    assert_eq!(before, observe(&s));
}

#[test]
fn history_stays_bounded_and_close_releases_assets() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for i in 0..1000 {
        s.execute("block.text", &json!({"slide":0,"block":0,"html":format!("private {i}")})).unwrap();
    }
    assert_eq!(s.doc().unwrap().history().undo.len(), lythos_engine::UNDO_LIMIT);
    for _ in 0..4 {
        s.execute("archive.apply", &json!({"files":[{"member":"asset","base64":"YWFh".repeat(100_000)}]}))
            .unwrap();
    }
    let uid = s.doc().unwrap().uid;
    let asset = s.doc().unwrap().archive().get("asset").unwrap().bytes.clone();
    assert!(!asset.is_unique());
    s.thumbs.entry(uid).or_default().push(Some(("preview".into(), vec![0; 4096].into())));
    s.execute("edit.undo", &json!({})).unwrap();
    let history = &s.doc().unwrap().history();
    let undo = history.undo.iter().map(|e| e.cost).sum::<u64>();
    let redo = history.redo.iter().map(|e| e.cost).sum::<u64>();
    let thumbs = s.thumbs[&uid].iter().flatten().map(|(_, bytes)| bytes.len()).sum::<usize>();
    assert_eq!(redo, 300_000);
    assert!(undo <= lythos_engine::UNDO_BYTE_BUDGET);
    s.execute("edit.redo", &json!({})).unwrap();
    s.execute("file.close", &json!({"discard": true})).unwrap();
    assert!(asset.is_unique(), "only this test should still own the asset");
    assert!(s.thumbs.is_empty());
    eprintln!("undo {undo}, redo {redo}, synthetic thumbnail {thumbs}");
}

#[test]
fn stable_command_history_policies_and_schemas() {
    let empty = Session::new();
    let open = opened();
    let mut actual = Vec::new();
    for spec in lythos_engine::command_specs() {
        let policy = if spec.undoable { "undo" } else { "noundo" };
        let schema = spec.input_schema();
        assert_eq!(schema["type"], "object", "{}", spec.id);
        let input = if schema.get("properties").is_some() {
            assert!(
                schema["examples"].as_array().is_some_and(|a| !a.is_empty()),
                "missing example for {}",
                spec.id
            );
            "schema"
        } else {
            assert_eq!(schema["additionalProperties"], true, "{}", spec.id);
            "legacy"
        };
        assert!(!spec.label.is_empty());
        for session in [&empty, &open] {
            let info = spec.info(session);
            assert_eq!(info.enabled, info.disabled_reason.is_none());
        }
        actual.push(format!("{} {policy} {input}\n", spec.id));
    }
    actual.sort();
    assert_eq!(actual.concat(), include_str!("command-policy.txt"));
}

#[test]
fn model_publication_failure_keeps_the_previous_revision() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut archive = s.doc().unwrap().archive().clone();
    assert!(!archive.contains("stage.json"));
    for i in archive.len()..lythos_archive::MAX_MEMBERS {
        archive.set(&format!("members/{i}"), vec![], 1).unwrap();
    }
    let mut s = Session::new();
    s.add_document(lythos_engine::DocState::new(archive, Default::default(), None, "Full".into(), false));
    let before = observe(&s);
    let error = s.execute("design.camera", &json!({"move":"cut"})).unwrap_err();
    assert!(matches!(error, EngineError::Archive(lythos_archive::ArchiveError::TooManyMembers { .. })));
    assert_eq!(observe(&s), before);
    assert!(s.doc().unwrap().stage().is_none());
}

#[test]
fn a_stale_or_malformed_file_batch_cannot_turn_into_an_empty_replacement() {
    let mut s = opened();
    let context = s.doc().unwrap().context();
    s.execute("deck.title", &json!({"title":"Manual"})).unwrap();
    let before = observe(&s);
    let change = json!({"member":"text.json","base64":"e30="});
    assert!(matches!(
        s.execute("archive.apply", &json!({"expected":context,"files":[change]})),
        Err(EngineError::Stale)
    ));
    for malformed in [
        json!({"member":"index.html","content":"mistyped"}),
        json!({"member":"index.html"}),
        json!({"member":"text.json","remove":"true"}),
        json!({"member":"text.json","base64":false}),
        json!({"member":"text.json","base64":null}),
        json!({"member":"text.json","base64":"","remove":true}),
    ] {
        assert!(s.execute("archive.apply", &json!({"files":[change,malformed]})).is_err());
    }
    assert_eq!(before, observe(&s));
}

#[test]
fn an_edit_context_stays_stale_even_after_undo_restores_the_same_block() {
    let mut s = opened();
    let context = s.doc().unwrap().context();
    let params = json!({"slide":6,"block":1,"html":"Changed"});
    s.execute_at(context, "block.text", &params).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let before = observe(&s);
    let edit = lythos_engine::cmd::block::SetBlockText::at(6, 1, "Late".into());
    assert!(matches!(s.execute_typed(context, edit), Err(EngineError::Stale)));
    assert!(matches!(s.execute_at(context, "block.text", &params), Err(EngineError::Stale)));
    assert_eq!(before, observe(&s));
}

#[test]
fn links_and_word_joiners_survive_formatting_history_and_reopening() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let t = json!({"slide":0,"block":0});
    let words = "می\u{200c}روم 👩\u{200d}🔬 A\u{2060}B";
    s.execute("block.text", &json!({"target":t,"html":words})).unwrap();
    s.execute("insert.link", &json!({"target":t,"href":"https://example.org/?a=1&b=2"})).unwrap();
    let check = |s: &Session| {
        let title = s.block(0, 0).unwrap().title.as_deref().unwrap();
        assert!(title.contains(words), "{title}");
        assert!(title.contains(r#"href="https://example.org/?a=1&amp;b=2""#), "{title}");
    };
    for id in ["format.bold", "format.italic", "edit.undo", "edit.redo"] {
        s.execute(id, &json!({"target":t})).unwrap();
        check(&s);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rich.lys");
    s.execute("file.save_as", &json!({"path":path})).unwrap();
    s.execute("file.open", &json!({"path":path})).unwrap();
    check(&s);
}
