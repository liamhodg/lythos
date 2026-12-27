//! Equations in the interface: the LaTeX panel with completion
//! and templates, typesetting through the stage page, inline maths, and macros.
//!
//! KaTeX runs in the stage page, so typesetting is a round trip over the bridge: `tex.render` out,
//! `tex.result` back. A formula that typesets cleanly goes to the engine as `block.tex` with the
//! HTML the page produced; an incomplete expression leaves the preview intact.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::stage::PageId;
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Color32, RichText, Stroke, TextFormat, vec2};
use lythos_engine::{
    Command, EditContext,
    cmd::{
        block::BlockTarget,
        equation::{Equation, TexEdit},
    },
};
use lythos_model::Kind;
use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::bridge::{StageCommand, TexResult};
use crate::tex_commands::COMMANDS;
use crate::theme::{self, Tokens};
use crate::toast::Toast;

/// Height of the LaTeX panel when it opens.
pub const PANEL_HEIGHT: f32 = 80.0;
const PANEL_INSET: i8 = 6;
const HEADER_HEIGHT: f32 = 20.0;
const ACTIONS_WIDTH: f32 = 140.0;
const COLUMN_GAP: f32 = 12.0;

/// Typing within this long of the last typeset formula joins its undo step.
const BURST: Duration = Duration::from_secs(1);

// Keep the bridge responsive to every edit. Only the presentation of a parse
// failure waits for a pause, since unfinished commands are normal while typing.
const HINT_DELAY: Duration = Duration::from_millis(850);

/// Current render state, including timing for diagnostics and automation.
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
    context: EditContext,
    committed: String,
    pub status: Status,
    parse_error_at: Option<Instant>,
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

    fn new(context: EditContext, slide: usize, block: usize, source: String, sent: String, converting: bool) -> Self {
        // The same text widget is reused for different equations.
        let caret = source.chars().count();
        Latex {
            context,
            committed: source.clone(),
            slide,
            block,
            prev: source.clone(),
            source,
            status: Status::Idle,
            parse_error_at: None,
            height: PANEL_HEIGHT,
            sent,
            in_flight: None,
            last_run: None,
            caret,
            select: Some((caret, caret)),
            focus: true,
            pick: 0,
            converting,
            clean: None,
        }
    }
}

/// What an answer from the page is for.
#[derive(Clone, Debug)]
enum Job {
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

struct Pending {
    job: Job,
    page: PageId,
    context: EditContext,
    editor: Option<(u64, u64)>,
    sent: Instant,
}

#[derive(Default)]
pub struct EqState {
    pub latex: Option<Latex>,
    jobs: HashMap<u64, Pending>,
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

const TYPESET_TIMEOUT: Duration = Duration::from_secs(10);

impl EqState {
    pub(crate) fn has_draft(&self) -> bool {
        self.content_job.is_some() || self.macro_job.is_some() || self.latex.as_ref().is_some_and(|l| !l.converting && l.source != l.committed)
    }

    fn cancel_content(&mut self) {
        self.content_job = None;
        self.jobs.retain(|_, p| !matches!(p.job, Job::Content(_)));
    }

    fn cancel_macros(&mut self) {
        self.macro_job = None;
        self.jobs.retain(|_, p| !matches!(p.job, Job::Macro(_)));
    }

    fn drop_panel(&mut self) {
        self.jobs.retain(|_, p| !matches!(p.job, Job::Panel(_)));
        self.latex = None;
    }

    fn reject(&mut self, id: u64, job: Job, reason: &str) {
        match job {
            Job::Panel(_) => {
                if let Some(l) = self.latex.as_mut().filter(|l| l.in_flight == Some(id)) {
                    l.in_flight = None;
                    l.status = Status::Err { message: reason.into(), pos: None, len: 0 };
                }
            }
            Job::Macro(_) => self.cancel_macros(),
            Job::Content(_) => self.cancel_content(),
            Job::Inline { .. } => {
                if let Some(p) = self.popover.as_mut() {
                    p.error = Some(reason.into())
                }
            }
        }
    }
}

impl LythosApp {
    fn tex_request(&mut self, job: Job, tex: &str, display: bool) -> Option<u64> {
        self.render_tex(job, tex, display, &macros_json(self))
    }

