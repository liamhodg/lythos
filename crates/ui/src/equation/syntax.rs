//! Pure LaTeX editing helpers: inline `$...$` splitting, command completion, bracket matching,
//! syntax highlighting, diagnostics formatting and symbol/structure catalogs.

use egui::text::LayoutJob;
use egui::{Stroke, TextFormat};

use super::Status;
use crate::tex_commands::COMMANDS;
use crate::theme::Tokens;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Tex(String),
}

pub fn to_source(html: &str) -> String {
    lythos_model::replace_inline(html, |tex| Some(format!("${tex}$")))
}

pub fn split_dollars(text: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut last = 0;
    for range in lythos_model::dollar_formulas(text) {
        if last < range.start - 1 {
            parts.push(Part::Text(text[last..range.start - 1].to_owned()));
        }
        last = range.end + 1;
        parts.push(Part::Tex(text[range].to_owned()));
    }
    if last < text.len() {
        parts.push(Part::Text(text[last..].to_owned()));
    }
    parts
}

pub(super) fn command_prefix(src: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = src.chars().collect();
    let end = caret.min(chars.len());
    let mut start = end;
    while start > 0 && chars[start - 1].is_ascii_alphabetic() {
        start -= 1;
    }
    (start > 0 && chars[start - 1] == '\\').then(|| (start - 1, chars[start..end].iter().collect()))
}

pub(super) fn completions(prefix: &str) -> Vec<(&'static str, &'static str)> {
    let want = format!("\\{prefix}");
    let mut v: Vec<(&str, &str)> =
        COMMANDS.iter().copied().filter(|(n, _)| n.starts_with(&want) && n.len() > want.len()).collect();
    v.sort_by_key(|(n, _)| (n.len(), *n));
    v.truncate(8);
    v
}

fn partner(c: char) -> Option<char> {
    match c {
        '{' => Some('}'),
        '(' => Some(')'),
        '[' => Some(']'),
        _ => None,
    }
}

pub(super) fn auto_close(prev: &str, now: &str) -> Option<(usize, String)> {
    let (p, n): (Vec<char>, Vec<char>) = (prev.chars().collect(), now.chars().collect());
    if n.len() != p.len() + 1 {
        return None;
    }
    let at = (0..n.len()).find(|&i| p.get(i) != n.get(i))?;
    let typed = n[at];
    if n[..at] != p[..at] || n[at + 1..] != p[at..] {
        return None;
    }
    let before: String = n[..at].iter().collect();
    if before.ends_with("\\left") && matches!(typed, '(' | '[' | '|') {
        let close = partner(typed).unwrap_or('|');
        return Some((at + 1, format!(" \\right{close}")));
    }
    let next = n.get(at + 1).copied();
    partner(typed)
        .filter(|_| next.is_none_or(|c| c.is_whitespace() || matches!(c, '}' | ')' | ']')))
        .map(|c| (at + 1, c.to_string()))
}

pub(super) fn matching(src: &str, caret: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = src.chars().collect();
    let at = [caret.checked_sub(1), Some(caret)]
        .into_iter()
        .flatten()
        .find(|&i| chars.get(i).is_some_and(|c| "{}()[]".contains(*c)))?;
    let c = chars[at];
    let (open, close, dir): (char, char, isize) = match c {
        '{' => ('{', '}', 1),
        '(' => ('(', ')', 1),
        '[' => ('[', ']', 1),
        '}' => ('}', '{', -1),
        ')' => (')', '(', -1),
        _ => (']', '[', -1),
    };
    let mut depth = 0i32;
    let mut i = at as isize;
    while i >= 0 && (i as usize) < chars.len() {
        let ch = chars[i as usize];
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some((at, i as usize));
            }
        }
        i += dir;
    }
    None
}

pub(super) fn highlight(
    src: &str,
    tk: &Tokens,
    err: Option<(usize, usize)>,
    pair: Option<(usize, usize)>,
    size: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = egui::FontId::monospace(size);
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let colour = if c == '\\' {
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i == start + 1 && i < chars.len() {
                i += 1;
            }
            tk.accent
        } else {
            i += 1;
            if "{}()[]".contains(c) { tk.text_faint } else { tk.text }
        };
        let in_err = err.is_some_and(|(a, b)| start < b && i > a);
        let matched = pair.is_some_and(|(a, b)| start == a || start == b);
        let mut f = TextFormat { font_id: font.clone(), color: colour, ..Default::default() };
        if in_err {
            f.underline = Stroke::new(1.0, tk.text_dim);
        }
        if matched {
            f.background = tk.selected;
        }
        job.append(&chars[start..i].iter().collect::<String>(), 0.0, f);
    }
    job
}

