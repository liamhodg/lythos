//! Equations: inserting and editing them, converting the reference deck's
//! hand-written ones, deck macros, and keeping `katex.css` in the archive exactly while the deck
//! holds an equation.

use lythos_model::{
    Block, Kind, display_html, inline_equations, inline_html, is_legacy_equation, legacy_inlines, legacy_to_tex, patch_katex_link, replace_inline,
    replace_legacy, strip_active,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::block::BlockTarget;
use super::layout::{do_insert, edit_cards, resolve_slide};
use super::str_of;
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{DocState, EngineError, Request, Result, Session, TexError, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("insert.equation", "Equation", ["Insert", "Maths"], None, "{slide?, free?: bool}", has_doc, insert_equation),
        cmd!(
            "block.tex",
            "Edit LaTeX",
            ["Equation"],
            None,
            "{target?, tex, html?, display?: bool, keep_html?: bool, coalesce?: bool}",
            has_doc,
            set_tex
        ),
        cmd!("equation.convert", "Convert to LaTeX", ["Equation"], None, "{target?}", has_doc, convert),
        cmd!("equation.convert_all", "Convert All Equations to LaTeX", ["Equation"], None, "{renders?: {\"d|tex\": html}}", has_doc, convert_all),
        cmd!("deck.macros", "Macros", ["Equation"], None, "{macros: {name: expansion} | null, renders?: {\"d|tex\": html}}", has_doc, set_macros),
        cmd!("inspect.equations", "List Equations", ["Equation"], None, "{}", has_doc, list),
    ]
}

/// Longest source the typesetter is asked to render; beyond this the page would stall.
const MAX_TEX: usize = 20_000;

fn tex_err(e: TexError) -> EngineError {
    let at = e.position.map(|p| format!(", at {p}")).unwrap_or_default();
    EngineError::Other(format!("{}{at}", e.message))
}

/// KaTeX's HTML for `tex`: the caller's, or the session's renderer.
fn typeset(s: &Session, html: Option<&str>, tex: &str, display: bool, cmd: &str) -> Result<String> {
    if let Some(h) = html {
        return Ok(strip_active(h));
    }
    if tex.trim().is_empty() {
        return Ok(String::new());
    }
    if tex.len() > MAX_TEX {
        return Err(EngineError::Other(format!("the equation is too long to typeset ({} characters; the limit is {MAX_TEX})", tex.len())));
    }
    match &s.renderer {
        Some(r) => r.render(tex, display).map(|h| strip_active(&h)).map_err(tex_err),
        None => Err(bad(cmd, "no typesetter is connected: give `html` as well")),
    }
}

/// What the page shows for an equation that has no good render (new and empty, or its source
/// does not typeset): the source itself, boxed, so the block always has a size to click.
fn source_placeholder(tex: &str) -> String {
    let esc = tex.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<span class=\"lys-src\" style=\"display: inline-block; min-width: 4em; min-height: 1.4em; padding: 2px 8px; border: 1px dashed currentColor; opacity: 0.65; font: 0.6em monospace\">{esc}</span>"
    )
}

/// True when the stored markup of an equation holds something to see (text, apart from tags).
fn has_render(html: &str) -> bool {
    let mut in_tag = false;
    html.chars().any(|c| match c {
        '<' => {
            in_tag = true;
            false
        }
        '>' => {
            in_tag = false;
            false
        }
        _ => !in_tag && !c.is_whitespace(),
    })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TexEdit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<BlockTarget>,
    pub tex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    pub keep_html: bool,
    pub coalesce: bool,
}

pub type RenderMap = indexmap::IndexMap<String, String>;

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Equation {
    Insert {
        #[serde(skip_serializing_if = "Option::is_none")]
        slide: Option<crate::SlideIndex>,
    },
    Edit(TexEdit),
    Convert {
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<BlockTarget>,
    },
    ConvertAll {
        renders: RenderMap,
    },
    SetMacros {
        macros: Option<indexmap::IndexMap<String, String>>,
        renders: RenderMap,
    },
}

impl Equation {
    pub(super) fn id(&self) -> &'static str {
        match self {
            Self::Insert { .. } => "insert.equation",
            Self::Edit(_) => "block.tex",
            Self::Convert { .. } => "equation.convert",
            Self::ConvertAll { .. } => "equation.convert_all",
            Self::SetMacros { .. } => "deck.macros",
        }
    }

    pub(super) fn run(self, s: &mut Session) -> Result<Value> {
        match self {
            Self::Insert { slide } => insert(s, slide),
            Self::Edit(edit) => edit_tex(s, edit),
            Self::Convert { target } => conversion(s, target.as_ref()),
            Self::ConvertAll { renders } => convert_rendered(s, &renders),
            Self::SetMacros { macros, renders } => apply_macros(s, macros, &renders),
        }
    }
}

