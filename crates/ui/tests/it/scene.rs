use super::{say, sent_ops, slide_7_app};
use egui_kittest::kittest::Queryable;
use lythos_ui::LythosApp;
use serde_json::json;

#[test]
fn camera_mode_asks_for_the_authored_path_then_orbit_converts_to_keys() {
    let (mut app, log) = slide_7_app();
    app.set_camera_mode(true);
    assert!(app.scene.camera);
    let asks = sent_ops(&log, "cam.sample");
    assert_eq!(asks.len(), 1);
    say(&log, 1, json!({"op":"cam.sampled","ok":true,"id":0,"settle":58.0,"samples":[]}));
    app.logic(&egui::Context::default());
    let deck = app.session.doc().unwrap();
    assert!(app.scene_authored_span(&deck.live.shots[deck.live.cur].key).is_none());
    assert!(app.orbit_by(50.0, 0.0).is_none());
    say(
        &log,
        1,
        json!({ "op": "cam.sampled", "ok": true, "id": asks[0]["id"], "settle": 2.5, "drift": [0.0, 0.0, 0.0],
        "samples": [ { "t": 0.0, "pos": [0.0, 10.0, 40.0], "target": [0.0, 0.0, 0.0] }, { "t": 2.5, "pos": [5.0, 10.0, 30.0], "target": [0.0, 0.0, 0.0] }, { "t": 7.0, "pos": [8.0, 10.0, 28.0], "target": [0.0, 0.0, 0.0] } ] }),
    );
    app.logic(&egui::Context::default());
    assert!(app.orbit_by(80.0, 0.0).is_some());
    let d = app.session.active().unwrap();
    let key = d.live.shots[d.live.cur].key.clone();
    let cam = d.stage().unwrap().shots.as_ref().unwrap()[&key].cam.clone().unwrap();
    assert_eq!((cam.mode.as_str(), cam.keys.unwrap().len()), ("keys", 3));
    app.logic(&egui::Context::default());
    assert!(!log.borrow().reloaded.is_empty());
}

#[test]
fn leaving_camera_mode_gives_the_page_its_own_camera_back() {
    let (mut app, log) = slide_7_app();
    app.set_camera_mode(true);
    app.set_camera_mode(false);
    let previews = sent_ops(&log, "cam.preview");
    assert_eq!(previews.len(), 1);
    assert!(previews[0].get("pos").is_none());
}

#[test]
fn framing_and_label_placement_use_the_edited_groups_before_the_stage_replies() {
    let (mut app, log) = slide_7_app();
    app.run("shot.set", json!({"set": {"show": ["st"]}})).unwrap();
    app.frame_subject();
    assert_eq!(sent_ops(&log, "cam.frame")[0]["show"], json!(["st"]));
    app.menu_action(&egui::Context::default(), "insert.label");
    assert_eq!(app.scene.new_label.as_deref(), Some("st"));
}

#[test]
fn new_3d_label_places_where_the_page_says_the_click_landed() {
    let (mut app, _log) = slide_7_app();
    app.scene.new_label = Some("st".into());
    app.on_label_picked(Some([1.5, 0.0, -2.0]));
    let d = app.session.active().unwrap();
    let added = d.stage().unwrap().add_labels.clone().unwrap();
    assert_eq!(added.len(), 1);
    assert_eq!((added[0]["group"].as_str(), added[0]["text"].as_str()), (Some("st"), Some("Label")));
    app.scene.new_label = Some("st".into());
    app.on_label_picked(None);
    assert_eq!(app.session.active().unwrap().stage().unwrap().add_labels.as_ref().unwrap().len(), 1);
    assert!(app.toast.is_some());
}

#[test]
fn the_scene_tab_and_its_pane_draw_without_accessibility_problems() {
    let (mut app, _log) = slide_7_app();
    app.ui.tab = "Scene";
    app.ui.pane_hidden = false;
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_label("Orbit");
    h.get_by_label("Frame subject");
    h.get_by_label("Format Scene");
    assert!(h.query_all_by_label("Camera").count() >= 1);
    assert!(h.query_all_by_label("Deck speed").count() >= 1);
}

#[test]
fn the_palette_writes_variables_and_resets_them() {
    let (mut app, _log) = slide_7_app();
    app.run("design.var", json!({ "name": "--red", "value": "#A02810" }));
    assert_eq!(app.session.active().unwrap().stage().unwrap().vars.as_ref().unwrap()["--red"], "#A02810");
    app.run("design.var", json!({ "name": "--red", "value": null }));
    assert!(app.session.active().unwrap().stage().is_none_or(|s| s.vars.as_ref().is_none_or(|v| v.is_empty())));
}

