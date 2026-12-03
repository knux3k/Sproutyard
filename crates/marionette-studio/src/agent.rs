//! The bridge to a coding AI (decision 0131). The studio never calls a model API: it starts a
//! coding agent program (Claude Code by default, so a subscription works) with the engine's
//! MCP server, reads what the agent prints, and lets the agent change the scene through the
//! same operations as `marionette op`.
//!
//! Ownership: [`AgentRun`] owns the child process and the receiving end of a channel. One
//! reader thread per pipe owns the pipe and the sending end; it ends when the child closes
//! the pipe (normal exit or [`AgentRun::stop`]). Nothing is shared between threads but the
//! channel, so no locks.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

/// Environment variable that replaces the default agent command. Whitespace-separated;
/// `{prompt}`, `{mcp_config}` and `{scene}` are filled in. Without `{prompt}` the request is
/// written to the agent's standard input.
pub const AGENT_ENV: &str = "MARIONETTE_STUDIO_AI";

/// Kept from the agent's error output, for the error card.
const STDERR_KEEP: usize = 4096;
/// A reply longer than this is cut (bounded memory, decision 0018 rules).
const TEXT_KEEP: usize = 16 * 1024;

/// What the agent said or did, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    /// The agent's conversation id, to continue it on the next request.
    Session(String),
    /// Text meant for the person.
    Text(String),
    /// A tool call, already in words ("Entity update #3").
    Step(String),
    /// The agent finished. `ok` false when it reported an error.
    Done { ok: bool, text: String },
    /// The process could not run or ended without a result.
    Failed(String),
}

/// One running request.
pub struct AgentRun {
    child: Option<Child>,
    rx: Receiver<AgentEvent>,
    finished: bool,
    /// Keeps a scripted run open (no end) for the "working" screenshot.
    hold: Option<Sender<AgentEvent>>,
}

impl AgentRun {
    /// Starts `cmd` and reads its output on two threads.
    pub fn start(mut cmd: Command, stdin_text: Option<String>) -> Result<Self, String> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(if stdin_text.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        let program = cmd.get_program().to_string_lossy().into_owned();
        let mut child = marionette_host::spawn(cmd).map_err(|e| {
            format!("could not start `{program}`: {e}. Install Claude Code, or set {AGENT_ENV} to another coding agent.")
        })?;
        if let (Some(text), Some(mut pipe)) = (stdin_text, child.stdin.take()) {
            // The pipe is dropped (closed) right after, so the agent sees the end of input.
            let _ = pipe.write_all(text.as_bytes());
        }
        let (tx, rx) = channel();
        let out = child.stdout.take();
        let err = child.stderr.take();
        let err_tx = tx.clone(); // second sender: each reader thread owns one
        let err_thread = std::thread::spawn(move || {
            let mut kept = Vec::new();
            if let Some(mut e) = err {
                let mut buf = [0u8; 1024];
                while let Ok(n) = e.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > STDERR_KEEP {
                        kept.drain(..kept.len() - STDERR_KEEP);
                    }
                }
            }
            String::from_utf8_lossy(&kept).trim().to_string()
        });
        std::thread::spawn(move || read_stdout(out, tx, err_thread, err_tx));
        Ok(Self {
            child: Some(child),
            rx,
            finished: false,
            hold: None,
        })
    }

    /// A run fed from a list instead of a process (tests and the screenshot demo). With
    /// `open` it never ends by itself, as if the agent were still working.
    pub fn scripted(events: Vec<AgentEvent>, open: bool) -> Self {
        let (tx, rx) = channel();
        for e in events {
            let _ = tx.send(e);
        }
        Self {
            child: None,
            rx,
            finished: false,
            hold: open.then_some(tx),
        }
    }

    /// Everything that arrived since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(e) => {
                    if matches!(e, AgentEvent::Done { .. } | AgentEvent::Failed(_)) {
                        self.finished = true;
                    }
                    out.push(e);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.finished {
                        self.finished = true;
                        out.push(AgentEvent::Done {
                            ok: true,
                            text: String::new(),
                        });
                    }
                    break;
                }
            }
        }
        if self.finished
            && let Some(c) = self.child.as_mut()
        {
            let _ = c.try_wait(); // reap so no zombie stays
        }
        out
    }

    /// Ends the agent now. Its pipes close, so the reader threads end too.
    pub fn stop(&mut self) {
        self.hold = None;
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for AgentRun {
    fn drop(&mut self) {
        // A run still going when the studio closes is ended with it (no orphans).
        if !self.finished {
            self.stop();
        }
    }
}

fn read_stdout(
    out: Option<std::process::ChildStdout>,
    tx: Sender<AgentEvent>,
    err_thread: std::thread::JoinHandle<String>,
    err_tx: Sender<AgentEvent>,
) {
    let mut done = false;
    let mut text_len = 0usize;
    if let Some(out) = out {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            for e in parse_line(&line) {
                if let AgentEvent::Text(t) = &e {
                    text_len += t.len();
                    if text_len > TEXT_KEEP {
                        continue;
                    }
                }
                done |= matches!(e, AgentEvent::Done { .. });
                if tx.send(e).is_err() {
                    return; // the studio dropped the run
                }
            }
        }
    }
    let err = err_thread.join().unwrap_or_default();
    if !done {
        let e = if err.is_empty() {
            AgentEvent::Done {
                ok: true,
                text: String::new(),
            }
        } else {
            AgentEvent::Failed(err)
        };
        let _ = err_tx.send(e);
    }
}

