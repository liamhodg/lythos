//! Equations: inserting and editing them, converting the reference deck's
//! hand-written ones, deck macros, and keeping `katex.css` in the archive exactly while the deck
//! holds an equation.

use lythos_model::{
    Block, Kind, display_html, inline_equations, inline_html, is_legacy_equation, legacy_inlines, legacy_to_tex, patch_katex_link, replace_inline,
    replace_legacy, strip_active,
};
use serde_json::{Value, json};

use super::block::resolve_or_selection;
use super::layout::{current_slide, do_insert, edit_cards};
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
fn typeset(s: &Session, p: &Value, tex: &str, display: bool, cmd: &str) -> Result<String> {
    if let Some(h) = p.get("html").and_then(Value::as_str) {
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
        "<span class=\"lys-src\" style=\"display: inline-block; min-width: 4em; min-height: 1.4em; padding: 2px 8px; border: 1px dashed #b3301a; color: #b3301a; font: 0.6em monospace\">{esc}</span>"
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

fn insert_equation(s: &mut Session, p: &Value) -> Result<Value> {
    let slide = current_slide(s, p, "insert.equation")?;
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
    let (slide, block) = resolve_or_selection(s, p, "block.tex")?;
    let tex = str_of(p, "tex", "block.tex")?.to_owned();
    let from = super::block::block_of(s, slide, block)?;
    let display = p.get("display").and_then(Value::as_bool).or(from.display).unwrap_or(true);
    let convertible = from.kind() == Kind::Tex || (from.kind() == Kind::Html && from.html.as_deref().is_some_and(is_legacy_equation));
    if !convertible {
        return Err(bad("block.tex", "this block is not an equation"));
    }
    // A source that does not typeset is kept as it is, beside the last good render.
    let keep = p.get("keep_html").and_then(Value::as_bool).unwrap_or(false) && from.kind() == Kind::Tex;
    let inner = if keep { String::new() } else { typeset(s, p, &tex, display, "block.tex")? };
    let coalesce = p.get("coalesce").and_then(Value::as_bool).unwrap_or(false);
    let label = if from.kind() == Kind::Tex { "Edit equation" } else { "Convert equation" };
    let reload = s.edit(label, |d| {
        let installed = d.ensure_runtime()?;
        let b = &mut d.text_mut()?.slides[slide].blocks[block];
        b.tex = Some(tex.clone());
        b.display = Some(display);
        if !keep {
            let shown = if inner.trim().is_empty() { source_placeholder(&tex) } else { inner.clone() };
            b.html = Some(display_html(&tex, &shown));
        } else if !b.html.as_deref().is_some_and(|h| has_render(h) && !h.contains("lys-src")) {
            // Nothing was ever typeset here: show the source, so the block can still be clicked.
            b.html = Some(display_html(&tex, &source_placeholder(&tex)));
        }
        d.touch_text();
        // The stylesheet may need to come (first equation) or grow (a new font family).
        Ok(sync_katex(d)? || installed)
    })?;
    // A burst of keystrokes is one undo step: the step this edit pushed folds into the one before.
    if coalesce && let Ok(d) = s.doc_mut() {
        let n = d.history.undo.len();
        if n >= 2 && d.history.undo[n - 2].label == label {
            d.history.undo.pop();
        }
    }
    s.push_request(if reload { Request::Reload } else { Request::Block { slide, block } });
    Ok(json!({ "slide": slide, "block": block }))
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve_or_selection(s, p, "equation.convert")?;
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
    let needed = legacy_needed(s.doc()?);
    let renders = p.get("renders").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut cache: std::collections::HashMap<(bool, String), String> = std::collections::HashMap::new();
    let mut missing = Vec::new();
    for (display, tex) in &needed {
        let key = format!("{}|{tex}", if *display { "d" } else { "i" });
        match renders.get(&key).and_then(Value::as_str) {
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
    let macros: Option<indexmap::IndexMap<String, String>> = match p.get("macros") {
        Some(Value::Null) => None,
        Some(Value::Object(m)) => {
            let mut out = indexmap::IndexMap::new();
            for (k, v) in m {
                let v = v.as_str().ok_or_else(|| bad("deck.macros", "each macro expands to a string"))?;
                if !k.starts_with('\\') || k.len() < 2 {
                    return Err(bad("deck.macros", format!("a macro name starts with a backslash, not {k}")));
                }
                out.insert(k.clone(), v.to_owned());
            }
            Some(out).filter(|m: &indexmap::IndexMap<String, String>| !m.is_empty())
        }
        _ => return Err(bad("deck.macros", "`macros` is an object or null")),
    };
    let renders = p.get("renders").and_then(Value::as_object).cloned().unwrap_or_default();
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
        let html = match renders.get(&key).and_then(Value::as_str) {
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

/// The rendered HTML of every equation in the deck.
fn rendered(d: &DocState) -> Vec<String> {
    let mut out = Vec::new();
    let Some(t) = d.text.as_ref() else { return out };
    for sl in &t.slides {
        for b in &sl.blocks {
            if b.kind() == Kind::Tex
                && let Some(h) = &b.html
            {
                out.push(h.clone());
            }
            for h in [b.title.as_deref(), b.text.as_deref(), if b.kind() == Kind::Html { b.html.as_deref() } else { None }].into_iter().flatten() {
                for e in inline_equations(h) {
                    out.push(h[e.range].to_owned());
                }
            }
        }
    }
    out
}

/// Whether the deck holds any equation.
pub(crate) fn has_equations(d: &DocState) -> bool {
    !rendered(d).is_empty() || d.text.as_ref().is_some_and(|t| t.slides.iter().flat_map(|s| &s.blocks).any(|b| b.kind() == Kind::Tex))
}

/// Add or grow `katex.css` while the deck has equations. Returns true if the archive changed in a
/// way the page must reload for. Removal waits for [`prune_katex`] at save time, so an equation
/// that is deleted and then restored by undo does not churn the archive.
pub(crate) fn sync_katex(d: &mut DocState) -> Result<bool> {
    if !has_equations(d) {
        return Ok(false);
    }
    let html = rendered(d);
    let now = now_secs();
    let existing = d.archive.get(lythos_web::katex::CSS_PATH).map(|e| String::from_utf8_lossy(&e.bytes).into_owned());
    let mut changed = false;
    let stale = match &existing {
        None => true,
        Some(css) => html.iter().any(|h| lythos_web::katex::missing_families(css, h)),
    };
    if stale {
        let css = lythos_web::katex::stylesheet(html.iter().map(String::as_str));
        d.archive.set(lythos_web::katex::CSS_PATH, css.into_bytes(), now)?;
        changed = true;
    }
    if let Some(page) = d.archive.get("index.html").and_then(|e| String::from_utf8(e.bytes.to_vec()).ok())
        && let Some(new) = patch_katex_link(&page, true)
    {
        d.archive.set("index.html", new.into_bytes(), now)?;
        changed = true;
    }
    Ok(changed)
}

/// Remove `katex.css` and its link once the last equation is gone. Called when saving.
pub(crate) fn prune_katex(d: &mut DocState) -> Result<()> {
    if d.text.is_none()
        || has_equations(d)
        || !d.member_str(lythos_web::katex::CSS_PATH).is_some_and(|css| css.ends_with(".lys-tex .katex{font-size:1em}\n"))
    {
        return Ok(());
    }
    d.archive.remove(lythos_web::katex::CSS_PATH);
    if let Some(page) = d.archive.get("index.html").and_then(|e| String::from_utf8(e.bytes.to_vec()).ok())
        && let Some(new) = patch_katex_link(&page, false)
    {
        d.archive.set("index.html", new.into_bytes(), now_secs())?;
    }
    Ok(())
}
