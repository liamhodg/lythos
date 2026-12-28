//! Chat edits must leave new text editable and its colour and size under editor control.

use std::collections::HashSet;
use std::ops::Range;

use lythos_model::html::{attribute, markup};
use lythos_model::{Block, DeckText, replace_inline};

/// Style properties that only the editor's own controls may set on text.
const OWNED: [&str; 6] = ["color", "-webkit-text-fill-color", "font", "font-size", "font-family", "zoom"];

const TEX: [&str; 15] = [
    "color",
    "textcolor",
    "colorbox",
    "fcolorbox",
    "tiny",
    "scriptsize",
    "footnotesize",
    "small",
    "normalsize",
    "large",
    "Large",
    "LARGE",
    "huge",
    "Huge",
    "fontsize",
];

/// What code may not add: words painted as pixels or shapes, and text styling from script.
const PAINTED: [(&str, &str); 6] = [
    ("fillText(", "paints words the user cannot edit"),
    ("strokeText(", "paints words the user cannot edit"),
    ("TextGeometry", "makes words the user cannot edit"),
    (".style.color", "sets a colour over the editor's controls"),
    (".style.fontSize", "sets a size over the editor's controls"),
    (".style.fontFamily", "sets a face over the editor's controls"),
];

/// Where code writes into the page. Writing text there that it read from the slide is fine;
/// writing words of its own is not.
const SINKS: [&str; 5] = [".innerHTML", ".innerText", ".textContent", "insertAdjacentHTML(", "createTextNode("];

pub(crate) fn tags(html: &str) -> impl Iterator<Item = (Range<usize>, lythos_model::html::Tag)> {
    markup(html).filter_map(|(range, tag)| {
        let tag = tag.filter(|t| !t.closing)?;
        Some((range.start..range.start + tag.len, tag))
    })
}

