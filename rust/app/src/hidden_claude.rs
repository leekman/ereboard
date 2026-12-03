//! Port of `src/main/hiddenClaude.ts`: run a HIDDEN interactive claude session (an
//! ephemeral PTY, never in the `PtyManager`, never shown) and return the assistant's
//! final text, read from the session transcript.
//!
//! API publique :
//! - `HiddenClaudeOptions`, `HiddenClaudeResult` (`{ ok, text?, error? }`)
//! - `CancelToken` (the original's `AbortSignal`)
//! - `hidden_claude_args(opts, add_dirs) -> Vec<String>`
//! - `extract_last_assistant_text(cwd, spawned_at, session_id) -> Option<String>`
//! - `run_hidden_claude(prompt, opts) -> HiddenClaudeResult` (BLOCKING: up to
//!   `timeout_ms`; the orchestration calls it through `spawn_blocking`)
//!
//! Lifecycle: spawn → boot-quiet detect → bracketed-paste prompt + `\r` → idle-settle →
//! transcript JSONL extract → kill (+ process-group sweep).

use crate::fs::expand_tilde;
use crate::path_util::{basename, join};
use crate::proc_kill::{KILL_GRACE_MS, ensure_killed};
use crate::shell_env::{resolve_command, user_shell_path};
use crate::transcript::project_dir;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// ms of PTY silence that signals the TUI is ready for input (boot complete).
const BOOT_QUIET_MS: u64 = 1500;

