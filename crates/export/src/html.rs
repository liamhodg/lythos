use ::base64::{Engine as _, engine::general_purpose::STANDARD};
use lythos_archive::Archive;
use lythos_model::html::{esc_attr, page_tags};
use lythos_web::mime;

use crate::base64;

const SHIM: &str = include_str!("standalone.js");
const TABLE_ID: &str = "lys-files";

pub fn standalone(archive: &Archive) -> Result<Vec<u8>, String> {
    let page = &archive.get("index.html").ok_or("the deck has no index.html")?.bytes;
    let page = std::str::from_utf8(page).map_err(|_| "index.html is not text")?;
    let mut members: Vec<_> =
        archive.iter().filter(|(p, _)| !p.starts_with(".lythos/")).map(|(p, e)| (p, e.bytes.as_ref())).collect();
    let patch = lythos_model::patch_loader(page);
    let page = match &patch {
        lythos_model::LoaderPatch::Applied(patched) => {
            if !archive.contains("lythos.js") {
                members.push(("lythos.js", lythos_web::RUNTIME_JS.as_bytes()));
            }
            patched.as_str()
        }
        _ => page,
    };
    // Keep the doctype and opening head, and install the resolver before any resources.
    let at = page_tags(page)
        .find(|(_, t)| t.name != "html")
        .map_or(0, |(range, t)| if t.name == "head" { range.end } else { range.start });
    let mut out = page[..at].to_owned();
    // Base64 contains no HTML delimiters. Escape only the JSON member names.
    out.push_str(&format!("<script id=\"{TABLE_ID}\" type=\"application/json\">{{"));
    for (i, (path, bytes)) in members.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let name = serde_json::to_string(path).map_err(|e| e.to_string())?.replace('<', "\\u003c");
        out.push_str(&format!("{name}:{{\"t\":\"{}\",\"b\":\"", mime(path)));
        STANDARD.encode_string(bytes, &mut out);
        out.push('"');
        if path == "app.js"
            && let Ok(js) = std::str::from_utf8(bytes)
            && let Some(hooks) = lythos_model::engine_hooks(js)
        {
            out.push_str(r#","hooks":"#);
            out.push_str(&serde_json::to_string(&hooks).map_err(|e| e.to_string())?.replace('<', "\\u003c"));
        }
        out.push('}');
    }
    out.push_str("}</script><script>");
    out.push_str(SHIM);
    out.push_str("</script>");
    playback(&page[at..], archive, &mut out);
    Ok(out.into_bytes())
}

/// Rewrite local resources before the preload scanner can request sibling files.
fn playback(page: &str, archive: &Archive, out: &mut String) {
    let mut last = 0;
    for (range, tag) in page_tags(page) {
        let script = match tag.name.as_str() {
            "link"
                if tag
                    .attr("rel")
                    .is_some_and(|v| v.split_ascii_whitespace().any(|s| s.eq_ignore_ascii_case("stylesheet"))) =>
            {
                None
            }
            "script" if !tag.attr("type").is_some_and(|v| v.eq_ignore_ascii_case("module")) => {
                let Some(path) = tag.script_path() else { continue };
                if !path.ends_with(".js") || path.starts_with(".lythos/") {
                    continue;
                }
                if path == "lythos.js" {
                    Some(lythos_web::RUNTIME_JS.as_bytes())
                } else {
                    let Some(entry) = archive.get(path) else { continue };
                    Some(entry.bytes.as_ref())
                }
            }
            _ => continue,
        };
        out.push_str(&page[last..range.start]);
        out.push('<');
        out.push_str(&tag.name);
        for (name, value) in tag.attrs {
            if name == "src"
                && let Some(bytes) = script
            {
                // Keep defer/async semantics and avoid escaping script source as HTML.
                out.push_str(" src=\"data:text/javascript;charset=utf-8;base64,");
                STANDARD.encode_string(bytes, out);
                out.push('"');
            } else {
                let name = if name == "href" && script.is_none() { "data-lys-stylesheet" } else { &name };
                out.push_str(&format!(" {name}=\"{}\"", esc_attr(&value)));
            }
        }
        out.push('>');
        last = range.start + tag.len;
    }
    out.push_str(&page[last..]);
}

