//! The two engine patches: a pre-hook before the shot count is read and a
//! post-hook before the first `go()`. Both are idempotent text patches keyed on two anchor
//! lines; a file that already holds `lythos-hook`, or lacks either anchor, is left alone.

use crate::level::ordered_anchors;

/// Present in any patched file; its presence means "already done".
pub const HOOK_MARK: &str = "lythos-hook";

const PRE: &str = "if (window.__lysPre) window.__lysPre({ shots, V }); /* lythos-hook 1 */";
const POST: &str = "window.__lys = { shots, groups, labels, cards, camera, camTarget, renderer, clock, STILL, go, get cur() { return cur; }, set cur(v) { cur = v; }, get t() { return tLocal; }, set t(v) { tLocal = v; }, get phase() { return phase; }, set phase(v) { phase = v; }, get trans() { return trans; }, set trans(v) { trans = v; }, get shiftX() { return shiftX; }, set shiftX(v) { shiftX = v; }, get shiftY() { return shiftY; }, set shiftY(v) { shiftY = v; } }; if (window.__lysPost) window.__lysPost(window.__lys); /* lythos-hook 1 */";

/// What patching did.
#[derive(Debug, PartialEq, Eq)]
pub enum Patched {
    /// Both hooks inserted; the new text.
    Applied(String),
    /// The text already holds the hooks.
    AlreadyApplied,
    /// An anchor line is missing: the deck's engine does not expose its shots (level 1).
    NoAnchors,
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Zero-based insertion points in the original script. The standalone loader
/// uses the same plan as the editor without changing the archived source bytes.
pub fn engine_hooks(js: &str) -> Option<[(usize, &'static str); 2]> {
    if js.contains(HOOK_MARK) {
        return None;
    }
    let (pre, post) = ordered_anchors(js)?;
    Some([(pre, PRE), (post, POST)])
}

/// Insert the engine hooks into `app.js` (or `src/main.js`).
pub fn patch_engine(js: &str) -> Patched {
    if js.contains(HOOK_MARK) {
        return Patched::AlreadyApplied;
    }
    let Some([(pre, before), (post, after)]) = engine_hooks(js) else { return Patched::NoAnchors };
    let mut out = Vec::with_capacity(js.lines().count() + 2);
    for (i, line) in js.split('\n').enumerate() {
        if i == pre {
            out.push(format!("{}{before}", indent_of(line)));
        }
        if i == post {
            out.push(format!("{}{after}", indent_of(line)));
        }
        out.push(line.to_owned());
    }
    Patched::Applied(out.join("\n"))
}

// ---------------------------------------------------------------- patch 1: the page loader

/// The element that replaces the deck's own loader.
pub const RUNTIME_TAG: &str = "<script src=\"lythos.js\"></script>";

/// What patching `index.html` did.
#[derive(Debug, PartialEq, Eq)]
pub enum LoaderPatch {
    /// The loader was replaced; the new page.
    Applied(String),
    /// The page already loads `lythos.js`.
    AlreadyApplied,
    /// No inline script fetches `text.json` and `app.js`: the deck's loader is not recognised, so
    /// styles, boxes, pictures, notes and every `stage.json` feature stay off.
    NotRecognised,
}

/// Find the inline `<script>` element whose text holds both `fetch('text.json')` and `app.js`
/// and replace the whole element with `<script src="lythos.js"></script>`.
pub fn patch_loader(html: &str) -> LoaderPatch {
    if html.contains(RUNTIME_TAG) {
        return LoaderPatch::AlreadyApplied;
    }
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<script") {
        let start = from + rel;
        let Some(open_end) = lower[start..].find('>').map(|i| start + i + 1) else { break };
        let Some(close) = lower[open_end..].find("</script>").map(|i| open_end + i) else { break };
        let end = close + "</script>".len();
        let opening = &lower[start..open_end];
        let body = &html[open_end..close];
        if !opening.contains(" src=") && body.contains("fetch('text.json')") && body.contains("app.js") {
            return LoaderPatch::Applied(format!("{}{RUNTIME_TAG}{}", &html[..start], &html[end..]));
        }
        from = end;
    }
    LoaderPatch::NotRecognised
}

// ---------------------------------------------------------------- the equation stylesheet

/// The element that links the equation stylesheet from `index.html`.
pub const KATEX_LINK: &str = "<link rel=\"stylesheet\" href=\"katex.css\">";

/// Add the stylesheet link (`on`) or remove it. `None` when the page already is as wanted or has
/// no `</head>` to put it before.
pub fn patch_katex_link(html: &str, on: bool) -> Option<String> {
    let has = html.contains("href=\"katex.css\"");
    if on {
        if has {
            return None;
        }
        let at = html.to_ascii_lowercase().find("</head>")?;
        Some(format!("{}{KATEX_LINK}\n{}", &html[..at], &html[at..]))
    } else {
        if !has {
            return None;
        }
        let at = html.find(KATEX_LINK)?;
        let mut end = at + KATEX_LINK.len();
        if html[end..].starts_with('\n') {
            end += 1;
        }
        Some(format!("{}{}", &html[..at], &html[end..]))
    }
}

#[cfg(test)]
mod katex_link_tests {
    use super::*;

    #[test]
    fn link_comes_and_goes() {
        let page = "<html><head><title>x</title></head><body></body></html>";
        let with = patch_katex_link(page, true).unwrap_or_default();
        assert!(with.contains("<link rel=\"stylesheet\" href=\"katex.css\">\n</head>"));
        assert_eq!(patch_katex_link(&with, true), None);
        assert_eq!(patch_katex_link(&with, false).as_deref(), Some(page));
        assert_eq!(patch_katex_link(page, false), None);
        assert_eq!(patch_katex_link("<body>no head</body>", true), None);
    }
}
