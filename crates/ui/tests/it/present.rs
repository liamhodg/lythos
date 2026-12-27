//! Fullscreen is for presenting: the deck plays, and nothing on it can be changed until the show
//! is left. The two-display presenter view keeps its editor.

use super::{live_app, on_slide_7, ready, say};
use lythos_ui::present::Show;
use lythos_ui::{LythosApp, StageKey};
use serde_json::json;
use std::time::Instant;

fn ready_app() -> LythosApp {
    let (mut app, log) = live_app();
    say(&log, 1, ready(8));
    app.logic(&egui::Context::default());
    on_slide_7(&mut app);
    app
}

fn fullscreen(app: &mut LythosApp, on: bool) {
    app.present.show = Some(Show { started: Instant::now(), last_move: Instant::now(), fullscreen: on, top_until: None });
}

fn title(app: &LythosApp) -> Option<String> {
    app.session.active().unwrap().text.as_ref().unwrap().slides[6].blocks[1].title.clone()
}

#[test]
fn no_command_that_changes_the_deck_runs_while_the_stage_is_fullscreen() {
    let mut app = ready_app();
    let before = title(&app);
    fullscreen(&mut app, true);
    assert!(app.edits_locked());
    for (id, p) in [
        ("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Changed" })),
        ("block.style", json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontSize": "60px" } })),
        ("insert.text", json!({ "kind": "text" })),
        ("insert.equation", json!({})),
        ("shot.new", json!({})),
        ("scene.speed", json!({ "value": 2.0 })),
        ("edit.undo", json!({})),
        ("block.delete", json!({ "targets": [{ "slide": 6, "block": 1 }] })),
    ] {
        assert!(app.run(id, p).is_none(), "{id} must be refused");
    }
    assert_eq!(title(&app), before);
    assert!(app.toast.is_some(), "the refusal says why");
}

#[test]
fn moving_around_still_works_in_fullscreen_and_editing_returns_when_it_is_left() {
    let mut app = ready_app();
    fullscreen(&mut app, true);
    assert!(app.run("nav.goto", json!({ "shot": 3, "travel": false })).is_some());
    app.begin_edit(6, 1, None);
    assert!(app.editing.is_none(), "no text edit starts");
    app.open_latex(6, 1);
    assert!(app.eq.latex.is_none(), "no LaTeX panel opens");
    app.press_stage_key(StageKey::Right);
    fullscreen(&mut app, false);
    assert!(!app.edits_locked());
    assert!(app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Changed" })).is_some());
}

#[test]
fn the_presenter_view_with_two_displays_keeps_its_editor() {
    let mut app = ready_app();
    // Presenting through an audience window leaves the editor window as it is.
    fullscreen(&mut app, false);
    app.present.audience_open = true;
    assert!(!app.edits_locked());
    assert!(app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Changed" })).is_some());
}

#[test]
fn a_show_never_starts_on_a_hidden_slide() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(8));
    app.logic(&egui::Context::default());
    let key = |app: &LythosApp, i: usize| app.session.active().unwrap().live.shots[i].key.clone();
    let (k0, k1) = (key(&app, 0), key(&app, 1));
    app.run("shot.hide", json!({ "key": k0 })).unwrap();
    app.logic(&egui::Context::default());
    say(&log, 1, ready(8));
    app.logic(&egui::Context::default());
    log.borrow_mut().sent.clear();
    app.start_show(lythos_ui::ShowFrom::Beginning);
    app.logic(&egui::Context::default());
    let gotos: Vec<_> = log.borrow().sent.iter().filter(|m| m["op"] == "goto").map(|m| m["shot"].as_u64().unwrap()).collect();
    assert_eq!(gotos.last(), Some(&1), "from the beginning skips the hidden first slide: {gotos:?}");
    // Two hidden in a row.
    app.end_show();
    app.run("shot.hide", json!({ "key": k1 })).unwrap();
    app.logic(&egui::Context::default());
    say(&log, 1, ready(8));
    app.logic(&egui::Context::default());
    log.borrow_mut().sent.clear();
    app.start_show(lythos_ui::ShowFrom::Beginning);
    app.logic(&egui::Context::default());
    let gotos: Vec<_> = log.borrow().sent.iter().filter(|m| m["op"] == "goto").map(|m| m["shot"].as_u64().unwrap()).collect();
    assert_eq!(gotos.last(), Some(&2), "{gotos:?}");
}

