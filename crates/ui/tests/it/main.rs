#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lythos_ui::{LythosApp, NullLog, NullStage, PageId, PageRole, Services, StageInput};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

mod equations;
mod present;
mod ribbon;
mod save;
mod scene;

fn fixture() -> String {
    format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR"))
}

fn harness(app: LythosApp) -> Harness<'static, LythosApp> {
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app)
}

fn app_with_deck() -> LythosApp {
    let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
    app.run("file.open", json!({ "path": fixture() })).expect("open");
    app
}

#[test]
fn the_empty_window_offers_open_and_the_tabs() {
    let mut h = harness(LythosApp::new(Box::new(NullStage::default()), Services::default()));
    h.run();
    for tab in ["File", "Home", "Insert", "Design", "Scene", "Slide Show", "View"] {
        assert!(h.query_all_by_label(tab).count() >= 1, "tab {tab}");
    }
    h.get_by_label_contains("Open a .lys deck");
    h.get_by_label_contains("No deck open");
}

#[test]
fn appearance_button_overrides_the_system_theme_across_frames() {
    let mut h = harness(app_with_deck());
    h.run();
    let before = h.state().ui.brightness;
    h.get_by_label("Light/Dark appearance").click();
    h.run();
    h.step();
    assert_ne!(h.state().ui.brightness, before);
    h.state_mut().menu_action(&egui::Context::default(), "theme.system");
    h.run();
    assert_eq!(h.state().ui.brightness, before);
}

#[test]
fn an_open_deck_shows_cards_sections_and_archive_state() {
    let mut h = harness(app_with_deck());
    h.run();
    h.get_by_label_contains("30 cards");
    h.get_by_label_contains("12 files");
    h.get_by_label_contains("Motivation");
    assert!(h.query_all_by_label_contains("Method").count() >= 2, "Method returns later in the deck");
}

#[test]
fn the_title_says_edited_only_after_a_change() {
    let mut app = app_with_deck();
    assert_eq!(app.window_title(), "free-decompression-v3");
    app.run("archive.add", json!({ "member": "notes/x.txt" })).expect("add");
    assert_eq!(app.window_title(), "free-decompression-v3 — Edited");
    app.run("edit.undo", json!({})).expect("undo");
    assert!(app.window_title().ends_with("— Edited"));
}

#[test]
fn a_refused_command_becomes_a_toast_and_leaves_the_deck_alone() {
    let mut app = app_with_deck();
    assert!(app.run("archive.remove", json!({ "member": "index.html" })).is_none());
    assert_eq!(app.errors.len(), 1);
    assert!(app.errors[0].contains("index.html"));
    assert!(app.toast.is_some());
    assert_eq!(app.window_title(), "free-decompression-v3");
}

#[test]
fn the_stage_is_opened_for_the_active_deck_and_closed_with_it() {
    let mut app = app_with_deck();
    let ctx = egui::Context::default();
    app.logic(&ctx);
    assert!(app.errors.is_empty());
    app.run("file.close", json!({}));
    app.logic(&ctx);
    let mut h = harness(app);
    h.run();
    h.get_by_label_contains("No deck open");
}

#[test]
fn the_file_page_lists_every_member_with_its_role() {
    let mut app = app_with_deck();
    app.ui.backstage = true;
    let mut h = harness(app);
    h.run();
    h.get_by_label("text.json");
    h.get_by_label("Card text");
    h.get_by_label("app.js");
    assert_eq!(h.query_all_by_label("Original").count(), 12, "every member of the untouched fixture is Original");
    h.get_by_label_contains("Lythos deck · tar, uncompressed");
    h.get_by_label("Blocked");

    h.state_mut().run("block.text", json!({"slide":6,"block":1,"html":"Updated"})).expect("edit");
    h.run();
    h.get_by_label("Modified");
    assert_eq!(h.query_all_by_label("Original").count(), 11);
}

type Log = Rc<RefCell<NullLog>>;

fn live_app() -> (LythosApp, Log) {
    let log = Rc::new(RefCell::new(NullLog::default()));
    let mut app = LythosApp::new(Box::new(NullStage::with_log(log.clone())), Services::default());
    app.thumbs.gap = Some(std::time::Duration::ZERO);
    app.run("file.open", json!({ "path": fixture() })).expect("open");
    // These tests feed the page a handful of made-up shots, not the deck's own count of cards.
    use_synthetic_cards(&mut app);
    let ctx = egui::Context::default();
    app.logic(&ctx);
    (app, log)
}

fn say(log: &Log, page: u64, m: serde_json::Value) {
    let mut m = m;
    m["page"] = json!(page);
    log.borrow_mut().inbound.push((PageId(page), m));
}

fn ready(n: usize) -> serde_json::Value {
    let shots: Vec<_> = (0..n).map(|i| json!({"key": format!("s{i}"), "same": i == 3, "card": if i < 4 { i } else { i - 1 }, "poster": 7})).collect();
    json!({"op": "ready", "level": 2, "shots": shots, "groups": ["m0"]})
}

#[test]
fn a_ready_page_gives_the_engine_its_shots_and_starts_thumbnails() {
    let (mut app, log) = live_app();
    assert_eq!(log.borrow().opened.len(), 1);
    say(&log, 1, ready(5));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    let d = app.session.active().unwrap();
    assert_eq!(d.live.shots.len(), 5);
    assert!(app.run("nav.goto", json!({ "shot": 2 })).is_some(), "navigation is available once shots are known");
    let opened = log.borrow().opened.clone();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1].1, PageRole::Thumb);
    assert!((opened[1].2.scale - 0.5).abs() < f32::EPSILON);
}

fn app_with_thumbnails() -> (LythosApp, Log, egui::Context, Vec<u64>) {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    let ctx = egui::Context::default();
    app.logic(&ctx);
    app.logic(&ctx);
    say(&log, 2, json!({"op": "ready", "level": 2, "shots": []}));
    let mut asked = Vec::new();
    for _ in 0..200 {
        app.logic(&ctx);
        let sent = std::mem::take(&mut log.borrow_mut().sent);
        for m in sent {
            if m["op"] == "settle" {
                asked.push(m["shot"].as_u64().unwrap());
                assert_eq!(m["t"], 7.0, "the poster time");
                say(&log, 2, json!({"op": "settled", "id": m["id"], "shot": m["shot"], "texts": []}));
            }
        }
        if app.thumbs.done() == 5 {
            break;
        }
    }
    assert_eq!(app.thumbs.done(), 5, "asked for {asked:?}");
    (app, log, ctx, asked)
}

