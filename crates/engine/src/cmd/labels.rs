//! Use HTML inside SVG `foreignObject` so labels support inline editing.

use lythos_model::html::{Tag, esc_attr, markup};
use serde_json::{Value, json};

use super::block::{block_of, edit_block, resolve};
use super::{CommandSpec, bad, cmd, schema};
use crate::{Result, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd(
        "block.convert_labels",
        "Make Diagram Labels Editable",
        &["Home"],
        || schema::targeted(true, json!({}), &[], json!({})),
        convert_command,
    )]
}

/// An attribute, a declaration in style winning over it.
fn get<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attr("style")
        .unwrap_or_default()
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .find(|d| d.0.trim() == name)
        .map(|d| d.1.trim())
        .or_else(|| tag.attr(name))
}

fn text_css(attrs: &Tag) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(fill) = get(attrs, "fill").filter(|f| *f != "none" && !f.starts_with("url(")) {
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

fn inline(content: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (range, tag) in markup(content) {
        let Some(t) = tag.filter(|t| t.name == "tspan") else { continue };
        out.push_str(&content[last..range.start]);
        last = range.end;
        if t.closing {
            out.push_str("</span>");
        } else {
            let mut css = text_css(&t);
            if let Some(dx) = get(&t, "dx") {
                css.push(format!("margin-left:{}px", dx.trim_end_matches("px")));
            }
            if let Some(dy) = get(&t, "dy") {
                css.push(format!("position:relative;top:{}px", dy.trim_end_matches("px")));
            }
            let style =
                if css.is_empty() { String::new() } else { format!(" style=\"{}\"", esc_attr(&css.join(";"))) };
            out.push_str(&format!("<span{style}>{}", if content[range].ends_with("/>") { "</span>" } else { "" }));
        }
    }
    out.push_str(&content[last..]);
    out
}

fn label(text: &Tag, above: &[Tag], content: &str) -> String {
    let inherited = |name: &str| get(text, name).or_else(|| above.iter().rev().find_map(|tag| get(tag, name)));
    let mut css = text_css(text);
    if !css.iter().any(|d| d.starts_with("color:")) {
        let fill = inherited("fill").filter(|f| *f != "none" && !f.starts_with("url(")).unwrap_or("#000");
        css.push(format!("color:{fill}"));
    }
    let across = match inherited("text-anchor") {
        Some("middle") => "-50%",
        Some("end") => "-100%",
        _ => "0",
    };
    // With a line height of 1 the baseline sits about four fifths of the way down.
    let place = format!(
        "position:absolute;white-space:nowrap;line-height:1;text-align:left;transform:translate({across},-0.82em)"
    );
    let number = |name: &str| get(text, name).unwrap_or("0");
    let shifted = |at: &str, by: &str| match (number(at).parse::<f64>(), number(by).parse::<f64>()) {
        (Ok(a), Ok(b)) => super::block::trim_num(a + b),
        _ => number(at).to_owned(),
    };
    let mut outer = format!(
        "<foreignObject x=\"{}\" y=\"{}\" width=\"1\" height=\"1\"",
        esc_attr(&shifted("x", "dx")),
        esc_attr(&shifted("y", "dy"))
    );
    for (k, v) in &text.attrs {
        if matches!(k.as_str(), "transform" | "class" | "opacity" | "id") {
            outer.push_str(&format!(" {k}=\"{}\"", esc_attr(v)));
        }
    }
    // What moves or fades the label stays on the outer element.
    let mut keep: Vec<_> =
        text.attr("style").unwrap_or_default().split(';').map(str::trim).filter(|d| !d.is_empty()).collect();
    keep.retain(|d| !["fill", "font", "text-anchor", "letter-spacing", "color"].iter().any(|p| d.starts_with(p)));
    keep.push("overflow:visible");
    format!(
        "{outer} style=\"{}\"><div xmlns=\"http://www.w3.org/1999/xhtml\" class=\"lys-label\" style=\"{place};{}\">{}</div></foreignObject>",
        esc_attr(&keep.join(";")),
        esc_attr(&css.join(";")),
        inline(content)
    )
}

pub fn convert(html: &str) -> Option<String> {
    let mut out = String::with_capacity(html.len());
    let mut open: Vec<Tag> = Vec::new();
    let mut copied = 0;
    for (range, tag) in markup(html) {
        let Some(tag) = tag else { continue };
        let (start, at) = (range.start, range.end);
        if start < copied {
            continue;
        }
        let empty = html[start..at].ends_with("/>");
        if tag.closing {
            if let Some(i) = open.iter().rposition(|o| o.name == tag.name) {
                open.truncate(i);
            }
            continue;
        }
        let in_svg = open.iter().any(|o| o.name == "svg");
        // Shapes used as patterns or masks are not on screen as words.
        let hidden =
            open.iter().any(|o| matches!(o.name.as_str(), "defs" | "mask" | "clippath" | "marker" | "pattern"));
        if tag.name == "text" && in_svg && !hidden && !empty {
            let Some(end) = html[at..].find("</text>").map(|e| at + e) else {
                continue;
            };
            let content = &html[at..end];
            if content.contains("<textPath") {
                continue;
            }
            out.push_str(&html[copied..start]);
            out.push_str(&label(&tag, &open, content));
            copied = end + "</text>".len();
        } else if !empty {
            open.push(tag);
        }
    }
    out.push_str(&html[copied..]);
    (copied != 0).then_some(out)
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
