//! Headless document engine: session state, 200-step undo history, and the unified command bus.
//!
//! # Architecture
//!
//! `lythos-engine` owns all presentation state and editing semantics with **zero browser or GUI
//! dependencies** (`lythos-archive`, `lythos-model`, `lythos-web`, `lythos-export`, and this crate
//! build and run their full test suites headlessly).
//!
//! Every user-visible mutation — whether triggered by the egui ribbon, keyboard shortcuts, macOS
//! native menus, CLI subcommands, or either MCP server — flows through [`Session::execute`]:
//!
//! ```text
//! Caller (UI / CLI / MCP)
//!   └─▶ Session::execute(id, params)
//!         ├─ Validate CommandSpec::enabled
//!         ├─ Snapshot DocState onto undo stack (O(1) via Archive Bytes)
//!         ├─ Mutate Archive / DeckText / StageData via cmd::*
//!         └─ Queue Vec<Request> for stage synchronization
//! ```
//!
//! # Key Modules
//!
//! - [`cmd`]: stable command registry (115 commands), parameter DSL parser, and [`cmd::SetUnset`].
//! - [`camera`]: pure 3D camera geometry (orbit, pan, dolly, keyframe evaluation, [`camera::fit_camera`]).
//! - [`guard`]: editability invariant checker rejecting uneditable JS/CSS/SVG text from AI edits.
//! - [`io`] & [`file_access`]: checked filesystem gateway enforcing path-root confinement.
//! - [`recovery`], [`recent`], [`thumbs`]: AutoRecover snapshots, recent-deck list, and thumbnail fingerprints.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod camera;
pub mod cmd;
pub mod file_access;
pub mod guard;
pub mod io;
pub mod recent;
pub mod recovery;
pub mod thumbs;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use cmd::{CommandInfo, CommandSpec, command_specs, find_command};
pub use lythos_archive as archive;
pub use lythos_model as model;

use lythos_archive::{Archive, OpenReport};
use lythos_model::{DeckText, Level, StageData};

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    #[error("command `{0}` is not available right now: {1}")]
    Disabled(String, String),
    #[error("invalid parameters for `{cmd}`: {msg}")]
    BadParams { cmd: String, msg: String },
    #[error("no deck is open")]
    NoDocument,
    #[error("{0}")]
    Other(String),
    #[error("internal error in `{0}` (the deck was kept as it was): {1}")]
    Internal(String, String),
}

impl From<lythos_archive::ArchiveError> for EngineError {
    fn from(e: lythos_archive::ArchiveError) -> Self {
        EngineError::Other(e.to_string())
    }
}

