//! The page renders KaTeX asynchronously. Invalid input keeps the last successful preview.

mod syntax;
mod ui;

pub use syntax::{Part, STRUCTURES, SYMBOLS, error_line, split_dollars, to_source};
pub(crate) use ui::latex_source_id;
pub use ui::{
    PANEL_HEIGHT, equation_target, inline_popover, insert_template, macros_dialog, pane_tab, panel, ribbon,
    use_snippet,
};

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::app::LythosApp;
use crate::bridge::{StageCommand, TexResult};
use crate::stage::PageId;
use crate::toast::Toast;
use lythos_engine::{
    EditContext,
    cmd::{block::BlockTarget, equation::TexEdit},
};
use lythos_model::Kind;
use serde_json::{Value, json};

const BURST: Duration = Duration::from_secs(1);
const TYPESET_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Pending,
    Ok { ms: f64 },
    Err { message: String, pos: Option<usize>, len: usize },
}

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
    sent: String,
    in_flight: Option<u64>,
    last_run: Option<Instant>,
    prev: String,
    /// Where the caret was (character index).
    caret: usize,
    select: Option<(usize, usize)>,
    focus: bool,
    pick: usize,
    /// The source is a proposal from Convert: the block changes only when accepted.
    pub converting: bool,
    clean: Option<(String, String)>,
}

impl Latex {
    pub fn settled(&self) -> bool {
        self.in_flight.is_none() && self.source == self.sent
    }

    fn new(
        context: EditContext,
        slide: usize,
        block: usize,
        source: String,
        sent: String,
        converting: bool,
    ) -> Self {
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

#[derive(Clone, Debug)]
enum Job {
    Panel(String),
    Macro,
    Inline { tex: String, back: usize },
    Content(String),
    Chat,
}

#[derive(Clone, Debug)]
pub struct MacroJob {
    pub macros: Value,
    pub convert: bool,
    todo: Vec<(bool, String)>,
    done: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug)]
pub struct ContentJob {
    slide: usize,
    block: usize,
    cmd: &'static str,
    parts: Vec<Part>,
    renders: HashMap<String, String>,
    waiting: usize,
}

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
    chat_result: Option<(EditContext, TexResult)>,
    next: u64,
    pub macro_job: Option<MacroJob>,
    pub content_job: Option<ContentJob>,
    pub popover: Option<Popover>,
    /// The panel opened on the press of a double-click: the release that follows is not a click on the stage.
    pub swallow_click: bool,
    pub macros_text: Option<String>,
}

fn is_display(app: &LythosApp, slide: usize, block: usize) -> bool {
    app.session.block(slide, block).and_then(|b| b.display).unwrap_or(true)
}

fn macros_json(app: &LythosApp) -> Value {
    let m = app.session.active().and_then(|d| d.stage()).and_then(|s| s.macros.clone());
    serde_json::to_value(m.unwrap_or_default()).unwrap_or(Value::Null)
}

impl EqState {
    pub(crate) fn take_chat_result(&mut self, id: u64) -> Result<Option<(EditContext, TexResult)>, &'static str> {
        if self.jobs.get(&id).is_some_and(|p| matches!(p.job, Job::Chat)) {
            return Ok(None);
        }
        self.chat_result.take_if(|(_, r)| r.id == id).map(Some).ok_or("Equation request expired or superseded.")
    }

    pub(crate) fn has_draft(&self) -> bool {
        self.content_job.is_some()
            || self.macro_job.is_some()
            || self.latex.as_ref().is_some_and(|l| !l.converting && l.source != l.committed)
    }

    fn cancel_content(&mut self) {
        self.content_job = None;
        self.jobs.retain(|_, p| !matches!(p.job, Job::Content(_)));
    }

    fn cancel_macros(&mut self) {
        self.macro_job = None;
        self.jobs.retain(|_, p| !matches!(p.job, Job::Macro));
    }

    fn drop_panel(&mut self) {
        self.jobs.retain(|_, p| !matches!(p.job, Job::Panel(_)));
        self.latex = None;
    }
}

