use lythos_model::{
    Block, Kind, display_html, inline_equations, inline_html, is_legacy_equation, legacy_inlines, legacy_to_tex,
    patch_katex_link, replace_inline, replace_legacy, strip_active,
};
use serde::Serialize;
use serde_json::{Value, json};

use super::block::BlockTarget;
use super::layout::{do_insert, resolve_slide};
use super::{CommandSpec, bad, cmd, optional, schema, str_of};
use crate::{DocState, EngineError, Request, Result, Session, now_secs};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd("insert.equation", "Equation", &["Insert", "Maths"], insert_schema, insert_equation)
            .shortcut("Cmd+Shift+M"),
        super::typed::<TexEdit>("Edit LaTeX", &["Equation"]),
        cmd("equation.convert", "Convert to LaTeX", &["Equation"], convert_schema, convert),
        cmd(
            "equation.convert_all",
            "Convert All Equations to LaTeX",
            &["Equation"],
            convert_all_schema,
            convert_all,
        ),
        cmd("deck.macros", "Macros", &["Equation"], macros_schema, set_macros),
        cmd("inspect.equations", "List Equations", &["Equation"], schema::empty, list).noundo(),
    ]
}

const MAX_TEX: usize = 20_000;

/// The page typesets the source. A blank source needs no renderer.
fn equation_html(html: Option<&str>, tex: &str, cmd: &str) -> Result<String> {
    if let Some(h) = html {
        return Ok(strip_active(h));
    }
    if tex.trim().is_empty() {
        return Ok(String::new());
    }
    if tex.len() > MAX_TEX {
        return Err(EngineError::Other(format!(
            "the equation is too long to typeset ({} characters; the limit is {MAX_TEX})",
            tex.len()
        )));
    }
    Err(bad(cmd, "no typesetter is connected: give `html` as well"))
}

pub fn render_key(display: bool, tex: &str) -> String {
    format!("{}|{tex}", if display { "d" } else { "i" })
}

fn source_placeholder(tex: &str) -> String {
    let esc = tex.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<span class=\"lys-src\" style=\"display: inline-block; min-width: 4em; min-height: 1.4em; padding: 2px 8px; border: 1px dashed currentColor; opacity: 0.65; font: 0.6em monospace\">{esc}</span>"
    )
}

#[derive(Clone, Debug, Default)]
pub struct TexEdit {
    pub target: Option<BlockTarget>,
    pub tex: String,
    pub html: Option<String>,
    pub display: Option<bool>,
    pub keep_html: bool,
    pub coalesce: bool,
}

fn insert_schema() -> Value {
    schema::obj(
        json!({ "slide": schema::index(), "free": { "type": "boolean", "default": false } }),
        &[],
        json!([{ "slide": 0 }]),
    )
}

fn convert_schema() -> Value {
    schema::targeted(false, json!({}), &[], json!({}))
}

fn convert_all_schema() -> Value {
    schema::obj(
        json!({ "renders": { "type": "object", "additionalProperties": schema::str_() } }),
        &[],
        json!([{}]),
    )
}

fn macros_schema() -> Value {
    schema::obj(
        json!({
            "macros": { "type": ["object", "null"], "additionalProperties": schema::str_() },
            "renders": { "type": "object", "additionalProperties": schema::str_() }
        }),
        &["macros"],
        json!([{ "macros": null }]),
    )
}

fn insert_equation(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = optional(p, "slide", "insert.equation")?;
    let slide = resolve_slide(s, slide, "insert.equation")?;
    let block = Block {
        tex: Some(String::new()),
        display: Some(true),
        html: Some(display_html("", &source_placeholder(""))),
        ..Block::default()
    };
    let mut idx = 0;
    s.edit_cards("Insert equation", true, |d| {
        idx = do_insert(d, slide, None, block, "insert.equation")?;
        Ok([Request::Card { slide }])
    })?;
    Ok(json!({ "slide": slide, "block": idx }))
}

impl super::typed::TypedCommand for TexEdit {
    const ID: &'static str = "block.tex";
    fn decode(p: &Value) -> Result<Self> {
        Ok(Self {
            target: BlockTarget::optional(p, Self::ID)?,
            tex: str_of(p, "tex", Self::ID)?.to_owned(),
            html: optional::<&str>(p, "html", Self::ID)?.map(str::to_owned),
            display: optional(p, "display", Self::ID)?,
            keep_html: optional(p, "keep_html", Self::ID)?.unwrap_or(false),
            coalesce: optional(p, "coalesce", Self::ID)?.unwrap_or(false),
        })
    }
    fn schema() -> Value {
        schema::targeted(
            false,
            json!({
                "tex": schema::str_(), "html": schema::str_(),
                "display": schema::bool_(), "keep_html": schema::bool_(), "coalesce": schema::bool_()
            }),
            &["tex"],
            json!({ "tex": "x", "html": "<span>x</span>" }),
        )
    }

