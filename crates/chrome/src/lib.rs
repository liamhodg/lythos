//! The look of Lythos: DeckCraft's theme, code-drawn icons and ribbon widgets.
//!
//! Forked from `deckcraft-ui-egui` v0.20.0 (MIT OR Apache-2.0, see ATTRIBUTION.md). What is here
//! is the part of that frontend that is about looks, with every slide-specific piece removed.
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
