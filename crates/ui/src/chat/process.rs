//! Background subprocess supervision for agent turns so waiting and reaping never block the UI.

use crate::agent::Said;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStderr, ChildStdout};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) enum Ev {
    Said(Said),
    Models(Vec<crate::gemini::Model>),
    Sending,
    Gemini(Result<(String, String), String>),
    End { ok: bool, stderr: String },
}

const CHILD_POLL: Duration = Duration::from_millis(25);
const PIPE_DRAIN_POLL: Duration = Duration::from_millis(5);
const PIPE_DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Signals the background process supervisor to kill and reap the child without
/// blocking the UI thread when a turn stops or is dropped.
pub(super) struct ProcessHandle(Option<Sender<()>>);

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            let _ = cancel.send(());
        }
    }
}

pub(super) fn reap_in_background(mut child: Child) {
    std::thread::spawn(move || {
        let _ = child.kill();
        let _ = child.wait();
    });
}

fn wait_or_cancel(child: &mut Child, cancel_rx: &Receiver<()>) -> Option<bool> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Err(_) => return Some(false),
            Ok(None) => {}
        }
        match cancel_rx.recv_timeout(CHILD_POLL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn drain_pipes_until_done(
    cancel_rx: &Receiver<()>,
    stdout_done: &JoinHandle<()>,
    stderr_done: Option<&JoinHandle<()>>,
) -> bool {
    let deadline = Instant::now() + PIPE_DRAIN_GRACE;
    loop {
        if stdout_done.is_finished() && stderr_done.is_none_or(JoinHandle::is_finished) {
            return true;
        }
        if Instant::now() >= deadline {
            return true;
        }
        match cancel_rx.recv_timeout(PIPE_DRAIN_POLL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

pub(super) fn supervise_gemini(mut child: Child) -> ProcessHandle {
    let (cancel_tx, cancel_rx) = channel();
    std::thread::spawn(move || {
        let _ = wait_or_cancel(&mut child, &cancel_rx);
    });
    ProcessHandle(Some(cancel_tx))
}

pub(super) fn supervise_stream_turn(
    mut child: Child,
    parse: fn(&Value) -> Vec<Said>,
    output: ChildStdout,
    err: Option<ChildStderr>,
    tx: Sender<Ev>,
) -> ProcessHandle {
    let (cancel_tx, cancel_rx) = channel();
    let (err_tx, err_rx) = channel();
    let stderr_done = err.map(|pipe| {
        std::thread::spawn(move || {
            for l in BufReader::new(pipe).lines().map_while(Result::ok) {
                if err_tx.send(l).is_err() {
                    break;
                }
            }
        })
    });
    let stdout_tx = tx.clone();
    let stdout_done = std::thread::spawn(move || {
        for l in BufReader::new(output).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                for event in parse(&v) {
                    if stdout_tx.send(Ev::Said(event)).is_err() {
                        return;
                    }
                }
            }
        }
    });
    std::thread::spawn(move || {
        let Some(ok) = wait_or_cancel(&mut child, &cancel_rx) else {
            return;
        };
        if !drain_pipes_until_done(&cancel_rx, &stdout_done, stderr_done.as_ref()) {
            return;
        }
        if stdout_done.is_finished() {
            let _ = stdout_done.join();
        }
        if let Some(h) = stderr_done
            && h.is_finished()
        {
            let _ = h.join();
        }
        let stderr = err_rx.try_iter().collect::<Vec<_>>().join("\n");
        let _ = tx.send(Ev::End { ok, stderr });
    });
    ProcessHandle(Some(cancel_tx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Agent;
    use crate::chat::{ActiveTurn, Chat, Line, TurnState};

    #[test]
    fn terminal_end_event_carries_exit_status_and_stderr_without_waiting() {
        let mut chat = Chat { agent: Agent::Codex, ..Default::default() };
        let (tx, rx) = channel();
        chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: None,
            rx,
            mcp: None,
            deadline: None,
            unsent: None,
            guard: None,
        }));
        tx.send(Ev::Said(Said::Text("partial".into()))).unwrap();
        tx.send(Ev::End { ok: false, stderr: "  token expired  \n".into() }).unwrap();
        assert_eq!(chat.drain_turn_events(Instant::now()), Some(Ok(false)));
        assert!(chat.log.iter().any(|l| matches!(l, Line::Assistant(m) if m == "partial")));
        assert!(chat.log.iter().any(
            |l| matches!(l, Line::Error(m) if m.contains("token expired") && m.contains("Check Codex sign-in."))
        ));

        let mut ok_chat = Chat { agent: Agent::Codex, ..Default::default() };
        let (tx, rx) = channel();
        ok_chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: None,
            rx,
            mcp: None,
            deadline: None,
            unsent: None,
            guard: None,
        }));
        tx.send(Ev::End { ok: true, stderr: "nonfatal notice".into() }).unwrap();
        assert_eq!(ok_chat.drain_turn_events(Instant::now()), Some(Ok(true)));
        assert!(ok_chat.log.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn closing_stdout_before_exit_never_blocks_ui_polling() {
        use std::process::Stdio;
        let script = r#"printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"early"}}'; exec 1>&-; sleep 0.25; echo "late failure" >&2; exit 7"#;
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let err = child.stderr.take();
        let (tx, rx) = channel();
        let process = supervise_stream_turn(child, crate::agent::codex_said, output, err, tx);
        let mut chat = Chat { agent: Agent::Codex, ..Default::default() };
        chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: Some(process),
            rx,
            mcp: None,
            deadline: None,
            unsent: None,
            guard: None,
        }));

        let start = Instant::now();
        let mut saw_early_before_exit = false;
        let mut outcome = None;
        while start.elapsed() < Duration::from_secs(5) {
            let poll_start = Instant::now();
            outcome = chat.drain_turn_events(Instant::now());
            assert!(
                poll_start.elapsed() < Duration::from_millis(50),
                "drain_turn_events blocked the UI thread for {:?}",
                poll_start.elapsed()
            );
            if outcome.is_none() && chat.log.iter().any(|l| matches!(l, Line::Assistant(m) if m == "early")) {
                saw_early_before_exit = true;
            }
            if outcome.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(saw_early_before_exit, "stdout message should arrive while the process is still exiting");
        assert_eq!(outcome, Some(Ok(false)));
        assert!(chat.log.iter().any(|l| matches!(l, Line::Error(m) if m.contains("late failure"))));
    }

    #[cfg(unix)]
    #[test]
    fn stopping_a_lingering_agent_returns_immediately_without_waiting() {
        use std::process::Stdio;
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "exec 1>&-; sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let err = child.stderr.take();
        let (tx, rx) = channel();
        let process = supervise_stream_turn(child, crate::agent::codex_said, output, err, tx);
        let mut chat = Chat { agent: Agent::Codex, ..Default::default() };
        chat.turn = TurnState::Running(Box::new(ActiveTurn {
            _process: Some(process),
            rx,
            mcp: None,
            deadline: None,
            unsent: None,
            guard: None,
        }));

        std::thread::sleep(Duration::from_millis(50));
        let stop_start = Instant::now();
        chat.stop();
        assert!(
            stop_start.elapsed() < Duration::from_millis(50),
            "chat.stop() blocked for {:?}",
            stop_start.elapsed()
        );
        assert!(!chat.is_running());
    }
}
