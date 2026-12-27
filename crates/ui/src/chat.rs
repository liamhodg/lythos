//! The chat sidebar: a chat with the user's own coding agent ([`Agent`]; Gemini by default),
//! run in a scratch folder holding the open deck's text files. When a reply is done, the files
//! that changed are put back into the deck as ordinary edits, so each can be undone.

use crate::agent::{Agent, Said, Turn, home};
use crate::app::LythosApp;
use crate::theme::{self, Tokens};
use egui::RichText;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const TEXT_EXT: [&str; 8] = ["js", "mjs", "json", "html", "css", "md", "txt", "svg"];
const MAX_FILE: usize = 1_500_000;
/// Members that are left out of the folder: large vendored code nobody edits.
const SKIP: [&str; 2] = ["lib/three.js", "three.js"];

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    User(String),
    Assistant(String),
    Tool(String),
    Note(String),
    Error(String),
}

pub(crate) enum Ev {
    Said(Said),
    Err(String),
    Models(Vec<crate::gemini::Model>),
    Sending,
    Gemini(Result<(String, String), String>),
    End,
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A file the user attached: its name and the copy the agent is told to read.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub path: PathBuf,
}

/// A message waiting its turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub text: String,
    pub attachments: Vec<Attachment>,
}

/// The largest single attachment, and how many go with one message.
pub(crate) const MAX_ATTACH: u64 = 32 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 10;

#[derive(Default)]
pub struct Chat {
    pub agent: Agent,
    /// Pi only: written by the extension that holds it to the folder.
    guard: Option<PathBuf>,
    pub log: Vec<Line>,
    pub input: String,
    /// The deck the conversation belongs to.
    uid: Option<u64>,
    dir: Option<PathBuf>,
    baseline: HashMap<String, (u64, lythos_engine::archive::Entry)>,
    conflict: Option<String>,
    pub(crate) workspace: Option<tempfile::TempDir>,
    pub(crate) shared: HashSet<PathBuf>,
    picker: crate::gemini::Picker,
    deadline: Option<Instant>,
    /// Restored if model selection or the connection fails before sending.
    unsent: Option<Queued>,
    /// Asked of the agent once, when it first says it has finished.
    pub(crate) audit: Option<String>,
    session_id: Option<String>,
    child: Option<Process>,
    rx: Option<Receiver<Ev>>,
    stderr: String,
    /// How often this reply was sent back to redo something the rules do not allow.
    sent_back: u8,
    /// File changes this reply has put into the deck so far.
    applied: usize,
    /// Pages the agent wants to embed, each waiting for the user's yes or no.
    pub(crate) embeds: Vec<Embed>,
    /// What the user answered, to be told to the agent with the next message.
    answers: Vec<String>,
    pub running: bool,
    /// Files waiting to go with the next message.
    pub attachments: Vec<Attachment>,
    /// Messages written while the agent was working, sent one at a time as it finishes.
    pub queue: Vec<Queued>,
    /// Where the panel was drawn, so a file dropped on it is an attachment.
    pub(crate) panel_rect: Option<egui::Rect>,
    stick: bool,
    mcp: Option<crate::chat_mcp::Server>,
}

/// An embedded page the user has been asked about.
pub(crate) struct Embed {
    slide: usize,
    name: String,
    /// Its source; `None` for a page the deck already holds.
    page: Option<Vec<u8>>,
    height: u32,
}

struct Proposal {
    expected: lythos_engine::EditContext,
    files: Vec<lythos_engine::cmd::file::MemberChange>,
    accepted: Vec<String>,
    refused: Vec<(String, Vec<String>)>,
}

fn safe(member: &str) -> bool {
    !member.is_empty() && Path::new(member).components().all(|c| matches!(c, Component::Normal(_)))
}

fn wanted(member: &str, len: usize) -> bool {
    safe(member)
        // No hidden files: a deck must not bring settings or hooks for the agent with it.
        && !member.split('/').any(|c| c.starts_with('.'))
        && !SKIP.contains(&member)
        && len <= MAX_FILE
        && Path::new(member).extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_EXT.contains(&e))
}

pub(crate) const GUIDE: &str = include_str!("deck_guide.md");

pub(crate) fn private_workspace() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.prefix("lythos-chat-").tempdir()
}

impl Chat {
    fn root(&mut self) -> std::io::Result<&Path> {
        if self.workspace.is_none() {
            self.workspace = Some(private_workspace()?);
        }
        Ok(self.workspace.as_ref().ok_or(std::io::ErrorKind::NotFound)?.path())
    }

    /// Copy one attached file into `dir` under a name no other attachment has.
    fn keep_attachment(&mut self, name: &str, from: &Path) -> std::io::Result<()> {
        let dir = self.root()?.join("files");
        std::fs::create_dir_all(&dir)?;
        // The copy gets a plain name: macOS screenshot names hold odd spaces (U+202F) that
        // the agent types back as ordinary ones, and then it cannot find the file.
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' }).collect();
        let (stem, ext) = match safe.rsplit_once('.') {
            Some((s, e)) if !s.is_empty() => (s.to_owned(), format!(".{e}")),
            _ => (safe.clone(), String::new()),
        };
        let mut to = dir.join(&safe);
        let mut n = 1;
        while to.exists() {
            n += 1;
            to = dir.join(format!("{stem}-{n}{ext}"));
        }
        std::fs::copy(from, &to)?;
        self.attachments.push(Attachment { name: name.to_owned(), path: to });
        Ok(())
    }

    pub(crate) fn reset_for(&mut self, uid: u64) {
        self.stop();
        *self = Chat { uid: Some(uid), agent: self.agent, picker: std::mem::take(&mut self.picker), ..Default::default() };
    }

    pub(crate) fn uid(&self) -> Option<u64> {
        self.uid
    }

    pub fn stop(&mut self) {
        self.mcp = None;
        self.rx = None;
        self.child = None;
        self.deadline = None;
        self.unsent = None;
        self.running = false;
        self.audit = None;
    }

    fn unpack(&mut self, d: &lythos_engine::DocState) -> std::io::Result<PathBuf> {
        let dir = self.root()?.join("deck");
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir(&dir)?;
        self.baseline.clear();
        for (member, e) in d.archive.iter() {
            if !wanted(member, e.bytes.len()) {
                continue;
            }
            let path = dir.join(member);
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::write(&path, &e.bytes[..])?;
            self.baseline.insert(member.to_owned(), (d.revision, e.clone()));
        }
        if self.agent != Agent::Gemini && !d.archive.contains("AGENTS.md") {
            std::fs::write(dir.join("AGENTS.md"), GUIDE)?;
        }
        self.dir = Some(dir.clone());
        Ok(dir)
    }

    pub(crate) fn deck_file(&self, op: &str, args: &Value) -> Result<String, String> {
        let dir = self.dir.as_deref().ok_or("No deck folder.")?;
        if op == "list_deck_files" {
            let mut files = Vec::new();
            walk(dir, dir, &mut files).map_err(|e| e.to_string())?;
            files.retain(|m| wanted(m, 0) && m != "AGENTS.md");
            files.sort();
            return Ok(files.join("\n"));
        }
        let member = args["member"].as_str().ok_or("Give a deck member.")?;
        if !wanted(member, 0) || member.eq_ignore_ascii_case("AGENTS.md") || member.contains(['\\', ':']) {
            return Err("Use an editable relative deck member.".into());
        }
        let path = dir.join(member);
        if path.ancestors().take_while(|p| *p != dir).any(Path::is_symlink) {
            return Err("Deck members cannot be links.".into());
        }
        let read = || std::fs::read_to_string(&path).map_err(|e| e.to_string());
        if op == "read_deck_file" {
            return read();
        }
        let content = args["content"].as_str().ok_or("Give the new content.")?;
        let next = if let Some(find) = args.get("find") {
            let needle = find.as_str().filter(|s| !s.is_empty()).ok_or("Give a nonempty search fragment.")?;
            let old = read()?;
            if old.matches(needle).count() != 1 {
                return Err("The fragment must occur exactly once. Read the file again.".into());
            }
            old.replacen(needle, content, 1)
        } else {
            content.to_owned()
        };
        if next.len() > MAX_FILE || next.contains('\0') {
            return Err("Expected a text file of at most 1.5 MB.".into());
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, next).map_err(|e| e.to_string())?;
        Ok("Staged. Check the result with a slide tool.".into())
    }

