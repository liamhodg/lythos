use super::observe;
use lythos_engine::{
    Command, Session, ShotInfo, Target,
    cmd::{
        block::BlockTarget,
        equation::TexEdit,
        file::{ArchiveOperation, MemberChange},
        nav::{GoTo, InspectShot, ShotRef, ShotTime},
    },
};
use serde_json::{Value, json};

fn pair() -> (Session, Session) {
    let mut a = Session::new();
    a.execute("file.new", &json!({})).unwrap();
    let uid = a.doc().unwrap().uid;
    a.stage_ready(uid, vec![ShotInfo { key: "intro".into(), ..Default::default() }], 3, vec![]);
    let mut b = Session::new();
    b.add_document(a.doc().unwrap().clone());
    (a, b)
}

fn compare<T: Command>((a, b): &mut (Session, Session), cmd: T, id: &str, p: Value) -> Value {
    assert_eq!(T::ID, id);
    assert!(matches_schema(&lythos_engine::find_command(id).unwrap().input_schema(), &p), "{id} {p}");
    let context = a.doc().unwrap().context();
    let actual = a.execute_typed(context, cmd);
    let expected = b.execute(id, &p);
    assert_eq!(actual.as_ref().map_err(|e| e.to_string()), expected.as_ref().map_err(|e| e.to_string()), "{id}");
    assert!(observe(a) == observe(b), "logical content or effects diverged on {id}");
    actual.unwrap()
}

#[test]
fn navigation_selection_and_history_use_the_same_targets_and_effects() {
    let mut decks = pair();
    for (shot, raw) in [(ShotRef::Key("intro".into()), json!("intro")), (ShotRef::Index(0), json!(0))] {
        let params = json!({"shot":raw,"travel":false});
        compare(&mut decks, GoTo { shot, travel: false }, "nav.goto", params);
    }
    compare(&mut decks, InspectShot { shot: None }, "inspect.shot", json!({}));
    compare(&mut decks, ShotTime::new(0.5).unwrap(), "time.set", json!({"t":0.5}));
    for t in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY, -1.0] {
        assert!(ShotTime::new(t).is_err());
    }
    compare(
        &mut decks,
        lythos_engine::cmd::nav::SelectTargets { targets: vec![Target::Block { slide: 0, block: 0 }] },
        "select.set",
        json!({"targets":[{"kind":"block","slide":0,"block":0}]}),
    );
    for id in [
        "format.bold",
        "edit.undo",
        "edit.redo",
        "edit.history",
        "select.clear",
        "nav.next",
        "nav.prev",
        "nav.first",
        "nav.last",
    ] {
        let ctx = decks.0.doc().unwrap().context();
        let value = decks.0.execute_at(ctx, id, &json!({})).unwrap();
        assert_eq!(value, decks.1.execute(id, &json!({})).unwrap());
        assert!(observe(&decks.0) == observe(&decks.1), "{id}");
    }
}

#[test]
fn malformed_formatting_is_reported_before_a_missing_selection() {
    let mut s = pair().0;
    s.execute("select.clear", &json!({})).unwrap();
    let err = s.execute("format.align", &json!({"value":"diagonal"})).unwrap_err();
    assert!(err.to_string().contains("left, center or right"), "{err}");
}

#[test]
fn checked_block_edits_and_formatting_match_json_dispatch() {
    let mut decks = pair();
    let target = BlockTarget::at(0, 0);
    for (id, mut params) in [
        ("format.bold", json!({})),
        ("format.italic", json!({})),
        ("format.underline", json!({})),
        ("format.strike", json!({})),
        ("format.sup", json!({})),
        ("format.sub", json!({})),
        ("format.maths", json!({})),
        ("format.smallcaps", json!({})),
        ("format.clear", json!({})),
        ("format.font", json!({"family":"Arial"})),
        ("format.size", json!({"px":26.0})),
        ("format.grow", json!({"from":26.0})),
        ("format.shrink", json!({"from":28.0})),
        ("format.colour", json!({"value":"#456789"})),
        ("format.align", json!({"value":"center"})),
        ("format.line_height", json!({"value":1.25})),
        ("format.balance", json!({})),
        ("format.paint", json!({"from":target,"look":{}})),
        ("block.hidden", json!({"value":true})),
        ("block.cls", json!({"value":"a b"})),
        ("block.kind", json!({"kind":"html"})),
        ("block.html", json!({"html":"<b>ok</b>"})),
    ] {
        params["target"] = json!(target);
        let context = decks.0.doc().unwrap().context();
        let result = decks.0.execute_at(context, id, &params).unwrap();
        assert_eq!(decks.1.execute(id, &params).unwrap(), result, "{id}");
        assert!(observe(&decks.0) == observe(&decks.1), "checked dispatch differed for {id}");
    }
}

