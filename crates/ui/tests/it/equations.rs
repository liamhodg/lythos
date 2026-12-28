use super::{Log, say, sent_ops, slide_7_app};
use egui_kittest::kittest::Queryable;
use lythos_ui::LythosApp;
use serde_json::{Value, json};

fn renders(log: &Log) -> Vec<Value> {
    sent_ops(log, "tex.render")
}

fn answer(app: &mut LythosApp, log: &Log, id: u64, body: Value) {
    let mut m = json!({ "op": "tex.result", "id": id });
    for (k, v) in body.as_object().cloned().unwrap_or_default() {
        m[k] = v;
    }
    say(log, 1, m);
    app.logic(&egui::Context::default());
}

fn type_source(app: &mut LythosApp, src: &str) {
    app.eq.latex.as_mut().unwrap().source = src.to_owned();
    app.logic(&egui::Context::default());
}

fn tex_of(app: &LythosApp, slide: usize, block: usize) -> lythos_model::Block {
    app.session.active().unwrap().text().unwrap().slides[slide].blocks[block].clone()
}

fn undo_steps(app: &mut LythosApp) -> usize {
    app.run("edit.history", json!({})).unwrap()["undo"].as_array().unwrap().len()
}

fn insert(app: &mut LythosApp) -> (usize, usize) {
    app.insert_equation();
    let l = app.eq.latex.as_ref().expect("the panel opens");
    (l.slide, l.block)
}

#[test]
fn insert_equation_opens_the_panel_on_a_new_empty_display_equation() {
    let (mut app, _log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    assert_eq!(slide, 6);
    let b = tex_of(&app, slide, block);
    assert_eq!((b.tex.as_deref(), b.display), (Some(""), Some(true)));
    assert!(app.session.active().unwrap().archive().contains("katex.css"));
}

#[test]
fn every_clean_keystroke_typesets_and_reaches_the_block() {
    let (mut app, log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    type_source(&mut app, "m(z)=\\frac{1}{n}");
    let r = renders(&log);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0]["tex"].as_str(), r[0]["display"].as_bool()), (Some("m(z)=\\frac{1}{n}"), Some(true)));
    answer(
        &mut app,
        &log,
        r[0]["id"].as_u64().unwrap(),
        json!({ "ok": true, "html": "<span class=\"katex\">m</span>", "ms": 2.0 }),
    );
    let b = tex_of(&app, slide, block);
    assert_eq!(b.tex.as_deref(), Some("m(z)=\\frac{1}{n}"));
    assert!(b.html.unwrap().contains("<span class=\"katex\">m</span>"));
    assert_eq!(app.eq.latex.as_ref().unwrap().status, lythos_ui::equation::Status::Ok { ms: 2.0 });
    app.logic(&egui::Context::default());
    assert_eq!(renders(&log).len(), 1);
}

