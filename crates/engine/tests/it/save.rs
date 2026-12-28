use lythos_engine::{Session, recent::Recent, thumbs};
use serde_json::json;
use std::time::Instant;

use super::opened;

fn title(s: &Session, slide: usize) -> String {
    s.doc().unwrap().text().unwrap().slides[slide].blocks[1].title.clone().unwrap_or_default()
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
    let blocked = dir.path().join("blocked.lys");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("x"), b"x").unwrap();
    let uid = s.doc().unwrap().uid;
    s.thumbs.insert(uid, vec![Some(("preview".into(), vec![1, 2, 3].into()))]);
    let err = s.execute("file.save_as", &json!({ "path": blocked })).unwrap_err().to_string();
    assert!(err.contains("blocked.lys"), "the message names the file: {err}");
    assert!(s.doc().unwrap().is_dirty(), "still unsaved");
    assert!(!s.doc().unwrap().archive().contains(thumbs::MANIFEST));
    assert_eq!(title(&s, 6), "Unsaved", "nothing in memory was lost");
    for id in ["file.save", "file.save_as"] {
        let err = s.execute(id, &json!({ "path": out })).unwrap_err();
        assert_eq!(err.code(), "destination_exists");
        assert!(s.doc().unwrap().is_dirty());
        assert_eq!(std::fs::read(&out).unwrap(), b"the original file");
    }
    s.execute("file.save_as", &json!({ "path": out, "overwrite": true })).unwrap();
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
    assert!(s.doc().unwrap().text_error().is_some());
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
    assert_eq!(s.doc().unwrap().archive().source, Some(dir.path().join("talk.lys")));
    s.redo().unwrap();
    assert!(s.doc().unwrap().is_dirty());
    assert!(s.doc().unwrap().archive().contains("first"));
}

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
    assert!(
        s.recent.items[0].path.ends_with("talk.lys") && s.recent.items[0].title == "talk",
        "{:?}",
        s.recent.items
    );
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

fn with_thumbnails() -> Session {
    let mut s = super::opened();
    let uid = s.doc().unwrap().uid;
    let shots =
        (0..30).map(|i| serde_json::from_value(json!({ "key": format!("k{i}"), "card": i })).unwrap()).collect();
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
    s.thumbs.insert(uid, vec![Some((fp0.clone(), vec![1, 2, 3].into())), None]);
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();

    let mut re = Session::new();
    re.execute("file.open", &json!({ "path": out })).unwrap();
    let ruid = re.doc().unwrap().uid;
    re.stage_ready(
        ruid,
        (0..30).map(|i| serde_json::from_value(json!({ "key": format!("k{i}"), "card": i })).unwrap()).collect(),
        2,
        Vec::new(),
    );
    let stored = thumbs::stored(re.doc().unwrap());
    assert_eq!(stored, vec![(0, fp0.clone(), vec![1, 2, 3].into())]);
    assert_eq!(thumbs::fingerprint(re.doc().unwrap(), 0), fp0, "unchanged deck, same fingerprint");

    let zip = dir.path().join("x.zip");
    re.execute("export.zip", &json!({ "to": zip })).unwrap();
    let bytes = std::fs::read(&zip).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(".lythos/"));

    re.execute(
        "block.html",
        &json!({ "target": { "slide": 0, "block": 1 }, "html": "<div class=\"mega\">A different title</div>" }),
    )
    .unwrap();
    let after = thumbs::fingerprint(re.doc().unwrap(), 0);
    assert_ne!(after, fp0, "editing slide 0 text must invalidate shot 0's thumbnail fingerprint");
}

#[test]
fn label_text_invalidates_every_shot_and_undo_restores_the_keys() {
    let mut s = with_thumbnails();
    let keys = |s: &Session| [0, 3].map(|i| thumbs::fingerprint(s.doc().unwrap(), i));
    let before = keys(&s);
    s.execute("label.text", &json!({"text":"Motivation","value":"Why"})).unwrap();
    assert!(before.iter().zip(keys(&s)).all(|(a, b)| a != &b));
    s.undo().unwrap();
    assert_eq!(keys(&s), before);
}

#[test]
fn stylesheet_changes_invalidate_all_cached_shots_and_undo_restores_their_keys() {
    let mut s = with_thumbnails();
    let keys = |s: &Session| [0, 3].map(|shot| thumbs::fingerprint(s.doc().unwrap(), shot));
    for path in ["style.css", "assets/theme/print.CSS"] {
        let before = keys(&s);
        let set = |color: &str| json!({"files":[{"member":path,"base64":lythos_engine::cmd::base64_encode(format!("body {{color:{color}}}").as_bytes())}]});
        s.execute("archive.apply", &set("red")).unwrap();
        let red = keys(&s);
        s.execute("archive.apply", &set("blue")).unwrap();
        let blue = keys(&s);
        assert!(red.iter().zip(blue).all(|(a, b)| a != &b));
        s.undo().unwrap();
        assert_eq!(keys(&s), red);
        s.undo().unwrap();
        assert_eq!(keys(&s), before);
    }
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
    println!(
        "[perf] first save {first:?}, repeat median {:?}, p95 {:?}, max {:?}",
        (samples[9] + samples[10]) / 2,
        samples[18],
        samples[19]
    );
    assert!(samples[19].as_millis() < 150);
}

