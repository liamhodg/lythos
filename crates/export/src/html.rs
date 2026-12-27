//! The standalone HTML file: the whole deck in one document that opens by double-click with no
//! server and no network.

use lythos_archive::Archive;
use lythos_web::mime;

use crate::base64;

const SHIM: &str = include_str!("standalone.js");
const TABLE_ID: &str = "lys-files";

/// `</script` cannot appear inside a script element.
fn script_safe(s: &str) -> String {
    let mut safe = String::with_capacity(s.len());
    let mut start = 0;
    for (at, _) in s.match_indices("</") {
        if s.get(at..at + 8).is_some_and(|tag| tag.eq_ignore_ascii_case("</script")) {
            safe.push_str(&s[start..at + 1]);
            safe.push('\\');
            start = at + 1;
        }
    }
    safe.push_str(&s[start..]);
    safe
}

/// The page with every member inside it. The deck needs its runtime for that, so a deck still on
/// its own loader gets `lythos.js` first, in the copy that is written, not in the archive.
pub fn standalone(archive: &Archive) -> Result<Vec<u8>, String> {
    // Borrow the archive's media. Only the playable page needs to be rewritten.
    let page = &archive.get("index.html").ok_or("the deck has no index.html")?.bytes;
    let page = std::str::from_utf8(page).map_err(|_| "index.html is not text")?;
    let mut members: Vec<_> = archive.iter().filter(|(p, _)| !p.starts_with(".lythos/")).map(|(p, e)| (p, e.bytes.as_ref())).collect();
    let mut out = match lythos_model::patch_loader(page) {
        lythos_model::LoaderPatch::Applied(patched) => {
            if !archive.contains("lythos.js") {
                members.push(("lythos.js", lythos_web::RUNTIME_JS.as_bytes()));
            }
            patched
        }
        _ => page.to_owned(),
    };
    for &(path, body) in members.iter().filter(|(p, _)| p.ends_with(".js") && !p.contains('/')) {
        let tag = format!("<script src=\"{path}\"></script>");
        if out.contains(&tag) {
            // The page that plays always runs the current runtime (it is what leaves hidden slides
            // out); the table below keeps the deck's own members as they were.
            let body = if path == "lythos.js" { lythos_web::RUNTIME_JS.into() } else { String::from_utf8_lossy(body) };
            out = out.replace(&tag, &format!("<script>{}</script>", script_safe(&body)));
        }
    }
    for &(path, css) in members.iter().filter(|(p, _)| p.ends_with(".css")) {
        let css = inline_urls(&String::from_utf8_lossy(css), archive);
        for tag in [format!("<link rel=\"stylesheet\" href=\"{path}\">"), format!("<link href=\"{path}\" rel=\"stylesheet\">")] {
            out = out.replace(&tag, &format!("<style>{css}</style>"));
        }
    }
    // Base64 contains no HTML delimiters. Escape only the JSON member names.
    use ::base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut head = format!("<script id=\"{TABLE_ID}\" type=\"application/json\">{{");
    for (i, (path, bytes)) in members.into_iter().enumerate() {
        if i > 0 {
            head.push(',');
        }
        let name = serde_json::to_string(path).map_err(|e| e.to_string())?.replace('<', "\\u003c");
        head.push_str(&format!("{name}:{{\"t\":\"{}\",\"b\":\"", mime(path)));
        STANDARD.encode_string(bytes, &mut head);
        head.push('"');
        if path == "app.js"
            && let Ok(js) = std::str::from_utf8(bytes)
            && let Some(hooks) = lythos_model::engine_hooks(js)
        {
            head.push_str(r#","hooks":"#);
            head.push_str(&serde_json::to_string(&hooks).map_err(|e| e.to_string())?.replace('<', "\\u003c"));
        }
        head.push('}');
    }
    head.push_str("}</script><script>");
    head.push_str(SHIM);
    head.push_str("</script>");
    let lower = out.to_ascii_lowercase();
    let at = lower.find("<head>").map(|i| i + 6).or_else(|| lower.find("<body")).unwrap_or(0);
    out.insert_str(at, &head);
    Ok(out.into_bytes())
}

/// `url(x)` in a stylesheet, for a member of the deck, as a data URI.
fn inline_urls(css: &str, archive: &Archive) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(a) = rest.find("url(") {
        let tail = &rest[a + 4..];
        let Some(b) = tail.find(')') else { break };
        let path = tail[..b].trim().trim_matches(['"', '\'']).trim_start_matches("./");
        out.push_str(&rest[..a]);
        match archive.get(path) {
            Some(e) if !path.starts_with("data:") && !path.starts_with(".lythos/") => {
                out.push_str(&format!("url(data:{};base64,{})", mime(path), base64::encode(&e.bytes)));
            }
            _ => out.push_str(&rest[a..a + 5 + b]),
        }
        rest = &tail[b + 1..];
    }
    out.push_str(rest);
    out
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
        assert!(html.contains("url(data:font/woff2;base64,AQID)"), "fonts become data URIs");
        let without_ns = html.replace("http://www.w3.org/1999/xlink", "");
        assert!(!without_ns.contains("http://") && !without_ns.contains("https://"), "no network address anywhere");
        assert!(html.contains("lys-files"));
        assert_eq!(script_safe("π</Script></sCrIpT>"), "π<\\/Script><\\/sCrIpT>");
        assert_eq!(html.matches("</script>").count(), html.matches("<script").count(), "app.js's own </script> is escaped");
    }

    #[test]
    fn incomplete_css_urls_are_preserved_and_member_names_cannot_close_the_table() {
        let mut a = deck();
        let name = "media/</sCrIpT>.png";
        a.set(name, vec![1, 2], 0).unwrap();
        let css = "p { background: url(missing.png); mask: url(";
        assert_eq!(inline_urls(css, &a), css);
        let html = standalone(&a).unwrap();
        assert!(!String::from_utf8_lossy(&html).contains(name));
        assert!(extract(&html).unwrap().iter().any(|(path, _)| path == name));
    }

    #[test]
    fn a_module_deck_gets_the_module_loader() {
        let mut a = deck();
        a.set("main.js", b"import './scenes/a.js';".to_vec(), 0).unwrap();
        a.set("scenes/a.js", b"import { x } from '../lib/x.js'; export const y = x;".to_vec(), 0).unwrap();
        a.set("lib/x.js", b"export const x = 1;".to_vec(), 0).unwrap();
        let html = String::from_utf8(standalone(&a).unwrap()).unwrap();
        assert!(html.contains("window.__lysImport"), "the shim loads modules from the table");
        assert!(extract(html.as_bytes()).unwrap().iter().any(|(p, _)| p == "scenes/a.js"), "nested modules stay in the table");
    }

    #[test]
    fn the_page_plays_the_current_runtime_even_when_the_deck_holds_an_older_one() {
        let html = String::from_utf8(standalone(&deck()).unwrap()).unwrap();
        assert!(html.contains("function dropHidden"), "the runtime that leaves hidden slides out is the one that plays");
        assert!(!html.contains("<script>window.L=1;</script>"), "the deck's older copy is not what plays");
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
