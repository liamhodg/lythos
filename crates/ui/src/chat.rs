mod process;
mod sync;
mod ui;

pub(crate) use process::Ev;
pub(crate) use sync::{GUIDE, private_workspace};
pub use ui::panel;

use crate::agent::{Agent, Said, Turn, home};
use crate::app::LythosApp;
use process::{ProcessHandle, reap_in_background, supervise_gemini, supervise_stream_turn};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    User(String),
    Assistant(String),
    Tool(String),
    Note(String),
    Error(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Queued {
    pub text: String,
    pub attachments: Vec<Attachment>,
}

pub(crate) const MAX_ATTACH: u64 = 32 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 10;

struct ActiveTurn {
    _process: Option<ProcessHandle>,
    rx: Receiver<Ev>,
    mcp: Option<crate::chat_mcp::Server>,
    deadline: Option<Instant>,
    /// Restored if model selection or the connection fails before sending.
    unsent: Option<Queued>,
    /// Pi only: written by the extension that holds it to the folder.
    guard: Option<PathBuf>,
}

#[derive(Default)]
enum TurnState {
    #[default]
    Idle,
    Running(Box<ActiveTurn>),
}

#[derive(Default)]
pub struct Chat {
    pub agent: Agent,
    pub log: Vec<Line>,
    pub input: String,
    uid: Option<u64>,
    dir: Option<PathBuf>,
    baseline: HashMap<String, (u64, lythos_engine::archive::Entry)>,
    conflict: Option<String>,
    pub(crate) workspace: Option<tempfile::TempDir>,
    pub(crate) shared: HashSet<PathBuf>,
    picker: crate::gemini::Picker,
    pub(crate) audit: Option<String>,
    session_id: Option<String>,
    turn: TurnState,
    sent_back: u8,
    applied: usize,
    pub(crate) embeds: Vec<Embed>,
    answers: Vec<String>,
    pub attachments: Vec<Attachment>,
    pub queue: Vec<Queued>,
    pub(crate) panel_rect: Option<egui::Rect>,
    stick: bool,
}

pub(crate) struct Embed {
    slide: usize,
    name: String,
    /// Its source; `None` for a page the deck already holds.
    page: Option<Vec<u8>>,
    height: u32,
}

impl Chat {
    fn root(&mut self) -> std::io::Result<&Path> {
        if self.workspace.is_none() {
            self.workspace = Some(private_workspace()?);
        }
        Ok(self.workspace.as_ref().ok_or(std::io::ErrorKind::NotFound)?.path())
    }

    fn keep_attachment(&mut self, name: &str, from: &Path) -> std::io::Result<()> {
        let dir = self.root()?.join("files");
        std::fs::create_dir_all(&dir)?;
        // The copy gets a plain name: macOS screenshot names hold odd spaces (U+202F) that
        // the agent types back as ordinary ones, and then it cannot find the file.
        let safe: String = name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' })
            .collect();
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
        *self = Chat {
            uid: Some(uid),
            agent: self.agent,
            picker: std::mem::take(&mut self.picker),
            ..Default::default()
        };
    }

    pub(crate) fn uid(&self) -> Option<u64> {
        self.uid
    }

    pub fn is_running(&self) -> bool {
        matches!(self.turn, TurnState::Running(_))
    }

    fn active_turn_mut(&mut self) -> Option<&mut ActiveTurn> {
        match &mut self.turn {
            TurnState::Running(turn) => Some(turn),
            TurnState::Idle => None,
        }
    }

    pub fn set_running_for_test(&mut self) {
        let (_tx, rx) = channel();
        self.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: None,
            rx,
            mcp: None,
            deadline: None,
            unsent: None,
            guard: None,
        }));
    }

    pub(crate) fn load_agent(&mut self) {
        self.agent = Agent::load();
        self.picker.load(lythos_engine::recent::default_file().map(|p| p.with_file_name("gemini-model")));
    }

    pub(crate) fn set_agent(&mut self, agent: Agent, active_uid: Option<u64>) -> bool {
        if self.is_running() || agent == self.agent {
            return false;
        }
        self.agent = agent;
        if let Some(uid) = active_uid {
            self.reset_for(uid);
        }
        agent.save();
        true
    }

    pub(crate) fn attach_paths(&mut self, uid: u64, paths: Vec<PathBuf>) {
        if self.uid.get_or_insert(uid) != &uid {
            self.reset_for(uid);
        }
        for p in paths {
            let name = p.file_name().map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
            let Ok(meta) = std::fs::metadata(&p) else {
                self.log.push(Line::Error(format!("Could not read {name}.")));
                continue;
            };
            if !meta.is_file() {
                self.log.push(Line::Error(format!("{name} is a folder; attach files.")));
            } else if meta.len() > MAX_ATTACH {
                self.log.push(Line::Error(format!(
                    "{name} is over {} MB, too large to attach.",
                    MAX_ATTACH / 1024 / 1024
                )));
            } else if self.attachments.len() >= MAX_ATTACHMENTS {
                self.log.push(Line::Error(format!("At most {MAX_ATTACHMENTS} files go with one message.")));
                break;
            } else if let Err(e) = self.keep_attachment(&name, &p) {
                self.log.push(Line::Error(format!("Could not attach {name}: {e}")));
            }
        }
        self.stick = true;
    }

    /// Queued messages go back into the input box, unsent: after Stop, or when a reply failed.
    pub(crate) fn unqueue_to_input(&mut self) {
        for q in std::mem::take(&mut self.queue) {
            if !self.input.trim().is_empty() {
                self.input.push_str("\n\n");
            }
            self.input.push_str(&q.text);
            self.attachments.extend(q.attachments);
        }
    }

    pub(crate) fn fail_turn(&mut self, why: String) {
        if let Some(unsent) = self.active_turn_mut().and_then(|t| t.unsent.take()) {
            for f in &unsent.attachments {
                self.shared.remove(&f.path);
            }
            self.queue.insert(0, unsent);
        }
        self.stop();
        self.embeds.clear();
        self.log.push(Line::Error(why));
        self.unqueue_to_input();
    }

    pub(crate) fn drain_mcp_jobs(&mut self) -> Vec<crate::chat_mcp::Job> {
        let Some(turn) = self.active_turn_mut() else {
            return Vec::new();
        };
        let Some(m) = &turn.mcp else { return Vec::new() };
        let mut jobs = Vec::new();
        while let Ok(j) = m.rx.try_recv() {
            jobs.push(j);
        }
        jobs
    }

    pub(crate) fn check_turn_health(&self, active_uid: Option<u64>, now: Instant) -> Option<String> {
        let TurnState::Running(turn) = &self.turn else {
            return None;
        };
        if turn.deadline.is_some_and(|d| now >= d) {
            return Some("Gemini timed out.".into());
        }
        if self.agent == Agent::Gemini && self.uid.is_some() && active_uid != self.uid {
            return Some("Gemini stopped because the open deck changed.".into());
        }
        None
    }

    pub(crate) fn drain_turn_events(&mut self, now: Instant) -> Option<Result<bool, String>> {
        let events: Vec<_> = self.active_turn_mut().map(|t| t.rx.try_iter().collect()).unwrap_or_default();
        for e in events {
            self.stick = true;
            match e {
                Ev::Sending => {
                    if let Some(turn) = self.active_turn_mut() {
                        turn.unsent = None;
                        turn.deadline = Some(now + Duration::from_secs(1800));
                    }
                }
                Ev::Models(models) => self.picker.update(models),
                Ev::Said(Said::Session(id)) => self.session_id = Some(id),
                Ev::Said(Said::Text(t)) => self.log.push(Line::Assistant(t)),
                Ev::Said(Said::Tool(t)) => self.log.push(Line::Tool(t)),
                Ev::Said(Said::Error(e)) => self.log.push(Line::Error(e)),
                Ev::Said(Said::Began) => {
                    if self.active_turn_mut().is_some_and(|t| t.guard.as_ref().is_some_and(|g| !g.is_file())) {
                        return Some(Err(
                            "Pi did not load the extension that keeps it in the deck's folder.".into()
                        ));
                    }
                }
                Ev::Gemini(Err(why)) => return Some(Err(why)),
                Ev::Gemini(Ok((id, answer))) => {
                    self.session_id = Some(id);
                    self.log.push(Line::Assistant(answer));
                    return Some(Ok(true));
                }
                Ev::End { ok, stderr } => {
                    let stderr = stderr.trim();
                    if !ok && !stderr.is_empty() {
                        self.log.push(Line::Error(format!("{stderr}\nCheck {} sign-in.", self.agent.name())));
                    }
                    return Some(Ok(ok));
                }
            }
        }
        None
    }

    pub fn stop(&mut self) {
        self.turn = TurnState::Idle;
        self.audit = None;
    }
}