#[test]
fn typed_equations_and_archive_batches_preserve_content_and_history() {
    let mut decks = pair();
    let eq = decks.0.execute("insert.equation", &json!({"slide":0})).unwrap();
    assert_eq!(eq, decks.1.execute("insert.equation", &json!({"slide":0})).unwrap());
    let target = BlockTarget::at(0, eq["block"].as_u64().unwrap() as usize);
    let tex =
        TexEdit { target: Some(target), tex: "x".into(), html: Some("<b>x</b>".into()), ..TexEdit::default() };
    compare(&mut decks, tex, "block.tex", json!({"target":eq,"tex":"x","html":"<b>x</b>"}));
    for session in [&mut decks.0, &mut decks.1] {
        session.execute("deck.macros", &json!({"macros":null,"renders":{"d|x":"x"}})).unwrap();
        assert_eq!(session.execute("inspect.equations", &json!({})).unwrap()["equations"][0]["tex"], "x");
    }
    let context = decks.0.doc().unwrap().context();
    let args = json!({"files":[{"member":"notes","base64":"YWJj"}],"expected":context});
    let files = vec![MemberChange { member: "notes".into(), body: Some(b"abc".to_vec()) }];
    let op = ArchiveOperation::Apply { files, expected: Some(context) };
    let result = decks.0.execute_archive(context, op).unwrap();
    assert_eq!(result, decks.1.execute("archive.apply", &args).unwrap());
    assert!(observe(&decks.0) == observe(&decks.1));
    let before = observe(&decks.0);
    assert!(decks.0.execute_at(context, "edit.undo", &json!({})).is_err());
    assert!(before == observe(&decks.0));
}

#[test]
fn file_and_export_adapters_share_errors_and_outputs() {
    let mut decks = pair();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.html");
    let to = path.to_str().unwrap().to_owned();
    let context = decks.0.doc().unwrap().context();
    let result = decks.0.execute_at(context, "export.html", &json!({"to":to})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(decks.1.execute("export.html", &json!({"to":path})).unwrap(), result);
    assert!(std::fs::read(&path).unwrap() == bytes);
    let before = observe(&decks.0);
    let op = ArchiveOperation::Remove { member: "index.html".into() };
    let err = decks.0.execute_archive(context, op).unwrap_err();
    assert_eq!(
        err.to_string(),
        decks.1.execute("archive.remove", &json!({"member":"index.html"})).unwrap_err().to_string()
    );
    assert!(before == observe(&decks.0) && before == observe(&decks.1));
}

#[test]
fn every_registered_command_has_an_explicit_schema_and_example() {
    for spec in lythos_engine::command_specs() {
        let schema = spec.input_schema();
        assert_eq!(schema["type"], "object", "{}", spec.id);
        assert!(schema.get("properties").is_some(), "{} lacks explicit properties schema", spec.id);
        let examples = schema.get("examples").and_then(Value::as_array).expect("examples array");
        assert!(!examples.is_empty(), "{} lacks schema examples", spec.id);
        for example in examples {
            assert!(
                matches_schema(&schema, example),
                "{} example {example} does not match its own schema {schema}",
                spec.id
            );
        }
    }
}

fn matches_schema(schema: &Value, value: &Value) -> bool {
    let Some(obj) = schema.as_object() else { return true };
    if let Some(expected) = obj.get("const")
        && value != expected
    {
        return false;
    }
    if let Some(allowed) = obj.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return false;
    }
    if let Some(ty) = obj.get("type") {
        let ok = match ty {
            Value::String(name) => matches_type(name, value),
            Value::Array(names) => names.iter().filter_map(Value::as_str).any(|name| matches_type(name, value)),
            _ => true,
        };
        if !ok {
            return false;
        }
    }
    if let Some(n) = value.as_f64() {
        if obj.get("minimum").and_then(Value::as_f64).is_some_and(|min| n < min) {
            return false;
        }
        if obj.get("maximum").and_then(Value::as_f64).is_some_and(|max| n > max) {
            return false;
        }
    }
    if let Some(s) = value.as_str() {
        let len = s.chars().count();
        if obj.get("minLength").and_then(Value::as_u64).is_some_and(|min| len < min as usize) {
            return false;
        }
        if obj.get("maxLength").and_then(Value::as_u64).is_some_and(|max| len > max as usize) {
            return false;
        }
        if let Some(pat) = obj.get("pattern").and_then(Value::as_str)
            && !matches_pattern(pat, s)
        {
            return false;
        }
    }
    if let Some(arr) = value.as_array() {
        if obj.get("minItems").and_then(Value::as_u64).is_some_and(|min| arr.len() < min as usize) {
            return false;
        }
        if obj.get("maxItems").and_then(Value::as_u64).is_some_and(|max| arr.len() > max as usize) {
            return false;
        }
        if let Some(item_schema) = obj.get("items")
            && arr.iter().any(|item| !matches_schema(item_schema, item))
        {
            return false;
        }
    }
    if let Some(map) = value.as_object() {
        if obj.get("minProperties").and_then(Value::as_u64).is_some_and(|min| map.len() < min as usize) {
            return false;
        }
        if let Some(req) = obj.get("required").and_then(Value::as_array)
            && req.iter().filter_map(Value::as_str).any(|k| !map.contains_key(k))
        {
            return false;
        }
        if let Some(deps) = obj.get("dependentRequired").and_then(Value::as_object) {
            for (key, needed) in deps {
                if map.contains_key(key)
                    && needed
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .any(|k| !map.contains_key(k))
                {
                    return false;
                }
            }
        }
        let props = obj.get("properties").and_then(Value::as_object);
        if let Some(props) = props {
            for (k, prop_schema) in props {
                if let Some(v) = map.get(k)
                    && !matches_schema(prop_schema, v)
                {
                    return false;
                }
            }
        }
        if let Some(add) = obj.get("additionalProperties") {
            for (k, v) in map {
                if props.is_some_and(|p| p.contains_key(k)) {
                    continue;
                }
                if add == &Value::Bool(false) || (add.is_object() && !matches_schema(add, v)) {
                    return false;
                }
            }
        }
    }
    if let Some(all) = obj.get("allOf").and_then(Value::as_array)
        && all.iter().any(|sub| !matches_schema(sub, value))
    {
        return false;
    }
    if let Some(any) = obj.get("anyOf").and_then(Value::as_array)
        && !any.iter().any(|sub| matches_schema(sub, value))
    {
        return false;
    }
    if let Some(one) = obj.get("oneOf").and_then(Value::as_array)
        && one.iter().filter(|sub| matches_schema(sub, value)).count() != 1
    {
        return false;
    }
    if let Some(not) = obj.get("not")
        && matches_schema(not, value)
    {
        return false;
    }
    if let Some(cond) = obj.get("if")
        && matches_schema(cond, value)
        && let Some(then) = obj.get("then")
        && !matches_schema(then, value)
    {
        return false;
    }
    true
}