fn insert_equation(s: &mut Session, p: &Value) -> Result<Value> {
    insert(s, super::opt_usize_param(p, "slide", "insert.equation")?.map(crate::SlideIndex::new))
}

fn insert(s: &mut Session, slide: Option<crate::SlideIndex>) -> Result<Value> {
    let slide = resolve_slide(s, slide, "insert.equation")?;
    let block = Block { tex: Some(String::new()), display: Some(true), html: Some(display_html("", &source_placeholder(""))), ..Block::default() };
    let mut idx = 0;
    edit_cards(s, "Insert equation", true, |d, _| {
        idx = do_insert(d, slide, None, block, "insert.equation")?;
        let mut reqs = vec![Request::Card { slide }];
        if sync_katex(d)? {
            reqs.push(Request::Reload);
        }
        Ok(reqs)
    })?;
    Ok(json!({ "slide": slide, "block": idx }))
}

fn set_tex(s: &mut Session, p: &Value) -> Result<Value> {
    edit_tex(
        s,
        TexEdit {
            target: BlockTarget::optional(p, "block.tex")?,
            tex: str_of(p, "tex", "block.tex")?.to_owned(),
            html: super::str_param(p, "html").map(str::to_owned),
            display: super::bool_param(p, "display"),
            keep_html: super::bool_or(p, "keep_html", false),
            coalesce: super::bool_or(p, "coalesce", false),
        },
    )
}

fn edit_tex(s: &mut Session, edit: TexEdit) -> Result<Value> {
    let (slide, block) = BlockTarget::selected(s.doc()?, edit.target.as_ref(), "block.tex")?;
    let tex = edit.tex;
    let from = super::block::block_of(s, slide, block)?;
    let display = edit.display.or(from.display).unwrap_or(true);
    let convertible = from.kind() == Kind::Tex || (from.kind() == Kind::Html && from.html.as_deref().is_some_and(is_legacy_equation));
    if !convertible {
        return Err(bad("block.tex", "this block is not an equation"));
    }
    // A source that does not typeset is kept as it is, beside the last good render.
    let keep = edit.keep_html && from.kind() == Kind::Tex;
    let inner = if keep { String::new() } else { typeset(s, edit.html.as_deref(), &tex, display, "block.tex")? };
    let coalesce = edit.coalesce;
    let label = if from.kind() == Kind::Tex { "Edit equation" } else { "Convert equation" };
    let reload = s.edit_step(label, Some((slide, block)), coalesce, |d| {
        let installed = d.ensure_runtime()?;
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        b.tex = Some(tex.clone());
        b.display = Some(display);
        if !keep {
            let shown = if inner.trim().is_empty() { source_placeholder(&tex) } else { inner };
            b.html = Some(display_html(&tex, &shown));
        } else if !b.html.as_deref().is_some_and(|h| has_render(h) && !h.contains("lys-src")) {
            // Nothing was ever typeset here: show the source, so the block can still be clicked.
            b.html = Some(display_html(&tex, &source_placeholder(&tex)));
        }
        d.touch_text();
        // The stylesheet may need to come (first equation) or grow (a new font family).
        Ok(sync_katex(d)? || installed)
    })?;
    s.push_request(if reload { Request::Reload } else { Request::Block { slide, block } });
    Ok(json!({ "slide": slide, "block": block }))
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    conversion(s, BlockTarget::optional(p, "equation.convert")?.as_ref())
}

fn conversion(s: &Session, target: Option<&BlockTarget>) -> Result<Value> {
    let (slide, block) = BlockTarget::selected(s.doc()?, target, "equation.convert")?;
    let b = super::block::block_of(s, slide, block)?;
    match (b.kind(), b.html.as_deref()) {
        (Kind::Html, Some(h)) if is_legacy_equation(h) => Ok(json!({ "slide": slide, "block": block, "tex": legacy_to_tex(h) })),
        (Kind::Tex, _) => Err(bad("equation.convert", "this equation already has LaTeX source")),
        _ => Err(bad("equation.convert", "only the deck's hand-written equations (div.eq) can be converted")),
    }
}

/// Every hand-written formula of the deck as `(display, tex)`, each once: whole-block `div.eq`s
/// are display equations, `span.m` and theorem-box equations become inline ones.
fn legacy_needed(d: &DocState) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let Some(t) = d.text.as_ref() else { return out };
    let mut add = |item: (bool, String)| {
        if !out.contains(&item) {
            out.push(item);
        }
    };
    for sl in &t.slides {
        for b in &sl.blocks {
            if b.kind() == Kind::Html
                && let Some(h) = b.html.as_deref()
            {
                if is_legacy_equation(h) {
                    add((true, legacy_to_tex(h)));
                    continue;
                }
                legacy_inlines(h).into_iter().for_each(|e| add((false, e.tex)));
            }
            for h in [b.title.as_deref(), b.text.as_deref()].into_iter().flatten() {
                legacy_inlines(h).into_iter().for_each(|e| add((false, e.tex)));
            }
        }
    }
    out
}

