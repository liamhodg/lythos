//! Block and text commands: what a card shows, and how.

use indexmap::IndexMap;
use lythos_model::{Block, DeckText, Kind, normalise_inline, strip_active};
use serde_json::{Map, Value, json};

use super::{CommandSpec, bad, cmd, f64_param, has_doc, str_of};
use crate::{DocState, EngineError, Request, Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("block.text", "Edit Text", ["Home"], None, "{target, html}", has_doc, text),
        cmd!("block.html", "Edit HTML", ["Home"], None, "{target, html}", has_doc, html),
        cmd!("block.kind", "Change Kind", ["Home", "Styles"], None, "{target, kind: tag|title|text|html}", has_doc, kind),
        cmd!("block.style", "Block Style", ["Home"], None, "{target, set?: {fontSize, color, …}, unset?: [name]}", has_doc, style),
        cmd!("block.cls", "Block Class", ["Home"], None, "{target, value: string|null}", has_doc, cls),
        cmd!("block.hidden", "Hide Block", ["Home"], None, "{target, value: bool}", has_doc, hidden),
        cmd!("format.paint", "Copy Style", ["Home", "Clipboard"], None, "{from: {slide, block}, target, look?: {style…}}", has_doc, paint),
        cmd!("format.bold", "Bold", ["Home", "Font"], Some("Cmd+B"), "{target?}", has_doc, |s, p| wrap(s, p, "format.bold", "b")),
        cmd!("format.italic", "Italic", ["Home", "Font"], Some("Cmd+I"), "{target?}", has_doc, |s, p| wrap(s, p, "format.italic", "i")),
        cmd!("format.underline", "Underline", ["Home", "Font"], Some("Cmd+U"), "{target?}", has_doc, |s, p| wrap(s, p, "format.underline", "u")),
        cmd!("format.strike", "Strikethrough", ["Home", "Font"], None, "{target?}", has_doc, |s, p| wrap(s, p, "format.strike", "s")),
        cmd!("format.sup", "Superscript", ["Home", "Font"], None, "{target?}", has_doc, |s, p| wrap(s, p, "format.sup", "sup")),
        cmd!("format.sub", "Subscript", ["Home", "Font"], None, "{target?}", has_doc, |s, p| wrap(s, p, "format.sub", "sub")),
        cmd!("format.maths", "Inline Maths", ["Home", "Font"], Some("Cmd+M"), "{target?}", has_doc, |s, p| wrap(s, p, "format.maths", "span.m")),
        cmd!("format.smallcaps", "Small Caps", ["Home", "Font"], None, "{target?}", has_doc, smallcaps),
        cmd!("format.font", "Font", ["Home", "Font"], None, "{target?, family}", has_doc, font),
        cmd!("format.size", "Font Size", ["Home", "Font"], None, "{target?, px}", has_doc, size),
        cmd!("format.grow", "Grow Font", ["Home", "Font"], Some("Cmd+Shift+."), "{target?, from?: px}", has_doc, |s, p| step(s, p, true)),
        cmd!("format.shrink", "Shrink Font", ["Home", "Font"], Some("Cmd+Shift+,"), "{target?, from?: px}", has_doc, |s, p| step(s, p, false)),
        cmd!("format.colour", "Text Colour", ["Home", "Font"], None, "{target?, value}", has_doc, colour),
        cmd!("format.align", "Align", ["Home", "Paragraph"], None, "{target?, value: left|center|right}", has_doc, align),
        cmd!("format.line_height", "Line Height", ["Home", "Paragraph"], None, "{target?, value}", has_doc, line_height),
        cmd!("format.balance", "Balance Lines", ["Home", "Paragraph"], None, "{target?, value?: bool}", has_doc, balance),
        cmd!("format.clear", "Clear Formatting", ["Home", "Font"], None, "{target?}", has_doc, clear),
    ]
}

/// The stage a deck is laid out on, for converting pixels to the viewport units stored in `style`.
#[derive(Clone, Copy)]
pub(crate) struct Dims {
    pub(crate) w: f64,
    pub(crate) h: f64,
}