#[test]
fn text_drawn_by_the_page_in_a_plot_is_editable_from_the_inset() {
    let (mut app, log) = slide_7_app();
    say(
        &log,
        1,
        json!({"op": "strings", "shot": 0, "list": ["final density, n = 64K", "empirical histogram", "10⁻²"]}),
    );
    app.logic(&egui::Context::default());
    assert_eq!(app.session.active().unwrap().live.strings.len(), 3);
    app.run("select.set", json!({ "targets": [{ "kind": "inset" }] })).expect("select inset");
    assert!(lythos_ui::scene::pane_wanted(&app), "selecting the plot opens its pane");
    app.ui.pane_hidden = false;
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_label("Format Plot");
    h.get_by_label("final density, n = 64K");
    h.get_by_label("empirical histogram");
    let app = h.state_mut();
    app.run("label.text", json!({ "text": "empirical histogram", "value": "measured" }));
    assert_eq!(
        app.session.active().unwrap().text().unwrap().labels.get("empirical histogram").map(String::as_str),
        Some("measured")
    );
}

#[test]
fn the_code_panel_keeps_its_width_from_frame_to_frame() {
    let mut app = super::app_with_deck();
    app.ui.code_open = true;
    let draft = app.code_draft().unwrap();
    draft.member = "index.html".into();
    draft.loaded = "<p>x</p>".into();
    draft.buf = "<p>x</p>".into();
    let mut h = super::harness(app);
    h.run();
    let x0 = h.get_by_label("Next").rect().min.x;
    for _ in 0..12 {
        h.step();
    }
    let x1 = h.get_by_label("Next").rect().min.x;
    assert!((x0 - x1).abs() < 0.5, "the panel moved from {x0} to {x1}");
    assert!(h.get_by_label("Next").rect().max.x <= 1400.0);
}

#[test]
fn the_code_panel_find_and_replace_rows_are_one_line_high_and_leave_the_editor_its_room() {
    let mut app = super::app_with_deck();
    app.ui.code_open = true;
    app.code_draft().unwrap().member = "index.html".into();
    let text = "<p>x</p>\n".repeat(80);
    app.code_draft().unwrap().loaded = text.clone();
    app.code_draft().unwrap().buf = text;
    let mut h = super::harness(app);
    h.run();
    for _ in 0..4 {
        h.step();
    }
    let find = h.get_by_label("Find").rect();
    // "Replace" names the field, its label and the button.
    let replace = h.get_all_by_label("Replace").map(|n| n.rect()).reduce(|a, b| a.union(b)).unwrap();
    let all = h.get_by_label("Replace all").rect();
    let case = h.get_by_label("Match case").rect();
    let editor = h.get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "Code").rect();
    for (what, r) in [("Find", find), ("Replace", replace), ("Replace all", all)] {
        assert!(r.height() < 40.0, "{what} is {} high", r.height());
    }
    assert!(
        replace.min.y > find.max.y - 1.0 && replace.min.y - find.min.y < 60.0,
        "the rows stack closely: {find:?} {replace:?}"
    );
    assert!(
        case.min.y > replace.min.y && case.min.y - replace.min.y < 60.0,
        "Match case follows the rows: {replace:?} {case:?}"
    );
    assert!(editor.min.y > case.max.y - 1.0, "the editor sits below the rows");
    assert!(editor.min.y < 400.0 && editor.height() > 300.0, "the editor has room: {editor:?}");
}

#[test]
fn the_chat_panel_opens_with_a_send_box() {
    let mut app = super::app_with_deck();
    app.ui.chat_open = true;
    let mut h = super::harness(app);
    h.run();
    h.get_by_label("Send");
    h.get_by_label("New chat");
    h.get_by_label("Gemini model");
    let x0 = h.get_by_label("Send").rect().min.x;
    for _ in 0..12 {
        h.step();
    }
    assert!((x0 - h.get_by_label("Send").rect().min.x).abs() < 0.5);
}

