//! Equations in the interface: the LaTeX panel with its status line, completion
//! and templates, typesetting through the stage page, inline maths, and macros.
//!
//! KaTeX runs in the stage page, so typesetting is a round trip over the bridge: `tex.render` out,
//! `tex.result` back. A formula that typesets cleanly goes to the engine as `block.tex` with the
//! HTML the page produced; one that does not changes nothing but the status line.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Color32, RichText, Stroke, TextFormat, vec2};
use lythos_model::Kind;
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::bridge::TexResult;
use crate::tex_commands::COMMANDS;
use crate::theme::{self, Tokens};
use crate::toast::Toast;

/// Height of the LaTeX panel when it opens.
pub const PANEL_HEIGHT: f32 = 180.0;

/// Typing within this long of the last typeset formula joins its undo step.
const BURST: Duration = Duration::from_secs(1);

/// What the status line says.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Pending,
    Ok { ms: f64 },
    Err { message: String, pos: Option<usize>, len: usize },
}

/// The formula being edited in the LaTeX panel.
#[derive(Clone, Debug)]
pub struct Latex {
    pub slide: usize,
    pub block: usize,
    pub source: String,
    pub status: Status,
    pub height: f32,
    /// The source last sent for typesetting.
    sent: String,
    /// The request waiting for its answer.
    in_flight: Option<u64>,
    /// When a clean render last reached the engine, so a burst of typing is one undo step.
    last_run: Option<Instant>,
    /// The source as it was before this frame's typing, for auto-closing brackets.
    prev: String,
    /// Where the caret was (character index).
    caret: usize,
    /// A selection to apply on the next frame.
    select: Option<(usize, usize)>,
    /// Take the keyboard on the next frame.
    focus: bool,
    /// Highlighted completion row.
    pick: usize,
    /// The source is a proposal from Convert: the block changes only when accepted.
    pub converting: bool,
    /// The newest source that typeset cleanly, with its HTML (used by Accept).
    clean: Option<(String, String)>,
}

impl Latex {
    /// True when the source on screen is the one last typeset and nothing is waiting on the page.
    pub fn settled(&self) -> bool {
        self.in_flight.is_none() && self.source == self.sent
    }

    fn new(slide: usize, block: usize, source: String, sent: String, converting: bool) -> Self {
        Latex {
            slide,
            block,
            prev: source.clone(),
            source,
            status: Status::Idle,
            height: PANEL_HEIGHT,
            sent,
            in_flight: None,
            last_run: None,
            caret: 0,
            select: None,
            focus: true,
            pick: 0,
            converting,
            clean: None,
        }
    }
}

/// What an answer from the page is for.
#[derive(Clone, Debug)]
pub enum Job {
    /// The LaTeX panel's current source.
    Panel(String),
    /// One distinct formula of a macro change; the key is `d|tex` or `i|tex`.
    Macro(String),
    /// Inline maths from the popover, or from typing `$…$` (`back` characters to replace).
    Inline { tex: String, back: usize },
    /// A formula in the text typed into the Content field, to be typeset before it is saved.
    Content(String),
}

/// A macro change waiting for every formula to be typeset again.
#[derive(Clone, Debug)]
pub struct MacroJob {
    pub macros: Value,
    /// Converting the deck's hand-written formulas rather than changing macros.
    pub convert: bool,
    todo: Vec<(bool, String)>,
    done: serde_json::Map<String, Value>,
    waiting: Option<u64>,
}

/// Text from the Content field waiting for its formulas to be typeset.
#[derive(Clone, Debug)]
pub struct ContentJob {
    slide: usize,
    block: usize,
    cmd: &'static str,
    parts: Vec<Part>,
    renders: HashMap<String, String>,
    waiting: usize,
}

/// A piece of what was typed: text, or a `$formula$`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Tex(String),
}

/// The text of a block as the Content field shows it: each inline equation as `$source$`, not
/// as the markup that draws it.
pub fn to_source(html: &str) -> String {
    lythos_model::replace_inline(html, |tex| Some(format!("${tex}$")))
}

/// Split typed text into text and `$formulas$`. A formula is `$` then something that neither
/// starts nor ends with a space, then `$`: so "costs $5 or $6" stays text.
pub fn split_dollars(text: &str) -> Vec<Part> {
    let chars: Vec<char> = text.chars().collect();
    let (mut parts, mut cur, mut i) = (Vec::new(), String::new(), 0);
    while i < chars.len() {
        if chars[i] == '$'
            && let Some(close) = (i + 1..chars.len()).find(|&j| chars[j] == '$')
        {
            let inner: String = chars[i + 1..close].iter().collect();
            if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') && !inner.contains('\n') {
                if !cur.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut cur)));
                }
                parts.push(Part::Tex(inner));
                i = close + 1;
                continue;
            }
        }
        cur.push(chars[i]);
        i += 1;
    }
    if !cur.is_empty() {
        parts.push(Part::Text(cur));
    }
    parts
}

/// The small editor for inline maths in Text edit.
#[derive(Clone, Debug, Default)]
pub struct Popover {
    pub source: String,
    pub error: Option<String>,
}

/// Everything the equation features keep between frames.
#[derive(Default)]
pub struct EqState {
    pub latex: Option<Latex>,
    pub jobs: HashMap<u64, Job>,
    next: u64,
    pub macro_job: Option<MacroJob>,
    pub content_job: Option<ContentJob>,
    pub popover: Option<Popover>,
    /// The panel opened on the press of a double-click: the release that follows is not a click on the stage.
    pub swallow_click: bool,
    /// The Macros dialog's text, one `\name = expansion` per line.
    pub macros_text: Option<String>,
}

fn is_display(app: &LythosApp, slide: usize, block: usize) -> bool {
    app.session.block(slide, block).and_then(|b| b.display).unwrap_or(true)
}

fn macros_json(app: &LythosApp) -> Value {
    let m = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.macros.clone());
    serde_json::to_value(m.unwrap_or_default()).unwrap_or(Value::Null)
}

impl LythosApp {
    /// Ask the stage page to typeset `tex`; the answer arrives as a `tex.result`.
    fn tex_request(&mut self, job: Job, tex: &str, display: bool) -> Option<u64> {
        let (_, page) = self.live?;
        self.eq.next += 1;
        let id = self.eq.next;
        let msg = json!({ "op": "tex.render", "id": id, "tex": tex, "display": display, "macros": macros_json(self) });
        self.stage.send(page, &msg);
        self.eq.jobs.insert(id, job);
        Some(id)
    }

    /// Open the LaTeX panel on an equation block, with the block's own source.
    pub fn open_latex(&mut self, slide: usize, block: usize) {
        if self.edits_locked() {
            return;
        }
        self.close_latex();
        let Some(b) = self.session.block(slide, block) else {
            return;
        };
        let src = b.tex.clone().unwrap_or_default();
        self.eq.latex = Some(Latex::new(slide, block, src.clone(), src, false));
        self.run("select.set", json!({ "targets": [{ "kind": "block", "slide": slide, "block": block }] }));
    }

    /// Insert > Equation: a display equation after the selected block, with the panel open.
    pub fn insert_equation(&mut self) {
        if let Some(r) = self.run("insert.equation", json!({}))
            && let (Some(slide), Some(block)) = (r["slide"].as_u64(), r["block"].as_u64())
        {
            self.open_latex(slide as usize, block as usize);
        }
    }

