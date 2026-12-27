use lythos_engine::{Request, Session, TexError, TexRenderer};
use lythos_model::{Kind, is_legacy_equation, legacy_inlines, legacy_to_tex};
use serde_json::json;

use super::opened;

struct Stub;
impl TexRenderer for Stub {
    fn render(&self, tex: &str, display: bool) -> Result<String, TexError> {
        match tex.find("\\fra") {
            Some(p) if !tex.contains("\\frac") => Err(TexError { message: "Undefined control sequence: \\fra".into(), position: Some(p), length: 4 }),
            _ => Ok(format!("<span class=\"katex{}\">{tex}</span>", if display { "-display" } else { "" })),
        }
    }
}

fn member_text(s: &Session, path: &str) -> Option<String> {
    s.doc().unwrap().archive.get(path).map(|e| String::from_utf8_lossy(&e.bytes).into_owned())
}

fn block(s: &Session, slide: usize, i: usize) -> lythos_model::Block {
    s.doc().unwrap().text.as_ref().unwrap().slides[slide].blocks[i].clone()
}

#[test]
fn the_first_equation_adds_the_stylesheet_and_its_link() {
    let mut s = opened();
    assert!(member_text(&s, "katex.css").is_none());
    s.execute("nav.goto", &json!({ "shot": 6 })).ok();
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let i = r["block"].as_u64().unwrap() as usize;
    let b = block(&s, 2, i);
    assert_eq!(b.tex.as_deref(), Some(""));
    assert_eq!(b.display, Some(true));
    assert!(b.html.unwrap().starts_with("<div class=\"lys-tex\" data-tex=\"\""));
    let css = member_text(&s, "katex.css").unwrap();
    assert!(css.contains("KaTeX_Main") && css.contains(".lys-tex .katex{font-size:1em}"));
    assert!(member_text(&s, "index.html").unwrap().contains("<link rel=\"stylesheet\" href=\"katex.css\">"));
    assert!(s.take_requests().iter().any(|r| matches!(r, Request::Reload)));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(member_text(&s, "katex.css").is_none());
    assert!(!member_text(&s, "index.html").unwrap().contains("katex.css"));
}

#[test]
fn installing_the_equation_stylesheet_needs_only_one_reload() {
    let mut s = opened();
    s.execute("deck.runtime", &json!({})).unwrap();
    s.take_requests();
    s.execute("insert.equation", &json!({"slide":2})).unwrap();
    assert_eq!(s.take_requests(), [Request::Reload]);
    s.execute("insert.equation", &json!({"slide":2})).unwrap();
    assert_eq!(s.take_requests(), [Request::Card { slide: 2 }]);
}

#[test]
fn a_new_font_grows_the_shared_sheet_once_and_plain_edits_keep_it() {
    let mut s = opened();
    let block = s.execute("insert.equation", &json!({"slide":2})).unwrap()["block"].clone();
    s.take_requests();
    assert!(!member_text(&s, "katex.css").unwrap().contains("font-family:'KaTeX_Fraktur'"));
    let op = json!({"target":{"slide":2,"block":block},"tex":"\\mathfrak{x}","html":"<span class=\"mathfrak\">x</span>"});
    s.execute("block.tex", &op).unwrap();
    assert!(s.take_requests().iter().any(|r| matches!(r, Request::Reload)));
    let css = s.doc().unwrap().archive.get("katex.css").unwrap().bytes.clone();
    assert!(std::str::from_utf8(&css).unwrap().contains("font-family:'KaTeX_Fraktur'"));
    s.execute("block.tex", &op).unwrap();
    s.execute("block.text", &json!({"target":{"slide":6,"block":1},"html":"<b>Plain title</b>"})).unwrap();
    assert!(s.take_requests().iter().all(|r| matches!(r, Request::Block { .. })));
    assert_eq!(s.doc().unwrap().archive.get("katex.css").unwrap().bytes.as_ptr(), css.as_ptr());
}

#[test]
fn block_tex_takes_html_from_the_caller_or_the_renderer() {
    let mut s = opened();
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let t = json!({ "slide": 2, "block": r["block"] });
    let err = s.execute("block.tex", &json!({ "target": t, "tex": "x^2" })).unwrap_err();
    assert!(err.to_string().contains("no typesetter"), "{err}");
    s.execute("block.tex", &json!({ "target": t, "tex": "x^2", "html": "<span class=\"katex\">x2</span>" })).unwrap();
    let b = block(&s, 2, r["block"].as_u64().unwrap() as usize);
    assert_eq!(b.tex.as_deref(), Some("x^2"));
    assert!(b.html.unwrap().contains("data-tex=\"x^2\""));
    s.renderer = Some(Box::new(Stub));
    s.execute("block.tex", &json!({ "target": t, "tex": "\\frac{1}{n}" })).unwrap();
    let b = block(&s, 2, r["block"].as_u64().unwrap() as usize);
    assert!(b.html.unwrap().contains("<span class=\"katex-display\">\\frac{1}{n}</span>"));
}

