use super::{ready, say};
use egui_kittest::kittest::Queryable;
use lythos_engine::Session;
use lythos_ui::{LythosApp, NullLog, NullStage, Services};
use serde_json::json;
use std::{cell::RefCell, path::PathBuf, rc::Rc};

fn temp_deck(dir: &std::path::Path) -> PathBuf {
    let to = dir.join("talk.lys");
    std::fs::copy(format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR")), &to)
        .unwrap();
    to
}

fn app_on(path: &std::path::Path, services: Services) -> (LythosApp, Rc<RefCell<NullLog>>) {
    let log = Rc::new(RefCell::new(NullLog::default()));
    let mut app = LythosApp::new(Box::new(NullStage::with_log(log.clone())), services);
    app.run("file.open", json!({ "path": path })).expect("open");
    super::use_synthetic_cards(&mut app);
    let ctx = egui::Context::default();
    app.logic(&ctx);
    say(&log, 1, ready(8));
    app.logic(&ctx);
    app.run("nav.goto", json!({ "shot": 2, "travel": false })).expect("goto");
    app.logic(&ctx);
    (app, log)
}

fn saved_title(path: &std::path::Path) -> String {
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    s.doc().unwrap().text().unwrap().slides[6].blocks[1].title.clone().unwrap_or_default()
}

#[test]
fn reload_keeps_unsaved_work_until_the_file_can_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, _) = app_on(&path, Services::default());
    let uid = app.session.doc().unwrap().uid;
    app.run("block.text", json!({"target": {"slide": 6, "block": 1}, "html": "Unsaved"})).unwrap();
    std::fs::write(&path, b"incomplete").unwrap();
    app.bars_pump_for_test();
    app.reload_from_disk();
    assert_eq!(app.session.doc().unwrap().uid, uid);
    assert_eq!(app.session.block(6, 1).unwrap().title.as_deref(), Some("Unsaved"));
    assert!(app.session.doc().unwrap().is_dirty());
    assert!(app.bars.changed(app.session.doc().unwrap()));

    temp_deck(dir.path());
    app.reload_from_disk();
    assert_eq!(app.session.documents().len(), 1);
    assert_ne!(app.session.doc().unwrap().uid, uid);
    assert!(!app.session.doc().unwrap().is_dirty());
    assert!(!app.bars.changed(app.session.doc().unwrap()));
}

#[test]
fn text_still_being_typed_is_in_the_saved_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, log) = app_on(&path, Services::default());
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": "Typed and not yet committed"}));
    app.logic(&egui::Context::default());
    assert!(save_and_wait(&mut app, false), "the save worked");
    assert_eq!(saved_title(&path), "Typed and not yet committed");
}

#[test]
fn command_s_saves_the_deck() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, _log) = app_on(&path, Services::default());
    app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Saved by the keyboard" }))
        .unwrap();
    let copy = dir.path().join("copy.lys");
    app.services.pick_save = Some(Box::new(move |_| Some(copy.clone())));
    let mut h = super::harness(app);
    h.run();
    super::tap(&mut h, egui::Key::S, egui::Modifiers::COMMAND);
    assert!(h.state().session.saves_pending());
    wait_for_saves(h.state_mut());
    assert_eq!(saved_title(&path), "Saved by the keyboard");
    assert!(!h.state().session.active().unwrap().is_dirty());

    h.state_mut().run("block.text", json!({"slide":6,"block":1,"html":"Copy only"})).unwrap();
    super::tap(&mut h, egui::Key::S, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
    wait_for_saves(h.state_mut());
    assert_eq!(saved_title(&dir.path().join("copy.lys")), "Copy only");
    assert_eq!(saved_title(&path), "Saved by the keyboard");
}

#[test]
fn saving_with_the_keyboard_keeps_the_latex_insertion_point() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_on(&temp_deck(dir.path()), Services::default());
    app.insert_equation();
    let mut h = super::harness(app);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    h.run_steps(4);
    assert!(h.state().session.saves_pending());
    wait_for_saves(h.state_mut());
    h.event(egui::Event::Text("x".to_owned()));
    h.step();
    assert_eq!(h.state().eq.latex.as_ref().unwrap().source, "x");
}

