use lythos_model::{Block, DeckText, Kind, normalise_inline, strip_active};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::{CommandSpec, bad, cmd, optional, required, schema, str_of};
use crate::{DocState, EngineError, Request, Result, Session, StageDimensions};

macro_rules! format_spec {
    ($id:literal, $label:literal, $menu:expr) => {
        cmd($id, $label, &$menu, || format_schema($id), |s, p| format_block($id, s, p))
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        super::typed::<SetBlockText>("Edit Text", &["Home"]),
        cmd("block.html", "Edit HTML", &["Home"], html_schema, html),
        cmd("block.kind", "Change Kind", &["Home", "Styles"], kind_schema, kind),
        cmd("block.style", "Block Style", &["Home"], style_schema, style),
        cmd("block.cls", "Block Class", &["Home"], cls_schema, cls),
        cmd("block.hidden", "Hide Block", &["Home"], hidden_schema, hidden),
        format_spec!("format.paint", "Copy Style", ["Home", "Clipboard"]),
        format_spec!("format.bold", "Bold", ["Home", "Font"]).shortcut("Cmd+B"),
        format_spec!("format.italic", "Italic", ["Home", "Font"]).shortcut("Cmd+I"),
        format_spec!("format.underline", "Underline", ["Home", "Font"]).shortcut("Cmd+U"),
        format_spec!("format.strike", "Strikethrough", ["Home", "Font"]).shortcut("Cmd+Shift+X"),
        format_spec!("format.sup", "Superscript", ["Home", "Font"]),
        format_spec!("format.sub", "Subscript", ["Home", "Font"]),
        format_spec!("format.maths", "Inline Maths", ["Home", "Font"]).shortcut("Cmd+M"),
        format_spec!("format.smallcaps", "Small Caps", ["Home", "Font"]),
        format_spec!("format.font", "Font", ["Home", "Font"]),
        format_spec!("format.size", "Font Size", ["Home", "Font"]),
        format_spec!("format.grow", "Grow Font", ["Home", "Font"]).shortcut("Cmd+Shift+."),
        format_spec!("format.shrink", "Shrink Font", ["Home", "Font"]).shortcut("Cmd+Shift+,"),
        format_spec!("format.colour", "Text Colour", ["Home", "Font"]),
        format_spec!("format.align", "Align", ["Home", "Paragraph"]),
        format_spec!("format.line_height", "Line Height", ["Home", "Paragraph"]),
        format_spec!("format.balance", "Balance Lines", ["Home", "Paragraph"]),
        format_spec!("format.clear", "Clear Formatting", ["Home", "Font"]),
    ]
}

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
pub(crate) fn style_value(cmd: &str, key: &str, raw: &Value, dims: StageDimensions) -> Result<String> {
    let s = match raw {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => return Err(bad(cmd, format!("`{key}` needs a string or a number"))),
    };
    if s.is_empty() || s.contains(['{', '}', ';', '<', '>']) || s.to_ascii_lowercase().contains("url(") {
        return Err(bad(cmd, format!("`{key}` has a value that is not allowed")));
    }
    let length =
        |unit: &str| s.strip_suffix(unit).and_then(|n| n.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
    match key {
        "fontSize" => {
            let px = if let Some(px) = length("px") {
                px
            } else if let Some(vw) = length("vw") {
                vw / 100.0 * dims.w
            } else if ["em", "%", "cqw"].iter().any(|u| length(u).is_some())
                || ["clamp(", "calc(", "min(", "max("].iter().any(|f| s.starts_with(f))
            {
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

impl BlockTarget {
    pub fn at(slide: usize, block: usize) -> Self {
        Self { slide, block: BlockRef::Index(block) }
    }

    pub(super) fn decode(p: &Value, cmd: &str) -> Result<Self> {
        if p.get("target").is_some() {
            optional::<usize>(p, "slide", cmd)?;
            if p.get("block").is_some_and(|v| !v.is_string()) {
                optional::<usize>(p, "block", cmd)?;
            }
        }
        serde::Deserialize::deserialize(p.get("target").unwrap_or(p))
            .map_err(|e| bad(cmd, format!("target.slide and target.block must identify a block: {e}")))
    }

    pub(super) fn optional(p: &Value, cmd: &str) -> Result<Option<Self>> {
        (p.get("target").is_some() || p.get("slide").is_some() || p.get("block").is_some())
            .then(|| Self::decode(p, cmd))
            .transpose()
    }

    pub(super) fn resolve(&self, d: &DocState, cmd: &str) -> Result<(usize, usize)> {
        let slide = self.slide;
        let text = d.text.as_ref().ok_or_else(|| {
            EngineError::Other(d.text_error.clone().unwrap_or_else(|| "this deck has no card text".into()))
        })?;
        let sl = text.slides.get(slide).ok_or_else(|| bad(cmd, format!("no slide {slide}")))?;
        let block = match &self.block {
            BlockRef::Index(i) => *i,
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
    super::unique_id("", seed, |id| {
        text.slides.iter().flat_map(|s| &s.blocks).any(|b| b.id.as_deref() == Some(id))
    })
}

/// Run one undoable edit of a block. `runtime`: the edit uses a feature the deck's own loader
/// lacks, so the runtime is installed first (the same undo step). A block that has no id gets one.
pub(crate) fn edit_block(
    s: &mut Session,
    label: &str,
    slide: usize,
    block: usize,
    runtime: bool,
    f: impl FnOnce(&mut Block, StageDimensions) -> Result<()>,
) -> Result<Value> {
    s.edit_cards(label, runtime, |d| {
        let dm = d.stage_dimensions();
        let seed = d.id_seed() ^ ((slide as u64) << 8) ^ block as u64;
        let t = d.text_mut()?;
        let gone = || EngineError::Other("no such block".into());
        let missing = t.slides.get(slide).and_then(|sl| sl.blocks.get(block)).ok_or_else(gone)?.id.is_none();
        let id = missing.then(|| new_id(t, seed));
        let b = &mut t.slides[slide].blocks[block];
        if let Some(id) = id {
            b.id = Some(id);
        }
        f(b, dm)?;
        Ok([Request::Block { slide, block }])
    })?;
    Ok(json!({ "slide": slide, "block": block }))
}

pub(crate) fn block_of(s: &Session, slide: usize, block: usize) -> Result<&Block> {
    s.doc()?.block(slide, block).ok_or_else(|| EngineError::Other("no such block".into()))
}

fn plain(html: &str) -> String {
    lythos_model::html::text_content(&normalise_inline(html))
}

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
    Index(usize),
    Id(String),
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct BlockTarget {
    pub slide: usize,
    pub block: BlockRef,
}

#[derive(Clone, Debug, Serialize)]
pub struct SetBlockText {
    pub target: BlockTarget,
    pub html: String,
}

impl SetBlockText {
    pub fn at(slide: usize, block: usize, html: String) -> Self {
        Self { target: BlockTarget::at(slide, block), html }
    }
}

impl super::typed::TypedCommand for SetBlockText {
    const ID: &'static str = "block.text";

    fn decode(p: &Value) -> Result<Self> {
        Ok(Self { target: BlockTarget::decode(p, Self::ID)?, html: str_of(p, "html", Self::ID)?.to_owned() })
    }

    fn schema() -> Value {
        let mut s = schema::targeted(
            true,
            json!({ "html": { "type": "string", "description": "Inline HTML, at most 262144 UTF-8 bytes" } }),
            &["html"],
            json!({}),
        );
        s["examples"] =
            json!([Self::at(0, 0, "Title".into()), { "slide": 0, "block": "caption", "html": "New caption" }]);
        s
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let target = &self.target;
        let html = self.html.as_str();
        let (slide, block) = target.resolve(s.doc()?, "block.text")?;
        too_big(html, "block.text")?;
        let kind = block_of(s, slide, block)?.kind();
        edit_block(s, "Edit text", slide, block, false, |b, _| {
            match kind {
                Kind::Tag => b.tag = Some(plain(html)),
                Kind::Title => b.title = Some(normalise_inline(html)),
                Kind::Text => b.text = Some(normalise_inline(html)),
                _ => {
                    return Err(bad(
                        "block.text",
                        "only tag, title and text blocks hold text; use block.html for an html block",
                    ));
                }
            }
            Ok(())
        })
    }
}

fn html_schema() -> Value {
    schema::targeted(
        true,
        json!({ "html": { "type": "string", "description": "HTML, at most 262144 UTF-8 bytes" } }),
        &["html"],
        json!({ "html": "<p>Caption</p>" }),
    )
}

fn html(s: &mut Session, p: &Value) -> Result<Value> {
    let target = BlockTarget::decode(p, "block.html")?;
    let html = str_of(p, "html", "block.html")?;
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

#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum TextKind {
    Tag,
    Title,
    Text,
    Html,
}

fn kind_schema() -> Value {
    schema::targeted(
        true,
        json!({ "kind": { "enum": ["tag", "title", "text", "html"] } }),
        &["kind"],
        json!({ "kind": "title" }),
    )
}

fn style_schema() -> Value {
    let mut s = schema::targeted(true, json!({}), &[], json!({ "set": { "color": "red" } }));
    schema::add_style_patch(&mut s);
    schema::with_all_of(s, json!([schema::non_empty_patch()]))
}

fn cls_schema() -> Value {
    schema::targeted(
        true,
        json!({ "value": { "type": ["string", "null"], "description": "Space-separated CSS class names or null to clear" } }),
        &["value"],
        json!({ "value": "heading" }),
    )
}

fn hidden_schema() -> Value {
    schema::targeted(true, json!({ "value": schema::bool_() }), &["value"], json!({ "value": true }))
}

fn kind(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.kind")?;
    let want: TextKind = serde::Deserialize::deserialize(&p["kind"])
        .map_err(|_| bad("block.kind", "kind is tag, title, text or html"))?;
    let from = block_of(s, slide, block)?.kind();
    if matches!(from, Kind::Tex | Kind::Img) {
        return Err(bad("block.kind", "equations and pictures keep their kind"));
    }
    edit_block(s, "Change kind", slide, block, false, |b, _| {
        if matches!(want, TextKind::Html) {
            b.html = Some(match from {
                Kind::Tag => format!("<div class=\"k\">{}</div>", b.tag.as_deref().unwrap_or_default()),
                Kind::Title => format!("<div class=\"h\">{}</div>", b.title.as_deref().unwrap_or_default()),
                Kind::Text => format!("<p class=\"p\">{}</p>", b.text.as_deref().unwrap_or_default()),
                _ => b.html.take().unwrap_or_default(),
            });
            b.tag = None;
            b.title = None;
            b.text = None;
            return Ok(());
        }
        let words = match from {
            Kind::Tag => b.tag.take(),
            Kind::Title => b.title.take(),
            Kind::Text => b.text.take(),
            Kind::Html => b.html.take().map(|h| normalise_inline(&h)),
            _ => None,
        }
        .unwrap_or_default();
        b.html = None;
        match want {
            TextKind::Tag => b.tag = Some(plain(&words)),
            TextKind::Title => b.title = Some(normalise_inline(&words)),
            _ => b.text = Some(normalise_inline(&words)),
        }
        Ok(())
    })
}

pub(crate) fn apply_style(
    block: &mut Block,
    dims: StageDimensions,
    cmd: &str,
    set: &Map<String, Value>,
    unset: &[String],
) -> Result<()> {
    for key in set.keys().chain(unset.iter()) {
        if !STYLE_KEYS.contains(&key.as_str()) {
            return Err(bad(cmd, format!("`{key}` is not a style property a block may carry")));
        }
    }
    let mut updated = block.style.take().unwrap_or_default();
    for (key, value) in set {
        updated.insert(key.clone(), style_value(cmd, key, value, dims)?);
    }
    for key in unset {
        updated.shift_remove(key);
    }
    block.style = (!updated.is_empty()).then_some(updated);
    Ok(())
}

fn style(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.style")?;
    let patch = super::SetUnset::decode(p, "block.style")?;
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
        Some(Value::String(c))
            if c.split_whitespace()
                .all(|t| t.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')) =>
        {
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
    let v =
        p.get("value").and_then(Value::as_bool).ok_or_else(|| bad("block.hidden", "`value` is true or false"))?;
    edit_block(s, if v { "Hide block" } else { "Show block" }, slide, block, true, |b, _| {
        b.hidden = v.then_some(true);
        Ok(())
    })
}

/// Whole-block wrappers in the order in which they are written, outermost first.
const WRAPPERS: [(&str, &str, &str); 7] = [
    ("b", "<b>", "</b>"),
    ("i", "<i>", "</i>"),
    ("u", "<u>", "</u>"),
    ("s", "<s>", "</s>"),
    ("sup", "<sup>", "</sup>"),
    ("sub", "<sub>", "</sub>"),
    ("span", "<span class=\"m\">", "</span>"),
];

/// Check nesting so two separate bold phrases don't count as one bold block.
fn unwrap_tag<'a>(html: &'a str, name: &str, open: &str, close: &str) -> Option<&'a str> {
    let inner = html.strip_prefix(open)?.strip_suffix(close)?;
    let mut depth = 0usize;
    for tag in inner.split('<').skip(1) {
        if tag.starts_with(&close[1..]) {
            depth = depth.checked_sub(1)?;
        } else if tag.strip_prefix(name).is_some_and(|rest| rest.starts_with(['>', ' '])) {
            depth += 1;
        }
    }
    (depth == 0).then_some(inner)
}

fn toggle_wrap(mut html: &str, tag: &str) -> String {
    let mut active = [false; WRAPPERS.len()];
    'peel: loop {
        for (i, (name, open, close)) in WRAPPERS.iter().enumerate() {
            if !active[i]
                && let Some(inner) = unwrap_tag(html, name, open, close)
            {
                active[i] = true;
                html = inner;
                continue 'peel;
            }
        }
        break;
    }
    let mut out = String::with_capacity(html.len() + 32);
    for (i, (name, open, _)) in WRAPPERS.iter().enumerate() {
        if *name == tag {
            active[i] = !active[i];
        }
        if active[i] {
            out.push_str(open);
        }
    }
    out.push_str(html);
    for (i, (_, _, close)) in WRAPPERS.iter().enumerate().rev() {
        if active[i] {
            out.push_str(close);
        }
    }
    out
}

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
            return Err(bad(
                cmd,
                "this formats title and text blocks; tags are plain text and html blocks keep their markup",
            ));
        };
        *h = normalise_inline(&toggle_wrap(h, tag));
        Ok(())
    })
}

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

fn paint(
    session: &mut Session,
    slide: usize,
    block: usize,
    from: &BlockTarget,
    look: &Map<String, Value>,
) -> Result<Value> {
    let (from_slide, from_block) = from.resolve(session.doc()?, "format.paint")?;
    let mut source = block_of(session, from_slide, from_block)?.clone();
    edit_block(session, "Copy style", slide, block, true, move |target_block, dims| {
        let mut updated = target_block.style.take().unwrap_or_default();
        updated.retain(|key, _| !TEXT_LOOK.contains(&key.as_str()));
        for (key, value) in source.style.iter().flatten().filter(|(key, _)| TEXT_LOOK.contains(&key.as_str())) {
            updated.insert(key.clone(), value.clone());
        }
        target_block.style = (!updated.is_empty()).then_some(updated);
        if !look.is_empty() {
            apply_style(target_block, dims, "format.paint", look, &[])?;
        }
        if let Some(source_html) = inline_mut(&mut source)
            && let Some(target_html) = inline_mut(target_block)
        {
            for tag in ["b", "i", "u", "s"] {
                if wrapped(source_html, tag) != wrapped(target_html, tag) {
                    *target_html = normalise_inline(&toggle_wrap(target_html, tag));
                }
            }
        }
        Ok(())
    })
}

const STEPS: [f64; 16] =
    [14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0, 48.0, 52.0, 60.0, 72.0, 96.0, 120.0];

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

#[derive(Clone, Copy, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Alignment {
    Left,
    Center,
    Right,
}

fn format_schema(id: &str) -> Value {
    let (props, req, example) = match id {
        "format.grow" | "format.shrink" => (json!({ "from": schema::num() }), &[][..], json!({ "from": 20 })),
        "format.font" => (json!({ "family": schema::str_() }), &["family"][..], json!({ "family": "Arial" })),
        "format.size" => (json!({ "px": schema::range(6.0..=400.0) }), &["px"][..], json!({ "px": 20 })),
        "format.align" => (
            json!({ "value": { "enum": ["left", "center", "right"] } }),
            &["value"][..],
            json!({ "value": "center" }),
        ),
        "format.balance" => (json!({ "value": schema::bool_() }), &[][..], json!({ "value": true })),
        "format.line_height" => {
            (json!({ "value": schema::range(0.5..=4.0) }), &["value"][..], json!({ "value": 1.2 }))
        }
        "format.colour" => (json!({ "value": schema::str_() }), &["value"][..], json!({ "value": "#345678" })),
        "format.paint" => (
            json!({ "from": schema::target(), "look": { "type": "object" } }),
            &["from"][..],
            json!({ "from": { "slide": 0, "block": 1 } }),
        ),
        _ => (json!({}), &[][..], json!({})),
    };
    schema::targeted(id == "format.paint", props, req, example)
}

enum Formatting<'a> {
    Wrap(&'static str),
    Clear,
    Paint(BlockTarget, Map<String, Value>),
    SmallCaps,
    Balance(Option<bool>),
    Font(&'a str),
    Colour(&'a str),
    Align(Alignment),
    Size(f64),
    Step { grow: bool, from: Option<f64> },
    LineHeight(f64),
}

/// HTML tag for a mark that can toggle on an inline selection or a whole block.
pub fn inline_tag(id: &str) -> Option<&'static str> {
    match id {
        "format.bold" => Some("b"),
        "format.italic" => Some("i"),
        "format.underline" => Some("u"),
        "format.strike" => Some("s"),
        "format.sup" => Some("sup"),
        "format.sub" => Some("sub"),
        _ => None,
    }
}

fn formatting<'a>(cmd: &str, p: &'a Value) -> Result<Formatting<'a>> {
    use Formatting::*;
    if let Some(tag) = inline_tag(cmd) {
        return Ok(Wrap(tag));
    }
    Ok(match cmd {
        "format.maths" => Wrap("span"),
        "format.clear" => Clear,
        "format.paint" => Paint(
            serde::Deserialize::deserialize(&p["from"]).map_err(|_| bad(cmd, "`from` is {slide, block}"))?,
            optional(p, "look", cmd)?.unwrap_or_default(),
        ),
        "format.smallcaps" => SmallCaps,
        "format.balance" => Balance(optional(p, "value", cmd)?),
        "format.font" => Font(str_of(p, "family", cmd)?),
        "format.colour" => Colour(str_of(p, "value", cmd)?),
        "format.align" => Align(
            serde::Deserialize::deserialize(&p["value"])
                .map_err(|_| bad(cmd, "value is left, center or right"))?,
        ),
        "format.size" => Size(required(p, "px", cmd)?),
        "format.grow" | "format.shrink" => Step { grow: cmd == "format.grow", from: optional(p, "from", cmd)? },
        "format.line_height" => LineHeight(required(p, "value", cmd)?),
        _ => return Err(EngineError::UnknownCommand(cmd.into())),
    })
}