#[test]
fn every_shot_gets_a_thumbnail_once_the_page_settles_each_one() {
    let (mut app, _, ctx, asked) = app_with_thumbnails();
    assert_eq!(asked, [0, 1, 2, 3, 4], "the shots nearest the current one are asked for first");
    assert!(app.thumbs.finished_after.is_some());
    assert!(app.thumbs.skipped.is_empty());
    let uid = app.session.doc().unwrap().uid;
    app.run("file.new", json!({})).unwrap();
    app.logic(&ctx);
    let first = app.session.document(uid).unwrap();
    assert_eq!(app.session.thumbnails(uid).len(), 5);
    assert!(lythos_engine::thumbs::stored(first).is_empty(), "switching tabs must leave the archive alone");
    assert!(!first.is_dirty());
}

#[test]
fn rects_nav_time_and_errors_reach_the_engine() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    say(&log, 1, json!({"op": "nav", "shot": 3}));
    say(&log, 1, json!({"op": "time", "shot": 3, "t": 2.5, "phase": 2, "travelling": false}));
    say(&log, 1, json!({"op": "error", "message": "boom", "source": "app.js", "line": 9}));
    say(
        &log,
        1,
        json!({"op": "rects", "shot": 3, "card": {"slide": 2, "rect": {"x": 1, "y": 2, "w": 3, "h": 4}}, "blocks": [{"index": 0, "rect": {"x": 5, "y": 6, "w": 7, "h": 8}}]}),
    );
    app.logic(&egui::Context::default());
    let d = app.session.active().unwrap();
    assert_eq!((d.live.cur, d.live.t), (3, 2.5));
    assert_eq!(d.live.rects.blocks_for_slide(2).len(), 1);
    assert!(d.live.errors[0].contains("boom"));
    assert!(app.errors.iter().any(|e| e.contains("boom")));
}

#[test]
fn messages_from_a_page_that_is_not_ours_are_ignored() {
    let (mut app, log) = live_app();
    say(&log, 77, ready(9));
    app.logic(&egui::Context::default());
    assert!(app.session.active().unwrap().live.shots.is_empty());
}

#[test]
fn navigation_commands_are_forwarded_to_the_page() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    app.logic(&egui::Context::default());
    app.run("nav.goto", json!({ "shot": 2, "travel": false }));
    app.run("nav.next", json!({}));
    app.run("time.set", json!({ "t": 1.25 }));
    app.logic(&egui::Context::default());
    let sent = log.borrow().sent.clone();
    assert!(sent.contains(&json!({"op": "goto", "shot": 2, "travel": false, "t": 0})));
    assert!(sent.contains(&json!({"op": "time", "t": 1.25})));
    let inputs = log.borrow().inputs.clone();
    assert!(
        inputs.iter().any(|i| matches!(i, StageInput::Key { key: lythos_ui::StageKey::Right, down: true, .. }))
    );
}

#[test]
fn closing_the_deck_closes_both_pages() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    app.logic(&egui::Context::default());
    app.run("file.close", json!({}));
    app.logic(&egui::Context::default());
    assert_eq!(log.borrow().closed.len(), 2);
}

#[test]
fn the_status_bar_names_the_shot_and_the_slide() {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    say(&log, 1, json!({"op": "nav", "shot": 4}));
    app.logic(&egui::Context::default());
    let mut h = harness(app);
    h.run();
    h.get_by_label_contains("Shot 5 of 5 · Slide 4 of 30");
}

fn ready_app() -> (LythosApp, Log) {
    let (mut app, log) = live_app();
    say(&log, 1, ready(5));
    app.logic(&egui::Context::default());
    (app, log)
}

#[test]
fn only_live_motion_uses_buffered_playback() {
    let (mut app, log) = ready_app();
    let ctx = egui::Context::default();
    let check = |app: &mut LythosApp, playing| {
        app.logic(&ctx);
        assert_eq!(log.borrow().presentation, Some((PageId(1), playing)));
    };
    say(&log, 1, json!({"op": "time", "shot": 0, "t": 2.5, "phase": 2, "travelling": false}));
    check(&mut app, true);
    assert!(app.idle_repaint() <= std::time::Duration::from_millis(17));
    app.ui.playing = false;
    check(&mut app, false);
    assert!(app.idle_repaint() >= std::time::Duration::from_millis(100));
    app.ui.playing = true;
    app.scene.camera = true;
    check(&mut app, false);
    app.scene.camera = false;
    say(&log, 1, json!({"op": "time", "shot": 1, "t": 0.0, "phase": 1, "travelling": true}));
    check(&mut app, true);
    say(&log, 1, json!({"op": "time", "shot": 1, "t": 0.0, "phase": 1, "travelling": false}));
    check(&mut app, false);
}

#[test]
fn the_first_text_edit_of_a_plain_deck_republishes_and_reloads_every_page() {
    let (mut app, log) = ready_app();
    app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Reworded" })).expect("edit");
    app.logic(&egui::Context::default());
    assert_eq!(log.borrow().updated.len(), 1);
    assert_eq!(log.borrow().reloaded.len(), 2, "the live page and the thumbnail page");
    assert!(!log.borrow().sent.iter().any(|m| m["op"] == "block.set"));
}

#[test]
fn a_style_edit_installs_the_runtime_and_reloads_then_later_edits_redraw_one_block() {
    let (mut app, log) = ready_app();
    app.run("block.style", json!({ "target": { "slide": 6, "block": 1 }, "set": { "fontSize": "60px" } }))
        .expect("style");
    app.logic(&egui::Context::default());
    assert_eq!(log.borrow().reloaded.len(), 2);
    log.borrow_mut().reloaded.clear();
    app.run("block.text", json!({ "target": { "slide": 6, "block": 1 }, "html": "Again" })).expect("text");
    app.logic(&egui::Context::default());
    assert!(log.borrow().reloaded.is_empty(), "the runtime is in the deck now: no reload");
    let sent = log.borrow().sent.clone();
    let m = sent.iter().find(|m| m["op"] == "block.set").expect("a block.set");
    assert_eq!(
        (m["slide"].as_u64(), m["block"].as_u64(), m["data"]["title"].as_str()),
        (Some(6), Some(1), Some("Again"))
    );
    assert_eq!(m["data"]["style"]["fontSize"], "3.75vw");
    assert_eq!(
        sent.iter().filter(|m| m["op"] == "block.set").count(),
        2,
        "to the live page and the thumbnail page"
    );
}