#[test]
fn a_bad_command_keeps_the_last_good_render_and_reports_its_position() {
    let (mut app, log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    type_source(&mut app, "a=b");
    answer(&mut app, &log, 1, json!({ "ok": true, "html": "<span>ok</span>", "ms": 1.0 }));
    let good = tex_of(&app, slide, block);
    type_source(&mut app, "a=b+\\fra");
    let id = renders(&log).last().unwrap()["id"].as_u64().unwrap();
    answer(
        &mut app,
        &log,
        id,
        json!({ "ok": false, "error": "Undefined control sequence: \\fra", "pos": 4, "len": 4 }),
    );
    assert_eq!(tex_of(&app, slide, block), good, "the stored render is not touched while the source is in error");
    let l = app.eq.latex.as_ref().unwrap();
    assert_eq!(lythos_ui::equation::error_line(&l.status), "Undefined control sequence: \\fra, at 5");
    app.close_latex();
    let b = tex_of(&app, slide, block);
    assert_eq!(b.tex.as_deref(), Some("a=b+\\fra"));
    assert!(b.html.unwrap().contains("data-tex=\"a=b\""));
}

#[test]
fn a_burst_of_typing_is_one_undo_step() {
    let (mut app, log) = slide_7_app();
    insert(&mut app);
    type_source(&mut app, "a");
    answer(&mut app, &log, 1, json!({ "ok": true, "html": "<span>a</span>", "ms": 1.0 }));
    let base = undo_steps(&mut app);
    for (i, src) in ["a=", "a=b", "a=b+c"].iter().enumerate() {
        type_source(&mut app, src);
        answer(&mut app, &log, 2 + i as u64, json!({ "ok": true, "html": "<span>x</span>", "ms": 1.0 }));
    }
    assert_eq!(undo_steps(&mut app), base);
}

#[test]
fn convert_proposes_latex_and_changes_the_block_only_on_accept() {
    let (mut app, log) = slide_7_app();
    let before = tex_of(&app, 6, 2);
    app.convert_equation(6, 2);
    app.logic(&egui::Context::default());
    let l = app.eq.latex.as_ref().unwrap();
    assert!(l.converting);
    assert_eq!(l.source, "m(z) =\\frac{1}{n}\\operatorname{tr}(A - zI)^{-1}");
    let id = renders(&log)[0]["id"].as_u64().unwrap();
    answer(&mut app, &log, id, json!({ "ok": true, "html": "<span class=\"katex\">m</span>", "ms": 3.0 }));
    assert_eq!(tex_of(&app, 6, 2), before, "reviewing changes nothing");
    app.accept_conversion();
    let b = tex_of(&app, 6, 2);
    assert_eq!(b.kind(), lythos_model::Kind::Tex);
    assert!(app.eq.latex.is_none());
    app.run("edit.undo", json!({}));
    assert_eq!(tex_of(&app, 6, 2), before);
}

#[test]
fn cancelling_a_conversion_leaves_the_block_alone() {
    let (mut app, _log) = slide_7_app();
    let before = tex_of(&app, 6, 3);
    app.convert_equation(6, 3);
    app.close_latex();
    assert_eq!(tex_of(&app, 6, 3), before);
}

#[test]
fn macros_typeset_every_equation_again_then_apply_as_one_step() {
    let (mut app, log) = slide_7_app();
    insert(&mut app);
    type_source(&mut app, "\\tr A");
    answer(&mut app, &log, 1, json!({ "ok": true, "html": "<span>old</span>", "ms": 1.0 }));
    app.close_latex();
    let steps = undo_steps(&mut app);
    app.apply_macros("\\tr = \\operatorname{tr}");
    let r = renders(&log).last().unwrap().clone();
    assert_eq!(r["macros"], json!({ "\\tr": "\\operatorname{tr}" }), "the new macros go with the request");
    answer(
        &mut app,
        &log,
        r["id"].as_u64().unwrap(),
        json!({ "ok": true, "html": "<span>new</span>", "ms": 1.0 }),
    );
    assert_eq!(undo_steps(&mut app), steps + 1);
    let d = app.session.active().unwrap();
    assert_eq!(d.stage().unwrap().macros.as_ref().unwrap()["\\tr"], "\\operatorname{tr}");
    let html = d.text().unwrap().slides[6]
        .blocks
        .iter()
        .find_map(|b| b.tex.as_ref().map(|_| b.html.clone().unwrap()))
        .unwrap();
    assert!(html.contains("new"));
}

#[test]
fn a_macro_that_does_not_typeset_changes_nothing() {
    let (mut app, log) = slide_7_app();
    insert(&mut app);
    type_source(&mut app, "\\tr A");
    answer(&mut app, &log, 1, json!({ "ok": true, "html": "<span>old</span>", "ms": 1.0 }));
    app.close_latex();
    let steps = undo_steps(&mut app);
    app.apply_macros("\\tr = \\frac{");
    let id = renders(&log).last().unwrap()["id"].as_u64().unwrap();
    answer(&mut app, &log, id, json!({ "ok": false, "error": "Unexpected end of input", "pos": 6, "len": 0 }));
    assert_eq!(undo_steps(&mut app), steps);
    assert!(app.toast.is_some());
}

#[test]
fn typing_dollars_makes_inline_maths_after_the_literal_text_is_its_own_step() {
    let (mut app, log) = slide_7_app();
    app.begin_edit(6, 4, None);
    assert!(app.edit.active.is_some());
    say(&log, 1, json!({ "op": "text.input", "slide": 6, "block": 4, "html": "A $x^2$" }));
    say(&log, 1, json!({ "op": "edit.dollar", "tex": "x^2", "back": 5 }));
    app.logic(&egui::Context::default());
    let committed = tex_of(&app, 6, 4).text.unwrap();
    assert_eq!(committed, "A $x^2$", "the literal text is committed first");
    let r = renders(&log);
    assert_eq!((r[0]["tex"].as_str(), r[0]["display"].as_bool()), (Some("x^2"), Some(false)));
    answer(
        &mut app,
        &log,
        r[0]["id"].as_u64().unwrap(),
        json!({ "ok": true, "html": "<span class=\"katex\">x</span>", "ms": 1.0 }),
    );
    let sent = log
        .borrow()
        .sent
        .iter()
        .find(|m| m["op"] == "edit.insertHtml")
        .cloned()
        .expect("the page is told to insert");
    assert_eq!(sent["back"], 5);
    assert!(sent["html"].as_str().unwrap().starts_with("<span class=\"m lys-tex inline\" data-tex=\"x^2\">"));
}

#[test]
fn the_equation_tab_follows_the_selection() {
    let (mut app, _log) = slide_7_app();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 2 }] }));
    let t = lythos_ui::equation::equation_target(&app);
    assert_eq!(t, Some((6, 2, true)), "a hand-written equation offers Convert");
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] }));
    assert_eq!(lythos_ui::equation::equation_target(&app), None);
    let (s, b) = insert(&mut app);
    assert_eq!(lythos_ui::equation::equation_target(&app), Some((s, b, false)));
}

