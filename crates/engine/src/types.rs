//! Core value types, live renderer telemetry, selection and clipboard.

use serde::{Deserialize, Serialize};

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
    #[error(transparent)]
    Archive(#[from] lythos_archive::ArchiveError),
    #[error(transparent)]
    Model(#[from] lythos_model::ModelError),
    #[error("{0}. Repair or replace stage.json before editing the scene.")]
    InvalidStage(String),
    #[error("The document or revision changed. Review the new contents and retry.")]
    Stale,
    #[error("This file was changed by another program since it was opened here")]
    DiskConflict,
    #[error("“{0}” already exists. Confirm overwrite or choose another name.")]
    DestinationExists(String),
    #[error("A save for this deck or destination is still in progress. Wait for it to finish before retrying.")]
    SaveBusy,
    #[error("the proposed text failed the editability checks")]
    Refused(Vec<String>),
}

impl EngineError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownCommand(_) => "unknown_command",
            Self::Disabled(..) => "disabled",
            Self::BadParams { .. } => "bad_input",
            Self::NoDocument => "no_document",
            Self::Archive(lythos_archive::ArchiveError::Io { .. }) => "io",
            Self::Archive(_) => "archive",
            Self::Model(_) | Self::InvalidStage(_) => "malformed_member",
            Self::Stale => "stale_revision",
            Self::DiskConflict => "disk_conflict",
            Self::DestinationExists(_) => "destination_exists",
            Self::SaveBusy => "save_busy",
            Self::Refused(_) => "edit_refused",
            Self::Internal(..) => "internal",
            Self::Other(_) => "other",
        }
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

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

impl ShotInfo {
    /// A card begins at the first shot or a shot that doesn't continue the previous one.
    pub fn card_groups(shots: &[Self]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        let mut start = 0;
        shots.chunk_by(|_, next| next.same).map(move |group| {
            let end = start + group.len();
            let range = start..end;
            start = end;
            range
        })
    }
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rects {
    pub shot: usize,
    pub card: Option<CardRect>,
    /// Measured blocks for [`Self::card`]. Kept private so callers cannot read block
    /// measurements without checking which slide the page actually measured.
    blocks: Vec<BlockRect>,
    pub labels: Vec<LabelRect>,
    pub inset: Option<Rect>,
    pub ctl: Vec<CtlRect>,
}

impl Rects {
    pub fn for_card(shot: usize, card: CardRect, blocks: Vec<BlockRect>) -> Self {
        Self { shot, card: Some(card), blocks, ..Default::default() }
    }

    pub fn set_card_blocks(&mut self, card: CardRect, blocks: Vec<BlockRect>) {
        self.card = Some(card);
        self.blocks = blocks;
    }

    /// Block indices are local to the card the page measured.
    pub fn block(&self, slide: usize, block: usize) -> Option<&BlockRect> {
        self.blocks_for_slide(slide).iter().find(|r| r.index == block)
    }

    pub fn block_mut(&mut self, slide: usize, block: usize) -> Option<&mut BlockRect> {
        self.card.filter(|c| c.slide == slide)?;
        self.blocks.iter_mut().find(|r| r.index == block)
    }

    pub fn blocks_for_slide(&self, slide: usize) -> &[BlockRect] {
        if self.card.is_some_and(|c| c.slide == slide) { &self.blocks } else { &[] }
    }

    pub fn card_blocks(&self) -> Option<(usize, &[BlockRect])> {
        self.card.map(|c| (c.slide, self.blocks.as_slice()))
    }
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LabelInfo {
    pub id: String,
    /// The original string, the key in `text.json.labels`.
    pub text: String,
    #[serde(default)]
    pub cls: String,
    #[serde(default)]
    pub on: Vec<String>,
    #[serde(default)]
    pub delay: f64,
    #[serde(default)]
    pub added: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CtlRect {
    pub id: String,
    pub rect: Rect,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub ready: bool,
    /// How many times the page has listed the shots: it grows with every reload.
    pub listed: u64,
    pub shots: Vec<ShotInfo>,
    pub level: u8,
    pub groups: Vec<String>,
    pub labels: Vec<LabelInfo>,
    pub strings: Vec<String>,
    pub cur: usize,
    pub t: f64,
    pub phase: u8,
    pub travelling: bool,
    pub rects: Rects,
    pub errors: Vec<String>,
}

impl Live {
    /// The page's current shot. The selection can already point at the next one.
    pub fn current(&self) -> Option<&ShotInfo> {
        self.shots.get(self.cur)
    }

    /// Structural edits publish the expected listing immediately. Until the page
    /// confirms those indices, its previous navigation and measurements are stale.
    pub fn awaiting_shots(&self) -> bool {
        !self.ready && !self.shots.is_empty()
    }

    pub(crate) fn expect_reload(&mut self) {
        self.ready = false;
        self.rects = Rects::default();
    }

    pub(crate) fn matches_listing(&self, shots: &[ShotInfo]) -> bool {
        self.shots.len() == shots.len()
            && self.shots.iter().zip(shots).all(|(a, b)| a.key == b.key && a.card == b.card && a.same == b.same)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Goto { shot: usize, travel: bool },
    Key(&'static str),
    Time { t: f64 },
    Block { slide: usize, block: usize },
    Card { slide: usize },
    Reload,
    Stage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Target {
    /// A block of a card: `slide` is a 0-based card index and `block` a 0-based index.
    Block {
        slide: usize,
        block: usize,
    },
    /// 3D label ID in the form `<n>:<original text>`.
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
    pub shot: usize,
    pub targets: Vec<Target>,
}

impl Selection {
    /// Block positions in selection order, ignoring other kinds of targets.
    pub fn blocks(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.targets.iter().filter_map(|t| match t {
            Target::Block { slide, block } => Some((*slide, *block)),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BlockClip {
    pub blocks: Vec<lythos_model::Block>,
    /// `(media path, bytes)` for every picture among the blocks.
    #[serde(default)]
    pub media: Vec<(String, Vec<u8>)>,
}

pub const CLIP_MARKER: &str = "application/x-lythos-blocks:";

impl BlockClip {
    pub fn to_text(&self) -> String {
        format!("{CLIP_MARKER}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn from_text(t: &str) -> Option<BlockClip> {
        serde_json::from_str(t.strip_prefix(CLIP_MARKER)?).ok()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SlideClip {
    /// The deck they were taken from, which still has their scenes.
    pub deck: u64,
    pub cards: Vec<ClippedCard>,
    #[serde(default)]
    pub media: Vec<(String, Vec<u8>)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClippedCard {
    pub slide: lythos_model::Slide,
    /// The shots showing the card, in order; each `base` is the engine shot it stands on.
    pub shots: Vec<lythos_model::ShotOverride>,
}

pub const SLIDE_CLIP_MARKER: &str = "application/x-lythos-slides:";

impl SlideClip {
    pub fn to_text(&self) -> String {
        format!("{SLIDE_CLIP_MARKER}{}", serde_json::to_string(self).unwrap_or_default())
    }

    pub fn from_text(t: &str) -> Option<SlideClip> {
        serde_json::from_str(t.strip_prefix(SLIDE_CLIP_MARKER)?).ok()
    }
}

/// A positional edit is only valid against the document revision that resolved it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditContext {
    pub document: u64,
    pub revision: u64,
}