#[test]
fn a_failed_save_opens_a_dialog_and_the_deck_stays_open_and_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let blocked = dir.path().join("blocked.lys");
    std::fs::create_dir(&blocked).unwrap();
    std::fs::write(blocked.join("x"), b"x").unwrap();
    let services = Services { pick_save: Some(Box::new(move |_| Some(blocked.clone()))), ..Default::default() };
    let before = std::fs::read(&path).unwrap();
    let (mut app, _log) = app_on(&path, services);
    app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Not saved" })).unwrap();
    assert!(!save_and_wait(&mut app, true));
    assert!(app.docs.save_error.as_deref().is_some_and(|m| m.contains("blocked.lys")));
    assert!(app.session.active().unwrap().is_dirty());
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_label("Could not save");
    h.get_by_label("OK").click();
    h.run();
    assert!(h.state().docs.save_error.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), before, "the original file was not touched");
}

#[test]
fn save_as_adds_the_extension_when_the_name_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let chosen = dir.path().join("copy");
    let c2 = chosen.clone();
    let services = Services { pick_save: Some(Box::new(move |_| Some(c2.clone()))), ..Default::default() };
    let (mut app, _log) = app_on(&path, services);
    assert!(save_and_wait(&mut app, true));
    assert!(dir.path().join("copy.lys").exists());
    assert!(!chosen.exists());
}

#[test]
fn a_crashed_renderer_is_recreated_at_the_same_shot_and_three_in_a_minute_stop_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, log) = app_on(&path, Services::default());
    let ctx = egui::Context::default();
    app.session.stage_time(app.session.active().unwrap().uid, 2, 4.5, 2, false);
    log.borrow_mut().reloaded.clear();
    log.borrow_mut().crashes.push(std::time::Instant::now());
    app.logic(&ctx);
    assert!(!log.borrow().reloaded.is_empty(), "the page was reloaded");
    assert!(!app.renderer.crash_stopped);
    log.borrow_mut().sent.clear();
    say(&log, 1, ready(8));
    app.logic(&ctx);
    assert!(
        log.borrow().sent.iter().any(|m| m["op"] == "goto" && m["shot"] == 2 && m["t"] == 4.5),
        "back on shot 2 at 4.5 s"
    );
    for _ in 0..2 {
        log.borrow_mut().crashes.push(std::time::Instant::now());
        app.logic(&ctx);
    }
    assert!(app.renderer.crash_stopped);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_label_contains("keeps crashing");
}

#[test]
fn the_recent_page_lists_decks_and_a_click_opens_one_and_a_missing_one_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let gone = dir.path().join("gone.lys");
    let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
    app.session.recent.touch(&path.to_string_lossy(), "talk", 1);
    app.session.recent.touch(&gone.to_string_lossy(), "gone", 2);
    app.ui.backstage = true;
    app.ui.backstage_page = lythos_ui::backstage::Page::Recent;
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_label("Open gone");
    h.get_by_label("Open talk").click();
    h.run();
    assert_eq!(h.state().session.documents().len(), 1, "the deck opened");
    assert!(!h.state().ui.backstage, "and the page went away");
    assert!(!h.state_mut().open_recent(&gone.to_string_lossy()));
    assert!(h.state().session.recent.items.iter().all(|i| !i.path.ends_with("gone.lys")));
}

#[test]
fn command_search_filters_by_name_and_escape_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, _log) = app_on(&path, Services::default());
    app.palette = Some("duplic".to_owned());
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    assert!(
        h.query_all_by_label_contains("Duplicate").count() >= 2,
        "the palette lists matches beside the ribbon's own button"
    );
    h.get_by_label("Search commands");
    h.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert!(h.state().palette.is_none(), "Escape closed command search");
}