#[test]
fn templates_land_at_the_caret_with_the_first_placeholder_selected() {
    let (mut app, _log) = slide_7_app();
    insert(&mut app);
    type_source(&mut app, "x=");
    lythos_ui::equation::insert_template(&mut app, "\\frac{\\square}{\\square}");
    let l = app.eq.latex.as_ref().unwrap();
    // The caret has not moved off the start in a test that never draws the panel.
    assert_eq!(l.source, "\\frac{\\square}{\\square}x=");
}

#[test]
fn the_panel_and_the_equation_tab_draw_without_accessibility_problems() {
    let (mut app, _log) = slide_7_app();
    insert(&mut app);
    app.ui.tab = "Equation";
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    assert!(h.query_all_by_label("Edit LaTeX").count() >= 1);
    h.get_by_label("Fraction");
    h.get_by_label("Macros");
    h.get_by_label("Done");
}

#[test]
fn typing_requests_one_preview_in_the_input_frame() {
    let (mut app, log) = slide_7_app();
    insert(&mut app);
    let mut h = super::harness(app);
    h.run();
    h.event(egui::Event::Text("x".into()));
    h.step();
    assert_eq!(renders(&log).last().unwrap()["tex"], "x");
    h.state_mut().logic(&egui::Context::default());
    assert_eq!(renders(&log).len(), 1);
}

#[test]
fn typing_a_backslash_in_the_equation_editor_keeps_the_panel_steady() {
    let (mut app, _log) = slide_7_app();
    insert(&mut app);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput).type_text("a=b");
    for _ in 0..6 {
        h.step();
    }
    let before = h.get_by_label("Done").rect();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput).type_text("\\");
    for _ in 0..6 {
        h.step();
    }
    assert!(h.state().eq.latex.is_some(), "the panel is still open");
    let after = h.get_by_label("Done").rect();
    let row = h.get_by_label_contains("Tab or Enter accepts").rect();
    assert!((before.min.y - after.min.y).abs() < 1.0, "the panel moved: {before:?} -> {after:?}");
    assert!(row.max.y < 900.0, "the completion row is off screen: {row:?}");
}