impl From<lythos_model::ModelError> for EngineError {
    fn from(e: lythos_model::ModelError) -> Self {
        EngineError::Other(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// One shot of the running deck as the page reported it (`ready.shots`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShotInfo {
    pub key: String,
    #[serde(default)]
    pub same: bool,
    /// The 0-based card this shot shows.
    #[serde(default)]
    pub card: usize,
    #[serde(default)]
    pub show: Vec<String>,
    /// Shot time used for thumbnails and PDF; 7 s unless the deck says otherwise.
    #[serde(default = "default_poster")]
    pub poster: f64,
    #[serde(default, rename = "tMax")]
    pub t_max: Option<f64>,
    #[serde(default)]
    pub still: bool,
}

fn default_poster() -> f64 {
    7.0
}

/// A rectangle in stage pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

/// The rectangles the page tracks for the shot on show (`rects`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rects {
    pub shot: usize,
    pub card: Option<CardRect>,
    pub blocks: Vec<BlockRect>,
    pub labels: Vec<LabelRect>,
    pub inset: Option<Rect>,
    pub ctl: Vec<CtlRect>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CardRect {
    pub slide: usize,
    pub rect: Rect,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BlockRect {
    pub index: usize,
    pub rect: Rect,
    /// The block's computed font size in stage pixels, as the page draws it.
    #[serde(default, rename = "fontPx")]
    pub font_px: Option<f64>,
    /// The block's computed text appearance (`color`, `fontFamily`, `fontWeight`, `fontStyle`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub look: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LabelRect {
    /// `<n>:<original text>`; empty when the page did not say.
    #[serde(default)]
    pub id: String,
    pub text: String,
    pub rect: Rect,
    /// Where the label is anchored, in stage pixels (its box moved back by its offset).
    #[serde(default)]
    pub ax: Option<f64>,
    #[serde(default)]
    pub ay: Option<f64>,
}

/// A 3D label as the page listed it (`ready.labels`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LabelInfo {
    pub id: String,
    /// The original string, the key in `text.json.labels`.
    pub text: String,
    #[serde(default)]
    pub cls: String,
    /// Shot keys the label shows in.
    #[serde(default)]
    pub on: Vec<String>,
    #[serde(default)]
    pub delay: f64,
    /// Created in Lythos (`addLabels`).
    #[serde(default)]
    pub added: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CtlRect {
    pub id: String,
    pub rect: Rect,
}

/// What the running page has told the engine about the deck.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub ready: bool,
    /// How many times the page has listed the shots: it grows with every reload.
    pub listed: u64,
    pub shots: Vec<ShotInfo>,
    /// The editability level the page reports (1 when the engine does not expose its shots).
    pub level: u8,
    pub groups: Vec<String>,
    pub labels: Vec<LabelInfo>,
    /// The strings the page is drawing in the current shot (plot titles, legends, tick labels).
    pub strings: Vec<String>,
    pub cur: usize,
    pub t: f64,
    pub phase: u8,
    pub travelling: bool,
    pub rects: Rects,
    /// Script errors the page raised, newest last (the last 50 are kept).
    pub errors: Vec<String>,
}

/// Something the stage must do, asked for by a command. The interface forwards these as bridge
/// messages or key events; the engine has no browser in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Go to a shot: with camera travel, or settled at once.
    Goto { shot: usize, travel: bool },
    /// Press a deck key (`Right`, `Left`, `Home`, `End`, `Space`, `Enter`, `PageDown`, `PageUp`).
    Key(&'static str),
    /// Scrub the shot time.
    Time { t: f64 },
    /// One block changed: show it again. A deck without the runtime reloads instead.
    Block { slide: usize, block: usize },
    /// A whole card changed.
    Card { slide: usize },
    /// The archive changed in a way the running page cannot absorb (the runtime was installed,
    /// the cards were reordered): publish it again and reload every page, keeping the shot.
    Reload,
    /// `stage.json` changed in a way the page can absorb: send it the new data.
    Stage,
}

/// What can be selected on the stage (spec command `select.set`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Target {
    /// A block of a card: `slide` is a 0-based card index and `block` a 0-based index.
    Block {
        slide: usize,
        block: usize,
    },
    /// A 3D label by id (`<n>:<original text>`).
    Label {
        id: String,
    },
    Inset,
    Card {
        slide: usize,
    },
    Scene,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    /// The current shot, 0-based.
    pub shot: usize,
    pub targets: Vec<Target>,
}

/// Everything an undo step restores: the archive, whose members are shared `Bytes`, so holding a
/// snapshot costs only the members that differ from a neighbouring state. The parsed models are
/// derived from it again on restore.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub archive: Archive,
}

/// Bytes of `a` that `b` does not share: members that are absent from `b` or whose buffer is not
/// the same allocation. This is what keeping `a` alongside `b` actually costs.
pub fn unshared_bytes(a: &Archive, b: &Archive) -> u64 {
    retained_bytes(a, b, |_| false)
}

// Pending model writes still share the old bytes until the next sync.
fn retained_bytes(before: &Archive, after: &Archive, pending: impl Fn(&str) -> bool) -> u64 {
    before
        .iter()
        .filter(|(path, entry)| pending(path) || after.get(path).is_none_or(|other| !std::ptr::eq(entry.bytes.as_ref(), other.bytes.as_ref())))
        .map(|(_, entry)| entry.bytes.len() as u64)
        .sum()
}

#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    pub snapshot: Snapshot,
    pub selection: Selection,
    /// Bytes this step holds that its neighbouring state does not.
    pub cost: u64,
}

