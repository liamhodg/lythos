//! The data a deck's author and Lythos share: card content in `text.json`,
//! scene overrides in `stage.json`. Both are plain JSON a person can still edit by hand, and
//! unknown keys at every level survive a load and save.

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
pub use patch::{HOOK_MARK, KATEX_LINK, LoaderPatch, Patched, RUNTIME_TAG, patch_engine, patch_katex_link, patch_loader};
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
    #[error("{member} is not valid JSON at line {line}, column {column}: {message}")]
    Json { member: &'static str, line: usize, column: usize, message: String },
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(member: &'static str, s: &str) -> Result<T, ModelError> {
    serde_json::from_str(s).map_err(|e| ModelError::Json { member, line: e.line(), column: e.column(), message: e.to_string() })
}

/// `text.json` and `stage.json` are written with a one-space indent, keys in insertion order, a
/// trailing newline, and UTF-8 without escaping non-ASCII. This matches the reference file, so
/// diffs stay small.
pub(crate) fn to_pretty<T: Serialize>(v: &T) -> String {
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    if v.serialize(&mut ser).is_err() {
        return String::new();
    }
    buf.push(b'\n');
    String::from_utf8(buf).unwrap_or_default()
}
