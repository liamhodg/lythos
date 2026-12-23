//! Words drawn as SVG `<text>` cannot be typed into. This turns each into an ordinary element in
//! the same place (a `foreignObject` holding a `div`), which the editor can type into and style.

use serde_json::{Value, json};

use super::block::{block_of, edit_block, resolve};
use super::{CommandSpec, bad, cmd, has_doc};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!("block.convert_labels", "Make Diagram Labels Editable", ["Home"], None, "{target}", has_doc, convert_command)]
}

type Attrs = Vec<(String, String)>;

/// A tag at `html[at..]`: its name, attributes, whether it closes or closes itself, and its length.
struct Tag {
    name: String,
    attrs: Attrs,
    closing: bool,
    empty: bool,
    len: usize,
}

fn read_tag(s: &str) -> Option<Tag> {
    let b = s.as_bytes();
    let closing = b.get(1) == Some(&b'/');
    let start = 1 + usize::from(closing);
    if b.first() != Some(&b'<') || !b.get(start).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let (mut end, mut quote) = (start, 0u8);
    while end < b.len() && (quote != 0 || b[end] != b'>') {
        if quote == 0 && (b[end] == b'"' || b[end] == b'\'') {
            quote = b[end];
        } else if b[end] == quote {
            quote = 0;
        }
        end += 1;
    }
    if end >= b.len() {
        return None;
    }
    let inner = &s[start..end];
    let name_len = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
    let mut attrs = Attrs::new();
    let mut rest = inner[name_len..].trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    while !rest.is_empty() {
        let n = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
        let key = rest[..n].to_owned();
        rest = rest[n..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            if let Some(q @ ('"' | '\'')) = after.chars().next() {
                let len = after[1..].find(q).unwrap_or(after.len() - 1);
                value = &after[1..1 + len];
                rest = after.get(len + 2..).unwrap_or("");
            } else {
                let len = after.find(char::is_whitespace).unwrap_or(after.len());
                value = &after[..len];
                rest = &after[len..];
            }
        }
        if !key.is_empty() {
            attrs.push((key, value.to_owned()));
        }
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
    }
    Some(Tag { name: inner[..name_len].to_owned(), attrs, closing, empty: inner.ends_with('/'), len: end + 1 })
}

/// An attribute, a declaration in `style` winning over it.
fn get(attrs: &Attrs, name: &str) -> Option<String> {
    let style = attrs.iter().find(|a| a.0 == "style").map(|a| a.1.as_str()).unwrap_or("");
    let declared = style.split(';').filter_map(|d| d.split_once(':')).find(|d| d.0.trim() == name).map(|d| d.1.trim().to_owned());
    declared.or_else(|| attrs.iter().find(|a| a.0 == name).map(|a| a.1.clone()))
}

/// The properties of an SVG text element that the words themselves carry, as CSS.
fn text_css(attrs: &Attrs) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(fill) = get(attrs, "fill").filter(|f| f != "none" && !f.starts_with("url(")) {
        out.push(format!("color:{fill}"));
    }
    if let Some(size) = get(attrs, "font-size") {
        let unitless = size.parse::<f64>().is_ok();
        out.push(format!("font-size:{size}{}", if unitless { "px" } else { "" }));
    }
    for name in ["font-family", "font-weight", "font-style", "letter-spacing"] {
        if let Some(v) = get(attrs, name) {
            out.push(format!("{name}:{v}"));
        }
    }
    out
}

fn quoted(v: &str) -> String {
    v.replace("&quot;", "'").replace('"', "'")
}