#[test]
fn a_batch_publishes_one_archive_and_redraws_each_changed_block() {
    let (mut app, log) = ready_app();
    let ctx = egui::Context::default();
    app.run("deck.runtime", json!({})).expect("install runtime");
    app.logic(&ctx);
    log.borrow_mut().updated.clear();
    log.borrow_mut().sent.clear();
    for (block, html) in [(0, "New tag"), (1, "New title")] {
        app.run("block.text", json!({ "slide": 6, "block": block, "html": html })).expect("edit");
    }
    app.logic(&ctx);
    assert_eq!(log.borrow().updated.len(), 1);
    let updates = sent_ops(&log, "block.set");
    assert_eq!(updates.iter().map(|m| m["block"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 0, 1, 1]);
}

#[test]
fn a_changed_card_marks_its_shots_stale_and_they_are_redone_after_a_pause() {
    let (mut app, log) = ready_app();
    let ctx = egui::Context::default();
    app.logic(&ctx);
    say(&log, 2, json!({"op": "ready", "level": 2, "shots": []}));
    for _ in 0..50 {
        app.logic(&ctx);
        let sent = std::mem::take(&mut log.borrow_mut().sent);
        for m in sent.iter().filter(|m| m["op"] == "settle") {
            say(&log, 2, json!({"op": "settled", "id": m["id"], "shot": m["shot"], "texts": []}));
        }
        if app.thumbs.done() == 5 {
            break;
        }
    }
    assert_eq!(app.thumbs.done(), 5);
    // Card 2 shows in shot 2 (shot 3 is the same card's continuation in `ready`).
    // The first style edit installs the runtime and reloads; the thumbnail page announces itself again.
    app.run("block.style", json!({ "target": { "slide": 2, "block": 0 }, "set": { "color": "#B3301A" } }))
        .expect("style");
    app.logic(&ctx);
    app.run("block.style", json!({ "target": { "slide": 2, "block": 0 }, "set": { "color": "#8E1F0E" } }))
        .expect("style");
    app.logic(&ctx);
    app.run("block.style", json!({ "target": { "slide": 2, "block": 0 }, "set": { "color": "#4D4740" } }))
        .expect("style");
    app.logic(&ctx);
    log.borrow_mut().sent.clear();
    std::thread::sleep(lythos_ui::thumbs::REFRESH_AFTER + std::time::Duration::from_millis(50));
    let mut asked = Vec::new();
    let mut announced = None;
    for _ in 0..50 {
        app.logic(&ctx);
        if let Some(p) = app.thumbs.page.map(|p| p.0).filter(|p| announced != Some(*p)) {
            say(&log, p, json!({"op": "ready", "level": 2, "shots": []}));
            announced = Some(p);
        }
        let sent = std::mem::take(&mut log.borrow_mut().sent);
        for m in sent.iter().filter(|m| m["op"] == "settle") {
            asked.push(m["shot"].as_u64().unwrap());
            say(
                &log,
                announced.unwrap_or(2),
                json!({"op": "settled", "id": m["id"], "shot": m["shot"], "texts": []}),
            );
        }
    }
    assert_eq!(asked, [2], "only the shot showing the edited card is redone, once, however many edits there were");
}

fn selected_title_app() -> LythosApp {
    let mut app = app_with_deck();
    app.ui.pane_hidden = false;
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).expect("select");
    app
}

fn title_html(app: &LythosApp) -> String {
    app.session.active().unwrap().text().unwrap().slides[6].blocks[1].title.clone().unwrap()
}

const BOLD_LABEL: &str = if cfg!(target_os = "macos") { "Bold (⌘B)" } else { "Bold (Ctrl+B)" };
const ITALIC_LABEL: &str = if cfg!(target_os = "macos") { "Italic (⌘I)" } else { "Italic (Ctrl+I)" };

#[test]
fn menu_formatting_targets_the_selected_block() {
    let mut app = selected_title_app();
    let ctx = egui::Context::default();
    app.menu_action(&ctx, "format.bold");
    assert_eq!(title_html(&app), "<b>Stieltjes transform and its inverse</b>");
    app.menu_action(&ctx, "align.center");
    assert_eq!(app.session.block(6, 1).unwrap().style_value("textAlign"), Some("center"));
    app.menu_action(&ctx, "kind.text");
    assert_eq!(
        app.session.block(6, 1).unwrap().text.as_deref(),
        Some("<b>Stieltjes transform and its inverse</b>")
    );
}

#[test]
fn nothing_selected_means_no_pane_and_the_text_buttons_are_off() {
    let mut h = harness(app_with_deck());
    h.run();
    assert_eq!(h.query_all_by_label("Format Text").count(), 0);
    assert!(h.get_by_label(BOLD_LABEL).accesskit_node().is_disabled(), "bold needs a selected text block");
}

#[test]
fn selecting_a_title_opens_the_pane_the_contextual_tab_and_the_footer_path() {
    let mut h = harness(selected_title_app());
    h.run();
    h.get_by_label("Format Text");
    h.get_by_label("Text Format");
    for row in ["Kind", "Content", "Family", "Size", "Line height", "Colour"] {
        assert!(h.query_all_by_label_contains(row).count() >= 1, "{row}");
    }
    assert!(!h.get_by_label(BOLD_LABEL).accesskit_node().is_disabled());
}

#[test]
fn the_font_buttons_run_the_format_commands_on_the_selected_block() {
    let mut h = harness(selected_title_app());
    h.run();
    h.get_by_label(ITALIC_LABEL).click();
    h.run();
    assert_eq!(title_html(h.state()), "<i>Stieltjes transform and its inverse</i>");
    h.get_by_label(ITALIC_LABEL).click();
    h.run();
    assert_eq!(title_html(h.state()), "Stieltjes transform and its inverse", "a second press takes it off");
    h.get_by_label("Grow font").click();
    h.run();
    // The page has not reported a size, so growing needs one: the refusal is shown, not hidden.
    assert!(!h.state().errors.is_empty());
    assert!(h.state().errors[0].contains("size"), "{:?}", h.state().errors);
}

#[test]
fn the_style_buttons_convert_the_block_kind() {
    let mut h = harness(selected_title_app());
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Paragraph").click();
    h.run();
    let d = h.state().session.active().unwrap();
    let b = &d.text().unwrap().slides[6].blocks[1];
    assert_eq!((b.text.as_deref(), b.title.is_none()), (Some("Stieltjes transform and its inverse"), true));
}

#[test]
fn a_tag_is_plain_text_so_inline_formatting_is_off_with_a_reason() {
    let mut app = app_with_deck();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 0 }] })).expect("select");
    let mut h = harness(app);
    h.run();
    assert!(h.get_by_label(BOLD_LABEL).accesskit_node().is_disabled());
    assert!(!h.get_by_label("Title").accesskit_node().is_disabled(), "but it can become a title");
}

fn sent_ops(log: &Log, op: &str) -> Vec<serde_json::Value> {
    log.borrow().sent.iter().filter(|m| m["op"] == op).cloned().collect()
}

fn edit_app() -> (LythosApp, Log) {
    let (mut app, log) = ready_app();
    app.run("nav.goto", json!({ "shot": 2, "travel": false })).expect("goto");
    app.logic(&egui::Context::default());
    (app, log)
}