    /// Read each staged member once. A failed scan must never imply deletion.
    fn proposal(&self, d: &lythos_engine::DocState) -> Result<Proposal, String> {
        let dir = self.dir.as_deref().ok_or("No staged files.")?;
        if Some(d.uid) != self.uid {
            return Err("Switch back to the deck being edited.".into());
        }
        let mut found = Vec::new();
        walk(dir, dir, &mut found).map_err(|e| format!("Cannot scan staged files: {e}"))?;
        let mut names: std::collections::BTreeSet<_> = found.into_iter().filter(|m| wanted(m, 0) && !m.eq_ignore_ascii_case("AGENTS.md")).collect();
        let mut changes = Vec::new();
        for name in &names {
            let path = dir.join(name);
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("Cannot read {name}: {e}"))?;
            if bytes.len() > MAX_FILE || std::str::from_utf8(&bytes).is_err() {
                return Err(format!("{name} must be UTF-8 text of at most 1.5 MB."));
            }
            changes.push((name.clone(), Some(bytes)));
        }
        for name in self.baseline.keys() {
            if !names.remove(name) && !name.eq_ignore_ascii_case("AGENTS.md") {
                changes.push((name.clone(), None));
            }
        }
        let mut batch = Proposal { expected: d.context(), files: vec![], accepted: vec![], refused: vec![] };
        for (name, bytes) in changes {
            let base = self.baseline.get(&name).map(|(_, e)| e.bytes.as_ref());
            let live = d.archive.get(&name).map(|e| e.bytes.as_ref());
            let proposed = bytes.as_deref();
            if proposed == base {
                continue;
            }
            if live != base && live != proposed {
                return Err(format!(
                    "Conflict in {name}. Both versions were kept. Compare the deck with {} and retry or discard.",
                    dir.join(&name).display()
                ));
            }
            if proposed != live {
                if let Some(body) = proposed {
                    if name == "stage.json" {
                        lythos_model::StageData::parse(std::str::from_utf8(body).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                    }
                    let wrong = lythos_engine::guard::file_problems(&name, live.unwrap_or_default(), body);
                    if !wrong.is_empty() {
                        batch.refused.push((name, wrong));
                        continue;
                    }
                } else if name == "index.html" {
                    return Err("The staged deck is missing index.html.".into());
                }
                batch.files.push(lythos_engine::cmd::file::MemberChange { member: name.clone(), body: bytes });
            }
            batch.accepted.push(name);
        }
        Ok(batch)
    }
}

fn walk(root: &Path, at: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    if at.is_symlink() {
        return Err(std::io::Error::other("The staged directory cannot be a link."));
    }
    for e in std::fs::read_dir(at)? {
        let e = e?;
        let p = e.path();
        let ft = e.file_type()?;
        if ft.is_dir() {
            walk(root, &p, out)?;
        } else if ft.is_file() {
            let rel = p.strip_prefix(root).map_err(std::io::Error::other)?;
            let name = rel.to_str().ok_or_else(|| std::io::Error::other("Invalid staged filename"))?;
            out.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
        } else {
            return Err(std::io::Error::other(format!("Cannot use staged link or special file {}", p.display())));
        }
    }
    Ok(())
}

impl LythosApp {
    /// Use the agent chosen last time.
    pub fn load_chat_agent(&mut self) {
        self.chat.agent = Agent::load();
        self.chat.picker.load(lythos_engine::recent::default_file().map(|p| p.with_file_name("gemini-model")));
    }

    /// Change agent: its conversation is its own, so this starts a new one.
    fn set_chat_agent(&mut self, agent: Agent) {
        if self.chat.running || agent == self.chat.agent {
            return;
        }
        self.chat.agent = agent;
        self.new_chat();
        agent.save();
    }

    fn new_chat(&mut self) {
        if let Some(uid) = self.session.active().map(|d| d.uid) {
            self.chat.reset_for(uid);
        }
    }

    /// Attach files to the next message: each is copied next to the chat's scratch folder (never
    /// into it, so it cannot end up in the deck) and the agent is told where to read it.
    pub fn chat_attach(&mut self, paths: Vec<PathBuf>) {
        let Some(uid) = self.session.active().map(|d| d.uid) else { return };
        if self.chat.uid.get_or_insert(uid) != &uid {
            self.chat.reset_for(uid);
        }
        for p in paths {
            let name = p.file_name().map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
            let Ok(meta) = std::fs::metadata(&p) else {
                self.chat.log.push(Line::Error(format!("Could not read {name}.")));
                continue;
            };
            if !meta.is_file() {
                self.chat.log.push(Line::Error(format!("{name} is a folder; attach files.")));
            } else if meta.len() > MAX_ATTACH {
                self.chat.log.push(Line::Error(format!("{name} is over {} MB, too large to attach.", MAX_ATTACH / 1024 / 1024)));
            } else if self.chat.attachments.len() >= MAX_ATTACHMENTS {
                self.chat.log.push(Line::Error(format!("At most {MAX_ATTACHMENTS} files go with one message.")));
                break;
            } else if let Err(e) = self.chat.keep_attachment(&name, &p) {
                self.chat.log.push(Line::Error(format!("Could not attach {name}: {e}")));
            }
        }
        self.chat.stick = true;
    }

    /// A picture on the system clipboard becomes an attachment. True when there was one.
    pub fn chat_attach_clipboard(&mut self) -> bool {
        let Some(png) = self.services.clipboard_image.as_mut().and_then(|f| f()) else { return false };
        let Ok(tmp) = private_workspace() else { return false };
        let n = self.chat.attachments.len() + 1;
        let src = tmp.path().join(format!("pasted-{n}.png"));
        if std::fs::write(&src, png).is_err() {
            return false;
        }
        self.chat_attach(vec![src]);
        true
    }

    /// Send what is in the input box; while the agent is working it waits in the queue instead.
    pub fn chat_send(&mut self) {
        let text = self.chat.input.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if self.chat.running {
            let attachments = std::mem::take(&mut self.chat.attachments);
            self.chat.queue.push(Queued { text, attachments });
            self.chat.input.clear();
            return;
        }
        let attached = std::mem::take(&mut self.chat.attachments);
        if self.chat_start(&text, &attached, None) {
            self.chat.input.clear();
        } else {
            self.chat.input = text;
            self.chat.attachments = attached;
        }
    }

    /// Queued messages go back into the input box, unsent: after Stop, or when a reply failed.
    fn chat_unqueue(&mut self) {
        for q in std::mem::take(&mut self.chat.queue) {
            if !self.chat.input.trim().is_empty() {
                self.chat.input.push_str("\n\n");
            }
            self.chat.input.push_str(&q.text);
            self.chat.attachments.extend(q.attachments);
        }
    }

    /// The reply is over: send the next queued message, if the deck it was meant for is in front.
    fn chat_next(&mut self, ok: bool) {
        if self.chat.queue.is_empty() {
            return;
        }
        if !ok || self.session.active().map(|d| d.uid) != self.chat.uid {
            self.chat_unqueue();
            return;
        }
        let q = self.chat.queue.remove(0);
        if !self.chat_start(&q.text, &q.attachments, None) {
            self.chat.queue.insert(0, q);
            self.chat_unqueue();
        }
    }

    /// Start one reply. False when it could not start; the log says why.
    /// `shown` is what the log says in place of `text`, for a message Lythos wrote itself: it
    /// names its own files, so no list of them is added.
    pub(crate) fn chat_start(&mut self, text: &str, attached: &[Attachment], shown: Option<&str>) -> bool {
        self.chat_run(text, attached, shown, false)
    }

