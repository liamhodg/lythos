//! Off-screen Chromium implementation of [`lythos_ui::StageHost`]. Each browser reads
//! from an in-memory archive over `lys://`. Native buffer access stays inside CEF callbacks.

mod gpu;
mod osr;
mod runtime;
mod scheme;
mod stage;

pub use runtime::{Boot, Runtime, boot, run_helper, set_wake};
pub use stage::CefStage;