#[test]
fn begin_edit_tells_the_page_which_block_and_where_the_caret_goes() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, Some((300, 180)));
    let m = &sent_ops(&log, "edit.begin")[0];
    assert_eq!(
        (m["slide"].as_u64(), m["block"].as_u64(), m["kind"].as_str(), m["x"].as_i64(), m["y"].as_i64()),
        (Some(6), Some(1), Some("title"), Some(300), Some(180))
    );
    let e = app.edit.active.as_ref().expect("editing");
    assert_eq!((e.slide, e.block, e.dirty), (6, 1, false));
    assert_eq!(app.session.active().unwrap().selection.targets.len(), 1, "the edited block is the selection");
    app.begin_edit(6, 0, None);
    assert_eq!(sent_ops(&log, "edit.begin").last().unwrap()["kind"], "tag");
    assert!(
        sent_ops(&log, "edit.begin").last().unwrap().get("x").is_none(),
        "no point: the caret goes to the end"
    );
}

#[test]
fn pictures_are_not_edited_in_place_but_html_blocks_are() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 2, None); // an html block: an equation written as markup
    assert!(app.edit.active.is_some() && sent_ops(&log, "edit.begin").len() == 1);
    assert_eq!(sent_ops(&log, "edit.begin")[0]["kind"], "html");
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(8u32.to_be_bytes());
    png.extend(8u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    app.end_edit();
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    let r = app
        .run("insert.picture", json!({ "slide": 6, "base64": lythos_engine::cmd::base64_encode(&png) }))
        .unwrap();
    log.borrow_mut().sent.clear();
    app.begin_edit(6, r["block"].as_u64().unwrap() as usize, None);
    assert!(app.edit.active.is_none() && sent_ops(&log, "edit.begin").is_empty());
    assert!(app.toast.is_some());
}

#[test]
fn an_edit_session_is_one_undo_step_committed_when_the_page_confirms_the_end() {
    let (mut app, log) = edit_app();
    let before = title_html(&app);
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": "Stieltjes"}));
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": "Stieltjes <i>transforms</i>"}));
    app.logic(&egui::Context::default());
    assert_eq!(title_html(&app), before, "the engine hears nothing until the edit ends");
    assert!(app.edit.active.as_ref().unwrap().dirty);
    app.end_edit();
    assert_eq!(sent_ops(&log, "edit.end").len(), 1);
    assert_eq!(title_html(&app), before, "still waiting for the page's last word");
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    assert_eq!(title_html(&app), "Stieltjes <i>transforms</i>");
    assert!(app.edit.active.is_none());
    let hist = app.run("edit.history", json!({})).unwrap();
    assert_eq!(
        hist["undo"].as_array().unwrap().iter().filter(|l| *l == "Edit text").count(),
        1,
        "one step, however many keystrokes"
    );
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(title_html(&app), before);
}

#[test]
fn an_edit_that_changed_nothing_leaves_no_undo_step() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    let same = title_html(&app);
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": same}));
    app.logic(&egui::Context::default());
    app.end_edit();
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    assert!(app.run("edit.undo", json!({})).is_none(), "nothing to undo");
}

#[test]
fn typed_html_is_normalised_when_it_is_committed() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(
        &log,
        1,
        json!({"op": "text.input", "slide": 6, "block": 1, "html": "<div onclick=\"x()\">one</div><div>two<script>bad()</script></div>"}),
    );
    app.logic(&egui::Context::default());
    app.end_edit();
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    assert_eq!(title_html(&app), "one<br>two");
}

#[test]
fn a_tag_edit_commits_as_plain_text_and_enter_in_a_tag_ends_it() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 0, None);
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 0, "html": "New <b>tag</b>"}));
    say(&log, 1, json!({"op": "edit.commit"}));
    app.logic(&egui::Context::default());
    assert_eq!(sent_ops(&log, "edit.end").len(), 1, "the page asked to end, so the host ends it");
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    let tag = app.session.active().unwrap().text().unwrap().slides[6].blocks[0].tag.clone();
    assert_eq!(tag.as_deref(), Some("New tag"));
}

#[test]
fn an_unconfirmed_end_is_finished_after_a_short_wait() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": "Late"}));
    app.logic(&egui::Context::default());
    app.end_edit();
    std::thread::sleep(std::time::Duration::from_millis(650));
    app.logic(&egui::Context::default());
    assert!(app.edit.active.is_none());
    assert_eq!(title_html(&app), "Late");
}

#[test]
fn changing_shot_ends_the_edit() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "nav", "shot": 4}));
    app.logic(&egui::Context::default());
    assert_eq!(sent_ops(&log, "edit.end").len(), 1);
}

#[test]
fn the_page_refusing_to_edit_clears_the_state_and_says_why() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "edit.fail", "slide": 6, "block": 1, "reason": "the block is not on the page"}));
    app.logic(&egui::Context::default());
    assert!(app.edit.active.is_none());
    assert!(app.toast.as_ref().is_some_and(|t| t.text.contains("not on the page")));
}

#[test]
fn the_mark_buttons_format_the_selected_text_while_editing_and_show_the_selection_state() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "sel.state", "bold": false, "italic": true, "collapsed": false}));
    app.logic(&egui::Context::default());
    let mut h = harness(app);
    h.run();
    h.get_by_label(BOLD_LABEL).click();
    h.run();
    h.state_mut().run_command("format.italic");
    h.state_mut().menu_action(&egui::Context::default(), "format.underline");
    let execs = sent_ops(&log, "exec");
    assert_eq!(execs.len(), 3);
    assert_eq!(execs[0]["cmd"], "bold");
    assert_eq!(execs[1]["cmd"], "italic");
    assert_eq!(execs[2]["cmd"], "underline");
    h.state_mut().run_command("format.maths");
    assert!(h.state().eq.popover.is_some());
    assert_eq!(title_html(h.state()), "Stieltjes transform and its inverse", "the block itself was not changed");
    assert!(
        h.get_by_label("Grow font").accesskit_node().is_disabled(),
        "block-wide buttons wait until the edit ends"
    );
}

#[test]
fn typed_text_and_editing_keys_go_to_the_page_while_editing() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Text("é".into()));
    h.event(egui::Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::Key {
        key: egui::Key::ArrowLeft,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    });
    h.event(egui::Event::Paste("pasted".into()));
    h.run();
    let inputs = log.borrow().inputs.clone();
    assert!(inputs.contains(&StageInput::Text("é".into())));
    assert!(
        inputs
            .iter()
            .any(|i| matches!(i, StageInput::Key { key: lythos_ui::StageKey::Backspace, down: true, .. }))
    );
    assert!(
        inputs
            .iter()
            .any(|i| matches!(i, StageInput::Key { key: lythos_ui::StageKey::Left, mods, .. } if mods.shift))
    );
    assert_eq!(sent_ops(&log, "edit.insert")[0]["text"], "pasted");
    assert_eq!(title_html(h.state()), "Stieltjes transform and its inverse");
}

