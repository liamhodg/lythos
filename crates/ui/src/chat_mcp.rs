//! Each chat turn gets a private loopback endpoint and a fresh bearer token.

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
    write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn handle(
    mut s: TcpStream,
    tx: &Sender<Job>,
    want: &str,
    files: &HashSet<PathBuf>,
    web: &Path,
) -> std::io::Result<()> {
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
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return respond(&mut s, "400 Bad Request", "{}");
    };
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = &req["params"];
    let result: Value = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-03-26"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "lythos", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": &*TOOLS }),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = &params["arguments"];
            if !args.is_null() && !args.is_object() {
                text("Tool arguments must be an object.", true)
            } else if known_tool(name) && allowed_files(name, args, files, web) {
                call_tool(tx, name, args, web)
            } else {
                text("Use only Lythos tools and files shared with this chat.", true)
            }
        }
        _ => {
            // Notifications carry no id and get no answer.
            if id.is_none() {
                return respond(&mut s, "202 Accepted", "");
            }
            let e =
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } });
            return respond(&mut s, "200 OK", &e.to_string());
        }
    };
    respond(&mut s, "200 OK", &json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}

fn call_tool(tx: &Sender<Job>, name: &str, args: &Value, web: &Path) -> Value {
    let mut sync = Value::Null;
    if matches!(name, "list_slides" | "goto_slide" | "screenshot" | "render_shot" | "frame_group" | "read_slide") {
        sync = ask(tx, "_sync", Value::Null);
        if sync["isError"] == true {
            return sync;
        }
        if sync["applied"].as_u64().unwrap_or(0) > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    let mut done = invoke(tx, name, args, web);
    if let Some(refused) = sync["refused"].as_array().filter(|w| !w.is_empty())
        && let Some(content) = done["content"].as_array_mut()
    {
        let why = refused.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n- ");
        content.push(json!({ "type": "text", "text": format!("Not in the deck yet. Lythos will not take these file changes:\n- {why}") }));
    }
    done
}

fn invoke(tx: &Sender<Job>, name: &str, args: &Value, web: &Path) -> Value {
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    // Only internal editor jobs return null while pending. Keep that state out of tool messages.
    let poll = |mut result: Value, step, args: Value, retries, delay| {
        for _ in 0..retries {
            if !result.is_null() {
                return result;
            }
            wait(delay);
            result = ask(tx, step, args.clone());
        }
        if result.is_null() { text("Timed out waiting for the editor.", true) } else { result }
    };
    match name {
        "screenshot" | "render_shot" | "frame_group" => {
            let mut prepared = Value::Null;
            if name != "screenshot" {
                prepared = ask(tx, "_prepare", args.clone());
                if prepared["isError"] == true {
                    return prepared;
                }
            }
            if name == "frame_group" {
                wait(1800);
                let frame = ask(tx, "_frame_ask", args.clone());
                if frame["isError"] == true {
                    return frame;
                }
                let mut args = args.clone();
                args["frameId"] = frame["frameId"].clone();
                return poll(ask(tx, "_frame_apply", args.clone()), "_frame_apply", args, 6, 500);
            }
            let default = if name == "screenshot" { 1200 } else { 2500 };
            wait(args["wait_ms"].as_u64().unwrap_or(default).min(8000));
            let mut shot = ask(tx, "screenshot", Value::Null);
            if let Some(note) = prepared["content"][0].as_object()
                && let Some(content) = shot["content"].as_array_mut()
            {
                content.push(Value::Object(note.clone()));
            }
            shot
        }
        "set_text" => poll(ask(tx, "_text_begin", args.clone()), "_text_end", args.clone(), 16, 400),
        "set_equation" => {
            let start = ask(tx, "_eq_begin", args.clone());
            if start["isError"] == true {
                return start;
            }
            let mut args = args.clone();
            args["texId"] = start["texId"].clone();
            poll(Value::Null, "_eq_end", args, 12, 500)
        }
        "view_image" => match crate::gemini::image(Path::new(args["path"].as_str().unwrap_or(""))) {
            Ok(image) => json!({"content":[image],"isError":false}),
            Err(e) => text(&e, true),
        },
        "inspect_file" => crate::inspect::run(args),
        "fetch_image" => crate::fetch::fetch_image(args, web),
        _ => ask(tx, name, args.clone()),
    }
}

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
    crate::picture::write_png(&mut out, w as u32, h as u32, png::ColorType::Rgb, &rgb).ok()?;
    Some(out)
}