    /// Convert on a hand-written equation: the proposed LaTeX opens in the panel, and the block
    /// changes only when the user accepts.
    pub fn convert_equation(&mut self, slide: usize, block: usize) {
        let Some(r) = self.run("equation.convert", json!({ "target": { "slide": slide, "block": block } })) else { return };
        let tex = r["tex"].as_str().unwrap_or("").to_owned();
        self.close_latex();
        self.eq.latex = Some(Latex::new(slide, block, tex, String::new(), true));
    }

    /// Accept a Convert proposal: the block becomes an equation.
    pub fn accept_conversion(&mut self) {
        let Some(l) = self.eq.latex.as_ref() else { return };
        let Some((tex, html)) = l.clean.clone().filter(|(t, _)| *t == l.source) else {
            self.toast = Some(Toast::error("The LaTeX does not typeset yet."));
            return;
        };
        let (slide, block) = (l.slide, l.block);
        self.run("block.tex", json!({ "target": { "slide": slide, "block": block }, "tex": tex, "html": html, "display": true }));
        self.eq.latex = None;
    }

    /// Done: leave the panel. A source in error stays in the block beside its last good render.
    pub fn close_latex(&mut self) {
        let Some(l) = self.eq.latex.take() else { return };
        if l.converting {
            return;
        }
        let stored = self.session.block(l.slide, l.block).and_then(|b| b.tex.clone());
        if matches!(l.status, Status::Err { .. }) && stored.as_deref() != Some(l.source.as_str()) {
            self.run("block.tex", json!({ "target": { "slide": l.slide, "block": l.block }, "tex": l.source, "keep_html": true, "coalesce": true }));
        }
    }

    /// Copy LaTeX: the source of the selected equation, as plain text.
    pub fn copy_latex(&mut self, ctx: &egui::Context) {
        let src = match (&self.eq.latex, crate::format::text_target(self)) {
            (Some(l), _) => Some(l.source.clone()),
            (None, Some(t)) => self.session.block(t.slide, t.block).and_then(|b| b.tex.clone()),
            _ => None,
        };
        match src {
            Some(s) => {
                ctx.copy_text(s);
                self.toast = Some(Toast::info("LaTeX copied."));
            }
            None => self.toast = Some(Toast::info("Select an equation first.")),
        }
    }

    /// Per-frame equation work: send the panel's source for typesetting when it changed.
    pub fn equation_pump(&mut self) {
        let Some(l) = self.eq.latex.as_ref() else { return };
        if l.in_flight.is_some() || l.source == l.sent {
            return;
        }
        let (slide, block, src) = (l.slide, l.block, l.source.clone());
        let display = is_display(self, slide, block);
        let id = self.tex_request(Job::Panel(src.clone()), &src, display);
        if let Some(l) = self.eq.latex.as_mut() {
            l.sent = src;
            l.in_flight = id;
            if id.is_some() {
                l.status = Status::Pending;
            }
        }
    }

    /// The page's answer to a typesetting request.
    pub fn on_tex_result(&mut self, r: TexResult) {
        let Some(job) = self.eq.jobs.remove(&r.id) else { return };
        match job {
            Job::Panel(src) => self.panel_result(&src, r),
            Job::Macro(key) => self.macro_result(&key, r),
            Job::Inline { tex, back } => self.inline_result(&tex, back, r),
            Job::Content(tex) => self.content_result(&tex, r),
        }
    }

    fn panel_result(&mut self, src: &str, r: TexResult) {
        let Some(l) = self.eq.latex.as_mut() else { return };
        if l.in_flight == Some(r.id) {
            l.in_flight = None;
        }
        if l.source != src {
            // Typed on since: the pump asks again for the newer source.
            return;
        }
        match r.outcome {
            Ok(html) => {
                l.status = Status::Ok { ms: r.ms };
                l.clean = Some((src.to_owned(), html.clone()));
                if l.converting {
                    return;
                }
                let coalesce = l.last_run.is_some_and(|t| t.elapsed() < BURST);
                l.last_run = Some(Instant::now());
                let target = json!({ "slide": l.slide, "block": l.block });
                self.run("block.tex", json!({ "target": target, "tex": src, "html": html, "coalesce": coalesce }));
            }
            Err(message) => l.status = Status::Err { message, pos: r.pos, len: r.len },
        }
    }

    fn inline_result(&mut self, tex: &str, back: usize, r: TexResult) {
        let Some((_, page)) = self.live else { return };
        match r.outcome {
            Ok(html) => {
                // The typed `$tex$` stays a step of its own: undo once restores the literal text.
                if !self.commit_burst() {
                    return;
                }
                let markup = lythos_model::inline_html(tex, &html);
                self.stage.send(page, &json!({ "op": "edit.insertHtml", "html": markup, "back": back }));
                self.eq.popover = None;
            }
            Err(message) => {
                if let Some(p) = self.eq.popover.as_mut() {
                    p.error = Some(message);
                }
            }
        }
    }

    /// `$source$` was typed in Text edit.
    pub fn on_dollar(&mut self, tex: String, back: usize) {
        if self.editing.is_none() {
            return;
        }
        // The literal text is committed first, so it is its own undo step.
        if !self.commit_burst() {
            return;
        }
        self.tex_request(Job::Inline { tex: tex.clone(), back }, &tex, false);
    }

    /// Ctrl/Cmd+M in Text edit: a small editor for inline maths at the caret.
    pub fn open_inline_popover(&mut self) {
        if self.edits_locked() {
            return;
        }
        if self.editing.as_ref().is_some_and(|e| matches!(e.kind, Kind::Title | Kind::Text | Kind::Html)) {
            self.eq.popover = Some(Popover::default());
        }
    }

    /// The popover's Enter: typeset and insert at the caret.
    pub fn commit_inline_popover(&mut self) {
        let Some(p) = self.eq.popover.as_ref() else { return };
        let tex = p.source.clone();
        if tex.trim().is_empty() {
            self.eq.popover = None;
            return;
        }
        self.tex_request(Job::Inline { tex, back: 0 }, &p.source.clone(), false);
    }

    // ------------------------------------------------------------ macros

    /// The Content field was changed: formulas written as `$…$` are typeset first, then the text
    /// is saved as one change. Text without any is saved at once.
    pub fn commit_content(&mut self, slide: usize, block: usize, kind: Kind, source: &str) {
        let cmd = if kind == Kind::Html { "block.html" } else { "block.text" };
        let parts = split_dollars(source);
        if !parts.iter().any(|p| matches!(p, Part::Tex(_))) {
            self.run(cmd, json!({ "target": { "slide": slide, "block": block }, "html": source }));
            return;
        }
        // What the block already draws is reused; only new formulas go to the page.
        let current = self.session.block(slide, block).cloned().unwrap_or_default();
        let html = match kind {
            Kind::Title => current.title,
            Kind::Tag => current.tag,
            Kind::Html => current.html,
            _ => current.text,
        }
        .unwrap_or_default();
        let mut renders = HashMap::new();
        for e in lythos_model::inline_equations(&html) {
            let span = &html[e.range.clone()];
            if let (Some(a), Some(b)) = (span.find('>'), span.rfind("</span>")) {
                renders.insert(e.tex, span[a + 1..b].to_owned());
            }
        }
        let mut job = ContentJob { slide, block, cmd, parts, renders, waiting: 0 };
        let mut todo: Vec<String> = Vec::new();
        for p in &job.parts {
            if let Part::Tex(t) = p
                && !job.renders.contains_key(t)
                && !todo.contains(t)
            {
                todo.push(t.clone());
            }
        }
        for t in &todo {
            if self.tex_request(Job::Content(t.clone()), t, false).is_some() {
                job.waiting += 1;
            }
        }
        if job.waiting == 0 && !todo.is_empty() {
            self.toast = Some(Toast::error("The stage is not running, so the formulas cannot be typeset."));
            return;
        }
        self.eq.content_job = Some(job);
        self.content_finish();
    }

