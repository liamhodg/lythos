//! Equations as the deck stores them: the markup around KaTeX's output, finding
//! inline equations in a block's HTML, and the translator that turns the reference deck's
//! hand-written equations into LaTeX.

use crate::html::{esc_attr, read_tag};

fn unesc(v: &str) -> String {
    v.replace("&nbsp;", "\u{a0}").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// The stored HTML of a display equation: `rendered` is KaTeX's output for `tex`.
pub fn display_html(tex: &str, rendered: &str) -> String {
    format!("<div class=\"lys-tex\" data-tex=\"{0}\" aria-label=\"{0}\">{1}</div>", esc_attr(tex), rendered)
}

/// The markup of an inline equation inside a title or text.
pub fn inline_html(tex: &str, rendered: &str) -> String {
    format!("<span class=\"m lys-tex inline\" data-tex=\"{}\">{}</span>", esc_attr(tex), rendered)
}

/// The `data-tex` of the first element of `html`, if it has one.
pub fn data_tex(html: &str) -> Option<String> {
    let t = read_tag(html.trim_start())?;
    t.attrs.iter().find(|(k, _)| k == "data-tex").map(|(_, v)| unesc(v))
}

/// One inline equation found in a piece of HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inline {
    /// Byte range of the whole `<span>…</span>`.
    pub range: std::ops::Range<usize>,
    pub tex: String,
}

/// Every `span.lys-tex.inline` in `html`, in order. Spans nest only through the equation's own
/// markup, which is skipped over.
pub fn inline_equations(html: &str) -> Vec<Inline> {
    // Class values are case-sensitive and read verbatim. Most blocks have
    // no equations, so avoid tokenizing all of their markup on every edit.
    if !html.contains("lys-tex") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = html[i..].find('<') {
        let at = i + p;
        let Some(tag) = read_tag(&html[at..]) else {
            i = at + 1;
            continue;
        };
        let is_eq = !tag.closing && tag.name == "span" && tag.attrs.iter().any(|(k, v)| k == "class" && v.split_whitespace().any(|c| c == "lys-tex"));
        if !is_eq {
            i = at + tag.len;
            continue;
        }
        let tex = tag.attrs.iter().find(|(k, _)| k == "data-tex").map(|(_, v)| unesc(v));
        let end = matching_close(html, at + tag.len);
        if let Some(tex) = tex {
            out.push(Inline { range: at..end, tex });
        }
        i = end;
    }
    out
}

/// The byte just after the `</span>` closing the span whose content starts at `from`.
pub(crate) fn matching_close(html: &str, from: usize) -> usize {
    close_of(html, from, "span").1
}

/// Replace the inline equations of `html` with the strings `f` returns for their source, keeping
/// everything else byte for byte.
pub fn replace_inline(html: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    replace_ranges(html, inline_equations(html).into_iter().filter_map(|eq| Some((eq.range, f(&eq.tex)?))))
}

fn replace_ranges(html: &str, replacements: impl Iterator<Item = (std::ops::Range<usize>, String)>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    for (range, new) in replacements {
        out.push_str(&html[last..range.start]);
        out.push_str(&new);
        last = range.end;
    }
    out.push_str(&html[last..]);
    out
}

/// One hand-written formula inside a block's HTML: a `span.m`, or a `div.eq` set inside a
/// theorem box. `range` covers what is replaced (the whole span; a div's content, which keeps
/// the div and its layout).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyInline {
    pub range: std::ops::Range<usize>,
    pub tex: String,
    /// Set in a `div.eq`: typeset with `\displaystyle`, still as an inline equation.
    pub display: bool,
}

fn close_of(html: &str, from: usize, name: &str) -> (usize, usize) {
    let mut depth = 1;
    let mut i = from;
    while let Some(p) = html[i..].find('<') {
        let at = i + p;
        match read_tag(&html[at..]) {
            Some(t) => {
                if t.name == name {
                    if t.closing {
                        depth -= 1;
                        if depth == 0 {
                            return (at, at + t.len);
                        }
                    } else {
                        depth += 1;
                    }
                }
                i = at + t.len;
            }
            None => i = at + 1,
        }
    }
    (html.len(), html.len())
}