#[test]
fn attached_files_show_as_chips_can_be_removed_and_are_copied_out_of_the_deck_folder() {
    let src = std::env::temp_dir().join(format!("lythos-attach-test-{}.txt", std::process::id()));
    std::fs::write(&src, "notes").unwrap();
    let mut app = super::app_with_deck();
    app.ui.chat_open = true;
    app.chat_attach(vec![src.clone(), src.clone()]);
    assert_eq!(app.chat.attachments.len(), 2);
    assert_ne!(app.chat.attachments[0].path, app.chat.attachments[1].path, "same-named files do not overwrite");
    assert_eq!(std::fs::read_to_string(&app.chat.attachments[0].path).unwrap(), "notes");
    let mut h = super::harness(app);
    h.run();
    h.get_by_label("Attach");
    let name = src.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(h.get_all_by_label(&name).count(), 2);
    h.get_all_by_label(&format!("Remove {name}")).next().unwrap().click();
    h.run();
    assert_eq!(h.state().chat.attachments.len(), 1);
    let _ = std::fs::remove_file(src);
}

#[test]
fn attachments_with_odd_spaces_in_the_name_are_copied_under_a_plain_name() {
    let src = std::env::temp_dir().join(format!("Capture 10.00.00\u{202f}am {}.png", std::process::id()));
    std::fs::write(&src, "png").unwrap();
    let mut app = super::app_with_deck();
    app.chat_attach(vec![src.clone()]);
    let a = &app.chat.attachments[0];
    let copy = a.path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(copy.is_ascii() && !copy.contains(' '), "{copy}");
    assert!(a.name.contains('\u{202f}'), "the chip keeps the real name");
    assert_eq!(std::fs::read_to_string(&a.path).unwrap(), "png");
    let _ = std::fs::remove_file(src);
}

#[test]
fn shift_enter_adds_a_line_to_the_chat_message_and_enter_alone_does_not() {
    let mut app = super::app_with_deck();
    app.ui.chat_open = true;
    let mut h = super::harness(app);
    h.run();
    let input = h.get_by_role(egui::accesskit::Role::MultilineTextInput);
    input.focus();
    h.run();
    h.event(egui::Event::Text("one".into()));
    h.run();
    h.event(egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    });
    h.run();
    h.event(egui::Event::Text("two".into()));
    h.run();
    assert_eq!(h.state().chat.input, "one\ntwo");
    let top = |h: &egui_kittest::Harness<'_, lythos_ui::LythosApp>| {
        h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect().min.y
    };
    let (short, send_y) = (top(&h), h.get_by_label("Send").rect().min.y);
    for _ in 0..3 {
        h.event(egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        });
        h.run();
    }
    assert!(top(&h) < short - 20.0, "the box grows upward with its lines");
    assert!((h.get_by_label("Send").rect().min.y - send_y).abs() < 1.0, "and stays on the bottom edge");
    h.state_mut().chat.input.clear();
    h.run();
    h.run();
    assert!((top(&h) - short).abs() < 8.0, "it shrinks again: {} against {short}", top(&h));
}

#[test]
fn the_chat_button_is_a_big_button_at_the_far_right_of_the_home_ribbon() {
    let mut h = super::harness(super::app_with_deck());
    h.run();
    let chat = h.get_by_label("Chat").rect();
    let screen = h.ctx.content_rect();
    assert!(chat.height() > 40.0, "big: {chat:?}");
    assert!(screen.max.x - chat.max.x < 40.0, "far right: {chat:?} in {screen:?}");
    for other in ["Paste", "New Slide"] {
        assert!(h.get_by_label(other).rect().max.x < chat.min.x);
    }
    h.get_by_label("Chat").click();
    h.run();
    assert!(h.state().ui.chat_open);
}

fn frame_ms(h: &mut egui_kittest::Harness<'static, LythosApp>, n: usize) -> (f64, f64) {
    h.run();
    let mut worst = 0.0f64;
    let mut sum = 0.0;
    for _ in 0..n {
        let t = std::time::Instant::now();
        h.step();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        worst = worst.max(ms);
        sum += ms;
    }
    (sum / n as f64, worst)
}