fn matches_type(ty: &str, value: &Value) -> bool {
    match ty {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        _ => true,
    }
}

fn matches_pattern(pat: &str, s: &str) -> bool {
    match pat {
        "^lys-" => s.starts_with("lys-"),
        "^--.+" => s.starts_with("--") && s.len() > 2,
        "^(https?://|mailto:)" => {
            let low = s.to_ascii_lowercase();
            low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:")
        }
        "\\S" => s.chars().any(|c| !c.is_whitespace()),
        other => panic!("unsupported schema pattern in test validator: {other}"),
    }
}

/// Minimal valid 1x1 PNG bytes (signature + IHDR).
fn tiny_png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&1u32.to_be_bytes());
    bytes.extend_from_slice(&1u32.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

struct ExampleFixture {
    dir: tempfile::TempDir,
    deck_path: std::path::PathBuf,
    backup_path: std::path::PathBuf,
}

impl ExampleFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut base = Session::new();
        base.execute("file.new", &json!({})).unwrap();
        // Add engine anchors so Level::Scene commands work, plus a second slide and rich block 0.
        let mut s = base;
        let png_b64 = lythos_engine::cmd::base64_encode(&tiny_png());
        s.execute("archive.add", &json!({"member":"media/plot.png","base64":png_b64})).unwrap();
        let text_json = json!({
            "slides": [
                {
                    "slide": 1,
                    "layout": "lt",
                    "blocks": [
                        {"id": "caption", "text": "Intro key term <span class=\"hi\">part</span>"},
                        {"id": "second", "text": "Second block"}
                    ]
                },
                {
                    "slide": 2,
                    "layout": "lt",
                    "blocks": [
                        {"title": "Slide two"}
                    ]
                }
            ]
        });
        let text_b64 = lythos_engine::cmd::base64_encode(&serde_json::to_vec_pretty(&text_json).unwrap());
        let stage_json = json!({
            "lythos": 1,
            "shots": {
                "intro": {
                    "cam": {
                        "mode": "keys",
                        "keys": [{"t": 0.0, "pos": [0.0, 2.0, 10.0], "target": [0.0, 0.0, 0.0]}]
                    }
                },
                "removed-shot": {"still": true}
            },
            "labels": {
                "removed-label": {"hidden": true}
            },
            "addLabels": [
                {"id": "lys-label1", "text": "Added", "group": "mesh", "local": [0.0, 1.0, 0.0], "on": ["intro"]}
            ]
        });
        let stage_b64 = lythos_engine::cmd::base64_encode(&serde_json::to_vec_pretty(&stage_json).unwrap());
        let app_js = "var NSH = shots.length;\nvar m0 = /shot-(\\d+)/;\n";
        let app_b64 = lythos_engine::cmd::base64_encode(app_js.as_bytes());
        s.execute(
            "archive.apply",
            &json!({"files":[
                {"member":"text.json","base64":text_b64},
                {"member":"stage.json","base64":stage_b64},
                {"member":"app.js","base64":app_b64}
            ]}),
        )
        .unwrap();
        let deck_path = dir.path().join("deck.lys");
        s.execute("file.save_as", &json!({"path": deck_path})).unwrap();

        let backup_path = dir.path().join("backup.lys");
        std::fs::copy(&deck_path, &backup_path).unwrap();
        let backup_len = std::fs::metadata(&backup_path).unwrap().len();
        let note = json!({"file": backup_path, "title": "Backup", "written": 1, "bytes": backup_len});
        std::fs::write(backup_path.with_extension("json"), serde_json::to_vec(&note).unwrap()).unwrap();

        std::fs::write(dir.path().join("figure.png"), tiny_png()).unwrap();
        std::fs::write(dir.path().join("Inter.woff2"), b"wOF2\x00\x01\x00\x00").unwrap();

        Self { dir, deck_path, backup_path }
    }

    fn session_for(&self, id: &str) -> Session {
        let mut s = Session::new();
        s.recovery.dir = Some(self.dir.path().to_path_buf());
        if id == "file.open" || id == "file.recover" {
            return s;
        }
        s.execute("file.open", &json!({"path": self.deck_path})).unwrap();
        let uid = s.doc().unwrap().uid;
        let shots = vec![
            ShotInfo { key: "intro".into(), card: 0, ..Default::default() },
            ShotInfo { key: "second".into(), card: 1, ..Default::default() },
        ];
        s.stage_ready(uid, shots, 2, vec!["mesh".into(), "studio".into()]);
        if id == "shot.join" {
            s.stage_nav(uid, 1);
        }
        match id {
            "block.html" => {
                s.execute("block.kind", &json!({"target":{"slide":0,"block":0},"kind":"html"})).unwrap();
            }
            "block.convert_labels" => {
                s.execute("block.kind", &json!({"target":{"slide":0,"block":0},"kind":"html"})).unwrap();
                s.execute("block.html", &json!({"target":{"slide":0,"block":0},"html":"<svg><text x=\"10\" y=\"20\">Label</text></svg>"})).unwrap();
            }
            "block.alt" | "block.img_replace" => {
                s.execute("block.delete", &json!({"targets":[{"slide":0,"block":0}]})).unwrap();
                s.execute("insert.picture", &json!({"slide":0,"member":"media/plot.png"})).unwrap();
                s.execute("block.move", &json!({"target":{"slide":0,"block":1},"to":0})).unwrap();
            }
            "block.tex" => {
                s.execute("block.delete", &json!({"targets":[{"slide":0,"block":0}]})).unwrap();
                s.execute("insert.equation", &json!({"slide":0})).unwrap();
                s.execute("block.move", &json!({"target":{"slide":0,"block":1},"to":0})).unwrap();
            }
            "equation.convert" => {
                s.execute("block.kind", &json!({"target":{"slide":0,"block":0},"kind":"html"})).unwrap();
                s.execute(
                    "block.html",
                    &json!({"target":{"slide":0,"block":0},"html":"<div class=\"eq\"><i>x</i> = 1</div>"}),
                )
                .unwrap();
            }
            "box.set" | "box.item_add" | "box.item_remove" | "box.item_move" => {
                s.execute("block.delete", &json!({"targets":[{"slide":0,"block":0}]})).unwrap();
                s.execute("insert.box", &json!({"slide":0,"kind":"stats"})).unwrap();
                s.execute("block.move", &json!({"target":{"slide":0,"block":1},"to":0})).unwrap();
            }
            "archive.replace" | "archive.remove" => {
                s.execute("archive.add", &json!({"member":"notes.txt","base64":"aGk="})).unwrap();
            }
            "edit.undo" => {
                s.execute("block.text", &json!({"target":{"slide":0,"block":0},"html":"Changed"})).unwrap();
            }
            "edit.redo" => {
                s.execute("block.text", &json!({"target":{"slide":0,"block":0},"html":"Changed"})).unwrap();
                s.execute("edit.undo", &json!({})).unwrap();
            }
            "edit.copy" | "edit.cut" | "edit.duplicate" | "edit.delete" => {
                s.execute("select.set", &json!({"targets":[{"kind":"block","slide":0,"block":0}]})).unwrap();
            }
            "edit.paste" => {
                s.execute("select.set", &json!({"targets":[{"kind":"block","slide":0,"block":0}]})).unwrap();
                s.execute("edit.copy", &json!({})).unwrap();
            }
            "shot.paste" => {
                s.execute("shot.copy", &json!({})).unwrap();
            }
            _ => {}
        }
        s
    }

    fn resolve_paths(&self, id: &str, example: &Value, run_index: usize) -> Value {
        let mut p = example.clone();
        let Some(map) = p.as_object_mut() else { return p };
        let path_keys: &[&str] = match id {
            "file.open" => &["path"],
            "file.save" | "file.save_as" => &["path"],
            "file.recover" => &["file"],
            "export.html" | "export.zip" | "export.folder" | "archive.extract" => &["to"],
            "block.img_replace" | "font.add" => &["from"],
            _ => &[],
        };
        for &key in path_keys {
            if let Some(rel) = map.get(key).and_then(Value::as_str) {
                let target = if matches!(
                    id,
                    "export.html"
                        | "export.zip"
                        | "export.folder"
                        | "archive.extract"
                        | "file.save"
                        | "file.save_as"
                ) {
                    self.dir.path().join(format!("out-{run_index}-{rel}"))
                } else if id == "file.recover" {
                    self.backup_path.clone()
                } else {
                    self.dir.path().join(rel)
                };
                map.insert(key.to_owned(), json!(target));
            }
        }
        p
    }
}