/// The original's `AbortSignal`: `cancel()` makes a running session finish with
/// `{ ok: false, error: 'cancelled' }`.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, Default)]
pub struct HiddenClaudeOptions {
    pub model: String,
    pub cwd: String,
    /// Base claude command/binary. Defaults to `claude`.
    pub command: Option<String>,
    /// Defaults to `["Edit", "Write", "NotebookEdit"]`.
    pub disallowed_tools: Option<Vec<String>>,
    pub add_dirs: Option<Vec<String>>,
    /// Default 7000.
    pub boot_cap_ms: Option<u64>,
    /// Default 3500.
    pub idle_ms: Option<u64>,
    /// Default 180000.
    pub timeout_ms: Option<u64>,
    pub env: Option<HashMap<String, String>>,
    pub signal: Option<CancelToken>,
    /// Pins the session id (`--session-id <uuid>`).
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HiddenClaudeResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl HiddenClaudeResult {
    fn err(e: impl Into<String>) -> Self {
        Self {
            ok: false,
            text: None,
            error: Some(e.into()),
        }
    }
}

/// CLI args for a hidden session.
pub fn hidden_claude_args(opts: &HiddenClaudeOptions, add_dirs: &[String]) -> Vec<String> {
    let disallowed = opts
        .disallowed_tools
        .clone()
        .unwrap_or_else(|| vec!["Edit".into(), "Write".into(), "NotebookEdit".into()]);
    let mut args: Vec<String> = vec![
        "--model".into(),
        opts.model.clone(),
        "--permission-mode".into(),
        "bypassPermissions".into(),
        "--disallowedTools".into(),
    ];
    args.extend(disallowed);
    for d in add_dirs {
        args.push("--add-dir".into());
        args.push(d.clone());
    }
    if let Some(s) = opts.session_id.as_ref().filter(|s| !s.is_empty()) {
        args.push("--session-id".into());
        args.push(s.clone());
    }
    args
}

fn mtime_ms(p: &str) -> Option<f64> {
    let m = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(m.duration_since(UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

/// The last assistant text block of the transcript written at or after `spawned_at`
/// (epoch ms). With `session_id`, only that session's transcript is read.
pub fn extract_last_assistant_text(
    cwd: &str,
    spawned_at: i64,
    session_id: Option<&str>,
) -> Option<String> {
    extract_from_dir(&project_dir(cwd), spawned_at, session_id)
}

fn extract_from_dir(dir: &str, spawned_at: i64, session_id: Option<&str>) -> Option<String> {
    if !Path::new(dir).exists() {
        return None;
    }
    let mut candidates: Vec<(String, f64)> = Vec::new();
    if let Some(sid) = session_id.filter(|s| !s.is_empty()) {
        let f = format!("{sid}.jsonl");
        if basename(&f) != f || !Path::new(&join(&[dir, f.as_str()])).exists() {
            return None;
        }
        candidates.push((f, 0.0));
    } else {
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let f = entry.file_name().to_string_lossy().into_owned();
            if !f.ends_with(".jsonl") {
                continue;
            }
            if let Some(m) = mtime_ms(&join(&[dir, f.as_str()]))
                && m >= (spawned_at - 5000) as f64
            {
                candidates.push((f, m));
            }
        }
    }
    candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (f, _) = candidates.first()?;
    let raw = std::fs::read(join(&[dir, f.as_str()])).ok()?;
    let text = String::from_utf8_lossy(&raw);
    for line in text.split('\n').rev() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(t) else {
            continue;
        };
        // Original bug kept: `rec.type` on a `null` line throws, the outer catch
        // gives up on the whole transcript.
        if rec.is_null() {
            return None;
        }
        if rec.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(content) = rec
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for block in content.iter().rev() {
            if block.is_null() {
                return None;
            }
            if block.get("type").and_then(Value::as_str) == Some("text")
                && let Some(txt) = block.get("text").and_then(Value::as_str)
                && !txt.trim().is_empty()
            {
                return Some(txt.trim().to_string());
            }
        }
    }
    None
}

enum Ev {
    Data,
    Exit,
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Run a hidden claude session and return its final assistant text. Blocking.
pub fn run_hidden_claude(prompt: &str, opts: HiddenClaudeOptions) -> HiddenClaudeResult {
    if prompt.trim().is_empty() {
        return HiddenClaudeResult::err("empty prompt");
    }
    let cwd = if opts.cwd.is_empty() {
        opts.cwd.clone()
    } else {
        expand_tilde(&opts.cwd)
    };
    if cwd.is_empty() || !Path::new(&cwd).exists() {
        return HiddenClaudeResult::err(format!("cwd does not exist: {}", opts.cwd));
    }
    let opts = HiddenClaudeOptions {
        cwd: cwd.clone(),
        ..opts
    };
    let binary = opts
        .command
        .as_deref()
        .filter(|c| !c.is_empty())
        .unwrap_or("claude")
        .split_whitespace()
        .next()
        .unwrap_or("claude")
        .to_string();
    let exe = resolve_command(&binary);
    let add_dirs: Vec<String> = opts
        .add_dirs
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| !d.is_empty() && Path::new(d).exists())
        .collect();
    let args = hidden_claude_args(&opts, &add_dirs);
    let boot_cap = Duration::from_millis(opts.boot_cap_ms.unwrap_or(7000));
    let idle = Duration::from_millis(opts.idle_ms.unwrap_or(3500));
    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(180_000));
    let cancelled = || opts.signal.as_ref().is_some_and(CancelToken::is_cancelled);

    if cancelled() {
        return HiddenClaudeResult::err("cancelled");
    }
    let spawned_at = now_epoch_ms();
    let lower = exe.to_lowercase();
    let win_wrap = cfg!(windows) && !(lower.ends_with(".exe") || lower.ends_with(".com"));
    let (spawn_file, spawn_args) = if win_wrap {
        let mut a = vec!["/c".to_string(), exe.clone()];
        a.extend(args);
        (
            std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into()),
            a,
        )
    } else {
        (exe.clone(), args)
    };

