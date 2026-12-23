//! Design > Add Font.

use lythos_engine::Session;
use serde_json::json;

use super::opened;

fn woff2() -> String {
    let mut b = b"wOF2".to_vec();
    b.extend([0u8; 60]);
    lythos_engine::cmd::base64_encode(&b)
}

fn css(s: &Session) -> String {
    String::from_utf8_lossy(&s.doc().unwrap().archive.get("fonts.css").unwrap().bytes).into_owned()
}

#[test]
fn a_font_is_added_under_fonts_with_one_rule_between_the_markers() {
    let mut s = opened();
    let before = css(&s);
    let r = s.execute("font.add", &json!({ "base64": woff2(), "name": "My Face.woff2" })).unwrap();
    assert_eq!(r["family"], "My Face");
    assert_eq!(r["member"], "fonts/My-Face.woff2");
    assert!(s.doc().unwrap().archive.contains("fonts/My-Face.woff2"));
    let c = css(&s);
    assert!(c.starts_with(&before), "the deck's own rules are untouched");
    assert_eq!(c.matches("/* lythos-fonts */").count(), 1);
    assert!(c.contains("@font-face{font-family:'My Face';src:url('fonts/My-Face.woff2') format('woff2');}"));
    // A second font goes into the same block.
    s.execute("font.add", &json!({ "base64": woff2(), "name": "Other.woff2", "family": "Other" })).unwrap();
    let c = css(&s);
    assert_eq!(c.matches("/* lythos-fonts */").count(), 1);
    assert_eq!(c.matches("@font-face{font-family:'").count() - before.matches("@font-face{font-family:'").count(), 2);
    // The same file name again does not overwrite.
    let r = s.execute("font.add", &json!({ "base64": woff2(), "name": "Other.woff2" })).unwrap();
    assert_eq!(r["member"], "fonts/Other-2.woff2");
    // And it is one undo step each.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().archive.contains("fonts/Other-2.woff2"));
}

#[test]
fn other_file_types_and_files_that_are_not_fonts_are_refused() {
    let mut s = opened();
    assert!(s.execute("font.add", &json!({ "base64": woff2(), "name": "x.png" })).is_err());
    let not_a_font = lythos_engine::cmd::base64_encode(b"hello, I am text");
    let e = s.execute("font.add", &json!({ "base64": not_a_font, "name": "x.woff2" })).unwrap_err().to_string();
    assert!(e.contains("not a valid"), "{e}");
    assert!(!s.doc().unwrap().archive.contains("fonts/x.woff2"));
}