/// Turns one output line into events. Claude Code's `stream-json` lines are understood; any
/// other line is plain text from the agent, so simpler agents work too.
pub fn parse_line(line: &str) -> Vec<AgentEvent> {
    let line = line.trim();
    if line.is_empty() {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return vec![AgentEvent::Text(line.to_string())];
    };
    let Some(kind) = v.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    match kind {
        "system" => v
            .get("session_id")
            .and_then(Value::as_str)
            .map(|s| vec![AgentEvent::Session(s.to_string())])
            .unwrap_or_default(),
        "assistant" => {
            let content = v
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(Value::as_array);
            let mut out = Vec::new();
            for c in content.into_iter().flatten() {
                match c.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = c.get("text").and_then(Value::as_str)
                            && !t.trim().is_empty()
                        {
                            out.push(AgentEvent::Text(t.trim().to_string()));
                        }
                    }
                    Some("tool_use") => {
                        let name = c.get("name").and_then(Value::as_str).unwrap_or("tool");
                        out.push(AgentEvent::Step(step_words(name, c.get("input"))));
                    }
                    _ => {}
                }
            }
            out
        }
        "result" => {
            let ok = !v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                && v.get("subtype")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s == "success");
            let text = v
                .get("result")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            vec![AgentEvent::Done { ok, text }]
        }
        _ => Vec::new(),
    }
}

/// "mcp__marionette__entity_update" with `{"id": 3}` -> "Entity update #3".
pub fn step_words(tool: &str, input: Option<&Value>) -> String {
    let op = tool.rsplit("__").next().unwrap_or(tool);
    let mut s = crate::diff::sentence(&crate::diff::words(op));
    if let Some(id) = input.and_then(|i| i.get("id")).and_then(Value::as_u64) {
        s.push_str(&format!(" #{id}"));
    } else if let Some(t) = input
        .and_then(|i| i.get("component").or_else(|| i.get("resource")))
        .and_then(Value::as_str)
    {
        s.push_str(&format!(" ({})", crate::diff::words(t)));
    }
    s
}