#[test]
fn an_export_leaves_hidden_slides_out() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(8));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    for i in [0, 1] {
        let k = app.session.active().unwrap().live.shots[i].key.clone();
        app.run("shot.hide", json!({ "key": k })).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    app.ui.export.range = 0;
    app.ui.export.kind = 0;
    app.start_export_to(dir.path().join("out.pdf"));
    assert!(log.borrow().opened.iter().any(|(_, r, _)| matches!(r, lythos_ui::PageRole::Export)), "the export page opened");
    let id = log.borrow().opened.len() as u64;
    // An export page reports the same ordered shots as the live page. The
    // export plan selects visible shots before sending any settle request.
    say(&log, id, ready(8));
    for _ in 0..6 {
        app.logic(&ctx);
    }
    let asked: Vec<u64> = log.borrow().sent.iter().filter(|m| m["op"] == "settle").map(|m| m["shot"].as_u64().unwrap()).collect();
    assert_eq!(asked.first(), Some(&2), "the first request must target the first visible shot");
    assert!(!asked.contains(&0) && !asked.contains(&1), "hidden slides were exported: {asked:?}");
}

fn second_copy(dir: &std::path::Path) -> std::path::PathBuf {
    let to = dir.join("second.lys");
    std::fs::copy(format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR")), &to).unwrap();
    to
}

/// Whatever was half done in one deck (a LaTeX panel, a drag, a text edit, a thumbnail run) must
/// not leak into the deck that is opened next.
#[test]
fn opening_a_second_deck_leaves_nothing_of_the_first_behind() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(8));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    let first = app.session.active().unwrap().uid;
    app.open_latex(6, 1);
    app.begin_edit(6, 1, None);
    let dir = tempfile::tempdir().unwrap();
    app.run("file.open", json!({ "path": second_copy(dir.path()) })).unwrap();
    app.logic(&ctx);
    let second = app.session.active().unwrap().uid;
    assert_ne!(first, second);
    assert!(app.eq.latex.is_none(), "the LaTeX panel of the first deck is still open over the second");
    assert!(app.eq.popover.is_none());
    assert!(app.editing.is_none());
    assert_eq!(app.thumbs.doc, None, "thumbnails of the first deck are still on show");
    assert!(app.thumbs.images.is_empty());
    assert!(!app.session.documents().iter().find(|d| d.uid == first).unwrap().is_dirty(), "switching away must not mark the first deck changed");
    // Switching back works and the first deck keeps its edits.
    app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "In the second" })).unwrap();
    let i = app.session.documents().iter().position(|d| d.uid == first).unwrap();
    app.session.set_active(i);
    app.logic(&ctx);
    let t = app.session.active().unwrap().text.as_ref().unwrap().slides[6].blocks[1].title.clone();
    assert_ne!(t.as_deref(), Some("In the second"), "an edit made in the second deck landed in the first");
}

#[test]
fn opening_another_deck_commits_pending_typing_and_keeps_code_drafts_separate() {
    let (mut app, log) = live_app();
    let ctx = egui::Context::default();
    say(&log, 1, ready(8));
    app.logic(&ctx);
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op":"text.input", "slide":6, "block":1, "html":"Last words"}));
    app.logic(&ctx);
    app.ui.code.member = "app.js".into();
    app.ui.code.buf = "draft".into();
    app.run("file.new", json!({})).unwrap();
    app.logic(&ctx);
    assert!(app.ui.code.member.is_empty() && app.ui.code.buf.is_empty());
    app.session.set_active(0);
    app.logic(&ctx);
    assert_eq!(app.ui.code.buf, "draft");
    assert_eq!(app.session.doc().unwrap().text.as_ref().unwrap().slides[6].blocks[1].title.as_deref(), Some("Last words"));
}

#[test]
fn a_move_asked_while_the_page_reloads_is_held_and_made_once_it_is_back() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(8));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    // Many structural edits and a jump, all in one frame.
    for _ in 0..4 {
        app.run("shot.duplicate", json!({})).unwrap();
    }
    app.run("nav.goto", json!({ "shot": 3, "travel": false })).unwrap();
    app.run("nav.next", json!({})).unwrap();
    log.borrow_mut().sent.clear();
    log.borrow_mut().reloaded.clear();
    app.logic(&ctx);
    assert!(log.borrow().reloaded.iter().filter(|p| p.0 == 1).count() <= 1, "a burst of edits reloads the page once: {:?}", log.borrow().reloaded);
    assert!(log.borrow().sent.iter().all(|m| m["op"] != "goto"), "the page would drop a jump sent while it reloads");
    say(&log, 1, ready(8));
    app.logic(&ctx);
    let gotos: Vec<u64> = log.borrow().sent.iter().filter(|m| m["op"] == "goto").map(|m| m["shot"].as_u64().unwrap()).collect();
    assert!(gotos.contains(&3), "the jump is made once the page is ready: {gotos:?}");
}