#[test]
fn panels_do_not_make_frames_slow() {
    let mut rows = Vec::new();
    for (name, setup) in [
        ("plain", Box::new(|_: &mut LythosApp| {}) as Box<dyn Fn(&mut LythosApp)>),
        ("scene tab", Box::new(|a: &mut LythosApp| a.ui.tab = "Scene")),
        (
            "code panel, 300 KB script",
            Box::new(|a: &mut LythosApp| {
                a.ui.code_open = true;
                a.code_draft().unwrap().member = "app.js".into();
                let t = a
                    .session
                    .active()
                    .and_then(|d| d.archive().get("app.js"))
                    .map(|e| String::from_utf8_lossy(&e.bytes[..300_000]).into_owned())
                    .unwrap_or_default();
                a.code_draft().unwrap().loaded = t.clone();
                a.code_draft().unwrap().buf = t;
            }),
        ),
        (
            "chat panel, long log",
            Box::new(|a: &mut LythosApp| {
                a.ui.chat_open = true;
                a.chat.log = (0..400)
                    .map(|i| {
                        lythos_ui::ChatLine::Assistant(format!(
                            "Line {i}: Updated the marker size in scenes/example.js and checked the slide."
                        ))
                    })
                    .collect();
            }),
        ),
    ] {
        let mut app = super::app_with_deck();
        setup(&mut app);
        let mut h = super::harness(app);
        let (avg, worst) = frame_ms(&mut h, 40);
        rows.push((name, avg, worst));
    }
    let limit = if cfg!(debug_assertions) { 200.0 } else { 30.0 };
    for (name, avg, _worst) in &rows {
        assert!(*avg < limit, "panel {name} averaged {avg:.1} ms per frame");
    }
}

#[test]
fn everyday_edits_do_not_stall_the_interface() {
    let mut h = super::harness(super::app_with_deck());
    h.run();
    let mut rows: Vec<(String, f64)> = Vec::new();
    let mut timed =
        |h: &mut egui_kittest::Harness<'static, LythosApp>, what: &str, id: &str, p: serde_json::Value| {
            let t = std::time::Instant::now();
            h.state_mut().run(id, p);
            h.step();
            rows.push((what.to_owned(), t.elapsed().as_secs_f64() * 1000.0));
        };
    for i in 0..40 {
        timed(
            &mut h,
            "type",
            "block.text",
            json!({ "target": { "slide": 6, "block": 1 }, "html": format!("Typing {i}") }),
        );
    }
    for i in 0..10 {
        timed(&mut h, "hide", "shot.hide", json!({ "key": "wall" }));
        timed(&mut h, "duplicate", "shot.duplicate", json!({ "key": "imnet" }));
        timed(&mut h, "goto", "nav.goto", json!({ "shot": i, "travel": false }));
        timed(&mut h, "undo", "edit.undo", json!({}));
        timed(&mut h, "undo", "edit.undo", json!({}));
        timed(&mut h, "delete slide", "shot.delete", json!({ "key": "dive" }));
        timed(&mut h, "undo", "edit.undo", json!({}));
    }
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    assert!(
        rows[0].1 < if cfg!(debug_assertions) { 600.0 } else { 60.0 },
        "an everyday edit plus its frame took {:.0} ms",
        rows[0].1
    );
}

#[test]
fn any_window_size_with_every_panel_open_draws_without_panicking_or_crawling() {
    let sizes = [
        (60.0, 60.0),
        (320.0, 240.0),
        (640.0, 480.0),
        (900.0, 300.0),
        (1400.0, 900.0),
        (2560.0, 1440.0),
        (5000.0, 3000.0),
    ];
    for tab in ["Home", "Insert", "Design", "Scene", "Slide Show", "View"] {
        let mut app = super::app_with_deck();
        app.ui.tab = tab;
        app.ui.elements_open = true;
        app.ui.chat_open = true;
        app.ui.code_open = true;
        let draft = app.code_draft().unwrap();
        draft.member = "app.js".into();
        draft.buf = "const a = 1;\n".repeat(2000);
        draft.loaded = draft.buf.clone();
        app.ui.pane_hidden = false;
        let mut h = super::harness(app);
        for (w, hgt) in sizes {
            h.set_size(egui::vec2(w, hgt));
            let t = std::time::Instant::now();
            for _ in 0..4 {
                h.step();
            }
            let ms = t.elapsed().as_secs_f64() * 250.0;
            assert!(
                ms < if cfg!(debug_assertions) { 800.0 } else { 120.0 },
                "{tab} at {w}x{hgt}: {ms:.0} ms per frame"
            );
        }
    }
}