#[test]
fn rejected_multibyte_draft_blocks_save_navigation_and_close_until_corrected() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let original = std::fs::read(&path).unwrap();
    let (mut app, log) = app_on(&path, Services::default());
    let ctx = egui::Context::default();
    app.begin_edit(6, 1, None);
    let limit = "é".repeat(128 * 1024);
    let too_large = format!("{limit}x");
    say(&log, 1, json!({"op":"text.input","slide":6,"block":1,"html":too_large}));
    app.logic(&ctx);
    assert!(!save_and_wait(&mut app, false));
    assert!(app.run("nav.goto", json!({"shot":3})).is_none());
    assert!(app.run("file.close", json!({})).is_none());
    say(&log, 1, json!({"op":"edit.ended"}));
    app.logic(&ctx);
    let draft = app.edit.active.as_ref().unwrap();
    assert!(draft.dirty);
    assert_eq!(draft.html, too_large);
    assert_ne!(draft.committed, too_large);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    say(&log, 1, json!({"op":"text.input","slide":6,"block":1,"html":limit}));
    app.logic(&ctx);
    assert!(save_and_wait(&mut app, false));
    assert_eq!(saved_title(&path), limit);
    app.end_edit();
    say(&log, 1, json!({"op":"edit.ended"}));
    app.logic(&ctx);
    assert_eq!(app.session.doc().unwrap().history().undo.len(), 1);
}

#[test]
fn changed_target_does_not_acknowledge_a_rejected_draft() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, log) = app_on(&path, Services::default());
    let original = std::fs::read(&path).unwrap();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op":"text.input","slide":6,"block":1,"html":"draft"}));
    app.logic(&egui::Context::default());
    app.session.execute("block.text", &json!({"slide":6,"block":1,"html":"other"})).unwrap();
    app.end_edit();
    say(&log, 1, json!({"op":"edit.ended"}));
    app.logic(&egui::Context::default());
    assert!(!save_and_wait(&mut app, false));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(app.edit.active.as_ref().unwrap().html, "draft");
    assert!(app.edit.active.as_ref().unwrap().dirty);
}

#[test]
fn browser_only_draft_rejects_late_input_and_recovers_after_correction() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, log) = app_on(&path, Services::default());
    let ctx = egui::Context::default();
    app.begin_edit(6, 1, None);
    for msg in [
        json!({"op":"text.limit","slide":6,"block":1,"editId":1,"sequence":2}),
        json!({"op":"text.input","slide":6,"block":1,"editId":1,"sequence":1,"html":"old"}),
        json!({"op":"edit.ended","editId":1}),
    ] {
        say(&log, 1, msg);
    }
    app.logic(&ctx);
    assert!(!save_and_wait(&mut app, false));
    assert!(app.edit.active.as_ref().unwrap().dirty);
    say(&log, 1, json!({"op":"text.input","slide":6,"block":1,"editId":1,"sequence":3,"html":"fixed"}));
    app.logic(&ctx);
    assert!(save_and_wait(&mut app, false));
    assert_eq!(saved_title(&path), "fixed");
    assert_eq!(app.session.doc().unwrap().history().undo.len(), 1);
}

fn save_and_wait(app: &mut LythosApp, as_new: bool) -> bool {
    if !app.request_save(as_new) {
        return false;
    }
    wait_for_saves(app);
    app.docs.save_error.is_none()
}

fn wait_for_saves(app: &mut LythosApp) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.session.saves_pending() {
        assert!(std::time::Instant::now() < deadline, "save timed out");
        app.logic(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn background_save_acknowledges_only_its_revision_after_switching_decks() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, _) = app_on(&path, Services::default());
    app.run("block.text", json!({"slide":6,"block":1,"html":"Written revision"})).unwrap();
    let ctx = app.session.doc().unwrap().context();
    assert!(app.request_save(false));
    app.run("block.text", json!({"slide":6,"block":1,"html":"Newer revision"})).unwrap();
    assert!(!app.request_save(false));
    app.run("file.new", json!({})).unwrap();
    let other = app.session.doc().unwrap().context();
    wait_for_saves(&mut app);
    assert_eq!(app.session.doc().unwrap().context(), other);
    assert!(app.session.doc().unwrap().path.is_none());
    assert_eq!(saved_title(&path), "Written revision");
    let d = app.session.document(ctx.document).unwrap();
    assert_eq!(d.saved_revision(), ctx.revision);
    assert!(d.is_dirty());
    assert_eq!(d.block(6, 1).unwrap().title.as_deref(), Some("Newer revision"));
}