fn refused(wrong: &[String]) -> Value {
    text(
        &format!(
            "Not done, nothing changed. Every word on a slide must stay editable, with its colour and size under the editor's controls:\n- {}",
            wrong.join("\n- ")
        ),
        true,
    )
}

fn list_slides_value(d: &lythos_engine::DocState) -> Value {
    let shots: Vec<Value> = d
        .live
        .shots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let title = d.slide(s.card).and_then(|sl| sl.blocks.iter().find_map(|b| b.title.clone()));
            json!({ "index": i, "key": s.key, "slide": s.card + 1, "title": title, "hidden": d.shot_hidden(&s.key) })
        })
        .collect();
    text(&json!({ "current": d.live.cur, "shots": shots }).to_string(), false)
}

fn list_commands_value(session: &lythos_engine::Session) -> Value {
    let list: Vec<Value> = session
        .commands()
        .into_iter()
        .filter(|c| !c.id.starts_with("file."))
        .map(|c| json!({ "id": c.id, "label": c.label, "params": c.params, "enabled": c.enabled }))
        .collect();
    text(&Value::Array(list).to_string(), false)
}

fn block_value(i: usize, b: &lythos_model::Block) -> Value {
    use lythos_model::Kind;
    if let Some((kind, html)) = b.editable_text() {
        let mut v = json!({ "block": i, "kind": kind, "source": crate::equation::to_source(html) });
        if b.kind() == Kind::Html {
            v["elements"] = json!(lythos_engine::cmd::style::parts(html));
        }
        return v;
    }
    match b.kind() {
        Kind::Tex => json!({ "block": i, "kind": "equation", "tex": b.tex }),
        Kind::Img => json!({ "block": i, "kind": "image" }),
        _ => json!({ "block": i, "kind": "unknown" }),
    }
}

fn slide_blocks_value(d: &lythos_engine::DocState, slide: usize) -> Option<Value> {
    let blocks: Vec<_> = d.slide(slide)?.blocks.iter().enumerate().map(|(i, b)| block_value(i, b)).collect();
    Some(json!({ "slide": slide, "blocks": blocks }))
}

fn run_command_checked(session: &mut lythos_engine::Session, id: &str, params: Value) -> Value {
    if id.starts_with("file.") || id.starts_with("app.") {
        return text("File commands are not available here; the user saves.", true);
    }
    if id.starts_with("archive.") && id != "archive.list" {
        return text("Change the files in your folder instead.", true);
    }
    if id.starts_with("label.") {
        let wrong = guard::markup_problems("", params.get("text").and_then(Value::as_str).unwrap_or(""));
        if !wrong.is_empty() {
            return refused(&wrong);
        }
    }
    // These operations either restore an existing state or apply editor-owned styling.
    if matches!(id, "edit.undo" | "edit.redo" | "block.part" | "block.style" | "block.convert_labels") {
        return run_session_command(session, id, params);
    }
    match session.execute_checked_text(id, &params) {
        Ok(v) => text(&v.to_string(), false),
        Err(lythos_engine::EngineError::Refused(wrong)) => refused(&wrong),
        Err(e) => text(&e.to_string(), true),
    }
}

fn run_session_command(session: &mut lythos_engine::Session, id: &str, params: Value) -> Value {
    match session.execute(id, &params) {
        Ok(v) => text(&v.to_string(), false),
        Err(e) => text(&e.to_string(), true),
    }
}