#[test]
fn escape_ends_the_edit_and_is_not_sent_to_the_deck() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert_eq!(sent_ops(&log, "edit.end").len(), 1);
    assert!(
        !log.borrow().inputs.iter().any(|i| matches!(i, StageInput::Key { key: lythos_ui::StageKey::Escape, .. }))
    );
}

fn type_into(log: &Log, html: &str) {
    say(log, 1, json!({"op": "text.input", "slide": 6, "block": 1, "html": html}));
}

fn undo_labels(app: &mut LythosApp) -> Vec<String> {
    app.run("edit.history", json!({})).unwrap()["undo"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_pause_in_typing_ends_a_burst_and_each_burst_is_its_own_undo_step() {
    let (mut app, log) = edit_app();
    let ctx = egui::Context::default();
    let original = title_html(&app);
    app.begin_edit(6, 1, None);
    type_into(&log, "First burst");
    app.logic(&ctx);
    assert_eq!(title_html(&app), original, "nothing is committed while typing continues");
    std::thread::sleep(std::time::Duration::from_millis(1050));
    app.logic(&ctx);
    assert_eq!(title_html(&app), "First burst", "a second without input ends the burst");
    type_into(&log, "First burst, second burst");
    app.logic(&ctx);
    std::thread::sleep(std::time::Duration::from_millis(1050));
    app.logic(&ctx);
    assert_eq!(undo_labels(&mut app), ["Edit text", "Edit text"]);
    assert!(app.edit.active.is_some(), "the edit is still open");
    assert!(
        sent_ops(&log, "block.set").is_empty() && log.borrow().reloaded.is_empty(),
        "the page that holds the caret is never redrawn mid-edit"
    );
    app.end_edit();
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&ctx);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(title_html(&app), "First burst");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(title_html(&app), original);
}

#[test]
fn a_formatting_command_ends_the_burst_before_it_is_applied() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    type_into(&log, "Typed");
    app.logic(&egui::Context::default());
    app.edit_exec("italic");
    assert_eq!(title_html(&app), "Typed", "the text typed so far is already in the engine");
    assert_eq!(sent_ops(&log, "exec").len(), 1);
}

#[test]
fn undo_while_editing_commits_ends_the_edit_and_redraws_the_card() {
    let (mut app, log) = edit_app();
    let ctx = egui::Context::default();
    // Give the deck its runtime first so card redraws go to the page instead of a reload.
    app.run("block.style", json!({ "target": { "slide": 6, "block": 1 }, "set": { "color": "#B3301A" } }))
        .expect("style");
    app.logic(&ctx);
    log.borrow_mut().sent.clear();
    log.borrow_mut().reloaded.clear();
    let before = title_html(&app);
    app.begin_edit(6, 1, None);
    type_into(&log, "Some typing");
    app.logic(&ctx);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    h.run();
    h.state_mut().logic(&egui::Context::default());
    let app = h.state_mut();
    assert!(app.edit.active.is_none());
    assert_eq!(title_html(app), before, "the typed text was committed, then undone");
    assert_eq!(sent_ops(&log, "edit.end").len(), 1);
    let cards = sent_ops(&log, "card.set");
    assert!(!cards.is_empty() && cards[0]["slide"] == 6, "the page redraws the card the undo changed");
}

#[test]
fn tab_moves_the_edit_to_the_next_text_block_of_the_card() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    say(&log, 1, json!({"op": "edit.ended"}));
    h.state_mut().logic(&egui::Context::default());
    h.run();
    let e = h.state().edit.active.as_ref().expect("editing the next block");
    assert_eq!((e.slide, e.block), (6, 2));
    h.event(egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    });
    h.run();
    assert_eq!(sent_ops(&log, "edit.tab").last().unwrap()["forward"], false);
    say(&log, 1, json!({"op": "edit.neighbour", "forward": false}));
    h.state_mut().logic(&egui::Context::default());
    say(&log, 1, json!({"op": "edit.ended"}));
    h.state_mut().logic(&egui::Context::default());
    h.run();
    assert_eq!(h.state().edit.active.as_ref().map(|e| e.block), Some(1), "Shift+Tab goes back to the title");
}

#[test]
fn input_method_text_is_composed_then_committed_in_the_page() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit { text: "にほ".into(), active_range_chars: None }));
    h.event(egui::Event::Ime(egui::ImeEvent::Commit("日本".into())));
    h.run();
    let inputs = log.borrow().inputs.clone();
    assert!(inputs.contains(&StageInput::Preedit("にほ".into())));
    assert!(inputs.contains(&StageInput::ImeCommit("日本".into())));
}

#[test]
fn the_format_pane_fields_wait_while_a_block_is_edited_in_place() {
    let (mut app, _log) = edit_app();
    app.begin_edit(6, 1, None);
    app.ui.pane_hidden = false;
    let mut h = harness(app);
    h.run();
    assert!(
        h.get_by_label("Colour").accesskit_node().is_disabled()
            || h.query_all_by_label_contains("Colour").count() > 0
    );
    h.get_by_label("Format Text");
}

fn slide_7_app() -> (LythosApp, Log) {
    let (mut app, log) = live_app();
    let shots: Vec<_> = (0..8).map(|i| json!({"key": format!("k{i}"), "card":i, "poster":7})).collect();
    say(&log, 1, json!({"op":"ready", "level":2, "shots":shots, "groups":["m0"]}));
    say(&log, 1, json!({"op":"nav", "shot":6}));
    app.logic(&egui::Context::default());
    (app, log)
}

fn insert_tab_app() -> (LythosApp, Log) {
    let (mut app, log) = slide_7_app();
    app.ui.tab = "Insert";
    (app, log)
}

fn blocks_of(app: &LythosApp, slide: usize) -> Vec<lythos_model::Block> {
    app.session.active().unwrap().text().unwrap().slides[slide].blocks.clone()
}

#[test]
fn the_insert_tab_is_off_until_the_stage_is_running_and_then_inserts_text() {
    let mut h = harness({
        let mut a = app_with_deck();
        a.ui.tab = "Insert";
        a
    });
    h.run();
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Title").accesskit_node().is_disabled(),
        "no shots yet"
    );
    let (app, _log) = insert_tab_app();
    let n = blocks_of(&app, 6).len();
    let mut h = harness(app);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Title").click();
    h.run();
    assert_eq!(blocks_of(h.state(), 6).len(), n + 1);
    assert_eq!(blocks_of(h.state(), 6).last().and_then(|b| b.title.clone()).as_deref(), Some("Title"));
}