    fn content_result(&mut self, tex: &str, r: TexResult) {
        let Some(job) = self.eq.content_job.as_mut() else { return };
        job.waiting = job.waiting.saturating_sub(1);
        match r.outcome {
            Ok(html) => {
                job.renders.insert(tex.to_owned(), html);
                self.content_finish();
            }
            Err(message) => {
                self.eq.content_job = None;
                self.toast = Some(Toast::error(format!("“{tex}” does not typeset: {message}. Nothing was changed.")));
            }
        }
    }

    /// When every formula has its picture: build the block's markup and save it.
    fn content_finish(&mut self) {
        let Some(job) = self.eq.content_job.as_ref() else { return };
        if job.waiting > 0 {
            return;
        }
        let Some(job) = self.eq.content_job.take() else { return };
        let html: String = job
            .parts
            .iter()
            .map(|p| match p {
                Part::Text(t) => t.clone(),
                Part::Tex(t) => lythos_model::inline_html(t, job.renders.get(t).map_or("", String::as_str)),
            })
            .collect();
        self.run(job.cmd, json!({ "target": { "slide": job.slide, "block": job.block }, "html": html }));
    }

    /// Apply new macros: every distinct formula is typeset again, then one command changes them
    /// all as one undo step.
    pub fn apply_macros(&mut self, text: &str) {
        let mut macros = serde_json::Map::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some((name, body)) = line.split_once('=') else {
                self.toast = Some(Toast::error(format!("A macro is written \\name = expansion, not “{line}”.")));
                return;
            };
            macros.insert(name.trim().to_owned(), Value::String(body.trim().to_owned()));
        }
        let Some(r) = self.run("inspect.equations", json!({})) else { return };
        let mut todo: Vec<(bool, String)> = Vec::new();
        for e in r["equations"].as_array().cloned().unwrap_or_default() {
            let item = (e["display"].as_bool().unwrap_or(false), e["tex"].as_str().unwrap_or("").to_owned());
            if !item.1.trim().is_empty() && !todo.contains(&item) {
                todo.push(item);
            }
        }
        let macros = if macros.is_empty() { Value::Null } else { Value::Object(macros) };
        self.eq.macro_job = Some(MacroJob { macros, convert: false, todo, done: serde_json::Map::new(), waiting: None });
        self.macro_step();
    }

    fn macro_step(&mut self) {
        let Some(mut job) = self.eq.macro_job.take() else { return };
        if job.waiting.is_some() {
            self.eq.macro_job = Some(job);
            return;
        }
        // The new macros apply to the render, so the page gets them with each request.
        if let Some((display, tex)) = job.todo.last().cloned() {
            let key = format!("{}|{tex}", if display { "d" } else { "i" });
            let (_, page) = match self.live {
                Some(l) => l,
                None => return,
            };
            self.eq.next += 1;
            let id = self.eq.next;
            self.stage.send(page, &json!({ "op": "tex.render", "id": id, "tex": tex, "display": display, "macros": job.macros.clone() }));
            self.eq.jobs.insert(id, Job::Macro(key));
            job.waiting = Some(id);
            self.eq.macro_job = Some(job);
            return;
        }
        if job.convert {
            if let Some(r) = self.run("equation.convert_all", json!({ "renders": job.done })) {
                let n = r["converted"].as_u64().unwrap_or(0);
                self.toast = Some(Toast::info(format!("{n} equation{} converted to LaTeX.", if n == 1 { "" } else { "s" })));
            }
            return;
        }
        self.run("deck.macros", json!({ "macros": job.macros, "renders": job.done }));
    }

    /// Replace every hand-written formula in the deck with a native equation (one undo step).
    pub fn convert_all_equations(&mut self) {
        let Some(r) = self.run("equation.convert_all", json!({})) else { return };
        let todo: Vec<(bool, String)> = r["needed"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|e| (e["display"].as_bool().unwrap_or(false), e["tex"].as_str().unwrap_or("").to_owned()))
            .collect();
        if todo.is_empty() {
            self.toast = Some(Toast::info("There are no hand-written equations to convert."));
            return;
        }
        let macros = macros_json(self);
        self.eq.macro_job = Some(MacroJob { macros, convert: true, todo, done: serde_json::Map::new(), waiting: None });
        self.macro_step();
    }

    fn macro_result(&mut self, key: &str, r: TexResult) {
        let Some(job) = self.eq.macro_job.as_mut() else { return };
        job.waiting = None;
        match r.outcome {
            Ok(html) => {
                job.todo.pop();
                job.done.insert(key.to_owned(), Value::String(html));
                self.macro_step();
            }
            Err(message) => {
                self.eq.macro_job = None;
                self.toast =
                    Some(Toast::error(format!("“{}” does not typeset: {message}. Nothing was changed.", key.split_once('|').map_or(key, |x| x.1))));
            }
        }
    }
}

// ---------------------------------------------------------------- the source editor

/// The word being typed after a backslash at `caret`, and where it starts.
fn command_prefix(src: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = src.chars().collect();
    let end = caret.min(chars.len());
    let mut start = end;
    while start > 0 && chars[start - 1].is_ascii_alphabetic() {
        start -= 1;
    }
    (start > 0 && chars[start - 1] == '\\').then(|| (start - 1, chars[start..end].iter().collect()))
}

/// Control words that start with `prefix`, shortest first.
fn completions(prefix: &str) -> Vec<(&'static str, &'static str)> {
    let want = format!("\\{prefix}");
    let mut v: Vec<(&str, &str)> = COMMANDS.iter().copied().filter(|(n, _)| n.starts_with(&want) && n.len() > want.len()).collect();
    v.sort_by_key(|(n, _)| (n.len(), *n));
    v.truncate(8);
    v
}

fn partner(c: char) -> Option<char> {
    match c {
        '{' => Some('}'),
        '(' => Some(')'),
        '[' => Some(']'),
        _ => None,
    }
}

/// After one character was typed at `at`: the closing partner to add, if any. `\left(` gets
/// ` \right)`.
fn auto_close(prev: &str, now: &str) -> Option<(usize, String)> {
    let (p, n): (Vec<char>, Vec<char>) = (prev.chars().collect(), now.chars().collect());
    if n.len() != p.len() + 1 {
        return None;
    }
    let at = (0..n.len()).find(|&i| p.get(i) != n.get(i))?;
    let typed = n[at];
    if n[..at] != p[..at] || n[at + 1..] != p[at..] {
        return None;
    }
    let before: String = n[..at].iter().collect();
    if before.ends_with("\\left") && matches!(typed, '(' | '[' | '|') {
        let close = partner(typed).unwrap_or('|');
        return Some((at + 1, format!(" \\right{close}")));
    }
    // A brace is closed unless the next character already closes something.
    let next = n.get(at + 1).copied();
    partner(typed).filter(|_| next.is_none_or(|c| c.is_whitespace() || matches!(c, '}' | ')' | ']'))).map(|c| (at + 1, c.to_string()))
}