    fn render_tex(&mut self, job: Job, tex: &str, display: bool, macros: &Value) -> Option<u64> {
        let (uid, page) = self.live?;
        let context = self.session.active()?.context();
        if context.document.get() != uid {
            return None;
        }
        let editor = if matches!(job, Job::Inline { .. }) {
            self.eq.jobs.retain(|_, p| !matches!(p.job, Job::Inline { .. }));
            Some(self.editing.as_ref()?.version())
        } else {
            None
        };
        self.eq.next += 1;
        let id = self.eq.next;
        // A keystroke in the native panel is activity even when the stage
        // itself is waiting for a key and would otherwise paint at 10 Hz.
        self.page_busy();
        let msg = StageCommand::RenderTex { id, tex, display, macros }.wire();
        self.eq.jobs.insert(id, Pending { job, page, context, editor, sent: Instant::now() });
        self.stage.send(page, &msg);
        Some(id)
    }

    // Save, tab switch, export, history and staged file application all require
    // the currently visible source. Pending KaTeX can never acknowledge a save.
    pub(crate) fn commit_drafts(&mut self) -> bool {
        if !self.commit_burst() {
            return false;
        }
        if self.eq.content_job.is_some()
            || self.eq.macro_job.is_some()
            || self.eq.latex.as_ref().is_some_and(|l| !l.converting && l.source != l.committed && !l.settled())
        {
            let msg = "Waiting for equations to finish typesetting. Try again when the preview is ready.";
            self.toast = Some(Toast::info(msg));
            if self.errors.last().is_none_or(|m| m != msg) {
                self.errors.push(msg.into());
            }
            return false;
        }
        self.keep_equation_source()
    }

    fn keep_equation_source(&mut self) -> bool {
        let Some(l) = self.eq.latex.as_ref().filter(|l| !l.converting && l.source != l.committed) else { return true };
        let edit = TexEdit {
            target: Some(BlockTarget::at(l.slide, l.block)),
            tex: l.source.clone(),
            keep_html: true,
            coalesce: l.last_run.is_some_and(|t| t.elapsed() < BURST),
            ..Default::default()
        };
        self.apply_panel(l.context, edit)
    }

    fn apply_panel(&mut self, context: EditContext, edit: TexEdit) -> bool {
        if self.edits_locked() {
            self.toast = Some(Toast::info("Leave fullscreen to edit the equation."));
            return false;
        }
        match self.session.execute_typed(context, Command::Equation(Equation::Edit(edit))) {
            Ok(_) => {
                if let (Some(l), Some(d)) = (self.eq.latex.as_mut(), self.session.active()) {
                    l.committed.clone_from(&l.source);
                    l.context = d.context();
                    l.last_run = Some(Instant::now());
                }
                true
            }
            Err(error) => {
                let message = format!("Equation unsaved. {error} Copy the source or choose Revert.");
                if let Some(l) = self.eq.latex.as_mut() {
                    l.parse_error_at = None;
                    l.status = Status::Err { message: message.clone(), pos: None, len: 0 };
                }
                if self.errors.last() != Some(&message) {
                    self.errors.push(message.clone());
                }
                self.toast = Some(Toast::error(message));
                false
            }
        }
    }

    /// Open the LaTeX panel on an equation block, with the block's own source.
    pub fn open_latex(&mut self, slide: usize, block: usize) {
        if self.edits_locked() {
            return;
        }
        self.close_latex();
        if self.eq.latex.is_some() {
            return;
        }
        let Some(d) = self.session.active() else { return };
        let Some(b) = self.session.block(slide, block) else {
            return;
        };
        let src = b.tex.clone().unwrap_or_default();
        self.eq.latex = Some(Latex::new(d.context(), slide, block, src.clone(), src, false));
        self.run("select.set", json!({ "targets": [{ "kind": "block", "slide": slide, "block": block }] }));
    }