#[test]
fn failed_background_save_reports_the_source_without_changing_another_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let target = dir.path().join("unwritable.lys");
    std::fs::create_dir(&target).unwrap();
    let (mut app, _) =
        app_on(&path, Services { pick_save: Some(Box::new(move |_| Some(target.clone()))), ..Default::default() });
    app.run("block.text", json!({"slide":6,"block":1,"html":"Still here"})).unwrap();
    assert!(app.request_save(true));
    assert!(app.run("file.close", json!({})).is_none());
    app.run("file.new", json!({})).unwrap();
    wait_for_saves(&mut app);
    let failed = app.docs.save_error.unwrap();
    assert!(failed.contains("talk") && failed.contains("unwritable.lys"), "{failed}");
    assert!(app.session.documents()[0].is_dirty());
    assert_eq!(app.session.documents()[0].path.as_deref(), path.canonicalize().unwrap().to_str());
    assert!(app.session.doc().unwrap().path.is_none());
}

#[cfg(unix)]
#[test]
fn save_as_never_substitutes_a_different_filename_for_invalid_utf8() {
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let chosen = dir.path().join(std::ffi::OsString::from_vec(b"notes-\xff.lys".to_vec()));
    let other = PathBuf::from(chosen.to_string_lossy().into_owned());
    std::fs::write(&other, b"do not replace").unwrap();
    let (mut app, _) =
        app_on(&path, Services { pick_save: Some(Box::new(move |_| Some(chosen.clone()))), ..Default::default() });
    assert!(!app.request_save(true));
    assert!(app.docs.save_error.as_deref().unwrap().contains("UTF-8"));
    assert!(!app.session.saves_pending());
    assert_eq!(std::fs::read(other).unwrap(), b"do not replace");
}

#[test]
fn palette_close_preserves_recovery_until_explicit_discard_of_that_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = temp_deck(dir.path());
    let (mut app, _) = app_on(&path, Services::default());
    app.session.recovery.dir = Some(dir.path().join("recovery"));
    app.run("block.text", json!({"slide":6,"block":1,"html":"Keep me"})).unwrap();
    let keep = app.session.doc().unwrap().context();
    app.run("file.new", json!({})).unwrap();
    app.run("block.text", json!({"slide":0,"block":0,"html":"Other tab"})).unwrap();
    let other = app.session.doc().unwrap().context();
    let now = std::time::Instant::now();
    app.session.recovery_tick(now);
    app.session.recovery_tick(now + std::time::Duration::from_secs(11));
    let copies = || lythos_engine::recovery::list(&dir.path().join("recovery")).len();
    assert_eq!(copies(), 2);
    app.palette = Some("Close".to_owned());
    let mut h = super::harness(app);
    h.run();
    h.get_by_label("Close   Cmd+W").click();
    h.run();
    assert_eq!(h.state().docs.dialog, Some(lythos_ui::Dialog::Close(other)));
    assert_eq!(copies(), 2);
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(h.state().session.doc().unwrap().context(), other);
    assert_eq!(copies(), 2);
    h.state_mut().run("file.close", json!({}));
    h.run();
    h.get_by_label("Don't save").click();
    h.run();
    assert_eq!(h.state().session.doc().unwrap().context(), keep);
    assert_eq!(copies(), 1);
    assert!(!h.state().docs.quit_confirmed);
}

#[test]
fn save_all_writes_each_deck_and_keeps_the_active_tab() {
    let dir = tempfile::tempdir().unwrap();
    let first = temp_deck(dir.path());
    let second = dir.path().join("second.lys");
    std::fs::copy(&first, &second).unwrap();
    let (mut app, _) = app_on(&first, Services::default());
    app.run("block.text", json!({"slide":6,"block":1,"html":"One"})).unwrap();
    app.run("file.open", json!({"path":second})).unwrap();
    app.run("block.text", json!({"slide":6,"block":1,"html":"Two"})).unwrap();
    let active = app.session.doc().unwrap().context();
    app.docs.dialog = Some(lythos_ui::Dialog::Quit);
    let mut h = super::harness(app);
    h.run();
    h.get_by_label("Save").click();
    h.run();
    wait_for_saves(h.state_mut());
    assert_eq!(h.state().session.doc().unwrap().context(), active);
    assert_eq!(saved_title(&first), "One");
    assert_eq!(saved_title(&second), "Two");
}

