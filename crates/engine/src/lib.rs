//! Document editing and undo history for the desktop app, CLI and MCP servers.
//!
//! Use [`Session::execute`] for JSON or [`Session::execute_typed`] for Rust [`Command`]s.
//! Both check the same [registry](command_specs). The session owns the documents and
//! queues [`Request`]s for the host, so edits can run without a browser.

pub mod camera;
pub mod cmd;
mod doc;
pub mod file_access;
pub mod guard;
mod history;
pub mod io;
pub mod recent;
pub mod recovery;
pub mod save;
mod session;
pub mod thumbs;
mod types;

pub use cmd::{Command, CommandInfo, CommandSpec, command_specs, find_command};
pub use doc::{DocState, PAGE_SIZES, StageDimensions, now_secs};
pub use history::{History, HistoryEntry, Snapshot, UNDO_BYTE_BUDGET, UNDO_LIMIT, unshared_bytes};
pub use lythos_archive as archive;
pub use lythos_model as model;
pub use session::Session;
pub use types::{
    BlockClip, BlockRect, CLIP_MARKER, CardRect, ClippedCard, CtlRect, EditContext, EngineError, LabelInfo,
    LabelRect, Live, Rect, Rects, Request, Result, SLIDE_CLIP_MARKER, Selection, ShotInfo, SlideClip, Target,
};