#[test]
fn text_with_formulas_is_edited_as_dollar_source_and_saved_typeset() {
    let (mut app, log) = slide_7_app();
    let span = lythos_model::inline_html("x^2", "<span class=\"katex\">x2</span>");
    app.run("block.text", json!({ "target": { "slide": 6, "block": 4 }, "html": format!("so {span} holds") }))
        .unwrap();
    assert_eq!(lythos_ui::equation::to_source(&tex_of(&app, 6, 4).text.unwrap()), "so $x^2$ holds");
    log.borrow_mut().sent.clear();
    app.commit_content(6, 4, lythos_model::Kind::Text, "so $x^2$ holds, and $y^3$ too");
    let asked = renders(&log);
    assert_eq!(asked.len(), 1, "one new formula");
    assert_eq!(asked[0]["tex"], "y^3");
    let id = asked[0]["id"].as_u64().unwrap();
    answer(&mut app, &log, id, json!({ "ok": true, "html": "<span class=\"katex\">y3</span>", "ms": 1 }));
    let saved = tex_of(&app, 6, 4).text.unwrap();
    let eqs = lythos_model::inline_equations(&saved);
    assert_eq!(eqs.iter().map(|e| e.tex.as_str()).collect::<Vec<_>>(), ["x^2", "y^3"]);
    assert!(saved.contains(", and ") && saved.ends_with(" too"));
}

#[test]
fn old_and_duplicate_content_replies_cannot_complete_a_new_batch() {
    let (mut app, log) = slide_7_app();
    let before = tex_of(&app, 6, 4);
    let steps = undo_steps(&mut app);
    app.commit_content(6, 4, lythos_model::Kind::Text, "$old$");
    app.commit_content(6, 4, lythos_model::Kind::Text, "$first$ and $second$");
    let ids: Vec<_> = renders(&log).iter().map(|r| r["id"].as_u64().unwrap()).collect();
    assert_eq!(ids.len(), 3);
    for i in [0, 2, 2] {
        answer(&mut app, &log, ids[i], json!({"ok":true,"html":"<span>second</span>","ms":1}));
        assert_eq!(tex_of(&app, 6, 4), before);
    }
    answer(&mut app, &log, ids[1], json!({"ok":true,"html":"<span>first</span>","ms":1}));
    let saved = tex_of(&app, 6, 4).text.unwrap();
    assert_eq!(lythos_ui::equation::to_source(&saved), "$first$ and $second$");
    assert_eq!(undo_steps(&mut app), steps + 1);
}