#[test]
fn a_bad_source_changes_nothing_and_reports_its_position() {
    let mut s = opened();
    s.renderer = Some(Box::new(Stub));
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let t = json!({ "slide": 2, "block": r["block"] });
    s.execute("block.tex", &json!({ "target": t, "tex": "a=b" })).unwrap();
    let before = block(&s, 2, r["block"].as_u64().unwrap() as usize);
    let err = s.execute("block.tex", &json!({ "target": t, "tex": "m(z)=\\fra" })).unwrap_err();
    assert!(err.to_string().contains("Undefined control sequence: \\fra, at 5"), "{err}");
    assert_eq!(block(&s, 2, r["block"].as_u64().unwrap() as usize), before);
}

#[test]
fn convert_translates_slide_7_without_changing_the_block() {
    let mut s = opened();
    let a = s.execute("equation.convert", &json!({ "target": { "slide": 6, "block": 2 } })).unwrap();
    assert_eq!(a["tex"], "m(z) =\\frac{1}{n}\\operatorname{tr}(A - zI)^{-1}");
    let b = s.execute("equation.convert", &json!({ "target": { "slide": 6, "block": 3 } })).unwrap();
    assert!(b["tex"].as_str().unwrap().contains("\\lim_{\\varepsilon\\to0^{+}}"), "{b}");
    assert!(block(&s, 6, 2).html.unwrap().starts_with("<div class=\"eq\">"));
    assert!(s.execute("equation.convert", &json!({ "target": { "slide": 6, "block": 0 } })).is_err());
    s.renderer = Some(Box::new(Stub));
    s.execute("block.tex", &json!({ "target": { "slide": 6, "block": 2 }, "tex": a["tex"] })).unwrap();
    let blk = block(&s, 6, 2);
    assert_eq!(blk.kind(), lythos_model::Kind::Tex);
    assert!(member_text(&s, "katex.css").is_some());
}

#[test]
fn the_stylesheet_leaves_with_the_last_equation_when_saved() {
    let mut s = opened();
    let dir = tempfile::tempdir().unwrap();
    s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let out = dir.path().join("a.lys");
    s.execute("file.save_as", &json!({ "path": out })).unwrap();
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({ "path": out })).unwrap();
    assert!(member_text(&s2, "katex.css").is_some());
    let eq = s2.doc().unwrap().text.as_ref().unwrap().slides[2].blocks.iter().position(|b| b.tex.is_some()).unwrap();
    s2.execute("block.delete", &json!({ "targets": [{ "slide": 2, "block": eq }] })).unwrap();
    s2.execute("file.save", &json!({})).unwrap();
    assert!(member_text(&s2, "katex.css").is_none());
    assert!(!member_text(&s2, "index.html").unwrap().contains("katex.css"));
    let reopened = {
        let mut s3 = Session::new();
        s3.execute("file.open", &json!({ "path": out })).unwrap();
        s3
    };
    assert!(member_text(&reopened, "katex.css").is_none());
}

#[test]
fn macros_rerender_every_equation_in_one_undo_step() {
    let mut s = opened();
    s.renderer = Some(Box::new(Stub));
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let t = json!({ "slide": 2, "block": r["block"] });
    s.execute("block.tex", &json!({ "target": t, "tex": "\\tr A" })).unwrap();
    let n = s.execute("inspect.equations", &json!({})).unwrap();
    assert_eq!(n["equations"].as_array().unwrap().len(), 1);
    let steps = s.execute("edit.history", &json!({})).unwrap()["undo"].as_array().map(Vec::len).unwrap_or(0);
    s.execute("deck.macros", &json!({ "macros": { "\\tr": "\\operatorname{tr}" } })).unwrap();
    assert_eq!(s.doc().unwrap().stage.as_ref().unwrap().macros.as_ref().unwrap()["\\tr"], "\\operatorname{tr}");
    let steps2 = s.execute("edit.history", &json!({})).unwrap()["undo"].as_array().map(Vec::len).unwrap_or(0);
    assert_eq!(steps2, steps + 1);
    assert!(s.execute("deck.macros", &json!({ "macros": { "tr": "x" } })).is_err());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().stage.as_ref().is_none_or(|st| st.macros.is_none()));
}