    fn run(self, s: &mut Session) -> Result<Value> {
        let (slide, block) = BlockTarget::selected(s.doc()?, self.target.as_ref(), "block.tex")?;
        let tex = self.tex;
        let from = super::block::block_of(s, slide, block)?;
        let display = self.display.or(from.display).unwrap_or(true);
        let convertible = from.kind() == Kind::Tex
            || (from.kind() == Kind::Html && from.html.as_deref().is_some_and(is_legacy_equation));
        if !convertible {
            return Err(bad("block.tex", "this block is not an equation"));
        }
        // A source that does not typeset is kept as it is, beside the last good render.
        let keep = self.keep_html && from.kind() == Kind::Tex;
        let inner = if keep { String::new() } else { equation_html(self.html.as_deref(), &tex, "block.tex")? };
        let coalesce = self.coalesce;
        let label = if from.kind() == Kind::Tex { "Edit equation" } else { "Convert equation" };
        let kind = crate::history::EditKind::Equation { at: (slide, block), merge: coalesce };
        let reload =
            s.edit_step(label, kind, |d| {
                let installed = d.ensure_runtime()?;
                let b = &mut d.text_mut()?.slides[slide].blocks[block];
                b.tex = Some(tex.clone());
                b.display = Some(display);
                if !keep {
                    let shown = if inner.trim().is_empty() { source_placeholder(&tex) } else { inner };
                    b.html = Some(display_html(&tex, &shown));
                } else if !b.html.as_deref().is_some_and(|h| {
                    !h.contains("lys-src") && !lythos_model::html::text_content(h).trim().is_empty()
                }) {
                    // Nothing was ever typeset here: show the source, so the block can still be clicked.
                    b.html = Some(display_html(&tex, &source_placeholder(&tex)));
                }
                d.touch_text();
                Ok(sync_katex(d)? || installed)
            })?;
        s.push_request(if reload { Request::Reload } else { Request::Block { slide, block } });
        Ok(json!({ "slide": slide, "block": block }))
    }
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = super::block::resolve_or_selection(s, p, "equation.convert")?;
    let b = super::block::block_of(s, slide, block)?;
    match (b.kind(), b.html.as_deref()) {
        (Kind::Html, Some(h)) if is_legacy_equation(h) => {
            Ok(json!({ "slide": slide, "block": block, "tex": legacy_to_tex(h) }))
        }
        (Kind::Tex, _) => Err(bad("equation.convert", "this equation already has LaTeX source")),
        _ => Err(bad("equation.convert", "only the deck's hand-written equations (div.eq) can be converted")),
    }
}

// A display equation's HTML is its rendered output, never another inline source.
fn inline_fields(block: &Block) -> impl Iterator<Item = &str> {
    let html = if block.kind() == Kind::Html { block.html.as_deref() } else { None };
    [block.title.as_deref(), block.text.as_deref(), html].into_iter().flatten()
}

fn update_inlines(block: &mut Block, replace: impl Fn(&str) -> String) {
    let html = if block.kind() == Kind::Html { block.html.as_mut() } else { None };
    for field in [block.title.as_mut(), block.text.as_mut(), html].into_iter().flatten() {
        *field = replace(field);
    }
}

fn legacy_needed(d: &DocState) -> indexmap::IndexSet<(bool, String)> {
    let mut out = indexmap::IndexSet::new();
    for b in d.text.iter().flat_map(|t| &t.slides).flat_map(|s| &s.blocks) {
        if let Some(h) = legacy_display(b) {
            out.insert((true, legacy_to_tex(h)));
        } else {
            out.extend(inline_fields(b).flat_map(legacy_inlines).map(|e| (false, e.tex)));
        }
    }
    out
}

fn legacy_display(b: &Block) -> Option<&str> {
    b.html.as_deref().filter(|h| b.kind() == Kind::Html && is_legacy_equation(h))
}