#[test]
fn runtime_dependent_edits_keep_authored_javascript() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom.lys");
    for patched in [true, false] {
        let mut s = if patched { Session::new() } else { opened() };
        if patched {
            s.execute("file.new", &json!({"template":"harbour"})).unwrap();
        }
        let code = b"// authored";
        let op = if patched { "archive.replace" } else { "archive.add" };
        s.execute(op, &json!({"member":"lythos.js","base64":lythos_engine::cmd::base64_encode(code)})).unwrap();
        s.execute("file.save_as", &json!({"path":path,"overwrite":true})).unwrap();
        s.execute("insert.equation", &json!({"slide":0})).unwrap();
        assert_eq!(&s.doc().unwrap().archive().get("lythos.js").unwrap().bytes[..], code);
        s.execute("design.camera", &json!({"move":"cut"})).unwrap();
        s.execute("file.save", &json!({})).unwrap();
        let (saved, _) = lythos_archive::Archive::open(&path).unwrap();
        assert_eq!(&saved.get("lythos.js").unwrap().bytes[..], code);
    }
}

#[test]
fn text_and_placement_edits_preserve_nested_box_extensions() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let pos = json!({"x":10,"y":20,"w":30,"vendor":{"snap":[1,4]}});
    let text = json!({"slides":[{"box":pos,"blocks":[{"title":"Old","box":pos}]}]});
    let body = lythos_engine::cmd::base64_encode(text.to_string().as_bytes());
    s.execute("archive.replace", &json!({"member":"text.json","base64":body})).unwrap();
    let moved = json!({"slide":0,"block":0,"box":{"x":15,"y":25,"w":35}});
    for (id, args) in [
        ("block.text", json!({"slide":0,"block":0,"html":"New"})),
        ("card.box", json!({"slide":0,"box":moved["box"]})),
        ("block.box", moved.clone()),
        ("block.place", moved.clone()),
        ("block.boxes", json!({"items":[moved]})),
    ] {
        s.execute(id, &args).unwrap();
        let model = serde_json::to_value(s.doc().unwrap().text().unwrap()).unwrap();
        let card = &model["slides"][0];
        for obj in [card, &card["blocks"][0]] {
            assert_eq!(obj["box"]["vendor"], pos["vendor"], "{id}");
        }
    }
}

#[test]
fn routine_save_preserves_custom_runtime_stylesheet_and_unknown_cache_members() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.lys");
    let new = dir.path().join("copy.lys");
    let mut original = super::opened().doc().unwrap().archive().clone();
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

#[test]
fn replacing_image_bytes_at_the_same_path_invalidates_a_cached_preview() {
    let mut s = with_thumbnails();
    let key = |s: &Session| thumbs::fingerprint(s.doc().unwrap(), 0);
    let image = s
        .execute(
            "insert.picture",
            &json!({"slide":0,"name":"picture.png","base64":
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="}),
        )
        .unwrap();
    let original = key(&s);
    s.execute("archive.replace", &json!({"member":image["member"],"base64":"YWJj"})).unwrap();
    assert_ne!(key(&s), original);
    s.undo().unwrap();
    assert_eq!(key(&s), original);
}

#[test]
fn export_extract_and_incomplete_save_as_preserve_the_open_deck() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.lys");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("file.save_as", &json!({"path":path})).unwrap();
    let original = std::fs::read(&path).unwrap();
    s.execute("block.text", &json!({"slide":0,"block":0,"html":"Unsaved"})).unwrap();
    for params in [json!({}), json!({"path":null,"overwrite":true})] {
        assert!(s.execute("file.save_as", &params).is_err());
    }
    let alias = dir.path().join("./source.lys");
    for cmd in ["export.html", "export.zip"] {
        assert!(s.execute(cmd, &json!({"to":alias})).is_err());
    }
    assert!(s.execute("archive.extract", &json!({"to":alias,"member":"text.json"})).is_err());
    s.execute("archive.add", &json!({"member":"source.lys","base64":"eA=="})).unwrap();
    assert!(s.execute("export.folder", &json!({"to":dir.path(),"confirmed":true})).is_err());
    #[cfg(unix)]
    {
        let link = dir.path().join("out.html");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(s.execute("export.html", &json!({"to":link})).is_err());
    }
    assert!(s.doc().unwrap().is_dirty());
    assert_eq!(std::fs::read(path).unwrap(), original);
}