#[test]
fn a_late_panel_reply_cannot_replace_a_newer_edit_at_the_same_position() {
    let (mut app, log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    type_source(&mut app, "draft");
    let id = renders(&log)[0]["id"].as_u64().unwrap();
    app.run("block.tex", json!({"slide":slide,"block":block,"tex":"newer","html":"<span>newer</span>"})).unwrap();
    let steps = undo_steps(&mut app);
    answer(&mut app, &log, id, json!({"ok":true,"html":"<span>draft</span>","ms":1}));
    app.close_latex();
    assert_eq!(app.eq.latex.as_ref().unwrap().source, "draft");
    assert_eq!(tex_of(&app, slide, block).tex.as_deref(), Some("newer"));
    assert_eq!(undo_steps(&mut app), steps);
}

#[test]
fn timeout_keeps_source_and_allows_save_without_accepting_a_late_render() {
    let (mut app, log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    type_source(&mut app, "unsent");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("draft.lys");
    assert!(app.run("file.save_as", json!({"path":out})).is_none());
    assert!(!out.exists());
    app.equation_pump_at(std::time::Instant::now() + std::time::Duration::from_secs(11));
    app.run("file.save_as", json!({"path":out})).unwrap();
    let mut reopened = lythos_engine::Session::new();
    reopened.execute("file.open", &json!({"path":out})).unwrap();
    assert_eq!(reopened.block(slide, block).unwrap().tex.as_deref(), Some("unsent"));
    answer(&mut app, &log, 1, json!({"ok":true,"html":"<span>late reply</span>","ms":1}));
    assert!(!tex_of(&app, slide, block).html.unwrap().contains("late reply"));
    assert!(!app.session.active().unwrap().is_dirty());
}

#[test]
fn inline_reply_cannot_insert_at_a_different_edit_sequence() {
    let (mut app, log) = slide_7_app();
    app.begin_edit(6, 4, None);
    say(&log, 1, json!({"op":"text.input","slide":6,"block":4,"html":"$x$","sequence":1}));
    say(&log, 1, json!({"op":"edit.dollar","tex":"x","back":3}));
    app.logic(&egui::Context::default());
    let id = renders(&log)[0]["id"].as_u64().unwrap();
    say(&log, 1, json!({"op":"text.input","slide":6,"block":4,"html":"$x$ and more","sequence":2}));
    answer(&mut app, &log, id, json!({"ok":true,"html":"<span>x</span>","ms":1}));
    assert!(sent_ops(&log, "edit.insertHtml").is_empty());
    assert_eq!(app.edit.active.as_ref().unwrap().html, "$x$ and more");
}

#[test]
fn preview_and_actions_have_separate_space_even_in_the_shortest_equation_panel() {
    for (width, height) in [(1400., 80.), (900., 80.), (680., 80.), (1100., 180.), (1100., 420.)] {
        for converting in [true, false] {
            let (mut app, log) = slide_7_app();
            if converting {
                app.convert_equation(6, 2);
                app.equation_pump();
                let id = renders(&log)[0]["id"].as_u64().unwrap();
                answer(&mut app, &log, id, json!({"ok":true,"html":"<span>x</span>","ms":1}));
            } else {
                insert(&mut app);
            }
            if height == 80. {
                assert_eq!(app.eq.latex.as_ref().unwrap().height, height);
            } else {
                app.eq.latex.as_mut().unwrap().height = height;
            }
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(width, 900.))
                .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
            h.run();
            let preview = h
                .output()
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgb(0xF4, 0xEC, 0xDC) => Some(r.rect),
                    _ => None,
                })
                .expect("the last good render has a visible frame");
            let primary = if converting { "Accept" } else { "Done" };
            assert!(h.query_by_label_contains("Typeset in").is_none());
            let accept = h.get_by_label(primary).rect();
            let revert = h.get_by_label("Revert").rect();
            let caption = h.get_by_label("Preview").rect();
            assert!(caption.max.y <= preview.top());
            assert!(preview.width() >= 128. && preview.height() >= 36.);
            let source = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
            assert!(source.max.x + 6.0 <= preview.left());
            assert!((source.min.y - preview.top()).abs() <= 2.);
            if height == 80. {
                assert!(caption.min.y > 780. && preview.height() <= 48.);
            }
            for button in [accept, revert] {
                assert!(
                    button.min.x >= preview.right() + 6.0,
                    "{primary} row collides with preview at {width} x {height}"
                );
                assert!(button.max.y <= 900.0 && button.max.x <= width);
                assert!(button.min.y >= preview.top() && button.max.y <= preview.bottom());
            }
            assert!(revert.max.x < accept.min.x);
            h.get_by_label(primary).click();
            h.step();
            h.step();
            assert!(h.state().eq.latex.is_none(), "{primary} is clickable");
            if converting {
                assert_eq!(tex_of(h.state(), 6, 2).kind(), lythos_model::Kind::Tex);
            }
        }
    }
}

#[test]
fn long_equations_and_completions_stay_in_the_compact_strip() {
    let (mut app, _) = slide_7_app();
    insert(&mut app);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(680., 768.))
        .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
    h.run();
    let initial = h.get_by_label("Preview").rect();
    let field = egui::accesskit::Role::MultilineTextInput;
    h.get_by_role(field).type_text(r"\fra");
    for _ in 0..4 {
        h.step();
    }
    let suggestion = h.get_by_label_contains(r"\frac");
    assert!(suggestion.rect().max.y <= h.get_by_role(field).rect().min.y);
    suggestion.click();
    for _ in 0..4 {
        h.step();
    }
    assert_eq!(h.state().eq.latex.as_ref().unwrap().source, r"\frac");
    assert!(visible_caret(&h).is_some());
    h.get_by_role(field).type_text(&"x+y+z\n".repeat(16));
    for _ in 0..4 {
        h.step();
    }
    assert!(h.state().eq.latex.as_ref().unwrap().source.lines().count() >= 16);
    assert_eq!(initial, h.get_by_label("Preview").rect());
    assert!(visible_caret(&h).is_some(), "the caret scrolled into view");
    assert!(h.get_by_label("Done").rect().max.y < 768.);
}