fn convert_all(s: &mut Session, p: &Value) -> Result<Value> {
    let needed = legacy_needed(s.doc()?);
    let mut cache: std::collections::HashMap<(bool, String), String> = std::collections::HashMap::new();
    let mut missing = Vec::new();
    for (display, tex) in &needed {
        match p["renders"][render_key(*display, tex)].as_str() {
            Some(html) => {
                cache.insert((*display, tex.clone()), strip_active(html));
            }
            None => missing.push(json!({ "display": display, "tex": tex })),
        }
    }
    if !missing.is_empty() || needed.is_empty() {
        return Ok(json!({ "converted": 0, "needed": missing }));
    }
    let n = needed.len();
    s.edit("Convert equations", |d| {
        d.ensure_runtime()?;
        for b in d.text_mut()?.slides.iter_mut().flat_map(|s| &mut s.blocks) {
            if let Some(h) = legacy_display(b) {
                let tex = legacy_to_tex(h);
                if let Some(r) = cache.get(&(true, tex.clone())) {
                    b.html = Some(display_html(&tex, r));
                    b.tex = Some(tex);
                    b.display = Some(true);
                }
            } else {
                update_inlines(b, |h| {
                    replace_legacy(h, |e| cache.get(&(false, e.tex.clone())).map(|r| inline_html(&e.tex, r)))
                });
            }
        }
        d.touch_text();
        sync_katex(d)?;
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "converted": n, "needed": [] }))
}

#[derive(Serialize)]
struct Formula {
    slide: usize,
    block: usize,
    display: bool,
    inline: bool,
    tex: String,
}

fn equations(d: &DocState) -> Vec<Formula> {
    let mut out = Vec::new();
    let Some(t) = d.text.as_ref() else { return out };
    for (slide, sl) in t.slides.iter().enumerate() {
        for (block, b) in sl.blocks.iter().enumerate() {
            if let Some(tex) = &b.tex {
                out.push(Formula {
                    slide,
                    block,
                    display: b.display.unwrap_or(true),
                    inline: false,
                    tex: tex.clone(),
                });
            }
            for e in inline_fields(b).flat_map(inline_equations) {
                out.push(Formula { slide, block, display: false, inline: true, tex: e.tex });
            }
        }
    }
    out
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    Ok(
        json!({ "equations": equations(s.doc()?), "macros": s.doc()?.stage.as_ref().and_then(|st| st.macros.clone()) }),
    )
}

fn set_macros(s: &mut Session, p: &Value) -> Result<Value> {
    s.doc()?.check_stage()?;
    let raw = p.get("macros").ok_or_else(|| bad("deck.macros", "`macros` is an object or null"))?;
    let macros: Option<indexmap::IndexMap<String, String>> =
        serde::Deserialize::deserialize(raw).map_err(|_| bad("deck.macros", "each macro expands to a string"))?;
    let macros = macros.filter(|m| !m.is_empty());
    for k in macros.iter().flat_map(|m| m.keys()) {
        if !k.starts_with('\\') || k.len() < 2 {
            return Err(bad("deck.macros", format!("a macro name starts with a backslash, not {k}")));
        }
    }
    // Validate all distinct renders before changing the deck.
    let mut cache = std::collections::HashMap::new();
    for Formula { tex, display, .. } in equations(s.doc()?) {
        let key = render_key(display, &tex);
        if let std::collections::hash_map::Entry::Vacant(entry) = cache.entry(key) {
            let html = p["renders"][entry.key()].as_str();
            entry.insert(equation_html(html, &tex, "deck.macros")?);
        }
    }
    s.edit("Edit macros", |d| {
        d.stage_mut()?.macros = macros;
        for b in d.text_mut()?.slides.iter_mut().flat_map(|s| &mut s.blocks) {
            if let Some(tex) = &b.tex
                && let Some(h) = cache.get(&render_key(b.display.unwrap_or(true), tex))
            {
                b.html = Some(display_html(tex, h));
            }
            update_inlines(b, |h| {
                replace_inline(h, |tex| cache.get(&render_key(false, tex)).map(|r| inline_html(tex, r)))
            });
        }
        d.touch_text();
        sync_katex(d)?;
        Ok(())
    })?;
    s.push_request(Request::Reload);
    Ok(json!({ "equations": cache.len() }))
}

/// Borrow the markup in place. An empty display block still needs its stylesheet.
fn rendered(d: &DocState) -> Vec<&str> {
    let mut out = Vec::new();
    for b in d.text.iter().flat_map(|t| &t.slides).flat_map(|s| &s.blocks) {
        if b.tex.is_some() {
            out.push(b.html.as_deref().unwrap_or_default());
        }
        for h in inline_fields(b) {
            out.extend(inline_equations(h).into_iter().map(|e| &h[e.range]));
        }
    }
    out
}

pub(crate) fn has_equations(d: &DocState) -> bool {
    !rendered(d).is_empty()
}

/// Grow the stylesheet on edit. Defer pruning until save to avoid churn on undo.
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

pub(crate) fn prune_katex(d: &DocState, archive: &mut crate::archive::Archive) -> Result<()> {
    if d.text.is_none()
        || has_equations(d)
        || !d
            .member_str(lythos_web::katex::CSS_PATH)
            .is_some_and(|css| css.ends_with(".lys-tex .katex{font-size:1em}\n"))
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