fn property(declaration: &str) -> String {
    declaration.split(':').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// `html` without the inline declarations of the properties in `props` (and the `<font>`
/// attributes that say the same), so that the block's own setting reaches every word.
pub fn drop_inline(html: &str, props: &[&str]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for (range, parsed) in tags(html) {
        let mut tag = html[range.clone()].to_owned();
        if let Some((at, value)) = attribute(&tag, "style") {
            let kept: Vec<&str> = value
                .split(';')
                .map(str::trim)
                .filter(|d| !d.is_empty() && !props.contains(&property(d).as_str()))
                .collect();
            if kept.len() != value.split(';').filter(|d| !d.trim().is_empty()).count() {
                let new = if kept.is_empty() {
                    String::new()
                } else {
                    format!("style=\"{}\"", kept.join(";").replace('"', "'"))
                };
                tag.replace_range(at, &new);
            }
        }
        for (prop, attr) in [("color", "color"), ("font-size", "size"), ("font-family", "face")] {
            if props.contains(&prop)
                && parsed.name == "font"
                && let Some((at, _)) = attribute(&tag, attr)
            {
                tag.replace_range(at, "");
            }
        }
        if tag.ends_with(" >") {
            tag.remove(tag.len() - 2);
        }
        out.push_str(&html[last..range.start]);
        out.push_str(&tag);
        last = range.end;
    }
    out.push_str(&html[last..]);
    out
}

type Problem = (String, String);

fn tex_problems(tex: &str, out: &mut Vec<Problem>) {
    for name in
        tex.split('\\').skip(1).map(|p| p.chars().take_while(char::is_ascii_alphabetic).collect::<String>())
    {
        if TEX.contains(&name.as_str()) {
            out.push((
                format!("\\{name} in maths fixes a colour or size; leave it out and style it with block.style or block.part"),
                format!("\\{name} {tex}"),
            ));
        }
    }
}

fn html_problems(html: &str, out: &mut Vec<Problem>) {
    // Typeset maths is the editor's own markup: judge it by its source.
    let source = replace_inline(html, |tex| {
        tex_problems(tex, out);
        Some(String::new())
    });
    for range in lythos_model::dollar_formulas(&source) {
        tex_problems(&source[range], out);
    }
    for (range, parsed) in tags(&source) {
        let tag = &source[range];
        let mut say = |why: &str| out.push((why.to_owned(), tag.to_owned()));
        match parsed.name.as_str() {
            "text" | "tspan" | "textpath" | "foreignobject" => {
                say("words inside an SVG cannot be edited; put them in a text block or a 3D label")
            }
            "iframe" | "object" | "embed" => say("iframe, object and embed hold content the user cannot edit"),
            "input" | "textarea" | "select" | "script" => say("form fields and scripts are not slide text"),
            "style" => say("put @keyframes in index.html and styles in design.style, not in a slide's markup"),
            "font" => say("<font> overrides the colour and size controls"),
            _ => {}
        }
        if let Some(style) = parsed.attr("style") {
            for d in style.split(';') {
                let p = property(d);
                if OWNED.contains(&p.as_str()) || (p == "content" && d.contains(['"', '\''])) {
                    say(&format!(
                        "inline `{p}` bypasses the colour and size controls; remove it and style with block.style or block.part"
                    ));
                }
            }
        }
    }
}

fn block_source(b: &Block) -> impl Iterator<Item = &String> {
    [&b.tag, &b.title, &b.text, &b.html].into_iter().flatten()
}

fn deck_all(t: &DeckText) -> Vec<Problem> {
    let mut out = Vec::new();
    for b in t.slides.iter().flat_map(|s| &s.blocks) {
        for h in block_source(b) {
            html_problems(h, &mut out);
        }
        if let Some(tex) = &b.tex {
            tex_problems(tex, &mut out);
        }
    }
    for l in t.labels.values() {
        html_problems(l, &mut out);
    }
    out
}

fn new_ones(before: Vec<Problem>, after: Vec<Problem>) -> Vec<String> {
    let had: HashSet<String> = before.into_iter().map(|p| p.1).collect();
    let mut out: Vec<String> = Vec::new();
    for (why, piece) in after {
        if !had.contains(&piece) {
            let short: String = piece.chars().take(80).collect();
            let line = format!("{why} (at `{short}`)");
            if !out.contains(&line) {
                out.push(line);
            }
        }
    }
    out
}

pub fn markup_problems(before: &str, after: &str) -> Vec<String> {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    html_problems(before, &mut a);
    html_problems(after, &mut b);
    new_ones(a, b)
}

pub fn equation_problems(before: &str, after: &str) -> Vec<String> {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    tex_problems(before, &mut a);
    tex_problems(after, &mut b);
    new_ones(a, b)
}

pub fn deck_problems(before: &DeckText, after: &DeckText) -> Vec<String> {
    new_ones(deck_all(before), deck_all(after))
}

fn has_words(s: &str) -> bool {
    let (mut tag, mut hole, mut run) = (false, 0u32, 0);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' if chars.peek() == Some(&'{') => hole += 1,
            '}' if hole > 0 => hole -= 1,
            '<' if hole == 0 && chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') => tag = true,
            '>' if tag => tag = false,
            _ => {}
        }
        run = if !tag && hole == 0 && c.is_alphabetic() { run + 1 } else { 0 };
        if run == 2 {
            return true;
        }
    }
    false
}

fn literals(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = code.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            ';' | '\n' => break,
            '"' | '\'' | '`' => {
                let mut escaped = false;
                for (j, d) in chars.by_ref() {
                    if !escaped && d == c {
                        out.push(&code[i + 1..j]);
                        break;
                    }
                    escaped = !escaped && d == '\\';
                }
            }
            _ => {}
        }
    }
    out
}

fn written_words(code: &str) -> HashSet<&str> {
    let mut out = HashSet::new();
    for sink in SINKS {
        for (at, _) in code.match_indices(sink) {
            let rest = &code[at + sink.len()..];
            // A property counts when it is assigned to, not when it is read.
            let rest = if sink.ends_with('(') {
                rest
            } else {
                let after = rest.trim_start();
                let Some(value) =
                    after.strip_prefix("+=").or_else(|| after.strip_prefix('=').filter(|v| !v.starts_with('=')))
                else {
                    continue;
                };
                value.trim_start()
            };
            // The first argument of insertAdjacentHTML says where, not what.
            let skip = usize::from(sink == "insertAdjacentHTML(");
            out.extend(literals(rest).into_iter().skip(skip).filter(|l| has_words(l)));
        }
    }
    out
}