/// The error's character range in the source, widened to a visible length.
pub(super) fn err_range(status: &Status, len: usize) -> Option<(usize, usize)> {
    match status {
        Status::Err { pos: Some(p), len: l, .. } => Some((*p, p.saturating_add((*l).max(1)).min(len))),
        _ => None,
    }
}

pub fn error_line(status: &Status) -> String {
    match status {
        Status::Err { message, pos, .. } => {
            let m = message.strip_prefix("KaTeX parse error: ").unwrap_or(message);
            // KaTeX appends “ at position N: <context>”; the panel shows N on its own.
            let base = m.split(" at position ").next().unwrap_or(m);
            match pos {
                Some(p) => format!("{base}, at {}", p.saturating_add(1)),
                None => base.to_owned(),
            }
        }
        Status::Idle | Status::Ok { .. } | Status::Pending => String::new(),
    }
}

pub(super) fn parse_hint(message: &str, pos: Option<usize>) -> String {
    let subject = if message.contains("Undefined control sequence") { "command" } else { "expression" };
    match pos {
        Some(p) => format!("Check the {subject} near character {}", p.saturating_add(1)),
        None => format!("Check the {subject}"),
    }
}

pub(super) fn next_placeholder(src: &str, caret: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = src.chars().collect();
    let hay: String = chars.iter().collect();
    let positions: Vec<usize> = hay.match_indices("\\square").map(|(b, _)| hay[..b].chars().count()).collect();
    let next = positions.iter().copied().find(|&p| p >= caret).or_else(|| positions.first().copied())?;
    Some((next, next + "\\square".len()))
}

pub const STRUCTURES: [(&str, &str); 10] = [
    ("Fraction", "\\frac{\\square}{\\square}"),
    ("Superscript", "^{\\square}"),
    ("Subscript", "_{\\square}"),
    ("Root", "\\sqrt{\\square}"),
    ("Sum", "\\sum_{\\square}^{\\square}"),
    ("Integral", "\\int_{\\square}^{\\square}"),
    ("Limit", "\\lim_{\\square\\to\\square}"),
    ("Brackets", "\\left(\\square\\right)"),
    ("Matrix", "\\begin{pmatrix}\\square & \\square \\\\ \\square & \\square\\end{pmatrix}"),
    ("Cases", "\\begin{cases}\\square & \\square \\\\ \\square & \\square\\end{cases}"),
];

pub const SYMBOLS: [(&str, &[&str]); 4] = [
    (
        "Greek",
        &[
            "\\alpha",
            "\\beta",
            "\\gamma",
            "\\delta",
            "\\varepsilon",
            "\\zeta",
            "\\eta",
            "\\theta",
            "\\lambda",
            "\\mu",
            "\\nu",
            "\\xi",
            "\\pi",
            "\\rho",
            "\\sigma",
            "\\tau",
            "\\varphi",
            "\\chi",
            "\\psi",
            "\\omega",
            "\\Gamma",
            "\\Delta",
            "\\Theta",
            "\\Lambda",
            "\\Pi",
            "\\Sigma",
            "\\Omega",
        ],
    ),
    (
        "Operators",
        &[
            "\\pm",
            "\\times",
            "\\cdot",
            "\\div",
            "\\partial",
            "\\nabla",
            "\\infty",
            "\\sum",
            "\\prod",
            "\\int",
            "\\oint",
            "\\sqrt{}",
            "\\circ",
            "\\otimes",
            "\\oplus",
        ],
    ),
    (
        "Relations",
        &[
            "\\le",
            "\\ge",
            "\\ne",
            "\\approx",
            "\\sim",
            "\\simeq",
            "\\equiv",
            "\\propto",
            "\\ll",
            "\\gg",
            "\\in",
            "\\subset",
            "\\subseteq",
            "\\forall",
            "\\exists",
        ],
    ),
    (
        "Arrows",
        &[
            "\\to",
            "\\leftarrow",
            "\\Rightarrow",
            "\\Leftarrow",
            "\\leftrightarrow",
            "\\Leftrightarrow",
            "\\mapsto",
            "\\uparrow",
            "\\downarrow",
        ],
    ),
];