    let pair = match native_pty_system().openpty(PtySize {
        rows: 50,
        cols: 220,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => return HiddenClaudeResult::err(e.to_string()),
    };
    let mut cmd = CommandBuilder::new(&spawn_file);
    cmd.args(&spawn_args);
    cmd.cwd(&cwd);
    // `{ ...process.env, PATH, ...opts.env }`: the builder starts from the process env,
    // minus the parent Claude session's identity. Launched from inside a Claude Code
    // session, CLAUDE_CODE_CHILD_SESSION would turn transcript saving off and the
    // answer (read from the transcript) would be lost.
    for (k, _) in std::env::vars() {
        if crate::pty_env::is_parent_claude_marker(&k) {
            cmd.env_remove(k);
        }
    }
    cmd.env("PATH", user_shell_path());
    for (k, v) in opts.env.clone().unwrap_or_default() {
        cmd.env(k, v);
    }
    // node-pty (unix) forces `PWD = cwd` and `TERM = opt.name` last.
    if cfg!(unix) {
        cmd.env("PWD", &cwd);
        cmd.env("TERM", "xterm-color");
    }
    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => return HiddenClaudeResult::err(e.to_string()),
    };
    drop(pair.slave);
    let pid = child.process_id().map(|p| p as i32);
    let mut killer = child.clone_killer();
    let (mut reader, mut writer) = match (pair.master.try_clone_reader(), pair.master.take_writer())
    {
        (Ok(r), Ok(w)) => (r, w),
        (Err(e), _) | (_, Err(e)) => {
            let _ = killer.kill();
            ensure_killed(pid, KILL_GRACE_MS);
            return HiddenClaudeResult::err(e.to_string());
        }
    };

