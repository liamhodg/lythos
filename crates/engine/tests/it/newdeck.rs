use lythos_engine::Session;
use serde_json::json;

#[test]
fn the_blank_studio_opens_at_full_level_with_one_title_slide_and_saves_and_reopens() {
    let mut s = Session::new();
    let r = s.execute("file.new", &json!({ "template": "blank" })).unwrap();
    assert_eq!(r["slides"], 1);
    assert_eq!(r["level"], 2, "scene level: the framework carries the engine hooks");
    let d = s.doc().unwrap();
    assert!(d.path.is_none(), "not saved anywhere yet");
    for m in [
        "index.html",
        "text.json",
        "fonts.css",
        "lythos.js",
        "app.js",
        "main.js",
        "shots.js",
        "lib/film.js",
        "lib/three.js",
        "scenes/example.js",
        "README.md",
    ] {
        assert!(d.archive().contains(m), "{m}");
    }
    assert!(String::from_utf8_lossy(&d.archive().get("app.js").unwrap().bytes).contains("lythos-hook"));
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("studio.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let mut re = Session::new();
    let r2 = re.execute("file.open", &json!({ "path": out })).unwrap();
    assert_eq!((r2["slides"].as_u64(), r2["level"].as_u64()), (Some(1), Some(2)));
    assert!(r2["textError"].is_null());
}

#[test]
fn a_new_deck_can_be_edited_like_any_other() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("block.text", &json!({ "target": { "slide": 0, "block": 0 }, "html": "My talk" })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides[0].blocks[0].title.as_deref(), Some("My talk"));
    s.execute("insert.text", &json!({ "kind": "text", "slide": 0 })).unwrap();
    assert_eq!(s.doc().unwrap().text().unwrap().slides[0].blocks.len(), 4);
}

#[test]
fn new_from_a_deck_keeps_the_engine_and_scenes_and_has_one_title_slide() {
    let mut s = Session::new();
    let from = super::fixture();
    let r = s.execute("file.new", &json!({ "template": { "from": from } })).unwrap();
    assert_eq!(r["slides"], 1);
    let d = s.doc().unwrap();
    assert!(d.path.is_none());
    assert!(d.archive().get("app.js").unwrap().bytes.len() > 500_000, "the chosen deck's engine");
    assert!(d.text().unwrap().labels.len() > 100, "its drawn strings are kept");
    assert!(s.execute("file.new", &json!({ "template": 3 })).is_err());
}

#[test]
fn words_elements_and_the_whole_deck_can_be_restyled_with_commands() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let title = |s: &Session| s.doc().unwrap().text().unwrap().slides[0].blocks[0].title.clone().unwrap();
    s.execute("block.text", &json!({ "target": { "slide": 0, "block": 0 }, "html": "Free decompression" }))
        .unwrap();
    let t = json!({ "slide": 0, "block": 0 });
    s.execute(
        "block.part",
        &json!({ "target": t, "text": "decompression", "set": { "color": "#a33", "fontSize": "1.2em" } }),
    )
    .unwrap();
    assert_eq!(title(&s), "Free <span style=\"color:#a33;font-size:1.2em\">decompression</span>");
    s.execute(
        "block.part",
        &json!({ "target": t, "text": "decompression", "set": { "fontWeight": "700" }, "unset": ["fontSize"] }),
    )
    .unwrap();
    assert_eq!(title(&s), "Free <span style=\"color:#a33;font-weight:700\">decompression</span>");
    assert!(
        s.execute("block.part", &json!({ "target": t, "text": "span", "set": { "color": "red" } })).is_err(),
        "tags are not words"
    );

    let html = "<div class=\"stats\"><div class=\"stat\">12</div><div class=\"stat\">7</div></div>";
    s.execute("block.insert", &json!({ "slide": 0, "block": { "html": html } })).unwrap();
    let n = s.doc().unwrap().text().unwrap().slides[0].blocks.len() - 1;
    s.execute(
        "block.part",
        &json!({ "target": { "slide": 0, "block": n }, "element": 2, "set": { "background": "#eee", "borderTop": "3px solid #094183", "--d": "2" } }),
    )
    .unwrap();
    let got = s.doc().unwrap().text().unwrap().slides[0].blocks[n].html.clone().unwrap();
    assert!(
        got.contains("<div class=\"stat\" style=\"background:#eee;border-top:3px solid #094183;--d:2\">7</div>"),
        "{got}"
    );

    let page = |s: &Session| {
        String::from_utf8_lossy(&s.doc().unwrap().archive().get("index.html").unwrap().bytes).into_owned()
    };
    let before = page(&s);
    s.execute(
        "design.style",
        &json!({ "selector": ".h", "set": { "fontFamily": "Georgia, serif", "letterSpacing": "0.02em" } }),
    )
    .unwrap();
    assert!(page(&s).contains(".h{font-family:Georgia, serif;letter-spacing:0.02em}"));
    assert_eq!(s.execute("design.styles", &json!({})).unwrap()[0]["selector"], ".h");
    assert!(s.execute("design.style", &json!({ "selector": "a{}</style>", "set": { "color": "red" } })).is_err());
    s.execute("design.style", &json!({ "selector": ".h", "unset": ["fontFamily", "letterSpacing"] })).unwrap();
    assert_eq!(page(&s), before);
}