pub(crate) fn dims(d: &DocState) -> Dims {
    match d.stage.as_ref().and_then(|s| s.stage.as_ref()) {
        Some(s) if s.w >= 100.0 && s.h >= 100.0 => Dims { w: s.w, h: s.h },
        _ => Dims { w: 1600.0, h: 900.0 },
    }
}

/// Style keys a block may carry.
pub const STYLE_KEYS: [&str; 80] = [
    "fontFamily",
    "fontSize",
    "fontWeight",
    "fontStyle",
    "fontVariant",
    "letterSpacing",
    "lineHeight",
    "color",
    "background",
    "textAlign",
    "textWrap",
    "marginTop",
    "marginBottom",
    "padding",
    "border",
    "borderRadius",
    "boxShadow",
    "opacity",
    "width",
    "maxWidth",
    "height",
    "objectFit",
    "textTransform",
    "textDecoration",
    "textShadow",
    "textIndent",
    "whiteSpace",
    "verticalAlign",
    "listStyle",
    "margin",
    "marginLeft",
    "marginRight",
    "paddingTop",
    "paddingBottom",
    "paddingLeft",
    "paddingRight",
    "minWidth",
    "minHeight",
    "maxHeight",
    "borderTop",
    "borderBottom",
    "borderLeft",
    "borderRight",
    "borderColor",
    "backgroundColor",
    "borderCollapse",
    "outline",
    "fill",
    "stroke",
    "strokeWidth",
    "display",
    "position",
    "top",
    "left",
    "right",
    "bottom",
    "inset",
    "zIndex",
    "overflow",
    "boxSizing",
    "flex",
    "flexDirection",
    "flexWrap",
    "alignItems",
    "alignSelf",
    "justifyContent",
    "gap",
    "rowGap",
    "columnGap",
    "gridTemplateColumns",
    "gridTemplateRows",
    "transform",
    "transformOrigin",
    "transformBox",
    "animation",
    "animationDelay",
    "transition",
    "transitionDelay",
    "pointerEvents",
    "filter",
];

