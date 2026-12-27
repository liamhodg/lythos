use super::observe;
use lythos_engine::{
    Action, Command, Session, ShotIndex, ShotInfo, SlideIndex, Target,
    cmd::{
        block::{Alignment, BlockChange, BlockTarget, Change, Format, Formatting, SetBlockText, TextKind},
        equation::{Equation, TexEdit},
        export::Export,
        file::{ArchiveOperation, MemberChange, StartDocument},
        nav::{GoTo, ShotRef, ShotTime},
    },
};
use serde_json::{Value, json};

fn pair() -> (Session, Session) {
    let mut a = Session::new();
    a.start_document(StartDocument::New { template: None }).unwrap();
    let uid = a.doc().unwrap().uid;
    a.stage_ready(uid, vec![ShotInfo { key: "intro".into(), ..Default::default() }], 3, vec![]);
    a.journal.clear();
    let mut b = Session::new();
    b.add_document(a.doc().unwrap().clone());
    (a, b)
}

fn compare((a, b): &mut (Session, Session), cmd: Command, id: &str, p: Value) -> Value {
    let context = a.doc().unwrap().context();
    let actual = a.execute_typed(context, cmd);
    let expected = b.execute(id, &p);
    assert_eq!(actual.as_ref().map_err(|e| e.to_string()), expected.as_ref().map_err(|e| e.to_string()), "{id}");
    assert!(observe(a) == observe(b), "logical content or effects diverged on {id}");
    assert_eq!(a.journal.back().map(|r| r.id), b.journal.back().map(|r| r.id), "{id}");
    actual.unwrap()
}

#[test]
fn navigation_selection_and_history_use_the_same_targets_and_effects() {
    let mut decks = pair();
    for shot in [ShotRef::Key("intro".into()), ShotRef::Index(ShotIndex::new(0))] {
        let params = json!({"shot":shot,"travel":false});
        compare(&mut decks, Command::GoTo(GoTo { shot, travel: false }), "nav.goto", params);
    }
    compare(&mut decks, Command::InspectShot(None), "inspect.shot", json!({}));
    compare(&mut decks, Command::SetTime(ShotTime::new(0.5).unwrap()), "time.set", json!({"t":0.5}));
    for t in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY, -1.0] {
        assert!(ShotTime::new(t).is_err());
    }
    compare(
        &mut decks,
        Command::Select(vec![Target::Block { slide: 0, block: 0 }]),
        "select.set",
        json!({"targets":[{"kind":"block","slide":0,"block":0}]}),
    );
    compare(&mut decks, Command::Format(Format { target: None, style: Formatting::Bold {} }), "format.bold", json!({}));
    for action in [Action::Undo, Action::Redo, Action::History, Action::Deselect, Action::Next, Action::Previous, Action::First, Action::Last] {
        compare(&mut decks, Command::Action(action), action.id(), json!({}));
    }
}

#[test]
fn block_edits_and_all_formatting_variants_replay_through_the_json_adapter() {
    use Formatting::*;
    let mut decks = pair();
    let target = BlockTarget::at(0, 0);
    let recorded = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let output = recorded.clone();
    decks.0.set_replay_sink(Some(Box::new(move |id, args| output.borrow_mut().push((id.to_owned(), args.clone())))));
    for style in [
        Bold {},
        Italic {},
        Underline {},
        Strike {},
        Superscript {},
        Subscript {},
        Maths {},
        SmallCaps {},
        Clear {},
        Font { family: "Arial".into() },
        Size { px: 26.0 },
        Grow { from: Some(26.) },
        Shrink { from: Some(28.) },
        Colour { value: "#456789".into() },
        Align { value: Alignment::Center },
        LineHeight { value: 1.25 },
        Balance { value: None },
        Paint { from: target.clone(), look: Default::default() },
    ] {
        let op = Command::Format(Format { target: Some(target.clone()), style });
        let context = decks.0.doc().unwrap().context();
        let result = decks.0.execute_typed(context, op).unwrap();
        let (id, args) = recorded.borrow_mut().pop().unwrap();
        assert_eq!(args["target"], json!({"slide":0,"block":0}));
        assert_eq!(decks.1.execute(&id, &args).unwrap(), result, "{id}");
        assert!(observe(&decks.0) == observe(&decks.1), "replay failed for {id}");
    }
    for (change, id, args) in [
        (Change::Hidden { value: true }, "block.hidden", json!({"slide":0,"block":0,"value":true})),
        (Change::Class { value: Some("a b".into()) }, "block.cls", json!({"slide":0,"block":0,"value":"a b"})),
        (Change::Kind { kind: TextKind::Html }, "block.kind", json!({"slide":0,"block":0,"kind":"html"})),
    ] {
        compare(&mut decks, Command::ChangeBlock(BlockChange { target: target.clone(), change }), id, args);
    }
    compare(&mut decks, Command::SetBlockHtml(SetBlockText::at(0, 0, "<b>ok</b>".into())), "block.html", json!({"target":target,"html":"<b>ok</b>"}));
}