/// Undo limits: 200 steps or 256 MB, oldest dropped first.
pub const UNDO_LIMIT: usize = 200;
pub const UNDO_BYTE_BUDGET: u64 = 256 << 20;

#[derive(Clone, Debug)]
pub struct History {
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub limit: usize,
    pub byte_limit: u64,
}

impl Default for History {
    fn default() -> Self {
        History { undo: Vec::new(), redo: Vec::new(), limit: UNDO_LIMIT, byte_limit: UNDO_BYTE_BUDGET }
    }
}

impl History {
    /// Drop the oldest steps until the step count and the estimated memory are within limits.
    /// A step is costed by the archive bytes it holds that no newer state shares.
    fn trim(&mut self) {
        let mut bytes = 0;
        let mut keep = 0;
        for step in self.undo.iter().rev().take(self.limit) {
            bytes += step.cost;
            // Keep the newest step even when it alone exceeds the byte budget.
            if keep > 0 && bytes > self.byte_limit {
                break;
            }
            keep += 1;
        }
        self.undo.drain(..self.undo.len() - keep);
    }
}

/// One open deck.
#[derive(Clone, Debug)]
pub struct DocState {
    pub archive: Archive,
    /// The parsed `text.json`; the source of truth while the deck is open.
    pub text: Option<DeckText>,
    /// The parsed `stage.json`, if the deck has overrides.
    pub stage: Option<StageData>,
    /// Why `text.json` could not be used, with line and column.
    pub text_error: Option<String>,
    pub level: Level,
    /// Why the level is lower than the archive allows: the page and `text.json` disagree on the
    /// number of cards.
    pub level_note: Option<String>,
    /// Whether a page that shows a different number of cards than `text.json` has slides drops the
    /// deck to play-only. A deck made by "New from a deck" has one slide over many scenes on purpose.
    pub card_check: bool,
    pub report: OpenReport,
    pub selection: Selection,
    pub history: History,
    pub path: Option<String>,
    /// Imported from a folder, zip or standalone page: Save asks for a `.lys` path.
    pub imported: bool,
    pub revision: u64,
    pub saved_revision: u64,
    /// Size and modified time of the file as this deck last read or wrote it, to notice another
    /// program changing it underneath.
    pub disk_stamp: Option<(u64, std::time::SystemTime)>,
    /// What the running page reported; empty until it says `ready`.
    pub live: Live,
    pub uid: u64,
    pub title: String,
    text_dirty: bool,
    stage_dirty: bool,
}

/// Where the text of the first `<title>` element starts and ends.
fn title_span(html: &str) -> Option<(usize, usize)> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let from = open + lower[open..].find('>')? + 1;
    let to = from + lower[from..].find("</title")?;
    Some((from, to))
}

/// Page shapes on offer: the name, the page's width and height, and the width of the editor's
/// stage beside its 900 px height.
pub const PAGE_SIZES: [(&str, u32, u32, f64); 3] = [("16:9", 1920, 1080, 1600.0), ("16:10", 1728, 1080, 1440.0), ("4:3", 1440, 1080, 1200.0)];

