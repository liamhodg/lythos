//! Apply [`normalise_inline`] only to edited text. Raw HTML blocks use [`strip_active`].

use std::ops::Range;

const ALLOWED_TAGS: [&str; 13] = ["i", "em", "b", "strong", "u", "s", "sub", "sup", "span", "a", "ul", "ol", "li"];
/// Lists carry their own look: a deck's style sheet may remove markers, and saved and exported
/// pages must not depend on the editor.
const BULLETS_OPEN: &str = "<ul style=\"margin: 0; padding-left: 1.3em; list-style: disc outside\">";
const NUMBERS_OPEN: &str = "<ol style=\"margin: 0; padding-left: 1.3em; list-style: decimal outside\">";
const ALLOWED_STYLE: [&str; 8] = [
    "color",
    "background-color",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "text-decoration",
    "letter-spacing",
];

pub(crate) fn unesc(v: &str) -> String {
    v.replace("&nbsp;", "\u{a0}")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Plain text for inline content, or spaced summaries of separate elements.
fn without_tags(html: &str, separator: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                text.push_str(separator);
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    unesc(&text)
}

pub fn text_content(html: &str) -> String {
    without_tags(html, "")
}

pub fn plain_text(html: &str) -> String {
    without_tags(html, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn next_lt(s: &str) -> usize {
    let first = s.chars().next().map_or(0, char::len_utf8);
    s[first..].find('<').map_or(s.len(), |p| p + first)
}

pub fn esc_attr(v: &str) -> String {
    v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

pub struct Tag {
    pub name: String,
    pub closing: bool,
    /// Decoded values. Escape exactly once when writing a tag.
    pub attrs: Vec<(String, String)>,
    pub len: usize,
}

impl Tag {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub(crate) fn has_class(&self, name: &str) -> bool {
        self.attr("class").is_some_and(|v| v.split_whitespace().any(|c| c == name))
    }

    fn raw_text(&self, opening: &str) -> bool {
        !self.closing
            && (matches!(self.name.as_str(), "script" | "style" | "textarea")
                || (self.name == "title" && !opening.ends_with("/>")))
    }

    pub fn script_path(&self) -> Option<&str> {
        let path = self.attr("src")?.trim().split(['?', '#']).next()?;
        Some(path.trim_start_matches("./"))
    }
}

fn raw_close(body: &str, name: &str) -> Option<usize> {
    body.match_indices("</").find_map(|(at, _)| {
        let (tag, tail) = body[at + 2..].split_at_checked(name.len())?;
        let next = *tail.as_bytes().first()?;
        if !tag.eq_ignore_ascii_case(name) || !(next.is_ascii_whitespace() || matches!(next, b'>' | b'/')) {
            return None;
        }
        Some(at)
    })
}

fn raw_text_end(body: &str, name: &str) -> Option<usize> {
    let at = raw_close(body, name)?;
    Some(at + read_tag(&body[at..])?.len)
}

/// Byte ranges of opening and closing tags. Comments and declarations have no
/// tag. Raw-text opening ranges include the body up to the closing tag.
/// The opening tag alone occupies the first tag.len bytes.
pub fn markup(page: &str) -> impl Iterator<Item = (Range<usize>, Option<Tag>)> {
    let mut pos = 0;
    std::iter::from_fn(move || {
        loop {
            let start = pos + page[pos..].find('<')?;
            let rest = &page[start..];
            if rest.starts_with("<!") {
                let end = if rest.starts_with("<!--") { "-->" } else { ">" };
                pos = rest.find(end).map_or(page.len(), |i| start + i + end.len());
                return Some((start..pos, None));
            }
            let Some(tag) = read_tag(rest) else {
                pos = start + 1;
                continue;
            };
            let end = start + tag.len;
            pos = if tag.raw_text(&page[start..end]) {
                raw_close(&page[end..], &tag.name).map_or(page.len(), |i| end + i)
            } else {
                end
            };
            return Some((start..pos, Some(tag)));
        }
    })
}

/// Opening tags in the page. A raw-text element's range includes its closing
/// tag so a loader can be replaced intact.
pub fn page_tags(page: &str) -> impl Iterator<Item = (Range<usize>, Tag)> {
    let mut tags = markup(page);
    std::iter::from_fn(move || {
        loop {
            let (mut range, tag) = tags.next()?;
            let Some(tag) = tag.filter(|t| !t.closing) else { continue };
            if tag.raw_text(&page[range.start..range.start + tag.len]) {
                range.end = tags.next()?.0.end;
            }
            return Some((range, tag));
        }
    })
}

pub use read_tag as read_tag_pub;

pub fn read_tag(s: &str) -> Option<Tag> {
    let mut attrs = Vec::new();
    let (name, closing, len) = scan_tag(s, |key, _, val| {
        let value = if val.contains('&') { unesc(val) } else { val.to_owned() };
        attrs.push((key.to_ascii_lowercase(), value));
    })?;
    Some(Tag { name: name.to_ascii_lowercase(), closing, attrs, len })
}

/// Locate an attribute for an in-place edit, preserving the original spelling and quoting elsewhere.
pub fn attribute<'a>(tag: &'a str, name: &str) -> Option<(Range<usize>, &'a str)> {
    let mut found = None;
    scan_tag(tag, |key, range, value| {
        if found.is_none() && key.eq_ignore_ascii_case(name) {
            found = Some((range, value));
        }
    })?;
    found
}

fn scan_tag<'a>(
    s: &'a str,
    mut attr: impl FnMut(&'a str, Range<usize>, &'a str),
) -> Option<(&'a str, bool, usize)> {
    if !s.starts_with('<') {
        return None;
    }
    let b = s.as_bytes();
    let mut i = 1;
    let closing = b.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
        i += 1;
    }
    if i == name_start || !b[name_start].is_ascii_alphabetic() {
        return None;
    }
    let name = &s[name_start..i];
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i == b.len() || b[i] == b'>' {
            return Some((name, closing, (i + 1).min(b.len())));
        }
        let ns = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'>' && b[i] != b'/' {
            i += 1;
        }
        let mut end = i;
        let an = &s[ns..end];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = "";
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let vs = i + 1;
                    i = vs;
                    while i < b.len() && b[i] != q {
                        i += 1;
                    }
                    val = &s[vs..i];
                    i = (i + 1).min(b.len());
                }
                _ => {
                    let vs = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    val = &s[vs..i];
                }
            }
            end = i;
        }
        if !an.is_empty() {
            attr(an, ns..end, val);
        }
    }
}

