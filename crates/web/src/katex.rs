//! KaTeX as shipped with Lythos: the script the stage page loads on first use, and the stylesheet
//! a deck carries once it holds an equation.

/// The typesetter, loaded into the stage page as `/__lys/katex.min.js`.
pub const KATEX_JS: &str = include_str!("../assets/katex.min.js");

/// The name the stylesheet has inside a deck.
pub const CSS_PATH: &str = "katex.css";

/// One font face of the stylesheet.
struct Face {
    /// Family without the `KaTeX_` prefix, as it appears in rendered class names and `font-family`.
    family: &'static str,
    weight: &'static str,
    style: &'static str,
    file: &'static str,
    bytes: &'static [u8],
    /// `Some(class)` for the families that are appended only when the rendered HTML needs them.
    optional: Option<&'static str>,
}

macro_rules! face {
    ($fam:literal, $w:literal, $s:literal, $file:literal, $opt:expr) => {
        Face { family: $fam, weight: $w, style: $s, file: $file, bytes: include_bytes!(concat!("../assets/fonts/", $file)), optional: $opt }
    };
}

const FACES: &[Face] = &[
    face!("AMS", "normal", "normal", "KaTeX_AMS-Regular.woff2", None),
    face!("Main", "bold", "normal", "KaTeX_Main-Bold.woff2", None),
    face!("Main", "bold", "italic", "KaTeX_Main-BoldItalic.woff2", None),
    face!("Main", "normal", "italic", "KaTeX_Main-Italic.woff2", None),
    face!("Main", "normal", "normal", "KaTeX_Main-Regular.woff2", None),
    face!("Math", "bold", "italic", "KaTeX_Math-BoldItalic.woff2", None),
    face!("Math", "normal", "italic", "KaTeX_Math-Italic.woff2", None),
    face!("Size1", "normal", "normal", "KaTeX_Size1-Regular.woff2", None),
    face!("Size2", "normal", "normal", "KaTeX_Size2-Regular.woff2", None),
    face!("Size3", "normal", "normal", "KaTeX_Size3-Regular.woff2", None),
    face!("Size4", "normal", "normal", "KaTeX_Size4-Regular.woff2", None),
    face!("Caligraphic", "bold", "normal", "KaTeX_Caligraphic-Bold.woff2", Some("mathcal")),
    face!("Caligraphic", "normal", "normal", "KaTeX_Caligraphic-Regular.woff2", Some("mathcal")),
    face!("Fraktur", "bold", "normal", "KaTeX_Fraktur-Bold.woff2", Some("mathfrak")),
    face!("Fraktur", "normal", "normal", "KaTeX_Fraktur-Regular.woff2", Some("mathfrak")),
    face!("Script", "normal", "normal", "KaTeX_Script-Regular.woff2", Some("mathscr")),
    face!("SansSerif", "bold", "normal", "KaTeX_SansSerif-Bold.woff2", Some("mathsf")),
    face!("SansSerif", "normal", "italic", "KaTeX_SansSerif-Italic.woff2", Some("mathsf")),
    face!("SansSerif", "normal", "normal", "KaTeX_SansSerif-Regular.woff2", Some("mathsf")),
    face!("Typewriter", "normal", "normal", "KaTeX_Typewriter-Regular.woff2", Some("mathtt")),
];

/// KaTeX's layout rules, without the `@font-face` blocks and without the fonts' files.
const RULES: &str = include_str!("../assets/katex-rules.css");

/// The stylesheet for a deck whose equations' rendered HTML is `rendered`: the always-present
/// families, plus each optional family whose class occurs in `rendered`.
pub fn stylesheet<'a>(rendered: impl IntoIterator<Item = &'a str>) -> String {
    let all: Vec<&str> = rendered.into_iter().collect();
    let needed = |c: &str| all.iter().any(|h| h.contains(c));
    let mut out = String::with_capacity(260_000);
    for f in FACES {
        if let Some(class) = f.optional
            && !needed(class)
        {
            continue;
        }
        out.push_str("@font-face{font-family:'KaTeX_");
        out.push_str(f.family);
        out.push_str("';src:url(data:font/woff2;base64,");
        out.push_str(&base64(f.bytes));
        out.push_str(") format('woff2');font-weight:");
        out.push_str(f.weight);
        out.push_str(";font-style:");
        out.push_str(f.style);
        out.push_str("}\n");
    }
    out.push_str(RULES);
    out.push_str(".lys-tex .katex{font-size:1em}\n");
    out
}

/// The families a stylesheet already holds, by name, so a later render can tell whether it needs
/// more: the optional ones whose class occurs in `rendered` but whose face is missing from `css`.
pub fn missing_families(css: &str, rendered: &str) -> bool {
    FACES.iter().any(|f| f.optional.is_some_and(|c| rendered.contains(c)) && !css.contains(&format!("font-family:'KaTeX_{}'", f.family)))
}

/// Names of the bundled font files, for tests and the attribution list.
pub fn font_files() -> Vec<&'static str> {
    FACES.iter().map(|f| f.file).collect()
}

fn base64(data: &[u8]) -> String {
    use base64::prelude::{BASE64_STANDARD, Engine as _};
    BASE64_STANDARD.encode(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn base_sheet_has_core_families_only() {
        let css = stylesheet([]);
        assert!(css.contains("KaTeX_Main") && css.contains("KaTeX_AMS") && css.contains("KaTeX_Size4"));
        assert!(!css.contains("font-family:'KaTeX_Fraktur'") && !css.contains("font-family:'KaTeX_Script'"));
        assert!(css.ends_with(".lys-tex .katex{font-size:1em}\n"));
        assert!(css.len() > 150_000 && css.len() < 400_000, "{}", css.len());
    }

    #[test]
    fn optional_families_follow_the_markup() {
        let css = stylesheet(["<span class=\"mathfrak\">x</span>"]);
        assert!(css.contains("font-family:'KaTeX_Fraktur'") && !css.contains("font-family:'KaTeX_Typewriter'"));
        assert!(missing_families(&stylesheet([]), "<span class=\"mathtt\">"));
        assert!(!missing_families(&css, "<span class=\"mathfrak\">"));
    }

    #[test]
    fn every_font_is_woff2() {
        for f in FACES {
            assert_eq!(&f.bytes[..4], b"wOF2", "{}", f.file);
        }
    }
}