fn format_block(cmd: &str, s: &mut Session, p: &Value) -> Result<Value> {
    use Formatting::*;
    let target = BlockTarget::optional(p, cmd)?;
    let style = formatting(cmd, p)?;
    if matches!(style, Paint(..)) && target.is_none() {
        return Err(bad(cmd, "give a target block"));
    }
    let (slide, block) = BlockTarget::selected(s.doc()?, target.as_ref(), cmd)?;
    let b = block_of(s, slide, block)?;
    let has = |key: &str, value: &str| b.style_value(key) == Some(value);
    let (label, key, val) = match style {
        Wrap(tag) => return wrap(s, slide, block, cmd, tag),
        Clear => return clear(s, slide, block),
        Paint(from, look) => return paint(s, slide, block, &from, &look),
        SmallCaps => {
            ("Small caps", "fontVariant", (!has("fontVariant", "small-caps")).then(|| json!("small-caps")))
        }
        Balance(value) => (
            "Balance lines",
            "textWrap",
            value.unwrap_or_else(|| !has("textWrap", "balance")).then(|| json!("balance")),
        ),
        Font(family) => ("Font", "fontFamily", Some(json!(family))),
        Colour(value) => ("Text colour", "color", Some(json!(value))),
        Align(value) => ("Align", "textAlign", Some(json!(value))),
        Size(px) => {
            if !px.is_finite() {
                return Err(bad(cmd, "font size must be finite"));
            }
            ("Font size", "fontSize", Some(json!(format!("{px}px"))))
        }
        Step { grow, from } => {
            // Step from the size shown in the ribbon. Stored vw lengths round off in pixels.
            let now = from
                .or_else(|| s.active()?.font_px(slide, block).map(f64::round))
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad(cmd, "the block's size is not known yet; give `from`"))?;
            let next = if grow {
                STEPS.iter().copied().find(|&v| v > now)
            } else {
                STEPS.iter().rev().copied().find(|&v| v < now)
            };
            let px = next.ok_or_else(|| {
                bad(cmd, if grow { "already the largest step" } else { "already the smallest step" })
            })?;
            ("Font size", "fontSize", Some(json!(format!("{px}px"))))
        }
        LineHeight(value) => {
            if !(0.5..=4.0).contains(&value) {
                return Err(bad(cmd, "`value` is a number from 0.5 to 4"));
            }
            ("Line height", "lineHeight", Some(json!(trim_num(value))))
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
