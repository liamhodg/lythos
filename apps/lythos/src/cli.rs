//! `lythos export` and `lythos import`: the file conversions that need no window.
//!
//! ```text
//! lythos export <deck> --html|--zip|--folder <out>
//! lythos import <zip|folder|html> --out <deck.lys>
//! lythos mcp                    the engine's commands as MCP tools over stdio
//! ```
//!
//! A PDF needs the stage to draw each shot, so it is made from File > Export in the app.

use lythos_engine::Session;
use serde_json::json;

const USAGE: &str = "usage:\n  lythos export <deck> --html|--zip|--folder <out>\n  lythos import <zip|folder|html> --out <deck.lys>\n  lythos mcp                   the commands as MCP tools over stdio\n  lythos <deck.lys>            open a deck\n(PDF export is File > Export in the app: it needs the stage to draw each shot.)";

/// Run a conversion if the command line asks for one. `None` means open the app as usual.
pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.first()?.as_str();
    if cmd == "mcp" {
        return Some(crate::cli_mcp::serve());
    }
    if !matches!(cmd, "export" | "import" | "help" | "--help" | "-h") {
        return None;
    }
    let result = match cmd {
        "export" => export(&args[1..]),
        "import" => import(&args[1..]),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(msg) => {
            println!("{msg}");
            Some(0)
        }
        Err(e) => {
            eprintln!("lythos: {e}");
            Some(if cmd == "help" || cmd == "--help" || cmd == "-h" { 0 } else { 2 })
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn open(path: &str) -> Result<Session, String> {
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).map_err(|e| e.to_string())?;
    Ok(s)
}

fn export(args: &[String]) -> Result<String, String> {
    let deck = args.first().filter(|a| !a.starts_with("--")).ok_or(USAGE)?;
    let (cmd, out) = if let Some(o) = flag(args, "--html") {
        ("export.html", o)
    } else if let Some(o) = flag(args, "--zip") {
        ("export.zip", o)
    } else if let Some(o) = flag(args, "--folder") {
        ("export.folder", o)
    } else if flag(args, "--pdf").is_some() {
        return Err("a PDF needs the stage to draw each shot: use File > Export in the app".into());
    } else {
        return Err(USAGE.into());
    };
    let mut s = open(deck)?;
    let r = s.execute(cmd, &json!({ "to": out, "confirmed": args.iter().any(|a| a == "--yes") })).map_err(|e| e.to_string())?;
    Ok(format!("wrote {}", r["to"].as_str().unwrap_or(out)))
}

fn import(args: &[String]) -> Result<String, String> {
    let src = args.first().filter(|a| !a.starts_with("--")).ok_or(USAGE)?;
    let out = flag(args, "--out").ok_or(USAGE)?;
    let mut s = open(src)?;
    s.execute("file.save_as", &json!({ "path": out })).map_err(|e| e.to_string())?;
    let n = s.doc().map(|d| d.archive.len()).unwrap_or(0);
    Ok(format!("wrote {out} ({n} members)"))
}
