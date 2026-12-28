use std::ops::Range;

use serde_json::{Value, json};

use super::block::{BlockTarget, STYLE_KEYS, edit_block, style_value};
use super::typed::TypedCommand;
use super::{CommandSpec, SetUnset, bad, cmd, schema, typed};
use crate::guard::tags;
use crate::{EngineError, Request, Result, Session, now_secs};
use lythos_model::html::{Tag, attribute, markup};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        typed::<BlockPartStyle>("Style Part of a Block", &["Home"]),
        typed::<DeckStyle>("Deck Style", &["Design"]),
        cmd("design.styles", "Deck Styles", &["Design"], schema::empty, deck_styles).noundo(),
    ]
}

#[derive(Clone, Debug)]
pub enum PartSelector {
    Text { text: String, nth: usize },
    Element { element: usize },
}

#[derive(Clone, Debug)]
pub struct BlockPartStyle {
    pub target: BlockTarget,
    pub selector: PartSelector,
    pub patch: SetUnset,
}

impl TypedCommand for BlockPartStyle {
    const ID: &'static str = "block.part";

    fn decode(p: &Value) -> Result<Self> {
        let target = BlockTarget::decode(p, Self::ID)?;
        let words =
            super::optional::<&str>(p, "text", Self::ID)?.filter(|w| !w.trim().is_empty()).map(str::to_owned);
        let element = super::optional(p, "element", Self::ID)?;
        let nth = super::optional(p, "nth", Self::ID)?.unwrap_or(0);
        let selector = match (words, element) {
            (Some(text), None) => PartSelector::Text { text, nth },
            (None, Some(element)) => PartSelector::Element { element },
            _ => {
                return Err(bad(
                    Self::ID,
                    "give `text` (words in the block) or `element` (its index from read_slide)",
                ));
            }
        };
        let patch = SetUnset::decode(p, Self::ID)?;
        if patch.is_empty() {
            return Err(bad(Self::ID, "give `set` or `unset`"));
        }
        Ok(Self { target, selector, patch })
    }

    fn schema() -> Value {
        let mut s = schema::targeted(
            true,
            json!({
                "text": { "type": "string", "minLength": 1, "pattern": "\\S" },
                "nth": schema::index(),
                "element": schema::index()
            }),
            &[],
            json!({}),
        );
        schema::add_style_patch(&mut s);
        s["examples"] = json!([
            { "target": { "slide": 0, "block": 0 }, "text": "key term", "set": { "color": "red" } },
            { "target": { "slide": 0, "block": 0 }, "element": 0, "set": { "color": "red" } }
        ]);
        schema::with_all_of(
            s,
            json!([{ "oneOf": [{ "required": ["text"] }, { "required": ["element"] }] }, schema::non_empty_patch()]),
        )
    }

    fn run(self, session: &mut Session) -> Result<Value> {
        let (slide, block) = self.target.resolve(session.doc()?, Self::ID)?;
        edit_block(session, "Style part of a block", slide, block, true, |target_block, dims| {
            let change = Change::from_patch(&self.patch, Self::ID, dims)?;
            let Some(markup) =
                [&mut target_block.tag, &mut target_block.title, &mut target_block.text, &mut target_block.html]
                    .into_iter()
                    .find_map(Option::as_mut)
            else {
                return Err(bad(Self::ID, "this block has no words or markup; use block.style"));
            };
            *markup = match &self.selector {
                PartSelector::Text { text, nth } => {
                    // Words are stored with these three written as entities.
                    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                    let range = find_words(markup, &escaped, *nth)
                        .or_else(|| find_words(markup, text, *nth))
                        .ok_or_else(|| {
                            bad(
                                Self::ID,
                                "those words are not in one piece in this block; style an `element` instead",
                            )
                        })?;
                    style_words(markup, range, &change)
                }
                PartSelector::Element { element } => {
                    let (range, _) = elements(markup)
                        .nth(*element)
                        .ok_or_else(|| bad(Self::ID, format!("the block has no element {element}")))?;
                    restyle(markup, range, &change)
                }
            };
            Ok(())
        })
    }
}

#[derive(Clone, Debug)]
pub struct DeckStyle {
    pub selector: String,
    pub patch: SetUnset,
}

impl DeckStyle {
    pub fn new(selector: &str, patch: SetUnset) -> Result<Self> {
        let selector = selector.trim();
        let plain = |c: char| c.is_ascii_alphanumeric() || " .#-_>:,()*+~[]=\"'".contains(c);
        if selector.is_empty() || selector.len() > 200 || !selector.chars().all(plain) {
            return Err(bad("design.style", "`selector` is a CSS selector such as .h, .p or .mega"));
        }
        if patch.is_empty() {
            return Err(bad("design.style", "give `set` or `unset`"));
        }
        Ok(Self { selector: selector.to_owned(), patch })
    }
}

impl TypedCommand for DeckStyle {
    const ID: &'static str = "design.style";

    fn decode(p: &Value) -> Result<Self> {
        let selector = p.get("selector").and_then(Value::as_str).unwrap_or("");
        Self::new(selector, SetUnset::decode(p, Self::ID)?)
    }