#[test]
fn clicking_every_button_on_every_tab_never_panics_or_stalls() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let skip = [
        "Open",
        "Close",
        "Quit",
        "Exit",
        "Save",
        "Print",
        "Export",
        "From Beginning",
        "From Current",
        "Present",
        "Presenter",
        "Fullscreen",
        "Browse",
        "Recent",
        "New",
        "Info",
        "Share",
        "Exit Show",
    ];
    let mut problems: Vec<String> = Vec::new();
    let mut clicks = 0;
    for tab in ["Home", "Insert", "Design", "Scene", "Slide Show", "View"] {
        let mut app = super::app_with_deck();
        app.ui.tab = tab;
        app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] }));
        let mut h = super::harness(app);
        h.run();
        let n = h.query_all_by_role(egui::accesskit::Role::Button).count();
        for i in 0..n.min(120) {
            let name = {
                let buttons: Vec<_> = h.query_all_by_role(egui::accesskit::Role::Button).collect();
                let Some(b) = buttons.get(i) else { break };
                let name = b.accesskit_node().label().unwrap_or_default().to_owned();
                if name.is_empty() || skip.iter().any(|s| name.starts_with(s)) {
                    continue;
                }
                name
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let t = std::time::Instant::now();
                {
                    let buttons: Vec<_> = h.query_all_by_role(egui::accesskit::Role::Button).collect();
                    if let Some(b) = buttons.get(i) {
                        b.click();
                    }
                }
                h.run();
                t.elapsed()
            }));
            clicks += 1;
            match r {
                Err(_) => problems.push(format!("{tab} › {name}: panicked")),
                Ok(d) if d.as_millis() > if cfg!(debug_assertions) { 1500 } else { 250 } => {
                    problems.push(format!("{tab} › {name}: took {d:?}"))
                }
                Ok(_) => {}
            }
            h.key_press(egui::Key::Escape);
            h.run();
            if h.state().docs.dialog.is_some() {
                h.state_mut().docs.dialog = None;
            }
        }
    }
    assert!(clicks > 0);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn starts_of(app: &LythosApp) -> Option<bool> {
    let d = app.session.active().unwrap();
    let key = d.live.shots[d.live.cur].key.clone();
    d.stage()?.shots.as_ref()?.get(&key)?.still
}

#[test]
fn on_key_and_at_once_are_stored_per_shot_and_the_control_shows_what_is_stored() {
    let (mut app, _log) = slide_7_app();
    app.ui.tab = "Scene";
    app.ui.pane_hidden = false;
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1500.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    assert_eq!(starts_of(h.state()), None);
    h.get_by_label("At once").click();
    h.run();
    assert_eq!(starts_of(h.state()), Some(true));
    h.get_by_label("On key").click();
    h.run();
    assert_eq!(starts_of(h.state()), Some(false));
    h.get_by_label("At once").click();
    h.run();
    h.get_by_label("At once").click();
    h.run();
    assert_eq!(starts_of(h.state()), Some(true), "clicking the chosen option again changes nothing");
}

#[test]
fn messages_written_while_chat_works_queue_and_stop_hands_them_back() {
    let mut app = super::app_with_deck();
    app.ui.chat_open = true;
    app.chat.set_running_for_test();
    app.chat.input = "first".into();
    app.chat_send();
    app.chat.input = "second".into();
    app.chat_send();
    assert!(app.chat.input.is_empty());
    let queued: Vec<_> = app.chat.queue.iter().map(|q| q.text.clone()).collect();
    assert_eq!(queued, ["first", "second"]);
    let mut h = super::harness(app);
    h.run_steps(3);
    h.get_by_label("Remove queued message 2").click();
    h.run_steps(3);
    assert_eq!(h.state().chat.queue.len(), 1);
    h.get_by_label("Stop").click();
    h.run_steps(3);
    assert!(h.state().chat.queue.is_empty());
    assert_eq!(h.state().chat.input, "first");
}

#[test]
fn a_large_idle_script_can_receive_keyboard_focus_and_edits() {
    let mut app = super::app_with_deck();
    app.ui.code_open = true;
    app.code_draft().unwrap().member = "app.js".into();
    let source = "// editable source line\n".repeat(11_000);
    app.code_draft().unwrap().loaded = source.clone();
    app.code_draft().unwrap().buf = source;
    let mut h = super::harness(app);
    h.run();
    let role = egui::accesskit::Role::MultilineTextInput;
    h.get_by_role_and_label(role, "Code").focus();
    h.step();
    h.get_by_role_and_label(role, "Code").type_text("inserted text");
    h.step();
    h.step();
    let draft = h.state_mut().code_draft().unwrap();
    assert!(draft.buf.contains("inserted text"));
    assert!(!draft.loaded.contains("inserted text"));
}
