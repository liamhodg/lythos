//! Exact colours from a picture and text from PDFs and Office files. The MCP
//! server checks each path against the current conversation before dispatch.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::colour::hex;

const MAX_TEXT: usize = 24_000;

fn px(rgb: &[u8], w: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (y * w + x) * 3;
    [rgb[i], rgb[i + 1], rgb[i + 2]]
}

fn xy(v: &Value) -> Option<(f64, f64)> {
    let a = v.as_array()?;
    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
}

fn picture(bytes: &[u8], a: &Value) -> Result<Value, String> {
    let (rgb, w, h) =
        crate::picture::decode(bytes).ok_or("this picture format cannot be read (PNG and JPEG can)")?;
    let at = |x: f64, y: f64| {
        px(&rgb, w, (x.round().max(0.0) as usize).min(w - 1), (y.round().max(0.0) as usize).min(h - 1))
    };
    let mut out = json!({ "width": w, "height": h });
    if let Some(pts) = a.get("points").and_then(Value::as_array) {
        out["points"] = json!(
            pts.iter()
                .filter_map(xy)
                .map(|(x, y)| json!({ "x": x, "y": y, "colour": hex(at(x, y)) }))
                .collect::<Vec<_>>()
        );
    }
    if let Some(l) = a.get("line") {
        let (from, to) = (l.get("from").and_then(xy), l.get("to").and_then(xy));
        if let (Some((x0, y0)), Some((x1, y1))) = (from, to) {
            let n = l.get("n").and_then(Value::as_u64).unwrap_or(16).clamp(2, 200) as usize;
            out["line"] = json!(
                (0..n)
                    .map(|i| {
                        let f = i as f64 / (n - 1) as f64;
                        let (x, y) = (x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
                        json!({ "x": x.round(), "y": y.round(), "colour": hex(at(x, y)) })
                    })
                    .collect::<Vec<_>>()
            );
        }
    }
    if a.get("points").is_none() && a.get("line").is_none() || a.get("palette").is_some() {
        let n = a.get("palette").and_then(Value::as_u64).unwrap_or(10).clamp(1, 40) as usize;
        let bx = a
            .get("box")
            .and_then(Value::as_array)
            .map(|b| b.iter().filter_map(Value::as_f64).collect::<Vec<_>>())
            .filter(|b| b.len() == 4);
        let (x0, y0, x1, y1) = bx.map_or((0, 0, w, h), |b| {
            (
                (b[0].max(0.0) as usize).min(w),
                (b[1].max(0.0) as usize).min(h),
                (b[2].max(0.0) as usize).min(w),
                (b[3].max(0.0) as usize).min(h),
            )
        });
        // Counted in 16 levels per channel; each bucket reports the average of its pixels.
        let mut buckets: HashMap<u16, (u64, [u64; 3])> = HashMap::new();
        let step =
            (((x1.saturating_sub(x0)) * (y1.saturating_sub(y0)) / 400_000).max(1) as f64).sqrt().ceil() as usize;
        let mut total = 0u64;
        for y in (y0..y1).step_by(step) {
            for x in (x0..x1).step_by(step) {
                let p = px(&rgb, w, x, y);
                let k = (u16::from(p[0] >> 4) << 8) | (u16::from(p[1] >> 4) << 4) | u16::from(p[2] >> 4);
                let e = buckets.entry(k).or_default();
                e.0 += 1;
                for c in 0..3 {
                    e.1[c] += u64::from(p[c]);
                }
                total += 1;
            }
        }
        let mut list: Vec<_> = buckets.into_values().collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.0));
        out["palette"] = json!(list.iter().take(n).map(|(c, s)| json!({ "colour": hex([(s[0] / c) as u8, (s[1] / c) as u8, (s[2] / c) as u8]), "share": (*c as f64 / total.max(1) as f64 * 1000.0).round() / 10.0 })).collect::<Vec<_>>());
    }
    Ok(out)
}

fn strip_tags(xml: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    for c in xml.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                if tag.starts_with("/w:p")
                    || tag.starts_with("/a:p")
                    || tag.starts_with("/row")
                    || tag.starts_with("w:br")
                {
                    out.push('\n');
                } else if tag.starts_with("/c") || tag.starts_with("/w:tc") {
                    out.push('\t');
                }
            }
            _ if in_tag => tag.push(c),
            _ => out.push(c),
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn office(bytes: &[u8]) -> Result<String, String> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = z
        .file_names()
        .flatten()
        .filter(|n| {
            n.ends_with(".xml")
                && (n.starts_with("word/document")
                    || n.starts_with("ppt/slides/slide")
                    || n.starts_with("xl/sharedStrings")
                    || n.starts_with("xl/worksheets/sheet"))
        })
        .map(std::borrow::Cow::into_owned)
        .collect();
    names.sort_by_key(|n| (n.len(), n.clone()));
    let mut out = String::new();
    for n in names {
        let mut s = String::new();
        if let Ok(mut f) = z.by_name(&n) {
            let _ = f.read_to_string(&mut s);
        }
        out.push_str(&format!("--- {n}\n{}\n", strip_tags(&s)));
        if out.len() > MAX_TEXT {
            break;
        }
    }
    Ok(out)
}

fn pdf(path: &Path, pages: Option<(u64, u64)>) -> Result<String, String> {
    let name = if cfg!(windows) { "pdftotext.exe" } else { "pdftotext" };
    let on_path =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let bin = ["/opt/homebrew/bin", "/usr/local/bin"]
        .into_iter()
        .map(PathBuf::from)
        .chain(on_path)
        .map(|d| d.join(name))
        .find(|b| b.is_file())
        .ok_or("no PDF text tool is installed (pdftotext)")?;
    let mut c = std::process::Command::new(bin);
    c.arg("-layout");
    if let Some((a, b)) = pages {
        c.args(["-f", &a.to_string(), "-l", &b.to_string()]);
    }
    let o = c.arg(path).arg("-").output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

pub fn run(a: &Value) -> Value {
    let Some(path) = a.get("path").and_then(Value::as_str) else {
        return crate::chat_mcp::text("`path` is required.", true);
    };
    let p = Path::new(path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let result = if ext == "pdf" {
        pdf(p, a.get("pages").and_then(xy).map(|(x, y)| (x as u64, y as u64)))
    } else {
        let Ok(bytes) = std::fs::read(p) else {
            return crate::chat_mcp::text("The file could not be read.", true);
        };
        match ext.as_str() {
            "png" | "jpg" | "jpeg" => picture(&bytes, a).map(|v| v.to_string()),
            "docx" | "pptx" | "xlsx" => office(&bytes),
            _ => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        }
    };
    match result {
        Ok(mut t) => {
            if t.len() > MAX_TEXT {
                let mut cut = MAX_TEXT;
                while !t.is_char_boundary(cut) {
                    cut -= 1;
                }
                t.truncate(cut);
                t.push_str("\n[cut: ask for fewer pages]");
            }
            crate::chat_mcp::text(&t, false)
        }
        Err(e) => crate::chat_mcp::text(&e, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_give_exact_colours() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("c.png");
        let mut png_bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png_bytes, 4, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[
                255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255,
            ])
            .unwrap();
        }
        std::fs::write(&f, png_bytes).unwrap();
        let r = run(&json!({ "path": f.to_string_lossy(), "points": [[0, 0], [3, 1]] }));
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("#FF0000") && t.contains("#0000FF"), "{t}");
        let r = run(&json!({ "path": f.to_string_lossy() }));
        assert!(r["content"][0]["text"].as_str().unwrap().contains("\"share\":50.0"));
    }
}
