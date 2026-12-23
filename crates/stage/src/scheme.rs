//! The `lys` scheme: every request a deck page makes is answered from the archive held in
//! memory.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cef::*;
use lythos_archive::Archive;

pub const SCHEME: &str = "lys";

/// The archives being served, by document id; the host part of a page's URL is `d<id>`.
fn decks() -> &'static Mutex<HashMap<u64, Archive>> {
    static D: OnceLock<Mutex<HashMap<u64, Archive>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

pub fn publish(doc: u64, archive: Archive) {
    if let Ok(mut d) = decks().lock() {
        d.insert(doc, archive);
    }
}

pub fn retire(doc: u64) {
    if let Ok(mut d) = decks().lock() {
        d.remove(&doc);
    }
}

/// The address of a deck's page. `p` names the page so its bridge messages find their way back;
/// `role` is `live`, `thumb` or `export`.
pub fn url_for(doc: u64, page: u64, role: &str) -> String {
    let hash = std::env::var("LYTHOS_PLAIN").ok().filter(|s| !s.is_empty() && s != "1").map(|n| format!("#shot-{n}")).unwrap_or_default();
    format!("{SCHEME}://d{doc}/index.html?p={page}&role={role}{hash}")
}

/// The shim every stage page runs; it is served, never stored in a deck.
// The app holds an "On key" slide itself, so a deck saved with an older runtime is held too.
pub const SHIM_JS: &str = concat!(include_str!("../shim/shim.js"), include_str!("../../web/runtime/hold.js"));
const SHIM_TAG: &str = "<script src=\"/__lys/shim.js\"></script>";

/// Messages the pages posted since the last [`drain_inbox`].
fn inbox() -> &'static Mutex<Vec<serde_json::Value>> {
    static I: OnceLock<Mutex<Vec<serde_json::Value>>> = OnceLock::new();
    I.get_or_init(Default::default)
}

pub fn drain_inbox() -> Vec<serde_json::Value> {
    inbox().lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default()
}

/// Largest bridge message accepted (1 MiB).
const MAX_MESSAGE: usize = 1 << 20;