    /// Insert > Equation: a display equation after the selected block, with the panel open.
    pub fn insert_equation(&mut self) {
        if !self.commit_drafts() {
            return;
        }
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
        if self.eq.latex.is_some() {
            return;
        }
        let Some(d) = self.session.active() else { return };
        self.eq.latex = Some(Latex::new(d.context(), slide, block, tex, String::new(), true));
    }

    /// Accept a Convert proposal: the block becomes an equation.
    pub fn accept_conversion(&mut self) {
        let Some(l) = self.eq.latex.as_ref() else { return };
        let Some((tex, html)) = l.clean.clone().filter(|(t, _)| *t == l.source) else {
            self.toast = Some(Toast::error("The LaTeX does not typeset yet."));
            return;
        };
        let edit = TexEdit { target: Some(BlockTarget::at(l.slide, l.block)), tex, html: Some(html), display: Some(true), ..Default::default() };
        if self.apply_panel(l.context, edit) {
            self.eq.drop_panel();
        }
    }

    /// Done keeps the source even if the latest render is missing or invalid.
    pub fn close_latex(&mut self) {
        if self.keep_equation_source() {
            self.eq.drop_panel();
        }
    }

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
        self.equation_pump_at(Instant::now());
    }

    /// The host may drive deadlines with the same clock as its event loop.
    pub fn equation_pump_at(&mut self, now: Instant) {
        let expired: Vec<_> =
            self.eq.jobs.iter().filter(|(_, p)| now.saturating_duration_since(p.sent) >= TYPESET_TIMEOUT).map(|(id, _)| *id).collect();
        for id in expired {
            if let Some(p) = self.eq.jobs.remove(&id) {
                let reason = "Typesetting timed out. Edit the source to retry.";
                self.eq.reject(id, p.job, reason);
                self.toast = Some(Toast::error(reason));
            }
        }
        let Some(l) = self.eq.latex.as_ref() else { return };
        if l.in_flight.is_some() || l.source == l.sent {
            return;
        }
        if self.session.active().is_none_or(|d| d.context() != l.context) {
            if let Some(l) = self.eq.latex.as_mut() {
                l.sent.clone_from(&l.source);
                l.parse_error_at = None;
                l.status = Status::Err { message: "Deck changed. Copy the source or choose Revert.".to_owned(), pos: None, len: 0 };
            }
            return;
        }
        let (slide, block, src) = (l.slide, l.block, l.source.clone());
        let display = is_display(self, slide, block);
        if let Some(id) = self.tex_request(Job::Panel(src.clone()), &src, display)
            && let Some(l) = self.eq.latex.as_mut()
        {
            l.sent = src;
            l.in_flight = Some(id);
            l.parse_error_at = None;
            l.status = Status::Pending;
        }
    }

    pub fn on_tex_result(&mut self, r: TexResult) {
        let Some(Pending { job, page, context, editor, sent }) = self.eq.jobs.remove(&r.id) else { return };
        if self.live != Some((context.document.get(), page))
            || self.session.active().is_none_or(|d| d.context() != context)
            || editor.is_some_and(|v| self.editing.as_ref().map(crate::app::Editing::version) != Some(v))
            || sent.elapsed() >= TYPESET_TIMEOUT
        {
            let reason = "The equation reply no longer matches the current edit. Please retry.";
            self.eq.reject(r.id, job, reason);
            self.toast = Some(Toast::error(reason));
            return;
        }
        match job {
            Job::Panel(src) => self.panel_result(&src, r),
            Job::Macro(key) => self.macro_result(&key, r),
            Job::Inline { tex, back } => {
                if back != 0 || self.eq.popover.as_ref().is_some_and(|p| p.source == tex) {
                    self.inline_result(&tex, back, r);
                }
            }
            Job::Content(tex) => self.content_result(&tex, r),
        }
    }