    /// `again` carries on in the same folder, with what was just written still in it.
    fn chat_run(&mut self, text: &str, attached: &[Attachment], shown: Option<&str>, again: bool) -> bool {
        if self.chat.conflict.is_some() || !self.commit_drafts() {
            return false;
        }
        let d = match self.session.synced_doc() {
            Ok(d) => d,
            Err(e) => {
                self.chat.log.push(Line::Error(e.to_string()));
                return false;
            }
        };
        let uid = d.uid;
        if self.chat.uid.get_or_insert(uid) != &uid {
            self.chat.reset_for(uid);
        }
        let agent = self.chat.agent;
        let Some(bin) = agent.find() else {
            self.chat.log.push(Line::Error(format!("{} is not installed. {}", agent.name(), agent.install())));
            return false;
        };
        let context = d
            .live
            .shots
            .get(d.live.cur)
            .map(|s| format!("[The user is looking at slide {} (shot \"{}\").]\n\n", s.card + 1, s.key))
            .unwrap_or_default();
        let prepared = match &self.chat.dir {
            Some(dir) if again => Ok(dir.clone()),
            _ => self.chat.unpack(d),
        };
        let dir = match prepared {
            Ok(p) => p,
            Err(e) => {
                self.chat.log.push(Line::Error(format!("Could not prepare the working folder: {e}")));
                return false;
            }
        };
        if !again {
            self.chat.sent_back = 0;
            self.chat.applied = 0;
        }
        self.chat.shared.extend(attached.iter().map(|a| a.path.clone()));
        let Some(server) = crate::chat_mcp::start(self.chat.shared.clone(), dir.with_file_name("web")) else {
            self.chat.log.push(Line::Error("Could not start the local Lythos tools.".into()));
            return false;
        };
        self.chat.guard = None;
        let turn = Turn {
            dir: &dir,
            read: attached.iter().filter_map(|a| a.path.parent()).map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned())).collect(),
            images: attached
                .iter()
                .filter(|a| a.path.extension().is_some_and(|e| ["png", "jpg", "jpeg", "gif", "webp"].iter().any(|x| e.eq_ignore_ascii_case(x))))
                .map(|a| a.path.clone())
                .collect(),
            session: self.chat.session_id.as_deref(),
            mcp: Some(&server),
        };
        let work = dir.with_file_name("gemini");
        let command = match agent {
            Agent::Gemini => crate::gemini::acp(&bin, &work),
            Agent::Codex => Ok(crate::agent::codex(&bin, &turn)),
            Agent::Pi => crate::agent::pi(&bin, &turn).map(|(cmd, ready)| {
                self.chat.guard = Some(ready);
                cmd
            }),
        };
        let mut cmd = match command {
            Ok(cmd) => cmd,
            Err(e) => {
                self.chat.log.push(Line::Error(format!("Could not prepare {}: {e}", agent.name())));
                return false;
            }
        };
        if agent != Agent::Gemini {
            cmd.current_dir(&dir).stderr(Stdio::piped());
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut parts: Vec<_> = std::env::split_paths(&path).collect();
            parts.extend(home().map(|h| h.join(".local/bin")));
            parts.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
            if let Ok(joined) = std::env::join_paths(parts) {
                cmd.env("PATH", joined);
            }
        }
        let mut child = match cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn() {
            Ok(c) => Process(c),
            Err(e) => {
                self.chat.log.push(Line::Error(format!("Could not start {}: {e}", agent.name())));
                return false;
            }
        };
        let (Some(mut input), Some(output)) = (child.0.stdin.take(), child.0.stdout.take()) else {
            self.chat.log.push(Line::Error("Could not connect to the chat process.".into()));
            return false;
        };
        let answers: String = self.chat.answers.drain(..).map(|a| format!("[{a}]\n")).collect();
        let mut message = format!("{context}{answers}{text}");
        if !attached.is_empty() && shown.is_none() {
            let files: Vec<String> = attached.iter().map(|a| format!("{} ({})", a.path.display(), a.name)).collect();
            message.push_str(&format!("\n\n[User attachments. Use view_image or inspect_file to read each as data. {}]", files.join("; ")));
        }
        let (tx, rx) = channel();
        if agent == Agent::Gemini {
            let mut session = json!({"cwd":work, "mcpServers":[{
                "name":"lythos", "type":"http", "url":format!("http://127.0.0.1:{}/mcp",server.port),
                "headers":[{"name":"Authorization", "value":format!("Bearer {}", server.token)}]
            }]});
            if let Some(id) = turn.session {
                session["sessionId"] = json!(id);
            }
            let model = self.chat.picker.selected.clone();
            self.chat.deadline = Some(Instant::now() + Duration::from_secs(90));
            if shown.is_none() && !again {
                self.chat.unsent = Some(Queued { text: text.into(), attachments: attached.to_vec() });
            }
            std::thread::spawn(move || {
                let mut client = crate::gemini::Client { reader: BufReader::new(output), writer: input, events: tx.clone() };
                let result = client.exchange(session, &model, &turn.images, &message);
                let _ = tx.send(Ev::Gemini(result));
            });
        } else {
            std::thread::spawn(move || {
                let _ = input.write_all(message.as_bytes());
            });
            if let Some(err) = child.0.stderr.take() {
                let errors = tx.clone();
                std::thread::spawn(move || {
                    for l in BufReader::new(err).lines().map_while(Result::ok) {
                        if errors.send(Ev::Err(l)).is_err() {
                            break;
                        }
                    }
                });
            }
            std::thread::spawn(move || {
                let parse = if agent == Agent::Pi { crate::agent::pi_said } else { crate::agent::codex_said };
                for l in BufReader::new(output).lines().map_while(Result::ok) {
                    if let Ok(v) = serde_json::from_str::<Value>(&l) {
                        for event in parse(&v) {
                            if tx.send(Ev::Said(event)).is_err() {
                                return;
                            }
                        }
                    }
                }
                let _ = tx.send(Ev::End);
            });
        }
        self.chat.mcp = Some(server);
        let shown = if let Some(s) = shown {
            s.to_owned()
        } else if attached.is_empty() {
            text.to_owned()
        } else {
            format!("{text}\n+ {}", attached.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "))
        };
        if !again {
            self.chat.log.push(Line::User(shown));
        }
        self.chat.child = Some(child);
        self.chat.rx = Some(rx);
        self.chat.stderr.clear();
        self.chat.running = true;
        self.chat.stick = true;
        true
    }

    /// Read what the process has printed; when it ends, take its changes into the deck.
    pub(crate) fn chat_poll(&mut self, ctx: &egui::Context) {
        if !self.chat.running {
            return;
        }
        if self.chat.deadline.is_some_and(|d| Instant::now() >= d) {
            self.chat_fail("Gemini timed out.".into());
            return;
        }
        if self.chat.agent == Agent::Gemini && self.chat.uid.is_some() && self.session.active().map(|d| d.uid) != self.chat.uid {
            self.chat_fail("Gemini stopped because the open deck changed.".into());
            return;
        }
        let mut jobs = Vec::new();
        if let Some(m) = &self.chat.mcp {
            while let Ok(j) = m.rx.try_recv() {
                jobs.push(j);
            }
        }
        for j in jobs {
            let r = self.mcp_call(&j.call);
            self.chat_refresh();
            let _ = j.reply.send(r);
        }
        let events: Vec<_> = self.chat.rx.iter().flat_map(|rx| rx.try_iter()).collect();
        for e in events {
            self.chat.stick = true;
            match e {
                Ev::Sending => {
                    self.chat.unsent = None;
                    self.chat.deadline = Some(Instant::now() + Duration::from_secs(1800));
                }
                Ev::Models(models) => self.chat.picker.update(models),
                Ev::Said(Said::Session(id)) => self.chat.session_id = Some(id),
                Ev::Said(Said::Text(t)) => self.chat.log.push(Line::Assistant(t)),
                Ev::Said(Said::Tool(t)) => self.chat.log.push(Line::Tool(t)),
                Ev::Said(Said::Error(e)) => self.chat.log.push(Line::Error(e)),
                Ev::Said(Said::Began) => {
                    if self.chat.guard.as_ref().is_some_and(|g| !g.is_file()) {
                        self.chat_fail("Pi did not load the extension that keeps it in the deck's folder.".into());
                        return;
                    }
                }
                Ev::Err(l) => {
                    self.chat.stderr.push_str(&l);
                    self.chat.stderr.push('\n');
                }
                Ev::Gemini(Err(why)) => {
                    self.chat_fail(why);
                    return;
                }
                Ev::Gemini(Ok((id, answer))) => {
                    self.chat.session_id = Some(id);
                    self.chat.log.push(Line::Assistant(answer));
                    self.chat_finish(true);
                    return;
                }
                Ev::End => {
                    let ok = self.chat.child.as_mut().and_then(|c| c.0.wait().ok()).is_some_and(|s| s.success());
                    if !ok && !self.chat.stderr.trim().is_empty() {
                        self.chat.log.push(Line::Error(format!("{}\nCheck {} sign-in.", self.chat.stderr.trim(), self.chat.agent.name())));
                    }
                    self.chat_finish(ok);
                    return;
                }
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn chat_fail(&mut self, why: String) {
        if let Some(unsent) = self.chat.unsent.take() {
            for f in &unsent.attachments {
                self.chat.shared.remove(&f.path);
            }
            self.chat.queue.insert(0, unsent);
        }
        self.chat.stop();
        self.chat.embeds.clear();
        self.chat.log.push(Line::Error(why));
        self.chat_unqueue();
    }

    fn chat_finish(&mut self, ok: bool) {
        let followup = if ok && self.session.active().map(|d| d.uid) == self.chat.uid { self.chat_check() } else { None };
        self.chat.stop();
        if let Some(reason) = followup {
            if !self.chat_run(&reason, &[], None, true) {
                self.chat_unqueue();
            }
            return;
        }
        if ok {
            self.chat_import();
        }
        self.chat_next(ok && self.chat.conflict.is_none());
    }

    fn chat_proposal(&mut self) -> Result<Proposal, String> {
        if self.session.active().map(|d| d.uid) != self.chat.uid {
            return Err("The open deck changed.".into());
        }
        if !self.commit_drafts() {
            return Err("Resolve the unsaved text before applying file changes.".into());
        }
        let d = self.session.synced_doc().map_err(|e| e.to_string())?;
        self.chat.proposal(d)
    }

    #[cfg(test)]
    fn chat_problems(&mut self) -> Vec<(String, Vec<String>)> {
        self.chat_proposal().map(|p| p.refused).unwrap_or_else(|e| vec![("deck".to_owned(), vec![e])])
    }

    /// Audit imported pages once, then give any agent a chance to correct rejected changes.
    fn chat_check(&mut self) -> Option<String> {
        if let Some(audit) = self.chat.audit.take() {
            return Some(audit);
        }
        let wrong: Vec<String> = self.chat_proposal().ok()?.refused.into_iter().flat_map(|(_, w)| w).collect();
        if wrong.is_empty() || self.chat.sent_back >= 3 {
            return None;
        }
        self.chat.sent_back += 1;
        Some(format!(
            "Lythos will not take these changes. Put them right in your folder, keeping the animation and moving any words into blocks or labels:\n- {}",
            wrong.join("\n- ")
        ))
    }

    /// Pre-tool flush, explicit sync and turn completion commit the same checked bytes.
    fn apply_proposal(&mut self) -> Result<(usize, Vec<String>), String> {
        let batch = self.chat_proposal()?;
        let count = batch.files.len();
        if count != 0 {
            self.end_edit();
            self.finish_edit();
            self.session
                .execute_typed(
                    batch.expected,
                    lythos_engine::Command::Archive(lythos_engine::cmd::file::ArchiveOperation::Apply {
                        files: batch.files,
                        expected: Some(batch.expected),
                    }),
                )
                .map_err(|e| e.to_string())?;
        }
        let d = self.session.doc().map_err(|e| e.to_string())?;
        for name in batch.accepted {
            if let Some(e) = d.archive.get(&name) {
                self.chat.baseline.insert(name, (d.revision, e.clone()));
            } else {
                self.chat.baseline.remove(&name);
            }
        }
        self.chat.applied += count;
        Ok((count, batch.refused.into_iter().flat_map(|(_, reasons)| reasons).collect()))
    }

    pub(crate) fn chat_sync(&mut self) -> (usize, Vec<String>) {
        match self.apply_proposal() {
            Ok((count, mut refused)) => {
                self.chat.conflict = self.refresh_files().err();
                if let Some(e) = &self.chat.conflict {
                    refused.push(e.clone());
                }
                (count, refused)
            }
            Err(e) => {
                self.chat.conflict = Some(e.clone());
                (0, vec![e])
            }
        }
    }

    pub(crate) fn chat_flush(&mut self) -> Result<(), String> {
        if self.chat.dir.is_some() {
            self.chat_sync();
            if let Some(e) = self.chat.conflict.clone() {
                return Err(e);
            }
        }
        if !self.commit_drafts() {
            return Err("Resolve the pending text edit first.".into());
        }
        self.end_edit();
        self.finish_edit();
        Ok(())
    }

    /// After a tool has changed the deck, the files the agent has not touched follow it.
    pub(crate) fn chat_refresh(&mut self) {
        if let Err(e) = self.refresh_files() {
            self.chat.conflict = Some(e);
        }
    }

    fn refresh_files(&mut self) -> Result<(), String> {
        let uid = self.chat.uid;
        let Some(dir) = self.chat.dir.clone() else { return Ok(()) };
        if !self.session.active().is_some_and(|d| Some(d.uid) == uid) {
            return Ok(());
        }
        let d = self.session.synced_doc().map_err(|e| e.to_string())?;
        let mut members: std::collections::BTreeSet<String> = self.chat.baseline.keys().cloned().collect();
        members.extend(d.archive.iter().filter(|(name, e)| wanted(name, e.bytes.len())).map(|(name, _)| name.to_owned()));
        for member in members {
            let live = d.archive.get(&member);
            if member.eq_ignore_ascii_case("AGENTS.md") || live.is_some_and(|e| !wanted(&member, e.bytes.len())) {
                continue;
            }
            let base = self.chat.baseline.get(&member).map(|(_, e)| &e.bytes);
            if base == live.map(|e| &e.bytes) {
                continue;
            }
            let path = dir.join(&member);
            if path.ancestors().take_while(|p| *p != dir).any(Path::is_symlink) || dir.is_symlink() {
                return Err(format!("Cannot refresh {member} through a link."));
            }
            let err = |e: std::io::Error| format!("Cannot refresh {member}. {e}");
            // A deletion or an independent write in scratch belongs to the agent.
            match (base, path.try_exists().map_err(err)?) {
                (Some(old), true)
                    if std::fs::metadata(&path).map_err(err)?.len() == old.len() as u64 && std::fs::read(&path).map_err(err)? == *old => {}
                (None, false) => {}
                _ => continue,
            }
            if let Some(e) = live {
                let parent = path.parent().ok_or("Missing staging directory")?;
                std::fs::create_dir_all(parent).map_err(err)?;
                // Never truncate a staged file through a hard link.
                let mut next = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
                std::io::Write::write_all(&mut next, &e.bytes).map_err(err)?;
                if base.is_none() {
                    next.persist_noclobber(&path).map_err(|e| err(e.error))?;
                } else {
                    next.persist(&path).map_err(|e| err(e.error))?;
                }
                self.chat.baseline.insert(member, (d.revision, e.clone()));
            } else {
                std::fs::remove_file(&path).map_err(err)?;
                self.chat.baseline.remove(&member);
            }
        }
        Ok(())
    }

    /// `embed_page`: nothing is added yet; the user is asked in the chat.
    pub(crate) fn chat_ask_embed(&mut self, args: &Value) -> Result<String, String> {
        let slide = args.get("slide").and_then(Value::as_u64).map(|n| n as usize).ok_or("`slide` is required.")?;
        let d = self.session.active().ok_or("No deck is open.")?;
        if d.text.as_ref().is_none_or(|t| slide >= t.slides.len()) {
            return Err(format!("There is no slide {slide}."));
        }
        let str_of = |k: &str| args.get(k).and_then(Value::as_str);
        let (name, page) = if let Some(member) = str_of("member") {
            if !member.ends_with(".html") || member == "index.html" || !d.archive.contains(member) {
                return Err("`member` is an .html page the deck already holds.".into());
            }
            (member.to_owned(), None)
        } else {
            let (from, page) = match (str_of("html"), str_of("path")) {
                (Some(html), _) => (str_of("name").unwrap_or("embed"), html.as_bytes().to_vec()),
                (None, Some(path)) => {
                    let p = Path::new(path);
                    let is_page = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
                    if !is_page || !self.chat.shared.contains(p) || p.is_symlink() {
                        return Err("`path` is an .html file the user attached.".into());
                    }
                    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
                    (str_of("name").or_else(|| p.file_stem().and_then(|s| s.to_str())).unwrap_or("embed"), bytes)
                }
                (None, None) => {
                    return Err(
                        "Give the page as `html`, an attached file as `path`, or a `member` of the deck. A web address cannot be embedded.".into()
                    );
                }
            };
            let from = from.strip_suffix(".html").unwrap_or(from);
            let stem: String = from.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' }).take(40).collect();
            let stem = if stem.is_empty() || stem == "index" { "embed".to_owned() } else { stem };
            (format!("{stem}.html"), Some(page))
        };
        let height = args.get("height").and_then(Value::as_u64).map_or(70, |n| n.min(90) as u32);
        self.chat.embeds.push(Embed { slide, name, page, height });
        self.chat.stick = true;
        self.ui.chat_open = true;
        Ok("The user is now being asked in the chat whether to embed it. If they say Yes the editor adds it by itself: do not wait, and do not try another way.".into())
    }

    /// The user's answer to the `i`th question about embedding.
    pub(crate) fn chat_answer_embed(&mut self, i: usize, yes: bool) {
        if i >= self.chat.embeds.len() || self.session.active().map(|d| d.uid) != self.chat.uid {
            return;
        }
        if yes && let Err(why) = self.chat_flush() {
            self.chat.log.push(Line::Error(why));
            return;
        }
        let e = self.chat.embeds.remove(i);
        let note = if yes {
            match lythos_engine::cmd::layout::embed_page(&mut self.session, e.slide, &e.name, e.page, e.height) {
                Ok(member) => {
                    self.chat_refresh();
                    format!("Embedded {member} on slide {}.", e.slide + 1)
                }
                Err(err) => format!("Could not embed {}: {err}", e.name),
            }
        } else {
            format!("Not embedded: {}.", e.name)
        };
        self.chat.answers.push(format!("The user answered the question about embedding {} on slide {}: {note}", e.name, e.slide + 1));
        self.chat.log.push(Line::Note(note));
        self.chat.stick = true;
    }

    /// Put the changed files back into the deck, when the reply is over.
    fn chat_import(&mut self) {
        // The reply was about one deck; if another is in front now, its files must not go there.
        if self.session.active().map(|d| d.uid) != self.chat.uid {
            self.chat.log.push(Line::Error("The open deck changed during the reply, so its file changes were not applied.".into()));
            return;
        }
        let (_, refused) = self.chat_sync();
        if !refused.is_empty() {
            self.chat.log.push(Line::Error(refused.join("\n")));
            self.chat.stick = true;
        }
        let ok = self.chat.conflict.is_none();
        // Changes made through the deck tools are not file changes, so there is nothing to say.
        let applied = std::mem::take(&mut self.chat.applied);
        let note = match (applied, ok) {
            (_, false) => "The file changes could not be applied, so they were left out.".to_owned(),
            (0, _) => return,
            (1, _) => "Applied 1 file change. Undo reverts it.".to_owned(),
            (n, _) => format!("Applied {n} file changes. Undo reverts them."),
        };
        self.chat.log.push(Line::Note(note));
        self.chat.stick = true;
    }
}

/// The text size of the conversation; smaller things are set from it.
const SIZE: f32 = 14.0;

/// One run of inline text in a reply: plain, **bold** or `code`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Span {
    Plain,
    Bold,
    Code,
}

/// Split a line into runs, marking `**bold**` and `` `code` ``. An unclosed marker stays literal.
fn spans(line: &str) -> Vec<(Span, String)> {
    let mut out: Vec<(Span, String)> = Vec::new();
    let mut plain = String::new();
    let mut rest = line;
    let flush = |plain: &mut String, out: &mut Vec<(Span, String)>| {
        if !plain.is_empty() {
            out.push((Span::Plain, std::mem::take(plain)));
        }
    };
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**")
            && let Some(end) = r.find("**").filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.push((Span::Bold, r[..end].to_owned()));
            rest = &r[end + 2..];
        } else if let Some(r) = rest.strip_prefix('`')
            && let Some(end) = r.find('`').filter(|&e| e > 0)
        {
            flush(&mut plain, &mut out);
            out.push((Span::Code, r[..end].to_owned()));
            rest = &r[end + 1..];
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut plain, &mut out);
    out
}