pub(crate) fn trim_num(v: f64) -> String {
    let s = format!("{:.2}", (v * 100.0).round() / 100.0);
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Validate one style value and convert pixel lengths to the unit the file stores: `vw` for
/// horizontal sizes and font sizes, `vh` for vertical offsets, so decks stay resolution independent.
pub(crate) fn style_value(cmd: &str, key: &str, raw: &Value, dims: Dims) -> Result<String> {
    let s = match raw {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return Err(bad(cmd, format!("`{key}` needs a string or a number"))),
    };
    if s.is_empty() || s.contains(['{', '}', ';', '<', '>']) || s.to_ascii_lowercase().contains("url(") {
        return Err(bad(cmd, format!("`{key}` has a value that is not allowed")));
    }
    let length = |unit: &str| s.strip_suffix(unit).and_then(|n| n.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
    match key {
        "fontSize" => {
            let px = if let Some(px) = length("px") {
                px
            } else if let Some(vw) = length("vw") {
                vw / 100.0 * dims.w
            } else if ["em", "%", "cqw"].iter().any(|u| length(u).is_some()) || ["clamp(", "calc(", "min(", "max("].iter().any(|f| s.starts_with(f)) {
                // Sizes that follow the text around them or the page are kept as written.
                return Ok(s);
            } else {
                return Err(bad(cmd, "`fontSize` is a length in px, vw, cqw, em, rem or %, or clamp(…)"));
            };
            if !(6.0..=400.0).contains(&px) {
                return Err(bad(cmd, "font size must be between 6 and 400 px"));
            }
            Ok(format!("{}vw", trim_num(px / dims.w * 100.0)))
        }
        "width" | "maxWidth" | "borderRadius" => match length("px") {
            Some(px) if key != "borderRadius" && px < 40.0 => Err(bad(cmd, "widths start at 40 px")),
            Some(px) => Ok(format!("{}vw", trim_num(px / dims.w * 100.0))),
            None => Ok(s),
        },
        "marginTop" | "marginBottom" | "height" => match length("px") {
            Some(px) => Ok(format!("{}vh", trim_num(px / dims.h * 100.0))),
            None => Ok(s),
        },
        "opacity" => match s.parse::<f64>() {
            Ok(o) if (0.0..=1.0).contains(&o) => Ok(s),
            _ => Err(bad(cmd, "opacity is between 0 and 1")),
        },
        _ => Ok(s),
    }
}

// ---------------------------------------------------------------- targets

pub(crate) fn resolve(d: &DocState, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    let t = p.get("target").unwrap_or(p);
    let slide = t.get("slide").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`target.slide` is required"))?;
    let text = d.text.as_ref().ok_or_else(|| EngineError::Other(d.text_error.clone().unwrap_or_else(|| "this deck has no card text".into())))?;
    let sl = text.slides.get(slide).ok_or_else(|| bad(cmd, format!("no slide {slide}")))?;
    let block = match t.get("block") {
        Some(Value::Number(n)) => n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`target.block` is not a valid index"))?,
        Some(Value::String(id)) => {
            sl.blocks.iter().position(|b| b.id.as_deref() == Some(id)).ok_or_else(|| bad(cmd, format!("slide {slide} has no block with id {id}")))?
        }
        _ => return Err(bad(cmd, "`target.block` is required (an index or an id)")),
    };
    if block >= sl.blocks.len() {
        return Err(bad(cmd, format!("slide {slide} has no block {block}")));
    }
    Ok((slide, block))
}

/// The block a format command acts on: `target`, else the first selected block.
pub(crate) fn resolve_or_selection(s: &Session, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    if p.get("target").is_some() || p.get("slide").is_some() {
        return resolve(s.doc()?, p, cmd);
    }
    let d = s.doc()?;
    match d.selection.targets.first() {
        // The deck may have changed under the selection.
        Some(crate::Target::Block { slide, block }) => resolve(d, &json!({ "slide": slide, "block": block }), cmd),
        _ => Err(bad(cmd, "select a text block, or give `target`")),
    }
}

pub(crate) fn new_id(text: &DeckText, seed: u64) -> String {
    super::unique_id("", seed, |id| text.slides.iter().flat_map(|s| &s.blocks).any(|b| b.id.as_deref() == Some(id)))
}

/// Run one undoable edit of a block. `runtime`: the edit uses a feature the deck's own loader
/// lacks, so the runtime is installed first (the same undo step). A block that has no id gets one.
pub(crate) fn edit_block(
    s: &mut Session,
    label: &str,
    slide: usize,
    block: usize,
    runtime: bool,
    f: impl FnOnce(&mut Block, Dims) -> Result<()>,
) -> Result<Value> {
    let changed = s.edit(label, |d| {
        let installed = if runtime { d.ensure_runtime()? } else { false };
        let dm = dims(d);
        let seed = d.uid ^ (d.revision << 20) ^ ((slide as u64) << 8) ^ block as u64;
        let t = d.text_mut()?;
        let gone = || EngineError::Other("no such block".into());
        let missing = t.slides.get(slide).and_then(|sl| sl.blocks.get(block)).ok_or_else(gone)?.id.is_none();
        let id = missing.then(|| new_id(t, seed));
        let b = &mut t.slides[slide].blocks[block];
        if let Some(id) = id {
            b.id = Some(id);
        }
        f(b, dm)?;
        d.touch_text();
        // Maths typed into words needs the stylesheet as much as an equation block does.
        Ok(super::equation::sync_katex(d)? || installed)
    })?;
    s.push_request(if changed { Request::Reload } else { Request::Block { slide, block } });
    Ok(json!({ "slide": slide, "block": block }))
}

pub(crate) fn block_of(s: &Session, slide: usize, block: usize) -> Result<&Block> {
    s.doc()?.block(slide, block).ok_or_else(|| EngineError::Other("no such block".into()))
}

// ---------------------------------------------------------------- content

fn plain(html: &str) -> String {
    let n = normalise_inline(html);
    let mut out = String::new();
    let mut in_tag = false;
    for c in n.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
}

/// The most HTML one block holds.
pub const MAX_BLOCK_HTML: usize = 256 * 1024;

fn too_big(html: &str, cmd: &str) -> Result<()> {
    if html.len() > MAX_BLOCK_HTML {
        return Err(bad(cmd, format!("the text is {} KiB; one block holds at most 256 KiB", html.len() / 1024)));
    }
    Ok(())
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
pub enum BlockRef {
    Index(crate::BlockIndex),
    Id(String),
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct BlockTarget {
    pub slide: crate::SlideIndex,
    pub block: BlockRef,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct SetBlockText {
    pub target: BlockTarget,
    pub html: String,
}

impl SetBlockText {
    pub fn at(slide: usize, block: usize, html: String) -> Self {
        Self { target: BlockTarget { slide: crate::SlideIndex::new(slide), block: BlockRef::Index(crate::BlockIndex::new(block)) }, html }
    }

    pub fn for_block(id: crate::BlockId, html: String) -> Self {
        let (slide, block) = id.position();
        Self { target: BlockTarget { slide, block: BlockRef::Index(block) }, html }
    }

    pub fn schema() -> Value {
        let index = json!({"type":"integer","minimum":0});
        let block = json!({"oneOf":[index,{"type":"string"}]});
        let target = json!({"type":"object","required":["slide","block"],"properties":{"slide":index,"block":block}});
        json!({"type":"object","required":["html"],"properties":{
            "html":{"type":"string","description":"Inline HTML, at most 262144 UTF-8 bytes"},
            "target":target,"slide":index,"block":block
        },"anyOf":[{"required":["target"]},{"required":["slide","block"]}],
             "examples":[Self::at(0,0,"Title".into()),{"slide":0,"block":"caption","html":"New caption"}]})
    }

    /// Typed callers use the same registry, history, authorization and journal as JSON callers.
    pub fn execute(&self, s: &mut Session, context: crate::EditContext) -> Result<Value> {
        s.require_context(context)?;
        s.dispatch("block.text", self, |s, _| apply_text(s, &self.target, &self.html))
    }
}

fn text(s: &mut Session, p: &Value) -> Result<Value> {
    let target: BlockTarget = serde::Deserialize::deserialize(p.get("target").unwrap_or(p))
        .map_err(|e| bad("block.text", format!("target.slide and target.block must identify a block: {e}")))?;
    apply_text(s, &target, str_of(p, "html", "block.text")?)
}

fn apply_text(s: &mut Session, target: &BlockTarget, html: &str) -> Result<Value> {
    let slide = target.slide.get();
    let block = match &target.block {
        BlockRef::Index(i) => i.get(),
        BlockRef::Id(id) => s
            .doc()?
            .slide(slide)
            .and_then(|sl| sl.blocks.iter().position(|b| b.id.as_ref() == Some(id)))
            .ok_or_else(|| bad("block.text", format!("slide {slide} has no block with id {id}")))?,
    };
    if s.block(slide, block).is_none() {
        return Err(bad("block.text", format!("slide {slide} has no block {block}")));
    }
    too_big(html, "block.text")?;
    let kind = block_of(s, slide, block)?.kind();
    edit_block(s, "Edit text", slide, block, false, |b, _| {
        match kind {
            Kind::Tag => b.tag = Some(plain(html)),
            Kind::Title => b.title = Some(normalise_inline(html)),
            Kind::Text => b.text = Some(normalise_inline(html)),
            _ => return Err(bad("block.text", "only tag, title and text blocks hold text; use block.html for an html block")),
        }
        Ok(())
    })
}

fn html(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.html")?;
    let html = str_of(p, "html", "block.html")?;
    too_big(html, "block.html")?;
    let html = strip_active(html);
    let kind = block_of(s, slide, block)?.kind();
    if !matches!(kind, Kind::Html) {
        return Err(bad("block.html", "only an html block holds markup; use block.text for text blocks"));
    }
    edit_block(s, "Edit HTML", slide, block, false, |b, _| {
        b.html = Some(html);
        Ok(())
    })
}

fn rendered(b: &Block) -> String {
    match b.kind() {
        Kind::Tag => format!("<div class=\"k\">{}</div>", b.tag.clone().unwrap_or_default()),
        Kind::Title => format!("<div class=\"h\">{}</div>", b.title.clone().unwrap_or_default()),
        Kind::Text => format!("<p class=\"p\">{}</p>", b.text.clone().unwrap_or_default()),
        _ => b.html.clone().unwrap_or_default(),
    }
}

fn kind(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.kind")?;
    let want = str_of(p, "kind", "block.kind")?.to_owned();
    if !["tag", "title", "text", "html"].contains(&want.as_str()) {
        return Err(bad("block.kind", "kind is tag, title, text or html"));
    }
    let from = block_of(s, slide, block)?.kind();
    if matches!(from, Kind::Tex | Kind::Img) {
        return Err(bad("block.kind", "equations and pictures keep their kind"));
    }
    edit_block(s, "Change kind", slide, block, false, |b, _| {
        let content = match from {
            Kind::Tag => b.tag.take().unwrap_or_default(),
            Kind::Title => b.title.take().unwrap_or_default(),
            Kind::Text => b.text.take().unwrap_or_default(),
            _ => String::new(),
        };
        match want.as_str() {
            "html" => {
                let mut marked = Block { tag: b.tag.take(), title: b.title.take(), text: b.text.take(), ..Block::default() };
                match from {
                    Kind::Tag => marked.tag = Some(content),
                    Kind::Title => marked.title = Some(content),
                    Kind::Text => marked.text = Some(content),
                    _ => {}
                }
                b.html = Some(if from == Kind::Html { b.html.clone().unwrap_or_default() } else { rendered(&marked) });
            }
            other => {
                // From markup, keep what reads as text; from another text kind, keep the words.
                let words = if from == Kind::Html { normalise_inline(&b.html.take().unwrap_or_default()) } else { content };
                match other {
                    "tag" => b.tag = Some(plain(&words)),
                    "title" => b.title = Some(normalise_inline(&words)),
                    _ => b.text = Some(normalise_inline(&words)),
                }
                b.html = None;
            }
        }
        Ok(())
    })
}

// ---------------------------------------------------------------- style

pub(crate) fn apply_style(b: &mut Block, dm: Dims, cmd: &str, set: &Map<String, Value>, unset: &[String]) -> Result<()> {
    for k in set.keys().chain(unset.iter()) {
        if !STYLE_KEYS.contains(&k.as_str()) {
            return Err(bad(cmd, format!("`{k}` is not a style property a block may carry")));
        }
    }
    let mut next: IndexMap<String, String> = b.style.clone().unwrap_or_default();
    for (k, v) in set {
        next.insert(k.clone(), style_value(cmd, k, v, dm)?);
    }
    for k in unset {
        next.shift_remove(k);
    }
    b.style = if next.is_empty() { None } else { Some(next) };
    Ok(())
}

fn style(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.style")?;
    let patch = super::SetUnset::decode(p, "block.style")?;
    if patch.is_empty() {
        return Err(bad("block.style", "give `set` or `unset`"));
    }
    let (set, unset) = (patch.set, patch.unset);
    edit_block(s, "Block style", slide, block, true, |b, dm| {
        apply_style(b, dm, "block.style", &set, &unset)?;
        // The block's colour, size and face reach every word of it: inline ones would win over them.
        let owned: Vec<&str> = set
            .keys()
            .filter_map(|k| match k.as_str() {
                "color" => Some("color"),
                "fontSize" => Some("font-size"),
                "fontFamily" => Some("font-family"),
                _ => None,
            })
            .collect();
        if !owned.is_empty() {
            for h in [&mut b.tag, &mut b.title, &mut b.text, &mut b.html].into_iter().flatten() {
                *h = crate::guard::drop_inline(h, &owned);
            }
        }
        Ok(())
    })
}

fn cls(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.cls")?;
    let v = match p.get("value") {
        Some(Value::String(c)) if c.split_whitespace().all(|t| t.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')) => {
            Some(c.trim().to_owned()).filter(|c| !c.is_empty())
        }
        Some(Value::Null) => None,
        _ => return Err(bad("block.cls", "`value` is class names, or null")),
    };
    edit_block(s, "Block class", slide, block, true, |b, _| {
        b.cls = v;
        Ok(())
    })
}

fn hidden(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.hidden")?;
    let v = p.get("value").and_then(Value::as_bool).ok_or_else(|| bad("block.hidden", "`value` is true or false"))?;
    edit_block(s, if v { "Hide block" } else { "Show block" }, slide, block, true, |b, _| {
        b.hidden = v.then_some(true);
        Ok(())
    })
}

// ---------------------------------------------------------------- formatting a whole block

/// Is all of `html` inside one `<tag>…</tag>`? (`span.m` matches `<span class="m">`.)
fn wrapped_by(html: &str, tag: &str) -> bool {
    let (name, open) = match tag {
        "span.m" => ("span", "<span class=\"m\">"),
        t => (t, ""),
    };
    let open_tag = if open.is_empty() { format!("<{name}>") } else { open.to_owned() };
    let close_tag = format!("</{name}>");
    if !html.starts_with(&open_tag) || !html.ends_with(&close_tag) {
        return false;
    }
    // The first opening must close only at the very end: track nesting of this element name.
    let mut depth = 0i32;
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with(&format!("<{name}")) && rest[name.len() + 1..].starts_with(['>', ' ']) {
            depth += 1;
            i += name.len() + 1;
        } else if rest.starts_with(&close_tag) {
            depth -= 1;
            i += close_tag.len();
            if depth == 0 && i < html.len() {
                return false;
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    depth == 0
}

/// Whole-block wrappers, outermost first, in the order they are written back.
const WRAP_ORDER: [&str; 7] = ["b", "i", "u", "s", "sup", "sub", "span.m"];

fn open_close(tag: &str) -> (String, String) {
    match tag {
        "span.m" => ("<span class=\"m\">".to_owned(), "</span>".to_owned()),
        t => (format!("<{t}>"), format!("</{t}>")),
    }
}

/// Peel every wrapper that covers the whole of `html`: the tags (in any nesting order) and what
/// is inside them.
fn peel(html: &str) -> (Vec<&'static str>, String) {
    let mut found = Vec::new();
    let mut inner = html.to_owned();
    'again: loop {
        for tag in WRAP_ORDER {
            if wrapped_by(&inner, tag) && !found.contains(&tag) {
                let (o, c) = open_close(tag);
                inner = inner[o.len()..inner.len() - c.len()].to_owned();
                found.push(tag);
                continue 'again;
            }
        }
        return (found, inner);
    }
}

/// Add `tag` around the whole block, or take it off when it is already there, whatever order the
/// other wrappers are nested in. Wrappers are written back in one fixed order, so toggling twice
/// gives the text back as it was.
fn toggle_wrap(html: &str, tag: &str) -> String {
    let (mut found, inner) = peel(html);
    match found.iter().position(|t| *t == tag) {
        Some(i) => {
            found.remove(i);
        }
        None => {
            if let Some(t) = WRAP_ORDER.iter().find(|t| **t == tag) {
                found.push(t);
            }
        }
    }
    found.sort_by_key(|t| WRAP_ORDER.iter().position(|w| w == t));
    let mut out = inner;
    for t in found.iter().rev() {
        let (o, c) = open_close(t);
        out = format!("{o}{out}{c}");
    }
    out
}

/// The block's inline markup, for the kinds that hold it.
fn inline_mut(b: &mut Block) -> Option<&mut String> {
    match b.kind() {
        Kind::Title => b.title.as_mut(),
        Kind::Text => b.text.as_mut(),
        _ => None,
    }
}

fn wrap(s: &mut Session, p: &Value, cmd: &str, tag: &str) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, cmd)?;
    let tag = tag.to_owned();
    let cmd = cmd.to_owned();
    edit_block(s, &format!("Format {}", cmd.trim_start_matches("format.")), slide, block, false, move |b, _| {
        let Some(h) = inline_mut(b) else {
            return Err(bad(&cmd, "this formats title and text blocks; tags are plain text and html blocks keep their markup"));
        };
        *h = normalise_inline(&toggle_wrap(h, &tag));
        Ok(())
    })
}

/// The properties that make text look the way it does; what "Copy style" carries over.
const TEXT_LOOK: [&str; 15] = [
    "fontFamily",
    "fontSize",
    "fontWeight",
    "fontStyle",
    "fontVariant",
    "letterSpacing",
    "lineHeight",
    "color",
    "background",
    "textAlign",
    "textWrap",
    "padding",
    "border",
    "borderRadius",
    "boxShadow",
];

fn wrapped(html: &str, tag: &str) -> bool {
    let h = html.trim();
    h.starts_with(&format!("<{tag}>")) && h.ends_with(&format!("</{tag}>"))
}

/// Give `target` the look of `from`: its style overrides and whole-block marks, then `look`, the
/// values the page computes for `from` that the overrides alone do not carry.
fn paint(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "format.paint")?;
    let from = p.get("from").ok_or_else(|| bad("format.paint", "`from` is {slide, block}"))?;
    let (from_slide, from_block) = resolve(s.doc()?, &json!({ "target": from }), "format.paint")?;
    let source = block_of(s, from_slide, from_block)?.clone();
    let look = p.get("look").and_then(Value::as_object).cloned().unwrap_or_default();
    edit_block(s, "Copy style", slide, block, true, move |b, dm| {
        let mut next: IndexMap<String, String> = b.style.clone().unwrap_or_default();
        next.retain(|k, _| !TEXT_LOOK.contains(&k.as_str()));
        for (k, v) in source.style.iter().flatten().filter(|(k, _)| TEXT_LOOK.contains(&k.as_str())) {
            next.insert(k.clone(), v.clone());
        }
        b.style = if next.is_empty() { None } else { Some(next) };
        if !look.is_empty() {
            apply_style(b, dm, "format.paint", &look, &[])?;
        }
        let mut from_html = source.clone();
        if let Some(src) = inline_mut(&mut from_html).map(|h| h.clone())
            && let Some(h) = inline_mut(b)
        {
            for tag in ["b", "i", "u", "s"] {
                if wrapped(&src, tag) != wrapped(h, tag) {
                    *h = normalise_inline(&toggle_wrap(h, tag));
                }
            }
        }
        Ok(())
    })
}

fn style_cmd(s: &mut Session, p: &Value, cmd: &str, label: &str, set: Map<String, Value>, unset: Vec<String>) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, cmd)?;
    let cmd = cmd.to_owned();
    edit_block(s, label, slide, block, true, move |b, dm| apply_style(b, dm, &cmd, &set, &unset))
}

fn one(key: &str, v: Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(key.to_owned(), v);
    m
}

fn smallcaps(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, "format.smallcaps")?;
    let on = block_of(s, slide, block)?.style.as_ref().and_then(|m| m.get("fontVariant")).is_some_and(|v| v == "small-caps");
    if on {
        style_cmd(s, p, "format.smallcaps", "Small caps", Map::new(), vec!["fontVariant".into()])
    } else {
        style_cmd(s, p, "format.smallcaps", "Small caps", one("fontVariant", json!("small-caps")), vec![])
    }
}