/// Where the value of `data-size` on a page's `#stage` sits: only a page that carries it can
/// change its size.
fn size_span(html: &str) -> Option<(usize, usize)> {
    let open = html.find("<div id=\"stage\"")?;
    let tag = &html[open..open + html[open..].find('>')?];
    let from = open + tag.find("data-size=\"")? + "data-size=\"".len();
    Some((from, from + html[from..].find('"')?))
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl DocState {
    pub fn slide(&self, index: usize) -> Option<&model::Slide> {
        self.text.as_ref()?.slides.get(index)
    }

    pub fn block(&self, slide: usize, block: usize) -> Option<&model::Block> {
        self.slide(slide)?.blocks.get(block)
    }

    pub fn new(archive: Archive, report: OpenReport, path: Option<String>, title: String, imported: bool) -> Self {
        let mut d = DocState {
            archive,
            text: None,
            stage: None,
            text_error: None,
            level: Level::PlayOnly,
            level_note: None,
            card_check: true,
            report,
            selection: Selection::default(),
            history: History::default(),
            path,
            imported,
            revision: 1,
            saved_revision: 1,
            disk_stamp: None,
            live: Live::default(),
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            title,
            text_dirty: false,
            stage_dirty: false,
        };
        d.reparse();
        d
    }

    fn member_str(&self, path: &str) -> Option<&str> {
        std::str::from_utf8(&self.archive.get(path)?.bytes).ok()
    }

    fn archive_level(&self) -> Level {
        Level::from_members(
            self.archive.contains("index.html") && self.text.is_some(),
            self.member_str("app.js"),
            self.archive.contains("src/main.js"),
            self.archive.contains("package.json"),
        )
    }

    /// Parse the editable members and decide the level.
    pub fn reparse(&mut self) {
        (self.text, self.text_error) = match self.member_str("text.json").map(DeckText::parse) {
            Some(Ok(text)) => (Some(text), None),
            Some(Err(e)) => (None, Some(e.to_string())),
            None => (None, None),
        };
        self.stage = self.member_str("stage.json").and_then(|s| StageData::parse(s).ok());
        self.level = self.archive_level();
        self.level_note = None;
        self.text_dirty = false;
        self.stage_dirty = false;
        self.prune_selection();
    }

    /// Drop selected cards and blocks that the text no longer has.
    fn prune_selection(&mut self) {
        let slides = self.text.as_ref().map(|t| &t.slides);
        self.selection.targets.retain(|t| match t {
            Target::Block { slide, block } => slides.and_then(|s| s.get(*slide)).is_some_and(|sl| *block < sl.blocks.len()),
            Target::Card { slide } => slides.is_some_and(|s| *slide < s.len()),
            _ => true,
        });
    }

    /// A freshly loaded page whose cards do not match `text.json`: the deck is play-only, with
    /// the two counts as the reason.
    fn apply_card_check(&mut self) {
        if self.level_note.take().is_some() {
            self.level = self.archive_level();
        }
        if !self.card_check || self.live.shots.is_empty() || self.level == Level::PlayOnly {
            return;
        }
        let Some(slides) = self.text.as_ref().map(|t| t.slides.len()) else { return };
        let cards = self.live.shots.iter().map(|s| s.card).max().map_or(0, |m| m.saturating_add(1));
        if cards != slides {
            self.level = Level::PlayOnly;
            self.level_note = Some(format!(
                "text.json has {slides} slide{} but the page shows {cards} card{}",
                if slides == 1 { "" } else { "s" },
                if cards == 1 { "" } else { "s" }
            ));
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn title(&self) -> String {
        let base = self
            .path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_stem())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.title.clone());
        if self.imported { format!("{base} (imported)") } else { base }
    }

    /// The parsed card text, for editing.
    pub fn text_mut(&mut self) -> Result<&mut DeckText> {
        self.text
            .as_mut()
            .ok_or_else(|| EngineError::Other(self.text_error.clone().unwrap_or_else(|| "this deck has no card text (text.json)".into())))
    }

    /// Make sure the deck carries the runtime: `lythos.js` added and the
    /// page's own loader replaced by it. Applied the first time an edit needs a feature the
    /// original loader lacks; a no-op after that. Returns true when it changed the archive.
    pub fn ensure_runtime(&mut self) -> Result<bool> {
        let now = now_secs();
        let html = self.member_str("index.html").ok_or_else(|| EngineError::Other("the deck has no index.html".into()))?;
        match lythos_model::patch_loader(html) {
            lythos_model::LoaderPatch::AlreadyApplied => {
                if self.archive.get("lythos.js").is_none_or(|e| e.bytes[..] != *lythos_web::RUNTIME_JS.as_bytes()) {
                    self.archive.set("lythos.js", lythos_web::RUNTIME_JS.as_bytes().to_vec(), now)?;
                    return Ok(true);
                }
                Ok(false)
            }
            lythos_model::LoaderPatch::NotRecognised => Err(EngineError::Other(
                "This deck's loader is not recognised, so styles, boxes, pictures, notes and scene overrides are off. Plain text edits still work."
                    .into(),
            )),
            lythos_model::LoaderPatch::Applied(page) => {
                self.archive.set("index.html", page.into_bytes(), now)?;
                self.archive.set("lythos.js", lythos_web::RUNTIME_JS.as_bytes().to_vec(), now)?;
                Ok(true)
            }
        }
    }

    /// The text of the page's `<title>`.
    pub fn page_title(&self) -> Option<String> {
        let html = self.member_str("index.html")?;
        let (from, to) = title_span(html)?;
        Some(html[from..to].trim().replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    }

    pub(crate) fn set_page_title(&mut self, title: &str) -> Result<()> {
        let mut html = self.member_str("index.html").ok_or_else(|| EngineError::Other("the deck has no index.html".into()))?.to_owned();
        let text = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        match title_span(&html) {
            Some((from, to)) => html.replace_range(from..to, &text),
            None => {
                // After `<head>`, or at the top of a page that has none.
                let lower = html.to_ascii_lowercase();
                let at = lower.find("<head>").map(|i| i + 6).or_else(|| lower.find("<body")).unwrap_or(0);
                html.insert_str(at, &format!("<title>{text}</title>"));
            }
        }
        self.archive.set("index.html", html.into_bytes(), now_secs())?;
        Ok(())
    }

    /// Which of [`PAGE_SIZES`] the deck's page is, when the deck lets it be chosen.
    pub fn page_size(&self) -> Option<usize> {
        let html = self.member_str("index.html")?;
        let (from, to) = size_span(html)?;
        let (w, h) = html[from..to].split_once('x')?;
        let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
        PAGE_SIZES.iter().position(|p| p.1 == w && p.2 == h)
    }

    /// Give the page and the editor's stage one of [`PAGE_SIZES`].
    pub(crate) fn set_page_size(&mut self, i: usize) -> Result<()> {
        let mut html = self.member_str("index.html").ok_or_else(|| EngineError::Other("the deck has no index.html".into()))?.to_owned();
        let (from, to) = size_span(&html).ok_or_else(|| EngineError::Other("this deck's page size is set by its own files".into()))?;
        let (_, w, h, stage_w) = PAGE_SIZES[i];
        html.replace_range(from..to, &format!("{w}x{h}"));
        self.archive.set("index.html", html.into_bytes(), now_secs())?;
        let mut st = self.stage.take().unwrap_or_default();
        // The first shape is the stage's own default, so it is not written down.
        st.stage = (i != 0).then_some(lythos_model::StageSize { w: stage_w, h: 900.0 });
        self.stage = Some(st);
        self.touch_stage();
        Ok(())
    }

    /// Bring a runtime the deck already carries up to date.
    pub fn refresh_runtime(&mut self) -> Result<()> {
        if self.archive.get("lythos.js").is_some_and(|e| e.bytes[..] != *lythos_web::RUNTIME_JS.as_bytes()) {
            self.archive.set("lythos.js", lythos_web::RUNTIME_JS.as_bytes().to_vec(), now_secs())?;
        }
        Ok(())
    }

    pub fn has_runtime(&self) -> bool {
        self.archive.contains("lythos.js")
    }

    pub fn touch_text(&mut self) {
        self.text_dirty = true;
    }

    pub fn touch_stage(&mut self) {
        self.stage_dirty = true;
    }

    /// Write the parsed models back into the archive (lazily: on save, for File > Info and when the
    /// stage requests the file). An empty `stage.json` is removed.
    pub fn sync_models(&mut self) -> Result<()> {
        let now = now_secs();
        if self.text_dirty {
            if let Some(t) = &self.text {
                self.archive.set("text.json", t.to_json().into_bytes(), now)?;
            }
            self.text_dirty = false;
        }
        if self.stage_dirty {
            match &mut self.stage {
                Some(s) if !s.is_empty() => {
                    s.prune();
                    self.archive.set("stage.json", s.to_json().into_bytes(), now)?;
                }
                _ => {
                    self.archive.remove("stage.json");
                    self.stage = None;
                }
            }
            self.stage_dirty = false;
        }
        Ok(())
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot { archive: self.archive.clone() }
    }

    /// Swap the current state with an undo or redo entry. The file path belongs to the tab.
    fn swap_history(&mut self, step: &mut HistoryEntry) -> Vec<Request> {
        let before_text = self.text.take();
        let before = &mut step.snapshot;
        step.cost = unshared_bytes(&self.archive, &before.archive);
        std::mem::swap(&mut self.archive, &mut before.archive);
        std::mem::swap(&mut self.archive.source, &mut before.archive.source);
        self.revision += 1;
        std::mem::swap(&mut self.selection, &mut step.selection);
        self.reparse();
        requests_after(&before.archive, before_text.as_ref(), self)
    }
}

/// What the stage must redraw after the deck went from `before` to the document's current state:
/// a reload when anything but card text changed (the runtime came or went, members changed, the
/// slide count changed), otherwise just the cards that differ.
fn requests_after(before_archive: &Archive, before_text: Option<&DeckText>, now: &DocState) -> Vec<Request> {
    let others_differ = before_archive.iter().filter(|(p, _)| *p != "text.json").any(|(p, e)| now.archive.get(p).is_none_or(|n| n.bytes != e.bytes))
        || now.archive.iter().filter(|(p, _)| *p != "text.json").any(|(p, _)| !before_archive.contains(p));
    let (Some(a), Some(b)) = (before_text, now.text.as_ref()) else { return vec![Request::Reload] };
    // Label text and other deck-wide entries are read once, when the page loads.
    if others_differ || a.slides.len() != b.slides.len() || a.labels != b.labels || a.extra != b.extra {
        return vec![Request::Reload];
    }
    a.slides.iter().zip(&b.slides).enumerate().filter(|(_, (x, y))| x != y).map(|(i, _)| Request::Card { slide: i }).collect()
}

/// Blocks on the app's clipboard, with the bytes of the pictures they refer to. This is the
/// `application/x-lythos-blocks` format: a JSON array of blocks, with media for
/// pictures.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BlockClip {
    pub blocks: Vec<lythos_model::Block>,
    /// `(media path, bytes)` for every picture among the blocks.
    #[serde(default)]
    pub media: Vec<(String, Vec<u8>)>,
}

/// The text the system clipboard carries for blocks, so they can be pasted into another window.
pub const CLIP_MARKER: &str = "application/x-lythos-blocks:";

impl BlockClip {
    /// Encode for the system clipboard as marker-prefixed JSON.
    pub fn to_text(&self) -> String {
        format!("{CLIP_MARKER}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn from_text(t: &str) -> Option<BlockClip> {
        serde_json::from_str(t.strip_prefix(CLIP_MARKER)?).ok()
    }
}

/// Whole slides on the app's clipboard: each card with its shots, and the pictures on it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SlideClip {
    /// The deck they were taken from, which still has their scenes.
    pub deck: u64,
    pub cards: Vec<ClippedCard>,
    /// `(media path, bytes)` for every picture on them.
    #[serde(default)]
    pub media: Vec<(String, Vec<u8>)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClippedCard {
    pub slide: lythos_model::Slide,
    /// The shots showing the card, in order; each `base` is the engine shot it stands on.
    pub shots: Vec<lythos_model::ShotOverride>,
}

/// As [`CLIP_MARKER`], for whole slides.
pub const SLIDE_CLIP_MARKER: &str = "application/x-lythos-slides:";

impl SlideClip {
    pub fn to_text(&self) -> String {
        format!("{SLIDE_CLIP_MARKER}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn from_text(t: &str) -> Option<SlideClip> {
        serde_json::from_str(t.strip_prefix(SLIDE_CLIP_MARKER)?).ok()
    }
}

/// A command that ran, for replay and the control channel.
#[derive(Clone, Debug, Serialize)]
pub struct JournalEntry {
    pub id: String,
    pub params: Value,
}

/// Why KaTeX refused a formula.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TexError {
    pub message: String,
    /// Where in the source the problem starts, in characters from 0.
    pub position: Option<usize>,
    pub length: usize,
}

/// Typesets LaTeX. The engine never calls KaTeX itself: the app implements this
/// over the stage page, tests use a stub. The return value is KaTeX's HTML, without the wrapper.
pub trait TexRenderer {
    fn render(&self, tex: &str, display: bool) -> std::result::Result<String, TexError>;
}

#[derive(Default)]
pub struct Session {
    /// AutoRecover's bookkeeping; the interface calls `recovery_tick` while it runs.
    pub recovery: recovery::Recovery,
    /// The decks opened or saved lately (File > Recent).
    pub recent: recent::Recent,
    /// Typesets equations when a command gets source without its HTML.
    pub renderer: Option<Box<dyn TexRenderer>>,
    /// Blocks cut or copied inside the app, with the pictures they use.
    pub clipboard: Option<BlockClip>,
    /// Slides cut or copied, apart from the blocks so that neither loses the other.
    pub slide_clipboard: Option<SlideClip>,
    /// Shot thumbnails the interface has rendered, per document; a save stores them in the deck
    /// (`.lythos/`) so the next open shows them at once.
    pub thumbs: std::collections::HashMap<u64, thumbs::ThumbCache>,
    docs: Vec<DocState>,
    active: Option<usize>,
    pub journal: Vec<JournalEntry>,
    /// Stage requests commands made; the interface takes them with [`Session::take_requests`].
    requests: Vec<Request>,
    untitled: usize,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// Write AutoRecover copies that are due.
    pub fn recovery_tick(&mut self, now: std::time::Instant) -> usize {
        self.recovery.tick(&mut self.docs, now)
    }

    /// Explicitly discarding edits on quit also discards this session's AutoRecover copies.
    pub fn discard_recovery(&mut self) {
        for doc in &self.docs {
            self.recovery.forget(doc.uid);
        }
    }

    pub fn documents(&self) -> &[DocState] {
        &self.docs
    }
    pub fn documents_mut(&mut self) -> &mut [DocState] {
        &mut self.docs
    }
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }
    pub fn active(&self) -> Option<&DocState> {
        self.active.and_then(|i| self.docs.get(i))
    }
    /// Look up a block on the active deck, including during a page reload.
    pub fn block(&self, slide: usize, block: usize) -> Option<&model::Block> {
        self.active()?.block(slide, block)
    }

    pub fn active_mut(&mut self) -> Option<&mut DocState> {
        self.active.and_then(|i| self.docs.get_mut(i))
    }
    pub fn doc(&self) -> Result<&DocState> {
        self.active().ok_or(EngineError::NoDocument)
    }
    pub fn doc_mut(&mut self) -> Result<&mut DocState> {
        self.active_mut().ok_or(EngineError::NoDocument)
    }

    pub fn set_active(&mut self, i: usize) {
        if i < self.docs.len() {
            self.active = Some(i);
        }
    }

    pub fn add_document(&mut self, d: DocState) -> usize {
        self.docs.push(d);
        let i = self.docs.len() - 1;
        self.active = Some(i);
        i
    }

    pub fn close_document(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        let uid = self.docs.remove(i).uid;
        self.recovery.forget(uid);
        self.thumbs.remove(&uid);
        self.active = self.active.and_then(|active| {
            let index = if active > i { active - 1 } else { active };
            self.docs.len().checked_sub(1).map(|last| index.min(last))
        });
    }

    pub fn document(&self, uid: u64) -> Option<&DocState> {
        self.docs.iter().find(|d| d.uid == uid)
    }

    pub fn document_mut(&mut self, uid: u64) -> Option<&mut DocState> {
        self.docs.iter_mut().find(|d| d.uid == uid)
    }

    pub fn push_request(&mut self, r: Request) {
        self.requests.push(r);
    }

    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// The page of document `uid` said it is ready: it lists the deck's shots.
    pub fn stage_ready(&mut self, uid: u64, shots: Vec<ShotInfo>, level: u8, groups: Vec<String>) {
        if let Some(d) = self.document_mut(uid) {
            d.live.ready = true;
            d.live.listed += 1;
            d.live.shots = shots;
            d.live.level = level;
            d.live.groups = groups;
            d.apply_card_check();
            d.live.cur = d.live.cur.min(d.live.shots.len().saturating_sub(1));
            d.selection.shot = d.live.cur;
        }
    }

    /// The labels the page listed.
    pub fn stage_labels(&mut self, uid: u64, labels: Vec<LabelInfo>) {
        if let Some(d) = self.document_mut(uid) {
            d.live.labels = labels;
        }
    }

    pub fn stage_strings(&mut self, uid: u64, strings: Vec<String>) {
        if let Some(d) = self.document_mut(uid) {
            d.live.strings = strings;
        }
    }

    /// The page moved to another shot by itself (a key, a click on its own arrows).
    pub fn stage_nav(&mut self, uid: u64, shot: usize) {
        if let Some(d) = self.document_mut(uid) {
            d.live.cur = shot;
            d.selection.shot = shot;
        }
    }

    pub fn stage_time(&mut self, uid: u64, shot: usize, t: f64, phase: u8, travelling: bool) {
        if let Some(d) = self.document_mut(uid) {
            d.live.cur = shot;
            d.live.t = t;
            d.live.phase = phase;
            d.live.travelling = travelling;
        }
    }

    pub fn stage_rects(&mut self, uid: u64, rects: Rects) {
        if let Some(d) = self.document_mut(uid) {
            d.live.rects = rects;
        }
    }

    pub fn stage_error(&mut self, uid: u64, message: String) {
        if let Some(d) = self.document_mut(uid) {
            d.live.errors.push(message);
            let n = d.live.errors.len();
            if n > 50 {
                d.live.errors.drain(..n - 50);
            }
        }
    }

    pub fn next_untitled(&mut self) -> String {
        self.untitled += 1;
        format!("Deck {}", self.untitled)
    }

    /// Run a command by id. The deck is never left half-changed: a failed
    /// mutating command restores what it started from.
    pub fn execute(&mut self, id: &str, params: &Value) -> Result<Value> {
        let spec = find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_owned()))?;
        if let Err(why) = (spec.enabled)(self) {
            return Err(EngineError::Disabled(id.to_owned(), why));
        }
        let params = if params.is_null() { &Value::Object(Default::default()) } else { params };
        let out = (spec.run)(self, params)?;
        if spec.journal {
            self.journal.push(JournalEntry { id: id.to_owned(), params: params.clone() });
        }
        Ok(out)
    }

    pub fn commands(&self) -> Vec<CommandInfo> {
        command_specs().iter().map(|c| c.info(self)).collect()
    }

    /// One undoable change to the active deck. `f` mutates the deck; on error everything it did
    /// is rolled back, on success the previous state becomes one undo step and redo is cleared.
    pub fn edit<T>(&mut self, label: &str, f: impl FnOnce(&mut DocState) -> Result<T>) -> Result<T> {
        let d = self.doc_mut()?;
        d.sync_models()?;
        let before = d.snapshot();
        let selection = d.selection.clone();
        let card_mismatch = d.level_note.is_some();
        match f(d) {
            Ok(v) => {
                let cost = retained_bytes(&before.archive, &d.archive, |path| match path {
                    "text.json" => d.text_dirty,
                    "stage.json" => d.stage_dirty,
                    _ => false,
                });
                d.history.undo.push(HistoryEntry { label: label.to_owned(), snapshot: before, selection, cost });
                d.history.redo.clear();
                d.history.trim();
                d.revision += 1;
                Ok(v)
            }
            Err(e) => {
                d.archive = before.archive;
                d.selection = selection;
                d.reparse();
                if card_mismatch {
                    d.apply_card_check();
                }
                Err(e)
            }
        }
    }

    pub fn undo(&mut self) -> Result<String> {
        self.move_history(false)
    }

    pub fn redo(&mut self) -> Result<String> {
        self.move_history(true)
    }

    fn move_history(&mut self, redo: bool) -> Result<String> {
        let d = self.doc_mut()?;
        d.sync_models()?;
        let mut step = if redo {
            d.history.redo.pop().ok_or_else(|| EngineError::Other("nothing to redo".into()))?
        } else {
            d.history.undo.pop().ok_or_else(|| EngineError::Other("nothing to undo".into()))?
        };
        let label = step.label.clone();
        let requests = d.swap_history(&mut step);
        if redo {
            d.history.undo.push(step);
            d.history.trim();
        } else {
            d.history.redo.push(step);
        }
        self.requests.extend(requests);
        Ok(label)
    }
}
