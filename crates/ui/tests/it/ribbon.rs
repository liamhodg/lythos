use egui_kittest::kittest::Queryable;
use lythos_engine::{BlockRect, CardRect, Rect};
use serde_json::json;

use super::{app_with_deck, harness, ready_app, selected_title_app};

type H = egui_kittest::Harness<'static, lythos_ui::LythosApp>;

fn click_at(h: &mut H, at: egui::Pos2) {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(at));
    h.event(press(true));
    h.step();
    h.event(press(false));
    h.run();
}

fn click(h: &mut H, label: &str) {
    let at = h.get_by_role_and_label(egui::Role::Button, label).rect().center();
    click_at(h, at);
}

fn blocks(app: &lythos_ui::LythosApp) -> Vec<lythos_model::Block> {
    app.session.active().unwrap().text().unwrap().slides[6].blocks.clone()
}

#[test]
fn every_ribbon_arrow_opens_something() {
    let (mut app, _log) = ready_app();
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
    app.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(PNG), "name": "dot.png" }))
        .unwrap_or_else(|| panic!("{:?}", app.errors));
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] })).unwrap();
    let mut h = harness(app);
    h.run();
    let mut dead = Vec::new();
    for (tab, button, inside) in [
        ("Home", "New Slide options", "Copy of this shot's scene"),
        ("Home", "Card anchor", "Narrow"),
        ("Home", "Font", ""),
        ("Home", "Text colour options", "Automatic"),
        ("Home", "Box options", "Theorem"),
        ("Home", "Arrange options", "Align Centre"),
        ("Insert", "New Slide options", "Two columns"),
        ("Insert", "From archive", "dot"),
        ("Scene", "Inset", "Hidden"),
        ("Slide Show", "Audience display", "The display to the right"),
    ] {
        let at = h.query_all_by_label(tab).next().unwrap().rect().center();
        click_at(&mut h, at);
        h.state_mut()
            .run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 1 }] }))
            .unwrap();
        h.run();
        let count = |h: &H| {
            if inside.is_empty() {
                h.query_all_by_role(egui::Role::Button).count()
            } else {
                h.query_all_by_label_contains(inside).count()
            }
        };
        let before = count(&h);
        let Some(node) = h.query_all_by_label(button).next() else {
            dead.push(format!("{tab}: no button {button}"));
            continue;
        };
        let at = node.rect().center();
        click_at(&mut h, at);
        if count(&h) <= before {
            dead.push(format!("{tab}: {button} did not open {inside}"));
        }
        h.key_press(egui::Key::Escape);
        h.run();
        h.state_mut().ui.gallery_open = false;
        h.run();
    }
    assert!(dead.is_empty(), "{dead:#?}");
}

#[test]
fn arrange_reorders_the_selected_block() {
    let mut h = harness(selected_title_app());
    h.run();
    let before = blocks(h.state());
    click(&mut h, "Arrange options");
    click(&mut h, "Move Down");
    let after = blocks(h.state());
    assert_eq!(after[2], before[1]);
    assert_eq!(after[1], before[2]);
}

#[test]
fn copy_style_gives_the_next_block_selected_the_same_look() {
    let mut app = selected_title_app();
    app.run("format.italic", json!({})).unwrap();
    app.run("format.colour", json!({ "value": "#336699" })).unwrap();
    let mut h = harness(app);
    h.run();
    click(&mut h, "Copy style");
    assert!(h.state().ui.painter.is_some());
    h.state_mut().run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
    h.run();
    assert!(h.state().ui.painter.is_none(), "one use");
    let b = &blocks(h.state())[4];
    assert_eq!(b.style.as_ref().and_then(|s| s.get("color")).map(String::as_str), Some("#336699"));
    let html = b.title.clone().or_else(|| b.text.clone()).or_else(|| b.html.clone()).unwrap();
    assert!(html.starts_with("<i>"), "{html}");
}