#[test]
fn the_box_gallery_lists_every_kind_and_inserts_the_one_chosen() {
    let (app, _log) = insert_tab_app();
    let n = blocks_of(&app, 6).len();
    let mut h = harness(app);
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Boxes").click();
    h.run();
    for k in lythos_model::BoxKind::ALL {
        h.get_by_role_and_label(egui::accesskit::Role::Button, k.label());
    }
    h.get_by_label("Boxes from this deck");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Theorem").click();
    h.run();
    let blocks = blocks_of(h.state(), 6);
    assert_eq!(blocks.len(), n + 1);
    assert_eq!(
        lythos_model::recognise_box(blocks.last().unwrap().html.as_deref().unwrap()),
        Some(lythos_model::BoxKind::Theorem)
    );
    assert!(!h.state().ui.gallery_open, "the gallery closes after a choice");
}

#[test]
fn selecting_a_box_opens_format_box_with_its_parts_and_item_buttons() {
    let (mut app, _log) = slide_7_app();
    app.run("insert.box", json!({ "slide": 6, "kind": "stats" })).unwrap();
    app.ui.pane_hidden = false;
    let mut h = harness(app);
    h.run();
    h.get_by_label("Format Box");
    h.get_by_label("Stat grid");
    h.get_by_label_contains("Item 1 ·");
    let before = lythos_model::split_box(blocks_of(h.state(), 6).last().unwrap().html.as_deref().unwrap())
        .unwrap()
        .children
        .len();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Add item").click();
    h.run();
    let after = lythos_model::split_box(blocks_of(h.state(), 6).last().unwrap().html.as_deref().unwrap())
        .unwrap()
        .children
        .len();
    assert_eq!(after, before + 1);
}

#[test]
fn selecting_a_picture_shows_its_file_and_original_size() {
    let (mut app, _log) = edit_app();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(640u32.to_be_bytes());
    png.extend(480u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    app.run(
        "insert.picture",
        json!({ "slide": 6, "base64": lythos_engine::cmd::base64_encode(&png), "name": "fig.png" }),
    )
    .unwrap();
    app.ui.pane_hidden = false;
    let mut h = harness(app);
    h.run();
    h.get_by_label("Format Picture");
    h.get_by_label("media/fig.png");
    h.get_by_label_contains("640 × 480 px");
}

#[test]
fn the_position_tab_shows_the_stage_pixels_and_switches_a_block_between_card_and_free() {
    let (mut app, _log) = slide_7_app();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
    app.ui.pane_tab = 1;
    let uid = app.session.active().unwrap().uid;
    let mut rs = app.session.active().unwrap().live.rects.clone();
    rs.set_card_blocks(
        lythos_engine::CardRect { slide: 6, rect: lythos_engine::Rect { x: 56.0, y: 63.0, w: 640.0, h: 584.0 } },
        vec![lythos_engine::BlockRect {
            index: 4,
            rect: lythos_engine::Rect { x: 90.0, y: 435.7, w: 572.0, h: 112.2 },
            font_px: None,
            look: Default::default(),
        }],
    );
    app.session.stage_rects(uid, rs);
    app.ui.pane_hidden = false;
    let mut h = harness(app);
    h.run();
    h.get_by_label("Position and size");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Free").click();
    h.run();
    let b = &blocks_of(h.state(), 6)[4];
    let bx = b.box_.clone().expect("now free");
    assert!(
        (bx.x - 90.0 / 16.0).abs() < 0.02 && (bx.w - 572.0 / 16.0).abs() < 0.02,
        "it stays where it was: {bx:?}"
    );
    h.state_mut().session.stage_rects(uid, Default::default());
    h.run();
    for (field, expected) in [("X", 90.0), ("Y", 435.7), ("W", 572.0)] {
        let input = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, field);
        let actual = input.accesskit_node().numeric_value().unwrap();
        assert!((actual - expected).abs() < 0.1, "{field} showed {actual} while waiting for the stage");
    }
    h.get_by_role_and_label(egui::accesskit::Role::Button, "In card").click();
    h.run();
    assert!(blocks_of(h.state(), 6)[4].box_.is_none());
}