/// The partner of the bracket next to `caret`, as a character index.
fn matching(src: &str, caret: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = src.chars().collect();
    let at = [caret.checked_sub(1), Some(caret)].into_iter().flatten().find(|&i| chars.get(i).is_some_and(|c| "{}()[]".contains(*c)))?;
    let c = chars[at];
    let (open, close, dir): (char, char, isize) = match c {
        '{' => ('{', '}', 1),
        '(' => ('(', ')', 1),
        '[' => ('[', ']', 1),
        '}' => ('}', '{', -1),
        ')' => (')', '(', -1),
        _ => (']', '[', -1),
    };
    let mut depth = 0i32;
    let mut i = at as isize;
    while i >= 0 && (i as usize) < chars.len() {
        let ch = chars[i as usize];
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some((at, i as usize));
            }
        }
        i += dir;
    }
    None
}

/// Syntax colours: commands in the accent, braces dim, errors underlined.
fn highlight(src: &str, tk: &Tokens, err: Option<(usize, usize)>, pair: Option<(usize, usize)>, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = egui::FontId::monospace(size);
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let colour = if c == '\\' {
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i == start + 1 && i < chars.len() {
                i += 1;
            }
            tk.accent
        } else {
            i += 1;
            if "{}()[]".contains(c) { tk.text_faint } else { tk.text }
        };
        let in_err = err.is_some_and(|(a, b)| start < b && i > a);
        let matched = pair.is_some_and(|(a, b)| start == a || start == b);
        let mut f = TextFormat { font_id: font.clone(), color: colour, ..Default::default() };
        if in_err {
            f.underline = Stroke::new(1.5, Color32::from_rgb(0xD6, 0x39, 0x31));
        }
        if matched {
            f.background = tk.selected;
        }
        job.append(&chars[start..i].iter().collect::<String>(), 0.0, f);
    }
    job
}

/// The error's character range in the source, widened to a visible length.
fn err_range(status: &Status, len: usize) -> Option<(usize, usize)> {
    match status {
        Status::Err { pos: Some(p), len: l, .. } => Some((*p, (*p + (*l).max(1)).min(len.max(*p + 1)))),
        _ => None,
    }
}

/// The message with KaTeX's own prefix removed and a readable position.
pub fn error_line(status: &Status) -> String {
    match status {
        Status::Err { message, pos, .. } => {
            let m = message.strip_prefix("KaTeX parse error: ").unwrap_or(message);
            // KaTeX appends “ at position N: <context>”; the panel shows N on its own.
            let base = m.split(" at position ").next().unwrap_or(m);
            match pos {
                Some(p) => format!("{base}, at {}", p + 1),
                None => base.to_owned(),
            }
        }
        Status::Ok { ms } => format!("Typeset in {} ms", ms.round().max(1.0)),
        Status::Pending => "Typesetting…".to_owned(),
        Status::Idle => "Type LaTeX; it typesets as you go.".to_owned(),
    }
}

/// Insert `text` at the caret of the panel, selecting the first `\square` placeholder in it.
pub fn insert_template(app: &mut LythosApp, text: &str) {
    let Some(l) = app.eq.latex.as_mut() else { return };
    let chars: Vec<char> = l.source.chars().collect();
    let (a, b) = l.select.take().unwrap_or((l.caret, l.caret));
    let at = a.min(b).min(chars.len());
    let end = a.max(b).min(chars.len());
    let mut out: String = chars[..at].iter().collect();
    out.push_str(text);
    out.extend(&chars[end..]);
    let first = text.find("\\square").map(|byte| text[..byte].chars().count());
    l.select = Some(first.map_or((at + text.chars().count(), at + text.chars().count()), |f| (at + f, at + f + "\\square".len())));
    l.source = out;
    l.prev = l.source.clone();
    l.focus = true;
}

/// Tab: select the next `\square` after the caret, wrapping around.
fn next_placeholder(src: &str, caret: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = src.chars().collect();
    let hay: String = chars.iter().collect();
    let positions: Vec<usize> = hay.match_indices("\\square").map(|(b, _)| hay[..b].chars().count()).collect();
    let next = positions.iter().copied().find(|&p| p >= caret).or_else(|| positions.first().copied())?;
    Some((next, next + "\\square".len()))
}

/// The LaTeX panel as a bottom overlay (180 px), for fullscreen where nothing is docked.
pub fn overlay(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    egui::Area::new(egui::Id::unique("lythos-latex-overlay"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ctx.content_rect().width() - 24.0);
                ui.set_height(PANEL_HEIGHT);
                panel_body(app, ui, tk);
            });
        });
}

/// The LaTeX panel, in place of the bottom strip.
pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(height) = app.eq.latex.as_ref().map(|l| l.height) else { return };
    egui::Panel::bottom("lythos-latex")
        .default_size(height)
        .size_range(120.0..=420.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(12, 8)))
        .show(ui, |ui| panel_body(app, ui, tk));
}

/// The panel: a title line with the status at its right, the editor on the left, the last good
/// render and the Revert and Done buttons on the right.
fn panel_body(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some((slide, block, converting, status)) = app.eq.latex.as_ref().map(|l| (l.slide, l.block, l.converting, l.status.clone())) else { return };
    let mut title = egui::Id::unique("latex-title");
    ui.horizontal(|ui| {
        title = ui.label(RichText::new("LaTeX").font(theme::bold(12.0)).color(tk.text)).id;
        let what = if converting {
            "converted from hand-written markup · review, then accept".to_owned()
        } else {
            format!("display equation · slide {}, block {}", slide + 1, block + 1)
        };
        ui.label(RichText::new(what).font(theme::font(11.0)).color(tk.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let colour = if matches!(status, Status::Err { .. }) { Color32::from_rgb(0xB3, 0x30, 0x1A) } else { tk.text_dim };
            ui.label(RichText::new(error_line(&status)).font(theme::font(12.0)).color(colour));
        });
    });
    ui.add_space(4.0);
    let side = 270.0;
    let main_w = (ui.max_rect().width() - side - 14.0).max(200.0);
    let h = ui.available_height().max(100.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(main_w, h), |ui| {
            ui.set_width(main_w);
            // A column: the completion chips go under the editor, not beside it.
            ui.vertical(|ui| panel_editor(app, ui, tk, title));
        });
        ui.add_space(8.0);
        ui.allocate_ui(vec2(side, h), |ui| {
            ui.set_width(side);
            render_column(app, ui, tk);
        });
    });
}