    fn schema() -> Value {
        let mut s = schema::obj(
            json!({ "selector": { "type": "string", "minLength": 1, "maxLength": 200 } }),
            &["selector"],
            json!([{ "selector": ".h", "set": { "color": "#111" } }]),
        );
        schema::add_style_patch(&mut s);
        schema::with_all_of(s, json!([schema::non_empty_patch()]))
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let dims = s.doc()?.stage_dimensions();
        let change = Change::from_patch(&self.patch, Self::ID, dims)?;
        let selector = &self.selector;
        s.edit("Deck style", |d| {
            let entry = d
                .archive
                .get("index.html")
                .ok_or_else(|| EngineError::Other("the deck has no index.html".into()))?;
            let mut page = String::from_utf8_lossy(&entry.bytes).into_owned();
            let (mut rules, at) = managed(&page);
            let i = match rules.iter().position(|r| r.0 == *selector) {
                Some(i) => i,
                None => {
                    rules.push((selector.clone(), Vec::new()));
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
}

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
    css.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn written(d: &Declarations) -> String {
    d.iter().map(|(k, v)| format!("{k}:{v}")).collect::<Vec<_>>().join(";")
}

struct Change {
    set: Declarations,
    unset: Vec<String>,
}

impl Change {
    fn from_patch(patch: &SetUnset, cmd: &str, dims: crate::StageDimensions) -> Result<Change> {
        if patch.is_empty() {
            return Err(bad(cmd, "give `set` or `unset`"));
        }
        let known = |k: &str| {
            STYLE_KEYS.contains(&k)
                || k.strip_prefix("--")
                    .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        };
        if let Some(k) = patch.set.keys().chain(patch.unset.iter()).map(String::as_str).find(|k| !known(k)) {
            return Err(bad(
                cmd,
                format!("`{k}` is not a style property; the names are {}", STYLE_KEYS.join(", ")),
            ));
        }
        let set = patch
            .set
            .iter()
            .map(|(k, v)| Ok((css_name(k), style_value(cmd, k, v, dims)?)))
            .collect::<Result<_>>()?;
        Ok(Change { set, unset: patch.unset.iter().map(|k| css_name(k)).collect() })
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

fn restyle(html: &str, range: Range<usize>, change: &Change) -> String {
    let tag = &html[range.clone()];
    let (at, mut d) = match attribute(tag, "style") {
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
            let end = tag.strip_suffix("/>").or_else(|| tag.strip_suffix('>')).unwrap_or(&tag).len();
            tag.insert_str(end, &format!(" {new}"));
        }
    }
    if tag.ends_with(" >") {
        tag.remove(tag.len() - 2);
    }
    format!("{}{tag}{}", &html[..range.start], &html[range.end..])
}

fn elements(html: &str) -> impl Iterator<Item = (Range<usize>, Tag)> {
    let maths: Vec<Range<usize>> = lythos_model::inline_equations(html).into_iter().map(|e| e.range).collect();
    tags(html)
        // A formula's own outer element counts; what KaTeX put inside it does not.
        .filter(move |(r, tag)| tag.name != "br" && !maths.iter().any(|m| r.start > m.start && r.start < m.end))
}

/// What `read_slide` lists for `block.part`: index, tag, class, style and the words just inside.
pub fn parts(html: &str) -> Vec<Value> {
    elements(html)
        .enumerate()
        .map(|(i, (r, tag))| {
            let words: String = html[r.end..].split('<').next().unwrap_or("").trim().chars().take(40).collect();
            json!({ "element": i, "tag": tag.name, "class": tag.attr("class"), "style": tag.attr("style"), "text": words })
        })
        .collect()
}

fn find_words(html: &str, words: &str, nth: usize) -> Option<Range<usize>> {
    let mut barred: Vec<Range<usize>> =
        lythos_model::inline_equations(html).into_iter().map(|e| e.range).collect();
    barred.extend(markup(html).map(|(range, _)| range));
    html.match_indices(words)
        .map(|(at, _)| at..at + words.len())
        .filter(|r| !barred.iter().any(|b| r.start < b.end && b.start < r.end))
        .nth(nth)
}

fn style_words(html: &str, words: Range<usize>, change: &Change) -> String {
    let before = &html[..words.start];
    if html[words.end..].starts_with("</span>")
        && let Some((r, tag)) = tags(before).last()
        && tag.name == "span"
        && r.end == before.len()
    {
        return restyle(html, r, change);
    }
    let mut d = Vec::new();
    change.apply(&mut d);
    format!(
        "{before}<span style=\"{}\">{}</span>{}",
        written(&d).replace('"', "'"),
        &html[words.clone()],
        &html[words.end..]
    )
}

const OPEN: &str = "<style id=\"lys-deck-styles\">\n";
const CLOSE: &str = "</style>\n";

fn managed(page: &str) -> (Vec<(String, Declarations)>, Option<Range<usize>>) {
    let Some(start) = page.find(OPEN) else {
        return (Vec::new(), None);
    };
    let body = start + OPEN.len();
    let Some(end) = page[body..].find(CLOSE).map(|p| p + body) else {
        return (Vec::new(), None);
    };
    let rules = page[body..end]
        .lines()
        .filter_map(|l| l.trim().strip_suffix('}')?.split_once('{'))
        .map(|(sel, d)| (sel.to_owned(), declarations(d)))
        .collect();
    (rules, Some(start..end + CLOSE.len()))
}

fn deck_styles(s: &mut Session, _: &Value) -> Result<Value> {
    let d = s.doc()?;
    let page =
        d.archive.get("index.html").map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
    let rules: Vec<Value> = managed(&page)
        .0
        .into_iter()
        .map(|(selector, d)| json!({ "selector": selector, "style": written(&d) }))
        .collect();
    Ok(Value::Array(rules))
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_visible_words_can_be_styled() {
        let html = "<title>red</title><style>p{color:red}</style><script>'red'</script>red";
        assert_eq!(super::find_words(html, "red", 0), Some(html.len() - 3..html.len()));
    }
}
