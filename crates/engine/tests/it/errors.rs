use lythos_archive::Archive;
use lythos_engine::{Session, ShotInfo};
use serde_json::json;

fn deck_with(change: impl FnOnce(&mut Archive)) -> (tempfile::TempDir, String) {
    let mut a = Archive::open(std::path::Path::new(&super::fixture())).unwrap().0;
    change(&mut a);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.lys");
    a.save(&path, 1).unwrap();
    let p = path.to_string_lossy().into_owned();
    (dir, p)
}

#[test]
fn a_file_that_is_not_a_tar_or_is_truncated_fails_to_open_and_nothing_opens() {
    let dir = tempfile::tempdir().unwrap();
    let junk = dir.path().join("junk.lys");
    std::fs::write(&junk, b"this is not a tar file at all, and it is longer than a header block would be?")
        .unwrap();
    let mut s = Session::new();
    let e = s.execute("file.open", &json!({ "path": junk })).unwrap_err().to_string();
    assert!(!e.is_empty());
    assert!(s.documents().is_empty(), "nothing opened");
    let full = std::fs::read(super::fixture()).unwrap();
    let cut = dir.path().join("cut.lys");
    std::fs::write(&cut, &full[..full.len() / 2]).unwrap();
    assert!(s.execute("file.open", &json!({ "path": cut })).is_err());
    assert!(s.documents().is_empty());
}

#[test]
fn importing_without_a_page_leaves_the_current_deck_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = super::opened();
    let uid = session.doc().unwrap().uid;
    let zip = dir.path().join("empty.zip");
    std::fs::write(&zip, lythos_archive::convert::export_zip(&Archive::default(), "empty").unwrap()).unwrap();
    for path in [dir.path(), &zip] {
        let error = session.execute("file.open", &json!({ "path": path })).unwrap_err();
        assert!(error.to_string().contains("index.html"), "{error}");
        assert_eq!(session.doc().unwrap().uid, uid);
    }
}

#[test]
fn text_json_that_is_not_json_opens_play_only_with_the_line_of_the_error() {
    let (_d, p) = deck_with(|a| a.set("text.json", b"{\n \"slides\": [\n  oops\n ]\n}".to_vec(), 1).unwrap());
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": p })).unwrap();
    let d = s.doc().unwrap();
    assert_eq!(d.level as u8, 0, "level 0");
    assert!(d.text_error().is_some_and(|e| e.contains("line 3")), "{:?}", d.text_error());
}

#[test]
fn a_page_with_a_different_number_of_cards_than_text_json_has_slides_drops_to_play_only() {
    let mut s = super::opened();
    let uid = s.doc().unwrap().uid;
    let shots = |n: usize| {
        (0..n)
            .map(|i| serde_json::from_value::<ShotInfo>(json!({ "key": format!("k{i}"), "card": i })).unwrap())
            .collect::<Vec<_>>()
    };
    s.stage_ready(uid, shots(30), 2, vec![]);
    assert!(
        s.doc().unwrap().level as u8 >= 2 && s.doc().unwrap().level_note.is_none(),
        "30 slides, 30 cards: fine"
    );
    s.stage_ready(uid, shots(5), 2, vec![]);
    let d = s.doc().unwrap();
    assert_eq!(d.level as u8, 0);
    let note = d.level_note.as_ref().unwrap();
    assert!(note.contains("30 slides") && note.contains("5 cards"), "{note}");
    s.stage_ready(uid, shots(30), 2, vec![]);
    assert!(s.doc().unwrap().level as u8 >= 2 && s.doc().unwrap().level_note.is_none());
}

#[test]
fn a_mismatch_blocks_both_edit_adapters_until_the_page_agrees_even_after_history_changes() {
    use lythos_engine::{EngineError, cmd::block::SetBlockText, model::Level};
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("block.text", &json!({"slide":0,"block":0,"html":"Valid"})).unwrap();
    let uid = s.doc().unwrap().uid;
    let shot = |card| ShotInfo { key: format!("k{card}"), card, ..Default::default() };
    s.stage_ready(uid, vec![shot(0), shot(1)], 2, vec![]);
    for action in ["edit.undo", "edit.redo"] {
        let before = super::observe(&s);
        let context = s.doc().unwrap().context();
        let cmd = SetBlockText::at(0, 0, "Rejected".into());
        assert!(matches!(s.execute_typed(context, cmd), Err(EngineError::Disabled(..))));
        assert!(matches!(
            s.execute("block.text", &json!({"slide":0,"block":0,"html":"Rejected"})),
            Err(EngineError::Disabled(..))
        ));
        assert_eq!(super::observe(&s), before);
        assert!(s.commands().iter().any(|c| c.id == "block.text" && !c.enabled));
        s.execute(action, &json!({})).unwrap();
        assert_eq!(s.doc().unwrap().level, Level::PlayOnly);
        assert!(s.doc().unwrap().level_note.is_some());
    }
    s.execute("archive.add", &json!({"member":"notes.txt"})).unwrap();
    assert_eq!(s.doc().unwrap().level, Level::PlayOnly);
    s.stage_ready(uid, vec![shot(0)], 2, vec![]);
    s.execute("block.text", &json!({"slide":0,"block":0,"html":"Editable again"})).unwrap();
}

#[test]
fn a_block_with_none_of_the_kind_keys_is_kept_and_written_back() {
    let (_d, p) = deck_with(|a| {
        let mut t: serde_json::Value = serde_json::from_slice(&a.get("text.json").unwrap().bytes).unwrap();
        t["slides"][0]["blocks"].as_array_mut().unwrap().push(json!({ "mystery": { "a": 1 } }));
        a.set("text.json", serde_json::to_vec_pretty(&t).unwrap(), 1).unwrap();
    });
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": p })).unwrap();
    let before = s.doc().unwrap().text().unwrap().slides[0].blocks.len();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("o.lys");
    s.execute("block.text", &json!({ "target": { "slide": 1, "block": 1 }, "html": "edit elsewhere" })).unwrap();
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let back = Archive::open(&out).unwrap().0;
    let text = String::from_utf8_lossy(&back.get("text.json").unwrap().bytes).into_owned();
    assert!(text.contains("mystery"), "the unknown block is preserved");
    assert_eq!(before, 6);
}

#[test]
fn an_engine_without_the_anchors_is_level_one_and_scene_commands_say_why() {
    let (_d, p) = deck_with(|a| a.set("app.js", b"console.log('no anchors here');\n".to_vec(), 1).unwrap());
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": p })).unwrap();
    assert_eq!(s.doc().unwrap().level as u8, 1);
    assert!(s.execute("label.set", &json!({ "id": "0:x", "set": { "dx": 1 } })).is_err());
}

#[test]
fn a_block_of_more_than_256_kib_of_html_is_refused() {
    let mut s = super::opened();
    let big = "x".repeat(257 * 1024);
    let e = s
        .execute("block.text", &json!({ "target": { "slide": 6, "block": 1 }, "html": big }))
        .unwrap_err()
        .to_string();
    assert!(e.contains("256 KiB"), "{e}");
}
