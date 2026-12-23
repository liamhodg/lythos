//! Styling beyond a whole block: one word or one element inside a block (`block.part`), and rules
//! for the whole deck (`design.style`). With [`super::block`]'s `block.style` these cover what a
//! deck's own markup does, so nothing has to be written into the page or a slide by hand.

use std::ops::Range;

use serde_json::{Map, Value, json};

use super::block::{STYLE_KEYS, edit_block, resolve, style_value};
use super::{CommandSpec, bad, cmd, has_doc};
use crate::guard;
use crate::{EngineError, Request, Result, Session, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "block.part",
            "Style Part of a Block",
            ["Home"],
            None,
            "{target, text?: words in the block, nth?: 0, element?: index from read_slide, set?: {color, fontSize, …}, unset?: [name]}",
            has_doc,
            part
        ),
        cmd!(
            "design.style",
            "Deck Style",
            ["Design"],
            None,
            "{selector: CSS selector such as .h or .mega, set?: {fontSize, color, fontFamily, …}, unset?: [name]}",
            has_doc,
            deck_style
        ),
        cmd!(query "design.styles", "Deck Styles", ["Design"], None, "{} → [{selector, style}]", has_doc, deck_styles),
    ]
}

/// `fontSize` as `font-size`; custom properties stay as they are.
fn css_name(key: &str) -> String {
    if key.starts_with("--") {
        return key.to_owned();
    }
    let mut out = String::new();
    for c in key.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

type Declarations = Vec<(String, String)>;

fn declarations(css: &str) -> Declarations {
    css.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect()
}

fn written(d: &Declarations) -> String {
    d.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";")
}

/// The `set` and `unset` of a command, checked, under their CSS names.
struct Change {
    set: Declarations,
    unset: Vec<String>,
}

impl Change {
    fn read(p: &Value, cmd: &str, dims: super::block::Dims) -> Result<Change> {
        let set: Map<String, Value> = p.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
        let unset: Vec<&str> = p.get("unset").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if set.is_empty() && unset.is_empty() {
            return Err(bad(cmd, "give `set` or `unset`"));
        }
        let known = |k: &str| {
            STYLE_KEYS.contains(&k) || k.strip_prefix("--").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        };
        if let Some(k) = set.keys().map(String::as_str).chain(unset.iter().copied()).find(|k| !known(k)) {
            return Err(bad(cmd, format!("`{k}` is not a style property; the names are {}", STYLE_KEYS.join(", "))));
        }
        let set = set.iter().map(|(k, v)| Ok((css_name(k), style_value(cmd, k, v, dims)?))).collect::<Result<_>>()?;
        Ok(Change { set, unset: unset.into_iter().map(css_name).collect() })
    }

    fn apply(&self, to: &mut Declarations) {
        to.retain(|(k, _)| !self.unset.contains(k));
        for (k, v) in &self.set {
            match to.iter_mut().find(|(name, _)| name == k) {
                Some(d) => d.1.clone_from(v),
                None => to.push((k.clone(), v.clone())),
            }
        }
    }
}

/// `html` with the `style` attribute of the tag at `range` changed.
fn restyle(html: &str, range: Range<usize>, change: &Change) -> String {
    let tag = &html[range.clone()];
    let (at, mut d) = match guard::attribute(tag, "style") {
        Some((at, value)) => (Some(at), declarations(&value.replace("&quot;", "'"))),
        None => (None, Vec::new()),
    };
    change.apply(&mut d);
    let new = if d.is_empty() { String::new() } else { format!("style=\"{}\"", written(&d).replace('"', "'")) };
    let mut tag = tag.to_owned();
    match at {
        Some(at) => tag.replace_range(at, &new),
        None if new.is_empty() => {}
        None => {
            let end = tag.len() - if tag.ends_with("/>") { 2 } else { 1 };
            tag.insert_str(end, &format!(" {new}"));
        }
    }
    let tag = tag.replace(" >", ">");
    format!("{}{tag}{}", &html[..range.start], &html[range.end..])
}

/// The elements of a block's markup that can be styled, in order: each tag outside typeset maths.
fn elements(html: &str) -> Vec<(Range<usize>, String)> {
    let maths: Vec<Range<usize>> = lythos_model::inline_equations(html).into_iter().map(|e| e.range).collect();
    guard::tags(html)
        .into_iter()
        // A formula's own outer element counts; what KaTeX put inside it does not.
        .filter(|(r, name)| name != "br" && !maths.iter().any(|m| r.start > m.start && r.start < m.end))
        .collect()
}

/// What `read_slide` lists for `block.part`: index, tag, class, style and the words just inside.
pub fn parts(html: &str) -> Vec<Value> {
    elements(html)
        .into_iter()
        .enumerate()
        .map(|(i, (r, name))| {
            let tag = &html[r.clone()];
            let words: String = html[r.end..].split('<').next().unwrap_or("").trim().chars().take(40).collect();
            json!({ "element": i, "tag": name, "class": guard::attribute(tag, "class").map(|a| a.1), "style": guard::attribute(tag, "style").map(|a| a.1), "text": words })
        })
        .collect()
}