fn font(s: &mut Session, p: &Value) -> Result<Value> {
    let f = str_of(p, "family", "format.font")?.to_owned();
    style_cmd(s, p, "format.font", "Font", one("fontFamily", json!(f)), vec![])
}

fn size(s: &mut Session, p: &Value) -> Result<Value> {
    let px = f64_param(p, "px").ok_or_else(|| bad("format.size", "`px` is required"))?;
    style_cmd(s, p, "format.size", "Font size", one("fontSize", json!(format!("{px}px"))), vec![])
}

/// Sizes Grow and Shrink step through.
const STEPS: [f64; 16] = [14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 60.0, 72.0, 96.0, 120.0];

/// The size now in force, in px: `from`, else the stored `fontSize`, else what the page reported.
fn current_px(s: &Session, p: &Value, slide: usize, block: usize) -> Option<f64> {
    if let Some(v) = f64_param(p, "from") {
        return Some(v);
    }
    let d = s.doc().ok()?;
    let dm = dims(d);
    let stored = block_of(s, slide, block)
        .ok()
        .and_then(|b| b.style.as_ref())
        .and_then(|m| m.get("fontSize"))
        .and_then(|v| v.strip_suffix("vw")?.parse::<f64>().ok());
    if let Some(vw) = stored {
        return Some(vw / 100.0 * dm.w);
    }
    d.live.rects.blocks.iter().find(|b| b.index == block).and_then(|b| b.font_px)
}

