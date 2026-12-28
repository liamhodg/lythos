use std::io::{BufRead, Write};

use lythos_engine::{Session, command_specs};
use serde_json::{Value, json};

const PROTOCOL: &str = "2024-11-05";

pub fn tools() -> Vec<Value> {
    command_specs()
        .iter()
        .filter(|c| !c.requires_stage())
        .map(|c| {
            json!({
                "name": c.id,
                "description": format!("{} ({}). Parameters: {}", c.label, c.menu.join(" > "), c.params_summary()),
                "inputSchema": c.input_schema(),
            })
        })
        .collect()
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handle one request. `None` for a notification, which gets no answer.
pub fn handle(session: &mut Session, req: &Value) -> Option<Value> {
    let id = req.get("id")?.clone();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => reply(
            &id,
            json!({ "protocolVersion": PROTOCOL, "capabilities": { "tools": {} }, "serverInfo": { "name": "lythos", "version": env!("CARGO_PKG_VERSION") } }),
        ),
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if lythos_engine::find_command(name).is_none_or(|c| c.requires_stage()) {
                return Some(error(&id, -32602, &format!("no tool named {name}")));
            }
            match session.execute(name, &args) {
                Ok(v) => reply(
                    &id,
                    json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }], "isError": false }),
                ),
                Err(e) => reply(
                    &id,
                    json!({ "content": [{ "type": "text", "text": e.to_string() }], "isError": true, "code":e.code() }),
                ),
            }
        }
        _ => error(&id, -32601, &format!("method not found: {method}")),
    })
}

pub fn serve() -> i32 {
    let mut session = Session::new();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(req) => handle(&mut session, &req),
            Err(e) => Some(error(&Value::Null, -32700, &e.to_string())),
        };
        if let Some(a) = answer {
            let _ = writeln!(out, "{a}");
            let _ = out.flush();
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(s: &mut Session, method: &str, params: Value) -> Value {
        handle(s, &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })).unwrap()
    }

    #[test]
    fn stdio_exposes_only_tools_that_can_run_without_a_page() {
        let mut s = Session::new();
        let init = call(&mut s, "initialize", json!({}));
        assert_eq!(init["result"]["serverInfo"]["name"], "lythos");
        let list = call(&mut s, "tools/list", json!({}));
        let names: Vec<&str> =
            list["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        for id in [
            "shot.new",
            "shot.duplicate",
            "shot.move",
            "label.add",
            "inspect.shot",
            "nav.next",
            "scene.remove_object",
        ] {
            assert!(!names.contains(&id), "{id}");
            assert_eq!(call(&mut s, "tools/call", json!({"name": id}))["error"]["code"], -32602);
        }
        for id in ["file.open", "block.tex", "camera.edit", "shot.set", "export.html", "insert.equation"] {
            assert!(names.contains(&id), "{id}");
        }
        assert!(handle(&mut s, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
    }

    #[test]
    fn a_tool_call_edits_the_open_deck_and_a_bad_one_says_why() {
        let mut s = Session::new();
        let path = format!("{}/../../fixtures/free-decompression-v3.lys", env!("CARGO_MANIFEST_DIR"));
        let r = call(&mut s, "tools/call", json!({ "name": "file.open", "arguments": { "path": path } }));
        assert_eq!(r["result"]["isError"], false);
        let r = call(
            &mut s,
            "tools/call",
            json!({ "name": "block.text", "arguments": { "target": { "slide": 6, "block": 1 }, "html": "Reworded" } }),
        );
        assert_eq!(r["result"]["isError"], false);
        let r = call(
            &mut s,
            "tools/call",
            json!({ "name": "block.text", "arguments": { "target": { "slide": 600, "block": 1 }, "html": "x" } }),
        );
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(call(&mut s, "tools/call", json!({ "name": "nope" }))["error"]["code"], -32602);
        assert_eq!(call(&mut s, "bogus", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn text_schema_and_stdio_match_the_typed_operation() {
        let mut s = Session::new();
        let schema = tools().into_iter().find(|c| c["name"] == "block.text").unwrap()["inputSchema"].clone();
        assert_eq!(schema["properties"]["target"]["required"], json!(["slide", "block"]));
        s.execute("file.new", &json!({})).unwrap();
        let mut typed = Session::new();
        typed.add_document(s.doc().unwrap().clone());
        let ctx = typed.doc().unwrap().context();
        let html = "<div>A</div><div>B</div>";
        let op = lythos_engine::cmd::block::SetBlockText::at(0, 0, html.into());
        typed.execute_typed(ctx, op).unwrap();
        let response =
            call(&mut s, "tools/call", json!({"name":"block.text","arguments":{"slide":0,"block":0,"html":html}}));
        assert_eq!(response["result"]["isError"], false);
        assert_eq!(typed.doc().unwrap().text(), s.doc().unwrap().text());
        assert_eq!(typed.doc().unwrap().selection, s.doc().unwrap().selection);
        assert_eq!(typed.pending_requests(), s.pending_requests());
        assert_eq!(typed.doc().unwrap().history().undo.last().unwrap().label, "Edit text");
        let invalid = call(&mut s, "tools/call", json!({"name":"block.text","arguments":{"html":"x"}}));
        assert_eq!(invalid["result"]["code"], "bad_input");
        assert_eq!(s.doc().unwrap().history().undo.len(), 1);
    }
}