/// The guidance sent with every request: small, so each turn costs few tokens.
pub fn system_note(scene: &str) -> String {
    format!(
        "You are working in a Marionette game project from Marionette Studio. The person sees the \
         scene file `{scene}` running live. Make the change they ask for with the marionette MCP \
         tools (operations), editing `{scene}` only, in as few calls as you can. Do not write \
         scene files by hand. When done, reply in one or two plain sentences that say what \
         changed; the studio shows the changed values and test results itself."
    )
}

/// The MCP config that points the agent at this engine (`marionette mcp`), written to `dir`.
pub fn write_mcp_config(dir: &Path, exe: &Path) -> Result<std::path::PathBuf, String> {
    let cfg = serde_json::json!({
        "mcpServers": {
            "marionette": {
                "command": exe.to_string_lossy(),
                "args": ["mcp", "--tools", "core", "--lean"]
            }
        }
    });
    let path = dir.join("studio-mcp.json");
    std::fs::write(&path, cfg.to_string()).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// The command for one request. `resume` continues the agent's earlier conversation.
pub fn command(
    prompt: &str,
    scene: &str,
    mcp_config: &Path,
    resume: Option<&str>,
    root: &Path,
) -> (Command, Option<String>) {
    let mcp = mcp_config.to_string_lossy().into_owned();
    let (mut cmd, stdin) = match std::env::var(AGENT_ENV) {
        Ok(template) if !template.trim().is_empty() => {
            let mut parts = template.split_whitespace();
            let program = parts.next().unwrap_or("claude");
            let mut cmd = Command::new(program);
            let mut used_prompt = false;
            for p in parts {
                used_prompt |= p.contains("{prompt}");
                cmd.arg(
                    p.replace("{prompt}", prompt)
                        .replace("{mcp_config}", &mcp)
                        .replace("{scene}", scene),
                );
            }
            let stdin = (!used_prompt).then(|| format!("{}\n\n{prompt}\n", system_note(scene)));
            (cmd, stdin)
        }
        _ => {
            let mut cmd = Command::new("claude");
            cmd.args(["-p", prompt, "--output-format", "stream-json", "--verbose"])
                .args(["--mcp-config", &mcp, "--strict-mcp-config"])
                .args(["--allowedTools", "mcp__marionette"])
                .args(["--append-system-prompt", &system_note(scene)]);
            if let Some(id) = resume {
                cmd.args(["--resume", id]);
            }
            (cmd, None)
        }
    };
    cmd.current_dir(root);
    (cmd, stdin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_json_lines_become_events() {
        assert_eq!(
            parse_line(r#"{"type":"system","subtype":"init","session_id":"abc"}"#),
            vec![AgentEvent::Session("abc".into())]
        );
        let a = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"On it."},{"type":"tool_use","name":"mcp__marionette__entity_update","input":{"id":3,"scene":"s"}}]}}"#;
        assert_eq!(
            parse_line(a),
            vec![
                AgentEvent::Text("On it.".into()),
                AgentEvent::Step("Entity update #3".into())
            ]
        );
        assert_eq!(
            parse_line(r#"{"type":"result","subtype":"success","is_error":false,"result":"Done."}"#),
            vec![AgentEvent::Done {
                ok: true,
                text: "Done.".into()
            }]
        );
        assert_eq!(
            parse_line(r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#),
            vec![AgentEvent::Done {
                ok: false,
                text: String::new()
            }]
        );
        assert_eq!(
            parse_line("plain words"),
            vec![AgentEvent::Text("plain words".into())]
        );
        assert!(parse_line(r#"{"type":"user"}"#).is_empty());
    }

    #[test]
    fn scripted_runs_end_with_done() {
        let mut r = AgentRun::scripted(vec![AgentEvent::Text("hi".into())], false);
        let ev = r.poll();
        assert_eq!(ev[0], AgentEvent::Text("hi".into()));
        assert!(matches!(ev.last(), Some(AgentEvent::Done { ok: true, .. })));
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let cmd = Command::new("marionette-studio-no-such-program");
        assert!(AgentRun::start(cmd, None).is_err());
    }
}