fn step(s: &mut Session, p: &Value, grow: bool) -> Result<Value> {
    let cmd = if grow { "format.grow" } else { "format.shrink" };
    let (slide, block) = resolve_or_selection(s, p, cmd)?;
    let now = current_px(s, p, slide, block).ok_or_else(|| bad(cmd, "the block's size is not known yet; give `from`"))?;
    let next = if grow { STEPS.iter().copied().find(|&v| v > now + 0.01) } else { STEPS.iter().rev().copied().find(|&v| v < now - 0.01) };
    let px = next.ok_or_else(|| bad(cmd, if grow { "already the largest step" } else { "already the smallest step" }))?;
    style_cmd(s, p, cmd, "Font size", one("fontSize", json!(format!("{px}px"))), vec![])
}

fn colour(s: &mut Session, p: &Value) -> Result<Value> {
    let v = str_of(p, "value", "format.colour")?.to_owned();
    style_cmd(s, p, "format.colour", "Text colour", one("color", json!(v)), vec![])
}

fn align(s: &mut Session, p: &Value) -> Result<Value> {
    let v = str_of(p, "value", "format.align")?;
    if !["left", "center", "right"].contains(&v) {
        return Err(bad("format.align", "value is left, center or right"));
    }
    let v = v.to_owned();
    style_cmd(s, p, "format.align", "Align", one("textAlign", json!(v)), vec![])
}