// Focus alone is insufficient. The stroke must survive the field and scroll area clips.
fn visible_caret(h: &egui_kittest::Harness<'_, LythosApp>) -> Option<egui::Pos2> {
    let field = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
    let color = lythos_ui::theme::Tokens::for_brightness(h.state().ui.brightness).caret;
    h.output().shapes.iter().find_map(|s| {
        let egui::Shape::LineSegment { points: [top, bottom], stroke } = &s.shape else {
            return None;
        };
        let clip = s.clip_rect.intersect(field);
        let height = bottom.y.min(clip.bottom()) - top.y.max(clip.top());
        (top.x == bottom.x
            && clip.x_range().contains(top.x)
            && height >= 12.
            && stroke.color == color
            && stroke.width >= 1.)
            .then_some(*top)
    })
}

#[test]
fn latex_caret_stays_visible_while_focused_and_moves_with_the_insertion_point() {
    use lythos_ui::theme::Brightness;
    let field = egui::accesskit::Role::MultilineTextInput;
    for brightness in [Brightness::Light, Brightness::Dark] {
        let (mut app, _) = slide_7_app();
        app.ui.theme_mode = 0;
        app.ui.brightness = brightness;
        insert(&mut app);
        let mut h = super::harness(app);
        h.step();
        let start = visible_caret(&h).expect("empty field");
        h.get_by_role(field).hover();
        h.step();
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Text);
        h.event(egui::Event::Text("a+b".to_owned()));
        h.run_steps(2);
        let end = visible_caret(&h).expect("after typing");
        assert!(end.x > start.x);
        for _ in 0..4 {
            h.step();
            assert_eq!(visible_caret(&h), Some(end));
        }
        h.key_press(egui::Key::ArrowLeft);
        h.step();
        let moved = visible_caret(&h).expect("after moving left");
        assert!(start.x < moved.x && moved.x < end.x);
        h.event(egui::Event::Text("2".to_owned()));
        h.step();
        assert_eq!(h.state().eq.latex.as_ref().unwrap().source, "a+2b");
        h.get_by_label("Revert").click();
        h.run_steps(2);
        assert_eq!(visible_caret(&h), Some(start));
        h.event(egui::Event::Paste("x+y\n".repeat(12)));
        h.run_steps(4);
        assert_eq!(h.state().eq.latex.as_ref().unwrap().source.lines().count(), 12);
        assert!(visible_caret(&h).is_some(), "first paste into an empty field");
        h.input_mut().focused = false;
        h.step();
        assert!(visible_caret(&h).is_none(), "inactive window");
    }
}

#[test]
fn opening_another_equation_reveals_its_own_caret() {
    let (mut app, _) = slide_7_app();
    insert(&mut app);
    let mut h = super::harness(app);
    h.run();
    h.state_mut().convert_equation(6, 2);
    h.run_steps(3);
    let proposal = h.state().eq.latex.as_ref().unwrap().source.clone();
    assert!(!proposal.is_empty());
    assert!(visible_caret(&h).is_some());
    h.event(egui::Event::Text("!".to_owned()));
    h.step();
    assert_eq!(h.state().eq.latex.as_ref().unwrap().source, format!("{proposal}!"));
}

#[test]
fn releasing_the_double_click_that_opens_latex_keeps_the_caret() {
    let (mut app, log) = slide_7_app();
    let (slide, block) = insert(&mut app);
    app.close_latex();
    let rect = json!({"x": 400, "y": 250, "w": 800, "h": 400});
    say(
        &log,
        1,
        json!({"op":"rects", "shot":6, "card":{"slide":slide,"rect":rect}, "blocks":[{"index":block,"rect":rect}]}),
    );
    app.logic(&egui::Context::default());
    let mut h = super::harness(app);
    h.run();
    let pos = h
        .output()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgb(0xF1, 0xEA, 0xDB) => Some(r.rect.center()),
            _ => None,
        })
        .unwrap();
    h.event(egui::Event::PointerMoved(pos));
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(pointer(true));
    h.event(pointer(false));
    h.event(pointer(true));
    h.run_steps(2);
    assert!(h.state().eq.latex.is_some(), "the second press opens the equation");
    h.event(pointer(false));
    h.step();
    assert!(visible_caret(&h).is_some(), "the release must not blur the editor");
    h.step();
    assert!(visible_caret(&h).is_some());
    h.event(egui::Event::Text("y".to_owned()));
    h.step();
    assert_eq!(h.state().eq.latex.as_ref().unwrap().source, "y");
}
