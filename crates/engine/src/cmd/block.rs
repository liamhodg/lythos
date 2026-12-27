//! Block and text commands: what a card shows, and how.

use indexmap::IndexMap;
use lythos_model::{Block, DeckText, Kind, normalise_inline, strip_active};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{CommandSpec, bad, cmd, f64_param, has_doc, str_of};
use crate::{DocState, EngineError, Request, Result, Session};

macro_rules! format_spec {
    ($id:literal,$label:literal,[$($menu:literal),*],$shortcut:expr,$params:literal) => {
        cmd!($id,$label,[$($menu),*],$shortcut,$params,has_doc,|s,p|Format::decode($id,p)?.apply(s))
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("block.text", "Edit Text", ["Home"], None, "{target, html}", has_doc, text),
        cmd!("block.html", "Edit HTML", ["Home"], None, "{target, html}", has_doc, html),
        cmd!("block.kind", "Change Kind", ["Home", "Styles"], None, "{target, kind: tag|title|text|html}", has_doc, kind),
        cmd!("block.style", "Block Style", ["Home"], None, "{target, set?: {fontSize, color, …}, unset?: [name]}", has_doc, style),
        cmd!("block.cls", "Block Class", ["Home"], None, "{target, value: string|null}", has_doc, cls),
        cmd!("block.hidden", "Hide Block", ["Home"], None, "{target, value: bool}", has_doc, hidden),
        format_spec!("format.paint", "Copy Style", ["Home", "Clipboard"], None, "{from: {slide, block}, target, look?: {style…}}"),
        format_spec!("format.bold", "Bold", ["Home", "Font"], Some("Cmd+B"), "{target?}"),
        format_spec!("format.italic", "Italic", ["Home", "Font"], Some("Cmd+I"), "{target?}"),
        format_spec!("format.underline", "Underline", ["Home", "Font"], Some("Cmd+U"), "{target?}"),
        format_spec!("format.strike", "Strikethrough", ["Home", "Font"], None, "{target?}"),
        format_spec!("format.sup", "Superscript", ["Home", "Font"], None, "{target?}"),
        format_spec!("format.sub", "Subscript", ["Home", "Font"], None, "{target?}"),
        format_spec!("format.maths", "Inline Maths", ["Home", "Font"], Some("Cmd+M"), "{target?}"),
        format_spec!("format.smallcaps", "Small Caps", ["Home", "Font"], None, "{target?}"),
        format_spec!("format.font", "Font", ["Home", "Font"], None, "{target?, family}"),
        format_spec!("format.size", "Font Size", ["Home", "Font"], None, "{target?, px}"),
        format_spec!("format.grow", "Grow Font", ["Home", "Font"], Some("Cmd+Shift+."), "{target?, from?: px}"),
        format_spec!("format.shrink", "Shrink Font", ["Home", "Font"], Some("Cmd+Shift+,"), "{target?, from?: px}"),
        format_spec!("format.colour", "Text Colour", ["Home", "Font"], None, "{target?, value}"),
        format_spec!("format.align", "Align", ["Home", "Paragraph"], None, "{target?, value: left|center|right}"),
        format_spec!("format.line_height", "Line Height", ["Home", "Paragraph"], None, "{target?, value}"),
        format_spec!("format.balance", "Balance Lines", ["Home", "Paragraph"], None, "{target?, value?: bool}"),
        format_spec!("format.clear", "Clear Formatting", ["Home", "Font"], None, "{target?}"),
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

impl BlockTarget {
    pub fn at(slide: usize, block: usize) -> Self {
        Self { slide: crate::SlideIndex::new(slide), block: BlockRef::Index(crate::BlockIndex::new(block)) }
    }

    pub(super) fn decode(p: &Value, cmd: &str) -> Result<Self> {
        serde::Deserialize::deserialize(p.get("target").unwrap_or(p))
            .map_err(|e| bad(cmd, format!("target.slide and target.block must identify a block: {e}")))
    }

    pub(super) fn optional(p: &Value, cmd: &str) -> Result<Option<Self>> {
        (p.get("target").is_some() || p.get("slide").is_some()).then(|| Self::decode(p, cmd)).transpose()
    }

    pub(super) fn resolve(&self, d: &DocState, cmd: &str) -> Result<(usize, usize)> {
        let slide = self.slide.get();
        let text = d.text.as_ref().ok_or_else(|| EngineError::Other(d.text_error.clone().unwrap_or_else(|| "this deck has no card text".into())))?;
        let sl = text.slides.get(slide).ok_or_else(|| bad(cmd, format!("no slide {slide}")))?;
        let block = match &self.block {
            BlockRef::Index(i) => i.get(),
            BlockRef::Id(id) => sl
                .blocks
                .iter()
                .position(|b| b.id.as_ref() == Some(id))
                .ok_or_else(|| bad(cmd, format!("slide {slide} has no block with id {id}")))?,
        };
        if block >= sl.blocks.len() {
            return Err(bad(cmd, format!("slide {slide} has no block {block}")));
        }
        Ok((slide, block))
    }

    pub(super) fn selected(d: &DocState, target: Option<&Self>, cmd: &str) -> Result<(usize, usize)> {
        if let Some(t) = target {
            return t.resolve(d, cmd);
        }
        match d.selection.targets.first() {
            Some(crate::Target::Block { slide, block }) => Self::at(*slide, *block).resolve(d, cmd),
            _ => Err(bad(cmd, "select a text block, or give `target`")),
        }
    }
}

pub(crate) fn resolve(d: &DocState, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    BlockTarget::decode(p, cmd)?.resolve(d, cmd)
}

pub(crate) fn resolve_or_selection(s: &Session, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    BlockTarget::selected(s.doc()?, BlockTarget::optional(p, cmd)?.as_ref(), cmd)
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
        Self { target: BlockTarget::at(slide, block), html }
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
    let target = BlockTarget::decode(p, "block.text")?;
    apply_text(s, &target, str_of(p, "html", "block.text")?)
}

fn apply_text(s: &mut Session, target: &BlockTarget, html: &str) -> Result<Value> {
    let (slide, block) = target.resolve(s.doc()?, "block.text")?;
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
    apply_html(s, &BlockTarget::decode(p, "block.html")?, str_of(p, "html", "block.html")?)
}

pub(super) fn apply_html(s: &mut Session, target: &BlockTarget, html: &str) -> Result<Value> {
    let (slide, block) = target.resolve(s.doc()?, "block.html")?;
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

#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextKind {
    Tag,
    Title,
    Text,
    Html,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockChange {
    pub target: BlockTarget,
    #[serde(flatten)]
    pub change: Change,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Change {
    Kind { kind: TextKind },
    Style(super::SetUnset),
    Class { value: Option<String> },
    Hidden { value: bool },
}

impl BlockChange {
    pub(super) fn id(&self) -> &'static str {
        match self.change {
            Change::Kind { .. } => "block.kind",
            Change::Style(_) => "block.style",
            Change::Class { .. } => "block.cls",
            Change::Hidden { .. } => "block.hidden",
        }
    }
    pub(super) fn apply(&self, s: &mut Session) -> Result<Value> {
        let (slide, block) = self.target.resolve(s.doc()?, self.id())?;
        match &self.change {
            Change::Kind { kind } => set_kind(s, slide, block, *kind),
            Change::Style(patch) => set_style(s, slide, block, patch),
            Change::Class { value } => set_cls(s, slide, block, value.as_deref()),
            Change::Hidden { value } => set_hidden(s, slide, block, *value),
        }
    }
}

fn kind(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.kind")?;
    let want = serde::Deserialize::deserialize(&p["kind"]).map_err(|_| bad("block.kind", "kind is tag, title, text or html"))?;
    set_kind(s, slide, block, want)
}

fn set_kind(s: &mut Session, slide: usize, block: usize, want: TextKind) -> Result<Value> {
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
        match want {
            TextKind::Html => {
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
                    TextKind::Tag => b.tag = Some(plain(&words)),
                    TextKind::Title => b.title = Some(normalise_inline(&words)),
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
    set_style(s, slide, block, &patch)
}

fn set_style(s: &mut Session, slide: usize, block: usize, patch: &super::SetUnset) -> Result<Value> {
    if patch.is_empty() {
        return Err(bad("block.style", "give `set` or `unset`"));
    }
    let (set, unset) = (&patch.set, &patch.unset);
    edit_block(s, "Block style", slide, block, true, |b, dm| {
        apply_style(b, dm, "block.style", set, unset)?;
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
        Some(Value::String(c)) => Some(c.as_str()),
        Some(Value::Null) => None,
        _ => return Err(bad("block.cls", "`value` is class names, or null")),
    };
    set_cls(s, slide, block, v)
}

fn set_cls(s: &mut Session, slide: usize, block: usize, cls: Option<&str>) -> Result<Value> {
    let v = match cls {
        Some(c) if c.split_whitespace().all(|t| t.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')) => {
            Some(c.trim().to_owned()).filter(|c| !c.is_empty())
        }
        None => None,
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
    set_hidden(s, slide, block, v)
}

fn set_hidden(s: &mut Session, slide: usize, block: usize, v: bool) -> Result<Value> {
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

fn wrap(s: &mut Session, slide: usize, block: usize, cmd: &str, tag: &str) -> Result<Value> {
    edit_block(s, &format!("Format {}", cmd.trim_start_matches("format.")), slide, block, false, |b, _| {
        let Some(h) = inline_mut(b) else {
            return Err(bad(cmd, "this formats title and text blocks; tags are plain text and html blocks keep their markup"));
        };
        *h = normalise_inline(&toggle_wrap(h, tag));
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
fn paint(s: &mut Session, slide: usize, block: usize, from: &BlockTarget, look: &Map<String, Value>) -> Result<Value> {
    let (from_slide, from_block) = from.resolve(s.doc()?, "format.paint")?;
    let source = block_of(s, from_slide, from_block)?.clone();
    edit_block(s, "Copy style", slide, block, true, move |b, dm| {
        let mut next: IndexMap<String, String> = b.style.clone().unwrap_or_default();
        next.retain(|k, _| !TEXT_LOOK.contains(&k.as_str()));
        for (k, v) in source.style.iter().flatten().filter(|(k, _)| TEXT_LOOK.contains(&k.as_str())) {
            next.insert(k.clone(), v.clone());
        }
        b.style = if next.is_empty() { None } else { Some(next) };
        if !look.is_empty() {
            apply_style(b, dm, "format.paint", look, &[])?;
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

/// Sizes Grow and Shrink step through.
const STEPS: [f64; 16] = [14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 60.0, 72.0, 96.0, 120.0];

/// The size now in force, in px: `from`, else the stored `fontSize`, else what the page reported.
fn current_px(s: &Session, slide: usize, block: usize) -> Option<f64> {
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

fn clear(s: &mut Session, slide: usize, block: usize) -> Result<Value> {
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

/// Without an explicit target the active selection is resolved at execution.
#[derive(Clone, Debug, Serialize)]
pub struct Format {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<BlockTarget>,
    #[serde(flatten)]
    pub style: Formatting,
}

#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Formatting {
    Bold {},
    Italic {},
    Underline {},
    Strike {},
    Superscript {},
    Subscript {},
    Maths {},
    SmallCaps {},
    Clear {},
    Font {
        family: String,
    },
    Size {
        px: f64,
    },
    Grow {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
    },
    Shrink {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
    },
    Colour {
        value: String,
    },
    Align {
        value: Alignment,
    },
    LineHeight {
        value: f64,
    },
    Balance {
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<bool>,
    },
    Paint {
        from: BlockTarget,
        look: Map<String, Value>,
    },
}

impl Format {
    pub(super) fn id(&self) -> &'static str {
        use Formatting::*;
        match self.style {
            Bold {} => "format.bold",
            Italic {} => "format.italic",
            Underline {} => "format.underline",
            Strike {} => "format.strike",
            Superscript {} => "format.sup",
            Subscript {} => "format.sub",
            Maths {} => "format.maths",
            SmallCaps {} => "format.smallcaps",
            Clear {} => "format.clear",
            Font { .. } => "format.font",
            Size { .. } => "format.size",
            Grow { .. } => "format.grow",
            Shrink { .. } => "format.shrink",
            Colour { .. } => "format.colour",
            Align { .. } => "format.align",
            LineHeight { .. } => "format.line_height",
            Balance { .. } => "format.balance",
            Paint { .. } => "format.paint",
        }
    }

    fn decode(cmd: &str, p: &Value) -> Result<Self> {
        use Formatting::*;
        let target = BlockTarget::optional(p, cmd)?;
        let style = match cmd {
            "format.bold" => Bold {},
            "format.italic" => Italic {},
            "format.underline" => Underline {},
            "format.strike" => Strike {},
            "format.sup" => Superscript {},
            "format.sub" => Subscript {},
            "format.maths" => Maths {},
            "format.smallcaps" => SmallCaps {},
            "format.clear" => Clear {},
            "format.font" => Font { family: str_of(p, "family", cmd)?.to_owned() },
            "format.size" => Size { px: f64_param(p, "px").ok_or_else(|| bad(cmd, "`px` is required"))? },
            "format.grow" => Grow { from: f64_param(p, "from") },
            "format.shrink" => Shrink { from: f64_param(p, "from") },
            "format.colour" => Colour { value: str_of(p, "value", cmd)?.to_owned() },
            "format.align" => Align { value: serde::Deserialize::deserialize(&p["value"]).map_err(|_| bad(cmd, "value is left, center or right"))? },
            "format.line_height" => LineHeight { value: f64_param(p, "value").ok_or_else(|| bad(cmd, "`value` is a number from 0.5 to 4"))? },
            "format.balance" => Balance { value: super::bool_param(p, "value") },
            "format.paint" => Paint {
                from: serde::Deserialize::deserialize(&p["from"]).map_err(|_| bad(cmd, "`from` is {slide, block}"))?,
                look: p.get("look").and_then(Value::as_object).cloned().unwrap_or_default(),
            },
            _ => return Err(EngineError::UnknownCommand(cmd.into())),
        };
        Ok(Self { target, style })
    }

    pub(super) fn apply(&self, s: &mut Session) -> Result<Value> {
        use Formatting::*;
        let cmd = self.id();
        if matches!(self.style, Paint { .. }) && self.target.is_none() {
            return Err(bad(cmd, "give a target block"));
        }
        let (slide, block) = BlockTarget::selected(s.doc()?, self.target.as_ref(), cmd)?;
        let has = |key: &str, value: &str| {
            block_of(s, slide, block).ok().and_then(|b| b.style.as_ref()).and_then(|m| m.get(key)).is_some_and(|v| v == value)
        };
        let (label, key, val) = match &self.style {
            Bold {} => return wrap(s, slide, block, cmd, "b"),
            Italic {} => return wrap(s, slide, block, cmd, "i"),
            Underline {} => return wrap(s, slide, block, cmd, "u"),
            Strike {} => return wrap(s, slide, block, cmd, "s"),
            Superscript {} => return wrap(s, slide, block, cmd, "sup"),
            Subscript {} => return wrap(s, slide, block, cmd, "sub"),
            Maths {} => return wrap(s, slide, block, cmd, "span.m"),
            Clear {} => return clear(s, slide, block),
            Paint { from, look } => return paint(s, slide, block, from, look),
            SmallCaps {} => ("Small caps", "fontVariant", (!has("fontVariant", "small-caps")).then(|| json!("small-caps"))),
            Balance { value } => ("Balance lines", "textWrap", value.unwrap_or_else(|| !has("textWrap", "balance")).then(|| json!("balance"))),
            Font { family } => ("Font", "fontFamily", Some(json!(family))),
            Colour { value } => ("Text colour", "color", Some(json!(value))),
            Align { value } => ("Align", "textAlign", Some(json!(value))),
            Size { px } => {
                if !px.is_finite() {
                    return Err(bad(cmd, "font size must be finite"));
                }
                ("Font size", "fontSize", Some(json!(format!("{px}px"))))
            }
            Grow { from } | Shrink { from } => {
                let grow = matches!(self.style, Grow { .. });
                let now = from
                    .or_else(|| current_px(s, slide, block))
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| bad(cmd, "the block's size is not known yet; give `from`"))?;
                let next = if grow { STEPS.iter().copied().find(|&v| v > now + 0.01) } else { STEPS.iter().rev().copied().find(|&v| v < now - 0.01) };
                let px = next.ok_or_else(|| bad(cmd, if grow { "already the largest step" } else { "already the smallest step" }))?;
                ("Font size", "fontSize", Some(json!(format!("{px}px"))))
            }
            LineHeight { value } => {
                if !(0.5..=4.0).contains(value) {
                    return Err(bad(cmd, "`value` is a number from 0.5 to 4"));
                }
                ("Line height", "lineHeight", Some(json!(trim_num(*value))))
            }
        };
        let mut set = Map::new();
        let mut unset = Vec::new();
        if let Some(v) = val {
            set.insert(key.to_owned(), v);
        } else {
            unset.push(key.to_owned());
        }
        edit_block(s, label, slide, block, true, |b, dm| apply_style(b, dm, cmd, &set, &unset))
    }
}