impl LythosApp {
    fn reject_tex(&mut self, id: u64, job: Job, reason: &str) {
        match job {
            Job::Panel(_) => {
                if let Some(l) = self.eq.latex.as_mut().filter(|l| l.in_flight == Some(id)) {
                    l.in_flight = None;
                    l.status = Status::Err { message: reason.into(), pos: None, len: 0 };
                }
            }
            Job::Macro => self.eq.cancel_macros(),
            Job::Content(_) => self.eq.cancel_content(),
            Job::Chat => return,
            Job::Inline { .. } => {
                if let Some(p) = self.eq.popover.as_mut() {
                    p.error = Some(reason.into())
                }
            }
        }
        self.toast = Some(Toast::error(reason));
    }

    // Only this edit separates the panel's revision and the new one. An
    // insertion before the open block shifts it one slot to the right.
    pub(crate) fn equation_applied(&mut self, before: EditContext, slide: usize, block: usize, inserted: bool) {
        let Some(panel) = self.eq.latex.as_mut().filter(|p| p.context == before) else { return };
        if panel.slide == slide {
            if inserted && block <= panel.block {
                panel.block += 1;
            } else if !inserted && block == panel.block {
                self.eq.drop_panel();
                return;
            }
        }
        if let Some(d) = self.session.active() {
            panel.context = d.context();
        }
    }

    pub(crate) fn typeset_for_chat(&mut self, tex: &str, display: bool) -> Option<u64> {
        self.eq.jobs.retain(|_, p| !matches!(p.job, Job::Chat));
        self.eq.chat_result = None;
        self.tex_request(Job::Chat, tex, display)
    }

    fn tex_request(&mut self, job: Job, tex: &str, display: bool) -> Option<u64> {
        self.render_tex(job, tex, display, &macros_json(self))
    }

