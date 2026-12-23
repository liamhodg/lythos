//! The stage host built on the Chromium Embedded Framework.
//!
//! One native process draws the interface; Chromium helper processes run the deck off-screen and
//! hand back finished frames. A deck is served from memory over the `lys` scheme, so nothing is
//! unpacked to disk. `lythos-archive`, `lythos-model` and `lythos-engine` never link this crate.

mod gpu;
mod osr;
mod runtime;
mod scheme;
mod stage;

pub use runtime::{Boot, Runtime, boot, run_helper, set_wake};
pub use stage::CefStage;