/// The strongest text colour of the theme, for headings and bold.
fn ink_of(tk: &Tokens) -> egui::Color32 {
    if tk.text.r() > 127 { egui::Color32::WHITE } else { egui::Color32::BLACK }
}

fn inline(ui: &mut egui::Ui, tk: &Tokens, text: &str, size: f32, colour: egui::Color32, bold_all: bool) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let ink = ink_of(tk);
    for (kind, t) in spans(text) {
        let (font, background) = match kind {
            Span::Plain if bold_all => (theme::bold(size), egui::Color32::TRANSPARENT),
            Span::Bold => (theme::bold(size), egui::Color32::TRANSPARENT),
            Span::Plain => (theme::font(size), egui::Color32::TRANSPARENT),
            Span::Code => (egui::FontId::monospace(size - 1.0), tk.text_field),
        };
        job.append(
            &t,
            0.0,
            TextFormat {
                font_id: font,
                color: if kind == Span::Bold { ink } else { colour },
                background,
                line_height: Some(size * 1.48),
                ..Default::default()
            },
        );
    }
    ui.add(egui::Label::new(job).wrap().selectable(true));
}

/// A bullet or number, on the same line height as the text beside it so the two sit level.
fn marker(ui: &mut egui::Ui, tk: &Tokens, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(theme::font(SIZE)).color(tk.text_dim).line_height(Some(SIZE * 1.48))));
}