#[test]
fn copy_style_carries_what_the_page_computes() {
    let mut app = selected_title_app();
    let look = |colour: &str| [("color".to_owned(), colour.to_owned())].into_iter().collect();
    let at = Rect { x: 0.0, y: 0.0, w: 100.0, h: 40.0 };
    let d = app.session.active().unwrap();
    let mut rects = d.live.rects.clone();
    rects.set_card_blocks(
        CardRect { slide: 6, rect: at },
        vec![
            BlockRect { index: 1, rect: at, font_px: Some(48.0), look: look("rgb(10, 20, 30)") },
            BlockRect { index: 4, rect: at, font_px: Some(20.0), look: look("rgb(0, 0, 0)") },
        ],
    );
    app.session.stage_rects(d.uid, rects);
    lythos_ui::arrange::toggle_painter(&mut app);
    app.run("select.set", json!({ "targets": [{ "kind": "block", "slide": 6, "block": 4 }] })).unwrap();
    lythos_ui::arrange::painter(&mut app, &egui::Context::default());
    let style = blocks(&app)[4].style.clone().unwrap();
    assert_eq!(style.get("color").map(String::as_str), Some("rgb(10, 20, 30)"));
    assert_eq!(style.get("fontSize").map(String::as_str), Some("3vw"));
}

#[test]
fn a_picture_the_deck_holds_can_be_placed_again_from_the_insert_tab() {
    let (mut app, _log) = ready_app();
    app.run("insert.picture", json!({ "base64": lythos_engine::cmd::base64_encode(PNG), "name": "dot.png" }))
        .unwrap_or_else(|| panic!("{:?}", app.errors));
    let count =
        |app: &mut lythos_ui::LythosApp| app.run("archive.list", json!({})).unwrap().as_array().unwrap().len();
    let files = count(&mut app);
    let shot = app.session.active().unwrap().live.cur;
    let member = app
        .run("archive.list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["path"].as_str())
        .find(|p| p.contains("dot"))
        .unwrap()
        .to_owned();
    app.run("insert.picture", json!({ "member": member })).unwrap();
    assert_eq!(count(&mut app), files, "no second copy of the bytes");
    assert_eq!(app.session.active().unwrap().live.cur, shot);
}

#[test]
fn removing_a_table_item_takes_the_last_row_and_leaves_the_header() {
    let mut app = app_with_deck();
    let at = app.run("insert.box", json!({ "slide": 6, "kind": "tbl" })).unwrap();
    let block = usize::try_from(at["block"].as_u64().unwrap()).unwrap();
    let rows = |app: &lythos_ui::LythosApp| blocks(app)[block].html.clone().unwrap().matches("<tr").count();
    let before = rows(&app);
    app.run("box.item_remove", json!({ "target": { "slide": 6, "block": block } })).unwrap();
    assert_eq!(rows(&app), before - 1);
}

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
    0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0x7A, 0x5E,
    0xAB, 0x3F, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn the_export_page_edits_the_title_of_the_html_page() {
    let mut app = app_with_deck();
    app.ui.backstage = true;
    app.ui.backstage_page = lythos_ui::backstage::Page::Export;
    app.ui.export.kind = 2;
    let before = app.session.active().unwrap().page_title().unwrap();
    let mut h = harness(app);
    h.run();
    let field = h.get_by_role_and_label(egui::Role::TextInput, "Title").rect().center();
    click_at(&mut h, field);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("My talk".into()));
    h.run();
    assert_eq!(h.state().session.active().unwrap().page_title(), Some(before), "nothing changes while typing");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().session.active().unwrap().page_title().as_deref(), Some("My talk"));
}

#[test]
fn the_html_export_page_previews_the_shots() {
    let mut app = ready_app().0;
    app.ui.backstage = true;
    app.ui.backstage_page = lythos_ui::backstage::Page::Export;
    app.ui.export.kind = 2;
    let mut h = harness(app);
    h.run();
    assert!(h.query_by_label("Shot 1").is_some(), "the HTML export pictures the deck");
    h.state_mut().ui.export.kind = 4;
    h.run();
    assert!(
        h.query_by_label("Preview").is_none() && h.query_by_label("Shot 1").is_none(),
        "a zip has nothing to picture"
    );
}

#[test]
fn import_offers_the_templates_before_asking_for_the_file() {
    let mut app = app_with_deck();
    app.services.pick_import = Some(Box::new(|| Some("talk.pptx".into())));
    app.services.render_pdf = Some(|_, _| Ok(Vec::new()));
    app.ui.backstage = true;
    app.ui.backstage_page = lythos_ui::backstage::Page::Import;
    let mut h = harness(app);
    h.run();
    for theme in &lythos_web::THEMES {
        assert!(h.query_by_role_and_label(egui::Role::Button, theme.name).is_some(), "{} is offered", theme.name);
    }
    click(&mut h, lythos_web::THEMES[0].name);
    let toast = h.state().toast.as_ref().expect("the chosen file is answered");
    assert!(toast.text.contains("PDF"), "{}", toast.text);
}