    fn panel_result(&mut self, src: &str, r: TexResult) {
        let Some(l) = self.eq.latex.as_mut() else { return };
        if l.in_flight != Some(r.id) {
            return;
        }
        l.in_flight = None;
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
                let edit =
                    TexEdit { target: Some(BlockTarget::at(l.slide, l.block)), tex: src.into(), html: Some(html), coalesce, ..Default::default() };
                let context = l.context;
                self.apply_panel(context, edit);
            }
            Err(message) => {
                l.parse_error_at = Some(Instant::now());
                l.status = Status::Err { message, pos: r.pos, len: r.len };
            }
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
                self.stage.send(page, &StageCommand::InsertHtml { html: &markup, back }.wire());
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
        self.eq.cancel_content();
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
                self.eq.cancel_content();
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
        self.eq.cancel_macros();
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
            let Some(id) = self.render_tex(Job::Macro(key), &tex, display, &job.macros) else {
                self.toast = Some(Toast::error("The stage is not ready to typeset equations."));
                return;
            };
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
        self.eq.cancel_macros();
        self.eq.macro_job = Some(MacroJob { macros, convert: true, todo, done: serde_json::Map::new(), waiting: None });
        self.macro_step();
    }

    fn macro_result(&mut self, key: &str, r: TexResult) {
        let Some(job) = self.eq.macro_job.as_mut() else { return };
        if job.waiting != Some(r.id) {
            return;
        }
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
            f.underline = Stroke::new(1.0, tk.text_dim);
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
        Status::Err { pos: Some(p), len: l, .. } => Some((*p, p.saturating_add((*l).max(1)).min(len))),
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
                Some(p) => format!("{base}, at {}", p.saturating_add(1)),
                None => base.to_owned(),
            }
        }
        Status::Idle | Status::Ok { .. } | Status::Pending => String::new(),
    }
}

/// Keep the parser's detail available on hover without putting raw KaTeX
/// output or surrounding source into the panel heading.
fn parse_hint(message: &str, pos: Option<usize>) -> String {
    let subject = if message.contains("Undefined control sequence") { "command" } else { "expression" };
    match pos {
        Some(p) => format!("Check the {subject} near character {}", p.saturating_add(1)),
        None => format!("Check the {subject}"),
    }
}

fn panel_hint(l: &Latex, ctx: &egui::Context, now: Instant) -> Option<String> {
    let Status::Err { message, pos, .. } = &l.status else { return None };
    // An operational problem, such as a failed save, needs immediate attention.
    let Some(at) = l.parse_error_at else { return Some(message.clone()) };
    if !l.settled() {
        return None;
    }
    let remaining = HINT_DELAY.saturating_sub(now.saturating_duration_since(at));
    if !remaining.is_zero() {
        ctx.request_repaint_after(remaining);
        return None;
    }
    Some(parse_hint(message, *pos))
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

/// The LaTeX panel as a bottom overlay, for fullscreen where nothing is docked.
pub fn overlay(app: &mut LythosApp, ctx: &egui::Context, tk: &Tokens) {
    egui::Area::new(egui::Id::unique("lythos-latex-overlay"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(12, PANEL_INSET)).show(ui, |ui| {
                ui.set_width(ctx.content_rect().width() - 24.0);
                ui.set_height(PANEL_HEIGHT - 2.0 * f32::from(PANEL_INSET));
                panel_body(app, ui, tk);
            });
        });
}

/// The LaTeX panel, in place of the bottom strip.
pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(height) = app.eq.latex.as_ref().map(|l| l.height) else { return };
    egui::Panel::bottom("lythos-latex-strip")
        .default_size(height)
        .size_range(PANEL_HEIGHT..=420.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(tk.canvas).inner_margin(egui::Margin::symmetric(12, PANEL_INSET)))
        .show(ui, |ui| panel_body(app, ui, tk));
}

