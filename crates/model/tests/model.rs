#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use lythos_archive::Archive;
use lythos_model::{Block, DeckText, Kind, Level, StageData, classify, find_anchor_lines};

fn fixture() -> Archive {
    let bytes =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/free-decompression-v3.lys")).unwrap();
    Archive::from_bytes(&bytes).unwrap().0
}

fn text_of(a: &Archive, p: &str) -> String {
    String::from_utf8(a.get(p).unwrap().bytes.to_vec()).unwrap()
}

#[test]
fn text_json_round_trips_byte_for_byte() {
    let src = text_of(&fixture(), "text.json");
    let d = DeckText::parse(&src).unwrap();
    assert_eq!(d.slides.len(), 30);
    // Serialised JSON ends with a trailing newline; the reference file has none. That one byte
    // is the only difference.
    assert_eq!(
        d.to_json().unwrap(),
        format!("{}\n", src.trim_end_matches('\n')),
        "load then save must not change the reference file"
    );
}

#[test]
fn unknown_keys_survive_at_every_level() {
    let src = r#"{
 "slides": [
  {
   "slide": 1,
   "layout": "lt",
   "future": {
    "a": 1
   },
   "blocks": [
    {
     "title": "T",
     "newthing": [
      1,
      2
     ]
    }
   ]
  }
 ],
 "labels": {},
 "top": true
}
"#;
    let d = DeckText::parse(src).unwrap();
    let out = d.to_json().unwrap();
    assert!(out.contains("\"future\"") && out.contains("\"newthing\"") && out.contains("\"top\""));
    assert_eq!(DeckText::parse(&out).unwrap(), d);
}

