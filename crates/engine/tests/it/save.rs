//! Save: what is saved is what is open, a failed save loses nothing, and a deck that did not
//! parse is written back as it was found.

use lythos_engine::{Session, recent::Recent, thumbs};
use serde_json::json;
use std::time::Instant;

use super::opened;

fn title(s: &Session, slide: usize) -> String {
    s.doc().unwrap().text.as_ref().unwrap().slides[slide].blocks[1].title.clone().unwrap_or_default()
}

#[test]
fn an_edit_is_saved_reopens_and_leaves_the_deck_clean() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("talk.lys");
    let mut s = opened();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Saved title" })).unwrap();
    assert!(s.doc().unwrap().is_dirty());
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    assert!(!s.doc().unwrap().is_dirty(), "clean after a save");
    let mut re = Session::new();
    re.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(title(&re, 6), "Saved title");
    // Saving again with `file.save` writes to the same place, and a further edit makes it dirty again.
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Second" })).unwrap();
    assert!(s.doc().unwrap().is_dirty());
    s.execute("file.save", &json!({})).unwrap();
    let mut re2 = Session::new();
    re2.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(title(&re2, 6), "Second");
}

#[test]
fn undo_after_a_save_marks_the_deck_changed_and_saves_the_undone_state() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("talk.lys");
    let mut s = opened();
    let original = title(&s, 6);
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Changed" })).unwrap();
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().is_dirty());
    s.execute("file.save", &json!({})).unwrap();
    let mut re = Session::new();
    re.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!(title(&re, 6), original);
}

#[test]
fn a_failed_save_names_the_problem_keeps_the_deck_open_and_unsaved_and_the_original_intact() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("talk.lys");
    std::fs::write(&out, b"the original file").unwrap();
    let mut s = opened();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Unsaved" })).unwrap();
    // A directory in the way: the save cannot succeed.
    let blocked = dir.path().join("blocked.lys");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("x"), b"x").unwrap();
    let uid = s.doc().unwrap().uid;
    s.thumbs.insert(uid, thumbs::ThumbCache { fingerprints: vec![Some("preview".into())], jpgs: vec![Some(vec![1, 2, 3])] });
    let err = s.execute("file.save_as", &json!({ "path": blocked })).unwrap_err().to_string();
    assert!(err.contains("blocked.lys"), "the message names the file: {err}");
    assert!(s.doc().unwrap().is_dirty(), "still unsaved");
    assert!(!s.doc().unwrap().archive.contains(thumbs::MANIFEST));
    assert_eq!(title(&s, 6), "Unsaved", "nothing in memory was lost");
    assert_eq!(std::fs::read(&out).unwrap(), b"the original file");
    // And the deck can still be saved somewhere that works.
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
}

#[test]
fn a_path_that_is_not_a_lys_file_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("talk.txt");
    let mut s = opened();
    assert!(s.execute("file.save_as", &json!({ "path": out })).is_err());
    assert!(!out.exists());
}

#[test]
fn a_deck_whose_text_did_not_parse_is_written_back_as_it_was_found() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("broken.lys");
    let mut a = lythos_archive::Archive::open(std::path::Path::new(&super::fixture())).unwrap().0;
    a.set("text.json", b"{ this is not json".to_vec(), 1).unwrap();
    a.mark_saved(1);
    a.save(&broken, 1).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": broken })).unwrap();
    assert!(s.doc().unwrap().text_error.is_some());
    let out = dir.path().join("again.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let back = lythos_archive::Archive::open(&out).unwrap().0;
    assert_eq!(&back.get("text.json").unwrap().bytes[..], b"{ this is not json");
}

#[test]
fn undo_and_redo_keep_the_save_as_path_and_count_as_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = opened();
    s.execute("archive.add", &json!({"member":"first"})).unwrap();
    s.execute("file.save_as", &json!({"path":dir.path().join("talk.lys")})).unwrap();
    s.undo().unwrap();
    assert!(s.doc().unwrap().is_dirty());
    assert_eq!(s.doc().unwrap().archive.source, Some(dir.path().join("talk.lys")));
    s.redo().unwrap();
    assert!(s.doc().unwrap().is_dirty());
    assert!(s.doc().unwrap().archive.contains("first"));
}

// File > Recent: decks opened or saved are remembered across launches.

#[test]
fn opening_and_saving_put_a_deck_on_top_and_it_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("recent.json");
    let mut s = Session::new();
    s.recent = Recent::at(Some(list.clone()));
    s.execute("file.open", &json!({ "path": super::fixture() })).unwrap();
    let out = dir.path().join("talk.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    assert_eq!(s.recent.items.len(), 2);
    assert!(s.recent.items[0].path.ends_with("talk.lys") && s.recent.items[0].title == "talk", "{:?}", s.recent.items);
    // A new session reads the same list back.
    let again = Recent::at(Some(list));
    assert_eq!(again.items, s.recent.items);
}

