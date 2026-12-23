//! Export in the engine: folder, zip and standalone HTML export of the reference deck.

use lythos_engine::Session;
use serde_json::json;

use super::opened;

#[test]
fn an_exported_folder_equals_the_archive_members_byte_for_byte() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("deck");
    let r = s.execute("export.folder", &json!({ "to": out })).unwrap();
    assert_eq!(r["files"], 12);
    for (path, e) in s.doc().unwrap().archive.iter() {
        assert_eq!(std::fs::read(out.join(path)).unwrap(), e.bytes.to_vec(), "{path}");
    }
    // A folder that already holds something is not written into without a yes.
    assert!(s.execute("export.folder", &json!({ "to": out })).is_err());
    assert!(s.execute("export.folder", &json!({ "to": out, "confirmed": true })).is_ok());
}

#[test]
fn a_zip_holds_every_member_under_a_wrapper_and_imports_back() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("deck.zip");
    s.execute("export.zip", &json!({ "to": out })).unwrap();
    let mut s2 = Session::new();
    let r = s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(r["files"], 12);
    for (path, e) in s.doc().unwrap().archive.iter() {
        assert_eq!(s2.doc().unwrap().archive.get(path).map(|x| x.bytes.to_vec()), Some(e.bytes.to_vec()), "{path}");
    }
}

#[test]
fn the_standalone_html_plays_offline_and_reopens_with_every_member_identical() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("deck.html");
    let r = s.execute("export.html", &json!({ "to": out })).unwrap();
    assert!(r["bytes"].as_u64().unwrap() > 2_000_000);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(!html.contains("src=\"http") && !html.contains("href=\"http"), "nothing is fetched from the network");
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    // The copy carries the runtime it needs; every member the deck had comes back unchanged.
    for (path, e) in s.doc().unwrap().archive.iter() {
        assert_eq!(s2.doc().unwrap().archive.get(path).map(|x| x.bytes.to_vec()), Some(e.bytes.to_vec()), "{path}");
    }
    assert!(s2.doc().unwrap().archive.contains("lythos.js"), "the runtime the page needs travels in the file");
    assert!(s.doc().unwrap().archive.get("lythos.js").is_none(), "exporting does not change the deck");
}
