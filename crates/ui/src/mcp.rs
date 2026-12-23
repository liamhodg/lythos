//! A small MCP server for the chat sidebar. It listens on 127.0.0.1 only and wants a bearer
//! token that is handed to the agent process it was started for. Requests are passed to the
//! interface thread, which runs them on the open deck, so every change is an ordinary edit.

use crate::app::LythosApp;
use lythos_engine::guard;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

pub struct Job {
    pub call: Value,
    pub reply: Sender<Value>,
}

pub struct Server {
    pub port: u16,
    pub token: String,
    pub rx: Receiver<Job>,
    stopped: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Wake accept so a finished or cancelled turn cannot service later requests.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn token() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    Some(out)
}

/// Start listening on a free port.
pub fn start(files: HashSet<PathBuf>, web: PathBuf) -> Option<Server> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = token()?;
    let (tx, rx) = channel::<Job>();
    let want = token.clone();
    let files = Arc::new(files);
    let stopped = Arc::new(AtomicBool::new(false));
    let done = stopped.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            if done.load(Ordering::Acquire) {
                break;
            }
            let tx = tx.clone();
            let want = want.clone();
            let files = files.clone();
            let web = web.clone();
            std::thread::spawn(move || {
                let _ = handle(s, &tx, &want, &files, &web);
            });
        }
    });
    Some(Server { port, token, rx, stopped })
}

fn respond(s: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn handle(mut s: TcpStream, tx: &Sender<Job>, want: &str, files: &HashSet<PathBuf>, web: &Path) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut r = BufReader::new(s.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let (mut len, mut auth) = (0usize, String::new());
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l == "\r\n" || l == "\n" {
            break;
        }
        let low = l.to_ascii_lowercase();
        if let Some(v) = low.strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        } else if low.starts_with("authorization:") {
            auth = l[14..].trim().to_owned();
        }
    }
    if auth != format!("Bearer {want}") {
        respond(&mut s, "401 Unauthorized", "{}")?;
        // Closing with unread request bytes can reset the connection on Linux and lose the 401.
        s.shutdown(std::net::Shutdown::Write)?;
        s.set_read_timeout(Some(Duration::from_millis(250)))?;
        let _ = std::io::copy(&mut r.take(len.min(4_000_000) as u64), &mut std::io::sink());
        return Ok(());
    }
    if !first.starts_with("POST /mcp ") || len > 4_000_000 {
        return respond(&mut s, "405 Method Not Allowed", "{}");
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let Ok(req) = serde_json::from_slice::<Value>(&body) else { return respond(&mut s, "400 Bad Request", "{}") };
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    let result: Value = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-03-26"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "lythos", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": &*TOOLS }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            if !known_tool(&name) || !allowed_files(&name, &args, files, web) {
                let result = text("Use only Lythos tools and files shared with this chat.", true);
                return respond(&mut s, "200 OK", &json!({"jsonrpc":"2.0","id":id,"result":result}).to_string());
            }
            let wait =
                |default: u64| std::thread::sleep(Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(default).min(8000)));
            // A look at the deck shows the files as they are now.
            let refused = match name.as_str() {
                "list_slides" | "goto_slide" | "screenshot" | "render_shot" | "frame_group" | "read_slide" => {
                    let synced = ask(tx, "_sync", Value::Null);
                    let said = synced["content"][0]["text"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or_default();
                    if said["applied"].as_u64().unwrap_or(0) > 0 {
                        std::thread::sleep(Duration::from_millis(2000));
                    }
                    said["refused"].as_array().filter(|w| !w.is_empty()).map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n- "))
                }
                _ => None,
            };
            let mut done = match name.as_str() {
                "screenshot" => {
                    wait(1200);
                    ask(tx, "screenshot", Value::Null)
                }
                "render_shot" => {
                    let r = ask(tx, "_prepare", args.clone());
                    if r["isError"] == true {
                        r
                    } else {
                        wait(2500);
                        let mut shot = ask(tx, "screenshot", Value::Null);
                        if let (Some(c), Some(t)) = (shot.get_mut("content").and_then(Value::as_array_mut), r["content"][0]["text"].as_str()) {
                            c.push(json!({ "type": "text", "text": t }));
                        }
                        shot
                    }
                }
                "frame_group" => {
                    let r = ask(tx, "_prepare", args.clone());
                    if r["isError"] == true {
                        r
                    } else {
                        std::thread::sleep(Duration::from_millis(1800));
                        let r = ask(tx, "_frame_ask", args.clone());
                        if r["isError"] == true {
                            r
                        } else {
                            let mut out = ask(tx, "_frame_apply", args.clone());
                            for _ in 0..6 {
                                if out["content"][0]["text"].as_str() != Some("pending") {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(500));
                                out = ask(tx, "_frame_apply", args.clone());
                            }
                            out
                        }
                    }
                }
                "set_text" => {
                    let mut out = ask(tx, "_text_begin", args.clone());
                    if out["isError"] != true {
                        for _ in 0..16 {
                            std::thread::sleep(Duration::from_millis(400));
                            out = ask(tx, "_text_end", args.clone());
                            if out["content"][0]["text"].as_str() != Some("pending") {
                                break;
                            }
                        }
                    }
                    out
                }
                "view_image" => match crate::gemini::image(Path::new(args["path"].as_str().unwrap_or(""))) {
                    Ok(image) => json!({"content":[image],"isError":false}),
                    Err(e) => text(&e, true),
                },
                "inspect_file" => crate::inspect::run(&args),
                "fetch_image" => crate::fetch::fetch_image(&args, web),
                "set_equation" => {
                    let mut out = ask(tx, "_eq_begin", args.clone());
                    if out["isError"] != true {
                        for _ in 0..12 {
                            std::thread::sleep(Duration::from_millis(500));
                            out = ask(tx, "_eq_end", Value::Null);
                            if out["content"][0]["text"].as_str() != Some("pending") {
                                break;
                            }
                        }
                    }
                    out
                }
                _ => ask(tx, &name, args.clone()),
            };
            if let (Some(why), Some(content)) = (refused, done.get_mut("content").and_then(Value::as_array_mut)) {
                content.push(json!({ "type": "text", "text": format!("Not in the deck yet. Lythos will not take these file changes:\n- {why}") }));
            }
            done
        }
        _ => {
            // Notifications carry no id and get no answer.
            if id.is_none() {
                return respond(&mut s, "202 Accepted", "");
            }
            let e = json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } });
            return respond(&mut s, "200 OK", &e.to_string());
        }
    };
    respond(&mut s, "200 OK", &json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}

