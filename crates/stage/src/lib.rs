//! Chromium Embedded Framework (CEF) implementation of [`lythos_ui::StageHost`].
//!
//! # Architecture
//!
//! `lythos-stage` is the **sole crate in the workspace that drives the CEF runtime** (`apps/lythos`
//! also uses `cef::build_util` for `lythos-bundle`). Keeping Chromium isolated behind
//! [`lythos_ui::StageHost`] allows the archive, model, engine, export, chrome, UI, and platform
//! crates to compile and test headlessly without a browser runtime. Along with `lythos-platform`,
//! this crate relaxes `unsafe_code` to `"deny"` solely for documented CEF buffer and macOS
//! Metal/`IOSurface` FFI blocks.
//!
//! # Process & Rendering Pipeline
//!
//! - `runtime`: initializes CEF, launches `lythos-helper` renderer subprocesses, and forwards
//!   paint wakeups to the native event loop.
//! - `scheme`: serves in-memory [`lythos_archive::Archive`] members over the custom `lys://`
//!   scheme (zero disk unpacking), injects `/__lys/shim.js`, serves lazy `/__lys/katex.min.js`,
//!   and receives renderer events on `POST /__lys/msg`.
//! - `osr` & `gpu`: captures off-screen WebGL/DOM frames via zero-copy macOS `IOSurface`
//!   import into shared `wgpu` textures (with BGRA software fallback and crash recovery).
//! - [`CefStage`]: manages concurrent `Live`, `Thumb`, and `Export` browser instances and maps
//!   pointer, wheel, keyboard, and IME composition events across macOS, Linux, and Windows.

mod gpu;
mod osr;
mod runtime;
mod scheme;
mod stage;

pub use runtime::{Boot, Runtime, boot, run_helper, set_wake};
pub use stage::CefStage;