/// "Last good render": the equation as the stage draws it, cut from the stage's frame.
fn render_column(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some((slide, block, converting)) = app.eq.latex.as_ref().map(|l| (l.slide, l.block, l.converting)) else { return };
    let clean = app.eq.latex.as_ref().is_some_and(|l| l.clean.as_ref().is_some_and(|(t, _)| *t == l.source));
    ui.label(RichText::new("Last good render").font(theme::font(11.0)).color(tk.text_dim));
    let crop = app.session.active().and_then(|d| {
        let r = crate::bridge::rect_of(&d.live.rects, &lythos_engine::Target::Block { slide, block })?;
        let size = app.live_size_now(d);
        let tex = app.tex_ref()?;
        let (w, h) = (f64::from(size.w), f64::from(size.h));
        let uv =
            egui::Rect::from_min_max(egui::pos2((r.x / w) as f32, (r.y / h) as f32), egui::pos2(((r.x + r.w) / w) as f32, ((r.y + r.h) / h) as f32));
        Some((tex, uv, (r.w / r.h.max(1.0)) as f32))
    });
    let box_w = ui.available_width();
    let (frame, _) = ui.allocate_exact_size(vec2(box_w, 62.0), egui::Sense::hover());
    ui.painter().rect(frame, 6.0, Color32::from_rgb(0xF4, 0xEC, 0xDC), egui::Stroke::new(1.0, tk.card_border), egui::StrokeKind::Inside);
    match crop {
        Some((tex, uv, aspect)) => {
            let max = frame.shrink2(vec2(8.0, 6.0));
            let (w, h) =
                if max.width() / max.height() > aspect { (max.height() * aspect, max.height()) } else { (max.width(), max.width() / aspect) };
            ui.painter().image(tex, egui::Rect::from_center_size(frame.center(), vec2(w, h)), uv, Color32::WHITE);
        }
        None => {
            ui.painter().text(frame.center(), egui::Align2::CENTER_CENTER, "shown on the stage", theme::font(11.0), tk.text_faint);
        }
    }
    ui.add_space(2.0);
    let (mut done, mut revert, mut accept) = (false, false, false);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if converting {
                accept = ui
                    .add_enabled(
                        clean,
                        egui::Button::new(RichText::new("Accept").color(tk.accent_text).font(theme::bold(13.0)))
                            .fill(tk.accent)
                            .min_size(vec2(64.0, 24.0)),
                    )
                    .clicked();
            } else {
                done = ui
                    .add(
                        egui::Button::new(RichText::new("Done").color(tk.accent_text).font(theme::bold(13.0)))
                            .fill(tk.accent)
                            .min_size(vec2(64.0, 24.0)),
                    )
                    .on_hover_text("Escape, or click the stage")
                    .clicked();
            }
            revert = ui.add(egui::Button::new("Revert").min_size(vec2(64.0, 24.0))).clicked();
        });
    });
    if revert {
        let stored = if converting { String::new() } else { app.session.block(slide, block).and_then(|b| b.tex.clone()).unwrap_or_default() };
        if let Some(l) = app.eq.latex.as_mut() {
            l.source = stored.clone();
            l.prev = stored;
            l.status = Status::Idle;
            l.sent = String::new();
        }
    }
    if accept {
        app.accept_conversion();
    } else if done {
        app.close_latex();
    }
}

fn panel_editor(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, title: egui::Id) {
    let Some(mut l) = app.eq.latex.take() else { return };
    let id = egui::Id::unique("lythos-latex-source");
    let ctx = ui.ctx().clone();
    // The caret and any selection we were asked to apply.
    if let Some((a, b)) = l.select.take() {
        let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        st.store(&ctx, id);
    }
    let prefix = command_prefix(&l.source, l.caret);
    let comps = prefix.as_ref().map(|(_, p)| completions(p)).unwrap_or_default();
    let focused = ctx.memory(|m| m.has_focus(id));
    // Keys the editor must not see: completion navigation and Tab between placeholders.
    let (mut accept, mut tab_next) = (false, false);
    if focused {
        ctx.input_mut(|i| {
            if !comps.is_empty() {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                    l.pick = (l.pick + 1) % comps.len();
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                    l.pick = (l.pick + comps.len() - 1) % comps.len();
                }
                accept = i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            } else {
                tab_next = i.consume_key(egui::Modifiers::NONE, egui::Key::Tab);
            }
        });
    }
    let err = err_range(&l.status, l.source.chars().count());
    let pair = matching(&l.source, l.caret);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = highlight(text.as_str(), tk, err, pair, 14.0);
        job.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let avail = ui.available_height() - 32.0;
    let out = egui::ScrollArea::vertical()
        .max_height(avail.max(40.0))
        .show(ui, |ui| {
            egui::TextEdit::multiline(&mut l.source)
                .id(id)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(3)
                .layouter(&mut layouter)
                .hint_text("Type LaTeX, e.g. f(x) = \\int_0^\\infty e^{-tx}\\,dt")
                .show(ui)
        })
        .inner;
    egui::Response::clone(&out.response).labelled_by(title);
    if l.focus {
        out.response.request_focus();
        l.focus = false;
    }
    l.caret = out.cursor_range.map_or(l.caret, |c| c.primary.index.into());
    let mut state = out.state.clone();
    // Completion accepted, or a bracket closed for the user, or Tab to the next placeholder.
    if accept && let (Some((from, _)), Some((name, _))) = (prefix.as_ref(), comps.get(l.pick)) {
        let chars: Vec<char> = l.source.chars().collect();
        let mut s: String = chars[..*from].iter().collect();
        s.push_str(name);
        s.extend(&chars[l.caret.min(chars.len())..]);
        l.caret = from + name.chars().count();
        l.source = s;
        l.prev = l.source.clone();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(l.caret))));
        state.store(&ctx, id);
        l.pick = 0;
    } else if out.response.changed() {
        if let Some((at, close)) = auto_close(&l.prev, &l.source) {
            let chars: Vec<char> = l.source.chars().collect();
            let mut s: String = chars[..at].iter().collect();
            s.push_str(&close);
            s.extend(&chars[at..]);
            l.source = s;
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
            state.store(&ctx, id);
            l.caret = at;
        }
        l.prev = l.source.clone();
        l.pick = 0;
    } else if tab_next && let Some((a, b)) = next_placeholder(&l.source, l.caret) {
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        state.store(&ctx, id);
    }
    // The row's place is kept whether or not there is anything to show, so the panel never changes height.
    ui.allocate_ui(vec2(ui.available_width(), 24.0), |ui| {
        ui.set_min_height(24.0);
        if !comps.is_empty() && focused {
            completion_row(ui, tk, &comps, l.pick);
        }
    });
    let escape = focused && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    app.eq.latex = Some(l);
    if escape {
        app.close_latex();
    }
}

fn completion_row(ui: &mut egui::Ui, tk: &Tokens, comps: &[(&str, &str)], pick: usize) {
    ui.horizontal_wrapped(|ui| {
        for (i, (name, glyph)) in comps.iter().enumerate() {
            let label = if glyph.is_empty() { (*name).to_owned() } else { format!("{glyph}  {name}") };
            let t = RichText::new(label).font(egui::FontId::monospace(12.0)).color(if i == pick { tk.accent_text } else { tk.text });
            let b = egui::Button::new(t).fill(if i == pick { tk.accent } else { tk.card }).min_size(vec2(0.0, 20.0));
            ui.add(b);
        }
        ui.label(RichText::new("Tab or Enter accepts").font(theme::font(11.0)).color(tk.text_faint));
    });
}

// ---------------------------------------------------------------- the Equation tab

/// Structures the ribbon inserts: label, LaTeX with `\square` placeholders.
pub const STRUCTURES: [(&str, &str); 10] = [
    ("Fraction", "\\frac{\\square}{\\square}"),
    ("Superscript", "^{\\square}"),
    ("Subscript", "_{\\square}"),
    ("Root", "\\sqrt{\\square}"),
    ("Sum", "\\sum_{\\square}^{\\square}"),
    ("Integral", "\\int_{\\square}^{\\square}"),
    ("Limit", "\\lim_{\\square\\to\\square}"),
    ("Brackets", "\\left(\\square\\right)"),
    ("Matrix", "\\begin{pmatrix}\\square & \\square \\\\ \\square & \\square\\end{pmatrix}"),
    ("Cases", "\\begin{cases}\\square & \\square \\\\ \\square & \\square\\end{cases}"),
];