#[test]
fn close_waits_for_a_successful_save_of_the_prompted_revision() {
    for newer in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_deck(dir.path());
        let (mut app, _) = app_on(&path, Services::default());
        app.run("block.text", json!({"slide":6,"block":1,"html":"Closing revision"})).unwrap();
        let mut h = super::harness(app);
        h.run();
        super::tap(&mut h, egui::Key::W, egui::Modifiers::COMMAND);
        h.get_by_label("Save").click();
        h.run();
        assert!(h.state().session.saves_pending());
        assert!(h.state().session.active().is_some());
        if newer {
            h.state_mut().run("block.text", json!({"slide":6,"block":1,"html":"Newer edit"})).unwrap();
        }
        wait_for_saves(h.state_mut());
        assert_eq!(saved_title(&path), "Closing revision");
        assert_eq!(h.state().session.active().map(|d| d.is_dirty()), newer.then_some(true));
    }
}

#[test]
fn cancelled_or_failed_save_on_close_keeps_the_tab_open() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("blocked.lys");
        std::fs::create_dir(&target).unwrap();
        let services =
            Services { pick_save: Some(Box::new(move |_| fail.then(|| target.clone()))), ..Default::default() };
        let mut app = LythosApp::new(Box::new(NullStage::default()), services);
        app.run("file.new", json!({})).unwrap();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Keep this tab"})).unwrap();
        let expected = app.session.doc().unwrap().context();
        app.run_command("file.close");
        let mut h = super::harness(app);
        h.run();
        h.get_by_label("Save").click();
        h.run();
        wait_for_saves(h.state_mut());
        assert_eq!(h.state().docs.save_error.is_some(), fail);
        assert_eq!(h.state().session.doc().unwrap().context(), expected);
        assert!(h.state().session.doc().unwrap().is_dirty());
        assert!(h.state().session.doc().unwrap().path.is_none());
    }
}

#[test]
fn stale_close_and_unapplied_code_cannot_silently_drop_work() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = app_on(&temp_deck(dir.path()), Services::default());
    let draft = app.code_draft().unwrap();
    draft.member = "index.html".into();
    draft.buf = "An unapplied change".into();
    app.run_command("file.close");
    assert!(matches!(app.docs.dialog, Some(lythos_ui::Dialog::Close(_))));
    app.run("file.new", json!({})).unwrap();
    let mut h = super::harness(app);
    h.run();
    assert!(h.state().docs.dialog.is_none());
    assert_eq!(h.state().session.documents().len(), 2);
}

#[test]
fn a_mismatched_listing_prevents_the_stage_from_starting_an_edit() {
    let log = Rc::new(RefCell::new(NullLog::default()));
    let mut app = LythosApp::new(Box::new(NullStage::with_log(log.clone())), Services::default());
    app.run("file.open", json!({"path":super::fixture()})).unwrap();
    let ctx = egui::Context::default();
    app.logic(&ctx);
    say(&log, 1, ready(5));
    app.logic(&ctx);
    assert!(app.session.doc().unwrap().level_note.is_some());
    app.begin_edit(6, 1, None);
    assert!(!app.edit.is_active());
}

#[test]
fn save_as_confirms_the_final_name_without_redirecting_to_the_open_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = temp_deck(dir.path());
    let original = std::fs::read(&source).unwrap();
    let dest = dir.path().join("existing.lys");
    std::fs::write(&dest, b"do not lose this").unwrap();
    let name = dir.path().join("existing");
    let (mut app, _) =
        app_on(&source, Services { pick_save: Some(Box::new(move |_| Some(name.clone()))), ..Default::default() });
    app.run("block.text", json!({"slide":6,"block":1,"html":"Save this elsewhere"})).unwrap();
    let mut h = super::harness(app);
    for answer in ["Cancel", "Overwrite"] {
        assert!(!h.state_mut().request_save(true));
        assert!(!h.state().session.saves_pending());
        assert!(h.state().docs.save_error.as_deref().unwrap().contains("existing.lys"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"do not lose this");
        h.run();
        h.get_by_label(answer).click();
        h.run();
    }
    wait_for_saves(h.state_mut());
    assert_eq!(saved_title(&dest), "Save this elsewhere");
    assert_eq!(std::fs::read(&source).unwrap(), original);
}