/// File a bridge message. Anything that is not a JSON object with a string `op`, or is too big, is
/// dropped and counted.
pub fn accept_message(bytes: &[u8]) -> bool {
    static DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ok = bytes.len() <= MAX_MESSAGE
        && serde_json::from_slice::<serde_json::Value>(bytes)
            .ok()
            .filter(|v| v.get("op").is_some_and(serde_json::Value::is_string))
            .is_some_and(|v| inbox().lock().map(|mut i| i.push(v)).is_ok());
    if !ok {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
    ok
}

/// What the page receives for member `path`: `index.html` gains the shim, and an engine that
/// exposes its shots gains the two hooks (in the served copy only; the deck is not changed).
pub fn transform(path: &str, bytes: &[u8]) -> Vec<u8> {
    // `LYTHOS_PLAIN=<shot>` serves a deck exactly as a static web server would: no shim and no
    // hooks. It is how a build checks that a saved deck plays without Lythos.
    if std::env::var_os("LYTHOS_PLAIN").is_some() {
        return bytes.to_vec();
    }
    match path {
        "index.html" => inject_shim(bytes),
        "app.js" | "src/main.js" => match std::str::from_utf8(bytes).map(lythos_model::patch_engine) {
            Ok(lythos_model::Patched::Applied(js)) => js.into_bytes(),
            _ => bytes.to_vec(),
        },
        _ => bytes.to_vec(),
    }
}

fn inject_shim(bytes: &[u8]) -> Vec<u8> {
    let Ok(html) = std::str::from_utf8(bytes) else { return bytes.to_vec() };
    let lower = html.to_ascii_lowercase();
    let at = lower.find("<head").and_then(|i| lower[i..].find('>').map(|j| i + j + 1)).unwrap_or(0);
    format!("{}{SHIM_TAG}{}", &html[..at], &html[at..]).into_bytes()
}

pub use lythos_web::mime;

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Split `lys://d<doc>/<path>?q#h` into the document id and the member path.
pub fn parse_url(url: &str) -> Option<(u64, String)> {
    let rest = url.split_once("://")?.1;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let doc = host.strip_prefix('d')?.parse().ok()?;
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = if path.is_empty() { "index.html" } else { path };
    Some((doc, percent_decode(path)))
}

#[derive(Clone)]
pub struct Factory;

wrap_scheme_handler_factory! {
    pub struct FactoryBuilder {
        f: Factory,
    }

    impl SchemeHandlerFactory {
        fn create(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _scheme_name: Option<&CefString>,
            request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            let request = request?;
            let url = CefString::from(&request.url()).to_string();
            let (status, mime_type, body) = match parse_url(&url) {
                // A fetch body is attached to the request only once the handler opens it, so the
                // message is read in `open`, not here.
                Some((_, path)) if path == "__lys/msg" => (200, "application/json", Arc::new(b"{}".to_vec())),
                Some((_, path)) if path == "__lys/katex.min.js" && std::env::var_os("LYTHOS_PLAIN").is_none() => (200, "text/javascript", Arc::new(lythos_web::katex::KATEX_JS.as_bytes().to_vec())),
                Some((_, path)) if path == "__lys/shim.js" && std::env::var_os("LYTHOS_PLAIN").is_none() => (200, "text/javascript", Arc::new(SHIM_JS.as_bytes().to_vec())),
                Some((doc, path)) => {
                    let found = decks().lock().ok().and_then(|d| d.get(&doc).and_then(|a| a.get(&path).map(|e| e.bytes.clone())));
                    match found {
                        Some(bytes) => (200, mime(&path), Arc::new(transform(&path, &bytes))),
                        None => (404, "text/plain", Arc::new(b"not in archive".to_vec())),
                    }
                }
                None => (404, "text/plain", Arc::new(b"bad deck address".to_vec())),
            };
            let is_msg = status == 200 && mime_type == "application/json" && url.contains("/__lys/msg");
            Some(ServeBuilder::new(Serve { status, mime: mime_type, body, offset: Arc::new(AtomicUsize::new(0)), is_msg }))
        }
    }
}

impl FactoryBuilder {
    pub fn build() -> SchemeHandlerFactory {
        Self::new(Factory)
    }
}

/// The body of a POST request, joined across its elements.
fn post_body(request: &mut Request) -> Vec<u8> {
    let Some(data) = request.post_data() else { return Vec::new() };
    // The binding fills a vector the caller has sized to the element count.
    let mut elements: Vec<Option<PostDataElement>> = (0..data.element_count()).map(|_| None).collect();
    data.elements(Some(&mut elements));
    let mut out = Vec::new();
    for el in elements.into_iter().flatten() {
        let n = el.bytes_count();
        if n == 0 || out.len() + n > MAX_MESSAGE + 1 {
            continue;
        }
        let mut buf = vec![0u8; n];
        let got = el.bytes(n, buf.as_mut_ptr());
        buf.truncate(got);
        out.extend_from_slice(&buf);
    }
    out
}

#[derive(Clone)]
pub struct Serve {
    status: i32,
    mime: &'static str,
    body: Arc<Vec<u8>>,
    offset: Arc<AtomicUsize>,
    /// A bridge message: its body is read when the handler opens.
    is_msg: bool,
}

wrap_resource_handler! {
    pub struct ServeBuilder {
        s: Serve,
    }

    impl ResourceHandler {
        fn open(
            &self,
            request: Option<&mut Request>,
            handle_request: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut Callback>,
        ) -> ::std::os::raw::c_int {
            if self.s.is_msg
                && let Some(request) = request
            {
                accept_message(&post_body(request));
            }
            if let Some(h) = handle_request {
                *h = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            if let Some(r) = response {
                r.set_status(self.s.status);
                r.set_mime_type(Some(&self.s.mime.into()));
                r.set_header_by_name(Some(&"Cache-Control".into()), Some(&"no-store".into()), 1);
                r.set_header_by_name(Some(&"Access-Control-Allow-Origin".into()), Some(&"*".into()), 1);
            }
            if let Some(len) = response_length {
                *len = i64::try_from(self.s.body.len()).unwrap_or(i64::MAX);
            }
        }

        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: ::std::os::raw::c_int,
            bytes_read: Option<&mut ::std::os::raw::c_int>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> ::std::os::raw::c_int {
            let off = self.s.offset.load(Ordering::SeqCst);
            let n = copy_out(&self.s.body, off, data_out, bytes_to_read);
            self.s.offset.store(off + n, Ordering::SeqCst);
            if let Some(br) = bytes_read {
                *br = i32::try_from(n).unwrap_or(0);
            }
            i32::from(n > 0)
        }
    }
}

/// Copy up to `max` bytes of `body` from `off` into the buffer CEF gave us; returns the count.
#[allow(unsafe_code)]
fn copy_out(body: &[u8], off: usize, out: *mut u8, max: i32) -> usize {
    let remaining = body.len().saturating_sub(off);
    let n = remaining.min(usize::try_from(max).unwrap_or(0));
    if n > 0 && !out.is_null() {
        // SAFETY: CEF guarantees `out` points at `max` writable bytes and `n <= max`; the source
        // range `off..off + n` lies inside `body` because `n <= remaining`.
        unsafe { std::ptr::copy_nonoverlapping(body[off..].as_ptr(), out, n) };
        return n;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split_into_doc_and_member() {
        assert_eq!(parse_url("lys://d7/index.html"), Some((7, "index.html".into())));
        assert_eq!(parse_url("lys://d7/"), Some((7, "index.html".into())));
        assert_eq!(parse_url("lys://d12/src/main.js?x=1#top"), Some((12, "src/main.js".into())));
        assert_eq!(parse_url("lys://d3/media/a%20b.png"), Some((3, "media/a b.png".into())));
        assert_eq!(parse_url("https://example.com/"), None);
        assert_eq!(parse_url("lys://nothost/x"), None);
    }

    #[test]
    fn the_shim_goes_right_after_the_opening_head_tag() {
        let out = String::from_utf8(transform("index.html", b"<!doctype html><HEAD lang=x><title>t</title></head><body></body>")).unwrap();
        assert!(out.contains("<HEAD lang=x><script src=\"/__lys/shim.js\"></script><title>"), "{out}");
        let bare = String::from_utf8(transform("index.html", b"<p>hi</p>")).unwrap();
        assert!(bare.starts_with("<script src=\"/__lys/shim.js\">"));
    }

    #[test]
    fn other_members_pass_through_and_engines_gain_hooks_only_when_both_anchors_exist() {
        assert_eq!(transform("exp.json", b"{}"), b"{}");
        assert_eq!(transform("app.js", b"var x = 1;\n"), b"var x = 1;\n");
        let engine = b"  var NSH = shots.length;\n  var m0 = /shot-(\\d+)/;\n";
        let out = String::from_utf8(transform("app.js", engine)).unwrap();
        assert!(out.contains("lythos-hook"));
        assert_eq!(transform("app.js", out.as_bytes()), out.as_bytes(), "already patched: unchanged");
    }

    #[test]
    fn bridge_messages_need_an_op_and_a_sane_size() {
        let _ = drain_inbox();
        assert!(accept_message(br#"{"op":"ready","page":1}"#));
        assert!(!accept_message(br#"{"nope":1}"#));
        assert!(!accept_message(br#"{"op":5}"#));
        assert!(!accept_message(b"not json"));
        assert!(!accept_message(&vec![b' '; MAX_MESSAGE + 1]));
        let got = drain_inbox();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["op"], "ready");
    }

    #[test]
    fn mime_types_follow_the_spec_list() {
        assert_eq!(mime("a.html"), "text/html");
        assert_eq!(mime("app.js"), "text/javascript");
        assert_eq!(mime("exp.json"), "application/json");
        assert_eq!(mime("x.woff2"), "font/woff2");
        assert_eq!(mime("unknown.bin"), "application/octet-stream");
        assert_eq!(mime("noext"), "application/octet-stream");
    }

    #[test]
    fn copy_out_respects_offset_and_size() {
        let body = b"abcdefgh";
        let mut buf = [0u8; 4];
        assert_eq!(copy_out(body, 0, buf.as_mut_ptr(), 4), 4);
        assert_eq!(&buf, b"abcd");
        assert_eq!(copy_out(body, 6, buf.as_mut_ptr(), 4), 2);
        assert_eq!(&buf[..2], b"gh");
        assert_eq!(copy_out(body, 8, buf.as_mut_ptr(), 4), 0);
    }
}
