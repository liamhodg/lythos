//! Pictures from the web for the chat sidebar. The download is the system's `curl`, limited to
//! web addresses, pictures and a size a deck can hold; it lands beside the attachments, never in
//! the deck until it is added.

use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_BYTES: u64 = 20 << 20;
/// Larger than this and the picture is saved but not shown to the agent.
const MAX_SHOWN: usize = 3_500_000;

/// The host of an `http(s)` address, if it is one on the public web.
fn public_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.starts_with('[') {
        return None;
    }
    let host = authority.split(':').next()?.trim_end_matches('.').to_ascii_lowercase();
    // Names only: a bare number is an address on some network, often this one.
    let named = host.contains('.') && host.rsplit('.').next().is_some_and(|tld| tld.chars().any(|c| c.is_ascii_alphabetic()));
    (named && !host.ends_with(".local") && !host.ends_with(".localhost")).then_some(host)
}

pub fn fetch_image(args: &Value, dir: &Path) -> Value {
    match fetch(args, dir) {
        Ok(v) => v,
        Err(e) => crate::chat_mcp::text(&e, true),
    }
}

fn fetch(args: &Value, dir: &Path) -> Result<Value, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let url = args.get("url").and_then(Value::as_str).ok_or("`url` is required.")?;
    if public_host(url).is_none() {
        return Err("Only http and https addresses on the public web can be fetched.".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let part = dir.join(format!("download-{n}"));
    let out = Command::new("curl")
        .args(["-sS", "--fail", "-L", "--max-redirs", "5", "--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--max-time", "25", "--max-filesize", &MAX_BYTES.to_string(), "-A", "Lythos/0.1", "-o"])
        .arg(&part)
        .arg("--")
        .arg(url)
        .output()
        .map_err(|e| format!("Could not run curl: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("The download failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let bytes = std::fs::read(&part).map_err(|e| e.to_string())?;
    let ext = lythos_model::image_ext(&bytes).filter(|_| bytes.len() as u64 <= MAX_BYTES);
    let Some(ext) = ext else {
        let _ = std::fs::remove_file(&part);
        return Err("That address is not a PNG, JPEG, GIF or WebP picture. Find the address of the picture file itself.".into());
    };
    // Named after the picture it was, so the deck's copy reads well.
    let name: String = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    let stem: String = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s).trim_matches('.').chars().take(40).collect();
    let stem = if stem.is_empty() { "picture".to_owned() } else { stem };
    let path = dir.join(format!("{stem}-{n}.{ext}"));
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    let size = lythos_model::image_size(&bytes).map_or_else(String::new, |(w, h)| format!(", {w}×{h}"));
    let mut content =
        vec![json!({ "type": "text", "text": format!("Saved to {}{size}. Use add_picture with this path to put it on a slide.", path.display()) })];
    if bytes.len() <= MAX_SHOWN {
        let mime = match ext {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => "image/png",
        };
        content.push(json!({ "type": "image", "data": lythos_engine::cmd::base64_encode(&bytes), "mimeType": mime }));
    }
    Ok(json!({ "content": content, "isError": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_web_addresses_are_fetched() {
        assert_eq!(public_host("https://upload.wikimedia.org/a.png").as_deref(), Some("upload.wikimedia.org"));
        for no in [
            "file:///etc/passwd",
            "ftp://example.com/a.png",
            "http://localhost:8000/a.png",
            "http://127.0.0.1/a.png",
            "http://192.168.0.1/a.png",
            "http://[::1]/a.png",
            "http://printer.local/a.png",
            "http://user@10.0.0.1/a.png",
        ] {
            assert_eq!(public_host(no), None, "{no}");
        }
    }
}