fn clean_class(v: &str) -> String {
    v.split_whitespace()
        .filter(|c| c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_style(v: &str) -> String {
    let mut out = Vec::new();
    for decl in v.split(';') {
        let Some((p, val)) = decl.split_once(':') else { continue };
        let (p, val) = (p.trim().to_ascii_lowercase(), val.trim());
        let low = val.to_ascii_lowercase();
        if ALLOWED_STYLE.contains(&p.as_str())
            && !val.is_empty()
            && !low.contains("url(")
            && !low.contains("expression")
            && !low.contains("javascript:")
            && !val.contains(['{', '}', '<', '>'])
        {
            out.push(format!("{p}: {val}"));
        }
    }
    out.join("; ")
}

pub fn clean_href(v: &str) -> Option<&str> {
    let t = v.trim();
    let low = t.to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|s| low.starts_with(s)).then_some(t)
}

fn open_tag(t: &Tag) -> String {
    match t.name.as_str() {
        "ul" => return BULLETS_OPEN.to_owned(),
        "ol" => return NUMBERS_OPEN.to_owned(),
        _ => {}
    }
    let mut out = format!("<{}", t.name);
    match t.name.as_str() {
        "span" => {
            if let Some(c) = t.attr("class").map(clean_class).filter(|c| !c.is_empty()) {
                out.push_str(&format!(" class=\"{}\"", esc_attr(&c)));
            }
            if let Some(s) = t.attr("style").map(clean_style).filter(|s| !s.is_empty()) {
                out.push_str(&format!(" style=\"{}\"", esc_attr(&s)));
            }
            if let Some(d) = t.attr("data-tex") {
                out.push_str(&format!(" data-tex=\"{}\"", esc_attr(d)));
            }
            if let Some(id) = t.attr("id").map(clean_class).filter(|c| !c.is_empty()) {
                out.push_str(&format!(" id=\"{}\"", esc_attr(&id)));
            }
        }
        "a" => {
            if let Some(h) = t.attr("href").and_then(clean_href) {
                out.push_str(&format!(" href=\"{}\"", esc_attr(h)));
            }
        }
        _ => {}
    }
    out.push('>');
    out
}

pub fn normalise_inline(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    // Each open element remembers whether it is inside a maths span.
    let mut stack: Vec<(String, bool)> = Vec::new();
    let mut pending_br = false;
    let mut last_was_space_from_nbsp = false;
    let mut i = 0;
    let flush_br = |out: &mut String, pending: &mut bool| {
        if *pending && !out.is_empty() && !out.ends_with("<br>") && !out.ends_with("<li>") {
            out.push_str("<br>");
        }
        *pending = false;
    };
    while i < input.len() {
        let rest = &input[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
            continue;
        }
        if rest.starts_with('<')
            && let Some(tag) = read_tag(rest)
        {
            // A typeset formula is KaTeX's own markup, whose inline styles place every sub- and
            // superscript: it is kept whole, minus anything active.
            if !tag.closing && tag.name == "span" && tag.has_class("lys-tex") {
                let end = crate::tex::matching_close(input, i + tag.len);
                flush_br(&mut out, &mut pending_br);
                out.push_str(&strip_active(&input[i..end]));
                i = end;
                last_was_space_from_nbsp = false;
                continue;
            }
            i += tag.len;
            last_was_space_from_nbsp = false;
            // The browser writes strikethrough as `strike`; the deck keeps `s`.
            let mut tag = tag;
            if tag.name == "strike" {
                tag.name = "s".to_owned();
            }
            let name = tag.name.as_str();
            match name {
                "br" if !tag.closing => {
                    pending_br = false;
                    out.push_str("<br>");
                }
                "div" | "p" => pending_br = true,
                "script" | "style" if !tag.closing => {
                    i += raw_text_end(&input[i..], name).unwrap_or(input.len() - i);
                }
                n if ALLOWED_TAGS.contains(&n) => {
                    if tag.closing {
                        if let Some(pos) = stack.iter().rposition(|(s, _)| s == n) {
                            for (s, _) in stack.drain(pos..).rev() {
                                out.push_str(&format!("</{s}>"));
                            }
                        }
                    } else {
                        flush_br(&mut out, &mut pending_br);
                        let maths = (n == "span" && tag.has_class("m")) || stack.last().is_some_and(|&(_, m)| m);
                        out.push_str(&open_tag(&tag));
                        stack.push((tag.name, maths));
                    }
                }
                _ => {}
            }
            continue;
        }
        let next = next_lt(rest);
        let chunk = &rest[..next];
        i += next;
        flush_br(&mut out, &mut pending_br);
        let in_maths = stack.last().is_some_and(|&(_, maths)| maths);
        let mut j = 0;
        let cb = chunk.as_bytes();
        while j < cb.len() {
            if chunk[j..].starts_with("&nbsp;") || chunk[j..].starts_with('\u{a0}') {
                j += if chunk[j..].starts_with("&nbsp;") { 6 } else { '\u{a0}'.len_utf8() };
                if in_maths {
                    out.push_str("&nbsp;");
                } else if !last_was_space_from_nbsp {
                    out.push(' ');
                    last_was_space_from_nbsp = true;
                }
                continue;
            }
            last_was_space_from_nbsp = false;
            let Some(c) = chunk[j..].chars().next() else { break };
            if c == '&' {
                let tail = &chunk[j..];
                let semi = tail
                    .bytes()
                    .take(11)
                    .position(|b| b == b';')
                    .filter(|&e| tail[1..e].chars().all(|x| x.is_ascii_alphanumeric() || x == '#'));
                match semi {
                    Some(e) => {
                        out.push_str(&tail[..=e]);
                        j += e + 1;
                    }
                    None => {
                        out.push_str("&amp;");
                        j += 1;
                    }
                }
                continue;
            }
            j += c.len_utf8();
            // Strip editor placeholders only. Joiners affect shaping and emoji.
            if matches!(c, '\u{200B}' | '\u{FEFF}') {
                continue;
            }
            match c {
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
        }
    }
    for (s, _) in stack.into_iter().rev() {
        out.push_str(&format!("</{s}>"));
    }
    out
}

pub fn toggle_list(html: &str, ordered: bool) -> String {
    let (open, close) = if ordered { (NUMBERS_OPEN, "</ol>") } else { (BULLETS_OPEN, "</ul>") };
    let was_this = html.starts_with(open) && html.ends_with(close);
    let mut flat = html.replace("</li>", "<br>");
    for t in [BULLETS_OPEN, NUMBERS_OPEN, "</ul>", "</ol>", "<li>"] {
        flat = flat.replace(t, if t == "<li>" { "" } else { "<br>" });
    }
    let lines: Vec<&str> = flat.split("<br>").filter(|l| !l.trim().is_empty()).collect();
    if was_this {
        lines.join("<br>")
    } else if lines.is_empty() {
        format!("{open}<li></li>{close}")
    } else {
        format!("{open}<li>{}</li>{close}", lines.join("</li><li>"))
    }
}

/// For `html` blocks edited in Lythos: `script` elements and `on*` attributes are removed and the
/// rest is kept exactly as typed.
pub fn strip_active(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let rest = &input[i..];
        if rest.starts_with("<!--") {
            let e = rest.find("-->").map_or(rest.len(), |e| e + 3);
            out.push_str(&rest[..e]);
            i += e;
            continue;
        }
        if rest.starts_with('<')
            && let Some(tag) = read_tag(rest)
        {
            let raw = &rest[..tag.len];
            i += tag.len;
            if tag.name == "script" {
                if !tag.closing {
                    i += raw_text_end(&input[i..], "script").unwrap_or(input.len() - i);
                }
                continue;
            }
            if tag.closing || !tag.attrs.iter().any(|(n, _)| n.starts_with("on")) {
                out.push_str(raw);
            } else {
                let mut o = format!("<{}", tag.name);
                for (n, v) in tag.attrs.iter().filter(|(n, _)| !n.starts_with("on")) {
                    o.push_str(&format!(" {n}=\"{}\"", esc_attr(v)));
                }
                o.push_str(if raw.trim_end_matches('>').ends_with('/') { "/>" } else { ">" });
                out.push_str(&o);
            }
            continue;
        }
        let next = next_lt(rest);
        out.push_str(&rest[..next]);
        i += next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normaliser_table() {
        let cases: &[(&str, &str)] = &[
            ("plain text", "plain text"),
            ("a <i>b</i> c", "a <i>b</i> c"),
            ("<b>x</b><em>y</em><strong>z</strong>", "<b>x</b><em>y</em><strong>z</strong>"),
            ("H<sub>2</sub>O and x<sup>2</sup>", "H<sub>2</sub>O and x<sup>2</sup>"),
            ("<font color=red>hi</font>", "hi"),
            ("<h1>Title</h1>", "Title"),
            ("<table><tr><td>cell</td></tr></table>", "cell"),
            ("<div>one</div><div>two</div>", "one<br>two"),
            ("<p>one</p><p>two</p>", "one<br>two"),
            ("one<br>two", "one<br>two"),
            ("<div>only</div>", "only"),
            ("a<!-- hidden -->b", "ab"),
            ("a\u{200B}b\u{FEFF}c", "abc"),
            ("a<script>alert(1)</script>b", "ab"),
            ("a<style>p{}</style>b", "ab"),
            ("<span class=\"m\" onclick=\"x()\" title=\"t\">z</span>", "<span class=\"m\">z</span>"),
            (
                "<span style=\"color: red; background-image: url(x); font-size: 20px\">t</span>",
                "<span style=\"color: red; font-size: 20px\">t</span>",
            ),
            ("<span style=\"color: expression(alert(1))\">t</span>", "<span>t</span>"),
            ("<span id=\"ro-fd\" class=\"ro\">1</span>", "<span class=\"ro\" id=\"ro-fd\">1</span>"),
            ("<span data-tex=\"x^2\">k</span>", "<span data-tex=\"x^2\">k</span>"),
            ("<a href=\"https://e.com\" target=\"_blank\">l</a>", "<a href=\"https://e.com\">l</a>"),
            ("<a href=\"javascript:alert(1)\">l</a>", "<a>l</a>"),
            ("<a href=\"mailto:a@b.c\">m</a>", "<a href=\"mailto:a@b.c\">m</a>"),
            ("a &amp; b &lt; c", "a &amp; b &lt; c"),
            ("a & b", "a &amp; b"),
            ("1 < 2 > 0", "1 &lt; 2 &gt; 0"),
            ("a&nbsp;&nbsp;&nbsp;b", "a b"),
            ("a\u{a0}\u{a0}b", "a b"),
            ("<span class=\"m\">a&nbsp;&nbsp;b</span>", "<span class=\"m\">a&nbsp;&nbsp;b</span>"),
            ("a</i>b", "ab"),
            ("<i>open", "<i>open</i>"),
            ("<b><i>x</b>y", "<b><i>x</i></b>y"),
            ("", ""),
        ];
        for (input, want) in cases {
            assert_eq!(&normalise_inline(input), want, "input: {input:?}");
        }
    }

    #[test]
    fn normalising_is_idempotent() {
        for s in [
            "a <i>b</i> &amp; c",
            "<div>x</div><p>y</p>z",
            "<span class=\"m\"><i>ε</i> → 0</span>",
            "H<sub>2</sub>O",
            r#"<a href="https://example.org/?x=1&amp;y=2">می‌روم 👩‍🔬</a>"#,
            r#"<span data-tex="a&amp;b &lt; c &quot;d&quot;">x</span>"#,
            "q<script>1</script>r",
        ] {
            let once = normalise_inline(s);
            assert_eq!(normalise_inline(&once), once, "{s:?}");
        }
    }

    #[test]
    fn html_blocks_lose_scripts_and_handlers_only() {
        assert_eq!(strip_active("<div class=\"eq\"><i>x</i></div>"), "<div class=\"eq\"><i>x</i></div>");
        for html in ["a<script>bad()</script>b", "a<ScRiPt>bad()</SCRIPT  >b"] {
            assert_eq!(strip_active(html), "ab");
            assert_eq!(normalise_inline(html), "ab");
        }
        assert_eq!(strip_active("<b onclick=\"x()\" id=\"k\">t</b>"), "<b id=\"k\">t</b>");
        assert_eq!(strip_active("<img src=\"a.png\" onerror=\"x()\"/>"), "<img src=\"a.png\"/>");
        assert_eq!(strip_active("<!-- keep -->t"), "<!-- keep -->t");
    }

    #[test]
    fn the_reference_decks_inline_markup_is_already_normal() {
        // Typical markup from the reference deck must not change when re-saved after an edit.
        for s in [
            "Alice Smith<sup>1,2</sup> · Bob Jones",
            "For <span class=\"m\"><i>z</i></span> , with height",
            "lim<sub><i>ε</i>→0<sup>+</sup></sub> Im",
        ] {
            assert_eq!(normalise_inline(s), s);
        }
    }
}

#[cfg(test)]
mod maths_tests {
    use super::normalise_inline;

    #[test]
    fn a_typeset_formula_keeps_the_styles_that_place_its_scripts() {
        let h = "a <span class=\"m lys-tex inline\" data-tex=\"x^2\"><span class=\"katex\"><span class=\"vlist\" style=\"top:-3.1em;height:0.8em\"><span class=\"pstrut\" style=\"height:3em\"></span>2</span></span></span> b";
        assert_eq!(normalise_inline(h), h);
    }
}

#[cfg(test)]
mod list_tests {
    use super::{normalise_inline, toggle_list};

    #[test]
    fn lists_keep_their_markers_and_toggle_back_to_lines() {
        let typed = "<ul><li>one</li><li><strike>two</strike></li></ul>";
        let kept = normalise_inline(typed);
        assert!(kept.starts_with("<ul style=") && kept.contains("<li>one</li><li><s>two</s></li></ul>"), "{kept}");
        assert_eq!(normalise_inline(&kept), kept);
        let list = toggle_list("a<br><b>b</b>", false);
        assert!(list.contains("<li>a</li><li><b>b</b></li>"), "{list}");
        assert_eq!(toggle_list(&list, false), "a<br><b>b</b>");
        let numbered = toggle_list(&list, true);
        assert!(numbered.starts_with("<ol ") && numbered.contains("<li>a</li>"), "{numbered}");
    }
}