    // node-pty's `write` never blocks the caller: a dedicated thread owns the writer,
    // so a child that stops reading cannot stall the deadlines below.
    let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for bytes in wrx {
            if writer
                .write_all(&bytes)
                .and_then(|_| writer.flush())
                .is_err()
            {
                break;
            }
        }
    });

    let (tx, rx) = mpsc::channel::<Ev>();
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(Ev::Data).is_err() {
                    break;
                }
            }
        });
    }
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = tx.send(Ev::Exit);
    });

    let start = Instant::now();
    let global_deadline = start + timeout;
    let boot_max_deadline = start + boot_cap;
    let mut boot_deadline: Option<Instant> = None;
    let mut idle_deadline: Option<Instant> = None;
    let mut enter_deadline: Option<Instant> = None;
    let mut prompt_sent = false;
    let poll = Duration::from_millis(50);

    let capture = || match extract_last_assistant_text(&cwd, spawned_at, opts.session_id.as_deref())
    {
        Some(text) => HiddenClaudeResult {
            ok: true,
            text: Some(text),
            error: None,
        },
        None => HiddenClaudeResult::err("no assistant response found in transcript"),
    };

    let result = loop {
        if cancelled() {
            break HiddenClaudeResult::err("cancelled");
        }
        let now = Instant::now();
        if now >= global_deadline {
            break HiddenClaudeResult::err("hidden session timed out");
        }
        if let Some(d) = enter_deadline
            && now >= d
        {
            enter_deadline = None;
            let _ = wtx.send(b"\r".to_vec());
        }
        let boot_due = boot_deadline.is_some_and(|d| now >= d) || now >= boot_max_deadline;
        if !prompt_sent && boot_due {
            prompt_sent = true;
            boot_deadline = None;
            // Bracketed paste + enter — same mechanism as submitToPty in useHive.ts.
            let _ = wtx.send(format!("\x1b[200~{prompt}\x1b[201~").into_bytes());
            enter_deadline = Some(now + Duration::from_millis(140));
        }
        if idle_deadline.is_some_and(|d| now >= d) {
            break capture();
        }
        let mut next = global_deadline.min(now + poll);
        for d in [boot_deadline, idle_deadline, enter_deadline]
            .into_iter()
            .flatten()
        {
            next = next.min(d);
        }
        if !prompt_sent {
            next = next.min(boot_max_deadline);
        }
        match rx.recv_timeout(next.saturating_duration_since(now)) {
            Ok(Ev::Data) => {
                let t = Instant::now();
                if !prompt_sent {
                    boot_deadline = Some(t + Duration::from_millis(BOOT_QUIET_MS));
                } else {
                    idle_deadline = Some(t + idle);
                }
            }
            Ok(Ev::Exit) => break capture(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break capture(),
        }
    };
    let _ = killer.kill();
    ensure_killed(pid, KILL_GRACE_MS);
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn opts(cwd: &str) -> HiddenClaudeOptions {
        HiddenClaudeOptions {
            model: "m".into(),
            cwd: cwd.into(),
            ..Default::default()
        }
    }

    fn line(text: &str) -> String {
        serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } }).to_string()
    }

    #[test]
    fn args() {
        let mut o = opts("/x");
        o.session_id = Some("abc-123".into());
        let a = hidden_claude_args(&o, &[]);
        let i = a.iter().position(|x| x == "--session-id").unwrap();
        assert_eq!(a[i + 1], "abc-123");
        assert!(!hidden_claude_args(&opts("/x"), &[]).contains(&"--session-id".to_string()));
        let mut o = opts("/x");
        o.disallowed_tools = Some(vec![
            "Edit".into(),
            "Write".into(),
            "NotebookEdit".into(),
            "Bash".into(),
        ]);
        let a = hidden_claude_args(&o, &["/d".into()]);
        let i = a.iter().position(|x| x == "--disallowedTools").unwrap();
        assert_eq!(a[i + 1..i + 5], ["Edit", "Write", "NotebookEdit", "Bash"]);
        assert_eq!(a[i + 5..], ["--add-dir", "/d"]);
    }

    #[test]
    fn session_id_picks_its_transcript() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().to_string_lossy().into_owned();
        std::fs::write(d.path().join("mine.jsonl"), line("my answer") + "\n").unwrap();
        std::fs::write(d.path().join("other.jsonl"), line("someone else") + "\n").unwrap();
        let later = SystemTime::now() + Duration::from_secs(10);
        std::fs::File::options()
            .write(true)
            .open(d.path().join("other.jsonl"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        let t0 = now_epoch_ms() - 1000;
        assert_eq!(
            extract_from_dir(&dir, t0, None).as_deref(),
            Some("someone else")
        );
        assert_eq!(
            extract_from_dir(&dir, t0, Some("mine")).as_deref(),
            Some("my answer")
        );
        assert_eq!(extract_from_dir(&dir, t0, Some("missing")), None);
        assert_eq!(extract_from_dir("/nonexistent", t0, None), None);
    }

    #[test]
    fn early_errors() {
        assert_eq!(
            run_hidden_claude("  ", opts("/tmp")).error.as_deref(),
            Some("empty prompt")
        );
        assert_eq!(
            run_hidden_claude("hi", opts("/nonexistent/x"))
                .error
                .as_deref(),
            Some("cwd does not exist: /nonexistent/x")
        );
        let mut o = opts("/tmp");
        let c = CancelToken::new();
        c.cancel();
        o.signal = Some(c);
        assert_eq!(
            run_hidden_claude("hi", o).error.as_deref(),
            Some("cancelled")
        );
    }

    fn fake_cli(dir: &Path, body: &str) -> String {
        let p = dir.join("fake-claude");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn prompt_is_pasted_then_exit_captures() {
        let d = tempfile::tempdir().unwrap();
        let got = d.path().join("got");
        let cli = fake_cli(
            d.path(),
            &format!(
                "echo booting; IFS= read -r line; printf '%s' \"$line\" > '{}'",
                got.display()
            ),
        );
        let mut o = opts(&d.path().to_string_lossy());
        o.command = Some(format!("{cli} --ignored"));
        o.boot_cap_ms = Some(3000);
        o.session_id = Some("nope-never-written".into());
        let r = run_hidden_claude("hello world", o);
        assert_eq!(
            r.error.as_deref(),
            Some("no assistant response found in transcript")
        );
        let pasted = std::fs::read_to_string(&got).unwrap();
        assert_eq!(pasted, "\x1b[200~hello world\x1b[201~");
    }

    #[test]
    fn timeout_and_cancel_while_running() {
        let d = tempfile::tempdir().unwrap();
        let cli = fake_cli(d.path(), "while true; do sleep 1; done");
        let mut o = opts(&d.path().to_string_lossy());
        o.command = Some(cli.clone());
        o.timeout_ms = Some(400);
        assert_eq!(
            run_hidden_claude("x", o).error.as_deref(),
            Some("hidden session timed out")
        );
        let mut o = opts(&d.path().to_string_lossy());
        o.command = Some(cli);
        let c = CancelToken::new();
        o.signal = Some(c.clone());
        let h = std::thread::spawn(move || run_hidden_claude("x", o));
        std::thread::sleep(Duration::from_millis(200));
        c.cancel();
        assert_eq!(h.join().unwrap().error.as_deref(), Some("cancelled"));
    }
}