/// Symbols the gallery offers, by group.
pub const SYMBOLS: [(&str, &[&str]); 4] = [
    (
        "Greek",
        &[
            "\\alpha",
            "\\beta",
            "\\gamma",
            "\\delta",
            "\\varepsilon",
            "\\zeta",
            "\\eta",
            "\\theta",
            "\\lambda",
            "\\mu",
            "\\nu",
            "\\xi",
            "\\pi",
            "\\rho",
            "\\sigma",
            "\\tau",
            "\\varphi",
            "\\chi",
            "\\psi",
            "\\omega",
            "\\Gamma",
            "\\Delta",
            "\\Theta",
            "\\Lambda",
            "\\Pi",
            "\\Sigma",
            "\\Omega",
        ],
    ),
    (
        "Operators",
        &[
            "\\pm",
            "\\times",
            "\\cdot",
            "\\div",
            "\\partial",
            "\\nabla",
            "\\infty",
            "\\sum",
            "\\prod",
            "\\int",
            "\\oint",
            "\\sqrt{}",
            "\\circ",
            "\\otimes",
            "\\oplus",
        ],
    ),
    (
        "Relations",
        &[
            "\\le",
            "\\ge",
            "\\ne",
            "\\approx",
            "\\sim",
            "\\simeq",
            "\\equiv",
            "\\propto",
            "\\ll",
            "\\gg",
            "\\in",
            "\\subset",
            "\\subseteq",
            "\\forall",
            "\\exists",
        ],
    ),
    (
        "Arrows",
        &["\\to", "\\leftarrow", "\\Rightarrow", "\\Leftarrow", "\\leftrightarrow", "\\Leftrightarrow", "\\mapsto", "\\uparrow", "\\downarrow"],
    ),
];

fn glyph_of(cmd: &str) -> &'static str {
    COMMANDS.iter().find(|(n, _)| *n == cmd).map_or("", |(_, g)| *g)
}

/// The block the Equation tab is about: a selected equation block, or the one in the panel.
pub fn equation_target(app: &LythosApp) -> Option<(usize, usize, bool)> {
    if let Some(l) = app.eq.latex.as_ref() {
        return Some((l.slide, l.block, false));
    }
    let t = crate::format::text_target(app)?;
    let b = app.session.block(t.slide, t.block)?;
    match b.kind() {
        Kind::Tex => Some((t.slide, t.block, false)),
        Kind::Html if b.html.as_deref().is_some_and(lythos_model::is_legacy_equation) => Some((t.slide, t.block, true)),
        _ => None,
    }
}

/// Run a structure or symbol: into the panel if it is open, else open the selected equation's
/// panel first.
pub fn use_snippet(app: &mut LythosApp, text: &str) {
    if app.eq.latex.is_none() {
        if let Some((s, b, false)) = equation_target(app) {
            app.open_latex(s, b);
        } else {
            return;
        }
    }
    insert_template(app, text);
}

/// The groups of the Equation tab.
pub fn ribbon(app: &mut LythosApp, ui: &mut egui::Ui) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::{big_button, big_button_ex, group, rows, small_button, spinner};
    let tk = Tokens::get(ui.ctx());
    let target = equation_target(app);
    let live = matches!(target, Some((_, _, false)));
    let legacy = matches!(target, Some((_, _, true)));
    let ctx = ui.ctx().clone();
    let (display, boxed, size_px) = target
        .and_then(|(s, b, _)| {
            let d = app.session.active()?;
            let blk = d.block(s, b).cloned()?;
            let dm_w = d.stage.as_ref().and_then(|x| x.stage.as_ref()).map_or(1600.0, |x| x.w);
            let px = blk
                .style
                .as_ref()
                .and_then(|m| m.get("fontSize"))
                .and_then(|v| v.strip_suffix("vw")?.parse::<f64>().ok())
                .map(|vw| vw / 100.0 * dm_w)
                .or_else(|| d.live.rects.blocks.iter().find(|r| r.index == b).and_then(|r| r.font_px));
            Some((blk.display.unwrap_or(true), blk.tex.as_deref().is_some_and(|t| t.trim_start().starts_with("\\boxed{")), px))
        })
        .unwrap_or((true, false, None));
    group(ui, |ui| {
        if big_button(ui, Icon::InkToMath, "Edit LaTeX", live).on_hover_text("Open the LaTeX panel").clicked()
            && let Some((s, b, _)) = target
        {
            app.open_latex(s, b);
        }
        rows(ui, |ui| {
            if small_button(ui, Icon::Copy, "Copy LaTeX", live, false).clicked() {
                app.copy_latex(&ctx);
            }
            if small_button(ui, Icon::Macros, "Macros", app.session.active().is_some(), false)
                .on_hover_text("Names for formulas the whole deck can use")
                .clicked()
            {
                let current = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.macros.clone()).unwrap_or_default();
                app.eq.macros_text = Some(current.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join("\n"));
            }
            if small_button(ui, Icon::ConvertSmartArt, "Convert", legacy, false).on_hover_text("Turn this hand-written equation into LaTeX").clicked()
                && let Some((s, b, _)) = target
            {
                app.convert_equation(s, b);
            }
            if small_button(ui, Icon::ConvertSmartArt, "Convert all", app.session.active().is_some(), false)
                .on_hover_text("Turn every hand-written equation in the deck into LaTeX")
                .clicked()
            {
                app.convert_all_equations();
            }
        });
    });
    group(ui, |ui| {
        rows(ui, |ui| {
            ui.horizontal(|ui| {
                if small_button(ui, Icon::Equation, "Display", live, display).clicked()
                    && let Some((s, b, _)) = target
                {
                    set_display(app, s, b, true);
                }
                if small_button(ui, Icon::Symbol, "Inline", live, !display).clicked()
                    && let Some((s, b, _)) = target
                {
                    set_display(app, s, b, false);
                }
            });
            ui.horizontal(|ui| {
                if let Some(v) = spinner(ui, "eqsize", "Size", size_px.map_or(0.0, f64::round), 2.0, " px", 70.0).filter(|_| live)
                    && let Some((s, b, _)) = target
                {
                    app.run("format.size", json!({ "target": { "slide": s, "block": b }, "px": v }));
                }
                if small_button(ui, Icon::ShapeOutline, "Boxed", live, boxed).clicked() {
                    toggle_boxed(app, boxed);
                }
            });
        });
    });
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Structures").font(theme::font(11.0)).color(tk.text_dim));
            ui.horizontal(|ui| {
                for (label, tex) in STRUCTURES {
                    let r = ui.add_enabled(
                        live,
                        egui::Button::new(RichText::new(structure_glyph(label)).font(theme::font(14.0))).min_size(vec2(26.0, 24.0)),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, live, label));
                    if r.on_hover_text(label).clicked() {
                        use_snippet(app, tex);
                    }
                }
            });
        });
    });
    group(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Symbols").font(theme::font(11.0)).color(tk.text_dim));
            ui.horizontal(|ui| {
                for cmd in ["\\alpha", "\\pm", "\\le", "\\to", "\\infty"] {
                    let g = glyph_of(cmd);
                    if ui
                        .add_enabled(live, egui::Button::new(RichText::new(g).font(theme::font(14.0))).min_size(vec2(26.0, 24.0)))
                        .on_hover_text(cmd)
                        .clicked()
                    {
                        use_snippet(app, cmd);
                    }
                }
                symbol_menu(app, ui, &tk, live);
            });
        });
    });
    group(ui, |ui| {
        let cur = target.and_then(|(s, b, _)| app.session.block(s, b)?.style.as_ref()?.get("textAlign").cloned()).unwrap_or_default();
        rows(ui, |ui| {
            if small_button(ui, Icon::AlignLeft, "Align left", live, cur != "center").clicked()
                && let Some((s, b, _)) = target
            {
                app.run("format.align", json!({ "target": { "slide": s, "block": b }, "value": "left" }));
            }
            if small_button(ui, Icon::AlignCenter, "Align centre", live, cur == "center").clicked()
                && let Some((s, b, _)) = target
            {
                app.run("format.align", json!({ "target": { "slide": s, "block": b }, "value": "center" }));
            }
        });
        if big_button_ex(ui, Icon::SelectionPane, "Format Pane", app.session.active().is_some(), false, !app.ui.pane_hidden).0.clicked() {
            app.ui.pane_hidden = !app.ui.pane_hidden;
        }
    });
}