#[test]
fn every_command_schema_example_executes_against_a_prepared_fixture() {
    let fixture = ExampleFixture::new();
    let specs = lythos_engine::command_specs();
    let mut executed = 0usize;
    let mut run_index = 0usize;
    for spec in specs {
        let schema = spec.input_schema();
        let examples = schema["examples"].as_array().expect("examples");
        for example in examples {
            let mut s = fixture.session_for(spec.id);
            let params = fixture.resolve_paths(spec.id, example, run_index);
            run_index += 1;
            let result = s.execute(spec.id, &params);
            assert!(
                result.is_ok(),
                "command `{}` rejected its own schema example {example}: {:?}",
                spec.id,
                result.err()
            );
        }
        executed += 1;
    }
    assert_eq!(executed, specs.len());
}

#[test]
fn invalid_parameter_combinations_are_rejected_by_both_schema_and_engine() {
    let fixture = ExampleFixture::new();
    let cases: &[(&str, Value)] = &[
        ("stage.prune", json!({})),
        ("stage.prune", json!({"shots": []})),
        ("stage.prune", json!({"labels": []})),
        ("stage.prune", json!({"shots": [], "labels": []})),
        ("stage.prune", json!({"shots": ["intro", 4]})),
        ("stage.prune", json!({"shots": ["intro"], "labels": false})),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "set": {"color": "red"}})),
        (
            "block.part",
            json!({"target": {"slide": 0, "block": 0}, "text": "key term", "element": 0, "set": {"color": "red"}}),
        ),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "text": "", "set": {"color": "red"}})),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "text": "   ", "set": {"color": "red"}})),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "text": "key term"})),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "text": "key term", "set": {}})),
        ("block.part", json!({"text": "key term", "set": {"color": "red"}})),
        ("block.style", json!({"target": {"slide": 0, "block": 0}})),
        ("block.style", json!({"target": {"slide": 0, "block": 0}, "set": {}})),
        ("block.style", json!({"target": {"slide": 0, "block": 0}, "unset": []})),
        ("block.style", json!({"set": {"color": "red"}})),
        ("block.place", json!({"target": {"slide": 0, "block": 0}})),
        ("block.place", json!({"target": {"slide": 0, "block": 0}, "set": {}})),
        ("block.place", json!({"target": {"slide": 0, "block": 0}, "box": {"x": 10, "y": 10, "w": 1}})),
        ("block.place", json!({"target": {"slide": 0, "block": 0}, "box": {"x": 200, "y": 10, "w": 30}})),
        ("block.box", json!({"target": {"slide": 0, "block": 0}, "box": {"x": 10, "y": 10, "w": 1}})),
        ("block.box", json!({"target": {"slide": 0, "block": 0}, "box": {"x": -60, "y": 10, "w": 30}})),
        ("block.delete", json!({"targets": []})),
        ("block.insert", json!({"block": {}})),
        ("block.insert", json!({"slide": 0, "at": -1, "block": {"text": "Bad"}})),
        ("block.insert", json!({"slide": 0, "at": 1.5, "block": {"text": "Bad"}})),
        ("block.insert", json!({"slide": 0, "at": null, "block": {"text": "Bad"}})),
        ("block.insert", json!({"slide": 0, "free": null, "block": {"text": "Bad"}})),
        ("edit.paste", json!({"text": 42})),
        ("insert.text", json!({"kind": "text", "free": "no"})),
        (
            "block.part",
            json!({"target": {"slide": 0, "block": 0}, "text": "key term", "nth": -1, "set": {"color": "red"}}),
        ),
        ("block.part", json!({"target": {"slide": 0, "block": 0}, "element": -1, "set": {"color": "red"}})),
        ("block.img_replace", json!({"target": {"slide": 0, "block": 0}})),
        ("insert.picture", json!({})),
        ("font.add", json!({})),
        ("insert.link", json!({"target": {"slide": 0, "block": 0}, "href": "javascript:alert(1)"})),
        ("box.set", json!({"target": {"slide": 0, "block": 0}, "prop": "radius", "value": true})),
        ("box.set", json!({"target": {"slide": 0, "block": 0}, "prop": "radius", "value": null})),
        ("box.set", json!({"target": {"slide": 0, "block": 0}, "prop": "outlineWidth", "value": 25})),
        ("box.set", json!({"target": {"slide": 0, "block": 0}, "prop": "outline", "value": 12})),
        ("card.box", json!({"box": {"w": 1}})),
        ("card.box", json!({"box": {"x": false, "w": 40}})),
        ("card.box", json!({"box": {"w": null}})),
        ("card.layout", json!({"anchor": "top-left", "width": 5})),
        ("deck.title", json!({"title": ""})),
        ("deck.title", json!({"title": "   "})),
        ("archive.apply", json!({"files":[{"member":"index.html","content":"mistyped"}]})),
        ("archive.apply", json!({"files":[{"member":"index.html"}]})),
        ("archive.apply", json!({"files":[{"member":"index.html","remove":false}]})),
        ("archive.apply", json!({"files":[{"member":"index.html","base64":"","unknown":1}]})),
        ("archive.apply", json!({"files":[],"expectd":{}})),
        ("archive.add", json!({"member":"notes.txt","content":"mistyped"})),
        ("archive.replace", json!({"member": "notes.txt"})),
        ("archive.apply", json!({"files": [{"member": "notes.txt", "from": "a", "base64": "aGk="}]})),
        ("archive.apply", json!({"files": [{"member": "notes.txt", "remove": true, "base64": "aGk="}]})),
        ("shot.set", json!({})),
        ("shot.set", json!({"set": {}})),
        ("shot.set", json!({"key": false, "set": {"still": true}})),
        ("shot.new", json!({"base": false})),
        ("shot.new", json!({"layout": 2})),
        ("shot.join", json!({"key": null})),
        ("shot.join", json!({"keys": ["intro"]})),
        ("shot.copy", json!({"keys": ["intro", false]})),
        ("shot.paste", json!({"text": false})),
        ("shot.paste", json!({"after": 3})),
        ("shot.hide", json!({"hidden": null})),
        ("shot.delete", json!({"keys": [null]})),
        ("shot.delete", json!({"key": null})),
        ("shot.delete", json!(null)),
        ("shot.delete", json!({"shot": "second"})),
        ("shot.delete", json!({"key": "intro", "keys": ["second"]})),
        ("shot.cut", json!({"keys": "intro"})),
        ("shot.move", json!({"to": 1, "key": 0})),
        ("shot.duplicate", json!({"keys": []})),
        ("shot.delete", json!({"keys": []})),
        ("shot.hide", json!({"keys": []})),
        ("shot.move", json!({"keys": [], "to": 0})),
        ("camera.path", json!({"keys": []})),
        ("camera.reset", json!({"key": false})),
        ("camera.path", json!({"keys": [{"t": 0, "pos": [0, 2, 10], "target": [0, 0, 0]}], "fov": 5})),
        ("camera.path", json!({"keys": [{"t": 0, "pos": [0, 2, 10], "target": [0, 0, 0]}], "shift": 1.0})),
        ("camera.edit", json!({"op": "fov"})),
        ("camera.edit", json!({"op": "frame"})),
        ("camera.edit", json!({"op": "fov", "fov": 5})),
        ("scene.speed", json!({"value": 0.1})),
        ("scene.speed", json!({"value": 5.0})),
        ("scene.speed", json!({})),
        ("label.delete", json!({"id": "L0"})),
        ("design.var", json!({"name": "accent", "value": "#111"})),
        ("design.var", json!({"name": "--accent", "value": 4})),
        ("design.var", json!({"name": "--accent"})),
        ("design.style", json!({"selector": ".h"})),
        ("design.style", json!({"selector": ".h", "set": {}})),
        ("design.style", json!({"selector": "", "set": {"color": "#111"}})),
        ("select.set", json!({"targets": [{"kind": "block", "slide": 0}]})),
        ("select.set", json!({"targets": [{"kind": "label"}]})),
        ("select.set", json!({"targets": [{"kind": "card"}]})),
        ("nav.goto", json!({})),
        ("nav.goto", json!({"shot": -1})),
        ("nav.goto", json!({"shot": 0, "travel": 1})),
        ("time.set", json!({"t": -1.0})),
        ("format.size", json!({"target": {"slide": 0, "block": 0}, "px": 2})),
        ("format.line_height", json!({"target": {"slide": 0, "block": 0}, "value": 0.1})),
        ("format.paint", json!({"from": {"slide": 0, "block": 1}})),
        ("format.paint", json!({"target": {"slide": 0, "block": 0}})),
    ];
    for (id, params) in cases {
        let spec = lythos_engine::find_command(id).unwrap_or_else(|| panic!("unknown command {id}"));
        let schema = spec.input_schema();
        assert!(
            !matches_schema(&schema, params),
            "schema for `{id}` unexpectedly accepted invalid input {params}"
        );
        let mut s = fixture.session_for(id);
        let result = s.execute(id, params);
        assert!(result.is_err(), "engine for `{id}` unexpectedly accepted invalid input {params}: {result:?}");
    }
}