/// The members of a standalone file written by [`standalone`], so Lythos can reopen it.
pub fn extract(html: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let text = String::from_utf8_lossy(html);
    let open = text.find(&format!("<script id=\"{TABLE_ID}\" type=\"application/json\">"))?;
    let start = text[open..].find('>')? + open + 1;
    let end = text[start..].find("</script>")? + start;
    let json: serde_json::Value = serde_json::from_str(&text[start..end]).ok()?;
    let mut out = Vec::new();
    for (path, v) in json.as_object()? {
        out.push((path.clone(), base64::decode(v.get("b")?.as_str()?)?));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> Archive {
        let mut a = Archive::default();
        a.set(
            "index.html",
            b"<html><head><title>x</title><link rel=\"stylesheet\" href=\"fonts.css\"></head><body><script src=\"lythos.js\"></script></body></html>"
                .to_vec(),
            0,
        )
        .unwrap();
        a.set("lythos.js", b"window.L=1;".to_vec(), 0).unwrap();
        a.set("fonts.css", b"@font-face{src:url(f.woff2)}".to_vec(), 0).unwrap();
        a.set("f.woff2", vec![1, 2, 3], 0).unwrap();
        a.set("text.json", b"{\"slides\":[]}".to_vec(), 0).unwrap();
        a.set("app.js", b"console.log('</script>');".to_vec(), 0).unwrap();
        a
    }

    #[test]
    fn everything_is_inside_and_nothing_names_the_network() {
        let html = String::from_utf8(standalone(&deck()).unwrap()).unwrap();
        assert!(!html.contains("<script src=\"lythos.js\">"), "static scripts are written in place");
        assert!(html.contains(r#"data-lys-stylesheet="fonts.css""#));
        assert!(html.contains(r#""f.woff2":{"t":"font/woff2","b":"AQID"}"#));
        let without_ns = html.replace("http://www.w3.org/1999/xlink", "");
        assert!(
            !without_ns.contains("http://") && !without_ns.contains("https://"),
            "no network address anywhere"
        );
        assert!(html.contains("lys-files"));
        assert_eq!(
            html.matches("</script>").count(),
            html.matches("<script").count(),
            "app.js's own </script> is escaped"
        );
    }

    #[test]
    fn incomplete_css_urls_are_preserved_and_member_names_cannot_close_the_table() {
        let mut a = deck();
        let name = "media/</sCrIpT>.png";
        a.set(name, vec![1, 2], 0).unwrap();
        let css = "p { background: url(missing.png); mask: url(";
        a.set("fonts.css", css.as_bytes().to_vec(), 0).unwrap();
        let html = standalone(&a).unwrap();
        assert!(!String::from_utf8_lossy(&html).contains(name));
        let files = extract(&html).unwrap();
        assert!(files.iter().any(|(path, _)| path == name));
        assert!(files.iter().any(|(path, body)| path == "fonts.css" && body == css.as_bytes()));
    }

    #[test]
    fn a_module_deck_gets_the_module_loader() {
        let mut a = deck();
        a.set("main.js", b"import './scenes/a.js';".to_vec(), 0).unwrap();
        a.set("scenes/a.js", b"import { x } from '../lib/x.js'; export const y = x;".to_vec(), 0).unwrap();
        a.set("lib/x.js", b"export const x = 1;".to_vec(), 0).unwrap();
        let html = String::from_utf8(standalone(&a).unwrap()).unwrap();
        assert!(html.contains("window.__lysImport"), "the shim loads modules from the table");
        assert!(
            extract(html.as_bytes()).unwrap().iter().any(|(p, _)| p == "scenes/a.js"),
            "nested modules stay in the table"
        );
    }

    #[test]
    fn the_page_plays_the_current_runtime_even_when_the_deck_holds_an_older_one() {
        let mut a = deck();
        let page = "<!-- <script src='lythos.js'></script> --><script defer src='./lythos.js?v=1'></script>";
        a.set("index.html", page, 0).unwrap();
        let html = String::from_utf8(standalone(&a).unwrap()).unwrap();
        assert!(html.contains("<!-- <script src='lythos.js'></script> -->"));
        let (_, script) = lythos_model::html::page_tags(&html).find(|(_, t)| t.attr("defer").is_some()).unwrap();
        let src = script.attr("src").unwrap().split_once("base64,").unwrap().1;
        assert_eq!(base64::decode(src).unwrap(), lythos_web::RUNTIME_JS.as_bytes());
        assert!(extract(html.as_bytes()).unwrap().iter().any(|(p, b)| p == "lythos.js" && b == b"window.L=1;"));
    }

    #[test]
    fn the_file_reopens_with_every_member_byte_identical() {
        let a = deck();
        let html = standalone(&a).unwrap();
        let got = extract(&html).unwrap();
        assert_eq!(got.len(), a.len());
        for (p, b) in got {
            assert_eq!(a.get(&p).map(|e| e.bytes.to_vec()), Some(b), "{p}");
        }
    }
}