/// Turn every hand-written formula into a native equation, as one undo step. Without `renders`
/// for all of them (and no typesetter), nothing changes and the formulas still needed come back.
fn convert_all(s: &mut Session, p: &Value) -> Result<Value> {
    convert_rendered(s, &render_map(p))
}

fn render_map(p: &Value) -> RenderMap {
    p.get("renders").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect()
}

fn convert_rendered(s: &mut Session, renders: &RenderMap) -> Result<Value> {
    let needed = legacy_needed(s.doc()?);
    let mut cache: std::collections::HashMap<(bool, String), String> = std::collections::HashMap::new();
    let mut missing = Vec::new();
    for (display, tex) in &needed {
        let key = format!("{}|{tex}", if *display { "d" } else { "i" });
        match renders.get(&key) {
            Some(h) => {
                cache.insert((*display, tex.clone()), strip_active(h));
            }
            None => match &s.renderer {
                Some(r) => {
                    let h = r.render(tex, *display).map(|h| strip_active(&h)).map_err(tex_err)?;
                    cache.insert((*display, tex.clone()), h);
                }
                None => missing.push(json!({ "display": display, "tex": tex })),
            },
        }
    }
    if !missing.is_empty() || needed.is_empty() {
        return Ok(json!({ "converted": 0, "needed": missing }));
    }
    let n = needed.len();
    s.edit("Convert equations", |d| {
        d.ensure_runtime()?;
        let t = d.text_mut()?;
        for sl in &mut t.slides {
            for b in &mut sl.blocks {
                if b.kind() == Kind::Html
                    && let Some(h) = b.html.clone()
                    && is_legacy_equation(&h)
                {
                    let tex = legacy_to_tex(&h);
                    if let Some(r) = cache.get(&(true, tex.clone())) {
                        b.html = Some(display_html(&tex, r));
                        b.tex = Some(tex);
                        b.display = Some(true);
                    }
                    continue;
                }
                let conv = |h: &str| replace_legacy(h, |e| cache.get(&(false, e.tex.clone())).map(|r| inline_html(&e.tex, r)));
                for field in [&mut b.title, &mut b.text] {
                    if let Some(h) = field.as_mut() {
                        *h = conv(h);
                    }
                }
                if b.kind() == Kind::Html
                    && let Some(h) = b.html.as_mut()
                {
                    *h = conv(h);
                }
            }
        }
        d.touch_text();
        sync_katex(d)?;
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "converted": n, "needed": [] }))
}

/// Every equation in the deck: display blocks and inline spans.
fn equations(d: &DocState) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(t) = d.text.as_ref() else { return out };
    for (si, sl) in t.slides.iter().enumerate() {
        for (bi, b) in sl.blocks.iter().enumerate() {
            if b.kind() == Kind::Tex {
                out.push(json!({ "slide": si, "block": bi, "display": b.display.unwrap_or(true), "inline": false, "tex": b.tex }));
            }
            for h in [b.title.as_deref(), b.text.as_deref(), if b.kind() == Kind::Html { b.html.as_deref() } else { None }].into_iter().flatten() {
                for e in inline_equations(h) {
                    out.push(json!({ "slide": si, "block": bi, "display": false, "inline": true, "tex": e.tex }));
                }
            }
        }
    }
    out
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(json!({ "equations": equations(s.doc()?), "macros": s.doc()?.stage.as_ref().and_then(|st| st.macros.clone()) }))
}

fn set_macros(s: &mut Session, p: &Value) -> Result<Value> {
    s.doc()?.check_stage()?;
    let raw = p.get("macros").ok_or_else(|| bad("deck.macros", "`macros` is an object or null"))?;
    let macros = serde::Deserialize::deserialize(raw).map_err(|_| bad("deck.macros", "each macro expands to a string"))?;
    apply_macros(s, macros, &render_map(p))
}