#[test]
fn every_closed_command_rejects_an_unadvertised_field_before_execution() {
    let fixture = ExampleFixture::new();
    for spec in lythos_engine::command_specs() {
        let schema = spec.input_schema();
        if schema["additionalProperties"] != false {
            continue;
        }
        let mut session = fixture.session_for(spec.id);
        let mut params = schema["examples"][0].clone();
        params["mistyped"] = json!(true);
        let before = super::observe(&session);
        let err = session.execute(spec.id, &params).unwrap_err();
        assert!(err.to_string().contains("mistyped"), "{}: {err}", spec.id);
        assert_eq!(super::observe(&session), before, "{}", spec.id);
    }
}

#[test]
fn needs_arguments_and_params_summary_agree_with_canonical_schemas() {
    for spec in lythos_engine::command_specs() {
        let schema = spec.input_schema();
        let accepts_empty = matches_schema(&schema, &json!({}));
        assert_eq!(
            !spec.needs_arguments(),
            accepts_empty,
            "`{}`: needs_arguments()={} disagreed with schema matching {{}} ({accepts_empty})",
            spec.id,
            spec.needs_arguments()
        );
        let summary = spec.params_summary();
        assert!(summary.starts_with('{') && summary.ends_with('}'), "`{}` summary malformed: {summary}", spec.id);
        if matches!(
            spec.id,
            "nav.next"
                | "nav.prev"
                | "nav.first"
                | "nav.last"
                | "select.clear"
                | "edit.select_all"
                | "edit.undo"
                | "edit.redo"
                | "edit.history"
                | "edit.copy"
                | "edit.cut"
                | "edit.delete"
                | "edit.duplicate"
                | "file.close"
                | "inspect.deck"
                | "archive.list"
                | "design.styles"
                | "inspect.equations"
                | "deck.runtime"
                | "shot.continue"
        ) {
            if spec.id == "file.close" {
                assert!(summary.contains("discard"));
            } else {
                assert_eq!(summary, "{}", "`{}` zero-arg action summary should be {{}}", spec.id);
            }
            assert!(!spec.needs_arguments(), "`{}` zero-arg action should not need arguments", spec.id);
        }
    }
}