#[test]
fn diagram_labels_can_be_turned_into_words_that_can_be_typed_into() {
    let svg = r##"<svg viewBox="0 0 800 380" font-family="Calibri"><defs><text>mask</text></defs><g font-size="20" fill="#5f6b7a" text-anchor="end"><text x="85" y="306">-20%</text></g><text transform="translate(26,165) rotate(-90)" text-anchor="middle" font-size="21" fill="#33373f">Share</text><text class="w" x="70" y="147" dx="10" font-weight="700" style="animation:pg 2s infinite; fill:#094183">Melton <tspan fill="#5A6172" font-size="22">n=72</tspan></text></svg>"##;
    let out = lythos_engine::cmd::labels::convert(svg).unwrap();
    assert!(out.contains("<defs><text>mask</text></defs>"), "patterns are left alone");
    assert_eq!(out.matches("<foreignObject").count(), 3);
    assert!(
        out.contains(r#"<foreignObject x="85" y="306""#)
            && out.contains("translate(-100%,-0.82em)")
            && out.contains("color:#5f6b7a"),
        "{out}"
    );
    assert!(
        out.contains(r#"transform="translate(26,165) rotate(-90)""#) && out.contains("translate(-50%,-0.82em)"),
        "{out}"
    );
    assert!(
        out.contains(r#"x="80" y="147""#)
            && out.contains(r#"class="w" style="animation:pg 2s infinite;overflow:visible""#),
        "{out}"
    );
    assert!(out.contains(r##"color:#094183;font-weight:700">Melton <span style="color:#5A6172;font-size:22px">n=72</span></div>"##), "{out}");
    assert!(lythos_engine::cmd::labels::convert(&out.replace("<defs><text>mask</text></defs>", "")).is_none());

    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.execute("block.insert", &json!({ "slide": 0, "block": { "html": svg } })).unwrap();
    let n = s.doc().unwrap().text().unwrap().slides[0].blocks.len() - 1;
    s.execute("block.convert_labels", &json!({ "target": { "slide": 0, "block": n } })).unwrap();
    let html = s.doc().unwrap().text().unwrap().slides[0].blocks[n].html.clone().unwrap();
    assert!(html.contains("lys-label") && html.contains("Melton"), "{html}");
    assert!(s.execute("block.convert_labels", &json!({ "target": { "slide": 0, "block": 0 } })).is_err());
}

#[test]
fn templates_reopen_with_one_visible_editable_shot() {
    use lythos_engine::ShotInfo;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("two.lys");
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let intro = ShotInfo { key: "intro".to_owned(), ..Default::default() };
    s.stage_ready(s.doc().unwrap().uid, vec![intro], 2, vec![]);
    s.execute("shot.new", &json!({})).unwrap();
    s.execute("shot.hide", &json!({"key":"intro"})).unwrap();
    s.execute("file.save_as", &json!({"path":source})).unwrap();
    for (i, path) in [source, super::fixture().into()].iter().enumerate() {
        let out = dir.path().join(format!("template-{i}.lys"));
        s.execute("file.new", &json!({"template":{"from":path}})).unwrap();
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"New talk"})).unwrap();
        s.execute("file.save_as", &json!({"path":out})).unwrap();
        s.execute("file.open", &json!({"path":out})).unwrap();
        let d = s.doc().unwrap();
        let stage = d.stage().unwrap();
        let keys = stage.order.as_ref().unwrap();
        assert_eq!(keys.len(), 1);
        let shot = &stage.shots.as_ref().unwrap()[&keys[0]];
        assert_ne!(shot.hidden, Some(true));
        assert_eq!(shot.same, Some(false));
        assert!(d.card_check);
        s.stage_ready(d.uid, vec![ShotInfo { key: keys[0].clone(), ..Default::default() }], 2, vec![]);
        assert!(s.doc().unwrap().level_note.is_none());
        s.execute("block.text", &json!({"slide":0,"block":0,"html":"Still editable"})).unwrap();
        s.execute("shot.new", &json!({})).unwrap();
    }
}
