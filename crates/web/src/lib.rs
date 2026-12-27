//! Embedded browser runtime, starter deck templates, MIME registry, and KaTeX font subsetter.
//!
//! # Architecture
//!
//! `lythos-web` is a static asset crate with zero workspace or browser dependencies (compiled
//! directly into the binary; no browser or filesystem access required at runtime). It supplies:
//!
//! - [`RUNTIME_JS`]: classic dependency-free `lythos.js` + `hold.js` runtime copied into edited
//!   decks so saved `.lys` files play identically in any standalone browser.
//! - [`THEMES`] & [`template_files`]: the five built-in presentation themes (`Parchment`,
//!   `Harbour`, `Pinboard`, `Marigold`, `Bookends`) paired with the Three.js scene framework.
//! - [`katex`]: the bundled KaTeX typesetter (`/__lys/katex.min.js`) and an on-demand CSS builder
//!   ([`katex::stylesheet`]) that inlines base WOFF2 math fonts plus only the optional families
//!   actually referenced by a deck's equations.
//! - [`mime`]: shared content-type table used by both the `lys://` scheme handler and HTML export.

/// `lythos.js`: one dependency-free classic script. It is copied into the archive unchanged
/// the first time an edit needs it, and exposes `window.LYS`.
pub const RUNTIME_JS: &str = concat!(include_str!("../runtime/lythos.js"), include_str!("../runtime/hold.js"));

pub mod katex;
mod themes;
pub use themes::{THEMES, Theme, theme};

/// The deck that File > New copies in one of the [`THEMES`]: a page, a title
/// slide, the module framework with one example scene (both Lythos hooks live in `lib/film.js`),
/// and the runtime. `(member, bytes)`.
pub fn template_files(theme: &Theme) -> Vec<(&'static str, Vec<u8>)> {
    let own = [("index.html", theme.page()), ("fonts.css", theme.fonts()), ("studio.js", theme.studio())];
    let shared: [(&str, &[u8]); 15] = [
        ("text.json", include_bytes!("../template/text.json")),
        ("lythos.js", RUNTIME_JS.as_bytes()),
        ("scenes/example.js", include_bytes!("../template/scenes/example.js")),
        ("app.js", include_bytes!("../template/app.js")),
        ("main.js", include_bytes!("../template/main.js")),
        ("shots.js", include_bytes!("../template/shots.js")),
        ("lib/chart.js", include_bytes!("../framework/lib/chart.js")),
        ("lib/film.js", include_bytes!("../framework/lib/film.js")),
        ("lib/materials.js", include_bytes!("../framework/lib/materials.js")),
        ("lib/stage.js", include_bytes!("../framework/lib/stage.js")),
        ("lib/three.LICENSE", include_bytes!("../framework/lib/three.LICENSE")),
        ("lib/three.js", include_bytes!("../framework/lib/three.js")),
        ("lib/util.js", include_bytes!("../framework/lib/util.js")),
        ("lib/world.js", include_bytes!("../framework/lib/world.js")),
        ("README.md", include_bytes!("../template/README.md")),
    ];
    own.into_iter().map(|(n, t)| (n, t.into_bytes())).chain(shared.into_iter().map(|(n, b)| (n, b.to_vec()))).collect()
}

/// MIME type used both by the live stage and by exported HTML.
pub fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "apng" => "image/apng",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "txt" | "csv" => "text/plain",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}