impl LythosApp {
    pub fn load_chat_agent(&mut self) {
        self.chat.load_agent();
    }

    fn set_chat_agent(&mut self, agent: Agent) {
        let uid = self.session.active().map(|d| d.uid);
        self.chat.set_agent(agent, uid);
    }

    fn new_chat(&mut self) {
        if let Some(uid) = self.session.active().map(|d| d.uid) {
            self.chat.reset_for(uid);
        }
    }

    pub fn chat_attach(&mut self, paths: Vec<PathBuf>) {
        let Some(uid) = self.session.active().map(|d| d.uid) else {
            return;
        };
        self.chat.attach_paths(uid, paths);
    }

    pub fn chat_attach_clipboard(&mut self) -> bool {
        let Some(png) = self.services.clipboard_image.as_mut().and_then(|f| f()) else {
            return false;
        };
        let Ok(tmp) = private_workspace() else { return false };
        let n = self.chat.attachments.len() + 1;
        let src = tmp.path().join(format!("pasted-{n}.png"));
        if std::fs::write(&src, png).is_err() {
            return false;
        }
        self.chat_attach(vec![src]);
        true
    }

    pub fn chat_send(&mut self) {
        let text = self.chat.input.trim().to_owned();
        if text.is_empty() {
            return;
        }
        if self.chat.is_running() {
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

    fn chat_unqueue(&mut self) {
        self.chat.unqueue_to_input();
    }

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

    /// For app-generated prompts, log `shown` and omit the automatic file list.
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
            .current()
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
        let mut guard = None;
        let turn = Turn {
            dir: &dir,
            read: attached
                .iter()
                .filter_map(|a| a.path.parent())
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned()))
                .collect(),
            images: attached
                .iter()
                .filter(|a| a.path.extension().and_then(|e| e.to_str()).is_some_and(crate::picture::is_extension))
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
                guard = Some(ready);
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
            Ok(c) => c,
            Err(e) => {
                self.chat.log.push(Line::Error(format!("Could not start {}: {e}", agent.name())));
                return false;
            }
        };
        let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            reap_in_background(child);
            self.chat.log.push(Line::Error("Could not connect to the chat process.".into()));
            return false;
        };
        let answers: String = self.chat.answers.drain(..).map(|a| format!("[{a}]\n")).collect();
        let mut message = format!("{context}{answers}{text}");
        if !attached.is_empty() && shown.is_none() {
            let files: Vec<String> =
                attached.iter().map(|a| format!("{} ({})", a.path.display(), a.name)).collect();
            message.push_str(&format!(
                "\n\n[User attachments. Use view_image or inspect_file to read each as data. {}]",
                files.join("; ")
            ));
        }
        let mut deadline = None;
        let mut unsent = None;
        let (tx, rx) = channel();
        let process = if agent == Agent::Gemini {
            let mut session = json!({"cwd":work, "mcpServers":[{
                "name":"lythos", "type":"http", "url":format!("http://127.0.0.1:{}/mcp",server.port),
                "headers":[{"name":"Authorization", "value":format!("Bearer {}", server.token)}]
            }]});
            if let Some(id) = turn.session {
                session["sessionId"] = json!(id);
            }
            let model = self.chat.picker.selected.clone();
            deadline = Some(Instant::now() + Duration::from_secs(90));
            if shown.is_none() && !again {
                unsent = Some(Queued { text: text.into(), attachments: attached.to_vec() });
            }
            std::thread::spawn(move || {
                let mut client =
                    crate::gemini::Client { reader: BufReader::new(output), writer: input, events: tx.clone() };
                let result = client.exchange(session, &model, &turn.images, &message);
                let _ = tx.send(Ev::Gemini(result));
            });
            supervise_gemini(child)
        } else {
            std::thread::spawn(move || {
                let _ = input.write_all(message.as_bytes());
            });
            let err = child.stderr.take();
            let parse = if agent == Agent::Pi { crate::agent::pi_said } else { crate::agent::codex_said };
            supervise_stream_turn(child, parse, output, err, tx)
        };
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
        self.chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: Some(process),
            rx,
            mcp: Some(server),
            deadline,
            unsent,
            guard,
        }));
        self.chat.stick = true;
        true
    }

    pub(crate) fn chat_poll(&mut self, ctx: &egui::Context) {
        if !self.chat.is_running() {
            return;
        }
        let now = Instant::now();
        if let Some(why) = self.chat.check_turn_health(self.session.active().map(|d| d.uid), now) {
            self.chat.fail_turn(why);
            return;
        }
        for j in self.chat.drain_mcp_jobs() {
            let r = self.mcp_call(&j.call);
            self.chat_refresh();
            let _ = j.reply.send(r);
        }
        match self.chat.drain_turn_events(now) {
            Some(Err(why)) => self.chat.fail_turn(why),
            Some(Ok(ok)) => self.chat_finish(ok),
            None => ctx.request_repaint_after(Duration::from_millis(100)),
        }
    }

    fn chat_finish(&mut self, ok: bool) {
        let followup =
            if ok && self.session.active().map(|d| d.uid) == self.chat.uid { self.chat_check() } else { None };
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

    /// `embed_page`: nothing is added yet; the user is asked in the chat.
    pub(crate) fn chat_ask_embed(&mut self, args: &Value) -> Result<String, String> {
        let slide = args.get("slide").and_then(Value::as_u64).map(|n| n as usize).ok_or("`slide` is required.")?;
        let d = self.session.active().ok_or("No deck is open.")?;
        if d.text().is_none_or(|t| slide >= t.slides.len()) {
            return Err(format!("There is no slide {slide}."));
        }
        let str_of = |k: &str| args.get(k).and_then(Value::as_str);
        let (name, page) = if let Some(member) = str_of("member") {
            if !member.ends_with(".html") || member == "index.html" || !d.archive().contains(member) {
                return Err("`member` is an .html page the deck already holds.".into());
            }
            (member.to_owned(), None)
        } else {
            let (from, page) = match (str_of("html"), str_of("path")) {
                (Some(html), _) => (str_of("name").unwrap_or("embed"), html.as_bytes().to_vec()),
                (None, Some(path)) => {
                    let p = Path::new(path);
                    let is_page = p
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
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
            let stem: String = from
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' })
                .take(40)
                .collect();
            let stem = if stem.is_empty() || stem == "index" { "embed".to_owned() } else { stem };
            (format!("{stem}.html"), Some(page))
        };
        let height = args.get("height").and_then(Value::as_u64).map_or(70, |n| n.min(90) as u32);
        self.chat.embeds.push(Embed { slide, name, page, height });
        self.chat.stick = true;
        self.ui.chat_open = true;
        Ok("The user is now being asked in the chat whether to embed it. If they say Yes the editor adds it by itself: do not wait, and do not try another way.".into())
    }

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
        self.chat.answers.push(format!(
            "The user answered the question about embedding {} on slide {}: {note}",
            e.name,
            e.slide + 1
        ));
        self.chat.log.push(Line::Note(note));
        self.chat.stick = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the signed-in Google account and a synthetic blank deck"]
    fn agy_edits_a_synthetic_slide_and_resumes() {
        let mut app =
            LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let ctx = egui::Context::default();
        let send = |app: &mut LythosApp, prompt: &str| {
            app.chat.input = prompt.into();
            app.chat_send();
            let start = Instant::now();
            while app.chat.is_running() && start.elapsed() < Duration::from_secs(150) {
                app.chat_poll(&ctx);
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(!app.chat.is_running());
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
        assert_eq!(
            app.session.active().unwrap().text().unwrap().slides[0].blocks[0].title.as_deref(),
            Some("Teal")
        );
        let id = app.chat.session_id.clone().unwrap();
        send(&mut app, "What word did I ask you to remember? Reply with just that one word.");
        assert_eq!(app.chat.session_id.as_deref(), Some(id.as_str()));
        assert!(matches!(app.chat.log.last(),Some(Line::Assistant(s)) if s.to_lowercase().contains("seafoam")));
    }

    #[test]
    fn deck_tools_stage_only_safe_edits_and_undo_reverts_them() {
        let mut app =
            LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let d = app.session.active().unwrap();
        app.chat.reset_for(d.uid);
        let folder = app.chat.unpack(d).unwrap();
        let call =
            |app: &mut LythosApp, name: &str, args: Value| app.mcp_call(&json!({"name":name,"arguments":args}));
        let list = call(&mut app, "list_deck_files", json!({}));
        assert!(list["content"][0]["text"].as_str().unwrap().contains("text.json"));
        for m in [
            "../outside.js",
            "/private/test.txt",
            ".agents/agents/a.md",
            "AGENTS.md",
            "lib/three.js",
            "picture.png",
        ] {
            assert_eq!(call(&mut app, "write_deck_file", json!({"member":m,"content":"bad"}))["isError"], true);
        }
        let patch = json!({"member":"text.json","find":"Untitled","content":"Teal"});
        assert_eq!(call(&mut app, "write_deck_file", patch.clone())["isError"], false);
        assert_eq!(call(&mut app, "write_deck_file", patch)["isError"], true);
        let text = call(&mut app, "read_deck_file", json!({"member":"text.json"}));
        assert!(text["content"][0]["text"].as_str().unwrap().contains("Teal"));
        let title = |app: &LythosApp| {
            app.session.active().unwrap().text().unwrap().slides[0].blocks[0].title.clone().unwrap()
        };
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
        let mut app =
            LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        let (tx, rx) = channel();
        app.chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: None,
            rx,
            mcp: None,
            deadline: None,
            unsent: Some(Queued { text: "draft".into(), attachments: vec![] }),
            guard: None,
        }));
        tx.send(Ev::Gemini(Err("model unavailable".into()))).unwrap();
        tx.send(Ev::Gemini(Ok(("stale".into(), "late".into())))).unwrap();
        app.chat_poll(&egui::Context::default());
        assert_eq!(app.chat.input, "draft");
        assert_eq!(app.chat.session_id, None);
        assert!(!app.chat.is_running());
        assert!(matches!(&app.chat.log[..], [Line::Error(_)]));
    }

    #[test]
    fn chat_cannot_put_uneditable_or_self_styled_words_on_a_slide() {
        let mut app =
            LythosApp::new(Box::new(crate::stage::NullStage::default()), crate::services::Services::default());
        app.run("file.new", json!({})).unwrap();
        let uid = app.session.active().unwrap().uid;
        app.chat.uid = Some(uid);
        let d = app.session.active().unwrap();
        app.chat.unpack(d).unwrap();
        let title = |app: &LythosApp| {
            app.session.active().unwrap().text().unwrap().slides[0].blocks[0].title.clone().unwrap()
        };

        let styled = "<span style=\"color:#f00\">Red</span>";
        let call = json!({ "name": "run_command", "arguments": { "command": "block.text", "params": { "target": { "slide": 0, "block": 0 }, "html": styled } } });
        assert_eq!(app.mcp_call(&call)["isError"], true);
        assert_eq!(title(&app), "Untitled");
        let call = json!({ "name": "run_command", "arguments": { "command": "archive.apply", "params": { "files": [] } } });
        assert_eq!(app.mcp_call(&call)["isError"], true);

        let folder = app.chat.dir.clone().unwrap();
        let text = std::fs::read_to_string(folder.join("text.json"))
            .unwrap()
            .replace("Untitled", "<font color=red>Red</font>");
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
        assert!(
            !String::from_utf8_lossy(&app.session.active().unwrap().archive().get("index.html").unwrap().bytes)
                .contains("stray words")
        );
        let scene = app.session.active().unwrap().archive().get("scenes/example.js").unwrap().bytes.clone();
        assert!(String::from_utf8_lossy(&scene).contains("a new animation"), "the animation is taken");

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
            String::from_utf8_lossy(&app.session.active().unwrap().archive().get("index.html").unwrap().bytes)
                .into_owned(),
        ] {
            assert!(
                page.contains("@keyframes rise") && page.contains(".h{color:#123456}"),
                "{}",
                &page[page.len().saturating_sub(300)..]
            );
        }

        let slide_html = |app: &LythosApp| {
            app.session.active().unwrap().text().unwrap().slides[0]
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
        assert!(app.session.active().unwrap().archive().contains("Route-map.html"));
        app.chat_refresh();
        let problems = app.chat_problems();
        assert!(
            problems.iter().all(|(m, _)| !m.contains("Route-map")),
            "the embedded page is not reported: {problems:?}"
        );
        app.session.execute("edit.undo", &json!({})).unwrap();
        assert!(
            slide_html(&app) == 0 && !app.session.active().unwrap().archive().contains("Route-map.html"),
            "one undo takes the page and its frame"
        );
        app.chat_refresh();
        app.mcp_call(&ask);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .build_ui_state(|ui, app: &mut LythosApp| app.ui(ui, None), app);
        h.run_steps(4);
        let yes = egui_kittest::kittest::Queryable::get_by_label(&h, "Yes").rect();
        assert!(yes.max.y < 870.0 && yes.min.x > 900.0, "the button is inside the chat pane: {yes:?}");
        egui_kittest::kittest::Queryable::get_by_label(&h, "Yes").click();
        h.run_steps(3);
        assert_eq!((h.state().chat.embeds.len(), slide_html(h.state())), (0, 1));
        let app = h.state_mut();
        let web = json!({ "name": "embed_page", "arguments": { "slide": 0 } });
        assert_eq!(app.mcp_call(&web)["isError"], true);

        app.run("block.text", json!({ "target": { "slide": 0, "block": 0 }, "html": styled })).unwrap();
        app.run("block.style", json!({ "target": { "slide": 0, "block": 0 }, "set": { "color": "#00f" } }))
            .unwrap();
        assert_eq!(title(app), "<span>Red</span>");
    }

    #[test]
    fn changing_decks_keeps_the_model_but_discards_the_session_and_attachments() {
        let mut chat = Chat {
            uid: Some(1),
            session_id: Some("old".into()),
            audit: Some("look".into()),
            ..Default::default()
        };
        chat.picker.selected = "gemini-example".into();
        chat.shared.insert("a.pdf".into());
        chat.reset_for(2);
        assert!(chat.audit.is_none() && chat.session_id.is_none() && chat.shared.is_empty());
        assert_eq!(chat.picker.selected, "gemini-example");
    }

    #[test]
    fn chat_controller_manages_attachments_turn_events_and_failure_unqueue_independently() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "hello").unwrap();
        let folder = dir.path().join("sub");
        std::fs::create_dir(&folder).unwrap();

        let mut chat = Chat::default();
        chat.attach_paths(7, vec![file.clone(), folder]);
        assert_eq!(chat.attachments.len(), 1);
        assert!(chat.log.iter().any(|l| matches!(l, Line::Error(m) if m.contains("folder"))));

        let (tx, rx) = channel();
        let t0 = Instant::now();
        chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: None,
            rx,
            mcp: None,
            deadline: Some(t0 + Duration::from_secs(10)),
            unsent: Some(Queued { text: "first".into(), attachments: vec![] }),
            guard: None,
        }));
        chat.queue.push(Queued { text: "second".into(), attachments: vec![] });

        assert!(chat.check_turn_health(Some(8), t0).is_some());
        assert!(chat.check_turn_health(Some(7), t0 + Duration::from_secs(15)).is_some());
        assert!(chat.check_turn_health(Some(7), t0).is_none());

        tx.send(Ev::Sending).unwrap();
        tx.send(Ev::Said(Said::Text("working".into()))).unwrap();
        assert!(chat.drain_turn_events(t0).is_none());
        assert!(chat.log.iter().any(|l| matches!(l, Line::Assistant(m) if m == "working")));

        chat.fail_turn("network drop".into());
        assert!(!chat.is_running());
        assert!(chat.input.contains("second"));
        assert!(chat.log.iter().any(|l| matches!(l, Line::Error(m) if m == "network drop")));
    }
}