#[test]
fn typed_style_deck_and_scene_commands_match_json_dispatch() {
    use lythos_engine::cmd::{
        SetUnset,
        file::{DeckTitle, PageSize},
        scene::{DesignCamera, DesignVar, SceneSpeed, StagePrune},
        style::{BlockPartStyle, DeckStyle, PartSelector},
    };
    let mut decks = pair();
    assert!(DeckTitle::new(" \t ").is_err());
    assert!(decks.1.execute("deck.title", &json!({"title":" \t "})).is_err());
    compare(
        &mut decks,
        DeckTitle::new("  Canonical\tTalk ").unwrap(),
        "deck.title",
        json!({"title": "Canonical Talk"}),
    );
    compare(&mut decks, PageSize::parse("16:10").unwrap(), "deck.page_size", json!({"size": "16:10"}));

    let mut set = serde_json::Map::new();
    set.insert("color".into(), json!("#112233"));
    let patch = SetUnset { set, unset: vec![] };
    compare(
        &mut decks,
        DeckStyle::new(".h", patch.clone()).unwrap(),
        "design.style",
        json!({"selector": ".h", "set": {"color": "#112233"}}),
    );
    compare(
        &mut decks,
        BlockPartStyle {
            target: BlockTarget::at(0, 0),
            selector: PartSelector::Text { text: "Untitled".into(), nth: 0 },
            patch: patch.clone(),
        },
        "block.part",
        json!({"target": {"slide": 0, "block": 0}, "text": "Untitled", "set": {"color": "#112233"}}),
    );
    compare(&mut decks, SceneSpeed::new(Some(1.5)).unwrap(), "scene.speed", json!({"value": 1.5}));
    compare(&mut decks, DesignCamera::cut(), "design.camera", json!({"move": "cut"}));
    compare(
        &mut decks,
        DesignVar::new("--accent", Some("#b3301a".into())).unwrap(),
        "design.var",
        json!({"name": "--accent", "value": "#b3301a"}),
    );
    compare(
        &mut decks,
        StagePrune::new(vec!["stale".into()], vec![]).unwrap(),
        "stage.prune",
        json!({"shots": ["stale"]}),
    );
    compare(
        &mut decks,
        lythos_engine::cmd::layout::InsertBlock {
            slide: Some(0),
            at: Some(0),
            block: lythos_model::Block { text: Some("Inserted".into()), ..Default::default() },
            free: false,
        },
        "block.insert",
        json!({"slide": 0, "at": 0, "block": {"text": "Inserted"}}),
    );
}