#[test]
fn typed_equations_and_archive_batches_preserve_content_history_and_replay() {
    let mut decks = pair();
    let eq = compare(&mut decks, Command::Equation(Equation::Insert { slide: Some(SlideIndex::new(0)) }), "insert.equation", json!({"slide":0}));
    let target = BlockTarget::at(0, eq["block"].as_u64().unwrap() as usize);
    let tex = TexEdit { target: Some(target), tex: "x".into(), html: Some("<b>x</b>".into()), ..TexEdit::default() };
    compare(&mut decks, Command::Equation(Equation::Edit(tex)), "block.tex", json!({"target":eq,"tex":"x","html":"<b>x</b>"}));
    compare(
        &mut decks,
        Command::Equation(Equation::SetMacros { macros: None, renders: [("d|x".into(), "x".into())].into() }),
        "deck.macros",
        json!({"macros":null,"renders":{"d|x":"x"}}),
    );
    compare(&mut decks, Command::Action(Action::ListEquations), "inspect.equations", json!({}));
    let context = decks.0.doc().unwrap().context();
    let args = json!({"files":[{"member":"notes","base64":"YWJj"}],"expected":context});
    let recorded = args.clone();
    decks.0.set_replay_sink(Some(Box::new(move |id, params| {
        assert_eq!(id, "archive.apply");
        assert_eq!(params, &recorded);
    })));
    let files = vec![MemberChange { member: "notes".into(), body: Some(b"abc".to_vec()) }];
    compare(&mut decks, Command::Archive(ArchiveOperation::Apply { files, expected: Some(context) }), "archive.apply", args);
    let before = observe(&decks.0);
    assert!(decks.0.execute_typed(context, Command::Action(Action::Undo)).is_err());
    assert!(before == observe(&decks.0));
}

#[test]
fn file_and_export_adapters_share_errors_and_outputs() {
    let mut decks = pair();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.html");
    let to = path.to_str().unwrap().to_owned();
    let context = decks.0.doc().unwrap().context();
    let result = decks.0.execute_typed(context, Command::Export(Export::Html { to })).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(decks.1.execute("export.html", &json!({"to":path})).unwrap(), result);
    assert!(std::fs::read(&path).unwrap() == bytes);
    let before = observe(&decks.0);
    let op = ArchiveOperation::Remove { member: "index.html".into() };
    let err = decks.0.execute_typed(context, Command::Archive(op)).unwrap_err();
    assert_eq!(err.to_string(), decks.1.execute("archive.remove", &json!({"member":"index.html"})).unwrap_err().to_string());
    assert!(before == observe(&decks.0) && before == observe(&decks.1));
}

#[test]
fn every_registered_command_has_an_explicit_schema_and_example() {
    for spec in lythos_engine::command_specs() {
        let schema = spec.input_schema();
        assert_eq!(schema["type"], "object", "{}", spec.id);
        assert!(schema.get("properties").is_some(), "{} lacks explicit properties schema", spec.id);
        assert!(schema.get("examples").and_then(|e| e.as_array()).is_some_and(|a| !a.is_empty()), "{} lacks schema examples", spec.id);
    }
}