#[test]
fn block_kind_follows_the_key_order_rule() {
    let b: Block = serde_json::from_str(r#"{"html":"<p>","text":"x","title":"y"}"#).unwrap();
    assert_eq!(b.kind(), Kind::Title);
    let b: Block = serde_json::from_str(r#"{"tex":"x","html":"<p>"}"#).unwrap();
    assert_eq!(b.kind(), Kind::Tex);
    let b: Block = serde_json::from_str(r#"{"wat":1}"#).unwrap();
    assert_eq!(b.kind(), Kind::Unknown);
}

#[test]
fn new_style_blocks_write_in_the_documented_key_order() {
    let b: Block = serde_json::from_str(
        r#"{"html":"<img>","box":{"x":62.5,"y":12,"w":30},"id":"m81cd","alt":"A","img":"media/a.png","style":{"borderRadius":"0.9vw"}}"#,
    )
    .unwrap();
    let out = serde_json::to_string(&b).unwrap();
    let pos = |k: &str| out.find(&format!("\"{k}\"")).unwrap();
    assert!(
        pos("img") < pos("alt")
            && pos("alt") < pos("id")
            && pos("id") < pos("box")
            && pos("box") < pos("style")
            && pos("style") < pos("html")
    );
}

#[test]
fn bad_json_names_member_line_and_column() {
    let e = DeckText::parse("{\n \"slides\": [\n  oops").unwrap_err().to_string();
    assert!(e.contains("text.json") && e.contains("line 3"), "{e}");
    assert!(StageData::parse("{").unwrap_err().to_string().contains("stage.json"));
}

#[test]
fn stage_data_round_trips_with_null_tmax_and_unknown_keys() {
    let src = r#"{
 "lythos": 1,
 "speed": 0.5,
 "shots": {
  "stSlice": {
   "cam": {
    "mode": "keys",
    "keys": [
     {
      "t": 0.0,
      "pos": [
       1.0,
       2.0,
       3.0
      ],
      "target": [
       0.0,
       0.0,
       0.0
      ],
      "ease": "smooth"
     }
    ]
   },
   "tMax": null,
   "futureShotKey": 7
  }
 },
 "labels": {
  "0:support": {
   "dx": 40.0,
   "dy": 0.0
  }
 },
 "another": "kept"
}
"#;
    let s = StageData::parse(src).unwrap();
    assert_eq!(s.to_json().unwrap(), src);
}

#[test]
fn empty_overrides_prune_and_a_bare_stage_is_empty() {
    let mut s = StageData::parse(r#"{"lythos":1,"shots":{"a":{}},"labels":{},"macros":{}}"#).unwrap();
    assert!(s.is_empty());
    s.prune();
    assert!(s.shots.is_none() && s.labels.is_none() && s.macros.is_none());
    let shots = [("a".to_string(), lythos_model::ShotOverride { rate: Some(2.0), ..Default::default() })]
        .into_iter()
        .collect();
    let s = StageData { shots: Some(shots), ..Default::default() };
    assert!(!s.is_empty());
}

#[test]
fn reference_deck_is_level_two_and_both_anchors_are_found() {
    let a = fixture();
    let app = text_of(&a, "app.js");
    let (pre, post) = find_anchor_lines(&app);
    assert!(pre.is_some() && post.is_some() && pre < post, "{pre:?} {post:?}");
    let lvl = classify(
        true,
        Some(&text_of(&a, "text.json")),
        Some(&app),
        a.contains("src/main.js"),
        a.contains("package.json"),
    );
    assert_eq!(lvl, Level::Code);
    assert_eq!(classify(true, Some(&text_of(&a, "text.json")), Some(&app), false, false), Level::Scene);
}

#[test]
fn levels_degrade_cleanly() {
    assert_eq!(classify(false, None, None, false, false), Level::PlayOnly);
    assert_eq!(classify(true, None, None, false, false), Level::PlayOnly);
    assert_eq!(classify(true, Some("{not json"), None, false, false), Level::PlayOnly);
    assert_eq!(classify(true, Some(r#"{"slides":[]}"#), None, false, false), Level::Text);
    assert_eq!(
        classify(true, Some(r#"{"slides":[]}"#), Some("var NSH = shots.length;\n"), false, false),
        Level::Text
    );
    assert_eq!(
        classify(
            true,
            Some(r#"{"slides":[]}"#),
            Some("  const NSH = shots.length;\n let m0 = /shot-(\\d+)/;\n"),
            false,
            false
        ),
        Level::Scene
    );
    assert_eq!(
        classify(true, Some(r#"{"slides":[]}"#), Some("import('./main.js'); // lythos-hook\n"), false, false),
        Level::Scene
    );
}

#[test]
fn anchors_match_only_at_line_start_after_indent() {
    let (a, b) = find_anchor_lines("x; var NSH = shots.length;\n// let m0 = /shot-/\n");
    assert!(a.is_none() && b.is_none());
}

use lythos_model::{HOOK_MARK, Patched, patch_engine};

const ENGINE: &str = "(() => {\n  var shots = [];\n  var NSH = shots.length;\n  function go(i) {}\n  var m0 = /shot-(\\d+)/.exec(location.hash);\n  go(0);\n})();\n";

fn applied(js: &str) -> String {
    match patch_engine(js) {
        Patched::Applied(s) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn engine_patch_inserts_both_hooks_before_their_anchors_with_the_same_indent() {
    let out = applied(ENGINE);
    let lines: Vec<&str> = out.lines().collect();
    let pre = lines.iter().position(|l| l.contains("__lysPre")).unwrap();
    let post = lines.iter().position(|l| l.contains("window.__lys = {")).unwrap();
    assert!(lines[pre + 1].contains("var NSH = shots.length;"));
    assert!(lines[post + 1].contains("var m0 = /shot-"));
    assert!(lines[pre].starts_with("  if (") && lines[post].starts_with("  window.__lys"));
    assert_eq!(out.lines().count(), ENGINE.lines().count() + 2);
}

#[test]
fn applying_twice_equals_applying_once() {
    let once = applied(ENGINE);
    assert!(once.contains(HOOK_MARK));
    assert_eq!(patch_engine(&once), Patched::AlreadyApplied);
}

#[test]
fn a_missing_anchor_leaves_the_bytes_alone() {
    assert_eq!(patch_engine("var x = 1;\n"), Patched::NoAnchors);
    assert_eq!(patch_engine("  var NSH = shots.length;\n"), Patched::NoAnchors);
    let reversed = "  var m0 = /shot-(\\d+)/;\n  var NSH = shots.length;\n";
    assert_eq!(patch_engine(reversed), Patched::NoAnchors, "post before pre");
    assert_eq!(classify(true, Some(r#"{"slides":[]}"#), Some(reversed), true, true), Level::Text);
}

#[test]
fn the_reference_engine_patches_and_keeps_every_other_line() {
    let a = fixture();
    let app = text_of(&a, "app.js");
    let out = applied(&app);
    assert_eq!(out.lines().count(), app.lines().count() + 2);
    let kept: Vec<&str> = out.lines().filter(|l| !l.contains(HOOK_MARK)).collect();
    assert_eq!(kept, app.lines().collect::<Vec<_>>());
    assert_eq!(out.ends_with('\n'), app.ends_with('\n'));
}

use lythos_model::{LoaderPatch, RUNTIME_TAG, patch_loader};

const PAGE: &str = "<html><head><link rel=\"stylesheet\" href=\"fonts.css\"></head><body><script>var other = 1;</script>\n<script>\nfetch('text.json').then(r => r.json()).then(() => { const s = document.createElement('script'); s.src = 'app.js'; });\n</script>\n</body></html>";

#[test]
fn the_loader_script_is_replaced_whole_and_nothing_else_moves() {
    let LoaderPatch::Applied(out) = patch_loader(PAGE) else { panic!("not applied") };
    assert!(out.contains(RUNTIME_TAG));
    assert!(!out.contains("fetch('text.json')"));
    assert!(out.contains("<script>var other = 1;</script>"), "another inline script is left alone");
    assert_eq!(
        out.replace(RUNTIME_TAG, ""),
        PAGE.replace(&PAGE[PAGE.rfind("<script>\nfetch").unwrap()..PAGE.rfind("</script>").unwrap() + 9], "")
    );
}

#[test]
fn applying_the_loader_patch_twice_equals_once() {
    let LoaderPatch::Applied(once) = patch_loader(PAGE) else { panic!("not applied") };
    assert_eq!(patch_loader(&once), LoaderPatch::AlreadyApplied);
}

#[test]
fn loader_detection_uses_script_sources_and_ignores_comments() {
    assert_eq!(patch_loader("<SCRIPT defer SRC = './lythos.js?v=2'></SCRIPT>"), LoaderPatch::AlreadyApplied);
    assert_eq!(patch_loader(&format!("<!-- {RUNTIME_TAG} -->")), LoaderPatch::NotRecognised);
    let literal = r#"<script>const sample = '</script.foo><script src="lythos.js">';</script>"#;
    assert_eq!(patch_loader(literal), LoaderPatch::NotRecognised);
}

#[test]
fn an_unrecognised_loader_leaves_the_page_alone() {
    assert_eq!(patch_loader("<html><script>fetch('other.json')</script></html>"), LoaderPatch::NotRecognised);
    assert_eq!(patch_loader("<html><script src=\"x.js\"></script></html>"), LoaderPatch::NotRecognised);
    assert_eq!(
        patch_loader("<html><script>fetch('text.json')</script></html>"),
        LoaderPatch::NotRecognised,
        "app.js is also required"
    );
}

#[test]
fn the_reference_page_patches_and_only_the_script_element_changes() {
    let a = fixture();
    let html = text_of(&a, "index.html");
    let LoaderPatch::Applied(out) = patch_loader(&html) else { panic!("reference loader not recognised") };
    assert!(out.contains(RUNTIME_TAG) && out.len() < html.len());
    assert_eq!(out.matches("<script").count(), html.matches("<script").count());
    let head = &html[..html.find("<script>\n// All slide text").unwrap()];
    assert!(out.starts_with(head));
}

#[test]
fn supported_stage_extensions_and_explicit_null_survive() {
    let input = serde_json::json!({"lythos":1,"custom":true,"stage":{"w":1600.0,"h":900.0,"units":"px"},
        "shots":{"s":{"tMax":null,"extraData":3,"travel":{"x":1},"cam":{"mode":"keys","lens":"a","keys":[{"t":1.0,"pos":[0.0,1.0,2.0],"target":[0.0,0.0,0.0],"x":2}]}}}});
    let data = lythos_model::StageData::parse(&input.to_string()).unwrap();
    let output: serde_json::Value = serde_json::from_str(&data.to_json().unwrap()).unwrap();
    assert_eq!(input, output);
}