impl LythosApp {
    pub(crate) fn mcp_call(&mut self, call: &Value) -> Value {
        if self.session.active().map(|d| d.uid) != self.chat.uid() {
            return text(
                "The deck you were working on is no longer the open one. Ask the user to switch back.",
                true,
            );
        }
        let name = call.get("name").and_then(Value::as_str).unwrap_or("");
        let args = &call["arguments"];
        match name {
            "list_deck_files" | "read_deck_file" | "write_deck_file" => {
                self.chat_refresh();
                match self.chat.deck_file(name, args) {
                    Ok(t) => text(&t, false),
                    Err(e) => text(&e, true),
                }
            }
            "_sync" => {
                let (applied, refused) = self.chat_sync();
                json!({ "applied": applied, "refused": refused })
            }
            "embed_page" => match self.chat_ask_embed(args) {
                Ok(said) => text(&said, false),
                Err(why) => text(&why, true),
            },
            "run_command" | "_text_begin" | "_eq_begin" | "add_picture" => {
                if name == "_eq_begin" && (self.edits_locked() || self.eq.has_draft()) {
                    return text("Resolve the pending edit before changing this equation.", true);
                }
                if let Err(e) = self.chat_flush() {
                    return text(&e, true);
                }
                self.mcp_change(name, args)
            }
            "list_slides" => match self.session.active() {
                Some(d) => list_slides_value(d),
                None => text("No deck is open.", true),
            },
            "goto_slide" => {
                let Some(i) = args.get("index").and_then(Value::as_u64) else {
                    return text("`index` is required.", true);
                };
                run_session_command(&mut self.session, "nav.goto", json!({ "shot": i, "travel": false }))
            }
            "list_commands" => list_commands_value(&self.session),
            "screenshot" => {
                let Some((_, page)) = self.renderer.live else {
                    return text("The stage is not showing.", true);
                };
                let mut png = None;
                let mut ink = 1.0f32;
                self.renderer.host.with_frame(page, &mut |f| {
                    png = png_of(&f);
                    ink = ink_of(&f);
                });
                let Some(b) = png else {
                    return text("The stage has not drawn a frame yet.", true);
                };
                let mut notes = Vec::new();
                if let Some(d) = self.session.active() {
                    if !d.live.errors.is_empty() {
                        notes.push(format!("Stage script errors: {}", d.live.errors.join(" | ")));
                    }
                    if let Some(s) = d.live.current() {
                        notes.push(format!(
                            "Showing shot {} (\"{}\") at t = {:.1} s.",
                            d.live.cur, s.key, d.live.t
                        ));
                    }
                }
                if ink < 0.02 {
                    notes.push(format!("Only {:.1}% of the picture differs from the background: the stage may not have drawn yet, or the camera misses the scene. Render again, or run frame_group.", ink * 100.0));
                }
                json!({ "content": [{ "type": "image", "data": lythos_engine::cmd::base64_encode(&b), "mimeType": "image/png" }, { "type": "text", "text": notes.join("\n") }] })
            }
            "_prepare" => {
                let Some(d) = self.session.active() else {
                    return text("No deck is open.", true);
                };
                let index = args.get("index").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(d.live.cur);
                let Some(shot) = d.live.shots.get(index) else {
                    return text(
                        &format!("There is no shot {index}; list_slides has {}.", d.live.shots.len()),
                        true,
                    );
                };
                let poster = d.shot_override(&shot.key).and_then(|o| o.poster).unwrap_or(7.0);
                let t = args.get("t").and_then(Value::as_f64).unwrap_or(poster).max(0.0);
                let r = self.mcp_run("nav.goto", json!({ "shot": index, "travel": false }));
                if r["isError"] == true {
                    return r;
                }
                self.mcp_run("time.set", json!({ "t": t }));
                text(&format!("Shot {index} at t = {t:.1} s."), false)
            }
            "_frame_ask" => {
                if args
                    .get("index")
                    .and_then(Value::as_u64)
                    .is_some_and(|i| self.session.active().is_none_or(|d| d.live.cur != i as usize))
                {
                    return text("The current shot changed.", true);
                }
                let show: Vec<String> = match args.get("groups").and_then(Value::as_array) {
                    Some(a) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                    None => self.session.active().map(|d| d.shown_groups().to_vec()).unwrap_or_default(),
                };
                if show.is_empty() {
                    return text("This shot shows no 3D group. Name groups, or set shot.set show first.", true);
                }
                let Some(id) = self.request_frame(crate::scene::FrameOrigin::Chat, show) else {
                    return text("The stage is not showing.", true);
                };
                let mut reply = text("asked", false);
                reply["frameId"] = json!(id);
                reply
            }
            "_frame_apply" => {
                let Some(id) = args.get("frameId").and_then(Value::as_u64) else {
                    return text("Missing frame request ID.", true);
                };
                let spheres = match self.take_chat_frame(id) {
                    Ok(Some(spheres)) => spheres,
                    Ok(None) => return Value::Null,
                    Err(why) => return text(why, true),
                };
                if spheres.is_empty() {
                    return text(
                        "Nothing visible to frame at that time: the groups are empty or hidden. Try another t.",
                        true,
                    );
                }
                let defaults = lythos_engine::camera::FramingOptions::default();
                let get = |k: &str, d: f64| args.get(k).and_then(Value::as_f64).unwrap_or(d);
                let shift = get("shift", defaults.shift).clamp(-0.5, 0.5);
                let margin = get("margin", defaults.margin).clamp(0.5, 4.0);
                let length = get("length", 10.0).clamp(0.5, 120.0);
                let push = get("push", defaults.push).clamp(0.0, 0.6);
                let dir = args
                    .get("dir")
                    .and_then(Value::as_array)
                    .filter(|a| a.len() == 3)
                    .map(|a| {
                        [a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0), a[2].as_f64().unwrap_or(1.0)]
                    })
                    .unwrap_or(defaults.dir);
                let Some(d) = self.session.active() else {
                    return text("No deck is open.", true);
                };
                let Some(shot) = d.live.current() else {
                    return text("No current shot.", true);
                };
                let fov = d
                    .shot_override(&shot.key)
                    .and_then(|o| o.cam.as_ref())
                    .and_then(|c| c.fov)
                    .unwrap_or(defaults.fov_deg);
                let opts = lythos_engine::camera::FramingOptions {
                    fov_deg: fov,
                    aspect: f64::from(1.0 / crate::app::height_over_width(self.session.active())),
                    shift,
                    margin,
                    dir,
                    push,
                };
                let Some(fit) = lythos_engine::camera::fit_camera(&spheres, opts) else {
                    return text("The bounds are not usable.", true);
                };
                let keys = json!([{ "t": 0.0, "pos": fit.start, "target": fit.target }, { "t": length, "pos": fit.end, "target": fit.target }]);
                let r =
                    self.mcp_run("camera.path", json!({ "keys": keys, "shift": shift, "shiftY":0.0, "fov":fov }));
                if r["isError"] == true {
                    return r;
                }
                text(&json!({ "bounds_center": fit.target, "bounds_radius": fit.radius, "keys": keys, "shift": shift }).to_string(), false)
            }
            "read_slide" => {
                let Some(slide) = args.get("slide").and_then(Value::as_u64).map(|i| i as usize) else {
                    return text("`slide` is required.", true);
                };
                match self.session.active().and_then(|d| slide_blocks_value(d, slide)) {
                    Some(v) => text(&v.to_string(), false),
                    None => text(&format!("There is no slide {slide}."), true),
                }
            }
            "_text_end" => {
                if self.eq.content_job.is_some() {
                    return Value::Null;
                }
                if let Some(t) = self.toast.take_if(|t| t.error) {
                    return text(&t.text, true);
                }
                let slide = args.get("slide").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(0);
                let block = args.get("block").and_then(Value::as_u64).map(|i| i as usize).unwrap_or(0);
                let now = self.session.block(slide, block).map(|b| block_value(block, b));
                text(&json!({ "slide": slide, "block": now }).to_string(), false)
            }
            "_eq_end" => {
                let Some(id) = args["texId"].as_u64() else { return text("Missing equation request ID.", true) };
                let (context, result) = match self.eq.take_chat_result(id) {
                    Ok(Some(done)) => done,
                    Ok(None) => return Value::Null,
                    Err(e) => return text(e, true),
                };
                let html = match result.outcome {
                    Ok(html) => html,
                    Err(e) => {
                        let at = result.pos.map(|p| format!(" (at {p})")).unwrap_or_default();
                        return text(&format!("LaTeX error: {e}{at}"), true);
                    }
                };
                if self.edits_locked()
                    || self.edit.is_active()
                    || self.eq.has_draft()
                    || self.eq.latex.as_ref().is_some_and(|p| p.converting)
                {
                    return text("Resolve the pending edit before changing this equation.", true);
                }
                let slide = &args["slide"];
                let tex = args["tex"].as_str().unwrap_or_default();
                let (cmd, params) = if let Some(block) = args["block"].as_u64() {
                    ("block.tex", json!({ "slide": slide, "block": block, "tex": tex, "html": html }))
                } else if tex.trim().is_empty() {
                    ("insert.equation", json!({ "slide": slide }))
                } else {
                    let shown = lythos_model::display_html(tex, &lythos_model::strip_active(&html));
                    (
                        "block.insert",
                        json!({ "slide": slide, "block": { "tex": tex, "display": true, "html": shown } }),
                    )
                };
                match self.session.execute_at(context, cmd, &params) {
                    Ok(mut v) => {
                        if let (Some(s), Some(b)) = (v["slide"].as_u64(), v["block"].as_u64()) {
                            self.equation_applied(context, s as usize, b as usize, cmd != "block.tex");
                        }
                        v["typeset"] = json!(true);
                        text(&v.to_string(), false)
                    }
                    Err(e) => text(&e.to_string(), true),
                }
            }
            _ => text("Unknown tool.", true),
        }
    }

    fn mcp_change(&mut self, name: &str, args: &Value) -> Value {
        match name {
            "add_picture" => {
                let Some(path) = args.get("path").and_then(Value::as_str).map(std::path::Path::new) else {
                    return text("`path` is required.", true);
                };
                let from_web = self
                    .chat
                    .workspace
                    .as_ref()
                    .is_some_and(|root| path.parent() == Some(root.path().join("web").as_path()));
                if path.is_symlink() || !(from_web || self.chat.shared.contains(path)) {
                    return text("Only pictures from fetch_image or the user's attachments can be added.", true);
                }
                let Ok(mut bytes) = std::fs::read(path) else {
                    return text("That file cannot be read.", true);
                };
                let mut name =
                    path.file_name().map_or_else(|| "picture".to_owned(), |n| n.to_string_lossy().into_owned());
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
                run_session_command(&mut self.session, "insert.picture", params)
            }
            "run_command" => {
                let Some(id) = args.get("command").and_then(Value::as_str) else {
                    return text("`command` is required.", true);
                };
                run_command_checked(
                    &mut self.session,
                    id,
                    args.get("params").cloned().unwrap_or_else(|| json!({})),
                )
            }
            "_text_begin" => {
                let (Some(slide), Some(block), Some(src)) = (
                    args.get("slide").and_then(Value::as_u64),
                    args.get("block").and_then(Value::as_u64),
                    args.get("text").and_then(Value::as_str),
                ) else {
                    return text("`slide`, `block` and `text` are required.", true);
                };
                let (slide, block) = (slide as usize, block as usize);
                let Some(b) = self.session.block(slide, block) else {
                    return text(&format!("There is no block {block} on slide {slide}."), true);
                };
                let Some((_, html)) = b.editable_text() else {
                    return text("That block is an equation or image: set_equation changes equations.", true);
                };
                let wrong = guard::markup_problems(html, src);
                if !wrong.is_empty() {
                    return refused(&wrong);
                }
                self.toast = None;
                self.commit_content(slide, block, b.kind(), src);
                Value::Null
            }
            "_eq_begin" => {
                let Some(slide) = args.get("slide").and_then(Value::as_u64).map(|i| i as usize) else {
                    return text("`slide` is required.", true);
                };
                let Some(tex) = args.get("tex").and_then(Value::as_str) else {
                    return text("`tex` is required.", true);
                };
                let existing = match args.get("block") {
                    None => None,
                    Some(n) => {
                        let Some(b) = n.as_u64().and_then(|i| self.session.block(slide, i as usize)) else {
                            return text("Give an existing block index or omit it to insert an equation.", true);
                        };
                        Some(b)
                    }
                };
                let now = existing.and_then(|b| b.tex.as_deref()).unwrap_or_default();
                let wrong = guard::equation_problems(now, tex);
                if !wrong.is_empty() {
                    return refused(&wrong);
                }
                let display = existing.and_then(|b| b.display).unwrap_or(true);
                match self.typeset_for_chat(tex, display) {
                    Some(id) => json!({"texId":id}),
                    None => text("The stage is not ready to typeset equations.", true),
                }
            }
            _ => text("Unknown tool.", true),
        }
    }

    fn mcp_run(&mut self, id: &str, params: Value) -> Value {
        run_session_command(&mut self.session, id, params)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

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
        let (_, b) = post(
            srv.port,
            &srv.token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }),
        );
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(v["result"]["serverInfo"]["name"], "lythos");
        let (_, b) = post(srv.port, &srv.token, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
        let v: Value = serde_json::from_str(&b).unwrap();
        let names: Vec<&str> =
            v["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"run_command") && names.contains(&"screenshot"));
        let (st, _) =
            post(srv.port, &srv.token, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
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
            let (_, body) = post(
                srv.port,
                &srv.token,
                &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":args}}),
            );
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
            post(
                port,
                &token,
                &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "list_slides" } }),
            )
        });
        let sync = srv.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(sync.call["name"], "_sync");
        sync.reply.send(json!({"applied":0,"refused":["text.json: it is not valid"]})).unwrap();
        let job = srv.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(job.call["name"], "list_slides");
        job.reply.send(text("[]", false)).unwrap();
        let (_, b) = h.join().unwrap();
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["result"]["content"][0]["text"], "[]");
        assert!(v["result"]["content"][1]["text"].as_str().unwrap().contains("text.json: it is not valid"), "{b}");
    }

    #[test]
    fn session_mcp_helpers_enforce_command_policy_and_read_slides_without_app() {
        let mut s = lythos_engine::Session::new();
        s.execute("file.new", &json!({})).unwrap();
        assert_eq!(run_command_checked(&mut s, "file.save", json!({}))["isError"], true);
        assert_eq!(run_command_checked(&mut s, "archive.add", json!({"member":"x"}))["isError"], true);
        assert_eq!(run_command_checked(&mut s, "archive.list", json!({}))["isError"], false);
        assert_eq!(
            run_command_checked(&mut s, "block.text", json!({"slide":0,"block":0,"html":"Updated"}))["isError"],
            false
        );

        let blocks = slide_blocks_value(s.active().unwrap(), 0).unwrap();
        assert_eq!(blocks["blocks"][0]["source"], "Updated");
        let cmds = list_commands_value(&s);
        assert!(!cmds["content"][0]["text"].as_str().unwrap().contains("\"file.save\""));
    }
}
