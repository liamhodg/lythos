//! Lythos's egui frontend: a ribbon, card panel and status bar around the running deck, all
//! driving `lythos-engine` through its command registry. The deck itself is drawn by a browser
//! behind the [`stage::StageHost`] trait.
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
mod chrome;
mod code;
pub mod colour;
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
mod mcp;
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