/// Place the source and preview headings on the same line.
fn panel_body(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let width = ui.available_width();
    let preview_w = (width * 0.22).clamp(128.0, 270.0);
    let main_w = (width - preview_w - ACTIONS_WIDTH - 2.0 * COLUMN_GAP).max(1.0);
    let h = ui.available_height();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(COLUMN_GAP, 4.0);
        let column = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(vec2(main_w, h), column, |ui| {
            ui.set_width(main_w);
            panel_editor(app, ui, tk);
        });
        ui.allocate_ui_with_layout(vec2(preview_w, h), column, |ui| {
            ui.set_width(preview_w);
            ui.horizontal(|ui| {
                ui.set_min_height(HEADER_HEIGHT);
                ui.label(RichText::new("Preview").font(theme::bold(12.0)).color(tk.text));
            });
            preview(app, ui, tk);
        });
        // Actions have their own horizontal space, even at minimum height.
        // Align their centres with the two fields, below the heading.
        ui.allocate_ui_with_layout(vec2(ACTIONS_WIDTH, h), column, |ui| {
            ui.set_width(ACTIONS_WIDTH);
            ui.add_space(HEADER_HEIGHT + ui.spacing().item_spacing.y);
            panel_actions(app, ui, tk);
        });
    });
}

/// The last good preview is a crop of the stage frame.
fn preview(app: &LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some((slide, block)) = app.eq.latex.as_ref().map(|l| (l.slide, l.block)) else { return };
    let crop = app.session.active().and_then(|d| {
        let r = crate::bridge::rect_of(&d.live.rects, &lythos_engine::Target::Block { slide, block })?;
        let size = app.live_size_now(d);
        let tex = app.tex_ref()?;
        let (w, h) = (f64::from(size.w), f64::from(size.h));
        let uv =
            egui::Rect::from_min_max(egui::pos2((r.x / w) as f32, (r.y / h) as f32), egui::pos2(((r.x + r.w) / w) as f32, ((r.y + r.h) / h) as f32));
        Some((tex, uv, (r.w / r.h.max(1.0)) as f32))
    });
    let (frame, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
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
}

fn panel_actions(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(l) = app.eq.latex.as_ref() else { return };
    let (slide, block, converting) = (l.slide, l.block, l.converting);
    let clean = l.clean.as_ref().is_some_and(|(t, _)| *t == l.source);
    let (confirm, revert) = ui
        .allocate_ui_with_layout(ui.available_size(), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label = if converting { "Accept" } else { "Done" };
            let confirm = ui.add_enabled(
                !converting || clean,
                egui::Button::new(RichText::new(label).color(tk.accent_text).font(theme::bold(13.0))).fill(tk.accent).min_size(vec2(68.0, 28.0)),
            );
            let confirm = if converting { confirm } else { confirm.on_hover_text("Escape, or click the stage") };
            let revert = ui.add(egui::Button::new("Revert").min_size(vec2(64.0, 28.0)));
            (confirm.clicked(), revert.clicked())
        })
        .inner;
    if revert {
        if app.eq.latex.as_ref().is_some_and(|l| app.session.active().is_none_or(|d| d.context() != l.context)) {
            app.eq.drop_panel();
            return;
        }
        let stored = if converting { String::new() } else { app.session.block(slide, block).and_then(|b| b.tex.clone()).unwrap_or_default() };
        if let Some(l) = app.eq.latex.as_mut() {
            l.source = stored.clone();
            l.prev = stored;
            l.caret = l.source.chars().count();
            l.select = Some((l.caret, l.caret));
            l.focus = true;
            l.status = Status::Idle;
            l.sent = String::new();
        }
    }
    if confirm && converting {
        app.accept_conversion();
    } else if confirm {
        app.close_latex();
    }
}

pub(crate) fn latex_source_id() -> egui::Id {
    egui::Id::unique("lythos-latex-source")
}

fn latex_caret(ui: &mut egui::Ui, tk: &Tokens) {
    let cursor = &mut ui.visuals_mut().text_cursor;
    cursor.blink = false;
    cursor.stroke = Stroke::new(2.0, tk.caret);
}

