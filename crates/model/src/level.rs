//! Editability levels: Lythos decides what it can edit from what the archive
//! contains, and the status bar shows the level.

use crate::DeckText;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// `index.html` exists: stage, present, PDF. No editing.
    PlayOnly = 0,
    /// `text.json` parses with a `slides` array: everything on cards.
    Text = 1,
    /// `app.js` holds both engine anchors: camera, timing, labels, shots.
    Scene = 2,
    /// `src/main.js` and `package.json` exist: the code pane (reserved in version 1).
    Code = 3,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::PlayOnly => "Play only",
            Level::Text => "Text editing only",
            Level::Scene => "Text and scene",
            Level::Code => "Text, scene and code",
        }
    }
}

/// Which of the two engine hook anchors were found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchors {
    /// `^\s*(var|const|let) NSH = shots\.length;`
    pub pre: bool,
    /// `^\s*(var|const|let) m0 = /shot-`
    pub post: bool,
}

fn after_decl(line: &str) -> Option<&str> {
    let t = line.trim_start();
    ["var ", "const ", "let "].iter().find_map(|d| t.strip_prefix(d))
}

/// Line numbers (0-based) of the first line matching each anchor. A pattern is anchored at the
/// start of the line after indentation, as in the spec.
pub fn find_anchor_lines(js: &str) -> (Option<usize>, Option<usize>) {
    let (mut pre, mut post) = (None, None);
    for (i, line) in js.lines().enumerate() {
        let Some(rest) = after_decl(line) else { continue };
        if pre.is_none() && rest.starts_with("NSH = shots.length;") {
            pre = Some(i);
        }
        if post.is_none() && rest.starts_with("m0 = /shot-") {
            post = Some(i);
        }
        if pre.is_some() && post.is_some() {
            break;
        }
    }
    (pre, post)
}

/// The engine can be patched only when the shot count precedes the first navigation.
pub(crate) fn ordered_anchors(js: &str) -> Option<(usize, usize)> {
    let (pre, post) = find_anchor_lines(js);
    pre.zip(post).filter(|(pre, post)| pre < post)
}

/// Decide the level from the members that matter. `app_js` is the text of `app.js`.
pub fn classify(has_index: bool, text_json: Option<&str>, app_js: Option<&str>, has_main_js: bool, has_package_json: bool) -> Level {
    let has_cards = has_index && text_json.is_some_and(|t| DeckText::parse(t).is_ok());
    Level::from_members(has_cards, app_js, has_main_js, has_package_json)
}

impl Level {
    /// Classify an archive when the page and parsed text are already available.
    pub fn from_members(has_cards: bool, app_js: Option<&str>, has_main_js: bool, has_package_json: bool) -> Self {
        if !has_cards {
            return Level::PlayOnly;
        }
        // A framework deck loads its engine from modules and carries the hook marker itself.
        let anchors = app_js.is_some_and(|js| js.contains(crate::patch::HOOK_MARK) || ordered_anchors(js).is_some());
        if !anchors {
            return Level::Text;
        }
        if has_main_js && has_package_json { Level::Code } else { Level::Scene }
    }
}