/// The words of a `<text>`: its `<tspan>`s become spans.
fn inline(content: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match read_tag(rest) {
            Some(t) if t.name == "tspan" && t.closing => {
                out.push_str("</span>");
                rest = &rest[t.len..];
            }
            Some(t) if t.name == "tspan" => {
                let mut css = text_css(&t.attrs);
                if let Some(dx) = get(&t.attrs, "dx") {
                    css.push(format!("margin-left:{}px", dx.trim_end_matches("px")));
                }
                if let Some(dy) = get(&t.attrs, "dy") {
                    css.push(format!("position:relative;top:{}px", dy.trim_end_matches("px")));
                }
                let style = if css.is_empty() { String::new() } else { format!(" style=\"{}\"", quoted(&css.join(";"))) };
                out.push_str(&format!("<span{style}>{}", if t.empty { "</span>" } else { "" }));
                rest = &rest[t.len..];
            }
            Some(t) => {
                out.push_str(&rest[..t.len]);
                rest = &rest[t.len..];
            }
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The element that stands where one `<text>` did. `above` holds what its ancestors set.
fn label(text: &Attrs, above: &[(String, Attrs)], content: &str) -> String {
    let inherited = |name: &str| get(text, name).or_else(|| above.iter().rev().find_map(|(_, attrs)| get(attrs, name)));
    let mut css = text_css(text);
    if !css.iter().any(|d| d.starts_with("color:")) {
        let fill = inherited("fill").filter(|f| f != "none" && !f.starts_with("url(")).unwrap_or_else(|| "#000".into());
        css.push(format!("color:{fill}"));
    }
    let across = match inherited("text-anchor").as_deref() {
        Some("middle") => "-50%",
        Some("end") => "-100%",
        _ => "0",
    };
    // With a line height of 1 the baseline sits about four fifths of the way down.
    let place = format!("position:absolute;white-space:nowrap;line-height:1;text-align:left;transform:translate({across},-0.82em)");
    let number = |name: &str| get(text, name).unwrap_or_else(|| "0".into());
    let shifted = |at: &str, by: &str| match (number(at).parse::<f64>(), number(by).parse::<f64>()) {
        (Ok(a), Ok(b)) => super::block::trim_num(a + b),
        _ => number(at),
    };
    let mut outer = format!("<foreignObject x=\"{}\" y=\"{}\" width=\"1\" height=\"1\"", shifted("x", "dx"), shifted("y", "dy"));
    for (k, v) in text {
        if matches!(k.as_str(), "transform" | "class" | "opacity" | "id") {
            outer.push_str(&format!(" {k}=\"{v}\""));
        }
    }
    // What moves or fades the label stays on the outer element.
    let mut keep: Vec<String> = text
        .iter()
        .find(|a| a.0 == "style")
        .map(|a| a.1.split(';').map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default();
    keep.retain(|d| !["fill", "font", "text-anchor", "letter-spacing", "color"].iter().any(|p| d.starts_with(p)));
    keep.push("overflow:visible".into());
    format!(
        "{outer} style=\"{}\"><div xmlns=\"http://www.w3.org/1999/xhtml\" class=\"lys-label\" style=\"{place};{}\">{}</div></foreignObject>",
        quoted(&keep.join(";")),
        quoted(&css.join(";")),
        inline(content)
    )
}

/// `html` with its SVG labels turned into editable elements, or `None` if it has none that can be.
pub fn convert(html: &str) -> Option<String> {
    let mut out = String::with_capacity(html.len());
    let mut open: Vec<(String, Attrs)> = Vec::new();
    let (mut at, mut copied, mut found) = (0, 0, false);
    while let Some(p) = html[at..].find('<') {
        let start = at + p;
        let Some(tag) = read_tag(&html[start..]) else {
            at = start + 1;
            continue;
        };
        at = start + tag.len;
        if tag.closing {
            if let Some(i) = open.iter().rposition(|o| o.0 == tag.name) {
                open.truncate(i);
            }
            continue;
        }
        let in_svg = open.iter().any(|o| o.0 == "svg");
        // Shapes used as patterns or masks are not on screen as words.
        let hidden = open.iter().any(|o| matches!(o.0.as_str(), "defs" | "mask" | "clipPath" | "marker" | "pattern"));
        if tag.name == "text" && in_svg && !hidden && !tag.empty {
            let Some(end) = html[at..].find("</text>").map(|e| at + e) else { continue };
            let content = &html[at..end];
            if content.contains("<textPath") {
                continue;
            }
            out.push_str(&html[copied..start]);
            out.push_str(&label(&tag.attrs, &open, content));
            at = end + "</text>".len();
            copied = at;
            found = true;
        } else if !tag.empty {
            open.push((tag.name, tag.attrs));
        }
    }
    out.push_str(&html[copied..]);
    found.then_some(out)
}

fn convert_command(s: &mut Session, p: &Value) -> Result<Value> {
    let (slide, block) = resolve(s.doc()?, p, "block.convert_labels")?;
    let html = block_of(s, slide, block)?
        .html
        .as_deref()
        .and_then(convert)
        .ok_or_else(|| bad("block.convert_labels", "this block has no diagram labels to convert"))?;
    edit_block(s, "Make labels editable", slide, block, true, |b, _| {
        b.html = Some(html);
        Ok(())
    })?;
    Ok(json!({ "converted": true }))
}