fn structure_glyph(label: &str) -> &'static str {
    match label {
        "Fraction" => "a⁄b",
        "Superscript" => "xⁿ",
        "Subscript" => "xₙ",
        "Root" => "√",
        "Sum" => "∑",
        "Integral" => "∫",
        "Limit" => "lim",
        "Brackets" => "[ ]",
        "Matrix" => "▦",
        _ => "{",
    }
}

fn symbol_menu(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, enabled: bool) {
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button("Symbols", |ui| {
            for (name, items) in SYMBOLS {
                ui.label(RichText::new(name).font(theme::bold(11.0)).color(tk.text_dim));
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(320.0);
                    for cmd in items {
                        let g = glyph_of(cmd);
                        let label = if g.is_empty() { (*cmd).to_owned() } else { g.to_owned() };
                        if ui
                            .add(egui::Button::new(RichText::new(label).font(theme::font(15.0))).min_size(vec2(28.0, 26.0)))
                            .on_hover_text(*cmd)
                            .clicked()
                        {
                            use_snippet(app, cmd);
                            ui.close();
                        }
                    }
                });
            }
        });
    });
}

fn set_display(app: &mut LythosApp, slide: usize, block: usize, display: bool) {
    let Some(tex) = app.session.block(slide, block).and_then(|b| b.tex.clone()) else {
        return;
    };
    // Typeset again in the other mode; the answer arrives as a panel result for this block.
    if app.eq.latex.is_none() {
        app.open_latex(slide, block);
    }
    let src = tex;
    if let Some(l) = app.eq.latex.as_mut() {
        l.sent.clear();
        l.source = src;
    }
    app.run("block.tex", json!({ "target": { "slide": slide, "block": block }, "tex": app.eq.latex.as_ref().map(|l| l.source.clone()).unwrap_or_default(), "display": display, "html": current_inner(app, slide, block) }));
}

/// The block's stored HTML without its wrapper, for re-wrapping.
fn current_inner(app: &LythosApp, slide: usize, block: usize) -> String {
    let h = app.session.block(slide, block).and_then(|b| b.html.clone()).unwrap_or_default();
    match (h.find('>'), h.rfind("</div>")) {
        (Some(a), Some(z)) if a < z => h[a + 1..z].to_owned(),
        _ => h,
    }
}

fn toggle_boxed(app: &mut LythosApp, boxed: bool) {
    let Some(l) = app.eq.latex.as_mut() else {
        if let Some((s, b, false)) = equation_target(app) {
            app.open_latex(s, b);
            toggle_boxed(app, boxed);
        }
        return;
    };
    let t = l.source.trim();
    let new = if boxed { t.strip_prefix("\\boxed{").and_then(|r| r.strip_suffix('}')).unwrap_or(t).to_owned() } else { format!("\\boxed{{{t}}}") };
    l.source = new;
    l.prev = l.source.clone();
}

