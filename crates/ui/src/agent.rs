//! The coding agents the chat can run: Gemini via agy, Codex and Pi. Each is the user's own
//! installed command, confined to the deck's working folder, with Lythos's tools over MCP.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Agent {
    #[default]
    Gemini,
    Codex,
    Pi,
}

/// Where the Pi extension finds Lythos.
const PI_GUARD: &str = include_str!("pi_guard.js");

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Gemini, Agent::Codex, Agent::Pi];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Gemini => "Gemini",
            Agent::Codex => "Codex",
            Agent::Pi => "Pi",
        }
    }

    fn command_name(self) -> &'static str {
        match self {
            Agent::Gemini => "agy",
            Agent::Codex => "codex",
            Agent::Pi => "pi",
        }
    }

    pub(crate) fn install(self) -> &'static str {
        match self {
            Agent::Gemini if cfg!(target_os = "macos") => "Install or update Gemini.app and sign in to agy.",
            Agent::Gemini => "Install the Antigravity CLI (agy) and sign in.",
            Agent::Codex => "See https://github.com/openai/codex",
            Agent::Pi => "See https://pi.dev",
        }
    }

    /// The program: where its installer puts it, then the usual places.
    pub(crate) fn find(self) -> Option<PathBuf> {
        let exe: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
        let mut dirs = Vec::new();
        if self == Agent::Gemini && cfg!(target_os = "macos") {
            const HELPER: &str = "Applications/Gemini.app/Contents/Helpers";
            dirs.push(Path::new("/").join(HELPER));
            if let Some(h) = home() {
                dirs.push(h.join(HELPER));
            }
        }
        if let Some(h) = home() {
            dirs.push(h.join(".local/bin"));
        }
        dirs.push("/opt/homebrew/bin".into());
        dirs.push("/usr/local/bin".into());
        dirs.push("/usr/bin".into());
        if let Some(p) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&p));
        }
        let name = self.command_name();
        dirs.iter().flat_map(|d| exe.iter().map(move |e| d.join(format!("{name}{e}")))).find(|p| {
            if !p.is_absolute() || !p.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                p.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            true
        })
    }

    /// The agent chosen last time.
    pub(crate) fn load() -> Self {
        let said = choice_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Self::ALL.into_iter().find(|a| a.command_name() == said.trim()).unwrap_or_default()
    }

    pub(crate) fn save(self) {
        if let Some(f) = choice_file() {
            if let Some(dir) = f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(f, self.command_name());
        }
    }
}

fn choice_file() -> Option<PathBuf> {
    lythos_engine::recent::default_file().map(|f| f.with_file_name("chat-agent"))
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// The user's model and effort from Codex's own settings. The rest of that file (other MCP
/// servers, plugins, hooks) is left out of the chat.
fn codex_model(config: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in config.lines().map(str::trim).take_while(|l| !l.starts_with('[')) {
        if let Some((k, v)) = line.split_once('=')
            && matches!(k.trim(), "model" | "model_reasoning_effort")
        {
            out.extend(["-c".to_owned(), format!("{}={}", k.trim(), v.trim())]);
        }
    }
    out
}

/// What Codex's sandbox must read to start Codex again as its helper: the folder the program is
/// in, and the installer's folder of programs. Not the rest of `~/.codex`.
fn program_folders(bin: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = bin.parent().filter(|_| bin.is_absolute()).map(Path::to_owned).into_iter().collect();
    out.extend(home().map(|h| h.join(".codex/packages")).filter(|p| p.is_dir()));
    out
}

/// A TOML string.
fn quoted(s: &str) -> String {
    Value::from(s).to_string()
}

/// What one reply needs.
pub(crate) struct Turn<'a> {
    /// The deck's working folder.
    pub dir: &'a Path,
    /// Folders holding attached files, which may be read.
    pub read: Vec<PathBuf>,
    pub images: Vec<PathBuf>,
    pub session: Option<&'a str>,
    pub mcp: Option<&'a crate::chat_mcp::Server>,
}