fn panel_editor(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    let Some(mut l) = app.eq.latex.take() else { return };
    let id = latex_source_id();
    let ctx = ui.ctx().clone();
    // The panel can appear between a double press on the stage and its
    // release. egui otherwise treats the release as a click outside the field.
    if app.eq.swallow_click && ctx.input(|i| i.pointer.primary_released()) {
        l.focus = true;
    }
    // The caret and any selection we were asked to apply.
    let selection = l.select.take();
    if let Some((a, b)) = selection {
        let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
        st.store(&ctx, id);
        l.caret = b;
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
    let hint = panel_hint(&l, &ctx, Instant::now());
    let title = ui
        .horizontal(|ui| {
            ui.set_min_height(HEADER_HEIGHT);
            ui.spacing_mut().item_spacing.x = 8.0;
            let title = ui.label(RichText::new("LaTeX").font(theme::bold(12.0)).color(tk.text)).id;
            if let Some(message) = &hint {
                ui.add(egui::Label::new(RichText::new(message).font(theme::font(12.0)).color(tk.text_dim)).truncate())
                    .on_hover_text(error_line(&l.status));
            } else if focused && !comps.is_empty() {
                // Suggestions share the heading so a backslash cannot resize the dock.
                egui::ScrollArea::horizontal()
                    .min_scrolled_width(0.0)
                    .max_height(HEADER_HEIGHT)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(index) = completion_items(ui, tk, &comps, l.pick) {
                                l.pick = index;
                                l.focus = true;
                                accept = true;
                            }
                        });
                    });
            } else if l.converting {
                ui.add(egui::Label::new(RichText::new("Review conversion").font(theme::font(11.0)).color(tk.text_dim)).truncate());
            }
            title
        })
        .inner;
    let err = hint.and_then(|_| err_range(&l.status, l.source.chars().count()));
    let pair = matching(&l.source, l.caret);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let err = err.filter(|_| text.as_str() == l.sent);
        let mut job = highlight(text.as_str(), tk, err, pair, 14.0);
        job.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let avail = ui.available_height();
    let out = egui::ScrollArea::vertical()
        .min_scrolled_height(0.0)
        .max_height(avail)
        .animated(false)
        .show(ui, |ui| {
            latex_caret(ui, tk);
            let editor = egui::TextEdit::multiline(&mut l.source)
                .id(id)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .min_size(vec2(0.0, avail))
                .margin(egui::Margin::symmetric(7, 4))
                .layouter(&mut layouter)
                .hint_text("Type LaTeX, e.g. f(x) = \\int_0^\\infty e^{-tx}\\,dt");
            // Treat the opening click as part of this focus request. Restore
            // normal click-away behavior immediately after drawing the field.
            if l.focus {
                ui.memory_mut(|m| {
                    m.request_focus_with_filter(id, editor.get_event_filter());
                    m.set_focus_surrender(id, egui::SurrenderFocusOn::Never);
                });
            }
            let out = editor.show(ui);
            if l.focus {
                ui.memory_mut(|m| m.set_focus_surrender(id, m.options.input_options.surrender_focus_on));
            }
            // TextEdit scrolls on keystrokes, but a selection set before show()
            // is already in its state and won't register as a cursor movement.
            if selection.is_some()
                && let Some(range) = out.cursor_range
            {
                let rect = out.galley.pos_from_cursor(range.primary).translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(rect.expand(2.0), None);
            }
            out
        })
        .inner;
    egui::Response::clone(&out.response).labelled_by(title);
    l.focus = false;
    l.caret = out.cursor_range.map_or(l.caret, |c| c.primary.index.into());
    // Completion accepted, or a bracket closed for the user, or Tab to the next placeholder.
    if accept && let (Some((from, _)), Some((name, _))) = (prefix.as_ref(), comps.get(l.pick)) {
        let chars: Vec<char> = l.source.chars().collect();
        let mut s: String = chars[..*from].iter().collect();
        s.push_str(name);
        s.extend(&chars[l.caret.min(chars.len())..]);
        l.caret = from + name.chars().count();
        l.source = s;
        l.prev = l.source.clone();
        l.select = Some((l.caret, l.caret));
        l.pick = 0;
    } else if out.response.changed() {
        if let Some((at, close)) = auto_close(&l.prev, &l.source) {
            let chars: Vec<char> = l.source.chars().collect();
            let mut s: String = chars[..at].iter().collect();
            s.push_str(&close);
            s.extend(&chars[at..]);
            l.source = s;
            l.select = Some((at, at));
            l.caret = at;
        } else if out.galley.text().is_empty() && !l.source.is_empty() {
            // The first paste over the hint uses the empty layout for one pass.
            l.select = Some((l.caret, l.caret));
        }
        l.prev = l.source.clone();
        l.pick = 0;
    } else if tab_next && let Some((a, b)) = next_placeholder(&l.source, l.caret) {
        l.select = Some((a, b));
    }
    if l.select.is_some() {
        ctx.request_repaint();
    }
    let escape = focused && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    app.eq.latex = Some(l);
    if escape {
        app.close_latex();
    }
}