/// A reply drawn as light markdown: headings, bullets, numbered lists, quotes, fenced code.
fn markdown(ui: &mut egui::Ui, tk: &Tokens, text: &str) {
    let ink = ink_of(tk);
    let mut fence: Option<Vec<&str>> = None;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            match fence.take() {
                Some(code) => {
                    egui::Frame::new().fill(tk.text_field).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(RichText::new(code.join("\n")).font(egui::FontId::monospace(SIZE - 2.0)).color(tk.text))
                                .wrap()
                                .selectable(true),
                        );
                    });
                    ui.add_space(4.0);
                }
                None => fence = Some(Vec::new()),
            }
            continue;
        }
        if let Some(code) = fence.as_mut() {
            code.push(line);
            continue;
        }
        let t = line.trim_end();
        let trimmed = t.trim_start();
        let indent = ((t.len() - trimmed.len()) / 2) as f32 * 12.0;
        if trimmed.is_empty() {
            ui.add_space(6.0);
        } else if let Some(h) = trimmed.strip_prefix("### ").or_else(|| trimmed.strip_prefix("## ")).or_else(|| trimmed.strip_prefix("# ")) {
            ui.add_space(2.0);
            inline(ui, tk, h, SIZE + 1.0, ink, true);
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.add_space(indent + 4.0);
                marker(ui, tk, "•");
                ui.vertical(|ui| inline(ui, tk, item, SIZE, tk.text, false));
            });
        } else if let Some((n, item)) =
            trimmed.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit()))
        {
            ui.horizontal_top(|ui| {
                ui.add_space(indent + 2.0);
                marker(ui, tk, &format!("{n}."));
                ui.vertical(|ui| inline(ui, tk, item, SIZE, tk.text, false));
            });
        } else if let Some(q) = trimmed.strip_prefix("> ") {
            ui.horizontal_top(|ui| {
                ui.add_space(4.0);
                ui.vertical(|ui| inline(ui, tk, q, SIZE, tk.text_dim, false));
            });
        } else {
            inline(ui, tk, trimmed, SIZE, tk.text, false);
        }
    }
    if let Some(code) = fence {
        ui.add(egui::Label::new(RichText::new(code.join("\n")).font(egui::FontId::monospace(SIZE - 2.0)).color(tk.text)).wrap().selectable(true));
    }
}

pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::small_button;
    ui.set_max_width(ui.available_width());
    let panel_rect = ui.max_rect();
    app.chat.panel_rect = Some(panel_rect);
    if ui.ctx().input(|i| !i.raw.hovered_files.is_empty()) {
        if app.file_pointer(ui.ctx()).is_none_or(|p| panel_rect.contains(p)) {
            ui.painter().rect_stroke(panel_rect.shrink(2.0), 6.0, egui::Stroke::new(2.0, tk.accent), egui::StrokeKind::Inside);
        }
        // No pointer events arrive during a drag; keep looking.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    ui.horizontal(|ui| {
        let mut agent = app.chat.agent;
        ui.add_enabled_ui(!app.chat.running, |ui| {
            let chosen = egui::ComboBox::from_id_salt("chat-agent")
                .selected_text(RichText::new(agent.name()).font(theme::bold(SIZE + 2.0)).color(tk.text))
                .show_ui(ui, |ui| {
                    for a in Agent::ALL {
                        ui.selectable_value(&mut agent, a, a.name());
                    }
                });
            chosen.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Chat agent"));
        });
        app.set_chat_agent(agent);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, Icon::Close, "Close", true, false).clicked() {
                app.ui.chat_open = false;
            }
            if ui.add_enabled(!app.chat.running, egui::Button::new("New chat")).clicked() {
                app.new_chat();
            }
        });
    });
    ui.add_space(6.0);
    if app.chat.agent == Agent::Gemini {
        app.chat.picker.show(ui, app.chat.running);
    }
    egui::Panel::bottom("chat-composer").resizable(false).show_separator_line(false).frame(egui::Frame::NONE).show(ui, |ui| composer(app, ui, tk));
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut last_tool = false;
        for l in &app.chat.log {
            let is_tool = matches!(l, Line::Tool(_));
            if last_tool && !is_tool {
                ui.add_space(6.0);
            }
            last_tool = is_tool;
            match l {
                Line::User(t) => {
                    egui::Frame::new().fill(tk.text_field).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(t).font(theme::font(SIZE)).color(tk.text)).wrap().selectable(true));
                    });
                }
                Line::Assistant(t) => markdown(ui, tk, t),
                Line::Tool(t) => {
                    ui.add(egui::Label::new(RichText::new(format!("· {t}")).font(theme::font(SIZE - 2.0)).color(tk.text_dim)).truncate());
                }
                Line::Note(t) => {
                    ui.add(egui::Label::new(RichText::new(t).font(theme::font(SIZE - 1.5)).color(tk.text_dim)).wrap().selectable(true));
                }
                Line::Error(t) => {
                    let red = egui::Color32::from_rgb(0xC0, 0x40, 0x30);
                    egui::Frame::new().fill(red.gamma_multiply(0.12)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(10, 6)).show(
                        ui,
                        |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(RichText::new(t).font(theme::font(SIZE - 0.5)).color(red)).wrap().selectable(true));
                        },
                    );
                }
            }
            ui.add_space(if is_tool { 2.0 } else { 12.0 });
        }
        if app.chat.running {
            let dots = ".".repeat(((ui.input(|i| i.time) * 2.5) as usize) % 4);
            ui.label(RichText::new(format!("Working{dots}")).font(theme::font(SIZE - 1.0)).color(tk.text_dim));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
    });
}