/// The Macros dialog.
pub fn macros_dialog(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    let Some(mut text) = app.eq.macros_text.take() else { return };
    let (mut apply, mut cancel) = (false, false);
    egui::Window::new("Macros").collapsible(false).resizable(true).default_width(420.0).show(ctx, |ui| {
        let lid = ui.label(RichText::new("One per line: \\name = expansion").font(theme::font(12.0)).color(tk.text_dim)).id;
        ui.add(
            egui::TextEdit::multiline(&mut text).code_editor().desired_width(f32::INFINITY).desired_rows(6).hint_text("\\tr = \\operatorname{tr}"),
        )
        .labelled_by(lid);
        ui.horizontal(|ui| {
            apply = ui.button("Apply").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if apply {
        app.apply_macros(&text);
    } else if !cancel {
        app.eq.macros_text = Some(text);
    }
}

/// The inline-maths popover of Text edit.
pub fn inline_popover(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    let Some(mut p) = app.eq.popover.take() else { return };
    let (mut commit, mut cancel) = (false, false);
    egui::Window::new("Inline maths").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 140.0)).show(ctx, |ui| {
        let lid = ui.label(RichText::new("LaTeX for the inline equation").font(theme::font(11.0)).color(tk.text_dim)).id;
        let r = ui.add(egui::TextEdit::singleline(&mut p.source).code_editor().desired_width(360.0).hint_text("x^2 + y^2")).labelled_by(lid);
        r.request_focus();
        let comps = command_prefix(&p.source, p.source.chars().count()).map(|(_, w)| completions(&w)).unwrap_or_default();
        if !comps.is_empty() {
            completion_row(ui, tk, &comps, usize::MAX);
        }
        if let Some(e) = &p.error {
            ui.label(RichText::new(e).font(theme::font(12.0)).color(Color32::from_rgb(0xD6, 0x39, 0x31)));
        }
        commit = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    });
    app.eq.popover = Some(p);
    if cancel {
        app.eq.popover = None;
    } else if commit {
        app.commit_inline_popover();
    }
}

// ---------------------------------------------------------------- the Format Equation pane

/// The pane's Maths tab: form, size, colour, boxed, align and the source, then position and entrance.
pub fn pane_tab(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens, slide: usize, block: usize) {
    use lythos_chrome::widgets::segmented;
    let Some(blk) = app.session.block(slide, block).cloned() else {
        return;
    };
    let (src, display) = (blk.tex.clone().unwrap_or_default(), blk.display.unwrap_or(true));
    let style = blk.style.clone().unwrap_or_default();
    let dm_w = app.session.active().and_then(|d| d.stage.as_ref()).and_then(|s| s.stage.as_ref()).map_or(1600.0, |s| s.w);
    let px = style
        .get("fontSize")
        .and_then(|v| v.strip_suffix("vw")?.parse::<f64>().ok())
        .map(|vw| vw / 100.0 * dm_w)
        .or_else(|| app.session.active().and_then(|d| d.live.rects.blocks.iter().find(|r| r.index == block).and_then(|r| r.font_px)));
    let boxed = src.trim_start().starts_with("\\boxed{");
    let target = json!({ "slide": slide, "block": block });
    ui.label(RichText::new("Maths").font(theme::bold(12.0)).color(tk.text));
    crate::pane::row(ui, tk, "Form", &mut |ui, _| {
        if let Some(i) = segmented(ui, &["Display", "Inline"], usize::from(!display), true)
            && (i == 0) != display
        {
            set_display(app, slide, block, i == 0);
        }
    });
    crate::pane::row(ui, tk, "Size", &mut |ui, lid| {
        let mut v = px.unwrap_or(0.0);
        let r = ui.add(egui::DragValue::new(&mut v).range(8.0..=300.0).suffix(" px").max_decimals(0)).labelled_by(lid);
        if r.drag_stopped() || (r.lost_focus() && r.changed()) {
            app.run("format.size", json!({ "target": target, "px": v }));
        }
    });
    crate::pane::row(ui, tk, "Scales with window", &mut |ui, _| {
        let pct = px.map_or(0.0, |p| p / dm_w * 100.0);
        ui.label(RichText::new(format!("{pct:.1} % of width")).font(theme::font(12.0)).color(tk.text));
    });
    crate::pane::row(ui, tk, "Colour", &mut |ui, _| {
        let cur = style.get("color").cloned().unwrap_or_else(|| "#1D1A17".into());
        let mut c = [0x1D, 0x1A, 0x17];
        if let Some(h) = cur.strip_prefix('#').filter(|h| h.len() == 6) {
            c = [
                u8::from_str_radix(&h[0..2], 16).unwrap_or(0),
                u8::from_str_radix(&h[2..4], 16).unwrap_or(0),
                u8::from_str_radix(&h[4..6], 16).unwrap_or(0),
            ];
        }
        ui.label(RichText::new(cur.to_uppercase()).font(theme::font(12.0)).color(tk.text));
        if ui.color_edit_button_srgb(&mut c).changed() {
            app.run("format.colour", json!({ "target": target, "value": format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]) }));
        }
    });
    crate::pane::row(ui, tk, "Boxed", &mut |ui, _| {
        if let Some(i) = segmented(ui, &["Off", "On"], usize::from(boxed), true)
            && (i == 1) != boxed
        {
            toggle_boxed_at(app, slide, block, boxed);
        }
    });
    crate::pane::row(ui, tk, "Align", &mut |ui, _| {
        let cur = style.get("textAlign").map_or("left", String::as_str);
        if let Some(i) = segmented(ui, &["Left", "Centre"], usize::from(cur == "center"), true) {
            app.run("format.align", json!({ "target": target, "value": if i == 0 { "left" } else { "center" } }));
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Source").font(theme::bold(12.0)).color(tk.text));
    let status = app.eq.latex.as_ref().filter(|l| l.slide == slide && l.block == block).map(|l| error_line(&l.status));
    let shown: String = if src.is_empty() { "(empty: Edit LaTeX)".into() } else { src.chars().take(240).collect() };
    egui::Frame::new().fill(tk.card).stroke(egui::Stroke::new(1.0, tk.card_border)).corner_radius(5).inner_margin(egui::Margin::same(6)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            if ui
                .add(egui::Label::new(RichText::new(shown).font(egui::FontId::monospace(12.0)).color(tk.text)).sense(egui::Sense::click()))
                .on_hover_text("Edit LaTeX")
                .clicked()
            {
                app.open_latex(slide, block);
            }
        },
    );
    ui.label(RichText::new(status.unwrap_or_else(|| "Last version that typeset.".into())).font(theme::font(11.0)).color(tk.text_faint));
    ui.add_space(6.0);
    let t = crate::pane::target(app);
    if let Some(t) = t {
        crate::pane::position_tab(app, ui, tk, &t);
        ui.add_space(4.0);
        crate::pane::entrance_tab(app, ui, tk, &t);
    }
}

/// Boxed on or off for the block at `slide`/`block`, from the pane.
fn toggle_boxed_at(app: &mut LythosApp, slide: usize, block: usize, boxed: bool) {
    app.open_latex(slide, block);
    toggle_boxed(app, boxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_complete_by_prefix_shortest_first() {
        let v = completions("fra");
        assert_eq!(v.first().map(|c| c.0), Some("\\frac"));
        assert!(v.iter().all(|(n, _)| n.starts_with("\\fra")));
        assert!(completions("alph").iter().any(|(n, g)| *n == "\\alpha" && *g == "α"));
        assert!(completions("zzzz").is_empty());
    }

    #[test]
    fn the_prefix_is_the_word_after_the_last_backslash() {
        assert_eq!(command_prefix("a=\\fra", 6), Some((2, "fra".into())));
        assert_eq!(command_prefix("a=\\frac{x}", 10), None);
        assert_eq!(command_prefix("\\", 1), Some((0, String::new())));
        assert_eq!(command_prefix("abc", 3), None);
    }

    #[test]
    fn brackets_close_themselves_and_left_gets_right() {
        assert_eq!(auto_close("\\frac", "\\frac{"), Some((6, "}".into())));
        assert_eq!(auto_close("f", "f("), Some((2, ")".into())));
        assert_eq!(auto_close("\\left", "\\left("), Some((6, " \\right)".into())));
        assert_eq!(auto_close("ab", "abc"), None);
        // Typing in front of text that is not a closer leaves it alone.
        assert_eq!(auto_close("x y", "x{ y").map(|c| c.1), Some("}".into()));
        assert_eq!(auto_close("xy", "x{y"), None);
    }

    #[test]
    fn matching_brackets_are_found_from_either_side() {
        assert_eq!(matching("\\frac{a{b}}{c}", 6), Some((5, 10)));
        assert_eq!(matching("\\frac{a{b}}{c}", 11), Some((10, 5)));
        assert_eq!(matching("(a", 1), None);
    }

    #[test]
    fn tab_walks_the_placeholders_and_wraps() {
        let s = "\\frac{\\square}{\\square}";
        assert_eq!(next_placeholder(s, 0), Some((6, 13)));
        assert_eq!(next_placeholder(s, 14), Some((15, 22)));
        assert_eq!(next_placeholder(s, 23), Some((6, 13)));
        assert_eq!(next_placeholder("x", 0), None);
    }

    #[test]
    fn the_status_line_words_errors_with_a_position() {
        let e =
            Status::Err { message: "KaTeX parse error: Undefined control sequence: \\fra at position 8: m(z)=\\fra".into(), pos: Some(7), len: 4 };
        assert_eq!(error_line(&e), "Undefined control sequence: \\fra, at 8");
        assert_eq!(error_line(&Status::Ok { ms: 2.4 }), "Typeset in 2 ms");
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;

    #[test]
    fn inline_equations_show_as_their_source_and_come_back_as_parts() {
        let html = format!("Samples {} at time", lythos_model::inline_html("x \\sim N(0,1)", "<span>x</span>"));
        let src = to_source(&html);
        assert_eq!(src, "Samples $x \\sim N(0,1)$ at time");
        assert_eq!(split_dollars(&src), vec![Part::Text("Samples ".into()), Part::Tex("x \\sim N(0,1)".into()), Part::Text(" at time".into())]);
    }

    #[test]
    fn a_dollar_sign_in_prose_is_not_a_formula() {
        assert_eq!(split_dollars("costs $5 or $ 6 more"), vec![Part::Text("costs $5 or $ 6 more".into())]);
        assert_eq!(split_dollars("$a$$b$"), vec![Part::Tex("a".into()), Part::Tex("b".into())]);
    }
}