#[test]
fn every_command_rejects_negative_and_null_index_properties() {
    let fixture = ExampleFixture::new();
    let index_schema = json!({"type": "integer", "minimum": 0});
    let mut checked = 0usize;
    for spec in lythos_engine::command_specs() {
        let schema = spec.input_schema();
        let Some(props) = schema.get("properties").and_then(Value::as_object) else {
            continue;
        };
        let base = schema
            .get("examples")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .cloned()
            .unwrap_or_else(|| json!({}));
        for (prop, prop_schema) in props {
            if *prop_schema != index_schema {
                continue;
            }
            for bad_val in [json!(-1), json!(null)] {
                let mut mutated = base.clone();
                mutated.as_object_mut().unwrap().insert(prop.clone(), bad_val.clone());
                assert!(
                    !matches_schema(&schema, &mutated),
                    "schema for `{}` unexpectedly accepted {prop}={bad_val}",
                    spec.id
                );
                let mut s = fixture.session_for(spec.id);
                let result = s.execute(spec.id, &mutated);
                assert!(
                    result.is_err(),
                    "engine for `{}` silently accepted {prop}={bad_val}: {result:?}",
                    spec.id
                );
            }
            checked += 1;
        }
    }
    assert!(checked >= 15, "expected to verify all top-level index properties across commands, checked {checked}");
}

#[test]
fn noop_deck_runtime_and_edits_preserve_revision_and_redo_history() {
    let mut s = crate::opened();
    let before_install = s.doc().unwrap().revision();
    let first = s.execute("deck.runtime", &json!({})).unwrap();
    assert_eq!(first["installed"], true);
    assert_eq!(s.doc().unwrap().revision(), before_install + 1);
    s.take_requests();

    s.execute("block.text", &json!({"slide": 6, "block": 1, "html": "Changed"})).unwrap();
    s.undo().unwrap();
    s.take_requests();

    let rev = s.doc().unwrap().revision();
    let undo_len = s.doc().unwrap().history().undo.len();
    let redo_len = s.doc().unwrap().history().redo.len();
    assert!(redo_len >= 1);

    let second = s.execute("deck.runtime", &json!({})).unwrap();
    assert_eq!(second["installed"], false);
    assert_eq!(s.doc().unwrap().revision(), rev, "already-installed deck.runtime must not bump revision");
    assert_eq!(
        s.doc().unwrap().history().undo.len(),
        undo_len,
        "already-installed deck.runtime must not add an undo entry"
    );
    assert_eq!(
        s.doc().unwrap().history().redo.len(),
        redo_len,
        "already-installed deck.runtime must preserve redo history"
    );
    assert!(s.take_requests().is_empty(), "no reload request should be queued when nothing changed");

    let current_title = s.doc().unwrap().page_title().unwrap();
    s.execute("deck.title", &json!({"title": current_title})).unwrap();
    assert_eq!(s.doc().unwrap().revision(), rev);
    assert_eq!(s.doc().unwrap().history().redo.len(), redo_len);

    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().block(6, 1).unwrap().title.as_deref(), Some("Changed"));
}