/// The hand-written formulas of `html` that are not equations yet, in order.
pub fn legacy_inlines(html: &str) -> Vec<LegacyInline> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = html[i..].find('<') {
        let at = i + p;
        let Some(tag) = read_tag(&html[at..]) else {
            i = at + 1;
            continue;
        };
        let has = |c: &str| tag.attrs.iter().any(|(k, v)| k == "class" && v.split_whitespace().any(|x| x == c));
        if tag.closing || !(tag.name == "span" && has("m") && !has("lys-tex") || tag.name == "div" && has("eq")) {
            i = at + tag.len;
            continue;
        }
        let start = at + tag.len;
        let (inner_end, end) = close_of(html, start, &tag.name);
        let display = tag.name == "div";
        let src = &html[start..inner_end];
        if display && html[..at].trim().is_empty() {
            // A whole-block equation is converted as a block, not in place.
            i = end;
            continue;
        }
        let tex = legacy_to_tex(src);
        if !tex.is_empty() {
            let range = if display { start..inner_end } else { at..end };
            out.push(LegacyInline { range, tex: if display { format!("\\displaystyle {tex}") } else { tex }, display });
        }
        i = end;
    }
    out
}

/// Replace the hand-written formulas of `html` with `f(inline)`'s markup, byte for byte elsewhere.
pub fn replace_legacy(html: &str, mut f: impl FnMut(&LegacyInline) -> Option<String>) -> String {
    replace_ranges(
        html,
        legacy_inlines(html).into_iter().filter_map(|eq| {
            let new = f(&eq)?;
            Some((eq.range, new))
        }),
    )
}

// ---------------------------------------------------------------- legacy translator

enum Node {
    Text(String),
    El { tag: String, class: String, kids: Vec<Node> },
}

fn parse_nodes(html: &str) -> Vec<Node> {
    let mut stack: Vec<(String, String, Vec<Node>)> = vec![(String::new(), String::new(), Vec::new())];
    let mut i = 0;
    while i < html.len() {
        if html.as_bytes()[i] == b'<'
            && let Some(t) = read_tag(&html[i..])
        {
            i += t.len;
            if t.closing {
                if stack.len() > 1
                    && stack.last().is_some_and(|f| f.0 == t.name)
                    && let Some((tag, class, kids)) = stack.pop()
                    && let Some(top) = stack.last_mut()
                {
                    top.2.push(Node::El { tag, class, kids });
                }
            } else if matches!(t.name.as_str(), "br" | "img" | "hr") {
                // Void elements carry nothing a formula needs.
            } else {
                let class = t.attrs.iter().find(|(k, _)| k == "class").map(|(_, v)| v.clone()).unwrap_or_default();
                stack.push((t.name, class, Vec::new()));
            }
            continue;
        }
        let first = html[i..].chars().next().map_or(1, char::len_utf8);
        let end = html[i + first..].find('<').map_or(html.len(), |p| p + i + first);
        if let Some(top) = stack.last_mut() {
            top.2.push(Node::Text(unesc(&html[i..end])));
        }
        i = end;
    }
    while stack.len() > 1 {
        if let Some((tag, class, kids)) = stack.pop()
            && let Some(top) = stack.last_mut()
        {
            top.2.push(Node::El { tag, class, kids });
        }
    }
    stack.pop().map(|f| f.2).unwrap_or_default()
}

/// Operators KaTeX has a command for; other upright runs become `\operatorname`.
const KNOWN_OPS: &[&str] = &["lim", "det", "log", "arg", "max", "min", "sup", "inf", "exp", "sin", "cos", "tan", "ln", "deg", "dim", "ker", "gcd"];