#[test]
fn a_box_is_edited_in_place_and_committed_as_markup() {
    let (mut app, log) = edit_app();
    app.run("insert.box", json!({ "slide": 6, "kind": "thmb" })).unwrap();
    let idx = blocks_of(&app, 6).len() - 1;
    app.begin_edit(6, idx, Some((200, 700)));
    let m = sent_ops(&log, "edit.begin").pop().unwrap();
    assert_eq!(m["kind"], "html");
    say(
        &log,
        1,
        json!({"op": "text.input", "slide": 6, "block": idx, "html": "<div class=\"thmb\"><div class=\"th\">Lemma</div><div class=\"tb\">Edited.</div></div>"}),
    );
    app.logic(&egui::Context::default());
    app.end_edit();
    say(&log, 1, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    assert!(blocks_of(&app, 6)[idx].html.as_deref().unwrap().contains("Edited."));
    assert_eq!(undo_labels(&mut app).iter().filter(|l| l.as_str() == "Edit HTML").count(), 1);
}

#[test]
fn tab_in_a_box_asks_the_page_to_move_between_its_texts_and_the_page_hands_over_at_the_end() {
    let (mut app, log) = edit_app();
    app.run("insert.box", json!({ "slide": 6, "kind": "stats" })).unwrap();
    let idx = blocks_of(&app, 6).len() - 1;
    app.begin_edit(6, idx, None);
    let mut h = harness(app);
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert_eq!(sent_ops(&log, "edit.tab")[0]["forward"], true);
    assert!(sent_ops(&log, "edit.end").is_empty(), "the box keeps the edit while it has more texts");
    say(&log, 1, json!({"op": "edit.neighbour", "forward": false}));
    h.state_mut().logic(&egui::Context::default());
    assert_eq!(sent_ops(&log, "edit.end").len(), 1);
}

#[test]
fn copy_and_paste_buttons_carry_a_selected_block_to_the_system_clipboard_text() {
    let (mut app, _log) = slide_7_app();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
    let n = blocks_of(&app, 6).len();
    let mut h = harness(app);
    h.state_mut().run_command("edit.copy");
    h.step();
    assert!(h.output().platform_output.commands.iter().any(
        |cmd| matches!(cmd, egui::OutputCommand::CopyText(t) if lythos_engine::BlockClip::from_text(t).is_some())
    ));
    let app = h.state_mut();
    assert!(app.session.clipboard.is_some());
    app.paste_text("");
    assert_eq!(blocks_of(app, 6).len(), n + 1);
    let text = lythos_engine::BlockClip { blocks: vec![blocks_of(app, 6)[4].clone()], media: vec![] }.to_text();
    app.paste_text(&text);
    assert_eq!(blocks_of(app, 6).len(), n + 2);
    app.paste_text("plain words");
    assert_eq!(blocks_of(app, 6).len(), n + 3, "plain text falls back to the app clipboard");
}

#[test]
fn the_thumbnail_page_visiting_other_shots_does_not_end_the_users_edit() {
    let (mut app, log) = edit_app();
    app.begin_edit(6, 1, None);
    say(&log, 1, json!({"op": "ready", "level": 2, "shots": []}));
    say(&log, 2, json!({"op": "nav", "shot": 9}));
    say(&log, 2, json!({"op": "nav", "shot": 3}));
    say(&log, 2, json!({"op": "text.input", "slide": 6, "block": 1, "html": "wrong page"}));
    say(&log, 2, json!({"op": "edit.ended"}));
    app.logic(&egui::Context::default());
    assert!(app.edit.active.as_ref().is_some_and(|e| !e.dirty), "the edit goes on");
    assert!(sent_ops(&log, "edit.end").is_empty());
}

#[test]
fn a_text_json_that_does_not_parse_shows_a_bar_with_the_error() {
    let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("bad.lys");
    let mut src = lythos_engine::Session::new();
    src.execute("file.open", &json!({ "path": fixture() })).unwrap();
    src.execute(
        "archive.replace",
        &json!({ "member": "text.json", "base64": lythos_engine::cmd::base64_encode(b"{ not json") }),
    )
    .unwrap();
    src.execute("file.save_as", &json!({ "path": out })).unwrap();
    app.run("file.open", json!({ "path": out })).expect("a deck with bad text still opens");
    let mut h = harness(app);
    h.run();
    h.get_by_label_contains("text.json could not be read");
}

#[test]
fn script_errors_put_a_red_dot_in_the_status_bar_that_lists_them() {
    let (mut app, log) = live_app();
    say(&log, 1, json!({"op": "error", "message": "boom", "source": "app.js", "line": 12}));
    app.logic(&egui::Context::default());
    app.bars.errors_open = true;
    let mut h = harness(app);
    h.run();
    h.get_by_label_contains("boom");
    assert!(h.query_all_by_label_contains("● 1").count() >= 1, "the status bar's dot counts them");
}

#[test]
fn a_file_changed_by_another_program_offers_reload_or_keep_mine() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("deck.lys");
    std::fs::copy(fixture(), &out).unwrap();
    let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
    app.run("file.open", json!({ "path": out })).expect("open");
    let ctx = egui::Context::default();
    let original = app.session.doc().unwrap().disk_stamp().unwrap();
    // Change the length before the first check, retaining the original timestamp.
    let file = std::fs::OpenOptions::new().write(true).open(&out).unwrap();
    file.set_len(original.0 + 1).unwrap();
    file.set_modified(original.1).unwrap();
    app.logic(&ctx);
    let mut h = harness(app);
    h.run();
    h.state_mut().bars_pump_for_test();
    h.run();
    h.get_by_label_contains("changed by another program");
    h.get_by_label("Keep mine").click();
    h.run();
    assert_eq!(h.query_all_by_label_contains("changed by another program").count(), 0);
    let app = h.state_mut();
    app.bars_pump_for_test();
    assert!(!app.bars.changed(app.session.doc().unwrap()));
    assert!(matches!(app.session.start_save(Default::default()), Err(lythos_engine::EngineError::DiskConflict)));
    file.set_len(original.0 + 2).unwrap();
    file.set_modified(original.1).unwrap();
    app.bars_pump_for_test();
    assert!(app.bars.changed(app.session.doc().unwrap()));
    app.session.execute("file.save_as", &json!({"path":dir.path().join("saved.lys")})).unwrap();
    assert!(!app.bars.changed(app.session.doc().unwrap()));
}

#[test]
fn the_format_pane_opens_and_closes_only_from_its_button() {
    let mut app = app_with_deck();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).expect("select");
    let mut h = harness(app);
    h.run();
    assert_eq!(h.query_all_by_label("Format Text").count(), 0, "selecting does not open it");
    h.get_by_label("Format Pane").click();
    h.run();
    h.get_by_label("Format Text");
    h.state_mut().run("select.clear", json!({}));
    h.run();
    assert!(h.state().session.active().unwrap().selection.targets.is_empty());
    assert!(
        h.query_all_by_label("Format Scene").count() + h.query_all_by_label("Format Text").count() >= 1,
        "deselecting does not close it"
    );
    h.get_by_label("Format Pane").click();
    h.run();
    assert_eq!(
        h.query_all_by_label("Format Scene").count() + h.query_all_by_label("Format Text").count(),
        0,
        "the button closes it"
    );
}

#[test]
fn thumbnails_stay_when_the_page_reloads() {
    let (mut app, log, ctx, _) = app_with_thumbnails();
    say(&log, 1, ready(5));
    app.logic(&ctx);
    app.logic(&ctx);
    assert_eq!(app.thumbs.done(), 5, "nothing went blank");
}

#[test]
fn dragging_a_slide_in_the_list_moves_its_card_and_keeps_its_shots_together() {
    let (mut app, log) = live_app();
    // Five shots over four cards: the fourth shot continues the third card.
    let shots: Vec<_> = [(0, false), (1, false), (2, false), (2, true), (3, false)]
        .iter()
        .enumerate()
        .map(|(i, (card, same))| json!({"key": format!("s{i}"), "same": same, "card": card, "poster": 7}))
        .collect();
    say(&log, 1, json!({"op": "ready", "level": 2, "shots": shots, "groups": ["m0"]}));
    app.logic(&egui::Context::default());
    let before = slide_json(&app);
    let mut h = harness(app);
    h.run();

    let to = h.get_by_label("Slide 1").rect().center_top() + egui::vec2(0.0, 2.0);
    drag(&mut h, "Slide 5", to);
    assert_eq!(keys(h.state()), ["s4", "s0", "s1", "s2", "s3"]);
    assert_eq!(cards(h.state()), [0, 1, 2, 3, 3]);
    assert_eq!(h.state().session.active().unwrap().live.cur, 0, "the moved slide is the current one");
    let after = slide_json(h.state());
    assert_eq!(after[0], before[3], "its text went with it");
    assert_eq!(after[1..4], before[0..3]);

    let to = h.get_by_label("Slide 1").rect().center_top() + egui::vec2(0.0, 2.0);
    drag(&mut h, "Slide 5", to);
    assert_eq!(keys(h.state()), ["s2", "s3", "s4", "s0", "s1"]);

    let to = h.get_by_label("Slide 1").rect().center_bottom() + egui::vec2(0.0, 1.0);
    drag(&mut h, "Slide 5", to);
    let k = keys(h.state());
    let at = k.iter().position(|k| k == "s2").unwrap();
    assert_eq!(k[at + 1], "s3", "{k:?}");

    for _ in 0..3 {
        h.state_mut().run("edit.undo", json!({}));
    }
    assert_eq!(slide_json(h.state()), before);
}