fn line_height(s: &mut Session, p: &Value) -> Result<Value> {
    let v =
        f64_param(p, "value").filter(|v| (0.5..=4.0).contains(v)).ok_or_else(|| bad("format.line_height", "`value` is a number from 0.5 to 4"))?;
    style_cmd(s, p, "format.line_height", "Line height", one("lineHeight", json!(trim_num(v))), vec![])
}

fn balance(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, "format.balance")?;
    let on = block_of(s, slide, block)?.style.as_ref().and_then(|m| m.get("textWrap")).is_some_and(|v| v == "balance");
    let want = p.get("value").and_then(Value::as_bool).unwrap_or(!on);
    if want {
        style_cmd(s, p, "format.balance", "Balance lines", one("textWrap", json!("balance")), vec![])
    } else {
        style_cmd(s, p, "format.balance", "Balance lines", Map::new(), vec!["textWrap".into()])
    }
}

fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, "format.clear")?;
    edit_block(s, "Clear formatting", slide, block, false, |b, _| {
        b.style = None;
        if let Some(h) = inline_mut(b) {
            // Unwrap emphasis and plain spans; keep inline maths, live values and links.
            let mut out = h.clone();
            for t in ["b", "i", "em", "strong", "u", "s", "sup", "sub"] {
                out = out.replace(&format!("<{t}>"), "").replace(&format!("</{t}>"), "");
            }
            *h = normalise_inline(&out);
        }
        Ok(())
    })
}