#[test]
fn a_burst_of_keystrokes_is_one_undo_step_and_a_bad_source_keeps_the_last_render() {
    let mut s = opened();
    s.renderer = Some(Box::new(Stub));
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let t = json!({ "slide": 2, "block": r["block"] });
    let i = r["block"].as_u64().unwrap() as usize;
    let steps = |s: &mut Session| s.execute("edit.history", &json!({})).unwrap()["undo"].as_array().unwrap().len();
    s.execute("block.tex", &json!({ "target": t, "tex": "a" })).unwrap();
    let base = steps(&mut s);
    for src in ["a=", "a=b", "a=b+c"] {
        s.execute("block.tex", &json!({ "target": t, "tex": src, "coalesce": true })).unwrap();
    }
    assert_eq!(steps(&mut s), base, "folded into the step before");
    s.execute("block.tex", &json!({ "target": t, "tex": "a=b+\\fra", "keep_html": true, "coalesce": true })).unwrap();
    let b = block(&s, 2, i);
    assert_eq!(b.tex.as_deref(), Some("a=b+\\fra"));
    assert!(b.html.as_deref().unwrap().contains("data-tex=\"a=b+c\""), "the last good render stays");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(block(&s, 2, i).tex.as_deref(), Some(""));
}

#[test]
fn an_enormous_source_is_refused_instead_of_stalling_the_typesetter() {
    let mut s = opened();
    s.renderer = Some(Box::new(Stub));
    let r = s.execute("insert.equation", &json!({ "slide": 2 })).unwrap();
    let t = json!({ "slide": 2, "block": r["block"] });
    let e = s.execute("block.tex", &json!({ "target": t, "tex": "x+".repeat(30_000) })).unwrap_err();
    assert!(e.to_string().contains("too long"), "{e}");
    s.execute("block.tex", &json!({ "target": t, "tex": "x^2" })).unwrap();
}

#[test]
fn maths_typed_into_words_brings_the_stylesheet_too() {
    let mut s = opened();
    let t = s.doc().unwrap().text.clone().unwrap();
    let (slide, i) =
        t.slides.iter().enumerate().find_map(|(n, sl)| sl.blocks.iter().position(|b| b.kind() == lythos_model::Kind::Title).map(|i| (n, i))).unwrap();
    assert!(member_text(&s, "katex.css").is_none());
    let html = lythos_model::inline_html("\\sqrt{n}", "<span class=\"katex\">n</span>");
    s.execute("block.text", &json!({ "target": { "slide": slide, "block": i }, "html": html })).unwrap();
    assert!(member_text(&s, "katex.css").is_some());
    assert!(member_text(&s, "index.html").unwrap().contains("href=\"katex.css\""));
    assert!(s.take_requests().iter().any(|r| matches!(r, Request::Reload)), "the page loads it");
}

// Prints every hand-written formula of the reference deck beside its LaTeX (run with
// `--ignored --nocapture`).

#[test]
#[ignore = "diagnostic listing of legacy equations in the reference deck"]
fn list_conversions() {
    let s = opened();
    let t = s.doc().unwrap().text.clone().unwrap();
    for (si, sl) in t.slides.iter().enumerate() {
        for (bi, b) in sl.blocks.iter().enumerate() {
            let mut fields: Vec<&str> = vec![];
            if let Some(h) = b.title.as_deref() {
                fields.push(h);
            }
            if let Some(h) = b.text.as_deref() {
                fields.push(h);
            }
            if b.kind() == Kind::Html
                && let Some(h) = b.html.as_deref()
            {
                if is_legacy_equation(h) {
                    println!("[{si}.{bi}] DISPLAY  {}", legacy_to_tex(h));
                    continue;
                }
                fields.push(h);
            }
            for h in fields {
                for e in legacy_inlines(h) {
                    println!("[{si}.{bi}] {}  {}   <= {}", if e.display { "NESTED " } else { "inline " }, e.tex, &h[e.range]);
                }
            }
        }
    }
}

#[test]
fn equation_typing_never_merges_across_blocks_saves_or_history_navigation() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let mut insert = || s.execute("insert.equation", &json!({"slide":0})).unwrap();
    let (first, second) = (insert(), insert());
    let edit = |s: &mut Session, target: &serde_json::Value, tex: &str| {
        s.execute("block.tex", &json!({"target":target, "tex":tex, "html":tex, "coalesce":true})).unwrap();
    };
    let src = |s: &Session, t: &serde_json::Value| block(s, 0, t["block"].as_u64().unwrap() as usize).tex.unwrap();
    edit(&mut s, &first, "a");
    edit(&mut s, &second, "b");
    edit(&mut s, &second, "bc");
    s.undo().unwrap();
    assert_eq!(src(&s, &first), "a");
    assert_eq!(src(&s, &second), "");
    s.redo().unwrap();
    edit(&mut s, &second, "bcd");
    s.undo().unwrap();
    assert_eq!(src(&s, &second), "bc");
    edit(&mut s, &second, "saved");
    let dir = tempfile::tempdir().unwrap();
    s.execute("file.save_as", &json!({"path":dir.path().join("math.lys")})).unwrap();
    edit(&mut s, &second, "new");
    s.undo().unwrap();
    assert_eq!(src(&s, &second), "saved");
}
