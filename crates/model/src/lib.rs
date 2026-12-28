//! Deck formats and markup. [`DeckText`] describes `text.json` and [`StageData`]
//! describes `stage.json`. [`Level`] determines which edits a deck supports.
//!
//! Preserve the flattened `extra` maps when editing slides, blocks and overrides.
//! They carry unknown fields through a load and save. The loader and engine
//! patches are idempotent so older decks can be upgraded on their first edit.

mod boxes;
pub mod html;
mod level;
mod media;
mod patch;
mod stage;
mod tex;
mod text;

pub use boxes::{
    BoxKind, ItemOp, Part, Split, edit_items, items as box_items, parts as box_parts, recognise as recognise_box,
    split as split_box,
};
pub use html::{normalise_inline, strip_active};
pub use level::{Anchors, Level, classify, find_anchor_lines};
pub use media::{image_ext, image_size, media_path};
pub use patch::{
    HOOK_MARK, KATEX_LINK, LoaderPatch, Patched, RUNTIME_TAG, engine_hooks, patch_engine, patch_katex_link,
    patch_loader,
};
pub use stage::{CamKey, CamOverride, LabelOverride, ShotOverride, StageData, StageSize, Travel};
pub use tex::{
    Inline, LegacyInline, data_tex, display_html, dollar_formulas, inline_equations, inline_html,
    is_legacy_equation, legacy_inlines, legacy_to_tex, replace_inline, replace_legacy,
};
pub use text::{Block, BlockBox, DeckText, Kind, Slide, SlideBox};

use serde::Serialize;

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
    serde_json::from_str(s).map_err(|e| ModelError::Json {
        member,
        line: e.line(),
        column: e.column(),
        message: e.to_string(),
    })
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