pub(super) fn glyph_of(cmd: &str) -> &'static str {
    COMMANDS.iter().find(|(n, _)| *n == cmd).map_or("", |(_, g)| *g)
}

pub(super) fn structure_glyph(label: &str) -> &'static str {
    match label {
        "Fraction" => "a⁄b",
        "Superscript" => "xⁿ",
        "Subscript" => "xₙ",
        "Root" => "√",
        "Sum" => "∑",
        "Integral" => "∫",
        "Limit" => "lim",
        "Brackets" => "[ ]",
        "Matrix" => "▦",
        _ => "{",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_complete_by_prefix_shortest_first() {
        let v = completions("fra");
        assert_eq!(v.first().map(|c| c.0), Some("\\frac"));
        assert!(v.iter().all(|(n, _)| n.starts_with("\\fra")));
        assert!(completions("alph").iter().any(|(n, g)| *n == "\\alpha" && *g == "α"));
        assert!(completions("zzzz").is_empty());
    }

    #[test]
    fn the_prefix_is_the_word_after_the_last_backslash() {
        assert_eq!(command_prefix("a=\\fra", 6), Some((2, "fra".into())));
        assert_eq!(command_prefix("a=\\frac{x}", 10), None);
        assert_eq!(command_prefix("\\", 1), Some((0, String::new())));
        assert_eq!(command_prefix("abc", 3), None);
    }

    #[test]
    fn brackets_close_themselves_and_left_gets_right() {
        assert_eq!(auto_close("\\frac", "\\frac{"), Some((6, "}".into())));
        assert_eq!(auto_close("f", "f("), Some((2, ")".into())));
        assert_eq!(auto_close("\\left", "\\left("), Some((6, " \\right)".into())));
        assert_eq!(auto_close("ab", "abc"), None);
        assert_eq!(auto_close("x y", "x{ y").map(|c| c.1), Some("}".into()));
        assert_eq!(auto_close("xy", "x{y"), None);
    }

    #[test]
    fn matching_brackets_are_found_from_either_side() {
        assert_eq!(matching("\\frac{a{b}}{c}", 6), Some((5, 10)));
        assert_eq!(matching("\\frac{a{b}}{c}", 11), Some((10, 5)));
        assert_eq!(matching("(a", 1), None);
    }

    #[test]
    fn tab_walks_the_placeholders_and_wraps() {
        let s = "\\frac{\\square}{\\square}";
        assert_eq!(next_placeholder(s, 0), Some((6, 13)));
        assert_eq!(next_placeholder(s, 14), Some((15, 22)));
        assert_eq!(next_placeholder(s, 23), Some((6, 13)));
        assert_eq!(next_placeholder("x", 0), None);
    }

    #[test]
    fn diagnostics_keep_the_position_and_skip_transient_status() {
        let e = Status::Err {
            message: "KaTeX parse error: Undefined control sequence: \\fra at position 8: m(z)=\\fra".into(),
            pos: Some(7),
            len: 4,
        };
        assert_eq!(error_line(&e), "Undefined control sequence: \\fra, at 8");
        for status in [Status::Ok { ms: 2.4 }, Status::Idle, Status::Pending] {
            assert!(error_line(&status).is_empty());
        }
    }

    #[test]
    fn inline_equations_show_as_their_source_and_come_back_as_parts() {
        let html = format!("Samples {} at time", lythos_model::inline_html("x \\sim N(0,1)", "<span>x</span>"));
        let src = to_source(&html);
        assert_eq!(src, "Samples $x \\sim N(0,1)$ at time");
        assert_eq!(
            split_dollars(&src),
            vec![Part::Text("Samples ".into()), Part::Tex("x \\sim N(0,1)".into()), Part::Text(" at time".into())]
        );
    }

    #[test]
    fn a_dollar_sign_in_prose_is_not_a_formula() {
        assert_eq!(split_dollars("costs $5 or $ 6 more"), vec![Part::Text("costs $5 or $ 6 more".into())]);
        assert_eq!(split_dollars("$a$$b$"), vec![Part::Tex("a".into()), Part::Tex("b".into())]);
    }
}
