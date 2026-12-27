//! Visual design system for Lythos: theme tokens, procedural vector icons, and ribbon widgets.
//!
//! # Architecture
//!
//! `lythos-chrome` is a pure egui presentation library with zero document or engine state.
//! Forked from `deckcraft-ui-egui` v0.20.0 (`MIT OR Apache-2.0`; see `ATTRIBUTION.md`) with all
//! deck-specific logic removed:
//!
//! - [`theme`]: light/dark color [`theme::Tokens`], typography, and embedded Inter font faces.
//! - [`icons`]: 24×24 procedural vector [`icons::Icon`] drawings rendered via egui painter primitives.
//! - [`widgets`]: Office-style ribbon controls (`big_button`, `split_menu`, `segmented`, `pill_tabs`).
//! - [`clock`] & [`flavor`]: monotonic UI timer and application branding metadata.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod icons;
pub mod theme;
pub mod widgets;

pub mod clock {
    static CLOCK_ORIGIN: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();

    /// Monotonic seconds since the first call.
    pub fn monotonic_secs() -> f64 {
        CLOCK_ORIGIN.get_or_init(web_time::Instant::now).elapsed().as_secs_f64()
    }

    /// Monotonic milliseconds. Kept for status/toast durations and frame timings; never wall time.
    pub fn now_ms() -> f64 {
        monotonic_secs() * 1000.0
    }
}

pub mod flavor {
    /// The display name.
    pub const fn app_name() -> &'static str {
        "Lythos"
    }

    /// The version the binary was built as.
    pub const fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
}