/// One call to the interface thread and its answer.
fn ask(tx: &Sender<Job>, name: &str, args: Value) -> Value {
    let (rtx, rrx) = channel();
    if tx.send(Job { call: json!({ "name": name, "arguments": args }), reply: rtx }).is_err() {
        return text("Lythos is not listening.", true);
    }
    rrx.recv_timeout(Duration::from_secs(30)).unwrap_or_else(|_| text("Lythos did not answer in time.", true))
}

pub fn text(t: &str, error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": t }], "isError": error })
}

fn allowed_files(name: &str, args: &Value, files: &HashSet<PathBuf>, web: &Path) -> bool {
    let path = match name {
        "inspect_file" | "view_image" | "add_picture" | "embed_page" => args["path"].as_str(),
        "run_command" => args["params"]["from"].as_str(),
        _ => None,
    };
    path.is_none_or(|s| {
        let p = Path::new(s);
        !p.is_symlink() && (files.contains(p) || (p.parent() == Some(web) && !web.is_symlink()))
    })
}

pub(crate) fn known_tool(name: &str) -> bool {
    TOOLS.as_array().is_some_and(|all| all.iter().any(|t| t["name"] == name))
}

static TOOLS: LazyLock<Value> = LazyLock::new(|| {
    json!([
        {"name":"list_deck_files","description":"List editable text files in this deck by relative name.","inputSchema":{"type":"object","properties":{}}},
        {"name":"read_deck_file","description":"Read a deck text file by its relative name, for example shots.js.","inputSchema":{"type":"object","properties":{"member":{"type":"string"}},"required":["member"]}},
        {"name":"write_deck_file","description":"Stage an edit to a deck text file. Give the full replacement content, or set find to an exact unique fragment to replace only that fragment with content. Read again after editor tool changes. Lythos validates edits before applying them.","inputSchema":{"type":"object","properties":{"member":{"type":"string"},"find":{"type":"string"},"content":{"type":"string"}},"required":["member","content"]}},
        {"name":"view_image","description":"View an attached picture or one rendered PDF page by its exact path.","inputSchema":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}},
        { "name": "list_slides", "description": "The shots of the open deck in playback order: index, key, slide number, title, hidden, and which one is showing.", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "goto_slide", "description": "Show a shot, settled, by its index from list_slides.", "inputSchema": { "type": "object", "properties": { "index": { "type": "integer" } }, "required": ["index"] } },
        { "name": "screenshot", "description": "A picture of the stage as it is now. Use it after goto_slide or an edit to check the result.", "inputSchema": { "type": "object", "properties": { "wait_ms": { "type": "integer", "description": "Milliseconds to wait first so the page can settle (default 1200)." } } } },
        { "name": "render_shot", "description": "Look at a shot: shows it (index from list_slides, default the current one) at time t seconds (default its poster time), waits for the page to draw, and returns the picture with the stage's script errors. Use it after every change you want to check.", "inputSchema": { "type": "object", "properties": { "index": { "type": "integer" }, "t": { "type": "number" }, "wait_ms": { "type": "integer", "description": "Extra wait for the page to draw (default 2500)." } } } },
        { "name": "frame_group", "description": "Aim the shot's camera at 3D groups: measures them at time t (default the poster time) and writes a stage.json camera override (which supersedes the shot's JS cam function) that frames them beside the left card (shift). Groups default to what the shot shows. Use an elevated dir (y > 0.4) for surfaces or bowls so rims do not hide the interior; verify with render_shot.", "inputSchema": { "type": "object", "properties": { "index": { "type": "integer" }, "groups": { "type": "array", "items": { "type": "string" } }, "t": { "type": "number" }, "shift": { "type": "number", "description": "How far the scene sits right of centre, -0.5..0.5 (default 0.2)." }, "dir": { "type": "array", "items": { "type": "number" }, "description": "Direction from the subject to the camera (default [0.22, 0.42, 0.88], an elevated 3/4 view)." }, "margin": { "type": "number", "description": "1 fits tightly, larger leaves air (default 1.1)." }, "length": { "type": "number", "description": "Seconds of the push-in (default 10)." }, "push": { "type": "number", "description": "Fraction of the distance to close during the push (default 0.12; 0 holds still)." } } } },
        { "name": "set_equation", "description": "Typeset LaTeX into an equation block of a slide: creates a new display equation (omit block) or changes an existing one. Reports the typesetter's error if the source is wrong, and then changes nothing.", "inputSchema": { "type": "object", "properties": { "slide": { "type": "integer", "description": "Slide index from list_slides' `slide` minus one." }, "block": { "type": "integer" }, "tex": { "type": "string" } }, "required": ["slide", "tex"] } },
        { "name": "read_slide", "description": "The blocks of one slide's card: index, kind (tag, title, text, html, equation, image) and source. Inline maths shows as $tex$, an equation block as its LaTeX. Read it before changing text, and again after, to see what is really there.", "inputSchema": { "type": "object", "properties": { "slide": { "type": "integer", "description": "Slide index: list_slides' `slide` minus one." } }, "required": ["slide"] } },
        { "name": "set_text", "description": "Replace the content of a tag, title, text or html block. Write every formula as $tex$ (for example \"so $\\|f'\\|_\\infty^2 \\le 2\\|f\\|_\\infty\\|f''\\|_\\infty$ holds\"): each is typeset with KaTeX, never typed as Unicode look-alikes. A formula that does not typeset is reported and nothing changes. No styling in the text: use run_command block.style or block.part. Display equations are separate blocks: use set_equation for those.", "inputSchema": { "type": "object", "properties": { "slide": { "type": "integer" }, "block": { "type": "integer" }, "text": { "type": "string" } }, "required": ["slide", "block", "text"] } },
        { "name": "inspect_file", "description": "Look inside a file the user attached, beyond what view_image shows. Pictures (PNG, JPEG): exact colours as hex, either `points` [[x,y],...] in pixels, a `line` {from:[x,y], to:[x,y], n} sampled along a colour bar, or the `palette` (the most common colours with their share, optionally within `box` [x0,y0,x1,y1]). PDFs: the text (`pages` [first,last]). Word, PowerPoint and Excel files: the text. Any other file: its text. Use view_image first to see a picture, then this to measure it.", "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "The attached file's path, as given in the message." }, "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } }, "line": { "type": "object" }, "palette": { "type": "integer" }, "box": { "type": "array", "items": { "type": "number" } }, "pages": { "type": "array", "items": { "type": "integer" } } }, "required": ["path"] } },
        { "name": "fetch_image", "description": "Download a picture (PNG, JPEG, GIF or WebP) from a public web address, look at it, and keep it for add_picture. Give the address of the picture file itself, not of a page about it. Prefer pictures whose licence allows reuse (for example Wikimedia Commons) and tell the user the source.", "inputSchema": { "type": "object", "properties": { "url": { "type": "string" } }, "required": ["url"] } },
        { "name": "embed_page", "description": "Ask the user to embed a page of its own (an interactive map or widget) on a slide. Nothing is added until they answer Yes in the chat; the editor then adds it. Give one of: `html` (a complete self-contained page, with a `name`), `path` (an attached .html file) or `member` (an .html page the deck already holds). Web addresses cannot be embedded.", "inputSchema": { "type": "object", "properties": { "slide": { "type": "integer", "description": "Slide index: list_slides' `slide` minus one." }, "name": { "type": "string" }, "html": { "type": "string" }, "path": { "type": "string" }, "member": { "type": "string" }, "height": { "type": "integer", "description": "Percent of the page height, 20 to 90 (default 70)." } }, "required": ["slide"] } },
        { "name": "add_picture", "description": "Put a picture on a slide of the open deck: one that fetch_image saved, or one the user attached. Give `box` to put only that part of a PNG on the slide, such as one figure from a page. One undoable edit.", "inputSchema": { "type": "object", "properties": { "path": { "type": "string" }, "box": { "type": "array", "items": { "type": "number" }, "description": "[x0,y0,x1,y1] in the picture's own pixels." }, "slide": { "type": "integer", "description": "Slide index: list_slides' `slide` minus one. Default: the slide showing." } }, "required": ["path"] } },
        { "name": "list_commands", "description": "The editor's commands with their parameters (for run_command).", "inputSchema": { "type": "object", "properties": {} } },
        { "name": "run_command", "description": "Run an editor command on the open deck, for example shot.set, camera.edit, label.text, shot.join, scene.remove_object. Each is one undoable edit for the user. File commands are not available.", "inputSchema": { "type": "object", "properties": { "command": { "type": "string" }, "params": { "type": "object" } }, "required": ["command"] } },
    ])
});