fn completion_items(ui: &mut egui::Ui, tk: &Tokens, comps: &[(&str, &str)], pick: usize) -> Option<usize> {
    let mut chosen = None;
    for (i, (name, glyph)) in comps.iter().enumerate() {
        let label = if glyph.is_empty() { (*name).to_owned() } else { format!("{glyph}  {name}") };
        let t = RichText::new(label).font(egui::FontId::monospace(12.0)).color(if i == pick { tk.accent_text } else { tk.text });
        let b = egui::Button::new(t).fill(if i == pick { tk.accent } else { tk.card }).min_size(vec2(0.0, HEADER_HEIGHT));
        let r = ui.add(b);
        if r.clicked() {
            chosen = Some(i);
        }
        if i == pick && !ui.clip_rect().contains_rect(r.rect) {
            r.scroll_to_me(None);
        }
    }
    ui.label(RichText::new("Tab or Enter accepts").font(theme::font(11.0)).color(tk.text_faint));
    chosen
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
        latex_caret(ui, tk);
        let lid = ui.label(RichText::new("LaTeX for the inline equation").font(theme::font(11.0)).color(tk.text_dim)).id;
        let r = ui.add(egui::TextEdit::singleline(&mut p.source).code_editor().desired_width(360.0).hint_text("x^2 + y^2")).labelled_by(lid);
        r.request_focus();
        if r.changed() {
            p.error = None;
        }
        let comps = command_prefix(&p.source, p.source.chars().count()).map(|(_, w)| completions(&w)).unwrap_or_default();
        if !comps.is_empty() {
            ui.horizontal_wrapped(|ui| {
                if let Some(i) = completion_items(ui, tk, &comps, usize::MAX)
                    && let Some((from, _)) = command_prefix(&p.source, p.source.chars().count())
                {
                    p.source = p.source.chars().take(from).chain(comps[i].0.chars()).collect();
                    p.error = None;
                }
            });
        }
        if let Some(e) = &p.error {
            ui.label(RichText::new(parse_hint(e, None)).font(theme::font(12.0)).color(tk.text_dim)).on_hover_text(e);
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
    fn parser_hints_wait_for_a_pause_and_belong_only_to_the_current_input() {
        let context = EditContext { document: lythos_engine::DocumentId::new(1), revision: lythos_engine::Revision::new(2) };
        let mut l = Latex::new(context, 0, 0, r"\fra".into(), r"\fra".into(), false);
        let at = Instant::now();
        let ctx = egui::Context::default();
        l.status = Status::Err { message: r"KaTeX parse error: Undefined control sequence: \fra".into(), pos: Some(0), len: 4 };
        l.parse_error_at = Some(at);
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY - Duration::from_millis(1)), None);
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY).as_deref(), Some("Check the command near character 1"));
        l.source.push('c');
        assert_eq!(panel_hint(&l, &ctx, at + HINT_DELAY), None);
        l.parse_error_at = None;
        l.status = Status::Err { message: "Equation unsaved".into(), pos: None, len: 0 };
        assert_eq!(panel_hint(&l, &ctx, at).as_deref(), Some("Equation unsaved"));
    }

    #[test]
    fn diagnostics_keep_the_position_and_skip_transient_status() {
        let e =
            Status::Err { message: "KaTeX parse error: Undefined control sequence: \\fra at position 8: m(z)=\\fra".into(), pos: Some(7), len: 4 };
        assert_eq!(error_line(&e), "Undefined control sequence: \\fra, at 8");
        for status in [Status::Ok { ms: 2.4 }, Status::Idle, Status::Pending] {
            assert!(error_line(&status).is_empty());
        }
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
