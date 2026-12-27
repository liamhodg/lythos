//! Native `egui` editor frontend driving `lythos-engine` over an abstract [`stage::StageHost`].
//!
//! # Architecture
//!
//! `lythos-ui` coordinates all interactive workflows without linking Chromium directly (unit and
//! integration tests run headlessly against [`stage::NullStage`]):
//!
//! - [`LythosApp`]: central controller owning [`lythos_engine::Session`], stage synchronization,
//!   inline text editing bursts, and undo-safe command dispatch.
//! - Chrome & formatting: `chrome`, `tabs`, `bars`, `cards`, `sorter`, `timeline`, `menu`,
//!   `backstage`, `pane`, `format`, `colour`, `arrange`, and `drag`/`gesture` stage manipulation.
//! - Equations, code & 3D scene: [`equation`] (LaTeX editor + async KaTeX render queue), `code`
//!   (inline code sidebar), [`scene`] (3D camera orbit/pan/dolly, label placement), [`present`],
//!   and [`export_job`].
//! - AI sidebar: `chat`, `agent` (`Gemini` via `agy acp`, `Codex`, `Pi`), `gemini`, `fetch`,
//!   `inspect`, `import`, and `chat_mcp` (localhost Bearer-authenticated HTTP JSON-RPC MCP server).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod agent;
mod app;
pub mod arrange;
pub mod backstage;
pub mod bars;
pub mod bridge;
pub mod cards;
mod chat;
mod chat_mcp;
mod chrome;
mod code;
pub mod colour;
mod documents;
mod drag;
pub mod equation;
pub mod export_job;
mod fetch;
pub mod format;
pub mod framework;
mod gemini;
pub mod gesture;
mod import;
mod inspect;
pub mod menu;
pub mod pane;
mod picks;
mod picture;
pub mod present;
pub mod scene;
pub mod services;
pub mod shell;
pub mod sorter;
pub mod stage;
pub mod state;
pub mod tabs;
mod tex_commands;
pub mod texture;
pub mod thumbs;
pub mod timeline;
pub mod toast;

pub use agent::Agent;
pub use app::{Dialog, Editing, LythosApp, stage_size};
pub use chat::Line as ChatLine;
pub use lythos_chrome::{clock, flavor, icons, theme};
pub use present::From as ShowFrom;
pub use services::Services;
pub use stage::{KeyMods, NullLog, NullStage, PageId, PageRole, StageHost, StageInput, StageKey};

/// The graphics library the stage's shared frames are expressed in.
pub use egui_wgpu::wgpu;