/// The share of the picture that differs from its background, sampled on a grid. A scene that did
/// not draw leaves only the card's text.
fn ink_of(f: &crate::stage::Frame<'_>) -> f32 {
    let (w, h) = (f.w as usize, f.h as usize);
    if w < 8 || h < 8 {
        return 0.0;
    }
    let px = |x: usize, y: usize| {
        let o = (y * w + x) * 4;
        [i32::from(f.bgra[o]), i32::from(f.bgra[o + 1]), i32::from(f.bgra[o + 2])]
    };
    let bg = px(w - 1, h * 3 / 4);
    let (mut n, mut diff) = (0u32, 0u32);
    for gy in 0..60 {
        for gx in 0..100 {
            let c = px(gx * (w - 1) / 99, gy * (h - 1) / 59);
            n += 1;
            if c.iter().zip(bg.iter()).any(|(a, b)| (a - b).abs() > 10) {
                diff += 1;
            }
        }
    }
    diff as f32 / n as f32
}

/// A camera for a set of bounding spheres: where to stand so they fill the view beside the card,
/// and the same view after a slow push-in. Returns (start, end, target, radius).
fn fit_camera(
    spheres: &[([f64; 3], f64)],
    fov_deg: f64,
    aspect: f64,
    shift: f64,
    margin: f64,
    dir: [f64; 3],
    push: f64,
) -> Option<([f64; 3], [f64; 3], [f64; 3], f64)> {
    if spheres.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for (c, r) in spheres {
        for i in 0..3 {
            lo[i] = lo[i].min(c[i] - r);
            hi[i] = hi[i].max(c[i] + r);
        }
    }
    if lo.iter().chain(hi.iter()).any(|v| !v.is_finite()) {
        return None;
    }
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if len < 1e-9 {
        return None;
    }
    let d = [dir[0] / len, dir[1] / len, dir[2] / len];
    // Orthonormal camera basis (right, up_ax, d) so bounding spheres project tightly without cube inflation.
    let rx_raw = [d[2], 0.0, -d[0]];
    let rlen = (rx_raw[0] * rx_raw[0] + rx_raw[2] * rx_raw[2]).sqrt();
    let right = if rlen > 1e-6 { [rx_raw[0] / rlen, 0.0, rx_raw[2] / rlen] } else { [1.0, 0.0, 0.0] };
    let up_ax = [d[1] * right[2] - d[2] * right[1], d[2] * right[0] - d[0] * right[2], d[0] * right[1] - d[1] * right[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (mut across, mut up, mut front, mut radius) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (c, r) in spheres {
        let rel = [c[0] - mid[0], c[1] - mid[1], c[2] - mid[2]];
        across = across.max(dot(rel, right).abs() + *r);
        up = up.max(dot(rel, up_ax).abs() + *r);
        front = front.max(dot(rel, d));
        radius = radius.max((rel[0] * rel[0] + rel[1] * rel[1] + rel[2] * rel[2]).sqrt() + *r);
    }
    let tv = (fov_deg.to_radians() / 2.0).tan();
    let th = tv * aspect;
    // The scene sits at 0.5 + shift of the width: it may use the room to the right edge, twice over.
    let room = (0.5 - shift.abs()).max(0.12) * 2.0;
    let dist = ((across / (th * room)).max(up / (tv * 0.9)) + front) * margin;
    let at = |k: f64| [mid[0] + d[0] * dist * k, mid[1] + d[1] * dist * k, mid[2] + d[2] * dist * k];
    Some((at(1.0), at(1.0 - push), mid, radius))
}

fn png_of(f: &crate::stage::Frame<'_>) -> Option<Vec<u8>> {
    let k = (f.w as usize).div_ceil(1000).max(1);
    let (w, h) = (f.w as usize / k, f.h as usize / k);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let o = (y * k * f.w as usize + x * k) * 4;
            rgb.extend_from_slice(&[f.bgra[o + 2], f.bgra[o + 1], f.bgra[o]]);
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().ok()?.write_image_data(&rgb).ok()?;
    Some(out)
}

/// The answer to a change that breaks the rules of [`guard`].
fn refused(wrong: &[String]) -> Value {
    text(
        &format!(
            "Not done, nothing changed. Every word on a slide must stay editable, with its colour and size under the editor's controls:\n- {}",
            wrong.join("\n- ")
        ),
        true,
    )
}

impl LythosApp {
    /// Answer one `tools/call` on the interface thread.
    pub(crate) fn mcp_call(&mut self, call: &Value) -> Value {
        if self.session.active().map(|d| d.uid) != self.chat.uid() {
            return text("The deck you were working on is no longer the open one. Ask the user to switch back.", true);
        }
        let name = call.get("name").and_then(Value::as_str).unwrap_or("");
        let args = call.get("arguments").cloned().unwrap_or(Value::Null);
        match name {
            "list_deck_files" | "read_deck_file" | "write_deck_file" => {
                self.chat_refresh();
                match self.chat.deck_file(name, &args) {
                    Ok(t) => text(&t, false),
                    Err(e) => text(&e, true),
                }
            }
            "_sync" => {
                let (applied, refused) = self.chat_sync();
                text(&json!({ "applied": applied, "refused": refused }).to_string(), false)
            }
            "embed_page" => match self.chat_ask_embed(&args) {
                Ok(said) => text(&said, false),
                Err(why) => text(&why, true),
            },
            "run_command" | "_text_begin" | "_eq_begin" | "add_picture" => {
                self.chat_flush();
                self.mcp_change(name, &args)
            }
            "list_slides" => {
                let Some(d) = self.session.active() else { return text("No deck is open.", true) };
                let hidden = |k: &str| d.stage.as_ref().and_then(|s| s.shots.as_ref()).and_then(|m| m.get(k)).and_then(|o| o.hidden).unwrap_or(false);
                let shots: Vec<Value> = d
                    .live
                    .shots
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let title = d.slide(s.card).and_then(|sl| sl.blocks.iter().find_map(|b| b.title.clone()));
                        json!({ "index": i, "key": s.key, "slide": s.card + 1, "title": title, "hidden": hidden(&s.key) })
                    })
                    .collect();
                text(&json!({ "current": d.live.cur, "shots": shots }).to_string(), false)
            }
            "goto_slide" => {
                let Some(i) = args.get("index").and_then(Value::as_u64) else { return text("`index` is required.", true) };
                self.mcp_run("nav.goto", json!({ "shot": i, "travel": false }))
            }
            "list_commands" => {
                let list: Vec<Value> = self
                    .session
                    .commands()
                    .into_iter()
                    .filter(|c| !c.id.starts_with("file."))
                    .map(|c| json!({ "id": c.id, "label": c.label, "params": c.params, "enabled": c.enabled }))
                    .collect();
                text(&Value::Array(list).to_string(), false)
            }
            "screenshot" => {
                let Some((_, page)) = self.live else { return text("The stage is not showing.", true) };
                let mut png = None;
                let mut ink = 1.0f32;
                self.stage.with_frame(page, &mut |f| {
                    png = png_of(&f);
                    ink = ink_of(&f);
                });
                let Some(b) = png else { return text("The stage has not drawn a frame yet.", true) };
                let mut notes = Vec::new();
                if let Some(d) = self.session.active() {
                    if !d.live.errors.is_empty() {
                        notes.push(format!("Stage script errors: {}", d.live.errors.join(" | ")));
                    }
                    if let Some(s) = d.live.shots.get(d.live.cur) {
                        notes.push(format!("Showing shot {} (\"{}\") at t = {:.1} s.", d.live.cur, s.key, d.live.t));
                    }
                }
                if ink < 0.02 {
                    notes.push(format!("Only {:.1}% of the picture differs from the background: the stage may not have drawn yet, or the camera misses the scene. Render again, or run frame_group.", ink * 100.0));
                }
                json!({ "content": [{ "type": "image", "data": lythos_engine::cmd::base64_encode(&b), "mimeType": "image/png" }, { "type": "text", "text": notes.join("\n") }] })
            }
            "_prepare" => {
                let Some(d) = self.session.active() else { return text("No deck is open.", true) };
                let index = args.get("index").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(d.live.cur);
                let Some(shot) = d.live.shots.get(index) else {
                    return text(&format!("There is no shot {index}; list_slides has {}.", d.live.shots.len()), true);
                };
                let poster = d.stage.as_ref().and_then(|st| st.shots.as_ref()).and_then(|m| m.get(&shot.key)).and_then(|o| o.poster).unwrap_or(7.0);
                let t = args.get("t").and_then(Value::as_f64).unwrap_or(poster).max(0.0);
                let r = self.mcp_run("nav.goto", json!({ "shot": index, "travel": false }));
                if r["isError"] == true {
                    return r;
                }
                self.mcp_run("time.set", json!({ "t": t }));
                text(&format!("Shot {index} at t = {t:.1} s."), false)
            }
            "_frame_ask" => {
                let Some((_, page)) = self.live else { return text("The stage is not showing.", true) };
                let show: Vec<String> = match args.get("groups").and_then(Value::as_array) {
                    Some(a) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                    None => self.session.active().and_then(|d| d.live.shots.get(d.live.cur)).map(|s| s.show.clone()).unwrap_or_default(),
                };
                if show.is_empty() {
                    return text("This shot shows no 3D group. Name groups, or set shot.set show first.", true);
                }
                self.scene.next += 1;
                let id = self.scene.next;
                self.scene.mcp_spheres = None;
                self.scene.mcp_framing = true;
                self.stage.send(page, &json!({ "op": "cam.frame", "id": id, "show": show }));
                text("asked", false)
            }
            "_frame_apply" => {
                let Some(spheres) = self.scene.mcp_spheres.clone() else { return text("pending", false) };
                if spheres.is_empty() {
                    return text("Nothing visible to frame at that time: the groups are empty or hidden. Try another t.", true);
                }
                let get = |k: &str, d: f64| args.get(k).and_then(Value::as_f64).unwrap_or(d);
                let shift = get("shift", 0.2).clamp(-0.5, 0.5);
                let margin = get("margin", 1.1).clamp(0.5, 4.0);
                let length = get("length", 10.0).clamp(0.5, 120.0);
                let push = get("push", 0.12).clamp(0.0, 0.6);
                let dir = args
                    .get("dir")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() == 3)
                    .map(|a| [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(1.0)])
                    .unwrap_or([0.22, 0.42, 0.88]);
                let Some(fit) =
                    fit_camera(&spheres, 38.0, f64::from(1.0 / crate::app::height_over_width(self.session.active())), shift, margin, dir, push)
                else {
                    return text("The bounds are not usable.", true);
                };
                let r = self.mcp_run(
                    "camera.path",
                    json!({ "keys": [{ "t": 0.0, "pos": fit.0, "target": fit.2 }, { "t": length, "pos": fit.1, "target": fit.2 }], "shift": shift }),
                );
                if r["isError"] == true {
                    return r;
                }
                text(&json!({ "bounds_center": fit.2, "bounds_radius": fit.3, "keys": [{ "t": 0.0, "pos": fit.0, "target": fit.2 }, { "t": length, "pos": fit.1, "target": fit.2 }], "shift": shift }).to_string(), false)
            }
            "read_slide" => {
                let Some(slide) = args.get("slide").and_then(Value::as_u64).map(|i| i as usize) else { return text("`slide` is required.", true) };
                match self.mcp_slide_blocks(slide) {
                    Some(v) => text(&v.to_string(), false),
                    None => text(&format!("There is no slide {slide}."), true),
                }
            }
            "_text_end" => {
                if self.eq.content_job.is_some() {
                    return text("pending", false);
                }
                if let Some(t) = self.toast.take_if(|t| t.error) {
                    return text(&t.text, true);
                }
                let slide = args.get("slide").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(0);
                let block = args.get("block").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(0);
                let now = self.mcp_slide_blocks(slide).and_then(|v| v["blocks"].get(block).cloned());
                text(&json!({ "slide": slide, "block": now }).to_string(), false)
            }
            "_eq_end" => {
                let Some(l) = self.eq.latex.as_ref() else { return text("The equation panel closed unexpectedly.", true) };
                let (slide, block) = (l.slide, l.block);
                match l.status.clone() {
                    crate::equation::Status::Ok { .. } if l.settled() => {
                        self.close_latex();
                        text(&json!({ "slide": slide, "block": block, "typeset": true }).to_string(), false)
                    }
                    crate::equation::Status::Err { message, pos, .. } => {
                        self.eq.latex = None;
                        if std::mem::take(&mut self.scene.mcp_eq_fresh) {
                            self.run("block.delete", json!({ "targets": [{ "slide": slide, "block": block }] }));
                        }
                        text(&format!("LaTeX error: {message}{}", pos.map(|p| format!(" (at {p})")).unwrap_or_default()), true)
                    }
                    _ => text("pending", false),
                }
            }
            _ => text("Unknown tool.", true),
        }
    }

    /// One slide's blocks as the tools show them: formulas as `$tex$`, equation blocks as LaTeX.
    fn mcp_slide_blocks(&self, slide: usize) -> Option<Value> {
        use lythos_model::Kind;
        let sl = self.session.active()?.slide(slide)?;
        let blocks: Vec<Value> = sl
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let src = |h: &Option<String>| crate::equation::to_source(h.as_deref().unwrap_or(""));
                match b.kind() {
                    Kind::Tex => json!({ "block": i, "kind": "equation", "tex": b.tex }),
                    Kind::Img => json!({ "block": i, "kind": "image" }),
                    Kind::Tag => json!({ "block": i, "kind": "tag", "source": src(&b.tag) }),
                    Kind::Title => json!({ "block": i, "kind": "title", "source": src(&b.title) }),
                    Kind::Text => json!({ "block": i, "kind": "text", "source": src(&b.text) }),
                    Kind::Html => json!({ "block": i, "kind": "html", "source": src(&b.html), "elements": lythos_engine::cmd::style::parts(b.html.as_deref().unwrap_or("")) }),
                    Kind::Unknown => json!({ "block": i, "kind": "unknown" }),
                }
            })
            .collect();
        Some(json!({ "slide": slide, "blocks": blocks }))
    }

    /// The tools that change the deck.
    fn mcp_change(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "add_picture" => {
                let Some(path) = args.get("path").and_then(Value::as_str).map(std::path::Path::new) else { return text("`path` is required.", true) };
                let from_web = self.chat.workspace.as_ref().is_some_and(|root| path.parent() == Some(root.path().join("web").as_path()));
                if path.is_symlink() || !(from_web || self.chat.shared.contains(path)) {
                    return text("Only pictures from fetch_image or the user's attachments can be added.", true);
                }
                let Ok(mut bytes) = std::fs::read(path) else { return text("That file cannot be read.", true) };
                let mut name = path.file_name().map_or_else(|| "picture".to_owned(), |n| n.to_string_lossy().into_owned());
                if let Some(area) = args.get("box") {
                    match crate::import::crop(&bytes, area) {
                        Ok((png, at)) => {
                            let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s).to_owned();
                            (bytes, name) = (png, format!("{stem}-{at}.png"));
                        }
                        Err(e) => return text(&e, true),
                    }
                }
                let mut params = json!({ "base64": lythos_engine::cmd::base64_encode(&bytes), "name": name });
                if let Some(slide) = args.get("slide").and_then(Value::as_u64) {
                    params["slide"] = json!(slide);
                }
                self.mcp_run("insert.picture", params)
            }
            "run_command" => {
                let Some(id) = args.get("command").and_then(Value::as_str) else { return text("`command` is required.", true) };
                if id.starts_with("file.") || id.starts_with("app.") {
                    return text("File commands are not available here; the user saves.", true);
                }
                if id.starts_with("archive.") && id != "archive.list" {
                    return text("Change the files in your folder instead.", true);
                }
                self.mcp_checked_run(id, args.get("params").cloned().unwrap_or_else(|| json!({})))
            }
            "_text_begin" => {
                let (Some(slide), Some(block), Some(src)) =
                    (args.get("slide").and_then(Value::as_u64), args.get("block").and_then(Value::as_u64), args.get("text").and_then(Value::as_str))
                else {
                    return text("`slide`, `block` and `text` are required.", true);
                };
                let (slide, block) = (slide as usize, block as usize);
                let kind = self.session.block(slide, block).map(|b| b.kind());
                let Some(kind) = kind else { return text(&format!("There is no block {block} on slide {slide}."), true) };
                if matches!(kind, lythos_model::Kind::Tex | lythos_model::Kind::Img | lythos_model::Kind::Unknown) {
                    return text("That block is an equation or image: set_equation changes equations.", true);
                }
                let now = self.mcp_slide_blocks(slide).and_then(|v| v["blocks"][block]["source"].as_str().map(str::to_owned)).unwrap_or_default();
                let wrong = guard::markup_problems(&now, src);
                if !wrong.is_empty() {
                    return refused(&wrong);
                }
                self.toast = None;
                self.commit_content(slide, block, kind, src);
                text("begun", false)
            }
            "_eq_begin" => {
                let Some(slide) = args.get("slide").and_then(Value::as_u64).map(|i| i as usize) else { return text("`slide` is required.", true) };
                let Some(tex) = args.get("tex").and_then(Value::as_str) else { return text("`tex` is required.", true) };
                let existing = args.get("block").and_then(Value::as_u64).map(|i| i as usize);
                let now = existing.and_then(|b| self.session.block(slide, b)?.tex.clone()).unwrap_or_default();
                let wrong = guard::equation_problems(&now, tex);
                if !wrong.is_empty() {
                    return refused(&wrong);
                }
                let (slide, block, fresh) = match existing {
                    Some(b) => (slide, b, false),
                    None => match self.run("insert.equation", json!({ "slide": slide })) {
                        Some(r) => match (r["slide"].as_u64(), r["block"].as_u64()) {
                            (Some(sl), Some(bl)) => (sl as usize, bl as usize, true),
                            _ => return text("The equation block was not created.", true),
                        },
                        None => return text(&self.errors.last().cloned().unwrap_or_else(|| "Could not add an equation.".into()), true),
                    },
                };
                self.open_latex(slide, block);
                match self.eq.latex.as_mut() {
                    Some(l) => l.source = tex.to_owned(),
                    None => return text("The equation could not be opened for editing.", true),
                }
                self.scene.mcp_eq_fresh = fresh;
                text("begun", false)
            }
            _ => text("Unknown tool.", true),
        }
    }

    /// Run a command for `run_command`, and take it back if it put something on a slide that the
    /// user could not edit or restyle.
    fn mcp_checked_run(&mut self, id: &str, params: Value) -> Value {
        if id.starts_with("label.") {
            let wrong = guard::markup_problems("", params.get("text").and_then(Value::as_str).unwrap_or(""));
            if !wrong.is_empty() {
                return refused(&wrong);
            }
        }
        let Some((before, revision)) = self.session.active().map(|d| (d.text.clone().unwrap_or_default(), d.revision)) else {
            return text("No deck is open.", true);
        };
        let out = self.mcp_run(id, params);
        // block.part is how words get a colour or size of their own, so what it writes is its business.
        let judged = !matches!(id, "edit.undo" | "edit.redo" | "block.part" | "block.style" | "block.convert_labels");
        let after = self.session.active().filter(|d| d.revision != revision && judged).and_then(|d| d.text.as_ref());
        let wrong = after.map(|a| guard::deck_problems(&before, a)).unwrap_or_default();
        if wrong.is_empty() {
            return out;
        }
        self.mcp_run("edit.undo", json!({}));
        refused(&wrong)
    }

    fn mcp_run(&mut self, id: &str, params: Value) -> Value {
        match self.session.execute(id, &params) {
            Ok(v) => text(&v.to_string(), false),
            Err(e) => text(&e.to_string(), true),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn a_wide_plate_is_framed_to_fit_beside_the_card() {
        // 44 x 19 plate, as in the proof scenes.
        let (a, b, mid, r) = fit_camera(&[([904.0, 11.0, -1.4], 24.0)], 38.0, 16.0 / 9.0, 0.2, 1.15, [0.0, 0.0, 1.0], 0.12).unwrap();
        assert_eq!(mid[0], 904.0);
        assert!(a[2] > b[2] && b[2] > 0.0, "the push-in comes closer: {a:?} {b:?}");
        assert!(r > 20.0);
        assert!(fit_camera(&[], 38.0, 1.78, 0.2, 1.0, [0.0, 0.0, 1.0], 0.1).is_none());
        assert!(fit_camera(&[([0.0; 3], 1.0)], 38.0, 1.78, 0.2, 1.0, [0.0; 3], 0.1).is_none());
    }

    fn post(port: u16, token: &str, body: &Value) -> (String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let b = body.to_string();
        write!(
            s,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}",
            b.len()
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        (head.lines().next().unwrap_or("").to_owned(), body.to_owned())
    }

    #[test]
    fn the_server_speaks_mcp_and_wants_its_token() {
        let dir = tempfile::tempdir().unwrap();
        let srv = start(HashSet::new(), dir.path().join("web")).unwrap();
        let (st, _) = post(srv.port, "wrong", &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }));
        assert!(st.contains("401"), "{st}");
        let (_, b) =
            post(srv.port, &srv.token, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }));
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(v["result"]["serverInfo"]["name"], "lythos");
        let (_, b) = post(srv.port, &srv.token, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
        let v: Value = serde_json::from_str(&b).unwrap();
        let names: Vec<&str> = v["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"run_command") && names.contains(&"screenshot"));
        let (st, _) = post(srv.port, &srv.token, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        assert!(st.contains("202"), "{st}");
    }

    #[test]
    fn only_shared_pages_and_attachments_can_be_opened() {
        let root = crate::chat::private_workspace().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(root.path().metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
        let page = root.path().join("page-001.png");
        std::fs::write(&page, b"\x89PNG\r\n\x1a\n").unwrap();
        let other = root.path().join("not-sent.txt");
        std::fs::write(&other, "private").unwrap();
        let srv = start(HashSet::from([page.clone()]), root.path().join("web")).unwrap();
        let call = |name: &str, args: Value| {
            let (_, body) =
                post(srv.port, &srv.token, &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":args}}));
            serde_json::from_str::<Value>(&body).unwrap()["result"].take()
        };
        let image = call("view_image", json!({"path":page}));
        assert_eq!(image["content"][0]["mimeType"], "image/png");
        for name in ["view_image", "inspect_file", "add_picture", "embed_page", "_sync"] {
            assert_eq!(call(name, json!({"path":other}))["isError"], true);
        }
        assert_eq!(call("run_command", json!({"command":"font.add","params":{"from":other}}))["isError"], true);
    }

    #[test]
    fn a_call_goes_to_the_interface_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let srv = start(HashSet::new(), dir.path().join("web")).unwrap();
        let port = srv.port;
        let token = srv.token.clone();
        let h = std::thread::spawn(move || {
            post(port, &token, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_slides" } }))
        });
        // A look at the deck first brings in what was edited as files.
        let sync = srv.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(sync.call["name"], "_sync");
        sync.reply.send(text(r#"{"applied":0,"refused":["text.json: it is not valid"]}"#, false)).unwrap();
        let job = srv.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(job.call["name"], "list_slides");
        job.reply.send(text("[]", false)).unwrap();
        let (_, b) = h.join().unwrap();
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["result"]["content"][0]["text"], "[]");
        assert!(v["result"]["content"][1]["text"].as_str().unwrap().contains("text.json: it is not valid"), "{b}");
    }
}