/// `codex exec`: reads and writes are limited by a permission profile, with no network.
pub(crate) fn codex(bin: &Path, t: &Turn) -> Command {
    // Codex starts itself again inside the sandbox, which cannot follow the installer's link.
    // (On Windows the resolved form of a path is one that programs cannot be started by.)
    let real = if cfg!(windows) { None } else { bin.canonicalize().ok() };
    let bin = real.as_deref().unwrap_or(bin);
    let mut cmd = Command::new(bin);
    cmd.arg("exec");
    if let Some(id) = t.session {
        cmd.args(["resume", id]);
    }
    cmd.args(["--json", "--ignore-user-config", "--ignore-rules", "--skip-git-repo-check"]);
    let mut fs = vec![r#"":minimal"="read""#.to_owned(), r#"":workspace_roots"={"."="write"}"#.to_owned()];
    fs.extend(t.read.iter().cloned().chain(program_folders(bin)).map(|p| format!("{}=\"read\"", quoted(&p.to_string_lossy()))));
    let mut set = vec![
        r#"approval_policy="never""#.to_owned(),
        r#"default_permissions="lythos""#.to_owned(),
        format!("permissions.lythos.filesystem={{{}}}", fs.join(",")),
    ];
    if let Some(m) = t.mcp {
        set.push(format!("mcp_servers.lythos.url=\"http://127.0.0.1:{}/mcp\"", m.port));
        set.push(r#"mcp_servers.lythos.bearer_token_env_var="LYTHOS_MCP_TOKEN""#.to_owned());
        set.push(r#"mcp_servers.lythos.default_tools_approval_mode="approve""#.to_owned());
        set.push("mcp_servers.lythos.tool_timeout_sec=120".to_owned());
        cmd.env("LYTHOS_MCP_TOKEN", &m.token);
    }
    for s in &set {
        cmd.args(["-c", s]);
    }
    if let Some(config) = home().and_then(|h| std::fs::read_to_string(h.join(".codex/config.toml")).ok()) {
        cmd.args(codex_model(&config));
    }
    for f in ["apps", "plugins", "computer_use", "browser_use", "image_generation", "hooks"] {
        cmd.args(["--disable", f]);
    }
    for i in &t.images {
        cmd.arg(format!("--image={}", i.display()));
    }
    // The message comes on standard input.
    cmd.arg("-");
    cmd
}

/// `pi` in JSON mode. Pi has no sandbox of its own, so it gets no shell, and an extension
/// refuses file tools outside the deck's folder. Returns the file the extension writes once it
/// is in place; without it the reply is stopped.
pub(crate) fn pi(bin: &Path, t: &Turn) -> std::io::Result<(Command, PathBuf)> {
    let own = PathBuf::from(format!("{}-pi", t.dir.display()));
    std::fs::create_dir_all(&own)?;
    let guard = own.join("guard.js");
    std::fs::write(&guard, PI_GUARD)?;
    let ready = own.join("ready");
    let _ = std::fs::remove_file(&ready);
    let mut cmd = Command::new(bin);
    cmd.args(["--mode", "json", "-ne", "--no-approve", "--no-skills", "-e", "builtin:mcp", "-e"])
        .arg(&guard)
        // Pi offers a server's tools only when they are named here. Naming them also leaves out
        // the tools of the user's other MCP servers.
        .args(["--tools", "read,edit,write,grep,find,ls,mcp__lythos__*", "--session-dir"])
        .arg(own.join("sessions"));
    if let Some(id) = t.session {
        cmd.args(["--session", id]);
    }
    for i in &t.images {
        cmd.arg(format!("@{}", i.display()));
    }
    let mut url = String::new();
    if let Some(m) = t.mcp {
        url = format!("http://127.0.0.1:{}/mcp", m.port);
        cmd.env("LYTHOS_MCP_TOKEN", &m.token);
    }
    cmd.env("LYTHOS_GUARD", json!({ "url": url, "write": t.dir, "read": t.read, "ready": ready }).to_string());
    Ok((cmd, ready))
}

/// One thing an agent printed, in the chat's terms.
#[derive(Debug, PartialEq)]
pub(crate) enum Said {
    Session(String),
    Text(String),
    Tool(String),
    Error(String),
    /// The agent is about to work; its extensions are loaded by now.
    Began,
}

pub(crate) fn codex_said(v: &Value) -> Vec<Said> {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str);
    match (s("/type"), s("/item/type")) {
        (Some("thread.started"), _) => s("/thread_id").map(|i| Said::Session(i.to_owned())).into_iter().collect(),
        (Some("item.completed"), Some("agent_message")) => s("/item/text").map(|t| Said::Text(t.trim().to_owned())).into_iter().collect(),
        (Some("item.started"), Some("command_execution")) => vec![Said::Tool("shell".into())],
        (Some("item.started"), Some("mcp_tool_call")) => {
            vec![Said::Tool(format!("{} {}", s("/item/server").unwrap_or("mcp"), s("/item/tool").unwrap_or("tool")))]
        }
        (Some("item.completed"), Some("file_change")) => v
            .pointer("/item/changes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("path").and_then(Value::as_str))
            .map(|p| Said::Tool(format!("edit {}", p.rsplit(['/', '\\']).next().unwrap_or(p))))
            .collect(),
        (Some("turn.failed"), _) => vec![Said::Error(s("/error/message").unwrap_or("Codex stopped with an error.").to_owned())],
        _ => Vec::new(),
    }
}

pub(crate) fn pi_said(v: &Value) -> Vec<Said> {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str);
    match s("/type") {
        Some("session") => s("/id").map(|i| Said::Session(i.to_owned())).into_iter().collect(),
        Some("agent_start") => vec![Said::Began],
        Some("tool_execution_start") => {
            let name = s("/toolName").unwrap_or("tool");
            let file = s("/args/path").map(|p| format!(" {}", p.rsplit(['/', '\\']).next().unwrap_or(p))).unwrap_or_default();
            vec![Said::Tool(format!("{name}{file}"))]
        }
        Some("message_end") if s("/message/role") == Some("assistant") => {
            let mut out: Vec<Said> = v
                .pointer("/message/content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|c| c["type"] == "text")
                .filter_map(|c| c["text"].as_str().map(str::trim).filter(|t| !t.is_empty()))
                .map(|t| Said::Text(t.to_owned()))
                .collect();
            if s("/message/stopReason") == Some("error") {
                out.push(Said::Error(s("/message/errorMessage").unwrap_or("Pi stopped with an error.").to_owned()));
            }
            out
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_is_confined_to_the_folder_and_takes_only_the_model_from_its_settings() {
        let t = Turn { dir: Path::new("/t/deck"), read: vec!["/t/files".into()], images: Vec::new(), session: Some("abc"), mcp: None };
        let args: Vec<String> = codex(Path::new("codex"), &t).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let all = args.join(" ");
        assert!(all.starts_with("exec resume abc --json --ignore-user-config"));
        assert!(all.contains(r#"permissions.lythos.filesystem={":minimal"="read",":workspace_roots"={"."="write"},"/t/files"="read""#));
        assert!(!all.contains("danger"));
        let config = "model = \"m\"\nnotify = [\"x\"]\n[mcp_servers.other]\nmodel = \"no\"\n";
        assert_eq!(codex_model(config), ["-c", "model=\"m\""]);
    }

    #[test]
    fn each_agent_s_events_become_chat_lines() {
        let c = |v| codex_said(&v);
        assert_eq!(c(json!({"type":"thread.started","thread_id":"t1"})), [Said::Session("t1".into())]);
        assert_eq!(c(json!({"type":"item.completed","item":{"type":"agent_message","text":" ok "}})), [Said::Text("ok".into())]);
        assert_eq!(c(json!({"type":"turn.failed","error":{"message":"no"}})), [Said::Error("no".into())]);
        let p = pi_said(
            &json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"hi"}],"stopReason":"stop"}}),
        );
        assert_eq!(p, [Said::Text("hi".into())]);
        assert_eq!(pi_said(&json!({"type":"tool_execution_start","toolName":"read","args":{"path":"/a/b.js"}})), [Said::Tool("read b.js".into())]);
    }
}