fn symbol(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{2212}' => "-",
        '\u{d7}' => "\\times",
        '\u{226a}' => "\\ll",
        '\u{226b}' => "\\gg",
        '\u{2192}' => "\\to",
        '\u{2190}' => "\\leftarrow",
        '\u{221e}' => "\\infty",
        '\u{22a4}' => "\\top",
        '\u{2009}' | '\u{202f}' => "\\,",
        '~' => "\\sim",
        '{' => "\\{",
        '}' => "\\}",
        '\u{2202}' => "\\partial",
        '\u{2265}' => "\\ge",
        '\u{2264}' => "\\le",
        '\u{2260}' => "\\ne",
        '\u{2248}' => "\\approx",
        '\u{223c}' => "\\sim",
        '\u{2016}' => "\\|",
        '\u{2218}' => "\\circ",
        '\u{22c5}' | '\u{b7}' => "\\cdot",
        '\u{b1}' => "\\pm",
        '\u{2211}' => "\\sum",
        '\u{220f}' => "\\prod",
        '\u{222b}' => "\\int",
        '\u{1d53c}' => "\\mathbb{E}",
        '\u{2115}' => "\\mathbb{N}",
        '\u{211d}' => "\\mathbb{R}",
        '\u{2102}' => "\\mathbb{C}",
        '\u{a0}' => "~",
        '\u{3b1}' => "\\alpha",
        '\u{3b2}' => "\\beta",
        '\u{3b3}' => "\\gamma",
        '\u{3b4}' => "\\delta",
        '\u{3b5}' => "\\varepsilon",
        '\u{3b6}' => "\\zeta",
        '\u{3b7}' => "\\eta",
        '\u{3b8}' => "\\theta",
        '\u{3ba}' => "\\kappa",
        '\u{3bb}' => "\\lambda",
        '\u{3bc}' => "\\mu",
        '\u{3bd}' => "\\nu",
        '\u{3be}' => "\\xi",
        '\u{3c0}' => "\\pi",
        '\u{3c1}' => "\\rho",
        '\u{3c3}' => "\\sigma",
        '\u{3c4}' => "\\tau",
        '\u{3c6}' => "\\varphi",
        '\u{3c7}' => "\\chi",
        '\u{3c8}' => "\\psi",
        '\u{3c9}' => "\\omega",
        '\u{393}' => "\\Gamma",
        '\u{394}' => "\\Delta",
        '\u{398}' => "\\Theta",
        '\u{39b}' => "\\Lambda",
        '\u{3a0}' => "\\Pi",
        '\u{3a3}' => "\\Sigma",
        '\u{3a9}' => "\\Omega",
        '\u{2080}' => "_{0}",
        '\u{2081}' => "_{1}",
        '\u{2082}' => "_{2}",
        '\u{2083}' => "_{3}",
        '\u{2084}' => "_{4}",
        '\u{2085}' => "_{5}",
        '\u{2086}' => "_{6}",
        '\u{2087}' => "_{7}",
        '\u{2088}' => "_{8}",
        '\u{2089}' => "_{9}",
        _ => return None,
    })
}

/// Append `s`, inserting a space where a command name would otherwise run into a letter.
fn push(out: &mut String, s: &str) {
    if let (Some(first), Some(_)) = (s.chars().next(), out.chars().last())
        && first.is_ascii_alphabetic()
        && ends_with_command(out)
    {
        out.push(' ');
    }
    out.push_str(s);
}

fn ends_with_command(s: &str) -> bool {
    let tail: String = s.chars().rev().take_while(char::is_ascii_alphabetic).collect();
    let before = &s[..s.len() - tail.len()];
    !tail.is_empty() && before.ends_with('\\')
}

struct Tr {
    out: String,
    /// A `\sqrt{` is open and takes the next letters or digits.
    sqrt: bool,
    /// Open `bp` brackets, so closing ones match.
    brackets: usize,
}

