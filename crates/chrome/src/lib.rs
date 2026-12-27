//! Lythos [`theme`], vector [`icons`] and ribbon [`widgets`] for egui.
//! Callers supply the display state and handle the responses.
//!
//! Forked from `deckcraft-ui-egui` v0.20.0 (`MIT OR Apache-2.0`). See `ATTRIBUTION.md`.

pub mod icons;
pub mod theme;
pub mod widgets;

pub mod clock {
    static CLOCK_ORIGIN: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();

    /// Monotonic seconds since the first call.
    pub fn monotonic_secs() -> f64 {
        CLOCK_ORIGIN.get_or_init(web_time::Instant::now).elapsed().as_secs_f64()
    }

    pub fn now_ms() -> f64 {
        monotonic_secs() * 1000.0
    }
}

pub mod flavor {
    pub const fn app_name() -> &'static str {
        "Lythos"
    }

    pub const fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
}