#[test]
fn font_sizing_ignores_measurements_from_another_slide_with_same_block_index() {
    use lythos_engine::{BlockRect, CardRect, Rect, Rects};
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let text_json = json!({
        "slides": [
            {"slide": 1, "layout": "ct", "blocks": [{"title": "Slide zero"}]},
            {"slide": 2, "layout": "ct", "blocks": [{"title": "Slide one"}]}
        ]
    });
    let b64 = lythos_engine::cmd::base64_encode(&serde_json::to_vec(&text_json).unwrap());
    s.execute("archive.replace", &json!({"member": "text.json", "base64": b64})).unwrap();
    let uid = s.doc().unwrap().uid;
    let rect = Rect { x: 0.0, y: 0.0, w: 400.0, h: 60.0 };
    s.stage_rects(
        uid,
        Rects::for_card(
            0,
            CardRect { slide: 0, rect },
            vec![BlockRect { index: 0, rect, font_px: Some(80.0), look: Default::default() }],
        ),
    );
    assert_eq!(s.doc().unwrap().font_px(0, 0), Some(80.0));
    assert_eq!(s.doc().unwrap().font_px(1, 0), None, "slide 1 must not inherit slide 0's measured font size");

    let err = s.execute("format.grow", &json!({"target": {"slide": 1, "block": 0}})).unwrap_err().to_string();
    assert!(err.contains("not known"), "expected unknown-size refusal, got: {err}");
    s.execute("format.grow", &json!({"target": {"slide": 0, "block": 0}})).unwrap();
    let grew_px = s.doc().unwrap().font_px(0, 0).unwrap();
    assert!((grew_px - 96.0).abs() < 0.2, "expected step up from 80 px to ~96 px, got {grew_px}");
}

#[test]
fn optional_params_reject_mistyped_values_instead_of_falling_back() {
    let mut s = crate::opened();
    let uid = s.doc().unwrap().uid;
    let slides = s.doc().unwrap().text().unwrap().slides.len();
    let shots: Vec<ShotInfo> =
        (0..slides).map(|i| ShotInfo { key: format!("k{i}"), card: i, ..Default::default() }).collect();
    s.stage_ready(uid, shots, 2, vec!["studio".into()]);
    let eq = s.execute("insert.equation", &json!({ "slide": 6 })).unwrap();
    let eq_block = eq["block"].as_u64().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("exported");

    let cases = [
        ("export.folder", json!({ "to": out, "confirmed": "yes" })),
        ("format.balance", json!({ "target": { "slide": 6, "block": 1 }, "value": "yes" })),
        ("format.grow", json!({ "target": { "slide": 6, "block": 1 }, "from": "big" })),
        ("format.shrink", json!({ "target": { "slide": 6, "block": 1 }, "from": null })),
        ("block.tex", json!({ "target": { "slide": 6, "block": eq_block }, "tex": "x^2", "coalesce": "yes" })),
        ("block.tex", json!({ "target": { "slide": 6, "block": eq_block }, "tex": "x^2", "display": 1 })),
        ("block.tex", json!({ "target": { "slide": 6, "block": eq_block }, "tex": "x^2", "html": 42 })),
        ("file.recover", json!({ "file": "backup.lys", "original": 123 })),
        ("label.set", json!({ "id": "L0", "set": { "hidden": "yes" } })),
        ("label.set", json!({ "id": "L0", "set": { "cls": 123 } })),
        ("label.add", json!({ "group": "studio", "local": [0, 1, 0], "on": ["k0", 1] })),
        ("label.add", json!({ "group": "studio", "local": [0, 1, 0], "text": 123 })),
        ("shot.set", json!({ "key": "k0", "set": { "show": ["a", 2] } })),
        ("shot.set", json!({ "key": "k0", "set": { "inset": "bad" } })),
        ("shot.set", json!({ "key": "k0", "set": { "travel": 123 } })),
        (
            "camera.path",
            json!({ "key": "k0", "keys": [{ "t": 0.0, "pos": [0, 0, 1], "target": [0, 0, 0], "ease": 123 }] }),
        ),
        (
            "block.part",
            json!({ "target": { "slide": 6, "block": 1 }, "text": 123, "element": 0, "set": { "color": "#111" } }),
        ),
        (
            "format.paint",
            json!({ "target": { "slide": 6, "block": 1 }, "from": { "slide": 6, "block": 0 }, "look": "bad" }),
        ),
    ];
    for (cmd, params) in cases {
        let err = s.execute(cmd, &params).unwrap_err();
        assert!(
            matches!(err, lythos_engine::EngineError::BadParams { .. }),
            "expected BadParams for {cmd} with {params}, got {err:?}"
        );
    }
}