impl Tr {
    fn text(&mut self, t: &str, italic: bool) {
        let chars: Vec<char> = t.chars().collect();
        let mut i = 0;
        if self.sqrt {
            while i < chars.len() && chars[i].is_alphanumeric() {
                self.out.push(chars[i]);
                i += 1;
            }
            self.out.push('}');
            self.sqrt = false;
        }
        while i < chars.len() {
            let c = chars[i];
            if c == '\u{221a}' {
                // Square root of the next letter or digit run.
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_alphanumeric() {
                    j += 1;
                }
                let arg: String = chars[i + 1..j].iter().collect();
                push(&mut self.out, &format!("\\sqrt{{{arg}"));
                if j < chars.len() {
                    self.out.push('}');
                } else {
                    self.sqrt = true;
                }
                i = j.max(i + 1);
            } else if c.is_ascii_alphabetic() && !italic {
                let mut j = i;
                while j < chars.len() && chars[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let run: String = chars[i..j].iter().collect();
                if run.len() >= 2 {
                    if KNOWN_OPS.contains(&run.as_str()) {
                        push(&mut self.out, &format!("\\{run}"));
                    } else {
                        push(&mut self.out, &format!("\\operatorname{{{run}}}"));
                    }
                } else {
                    push(&mut self.out, &run);
                }
                i = j;
            } else if c == ',' && i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(char::is_ascii_digit) {
                // A thousands separator: "4,000" is one number, not a list with a gap.
                self.out.push_str("{,}");
                i += 1;
            } else if let Some(s) = symbol(c) {
                push(&mut self.out, s);
                i += 1;
            } else if c == '%' || c == '#' || c == '$' || c == '&' || c == '_' {
                self.out.push('\\');
                self.out.push(c);
                i += 1;
            } else if c.is_whitespace() {
                if !self.out.ends_with(' ') && !self.out.is_empty() {
                    self.out.push(' ');
                }
                i += 1;
            } else {
                push(&mut self.out, &c.to_string());
                i += 1;
            }
        }
    }

    fn group(&mut self, kids: &[Node], italic: bool) -> String {
        let saved = std::mem::take(&mut self.out);
        self.nodes(kids, italic);
        let inner = std::mem::replace(&mut self.out, saved);
        inner.trim().to_string()
    }

    fn bracket(&mut self, kids: &[Node]) {
        let inner = self.group(kids, false);
        match inner.as_str() {
            "(" | "[" | "\\{" | "{" | "|" if self.brackets == 0 || inner != "|" => {
                self.brackets += 1;
                push(&mut self.out, &format!("\\left{}", if inner == "{" { "\\{" } else { &inner }));
            }
            ")" | "]" | "\\}" | "}" if self.brackets > 0 => {
                self.brackets -= 1;
                push(&mut self.out, &format!("\\right{}", if inner == "}" { "\\}" } else { &inner }));
            }
            other => push(&mut self.out, other),
        }
    }

    fn element(&mut self, tag: &str, class: &str, kids: &[Node], italic: bool) {
        let has = |c: &str| class.split_whitespace().any(|x| x == c);
        let spans: Vec<&Node> = kids.iter().filter(|k| matches!(k, Node::El { .. })).collect();
        match tag {
            "i" | "em" => self.nodes(kids, true),
            "b" | "strong" => {
                let g = self.group(kids, false);
                push(&mut self.out, &format!("\\mathbf{{{g}}}"));
            }
            "sub" | "sup" => {
                let g = self.group(kids, false);
                let mark = if tag == "sub" { '_' } else { '^' };
                self.out.push(mark);
                self.out.push('{');
                self.out.push_str(&g);
                self.out.push('}');
            }
            _ if has("fr") && spans.len() == 2 => {
                let a = self.child_group(spans[0]);
                let b = self.child_group(spans[1]);
                push(&mut self.out, &format!("\\frac{{{a}}}{{{b}}}"));
            }
            _ if has("sum") && spans.len() == 2 => {
                let sign = self.child_group(spans[0]);
                let below = self.child_group(spans[1]);
                let cmd = match sign.trim() {
                    "\\prod" => "\\prod",
                    "\\int" => "\\int",
                    _ => "\\sum",
                };
                push(&mut self.out, &format!("{cmd}_{{{below}}}"));
            }
            _ if has("box") => {
                let g = self.group(kids, false);
                push(&mut self.out, &format!("\\boxed{{{g}}}"));
            }
            _ if has("bp") => self.bracket(kids),
            _ => self.nodes(kids, italic),
        }
    }

    fn child_group(&mut self, n: &Node) -> String {
        match n {
            Node::El { kids, .. } => self.group(kids, false),
            Node::Text(t) => t.clone(),
        }
    }

    fn nodes(&mut self, nodes: &[Node], italic: bool) {
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t, italic),
                Node::El { tag, class, kids } => self.element(tag, class, kids, italic),
            }
        }
    }
}

/// Translate the reference deck's hand-written equation markup (`div.eq`, `span.m` content, with
/// `.fr`, `.sum`, `.box`, `.bp`, `<sub>`, `<sup>`, `<i>`) to LaTeX. The result is for the user to
/// review in the LaTeX panel: it is never applied silently.
pub fn legacy_to_tex(html: &str) -> String {
    let nodes = parse_nodes(html);
    let mut t = Tr { out: String::new(), sqrt: false, brackets: 0 };
    t.nodes(&nodes, false);
    // Spaces next to brackets and braces carry no meaning in a formula.
    let mut s = t.out.trim().to_string();
    while s.contains("  ") {
        s = s.replace("  ", " ");
    }
    s
}