    fn render_tex(&mut self, job: Job, tex: &str, display: bool, macros: &Value) -> Option<u64> {
        let (uid, page) = self.renderer.live?;
        let context = self.session.active()?.context();
        if context.document != uid {
            return None;
        }
        let editor = if matches!(job, Job::Inline { .. }) {
            self.eq.jobs.retain(|_, p| !matches!(p.job, Job::Inline { .. }));
            Some(self.edit.active.as_ref()?.version())
        } else {
            None
        };
        self.eq.next += 1;
        let id = self.eq.next;
        self.renderer.mark_busy(Instant::now());
        let msg = StageCommand::RenderTex { id, tex, display, macros };
        self.eq.jobs.insert(id, Pending { job, page, context, editor, sent: Instant::now() });
        self.renderer.host.send(page, &msg);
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
        let Some(l) = self.eq.latex.as_ref().filter(|l| !l.converting && l.source != l.committed) else {
            return true;
        };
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
        match self.session.execute_typed(context, edit) {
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
        self.select([lythos_engine::Target::Block { slide, block }]);
    }

    pub fn insert_equation(&mut self) {
        if let Some(r) = self.run("insert.equation", json!({}))
            && let (Some(slide), Some(block)) = (r["slide"].as_u64(), r["block"].as_u64())
        {
            self.open_latex(slide as usize, block as usize);
        }
    }

    pub fn convert_equation(&mut self, slide: usize, block: usize) {
        let Some(r) = self.run("equation.convert", json!({ "target": { "slide": slide, "block": block } })) else {
            return;
        };
        let tex = r["tex"].as_str().unwrap_or("").to_owned();
        self.close_latex();
        if self.eq.latex.is_some() {
            return;
        }
        let Some(d) = self.session.active() else { return };
        self.eq.latex = Some(Latex::new(d.context(), slide, block, tex, String::new(), true));
    }

    pub fn accept_conversion(&mut self) {
        let Some(l) = self.eq.latex.as_ref() else { return };
        let Some((tex, html)) = l.clean.clone().filter(|(t, _)| *t == l.source) else {
            self.toast = Some(Toast::error("The LaTeX does not typeset yet."));
            return;
        };
        let edit = TexEdit {
            target: Some(BlockTarget::at(l.slide, l.block)),
            tex,
            html: Some(html),
            display: Some(true),
            ..Default::default()
        };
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
        let src = match (&self.eq.latex, self.selected_block()) {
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

    pub fn equation_pump(&mut self) {
        self.equation_pump_at(Instant::now());
    }

    pub fn equation_pump_at(&mut self, now: Instant) {
        let expired: Vec<_> = self
            .eq
            .jobs
            .iter()
            .filter(|(_, p)| now.saturating_duration_since(p.sent) >= TYPESET_TIMEOUT)
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            if let Some(p) = self.eq.jobs.remove(&id) {
                let reason = "Typesetting timed out. Edit the source to retry.";
                self.reject_tex(id, p.job, reason);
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
                l.status = Status::Err {
                    message: "Deck changed. Copy the source or choose Revert.".to_owned(),
                    pos: None,
                    len: 0,
                };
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
        let Some(Pending { job, page, context, editor, sent }) = self.eq.jobs.remove(&r.id) else {
            return;
        };
        if self.renderer.live != Some((context.document, page))
            || self.session.active().is_none_or(|d| d.context() != context)
            || editor.is_some_and(|v| self.edit.active.as_ref().map(crate::editing::Editing::version) != Some(v))
            || sent.elapsed() >= TYPESET_TIMEOUT
        {
            let reason = "The equation reply no longer matches the current edit. Please retry.";
            self.reject_tex(r.id, job, reason);
            return;
        }
        match job {
            Job::Panel(src) => self.panel_result(&src, r),
            Job::Macro => self.macro_result(r),
            Job::Inline { tex, back } => {
                if back != 0 || self.eq.popover.as_ref().is_some_and(|p| p.source == tex) {
                    self.inline_result(&tex, back, r);
                }
            }
            Job::Content(tex) => self.content_result(&tex, r),
            Job::Chat => self.eq.chat_result = Some((context, r)),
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
                let edit = TexEdit {
                    target: Some(BlockTarget::at(l.slide, l.block)),
                    tex: src.into(),
                    html: Some(html),
                    coalesce,
                    ..Default::default()
                };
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
        let Some((_, page)) = self.renderer.live else { return };
        match r.outcome {
            Ok(html) => {
                if !self.commit_burst() {
                    return;
                }
                let markup = lythos_model::inline_html(tex, &html);
                self.renderer.host.send(page, &StageCommand::InsertHtml { html: &markup, back });
                self.eq.popover = None;
            }
            Err(message) => {
                if let Some(p) = self.eq.popover.as_mut() {
                    p.error = Some(message);
                }
            }
        }
    }

    pub fn on_dollar(&mut self, tex: String, back: usize) {
        if !self.edit.is_active() {
            return;
        }
        // The literal text is committed first, so it is its own undo step.
        if !self.commit_burst() {
            return;
        }
        self.tex_request(Job::Inline { tex: tex.clone(), back }, &tex, false);
    }

    pub fn open_inline_popover(&mut self) {
        if self.edits_locked() {
            return;
        }
        if self.edit.active.as_ref().is_some_and(|e| matches!(e.kind, Kind::Title | Kind::Text | Kind::Html)) {
            self.eq.popover = Some(Popover::default());
        }
    }

    pub fn commit_inline_popover(&mut self) {
        let Some(p) = self.eq.popover.as_ref() else { return };
        let tex = p.source.clone();
        if tex.trim().is_empty() {
            self.eq.popover = None;
            return;
        }
        self.tex_request(Job::Inline { tex, back: 0 }, &p.source.clone(), false);
    }

    pub fn commit_content(&mut self, slide: usize, block: usize, kind: Kind, source: &str) {
        self.eq.cancel_content();
        let cmd = if kind == Kind::Html { "block.html" } else { "block.text" };
        let parts = split_dollars(source);
        if !parts.iter().any(|p| matches!(p, Part::Tex(_))) {
            self.run(cmd, json!({ "target": { "slide": slide, "block": block }, "html": source }));
            return;
        }
        // What the block already draws is reused; only new formulas go to the page.
        let html = self.session.block(slide, block).and_then(|b| b.editable_text()).map_or("", |(_, h)| h);
        let mut renders = HashMap::new();
        for e in lythos_model::inline_equations(html) {
            let span = &html[e.range.clone()];
            if let (Some(a), Some(b)) = (span.find('>'), span.rfind("</span>")) {
                renders.insert(e.tex, span[a + 1..b].to_owned());
            }
        }
        let mut waiting = HashSet::new();
        for p in &parts {
            if let Part::Tex(t) = p
                && !renders.contains_key(t)
                && waiting.insert(t)
                && self.tex_request(Job::Content(t.clone()), t, false).is_none()
            {
                self.eq.cancel_content();
                self.toast = Some(Toast::error("The stage is not running, so the formulas cannot be typeset."));
                return;
            }
        }
        self.eq.content_job = Some(ContentJob { slide, block, cmd, waiting: waiting.len(), parts, renders });
        self.content_finish();
    }

    fn content_result(&mut self, tex: &str, r: TexResult) {
        let Some(job) = self.eq.content_job.as_mut() else {
            return;
        };
        job.waiting = job.waiting.saturating_sub(1);
        match r.outcome {
            Ok(html) => {
                job.renders.insert(tex.to_owned(), html);
                self.content_finish();
            }
            Err(message) => {
                self.eq.cancel_content();
                self.toast =
                    Some(Toast::error(format!("“{tex}” does not typeset: {message}. Nothing was changed.")));
            }
        }
    }

    fn content_finish(&mut self) {
        let Some(job) = self.eq.content_job.take_if(|j| j.waiting == 0) else { return };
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

    pub fn apply_macros(&mut self, text: &str) {
        let mut macros = serde_json::Map::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some((name, body)) = line.split_once('=') else {
                self.toast = Some(Toast::error(format!("A macro is written \\name = expansion, not “{line}”.")));
                return;
            };
            macros.insert(name.trim().to_owned(), Value::String(body.trim().to_owned()));
        }
        let macros = if macros.is_empty() { Value::Null } else { Value::Object(macros) };
        if let Some(r) = self.run("inspect.equations", json!({})) {
            self.start_batch(macros, &r["equations"], false);
        }
    }

    pub fn convert_all_equations(&mut self) {
        if let Some(r) = self.run("equation.convert_all", json!({})) {
            self.start_batch(macros_json(self), &r["needed"], true);
        }
    }

    fn start_batch(&mut self, macros: Value, equations: &Value, convert: bool) {
        let mut seen = HashSet::new();
        let mut todo = Vec::new();
        for e in equations.as_array().into_iter().flatten() {
            let display = e["display"].as_bool().unwrap_or(false);
            let tex = e["tex"].as_str().unwrap_or_default();
            if (convert || !tex.trim().is_empty()) && seen.insert((display, tex)) {
                todo.push((display, tex.to_owned()));
            }
        }
        if convert && todo.is_empty() {
            self.toast = Some(Toast::info("There are no hand-written equations to convert."));
            return;
        }
        self.eq.cancel_macros();
        self.macro_step(MacroJob { macros, convert, todo, done: serde_json::Map::new() });
    }

    // Only one batch request is outstanding. The pending job owns its request ID.
    fn macro_step(&mut self, job: MacroJob) {
        if let Some((display, tex)) = job.todo.last() {
            if self.render_tex(Job::Macro, tex, *display, &job.macros).is_some() {
                self.eq.macro_job = Some(job);
            } else {
                self.toast = Some(Toast::error("The stage is not ready to typeset equations."));
            }
            return;
        }
        if job.convert {
            if let Some(r) = self.run("equation.convert_all", json!({ "renders": job.done })) {
                let n = r["converted"].as_u64().unwrap_or(0);
                self.toast = Some(Toast::info(format!(
                    "{n} equation{} converted to LaTeX.",
                    if n == 1 { "" } else { "s" }
                )));
            }
            return;
        }
        self.run("deck.macros", json!({ "macros": job.macros, "renders": job.done }));
    }

    fn macro_result(&mut self, r: TexResult) {
        let Some(mut job) = self.eq.macro_job.take() else { return };
        let Some((display, tex)) = job.todo.pop() else { return };
        match r.outcome {
            Ok(html) => {
                let key = lythos_engine::cmd::equation::render_key(display, &tex);
                job.done.insert(key, Value::String(html));
                self.macro_step(job);
            }
            Err(message) => {
                self.toast =
                    Some(Toast::error(format!("“{tex}” does not typeset: {message}. Nothing was changed.")));
            }
        }
    }
}