/// Attachments, queued messages and the input box.
fn composer(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::icons::Icon;
    use lythos_chrome::widgets::icon_toggle;
    ui.add_space(4.0);
    if let Some(why) = app.chat.conflict.clone() {
        ui.label(why);
        ui.horizontal(|ui| {
            if ui.button("Retry sync").clicked() {
                app.chat_import();
            }
            if ui.button("Discard staged edits").clicked() {
                app.chat.conflict = None;
                app.chat.dir = None;
                app.chat.baseline.clear();
            }
        });
    }
    let mut answer: Option<(usize, bool)> = None;
    for (i, e) in app.chat.embeds.iter().enumerate() {
        egui::Frame::new()
            .fill(tk.text_field)
            .stroke(egui::Stroke::new(1.0, tk.accent))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let ask = format!("Embed \u{201c}{}\u{201d} on slide {}?", e.name, e.slide + 1);
                ui.add(egui::Label::new(RichText::new(ask).font(theme::font(SIZE)).color(tk.text)).wrap());
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("Yes").color(tk.accent_text)).fill(tk.accent)).clicked() {
                        answer = Some((i, true));
                    }
                    if ui.button("No").clicked() {
                        answer = Some((i, false));
                    }
                });
            });
        ui.add_space(4.0);
    }
    if !app.chat.embeds.is_empty() {
        // The pane takes a frame or two to make room for a new question.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    if let Some((i, yes)) = answer {
        app.chat_answer_embed(i, yes);
    }
    let mut unqueue: Option<usize> = None;
    for (i, q) in app.chat.queue.iter().enumerate() {
        egui::Frame::new().fill(tk.text_field).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_toggle(ui, Icon::Close, &format!("Remove queued message {}", i + 1), true, false).clicked() {
                        unqueue = Some(i);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&q.text).font(theme::font(SIZE - 1.0)).color(tk.text_dim)).truncate());
                    });
                });
            });
        });
        ui.add_space(3.0);
    }
    if let Some(i) = unqueue {
        app.chat.queue.remove(i);
    }
    // Attached files wait here as chips until the message goes.
    let mut drop_at: Option<usize> = None;
    if !app.chat.attachments.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (i, a) in app.chat.attachments.iter().enumerate() {
                egui::Frame::new().fill(tk.text_field).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                    ui.label(RichText::new(&a.name).font(theme::font(SIZE - 1.0)).color(tk.text));
                    if icon_toggle(ui, Icon::Close, &format!("Remove {}", a.name), true, false).clicked() {
                        drop_at = Some(i);
                    }
                });
            }
        });
        ui.add_space(4.0);
    }
    if let Some(i) = drop_at {
        app.chat.attachments.remove(i);
    }
    let id = egui::Id::unique("chat-input");
    // Enter sends; Shift+Enter (and Alt+Enter) start a new line.
    let focused = ui.memory(|m| m.has_focus(id));
    let newline = ui.input(|i| {
        i.modifiers.shift
            || i.modifiers.alt
            || i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.shift || modifiers.alt))
    });
    let enter = focused
        && !newline
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter) || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
    let mut send_clicked = false;
    egui::Frame::new()
        .fill(tk.text_field)
        .stroke(egui::Stroke::new(1.0, if focused { tk.accent } else { tk.card_border }))
        .corner_radius(12.0)
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let r = egui::ScrollArea::vertical()
                .id_salt("chat-input-scroll")
                .max_height(150.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut app.chat.input)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(theme::font(SIZE))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .lock_focus(true),
                    )
                })
                .inner;
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Message"));
            // A picture on the clipboard pasted into the box is attached, not typed.
            if r.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::V)) {
                app.chat_attach_clipboard();
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(app.services.pick_attachments.is_some(), egui::Button::new("Attach")).clicked()
                    && let Some(pick) = app.services.pick_attachments.as_mut()
                {
                    let files = pick();
                    app.chat_attach(files);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = !app.chat.input.trim().is_empty();
                    let label = if app.chat.running { "Queue" } else { "Send" };
                    let b = egui::Button::new(RichText::new(label).color(if ready { tk.accent_text } else { tk.text_dim })).fill(if ready {
                        tk.accent
                    } else {
                        tk.control
                    });
                    send_clicked = ui.add_enabled(ready, b).clicked();
                    if app.chat.running && ui.button("Stop").clicked() {
                        app.chat.stop();
                        app.chat.embeds.clear();
                        app.chat.log.push(Line::Note("Stopped.".into()));
                        // Stopping cancels unapplied work. Previously accepted batches remain undoable.
                        app.chat_unqueue();
                    }
                });
            });
        });
    if send_clicked || (enter && !app.chat.input.trim().is_empty()) {
        app.chat_send();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_split_into_bold_and_code_runs_and_leave_stray_markers_alone() {
        let r = spans("use **bold** and `code` here, 2 ** 3 and `open");
        assert_eq!(r[1], (Span::Bold, "bold".into()));
        assert_eq!(r[3], (Span::Code, "code".into()));
        assert_eq!(r.last().unwrap().1, " here, 2 ** 3 and `open");
    }

    #[test]
    fn only_safe_text_members_are_unpacked() {
        assert!(wanted("scenes/a.js", 10));
        assert!(wanted("text.json", 10));
        assert!(!wanted("../x.js", 10));
        assert!(!wanted("/etc/x.js", 10));
        assert!(!wanted("lib/three.js", 10));
        assert!(!wanted(".lythos/thumb-0.jpg", 10));
        assert!(!wanted("fonts/a.woff2", 10));
        assert!(!wanted("big.js", MAX_FILE + 1));
    }

    #[test]
    #[ignore = "uses the signed-in Google account and a synthetic blank deck"]
    fn agy_edits_a_synthetic_slide_and_resumes() {
        let mut app = LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let ctx = egui::Context::default();
        let send = |app: &mut LythosApp, prompt: &str| {
            app.chat.input = prompt.into();
            app.chat_send();
            let start = Instant::now();
            while app.chat.running && start.elapsed() < Duration::from_secs(150) {
                app.chat_poll(&ctx);
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(!app.chat.running);
            for line in &app.chat.log {
                if let Line::Error(e) = line {
                    panic!("{e}");
                }
            }
        };
        send(
            &mut app,
            "Synthetic test. Remember seafoam. Use read_slide for slide 0 then the Lythos run_command tool with command block.text and params {\"target\":{\"slide\":0,\"block\":0},\"html\":\"Teal\"}. Reply OK. No screenshots or other work.",
        );
        assert_eq!(app.session.active().unwrap().text.as_ref().unwrap().slides[0].blocks[0].title.as_deref(), Some("Teal"));
        let id = app.chat.session_id.clone().unwrap();
        send(&mut app, "What word did I ask you to remember? Reply with just that one word.");
        assert_eq!(app.chat.session_id.as_deref(), Some(id.as_str()));
        assert!(matches!(app.chat.log.last(),Some(Line::Assistant(s)) if s.to_lowercase().contains("seafoam")));
    }

    #[test]
    fn deck_tools_stage_only_safe_edits_and_undo_reverts_them() {
        let mut app = LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let d = app.session.active().unwrap();
        app.chat.reset_for(d.uid);
        let folder = app.chat.unpack(d).unwrap();
        let call = |app: &mut LythosApp, name: &str, args: Value| app.mcp_call(&json!({"name":name,"arguments":args}));
        let list = call(&mut app, "list_deck_files", json!({}));
        assert!(list["content"][0]["text"].as_str().unwrap().contains("text.json"));
        for m in ["../outside.js", "/private/test.txt", ".agents/agents/a.md", "AGENTS.md", "lib/three.js", "picture.png"] {
            assert_eq!(call(&mut app, "write_deck_file", json!({"member":m,"content":"bad"}))["isError"], true);
        }
        let patch = json!({"member":"text.json","find":"Untitled","content":"Teal"});
        assert_eq!(call(&mut app, "write_deck_file", patch.clone())["isError"], false);
        assert_eq!(call(&mut app, "write_deck_file", patch)["isError"], true);
        let text = call(&mut app, "read_deck_file", json!({"member":"text.json"}));
        assert!(text["content"][0]["text"].as_str().unwrap().contains("Teal"));
        let title = |app: &LythosApp| app.session.active().unwrap().text.as_ref().unwrap().slides[0].blocks[0].title.clone().unwrap();
        assert_eq!(title(&app), "Untitled");
        app.chat_import();
        assert_eq!(title(&app), "Teal");
        app.session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(title(&app), "Untitled");
        app.new_chat();
        assert!(!folder.exists());
    }

    #[test]
    fn startup_failure_restores_the_message_and_drops_late_events() {
        let mut app = LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        let (tx, rx) = channel();
        app.chat.running = true;
        app.chat.rx = Some(rx);
        app.chat.unsent = Some(Queued { text: "draft".into(), attachments: vec![] });
        tx.send(Ev::Gemini(Err("model unavailable".into()))).unwrap();
        tx.send(Ev::Gemini(Ok(("stale".into(), "late".into())))).unwrap();
        app.chat_poll(&egui::Context::default());
        assert_eq!(app.chat.input, "draft");
        assert_eq!(app.chat.session_id, None);
        assert!(!app.chat.running && app.chat.rx.is_none());
        assert!(matches!(&app.chat.log[..], [Line::Error(_)]));
    }

    #[test]
    fn chat_cannot_put_uneditable_or_self_styled_words_on_a_slide() {
        let mut app = LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let uid = app.session.active().unwrap().uid;
        app.chat.uid = Some(uid);
        let d = app.session.active().unwrap();
        app.chat.unpack(d).unwrap();
        let title = |app: &LythosApp| app.session.active().unwrap().text.as_ref().unwrap().slides[0].blocks[0].title.clone().unwrap();

        // Through the editor's commands: refused, and nothing changes.
        let styled = "<span style=\"color:#f00\">Red</span>";
        let call = json!({ "name": "run_command", "arguments": { "command": "block.text", "params": { "target": { "slide": 0, "block": 0 }, "html": styled } } });
        assert_eq!(app.mcp_call(&call)["isError"], true);
        assert_eq!(title(&app), "Untitled");
        let call = json!({ "name": "run_command", "arguments": { "command": "archive.apply", "params": { "files": [] } } });
        assert_eq!(app.mcp_call(&call)["isError"], true);

        // Through its files: the final check sends it back, and what stays wrong is left out.
        let folder = app.chat.dir.clone().unwrap();
        let text = std::fs::read_to_string(folder.join("text.json")).unwrap().replace("Untitled", "<font color=red>Red</font>");
        std::fs::write(folder.join("text.json"), text).unwrap();
        let page = std::fs::read_to_string(folder.join("index.html")).unwrap() + "<div>stray words</div>";
        std::fs::write(
            folder.join("scenes/example.js"),
            std::fs::read_to_string(folder.join("scenes/example.js")).unwrap()
                + "\n// a new animation\nconst spin = (el) => el.animate([{ rotate: '0deg' }, { rotate: '360deg' }], 900);\n",
        )
        .unwrap();
        std::fs::write(folder.join("index.html"), page).unwrap();
        assert!(app.chat_check().unwrap().contains("index.html"));
        app.chat_import();
        assert_eq!(title(&app), "Untitled");
        assert!(!String::from_utf8_lossy(&app.session.active().unwrap().archive.get("index.html").unwrap().bytes).contains("stray words"));
        let scene = app.session.active().unwrap().archive.get("scenes/example.js").unwrap().bytes.clone();
        assert!(String::from_utf8_lossy(&scene).contains("a new animation"), "the animation is taken");

        // A file edit and a tool that both change the page keep both.
        let page = std::fs::read_to_string(folder.join("index.html"))
            .unwrap()
            .replace("<div>stray words</div>", "")
            .replace("</body>", "<style>@keyframes rise{from{opacity:0}}</style></body>");
        std::fs::write(folder.join("index.html"), page).unwrap();
        let call = json!({ "name": "run_command", "arguments": { "command": "design.style", "params": { "selector": ".h", "set": { "color": "#123456" } } } });
        let answer = app.mcp_call(&call);
        assert_eq!(answer["isError"], false, "{answer}");
        app.chat_refresh();
        app.chat_import();
        for page in [
            std::fs::read_to_string(folder.join("index.html")).unwrap(),
            String::from_utf8_lossy(&app.session.active().unwrap().archive.get("index.html").unwrap().bytes).into_owned(),
        ] {
            assert!(page.contains("@keyframes rise") && page.contains(".h{color:#123456}"), "{}", &page[page.len().saturating_sub(300)..]);
        }

        // A page is embedded only on the user's yes.
        let slide_html = |app: &LythosApp| {
            app.session.active().unwrap().text.as_ref().unwrap().slides[0]
                .blocks
                .iter()
                .filter(|b| b.html.as_deref().is_some_and(|h| h.contains("<iframe")))
                .count()
        };
        let ask = json!({ "name": "embed_page", "arguments": { "slide": 0, "name": "Route map", "html": "<p>map</p>" } });
        for yes in [false, true] {
            let answer = app.mcp_call(&ask);
            assert_eq!(answer["isError"], false, "{answer}");
            assert_eq!((app.chat.embeds.len(), slide_html(&app)), (1, 0));
            app.chat_answer_embed(0, yes);
            assert_eq!((app.chat.embeds.len(), slide_html(&app)), (0, usize::from(yes)));
        }
        assert!(app.session.active().unwrap().archive.contains("Route-map.html"));
        app.chat_refresh();
        let problems = app.chat_problems();
        assert!(problems.iter().all(|(m, _)| !m.contains("Route-map")), "the embedded page is not reported: {problems:?}");
        app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(slide_html(&app) == 0 && !app.session.active().unwrap().archive.contains("Route-map.html"), "one undo takes the page and its frame");
        app.chat_refresh();
        // The question is on screen with its buttons, and Yes adds the page.
        app.mcp_call(&ask);
        let mut h =
            egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
        h.run_steps(4);
        let yes = egui_kittest::kittest::Queryable::get_by_label(&h, "Yes").rect();
        assert!(yes.max.y < 870.0 && yes.min.x > 900.0, "the button is inside the chat pane: {yes:?}");
        egui_kittest::kittest::Queryable::get_by_label(&h, "Yes").click();
        h.run_steps(3);
        assert_eq!((h.state().chat.embeds.len(), slide_html(h.state())), (0, 1));
        let app = h.state_mut();
        let web = json!({ "name": "embed_page", "arguments": { "slide": 0 } });
        assert_eq!(app.mcp_call(&web)["isError"], true);

        // The editor's own colour reaches every word, inline colours included.
        app.run("block.text", json!({ "target": { "slide": 0, "block": 0 }, "html": styled })).unwrap();
        app.run("block.style", json!({ "target": { "slide": 0, "block": 0 }, "set": { "color": "#00f" } })).unwrap();
        assert_eq!(title(app), "<span>Red</span>");
    }

    #[test]
    fn changing_decks_keeps_the_model_but_discards_the_session_and_attachments() {
        let mut chat = Chat { uid: Some(1), session_id: Some("old".into()), audit: Some("look".into()), ..Default::default() };
        chat.picker.selected = "gemini-example".into();
        chat.shared.insert("a.pdf".into());
        chat.reset_for(2);
        assert!(chat.audit.is_none() && chat.session_id.is_none() && chat.shared.is_empty());
        assert_eq!(chat.picker.selected, "gemini-example");
    }
}

#[cfg(test)]
mod synchronization {
    use super::*;
    use crate::{NullStage, Services};

    fn staged() -> (LythosApp, PathBuf) {
        let mut app = LythosApp::new(Box::new(NullStage::default()), Services::default());
        app.run("file.new", json!({})).unwrap();
        let d = app.session.doc().unwrap();
        app.chat.uid = Some(d.uid);
        let dir = app.chat.unpack(d).unwrap();
        (app, dir)
    }

    #[test]
    fn refusing_sidebar_markup_preserves_the_authors_redo_and_pending_effects() {
        let (mut app, _) = staged();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Author"})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        let before = app.session.doc().unwrap().clone();
        let journal = app.session.journal.len();
        let requests = app.session.pending_requests().to_vec();
        let response = app.mcp_call(&json!({"name":"run_command","arguments":{"command":"block.text",
            "params":{"slide":0,"block":0,"html":"<span style='color:red'>Agent</span>"}}}));
        assert_eq!(response["isError"], true, "{response}");
        let d = app.session.doc().unwrap();
        assert_eq!(d.text, before.text);
        assert_eq!(d.selection, before.selection);
        assert_eq!(d.context(), before.context());
        assert_eq!(d.history.undo.len(), before.history.undo.len());
        assert_eq!(d.history.redo.len(), 1);
        assert_eq!(app.session.journal.len(), journal);
        assert_eq!(app.session.pending_requests(), requests);
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.session.block(0, 0).unwrap().title.as_deref(), Some("Author"));
    }

    #[test]
    fn untouched_scratch_follows_manual_add_remove_and_undo() {
        let (mut app, dir) = staged();
        app.run("archive.add", json!({"member":"manual.txt","base64":"YWJj"})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        let path = dir.join("manual.txt");
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert!(!path.exists());
        assert!(!app.chat.baseline.contains_key("manual.txt"));
        app.run("edit.redo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
    }

    #[test]
    fn conflicting_changes_never_partially_apply_and_retry_is_one_step() {
        let (mut app, dir) = staged();
        let path = dir.join("text.json");
        let base = std::fs::read_to_string(&path).unwrap();
        let proposal = base.replace("Untitled", "Agent");
        std::fs::write(&path, &proposal).unwrap();
        std::fs::write(dir.join("added.txt"), "independent").unwrap();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
        assert!(app.chat_flush().unwrap_err().contains("Conflict in text.json"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), proposal);
        let d = app.session.doc().unwrap();
        assert_eq!(d.block(0, 0).unwrap().title.as_deref(), Some("Manual"));
        assert!(!d.archive.contains("added.txt"));
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(app.chat_sync(), (2, vec![]));
        assert_eq!(app.chat_sync(), (0, vec![]));
        app.run("edit.undo", json!({})).unwrap();
        let d = app.session.doc().unwrap();
        assert!(!d.archive.contains("added.txt"));
        assert_eq!(d.block(0, 0).unwrap().title.as_deref(), Some("Untitled"));
    }

    #[test]
    fn deletes_creations_wrong_tab_and_failed_scans_do_not_overwrite_the_deck() {
        for member in ["text.json", "new.txt"] {
            let (mut app, dir) = staged();
            if member == "text.json" {
                std::fs::remove_file(dir.join(member)).unwrap();
                app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
            } else {
                std::fs::write(dir.join(member), "Agent").unwrap();
                app.run("archive.add", json!({"member":member})).unwrap();
            }
            let before = app.session.doc().unwrap().context();
            assert!(app.chat_flush().is_err());
            std::fs::rename(&dir, dir.with_file_name("away")).unwrap();
            assert!(app.chat_flush().unwrap_err().contains("scan"));
            assert_eq!(app.session.doc().unwrap().context(), before);
            app.run("file.new", json!({})).unwrap();
            assert!(app.chat_flush().is_err());
            assert!(!app.session.doc().unwrap().is_dirty());
        }
    }

    #[test]
    fn independent_files_and_identical_changes_converge_without_extra_history() {
        let (mut app, dir) = staged();
        app.run("block.text", json!({"slide":0,"block":0,"html":"Manual"})).unwrap();
        std::fs::write(dir.join("new.txt"), "a").unwrap();
        assert_eq!(app.chat_sync(), (1, vec![]));
        assert!(std::fs::read_to_string(dir.join("text.json")).unwrap().contains("Manual"));
        app.run("archive.replace", json!({"member":"new.txt","base64":"Yg=="})).unwrap();
        std::fs::write(dir.join("new.txt"), "b").unwrap();
        let before = app.session.doc().unwrap().context();
        assert_eq!(app.chat_sync(), (0, vec![]));
        assert_eq!(app.session.doc().unwrap().context(), before);
    }

    #[test]
    fn framing_matches_origin_lens_request_and_page() {
        let (mut app, _) = staged();
        let ctx = egui::Context::default();
        app.logic(&ctx);
        let uid = app.session.doc().unwrap().uid;
        app.session.stage_ready(
            uid,
            vec![lythos_engine::ShotInfo { key: "intro".into(), show: vec!["studio".into()], ..Default::default() }],
            3,
            vec![],
        );
        app.run("camera.path", json!({"keys":[{"t":0,"pos":[0,0,50],"target":[0,0,0]}],"fov":20,"shiftY":0.2})).unwrap();
        app.frame_subject();
        let old = app.scene.next;
        let ask = app.mcp_call(&json!({"name":"_frame_ask","arguments":{}}));
        let id = ask["frameId"].as_u64().unwrap();
        let apply = json!({"name":"_frame_apply","arguments":{"frameId":id,"shift":0,"push":0,"dir":[0,0,1]}});
        let revision = app.session.doc().unwrap().revision;
        app.on_cam_framed(id, vec![([0.0; 3], 1.0)]);
        app.on_cam_framed(old, vec![([42.0; 3], 1.0)]);
        assert_eq!(app.mcp_call(&apply)["isError"], false);
        assert_eq!(app.mcp_call(&apply)["isError"], true);
        let d = app.session.doc().unwrap();
        assert_eq!(d.revision, revision + 1);
        let shot = &d.stage.as_ref().unwrap().shots.as_ref().unwrap()["intro"];
        let cam = shot.cam.as_ref().unwrap();
        assert_eq!(cam.fov, Some(20.0));
        assert_eq!(shot.shift_y, Some(0.0));
        let z = cam.keys.as_ref().unwrap()[0].pos[2];
        assert!((1.0 / (z * 10.0_f64.to_radians().tan()) - 0.818).abs() < 0.001);
        app.frame_subject();
        let late = app.scene.next;
        app.run("file.new", json!({})).unwrap();
        app.logic(&ctx);
        app.on_cam_framed(late, vec![([1.0; 3], 1.0)]);
        assert!(!app.session.doc().unwrap().is_dirty());
    }
}