/// True if `html` is the reference deck's hand-written display equation (a `div.eq`).
pub fn is_legacy_equation(html: &str) -> bool {
    read_tag(html.trim_start()).is_some_and(|t| !t.closing && t.attrs.iter().any(|(k, v)| k == "class" && v.split_whitespace().any(|c| c == "eq")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_markup_round_trips_its_source() {
        let h = display_html("a<b & \"c\"", "<span class=\"katex\">x</span>");
        assert!(h.starts_with("<div class=\"lys-tex\" data-tex=\"a&lt;b &amp; &quot;c&quot;\""));
        assert_eq!(data_tex(&h).as_deref(), Some("a<b & \"c\""));
    }

    #[test]
    fn inline_equations_are_found_and_replaced() {
        let h = format!("x {} y {} z", inline_html("a", "<span>1</span>"), inline_html("b", "<span class=\"k\"><span>2</span></span>"));
        let found = inline_equations(&h);
        assert_eq!(found.iter().map(|e| e.tex.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        let out = replace_inline(&h, |t| (t == "b").then(|| "<i>B</i>".to_string()));
        assert!(out.starts_with("x <span class=\"m lys-tex inline\" data-tex=\"a\"><span>1</span></span> y <i>B</i> z"));
        assert!(inline_equations("plain <span class=\"m\">n</span>").is_empty());
    }

    #[test]
    fn slide_7_equations_translate() {
        let a = "<div class=\"eq\"><span><i>m</i>(<i>z</i>) =</span><span class=\"fr\"><span>1</span><span><i>n</i></span></span><span>tr(<i>A</i> \u{2212} <i>zI</i>)<sup>\u{2212}1</sup></span></div>";
        assert_eq!(legacy_to_tex(a), "m(z) =\\frac{1}{n}\\operatorname{tr}(A - zI)^{-1}");
        let b = "<div class=\"eq\"><span><i>\u{3c1}</i>(<i>x</i>) =</span><span class=\"fr\"><span>1</span><span><i>\u{3c0}</i></span></span><span>lim<sub><i>\u{3b5}</i>\u{2192}0<sup>+</sup></sub> Im <i>m</i>(<i>x</i> + <i>i\u{3b5}</i>)</span></div>";
        assert_eq!(legacy_to_tex(b), "\\rho(x) =\\frac{1}{\\pi}\\lim_{\\varepsilon\\to0^{+}} \\operatorname{Im} m(x + i\\varepsilon)");
    }

    #[test]
    fn relations_thousands_and_spacing_translate() {
        // A bare tilde is the relation, not TeX's non-breaking space.
        assert_eq!(legacy_to_tex("<i>x</i> ~ N(0, <i>I</i><sub>100</sub>)"), "x \\sim N(0, I_{100})");
        // A transposed matrix is X^{\top}, not a superscript inside a superscript.
        assert_eq!(legacy_to_tex("<i>XX</i><sup>\u{22a4}</sup>"), "XX^{\\top}");
        // 4,000 is one number; a comma between words keeps its space.
        assert_eq!(legacy_to_tex("<i>n</i> = 32,000"), "n = 32{,}000");
        assert_eq!(legacy_to_tex("(0, 1)"), "(0, 1)");
        // The thin spaces between factors survive.
        assert_eq!(legacy_to_tex("<i>c</i>\u{2009}<i>z</i>"), "c\\,z");
    }

    #[test]
    fn boxes_sums_and_brackets_translate() {
        let h = "<div class=\"eq\"><span class=\"box\"><span><i>P</i>(<i>z</i>, <i>m</i>) = </span><span class=\"sum\"><span>\u{2211}</span><span><i>i</i>, <i>j</i></span></span><span> <i>c</i><sub><i>ij</i></sub> = 0</span></span></div>";
        assert_eq!(legacy_to_tex(h), "\\boxed{P(z, m) = \\sum_{i, j} c_{ij} = 0}");
        let b = "<span><i>P</i><span class=\"bp\">(</span><i>z</i><span class=\"bp\">)</span> = 0</span>";
        assert_eq!(legacy_to_tex(b), "P\\left(z\\right) = 0");
        assert_eq!(legacy_to_tex("<i>n</i> \u{2265} <i>n</i>\u{2080}"), "n \\ge n_{0}");
        assert_eq!(legacy_to_tex("<i>\u{3c3}</i>(<i>Wx</i>/\u{221a}<i>d</i>)"), "\\sigma(Wx/\\sqrt{d})");
        assert!(is_legacy_equation("<div class=\"eq teq\">x</div>") && !is_legacy_equation("<div class=\"lys-tex\"></div>"));
    }
}
