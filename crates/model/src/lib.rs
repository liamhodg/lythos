//! Declarative data schemas, HTML/LaTeX markup processors, and idempotent deck patchers.
//!
//! # Architecture
//!
//! `lythos-model` is a leaf runtime crate with no workspace, session, UI, or browser
//! dependencies (`lythos-archive` is used only in dev-tests). It defines the JSON file formats
//! that both human authors and Lythos share:
//!
//! - [`DeckText`] (`text.json`): slide cards, ordered [`Block`] elements, and label rewrites.
//! - [`StageData`] (`stage.json`): 3D camera keyframes ([`CamOverride`]), shot timing/visibility
//!   ([`ShotOverride`]), 3D label offsets ([`LabelOverride`]), LaTeX macros, and CSS variables.
//! - [`Level`] (`0..=3`): graceful editability classification (`PlayOnly`, `Text`, `Scene`, `Code`).
//! - [`html`] & [`BoxKind`]: restricted inline HTML normalization ([`normalise_inline`]), active
//!   content stripping ([`strip_active`]), and the 12 structured slide box templates.
//! - [`display_html`], [`inline_html`], [`legacy_to_tex`]: lossless KaTeX `data-tex` round-tripping.
//! - [`patch_loader`], [`patch_engine`], [`patch_katex_link`]: idempotent text patchers that
//!   upgrade hand-authored decks on first edit without disturbing unrelated lines.
//!
//! # Invariants
//!
//! Top-level and primary element schemas ([`DeckText`], [`Slide`], [`Block`], [`StageData`],
//! [`ShotOverride`], [`LabelOverride`]) carry `#[serde(flatten)] extra` maps and serialize with
//! 1-space indentation in preserved key order so unknown hand-authored fields survive load/save
//! cycles.

mod boxes;
pub mod html;
mod level;
mod media;
mod patch;
mod stage;
mod tex;
mod text;

pub use boxes::{BoxKind, ItemOp, Part, Split, edit_items, items as box_items, parts as box_parts, recognise as recognise_box, split as split_box};
pub use html::{normalise_inline, strip_active};
pub use level::{Anchors, Level, classify, find_anchor_lines};
pub use media::{image_ext, image_size, media_path};
pub use patch::{HOOK_MARK, KATEX_LINK, LoaderPatch, Patched, RUNTIME_TAG, engine_hooks, patch_engine, patch_katex_link, patch_loader};
pub use stage::{CamKey, CamOverride, LabelOverride, ShotOverride, StageData, StageSize, Travel};
pub use tex::{
    Inline, LegacyInline, data_tex, display_html, inline_equations, inline_html, is_legacy_equation, legacy_inlines, legacy_to_tex, replace_inline,
    replace_legacy,
};
pub use text::{Block, BlockBox, Common, DeckText, Kind, Slide, SlideBox};

use serde::Serialize;

/// Errors from reading or writing the JSON members.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("stage.json uses unsupported schema version {0} (expected 1)")]
    StageVersion(u32),
    #[error("Cannot encode {member}: {source}")]
    Encode { member: &'static str, source: serde_json::Error },
    #[error("Invalid UTF-8 in encoded JSON: {0}")]
    Encoding(#[from] std::string::FromUtf8Error),
    #[error("{member} is not valid JSON at line {line}, column {column}: {message}")]
    Json { member: &'static str, line: usize, column: usize, message: String },
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(member: &'static str, s: &str) -> Result<T, ModelError> {
    serde_json::from_str(s).map_err(|e| ModelError::Json { member, line: e.line(), column: e.column(), message: e.to_string() })
}

/// `text.json` and `stage.json` are written with a one-space indent, keys in insertion order, a
/// trailing newline, and UTF-8 without escaping non-ASCII. This matches the reference file, so
/// diffs stay small.
pub(crate) fn to_pretty<T: Serialize>(member: &'static str, v: &T) -> Result<String, ModelError> {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    v.serialize(&mut ser).map_err(|source| ModelError::Encode { member, source })?;
    buf.push(b'\n');
    Ok(String::from_utf8(buf)?)
}