#[test]
fn a_deck_opened_twice_is_listed_once_and_the_list_is_capped() {
    let mut r = Recent::at(None);
    for i in 0..20 {
        r.touch(&format!("/decks/{i}.lys"), &format!("{i}"), i);
    }
    r.touch("/decks/15.lys", "15", 99);
    assert_eq!(r.items.len(), 12);
    assert_eq!(r.items[0].path, "/decks/15.lys");
    assert_eq!(r.items.iter().filter(|i| i.path == "/decks/15.lys").count(), 1);
    r.remove("/decks/15.lys");
    assert!(r.items.iter().all(|i| i.path != "/decks/15.lys"));
    r.clear();
    assert!(r.items.is_empty());
}

// Thumbnails stored in the deck: written by a save, read back with their fingerprints, never
// exported, and invalid once the shot's card text changes.

fn with_thumbnails() -> Session {
    let mut s = super::opened();
    let uid = s.doc().unwrap().uid;
    let shots = (0..4).map(|i| serde_json::from_value(json!({ "key": format!("k{i}"), "card": i })).unwrap()).collect();
    s.stage_ready(uid, shots, 2, Vec::new());
    s
}

#[test]
fn a_save_stores_current_thumbnails_and_the_fingerprint_tracks_the_card_text() {
    let mut s = with_thumbnails();
    let (fp0, fp3) = {
        let d = s.doc().unwrap();
        (thumbs::fingerprint(d, 0), thumbs::fingerprint(d, 3))
    };
    assert_ne!(fp0, fp3, "shots of different cards differ");
    let uid = s.doc().unwrap().uid;
    s.thumbs.insert(uid, thumbs::ThumbCache { fingerprints: vec![Some(fp0.clone()), None], jpgs: vec![Some(vec![1, 2, 3]), None] });
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();

    let mut re = Session::new();
    re.execute("file.open", &json!({ "path": out })).unwrap();
    let ruid = re.doc().unwrap().uid;
    re.stage_ready(ruid, (0..4).map(|i| serde_json::from_value(json!({ "key": format!("k{i}"), "card": i })).unwrap()).collect(), 2, Vec::new());
    let stored = thumbs::stored(re.doc().unwrap());
    assert_eq!(stored, vec![(0, fp0.clone(), vec![1, 2, 3])]);
    assert_eq!(thumbs::fingerprint(re.doc().unwrap(), 0), fp0, "unchanged deck, same fingerprint");

    // Exports leave them out.
    let zip = dir.path().join("x.zip");
    re.execute("export.zip", &json!({ "to": zip })).unwrap();
    let bytes = std::fs::read(&zip).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(".lythos/"));

    // Editing the first card's text changes shot 0's fingerprint.
    re.execute("block.html", &json!({ "target": { "slide": 0, "block": 1 }, "html": "<div class=\"mega\">A different title</div>" })).unwrap();
    let after = thumbs::fingerprint(re.doc().unwrap(), 0);
    assert_ne!(after, fp0, "editing slide 0 text must invalidate shot 0's thumbnail fingerprint");
}

// Performance budgets that need no browser (run with `--ignored --nocapture`).

#[test]
#[ignore = "timing budget for a dedicated performance runner"]
fn save_of_the_reference_deck_is_under_150_ms() {
    let mut s = super::opened();
    s.execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": "Timed" })).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("t.lys");
    let t = Instant::now();
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let first = t.elapsed();
    let mut samples = Vec::new();
    for n in 0..20 {
        s.execute("block.text", &json!({"slide":6,"block":1,"html":format!("Timed {n}")})).unwrap();
        let t = Instant::now();
        s.execute("file.save", &json!({"path":out})).unwrap();
        samples.push(t.elapsed());
    }
    samples.sort();
    println!("[perf] first save {first:?}, repeat median {:?}, p95 {:?}, max {:?}", (samples[9] + samples[10]) / 2, samples[18], samples[19]);
    assert!(samples[19].as_millis() < 150);
}

#[test]
fn routine_save_preserves_custom_runtime_stylesheet_and_unknown_cache_members() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.lys");
    let new = dir.path().join("copy.lys");
    let mut original = super::opened().doc().unwrap().archive.clone();
    for (name, body) in [
        ("lythos.js", "// authored loader"),
        ("katex.css", "/* author's stylesheet */"),
        (".lythos/future-feature", "untouched"),
        ("stage.json", "{malformed"),
    ] {
        original.set(name, body.as_bytes().to_vec(), 0).unwrap();
    }
    original.save(&old, 1).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path":old})).unwrap();
    assert!(!s.doc().unwrap().is_dirty());
    s.thumbs.entry(s.doc().unwrap().uid).or_default();
    s.execute("file.save_as", &json!({"path":new})).unwrap();
    let (saved, _) = lythos_archive::Archive::open(&new).unwrap();
    assert_eq!(saved.len(), original.len());
    for (path, entry) in original.iter() {
        assert_eq!(saved.get(path).unwrap().bytes, entry.bytes, "{path}");
    }
}