/// Where the `nth` occurrence of `words` sits in the text of `html` (not in a tag or a formula).
fn find_words(html: &str, words: &str, nth: usize) -> Option<Range<usize>> {
    let mut barred: Vec<Range<usize>> = lythos_model::inline_equations(html).into_iter().map(|e| e.range).collect();
    barred.extend(guard::tags(html).into_iter().map(|t| t.0));
    let mut from = 0;
    while let Some(at) = html[from..].find('<').map(|p| p + from) {
        let end = html[at..].find('>').map_or(html.len(), |p| at + p + 1);
        barred.push(at..end);
        from = end;
    }
    html.match_indices(words).map(|(at, _)| at..at + words.len()).filter(|r| !barred.iter().any(|b| r.start < b.end && b.start < r.end)).nth(nth)
}

/// Style `words`: the span that already holds just them, else a new one round them.
fn style_words(html: &str, words: Range<usize>, change: &Change) -> String {
    let before = &html[..words.start];
    if html[words.end..].starts_with("</span>")
        && let Some((r, name)) = guard::tags(before).pop()
        && name == "span"
        && r.end == before.len()
    {
        return restyle(html, r, change);
    }
    let mut d = Vec::new();
    change.apply(&mut d);
    format!("{before}<span style=\"{}\">{}</span>{}", written(&d).replace('"', "'"), &html[words.clone()], &html[words.end..])
}

fn part(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.part")?;
    let words = p.get("text").and_then(Value::as_str).filter(|w| !w.trim().is_empty()).map(str::to_owned);
    let element = p.get("element").and_then(Value::as_u64).map(|i| i as usize);
    let nth = p.get("nth").and_then(Value::as_u64).unwrap_or(0) as usize;
    if words.is_some() == element.is_some() {
        return Err(bad("block.part", "give `text` (words in the block) or `element` (its index from read_slide)"));
    }
    edit_block(s, "Style part of a block", slide, block, true, |b, dims| {
        let change = Change::read(p, "block.part", dims)?;
        let Some(h) = [&mut b.tag, &mut b.title, &mut b.text, &mut b.html].into_iter().find_map(Option::as_mut) else {
            return Err(bad("block.part", "this block has no words or markup; use block.style"));
        };
        *h = match (&words, element) {
            (Some(w), _) => {
                // Words are stored with these three written as entities.
                let stored = w.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                let at = find_words(h, &stored, nth).or_else(|| find_words(h, w, nth));
                let at = at.ok_or_else(|| bad("block.part", "those words are not in one piece in this block; style an `element` instead"))?;
                style_words(h, at, &change)
            }
            (None, Some(i)) => {
                let (r, _) = elements(h).into_iter().nth(i).ok_or_else(|| bad("block.part", format!("the block has no element {i}")))?;
                restyle(h, r, &change)
            }
            (None, None) => return Ok(()),
        };
        Ok(())
    })
}

// ---------------------------------------------------------------- rules for the whole deck

const OPEN: &str = "<style id=\"lys-deck-styles\">\n";
const CLOSE: &str = "</style>\n";

/// The rules Lythos keeps in a page, and where their element sits.
fn managed(page: &str) -> (Vec<(String, Declarations)>, Option<Range<usize>>) {
    let Some(start) = page.find(OPEN) else { return (Vec::new(), None) };
    let body = start + OPEN.len();
    let Some(end) = page[body..].find(CLOSE).map(|p| p + body) else { return (Vec::new(), None) };
    let rules = page[body..end]
        .lines()
        .filter_map(|l| l.trim().strip_suffix('}')?.split_once('{'))
        .map(|(sel, d)| (sel.to_owned(), declarations(d)))
        .collect();
    (rules, Some(start..end + CLOSE.len()))
}

fn deck_style(s: &mut Session, p: &Value) -> Result<Value> {
    let selector = p.get("selector").and_then(Value::as_str).map(str::trim).unwrap_or("");
    let plain = |c: char| c.is_ascii_alphanumeric() || " .#-_>:,()*+~[]=\"'".contains(c);
    if selector.is_empty() || selector.len() > 200 || !selector.chars().all(plain) {
        return Err(bad("design.style", "`selector` is a CSS selector such as .h, .p or .mega"));
    }
    let dims = super::block::dims(s.doc()?);
    let change = Change::read(p, "design.style", dims)?;
    s.edit("Deck style", |d| {
        let entry = d.archive.get("index.html").ok_or_else(|| EngineError::Other("the deck has no index.html".into()))?;
        let mut page = String::from_utf8_lossy(&entry.bytes).into_owned();
        let (mut rules, at) = managed(&page);
        let i = match rules.iter().position(|r| r.0 == selector) {
            Some(i) => i,
            None => {
                rules.push((selector.to_owned(), Vec::new()));
                rules.len() - 1
            }
        };
        change.apply(&mut rules[i].1);
        rules.retain(|r| !r.1.is_empty());
        let element = if rules.is_empty() {
            String::new()
        } else {
            let lines: String = rules.iter().map(|(sel, d)| format!("{sel}{{{}}}\n", written(d))).collect();
            format!("{OPEN}{lines}{CLOSE}")
        };
        match at {
            Some(at) => page.replace_range(at, &element),
            // After the deck's own stylesheets, so that these win.
            None => {
                let at = page.rfind("</body>").or_else(|| page.rfind("</head>")).unwrap_or(page.len());
                page.insert_str(at, &element);
            }
        }
        d.archive.set("index.html", page.into_bytes(), now_secs())?;
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(Value::Null)
}

fn deck_styles(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?;
    let page = d.archive.get("index.html").map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
    let rules: Vec<Value> = managed(&page).0.into_iter().map(|(selector, d)| json!({ "selector": selector, "style": written(&d) })).collect();
    Ok(Value::Array(rules))
}