fn apply_macros(s: &mut Session, macros: Option<indexmap::IndexMap<String, String>>, renders: &RenderMap) -> Result<Value> {
    s.doc()?.check_stage()?;
    let macros = macros.filter(|m| !m.is_empty());
    for k in macros.iter().flat_map(|m| m.keys()) {
        if !k.starts_with('\\') || k.len() < 2 {
            return Err(bad("deck.macros", format!("a macro name starts with a backslash, not {k}")));
        }
    }
    // Every distinct source is typeset before anything changes, so a failure changes nothing.
    let mut cache: std::collections::HashMap<(bool, String), String> = std::collections::HashMap::new();
    let mut wanted = Vec::new();
    for e in equations(s.doc()?) {
        let tex = e["tex"].as_str().unwrap_or("").to_owned();
        let display = e["display"].as_bool().unwrap_or(false);
        if wanted.contains(&(display, tex.clone())) {
            continue;
        }
        wanted.push((display, tex));
    }
    for (display, tex) in wanted {
        let key = format!("{}|{tex}", if display { "d" } else { "i" });
        let html = match renders.get(&key) {
            Some(h) => strip_active(h),
            None if tex.trim().is_empty() => String::new(),
            None => match &s.renderer {
                Some(r) => r.render(&tex, display).map(|h| strip_active(&h)).map_err(tex_err)?,
                None => return Err(bad("deck.macros", format!("missing a render for {key}"))),
            },
        };
        cache.insert((display, tex), html);
    }
    s.edit("Edit macros", |d| {
        d.edit_stage_data(|_, st| {
            st.macros = macros;
            Ok(())
        })?;
        let t = d.text_mut()?;
        for sl in &mut t.slides {
            for b in &mut sl.blocks {
                if b.kind() == Kind::Tex {
                    let (display, tex) = (b.display.unwrap_or(true), b.tex.clone().unwrap_or_default());
                    if let Some(h) = cache.get(&(display, tex.clone())) {
                        b.html = Some(display_html(&tex, h));
                    }
                }
                for field in [&mut b.title, &mut b.text] {
                    if let Some(h) = field.as_mut() {
                        *h = replace_inline(h, |tex| cache.get(&(false, tex.to_owned())).map(|r| inline_html(tex, r)));
                    }
                }
                if b.kind() == Kind::Html
                    && let Some(h) = b.html.as_mut()
                {
                    *h = replace_inline(h, |tex| cache.get(&(false, tex.to_owned())).map(|r| inline_html(tex, r)));
                }
            }
        }
        d.touch_text();
        sync_katex(d)?;
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "equations": cache.len() }))
}

// ---------------------------------------------------------------- katex.css

/// Borrow the markup in place. An empty display block still needs its stylesheet.
fn rendered(d: &DocState) -> Vec<&str> {
    let mut out = Vec::new();
    let Some(t) = d.text.as_ref() else { return out };
    for sl in &t.slides {
        for b in &sl.blocks {
            if b.kind() == Kind::Tex {
                out.push(b.html.as_deref().unwrap_or_default());
            }
            for h in [b.title.as_deref(), b.text.as_deref(), if b.kind() == Kind::Html { b.html.as_deref() } else { None }].into_iter().flatten() {
                for e in inline_equations(h) {
                    out.push(&h[e.range]);
                }
            }
        }
    }
    out
}

/// Whether the deck holds any equation.
pub(crate) fn has_equations(d: &DocState) -> bool {
    !rendered(d).is_empty()
}

/// Add or grow `katex.css` while the deck has equations. Returns true if the archive changed in a
/// way the page must reload for. Removal waits for [`prune_katex`] at save time, so an equation
/// that is deleted and then restored by undo does not churn the archive.
pub(crate) fn sync_katex(d: &mut DocState) -> Result<bool> {
    let html = rendered(d);
    if html.is_empty() {
        return Ok(false);
    }
    let now = now_secs();
    let existing = d.archive.get(lythos_web::katex::CSS_PATH).map(|e| String::from_utf8_lossy(&e.bytes));
    let mut changed = false;
    let stale = match &existing {
        None => true,
        Some(css) => html.iter().any(|h| lythos_web::katex::missing_families(css, h)),
    };
    if stale {
        let css = lythos_web::katex::stylesheet(html);
        d.archive.set(lythos_web::katex::CSS_PATH, css.into_bytes(), now)?;
        changed = true;
    }
    if let Some(page) = d.member_str("index.html")
        && let Some(new) = patch_katex_link(page, true)
    {
        d.archive.set("index.html", new.into_bytes(), now)?;
        changed = true;
    }
    Ok(changed)
}

/// Remove `katex.css` and its link once the last equation is gone. Called when saving.
pub(crate) fn prune_katex(d: &DocState, archive: &mut crate::archive::Archive) -> Result<()> {
    if d.text.is_none()
        || has_equations(d)
        || !d.member_str(lythos_web::katex::CSS_PATH).is_some_and(|css| css.ends_with(".lys-tex .katex{font-size:1em}\n"))
    {
        return Ok(());
    }
    archive.remove(lythos_web::katex::CSS_PATH);
    if let Some(page) = archive.get("index.html").and_then(|e| std::str::from_utf8(&e.bytes).ok())
        && let Some(new) = patch_katex_link(page, false)
    {
        archive.set("index.html", new.into_bytes(), now_secs())?;
    }
    Ok(())
}