fn code_problems(old: &str, new: &str) -> Vec<String> {
    let mut out: Vec<String> = PAINTED
        .iter()
        .filter(|(call, _)| new.matches(*call).count() > old.matches(*call).count())
        .map(|(call, why)| format!("`{call}` {why}"))
        .collect();
    let had = written_words(old);
    let mut words: Vec<&str> = written_words(new).into_iter().filter(|w| !had.contains(w)).collect();
    words.sort_unstable();
    out.extend(words.into_iter().map(|w| {
        format!(
            "the code writes its own words (`{}`); put them in a text block or a 3D label and animate that",
            w.chars().take(60).collect::<String>()
        )
    }));
    out
}

fn page_parts(page: &str) -> (Vec<String>, Vec<String>, String) {
    let (mut scripts, mut styles, mut words) = (Vec::new(), Vec::new(), Vec::new());
    let mut last = 0;
    for (range, tag) in markup(page) {
        let text = page[last..range.start].trim();
        if has_words(text) {
            words.push(text.to_owned());
        }
        last = range.end;
        let Some(tag) = tag.filter(|t| !t.closing) else { continue };
        if let Some(style) = tag.attr("style") {
            styles.push(style.to_owned());
        }
        let body = &page[range.start + tag.len..last];
        match tag.name.as_str() {
            "script" => scripts.push(body),
            "style" => styles.push(body.to_owned()),
            _ if has_words(body.trim()) => words.push(body.trim().to_owned()),
            _ => {}
        }
    }
    let tail = page[last..].trim();
    if has_words(tail) {
        words.push(tail.to_owned());
    }
    let owned = styles
        .iter()
        .flat_map(|s| s.split(['{', '}', ';']))
        .map(str::trim)
        .filter(|d| {
            let p = property(d);
            d.contains(':')
                && (OWNED.contains(&p.as_str())
                    || (p == "content"
                        && d.split_once(':').is_some_and(|(_, v)| v.contains(['"', '\'']) && has_words(v))))
        })
        .map(str::to_owned)
        .collect();
    (words, owned, scripts.join("\n"))
}

fn page_problems(old: &str, new: &str) -> Vec<String> {
    let (words0, styles0, code0) = page_parts(old);
    let (words1, styles1, code1) = page_parts(new);
    let mut out: Vec<String> = words1
        .iter()
        .filter(|w| !words0.contains(w))
        .map(|w| {
            format!(
                "words written straight into the page cannot be edited (`{}`); put them in a text block",
                w.chars().take(60).collect::<String>()
            )
        })
        .collect();
    out.extend(styles1.iter().filter(|d| !styles0.contains(d)).map(|d| {
        format!("`{d}` in a stylesheet overrides the colour and size controls; use design.style, block.style or block.part (shapes can use fill, stroke, background and border-color)")
    }));
    out.extend(code_problems(&code0, &code1));
    if new.matches("lythos-hook").count() < old.matches("lythos-hook").count() {
        out.push("a line marked lythos-hook was removed".to_owned());
    }
    out
}