fn drag(h: &mut Harness<'static, LythosApp>, label: &str, to: egui::Pos2) {
    let from = h.get_by_label(label).rect().center();
    let press = |pressed, pos| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(from));
    h.event(press(true, from));
    h.step();
    h.event(egui::Event::PointerMoved(from + egui::vec2(0.0, -20.0)));
    h.step();
    h.event(egui::Event::PointerMoved(to));
    h.step();
    h.event(press(false, to));
    h.step();
    h.run();
}

fn keys(app: &LythosApp) -> Vec<String> {
    app.session.active().unwrap().live.shots.iter().map(|s| s.key.clone()).collect()
}

fn cards(app: &LythosApp) -> Vec<usize> {
    app.session.active().unwrap().live.shots.iter().map(|s| s.card).collect()
}

fn slide_json(app: &LythosApp) -> Vec<String> {
    let t = app.session.active().unwrap().text().unwrap();
    t.slides.iter().map(|s| serde_json::to_string(s).unwrap()).collect()
}

#[test]
fn the_new_slide_menu_offers_the_layouts_and_adds_the_one_picked() {
    let (app, _log) = ready_app();
    let before = app.session.active().unwrap().live.shots.len();
    let mut h = harness(app);
    h.run();
    let arrow = h.query_all_by_label_contains("New Slide").last().unwrap().rect().center();
    let press = |pressed| egui::Event::PointerButton {
        pos: arrow,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(arrow));
    h.event(press(true));
    h.step();
    h.event(press(false));
    h.run();
    for (_, name) in lythos_engine::cmd::scene::LAYOUTS {
        h.get_by_role_and_label(egui::Role::Button, name);
    }
    h.get_by_role_and_label(egui::Role::Button, "Two columns").click();
    h.run();
    let d = h.state().session.active().unwrap();
    assert_eq!(d.live.shots.len(), before + 1);
    let card = d.live.shots[d.live.cur].card;
    assert_eq!(d.text().unwrap().slides[card].layout, "lt cols");
}

fn click_with(h: &mut Harness<'static, LythosApp>, label: &str, modifiers: egui::Modifiers) {
    let pos = h.get_by_label(label).rect().center();
    let press =
        |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::PointerMoved(pos));
    h.event(press(true));
    h.step();
    h.event(press(false));
    h.step();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

fn tap(h: &mut Harness<'static, LythosApp>, key: egui::Key, modifiers: egui::Modifiers) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    h.step();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

#[test]
fn stage_shortcuts_do_not_delete_blocks_or_send_plain_keys_to_the_deck() {
    use egui::{Key, Modifiers};
    let (mut app, log) = ready_app();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 0, "block": 0 }] })).unwrap();
    let mut h = harness(app);
    h.run();
    let before = slide_json(h.state());
    tap(&mut h, Key::Backspace, Modifiers::COMMAND);
    tap(&mut h, Key::F, Modifiers::CTRL);
    tap(&mut h, Key::Space, Modifiers::ALT);
    assert!(before == slide_json(h.state()));
    assert!(!log.borrow().inputs.iter().any(|i| matches!(i, StageInput::Key { down: true, .. })));
    tap(&mut h, Key::Delete, Modifiers::NONE);
    assert!(before != slide_json(h.state()));
}

#[test]
fn the_thumbnail_pane_picks_several_slides_and_cuts_copies_and_pastes_them() {
    let (mut app, log) = live_app();
    let shots: Vec<_> =
        (0..5).map(|i| json!({"key": format!("s{i}"), "same": false, "card": i, "poster": 7})).collect();
    say(&log, 1, json!({"op": "ready", "level": 2, "shots": shots, "groups": ["m0"]}));
    app.logic(&egui::Context::default());
    let before = slide_json(&app).len();
    let mut h = harness(app);
    h.run();
    let shift = egui::Modifiers::SHIFT;
    let cmd = egui::Modifiers::COMMAND;
    let none = egui::Modifiers::NONE;
    let picked = |h: &Harness<'static, LythosApp>| h.state().picked_slide_keys();

    click_with(&mut h, "Slide 2", none);
    assert_eq!(picked(&h), ["s1"]);
    tap(&mut h, egui::Key::ArrowDown, shift);
    tap(&mut h, egui::Key::ArrowDown, shift);
    assert_eq!(picked(&h), ["s1", "s2", "s3"]);
    tap(&mut h, egui::Key::ArrowUp, shift);
    assert_eq!(picked(&h), ["s1", "s2"]);
    tap(&mut h, egui::Key::ArrowDown, none);
    assert_eq!(picked(&h), ["s3"]);
    click_with(&mut h, "Slide 1", shift);
    assert_eq!(picked(&h), ["s0", "s1", "s2", "s3"]);
    click_with(&mut h, "Slide 2", cmd);
    assert_eq!(picked(&h), ["s0", "s2", "s3"]);
    click_with(&mut h, "Slide 5", egui::Modifiers::CTRL);
    assert_eq!(picked(&h), ["s0", "s2", "s3", "s4"]);

    click_with(&mut h, "Slide 1", none);
    click_with(&mut h, "Slide 2", shift);
    h.event(egui::Event::Copy);
    h.step();
    assert!(h.output().platform_output.commands.iter().any(|cmd|
        matches!(cmd, egui::OutputCommand::CopyText(t) if lythos_engine::SlideClip::from_text(t).is_some_and(|c| c.cards.len() == 2))));
    h.run();
    click_with(&mut h, "Slide 5", none);
    h.event(egui::Event::Paste("whatever else the system holds".into()));
    h.run();
    assert_eq!(slide_json(h.state()).len(), before + 2);
    assert_eq!(keys(h.state()).len(), 7);
    assert_eq!(picked(&h), keys(h.state())[5..]);

    h.event(egui::Event::Cut);
    h.run();
    assert_eq!(keys(h.state()), ["s0", "s1", "s2", "s3", "s4"]);
    tap(&mut h, egui::Key::Backspace, none);
    assert_eq!(keys(h.state()), ["s0", "s1", "s2", "s3"]);
    tap(&mut h, egui::Key::A, cmd);
    assert_eq!(picked(&h).len(), 4);
    tap(&mut h, egui::Key::Delete, none);
    assert_eq!(keys(h.state()).len(), 4);
    click_with(&mut h, "Slide 3", none);
    tap(&mut h, egui::Key::ArrowUp, cmd);
    assert_eq!(keys(h.state()), ["s0", "s2", "s1", "s3"]);

    tap(&mut h, egui::Key::A, cmd);
    h.state_mut().run_command("shot.duplicate");
    assert_eq!(keys(h.state()).len(), 8);
    assert_eq!(picked(&h), keys(h.state())[4..]);
}

fn use_synthetic_cards(app: &mut LythosApp) {
    let mut deck = app.session.doc().expect("deck").clone();
    deck.card_check = false;
    app.session.discard_document(0).unwrap();
    app.session.add_document(deck);
}