/// What is wrong with the chat's new version of one of the deck's files. `before` is empty for a
/// file it created.
pub fn file_problems(member: &str, before: &[u8], after: &[u8]) -> Vec<String> {
    let old = String::from_utf8_lossy(before);
    let new = String::from_utf8_lossy(after);
    let lines = if member == "text.json" {
        match DeckText::parse(&new) {
            Ok(a) => deck_problems(&DeckText::parse(&old).unwrap_or_default(), &a),
            Err(e) => vec![format!("it is not valid: {e}")],
        }
    } else if member.ends_with(".html") {
        page_problems(&old, &new)
    } else if member.ends_with(".js") {
        code_problems(&old, &new)
    } else if member.ends_with(".css") {
        page_problems(&format!("<style>{old}</style>"), &format!("<style>{new}</style>"))
    } else {
        Vec::new()
    };
    lines.into_iter().map(|l| format!("{member}: {l}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_svg_title_does_not_hide_following_markup() {
        assert!(!markup_problems("", "<svg><title/><script>x()</script></svg>").is_empty());
    }

    #[test]
    fn inline_colour_and_size_are_new_problems_only_when_new() {
        let old = r#"<div class="eq" style="display:flex;color:#c00">a</div>"#;
        assert!(markup_problems(old, old).is_empty());
        assert!(markup_problems("", r#"<div style="display:flex;gap:8px">a <i>b</i></div>"#).is_empty());
        for bad in [
            r#"<span style="color: red">x</span>"#,
            r#"<div STYLE='font-size:40px'>x</div>"#,
            r#"<font color=red>x</font>"#,
            "<style>.a{}</style>",
            "<svg><text x=\"0\">hi</text></svg>",
            "<iframe></iframe>",
            r"so $\color{red}x$",
            r"costs $5, then $\color{red}x$",
            &lythos_model::inline_html(r" \color{red}x ", "<i>x</i>"),
        ] {
            assert!(!markup_problems("", bad).is_empty(), "{bad}");
        }
        assert!(markup_problems("", "<svg><path d=\"M0 0\"/></svg><canvas></canvas> and $x^2$").is_empty());
        assert!(!equation_problems("", r"\Large x").is_empty());
        assert!(equation_problems("", r"\sum_i \smallsetminus").is_empty());
    }

    #[test]
    fn dropping_a_property_keeps_the_rest_of_the_markup() {
        let html = r#"<div class="a" style="display:flex; color:red"><span style="color:#000">x</span> <font color="red">y</font></div>"#;
        assert_eq!(
            drop_inline(html, &["color"]),
            r#"<div class="a" style="display:flex"><span>x</span> <font>y</font></div>"#
        );
        assert_eq!(drop_inline("<b>é</b> <", &["color"]), "<b>é</b> <");
        let html = r#"<p title='example style="color:blue" >' style="color:red">ok</p>"#;
        assert_eq!(drop_inline(html, &["color"]), r#"<p title='example style="color:blue" >'>ok</p>"#);
        assert!(!markup_problems("", html).is_empty());
        assert!(markup_problems("", r#"<p title='example style="color:blue"'>ok</p>"#).is_empty());
    }

    #[test]
    fn code_may_animate_and_draw_but_not_bring_its_own_words() {
        let js = |new: &str| file_problems("scenes/a.js", b"", new.as_bytes());
        for fine in [
            "ctx.arc(x, y, 4, 0, 7); el.animate([{ opacity: 0 }, { opacity: 1 }], 600);",
            "el.innerHTML = '<svg viewBox=\"0 0 9 9\"><circle r=\"4\" fill=\"red\"/></svg>';",
            "el.textContent = el.dataset.full.slice(0, n); if (el.textContent === 'done') go();",
            "out.textContent = Math.round(v) + '%'; box.insertAdjacentHTML('beforeend', '<i></i>');",
        ] {
            assert!(js(fine).is_empty(), "{fine}: {:?}", js(fine));
        }
        for wrong in [
            "ctx.fillText(s, 0, 0)",
            "el.textContent = 'Results so far'",
            "el.innerHTML = `<b>Total</b> ${n}`",
            "el.style.color = 'red'",
        ] {
            assert!(!js(wrong).is_empty(), "{wrong}");
        }
        assert!(file_problems("scenes/a.js", b"ctx.fillText(a)", b"ctx.fillText(b)").is_empty());
    }

    #[test]
    fn the_page_may_gain_animation_but_not_words_or_text_styling() {
        let old =
            "<style>.h{color:red}</style><!-- note --><div id=\"stage\"><p>Kept</p></div>\n<!-- lythos-hook -->";
        let page = |new: &str| file_problems("index.html", old.as_bytes(), new.as_bytes());
        let animated = old.replace(
            ".h{color:red}",
            ".h{color:red}@keyframes rise{from{transform:translateY(9px)}}.rise{animation:rise 1s}.dot::after{content:\"\";background:red}",
        ) + "<div class=\"rise\"><svg><circle r=\"4\"/></svg></div><script>el.animate(k, 500)</script>";
        assert!(page(&animated).is_empty(), "{:?}", page(&animated));
        for wrong in [
            old.replace("Kept", "Kept</p><p>Sneaked in"),
            old.replace(".h{color:red}", ".h{color:red}.x{font-size:40px}"),
            old.replace(".h{color:red}", ".h{color:red}.x::after{content:\"Note\"}"),
            old.replace("<!-- lythos-hook -->", ""),
        ] {
            assert!(!page(&wrong).is_empty(), "{wrong}");
        }
    }
}
