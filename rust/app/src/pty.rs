//! Port of `src/main/pty.ts`: the PTY manager (node-pty → `portable-pty`).
//!
//! API publique :
//! - `with_hive_runtime_fallback(path, hive_root) -> String`
//! - `build_cmd_command_line(resolved, args) -> String` (Windows cmd.exe fallback line)
//! - `NpmShimTarget`, `parse_npm_cmd_shim(shim_path, content) -> Option<NpmShimTarget>`
//! - `SpawnOptions`, `PtyExitInfo`, `PtyResult` (`{ ok, error? }`), `PtyListEntry`,
//!   `ExitHandler`, `BroadcastSinks`
//! - `PtyManager` (cheap to clone, shared state behind an `Arc`):
//!   `new`, `attach_web_contents(sink)`, `set_broadcast_sinks(f)`, `count_by_owner(sink)`,
//!   `kill_by_owner(sink)`, `set_exit_handler(f)`, `is_command_available(cmd)`,
//!   `command_path(cmd)`, `spawn(opts, owner, shared)`, `write(id, data)`,
//!   `resize(id, cols, rows)`, `redraw(id)`, `kill(id)`, `list()`, `last_output_at(id)`,
//!   `idle_for(id)`, `kill_all()`, `kill_quietly(ids)`
//!
//! Events, sent through `crate::platform::Sink` exactly like the original's
//! `webContents.send`: `pty:data:<id>` (payload: the decoded UTF-8 string) and
//! `pty:exit:<id>` (payload: `{ exitCode, signal }`). Each session has one reader thread
//! (output → sinks) and one waiter thread (child exit → `pty:exit` + exit handler).
//! Timestamps are epoch milliseconds.

use crate::fs::expand_tilde;
use crate::path_util::join;
use crate::platform::SinkRef;
use crate::proc_kill::{KILL_GRACE_MS, ensure_killed, hard_kill_tree};
use crate::pty_env::{build_pty_env, current_platform};
use crate::pty_routing::{RoutableSession, pty_output_targets, pty_owned_by};
use crate::shell_env::{
    capture_from_login_shell, is_safe_command_name, user_shell_path, windows_fallback_candidates,
};
use parking_lot::{Mutex, RwLock};
use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const PATH_DELIMITER: &str = if cfg!(windows) { ";" } else { ":" };

/// APPEND the hive's bundled-node dir (`<HIVE_ROOT>/bin/runtime`) to a child's PATH.
/// No-op without a hive root, when the dir was never written, or when already present.
pub fn with_hive_runtime_fallback(path: &str, hive_root: Option<&str>) -> String {
    let Some(root) = hive_root.filter(|r| !r.is_empty()) else {
        return path.to_string();
    };
    let dir = join(&[root, "bin", "runtime"]);
    if !Path::new(&dir).exists() {
        return path.to_string();
    }
    let mut entries: Vec<&str> = path
        .split(PATH_DELIMITER)
        .filter(|e| !e.is_empty())
        .collect();
    if entries.contains(&dir.as_str()) {
        return path.to_string();
    }
    entries.push(&dir);
    entries.join(PATH_DELIMITER)
}

/// Trailing PTY output kept per session for crash diagnostics (UTF-16 units, as JS).
const TAIL_MAX: usize = 8192;
/// Delay between `redraw`'s one-row shrink and its restore: long enough for the
/// program to read the shrunk size (measured: Node needs a few ms), short enough
/// that the shrunk frame barely shows.
const REDRAW_RESTORE_MS: u64 = 40;

/// What the exit handler is told about a process that just died (by value: the session
/// is already gone from the map).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyExitInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnOptions {
    pub id: String,
    pub cwd: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    /// Run this string as a VISIBLE shell script instead of `command` (missing-CLI
    /// auto-install). `$SHELL -lc` on unix, `cmd.exe /d /s /c` on Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_script: Option<String>,
}

/// `{ ok: boolean; error?: string }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PtyResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl PtyResult {
    fn ok() -> Self {
        Self {
            ok: true,
            error: None,
        }
    }
    fn err(e: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(e.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyListEntry {
    pub id: String,
    pub cwd: String,
    pub command: String,
    pub pid: i64,
    pub last_output_at: i64,
    pub has_output: bool,
}

// ── Windows cmd.exe / npm shim helpers (pure, host-independent) ────────────────

static CMD_NEEDS_QUOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[ \t"&|^<>()%!]"#).expect("static regex"));

/// (#55) The pre-escaped `cmd.exe` argument line: `/d /s /c "<target> <arg> ..."`.
/// LAST-RESORT path: cmd.exe truncates multi-line arguments at the first newline.
pub fn build_cmd_command_line(resolved: &str, args: &[String]) -> String {
    let quote = |s: &str| {
        let escaped = s.replace('"', "\\\"");
        if CMD_NEEDS_QUOTE.is_match(s) {
            format!("\"{escaped}\"")
        } else {
            escaped
        }
    };
    let inner: Vec<String> = std::iter::once(resolved)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect();
    format!("/d /s /c \"{}\"", inner.join(" "))
}

/// What an npm-style Windows `.cmd` shim actually runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NpmShimTarget {
    /// Bare interpreter (`node`, `bun`, `deno`), or `None` for a direct-executable shim.
    pub interpreter: Option<String>,
    /// Absolute, normalized win32 path to the script (or the executable).
    pub script_path: String,
}

const SHIM_INTERPRETERS: [&str; 3] = ["node", "bun", "deno"];

fn win_is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

fn win_has_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `path.win32.isAbsolute`.
fn win_is_absolute(s: &str) -> bool {
    let mut it = s.chars();
    match it.next() {
        Some(c) if win_is_sep(c) => true,
        _ => win_has_drive(s) && s[2..].starts_with(win_is_sep),
    }
}

/// `path.win32.dirname` (enough for absolute drive/UNC paths and bare names).
fn win_dirname(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let root_len = if win_has_drive(p) {
        if p[2..].starts_with(win_is_sep) { 3 } else { 2 }
    } else if p.starts_with(win_is_sep) {
        1
    } else {
        0
    };
    let trimmed = p.trim_end_matches(win_is_sep);
    if trimmed.len() <= root_len {
        return p[..root_len.min(p.len())].to_string();
    }
    match trimmed[root_len..].rfind(win_is_sep) {
        Some(i) => {
            let end = root_len + i;
            let d = trimmed[..end].trim_end_matches(win_is_sep);
            if d.len() < root_len {
                p[..root_len].to_string()
            } else {
                d.to_string()
            }
        }
        None if root_len > 0 => p[..root_len].to_string(),
        None => ".".into(),
    }
}

/// `path.win32.normalize` for an absolute path whose separators are already `\`.
fn win_normalize(s: &str) -> String {
    let (root, rest) = if let Some(r) = s.strip_prefix("\\\\") {
        // UNC: \\server\share\…
        let mut parts = r.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        (
            format!("\\\\{server}\\{share}\\"),
            parts.next().unwrap_or("").to_string(),
        )
    } else if win_has_drive(s) {
        (
            format!("{}\\", &s[..2]),
            s[2..].trim_start_matches('\\').to_string(),
        )
    } else {
        ("\\".into(), s.trim_start_matches('\\').to_string())
    };
    let mut out: Vec<&str> = Vec::new();
    for seg in rest.split('\\') {
        match seg {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    let trailing = rest.ends_with('\\') && !out.is_empty();
    let mut r = format!("{root}{}", out.join("\\"));
    if trailing {
        r.push('\\');
    }
    r
}

static SET_PROG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?im)^\s*@?SET\s+"?_prog=([^"\r\n]*)"?"#).expect("static regex")
});
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"]*)""#).expect("static regex"));
static DP0: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)%~dp0%?|%dp0%").expect("static regex"));
static SEPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\\/]+").expect("static regex"));
static EXE_EXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(exe|com)$").expect("static regex"));
static SCRIPT_EXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.(?:c|m)?js$").expect("static regex"));
static PROG_VAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^%_prog%$").expect("static regex"));
static DOT_EXE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.exe$").expect("static regex"));

/// Decode an npm-generated Windows `.cmd` shim into the interpreter + script it runs.
/// Pure. `None` ("fall back to cmd.exe") for any shape not fully understood.
pub fn parse_npm_cmd_shim(shim_path: &str, content: &str) -> Option<NpmShimTarget> {
    if shim_path.is_empty() || content.is_empty() {
        return None;
    }
    // JS `content.length` counts UTF-16 units.
    if content.encode_utf16().count() > 8192 || content.contains('\0') {
        return None;
    }
    let dir = win_dirname(shim_path);
    if dir.is_empty() || dir == "." {
        return None;
    }
    let expand = |raw: &str| -> Option<String> {
        let s = DP0
            .replace_all(raw, format!("{dir}\\").as_str())
            .into_owned();
        if s.contains('%') || s.trim().is_empty() {
            return None;
        }
        let unc = s.starts_with("\\\\")
            || s.starts_with("//")
            || s.starts_with("\\/")
            || s.starts_with("/\\");
        let mut s = SEPS.replace_all(&s, "\\").into_owned();
        if unc {
            s = format!("\\{s}");
        }
        if !win_is_absolute(&s) {
            return None;
        }
        Some(win_normalize(&s))
    };

    let prog_values: Vec<String> = SET_PROG
        .captures_iter(content)
        .map(|c| c[1].to_string())
        .collect();

    let lines: Vec<&str> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let exec_line = lines.iter().rev().find(|l| l.contains("%*"))?;
    let head = &exec_line[..exec_line.rfind("%*")?];
    let quoted: Vec<(String, usize, usize)> = QUOTED
        .captures_iter(head)
        .filter_map(|c| {
            let m = c.get(0)?;
            Some((c[1].to_string(), m.start(), m.end()))
        })
        .collect();
    let script_tok = quoted.last()?;
    let mut prog_raw: String;
    if quoted.len() >= 2 {
        let prog_tok = &quoted[quoted.len() - 2];
        if !head[prog_tok.2..script_tok.1].trim().is_empty() {
            return None;
        }
        prog_raw = prog_tok.0.clone();
    } else {
        let before = head[..script_tok.1].trim();
        let before = before.strip_prefix('@').unwrap_or(before).trim();
        if before.is_empty() {
            let exe = expand(&script_tok.0)?;
            if !EXE_EXT.is_match(&exe) {
                return None;
            }
            return Some(NpmShimTarget {
                interpreter: None,
                script_path: exe,
            });
        }
        let word = before.split_whitespace().last()?;
        if word != before {
            return None;
        }
        prog_raw = word.to_string();
    }
    if PROG_VAR.is_match(&prog_raw) {
        if prog_values.is_empty() {
            return None;
        }
        prog_raw = prog_values
            .iter()
            .find(|v| !v.contains(['%', '\\', '/']))
            .or(prog_values.last())?
            .clone();
    }
    let base = prog_raw.rsplit(['\\', '/']).next().unwrap_or("");
    let interpreter = DOT_EXE.replace(base, "").to_lowercase();
    if !SHIM_INTERPRETERS.contains(&interpreter.as_str()) {
        return None;
    }
    let script_path = expand(&script_tok.0)?;
    if !SCRIPT_EXT.is_match(&script_path) {
        return None;
    }
    Some(NpmShimTarget {
        interpreter: Some(interpreter),
        script_path,
    })
}

// ── the manager ────────────────────────────────────────────────────────────────

/// Natural-exit teardown callback: `(id, exit_code, info)`.
pub type ExitHandler = Arc<dyn Fn(&str, Option<i32>, PtyExitInfo) + Send + Sync>;
/// The broadcast targets of a shared PTY: the floors of that PTY's hive.
pub type BroadcastSinks = Arc<dyn Fn(&str) -> Vec<SinkRef> + Send + Sync>;

/// A sink compared by page id (the original compares `WebContents` by identity).
#[derive(Clone)]
struct SinkKey(SinkRef);

impl PartialEq for SinkKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.id() == other.0.id()
    }
}

struct SessionState {
    last_output_at: i64,
    tail: String,
    has_output: bool,
}

struct PtySession {
    id: String,
    cwd: String,
    command: String,
    owner: Option<SinkRef>,
    shared: bool,
    pid: Option<u32>,
    state: Mutex<SessionState>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    /// Feeds the session's writer thread: node-pty's `write` never blocks the caller,
    /// even when the child stops reading and the pty buffer is full.
    writer: Mutex<std::sync::mpsc::Sender<Vec<u8>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl PtySession {
    fn routable(&self) -> RoutableSession<SinkKey> {
        RoutableSession {
            owner: self.owner.clone().map(SinkKey),
            shared: self.shared,
        }
    }
    fn pid_i32(&self) -> Option<i32> {
        self.pid.map(|p| p as i32)
    }
    /// `proc.kill()`: SIGHUP on unix (node-pty's default), TerminateProcess on Windows.
    fn kill_proc(&self) -> Result<(), String> {
        self.killer.lock().kill().map_err(|e| e.to_string())
    }
}

#[derive(Clone)]
struct Resolved {
    path: String,
    found: bool,
}

struct Inner {
    sessions: Mutex<HashMap<String, Arc<PtySession>>>,
    /// Ids between the "already exists" check and their session insert. Node checked
    /// and inserted in one event-loop turn; here two floors of one hive spawning the
    /// same agent at restore ran both, two processes on one resumed session.
    /// Lock order: `sessions`, then `spawning`.
    spawning: Mutex<std::collections::HashSet<String>>,
    web_contents: RwLock<Option<SinkRef>>,
    exit_handler: RwLock<Option<ExitHandler>>,
    broadcast_sinks: RwLock<BroadcastSinks>,
    resolved_commands: Mutex<HashMap<String, Resolved>>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// `(tail + data).slice(-TAIL_MAX)` in UTF-16 units.
fn keep_tail(s: &mut String) {
    let mut units = 0usize;
    let mut cut = 0usize;
    for (i, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > TAIL_MAX {
            cut = i + c.len_utf8();
            break;
        }
    }
    if cut > 0 {
        s.drain(..cut);
    }
}

/// Incremental UTF-8 decoding (node-pty's StringDecoder): returns the decodable prefix,
/// leaves an incomplete trailing sequence in `pending`, replaces invalid bytes by U+FFFD.
fn decode_utf8(pending: &mut Vec<u8>) -> String {
    let mut out = String::new();
    let mut buf: &[u8] = pending;
    loop {
        match std::str::from_utf8(buf) {
            Ok(s) => {
                out.push_str(s);
                buf = &[];
                break;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                // SAFETY-free: `valid_up_to` bytes are valid UTF-8 by contract.
                out.push_str(&String::from_utf8_lossy(&buf[..valid]));
                match e.error_len() {
                    Some(n) => {
                        out.push('\u{FFFD}');
                        buf = &buf[valid + n..];
                    }
                    None => {
                        buf = &buf[valid..];
                        break;
                    }
                }
            }
        }
    }
    let rest = buf.to_vec();
    *pending = rest;
    out
}

/// The PTY registry. Owned by the orchestration; clones share the same state.
#[derive(Clone)]
pub struct PtyManager {
    inner: Arc<Inner>,
}

impl Default for PtyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PtyManager {
    pub fn new() -> Self {
        let none: BroadcastSinks = Arc::new(|_| Vec::new());
        Self {
            inner: Arc::new(Inner {
                sessions: Mutex::new(HashMap::new()),
                spawning: Mutex::new(std::collections::HashSet::new()),
                web_contents: RwLock::new(None),
                exit_handler: RwLock::new(None),
                broadcast_sinks: RwLock::new(none),
                resolved_commands: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The default/fallback output sink (the PRIMARY window), for owner-less sessions.
    pub fn attach_web_contents(&self, wc: SinkRef) {
        *self.inner.web_contents.write() = Some(wc);
    }

    pub fn set_broadcast_sinks(&self, f: BroadcastSinks) {
        *self.inner.broadcast_sinks.write() = f;
    }

    /// Live PTYs owned by a window (close-confirmation count).
    pub fn count_by_owner(&self, wc: &SinkRef) -> usize {
        let key = SinkKey(wc.clone());
        self.inner
            .sessions
            .lock()
            .values()
            .filter(|s| pty_owned_by(&s.routable(), &key))
            .count()
    }

    /// Kill every PTY owned by a window (their exit runs the normal teardown).
    pub fn kill_by_owner(&self, wc: &SinkRef) {
        let key = SinkKey(wc.clone());
        let owned: Vec<Arc<PtySession>> = self
            .inner
            .sessions
            .lock()
            .values()
            .filter(|s| pty_owned_by(&s.routable(), &key))
            .cloned()
            .collect();
        for s in owned {
            let _ = s.kill_proc();
            ensure_killed(s.pid_i32(), KILL_GRACE_MS);
        }
    }

    pub fn set_exit_handler(&self, handler: ExitHandler) {
        *self.inner.exit_handler.write() = Some(handler);
    }

    fn send_to_session(inner: &Inner, session: &PtySession, channel: &str, payload: Value) {
        let fallback = inner.web_contents.read().clone().map(SinkKey);
        let broadcast = inner.broadcast_sinks.read().clone();
        let targets = pty_output_targets(&session.routable(), fallback.as_ref(), || {
            broadcast(&session.id).into_iter().map(SinkKey).collect()
        });
        for wc in targets {
            Self::safe_send(&wc.0, channel, payload.clone());
        }
    }

    fn safe_send(wc: &SinkRef, channel: &str, payload: Value) {
        if wc.is_destroyed() {
            return;
        }
        wc.send(channel, payload);
    }

    /// Whether an engine CLI is installed/locatable (same resolution as `spawn`).
    pub fn is_command_available(&self, command: &str) -> bool {
        self.resolve_command(command).found
    }

    /// The absolute path a bare command resolves to, or `None` when not installed.
    pub fn command_path(&self, command: &str) -> Option<String> {
        let r = self.resolve_command(command);
        r.found.then_some(r.path)
    }

    /// Cached (positives only, while the file still exists) command resolution.
    fn resolve_command(&self, command: &str) -> Resolved {
        if let Some(c) = self.inner.resolved_commands.lock().get(command).cloned()
            && Path::new(&c.path).exists()
        {
            return c;
        }
        let res = Self::resolve_command_uncached(command);
        let mut cache = self.inner.resolved_commands.lock();
        if res.found {
            cache.insert(command.to_string(), res.clone());
        } else {
            cache.remove(command);
        }
        res
    }

    fn resolve_command_uncached(command: &str) -> Resolved {
        let r = |path: &str, found| Resolved {
            path: path.to_string(),
            found,
        };
        if command.contains('/') || command.contains('\\') {
            return r(command, Path::new(command).exists());
        }
        if !is_safe_command_name(command) {
            return r(command, false);
        }
        if cfg!(windows) {
            let mut cmd = std::process::Command::new("where");
            cmd.arg(command);
            if let Some(out) =
                crate::shell_env::output_with_timeout(cmd, Duration::from_millis(3000))
            {
                let path_exts: Vec<String> = std::env::var("PATHEXT")
                    .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
                    .split(';')
                    .map(|e| e.trim().to_uppercase())
                    .filter(|e| !e.is_empty())
                    .collect();
                let is_executable = |p: &str| {
                    let dot = p.rfind('.');
                    let sep = p.rfind(['\\', '/']);
                    match dot {
                        Some(d) if sep.is_none_or(|s| d > s) => {
                            path_exts.contains(&p[d..].to_uppercase())
                        }
                        _ => false,
                    }
                };
                if let Some(exe) = out
                    .trim()
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .find(|p| is_executable(p) && Path::new(p).exists())
                {
                    return r(exe, true);
                }
            }
            let env: HashMap<String, String> = std::env::vars().collect();
            for c in windows_fallback_candidates(command, &env) {
                if Path::new(&c).exists() {
                    return r(&c, true);
                }
            }
            return r(command, false);
        }
        if let Some(which) = capture_from_login_shell(&format!("which {command}"))
            && let Some(p) = which
                .trim()
                .split('\n')
                .map(str::trim)
                .rfind(|l| !l.is_empty())
            && Path::new(p).exists()
        {
            return r(p, true);
        }
        let home = std::env::var("HOME").unwrap_or_default();
        for c in [
            format!("/opt/homebrew/bin/{command}"),
            format!("/usr/local/bin/{command}"),
            format!("{home}/.local/bin/{command}"),
            format!("{home}/.claude/local/{command}"),
            format!("{home}/.volta/bin/{command}"),
        ] {
            if Path::new(&c).exists() {
                return r(&c, true);
            }
        }
        r(command, false)
    }

    /// WINDOWS ONLY: decode an npm shim to spawn its interpreter + script directly.
    /// `None` on any other platform and for anything not fully understood.
    fn resolve_windows_shim_spawn(&self, resolved: &str) -> Option<(String, Option<String>)> {
        if !cfg!(windows) {
            return None;
        }
        let lower = resolved.to_lowercase();
        let shim_path = if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            resolved.to_string()
        } else if Path::new(&format!("{resolved}.cmd")).exists() {
            format!("{resolved}.cmd")
        } else {
            return None;
        };
        let st = std::fs::metadata(&shim_path).ok()?;
        if !st.is_file() || st.len() > 8192 {
            return None;
        }
        let content = std::fs::read_to_string(&shim_path).ok()?;
        let target = parse_npm_cmd_shim(&shim_path, &content)?;
        if !Path::new(&target.script_path).exists() {
            return None;
        }
        let Some(interp_name) = target.interpreter else {
            return Some((target.script_path, None));
        };
        let interp = self.resolve_command(&interp_name);
        if !interp.found {
            return None;
        }
        let il = interp.path.to_lowercase();
        if !il.ends_with(".exe") && !il.ends_with(".com") {
            return None;
        }
        Some((interp.path, Some(target.script_path)))
    }

    /// Spawn a PTY. `owner` receives its output (ignored when `shared`).
    pub fn spawn(&self, opts: SpawnOptions, owner: Option<SinkRef>, shared: bool) -> PtyResult {
        {
            let sessions = self.inner.sessions.lock();
            let mut spawning = self.inner.spawning.lock();
            if sessions.contains_key(&opts.id) || !spawning.insert(opts.id.clone()) {
                return PtyResult::err(format!("pty already exists for id {}", opts.id));
            }
        }
        // Released once the session is in (or the spawn failed), whatever the path.
        struct Reservation<'a>(&'a Inner, String);
        impl Drop for Reservation<'_> {
            fn drop(&mut self) {
                self.0.spawning.lock().remove(&self.1);
            }
        }
        let _reserved = Reservation(&self.inner, opts.id.clone());
        let cwd = expand_tilde(&opts.cwd);
        if !Path::new(&cwd).exists() {
            return PtyResult::err(format!("cwd does not exist: {cwd}"));
        }
        let resolved = self.resolve_command(&opts.command).path;
        match self.spawn_inner(&opts, &cwd, &resolved, owner, shared) {
            Ok(()) => PtyResult::ok(),
            Err(e) => PtyResult::err(e),
        }
    }

    fn spawn_inner(
        &self,
        opts: &SpawnOptions,
        cwd: &str,
        resolved: &str,
        owner: Option<SinkRef>,
        shared: bool,
    ) -> Result<(), String> {
        let is_win = cfg!(windows);
        let base_path = if is_win {
            std::env::var("PATH").unwrap_or_default()
        } else {
            user_shell_path()
        };
        let hive_root = opts.env.as_ref().and_then(|e| e.get("HIVE_ROOT")).cloned();
        let user_path = with_hive_runtime_fallback(&base_path, hive_root.as_deref());

        let lower = resolved.to_lowercase();
        let direct_exe = lower.ends_with(".exe") || lower.ends_with(".com");
        let needs_cmd = is_win && !direct_exe;
        let shim_spawn = if needs_cmd && opts.shell_script.is_none() {
            self.resolve_windows_shim_spawn(resolved)
        } else {
            None
        };
        let args = opts.args.clone().unwrap_or_default();
        let comspec = || std::env::var("ComSpec").unwrap_or_else(|_| "cmd.exe".into());
        // ÉCART : node-pty accepte une ligne de commande pré-échappée (string) sur
        // Windows ; portable-pty ne prend qu'un argv, qu'il ré-échappe. Les chemins
        // cmd.exe passent donc `/d /s /c <inner>` en argv (non vérifié sous Windows).
        let (file, spawn_args): (String, Vec<String>) = if let Some(script) = &opts.shell_script {
            if is_win {
                (
                    comspec(),
                    vec!["/d".into(), "/s".into(), "/c".into(), script.clone()],
                )
            } else {
                (
                    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()),
                    vec!["-lc".into(), script.clone()],
                )
            }
        } else if let (true, Some((file, script))) = (needs_cmd, &shim_spawn) {
            let mut a = Vec::new();
            if let Some(s) = script {
                a.push(s.clone());
            }
            a.extend(args.iter().cloned());
            (file.clone(), a)
        } else if needs_cmd {
            let multiline = args.iter().any(|a| a.contains('\n'));
            log::warn!(
                "[pty] Windows: \"{resolved}\" could not be decoded as an npm shim — falling back to cmd.exe.{}",
                if multiline {
                    " A MULTI-LINE ARGUMENT IS PRESENT AND WILL BE TRUNCATED AT ITS FIRST NEWLINE. The agent will start and look healthy without ever receiving the hive protocol."
                } else {
                    " No multi-line argument in this spawn, so nothing is lost here."
                }
            );
            let line = build_cmd_command_line(resolved, &args);
            let inner = line.strip_prefix("/d /s /c ").unwrap_or(&line).to_string();
            (
                comspec(),
                vec!["/d".into(), "/s".into(), "/c".into(), inner],
            )
        } else {
            (resolved.to_string(), args)
        };

        let size = PtySize {
            rows: opts.rows.unwrap_or(30),
            cols: opts.cols.unwrap_or(100),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|e| e.to_string())?;
        let mut cmd = CommandBuilder::new(&file);
        cmd.args(&spawn_args);
        cmd.cwd(cwd);
        cmd.env_clear();
        let parent: HashMap<String, String> = std::env::vars().collect();
        for (k, v) in build_pty_env(&parent, &user_path, opts.env.as_ref(), current_platform()) {
            cmd.env(k, v);
        }
        // node-pty (unix) then forces `PWD = cwd` and `TERM = opt.name`, over any
        // per-agent value.
        if cfg!(unix) {
            cmd.env("PWD", cwd);
            cmd.env("TERM", "xterm-256color");
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
        // Only the child keeps the slave open, so the reader sees EOF when it exits.
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let killer = child.clone_killer();
        let (write_tx, write_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let pid = child.process_id();

        let session = Arc::new(PtySession {
            id: opts.id.clone(),
            cwd: cwd.to_string(),
            command: resolved.to_string(),
            owner: if shared { None } else { owner },
            shared,
            pid,
            state: Mutex::new(SessionState {
                last_output_at: now_ms(),
                tail: String::new(),
                has_output: false,
            }),
            master: Mutex::new(pair.master),
            writer: Mutex::new(write_tx),
            killer: Mutex::new(killer),
        });
        self.inner
            .sessions
            .lock()
            .insert(opts.id.clone(), session.clone());

        // Writer thread: ends when the session (its sender) is dropped or the pty closes.
        std::thread::Builder::new()
            .name(format!("pty-write-{}", opts.id))
            .spawn(move || {
                for bytes in write_rx {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        // Reader thread: output → owner/broadcast sinks.
        {
            let inner = self.inner.clone();
            let session = session.clone();
            std::thread::Builder::new()
                .name(format!("pty-read-{}", opts.id))
                .spawn(move || Self::read_loop(inner, session, reader, done_tx))
                .map_err(|e| e.to_string())?;
        }
        // Waiter thread: child exit → `pty:exit` + natural-exit teardown.
        {
            let inner = self.inner.clone();
            let session = session.clone();
            std::thread::Builder::new()
                .name(format!("pty-wait-{}", opts.id))
                .spawn(move || {
                    let (code, signal) = wait_child(&mut child);
                    // Let the reader drain what the process printed on its way out.
                    let _ = done_rx.recv_timeout(Duration::from_millis(500));
                    Self::on_exit(&inner, &session, code, signal);
                })
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn is_current(inner: &Inner, session: &Arc<PtySession>) -> bool {
        inner
            .sessions
            .lock()
            .get(&session.id)
            .is_some_and(|s| Arc::ptr_eq(s, session))
    }

    fn read_loop(
        inner: Arc<Inner>,
        session: Arc<PtySession>,
        mut reader: Box<dyn Read + Send>,
        done: std::sync::mpsc::Sender<()>,
    ) {
        let mut buf = [0u8; 16 * 1024];
        let mut pending: Vec<u8> = Vec::new();
        let channel = format!("pty:data:{}", session.id);
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            pending.extend_from_slice(&buf[..n]);
            let data = decode_utf8(&mut pending);
            if data.is_empty() {
                continue;
            }
            // Drop output from a process whose id was reclaimed by a respawn (or killed).
            if !Self::is_current(&inner, &session) {
                continue;
            }
            {
                let mut st = session.state.lock();
                st.has_output = true;
                st.last_output_at = now_ms();
                st.tail.push_str(&data);
                keep_tail(&mut st.tail);
            }
            Self::send_to_session(&inner, &session, &channel, Value::String(data));
        }
        let _ = done.send(());
    }

    fn on_exit(inner: &Inner, session: &Arc<PtySession>, exit_code: i32, signal: Option<i32>) {
        // Stale exit from a process whose id was reclaimed (kill()+respawn): ignore.
        if !Self::is_current(inner, session) {
            return;
        }
        Self::send_to_session(
            inner,
            session,
            &format!("pty:exit:{}", session.id),
            json!({ "exitCode": exit_code, "signal": signal }),
        );
        inner.sessions.lock().remove(&session.id);
        let handler = inner.exit_handler.read().clone();
        if let Some(h) = handler {
            let tail = session.state.lock().tail.clone();
            let info = PtyExitInfo {
                signal,
                tail: Some(tail),
                command: Some(session.command.clone()),
                cwd: Some(session.cwd.clone()),
            };
            // Never let a teardown panic escape the waiter thread.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                h(&session.id, Some(exit_code), info)
            }));
        }
    }

    fn get(&self, id: &str) -> Option<Arc<PtySession>> {
        self.inner.sessions.lock().get(id).cloned()
    }

    pub fn write(&self, id: &str, data: &str) -> PtyResult {
        let Some(s) = self.get(id) else {
            return PtyResult::err(format!("no pty: {id}"));
        };
        match s.writer.lock().send(data.as_bytes().to_vec()) {
            Ok(()) => PtyResult::ok(),
            Err(e) => PtyResult::err(e.to_string()),
        }
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> PtyResult {
        let Some(s) = self.get(id) else {
            return PtyResult::err(format!("no pty: {id}"));
        };
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        match s.master.lock().resize(size) {
            Ok(()) => PtyResult::ok(),
            Err(e) => PtyResult::err(e.to_string()),
        }
    }

    /// Ask the foreground TUI for a fresh frame, ending at its current geometry.
    ///
    /// A same-size resize is a no-op: the kernel only raises SIGWINCH when the
    /// size changes, and Node TUIs (Claude Code's Ink) only emit `resize` when
    /// the size they read differs. The original's same-size `resize` therefore
    /// never repainted, and a floor joining a running shared PTY (the god of a
    /// hive) stayed blank until new output. So: shrink one row, then restore it
    /// a beat later, once the program has read the shrunk size (back-to-back
    /// signals coalesce and it would see no change). The restore is skipped if
    /// a real resize landed in between.
    pub fn redraw(&self, id: &str) -> PtyResult {
        let Some(s) = self.get(id) else {
            return PtyResult::err(format!("no pty: {id}"));
        };
        let size = {
            let m = s.master.lock();
            let size = match m.get_size() {
                Ok(sz) => sz,
                Err(e) => return PtyResult::err(e.to_string()),
            };
            if size.rows < 2 {
                return match m.resize(size) {
                    Ok(()) => PtyResult::ok(),
                    Err(e) => PtyResult::err(e.to_string()),
                };
            }
            let shrunk = PtySize {
                rows: size.rows - 1,
                ..size
            };
            if let Err(e) = m.resize(shrunk) {
                return PtyResult::err(e.to_string());
            }
            size
        };
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(REDRAW_RESTORE_MS));
            let m = s.master.lock();
            if m.get_size()
                .is_ok_and(|cur| cur.rows == size.rows - 1 && cur.cols == size.cols)
            {
                let _ = m.resize(size);
            }
        });
        PtyResult::ok()
    }

    pub fn kill(&self, id: &str) -> PtyResult {
        // Removed BEFORE signalling (the original deletes right after `proc.kill()`,
        // which is equivalent single-threaded): the waiter thread could otherwise see the
        // session still current and run the natural-exit teardown. node-pty's `kill()`
        // swallows its own errors (a process already gone), so this never fails.
        let Some(s) = self.inner.sessions.lock().remove(id) else {
            return PtyResult::err(format!("no pty: {id}"));
        };
        let _ = s.kill_proc();
        ensure_killed(s.pid_i32(), KILL_GRACE_MS);
        PtyResult::ok()
    }

    /// Whether `id` has a live PTY or one being spawned right now. A spawn refused
    /// as a duplicate must not take the in-flight one for dead.
    pub fn is_live_or_spawning(&self, id: &str) -> bool {
        let sessions = self.inner.sessions.lock();
        sessions.contains_key(id) || self.inner.spawning.lock().contains(id)
    }

    pub fn list(&self) -> Vec<PtyListEntry> {
        self.inner
            .sessions
            .lock()
            .values()
            .map(|s| {
                let st = s.state.lock();
                PtyListEntry {
                    id: s.id.clone(),
                    cwd: s.cwd.clone(),
                    command: s.command.clone(),
                    pid: s.pid.map_or(0, i64::from),
                    last_output_at: st.last_output_at,
                    has_output: st.has_output,
                }
            })
            .collect()
    }

    /// Epoch ms of this PTY's most recent output, or `None` if no such PTY.
    pub fn last_output_at(&self, id: &str) -> Option<i64> {
        self.get(id).map(|s| s.state.lock().last_output_at)
    }

    /// Milliseconds since this PTY last produced output, or `None` if no such PTY.
    pub fn idle_for(&self, id: &str) -> Option<i64> {
        self.get(id)
            .map(|s| now_ms() - s.state.lock().last_output_at)
    }

    /// Bulk-kill every PTY for app quit / reset, without natural-exit teardown.
    pub fn kill_all(&self) {
        *self.inner.exit_handler.write() = None;
        let ids: Vec<String> = self.inner.sessions.lock().keys().cloned().collect();
        self.kill_quietly(&ids);
    }

    /// `kill_all` for a subset; unknown ids are skipped. Synchronous tree sweep on Windows.
    pub fn kill_quietly(&self, ids: &[String]) {
        let sweep_now = cfg!(windows);
        for id in ids {
            let Some(s) = self.inner.sessions.lock().remove(id) else {
                continue;
            };
            if sweep_now {
                if let Some(pid) = s.pid_i32() {
                    hard_kill_tree(pid);
                }
                let _ = s.kill_proc();
            } else {
                let _ = s.kill_proc();
                ensure_killed(s.pid_i32(), KILL_GRACE_MS);
            }
        }
    }
}

/// Wait for the child; `(exit_code, signal)` as node-pty reports them: on unix a signal
/// death is code 0 + the signal number and a normal exit is the code + signal 0; on
/// Windows (conpty) only the code, `signal` undefined.
fn wait_child(child: &mut Box<dyn Child + Send + Sync>) -> (i32, Option<i32>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let dyn_child: &mut dyn Child = &mut **child;
        if let Some(c) = dyn_child.downcast_mut::<std::process::Child>() {
            return match c.wait() {
                // node-pty (unix) always reports a number: `signal_code` stays 0 on a
                // normal exit, `exit_code` stays 0 on a signal death.
                Ok(st) => match st.signal() {
                    Some(sig) => (0, Some(sig)),
                    None => (st.code().unwrap_or(0), Some(0)),
                },
                Err(_) => (1, Some(0)),
            };
        }
    }
    match child.wait() {
        Ok(st) => (st.exit_code() as i32, None),
        Err(_) => (1, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{RecordingSink, Sink};
    use std::sync::mpsc;

    // ── win-cmd-shim.test.cjs ──
    const NPM_DIR: &str = "C:\\Users\\Tester\\AppData\\Roaming\\npm";
    fn shim() -> String {
        format!("{NPM_DIR}\\opencode.cmd")
    }
    fn modern() -> String {
        [
            "@ECHO off",
            "GOTO start",
            ":find_dp0",
            "SET dp0=%~dp0",
            "EXIT /b",
            ":start",
            "SETLOCAL",
            "CALL :find_dp0",
            "",
            "IF EXIST \"%dp0%\\node.exe\" (",
            "  SET \"_prog=%dp0%\\node.exe\"",
            ") ELSE (",
            "  SET \"_prog=node\"",
            "  SET PATHEXT=%PATHEXT:;.JS;=;%",
            ")",
            "",
            "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\opencode-ai\\bin\\opencode.js\" %*",
        ]
        .join("\r\n")
    }
    fn classic() -> String {
        [
            "@IF EXIST \"%~dp0\\node.exe\" (",
            "  \"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\opencode-ai\\bin\\opencode.js\" %*",
            ") ELSE (",
            "  @SETLOCAL",
            "  @SET PATHEXT=%PATHEXT:;.JS;=;%",
            "  node  \"%~dp0\\node_modules\\opencode-ai\\bin\\opencode.js\" %*",
            ")",
        ]
        .join("\r\n")
    }
    fn target(i: Option<&str>, p: &str) -> Option<NpmShimTarget> {
        Some(NpmShimTarget {
            interpreter: i.map(String::from),
            script_path: p.to_string(),
        })
    }
    fn opencode_js() -> String {
        format!("{NPM_DIR}\\node_modules\\opencode-ai\\bin\\opencode.js")
    }

    #[test]
    fn shim_shapes_resolve() {
        assert_eq!(
            parse_npm_cmd_shim(&shim(), &modern()),
            target(Some("node"), &opencode_js())
        );
        assert_eq!(
            parse_npm_cmd_shim(&shim(), &classic()),
            target(Some("node"), &opencode_js())
        );
        let ancient = "@\"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\npm\\bin\\npm-cli.js\" %*\r\n";
        assert_eq!(
            parse_npm_cmd_shim(&format!("{NPM_DIR}\\npm.cmd"), ancient),
            target(
                Some("node"),
                &format!("{NPM_DIR}\\node_modules\\npm\\bin\\npm-cli.js")
            )
        );
        let pnpm = [
            "@IF EXIST \"%~dp0\\node.exe\" (",
            "  \"%~dp0\\node.exe\" \"%~dp0\\..\\opencode-ai\\bin\\opencode.js\" %*",
            ") ELSE (",
            "  node \"%~dp0\\..\\opencode-ai\\bin\\opencode.js\" %*",
            ")",
        ]
        .join("\n");
        assert_eq!(
            parse_npm_cmd_shim(
                &format!("{NPM_DIR}\\node_modules\\.bin\\opencode.cmd"),
                &pnpm
            ),
            target(Some("node"), &opencode_js())
        );
        assert_eq!(
            parse_npm_cmd_shim(&shim(), &modern().replace("\r\n", "\n")),
            parse_npm_cmd_shim(&shim(), &modern())
        );
    }

    #[test]
    fn shim_interpreters() {
        let bun = modern()
            .replace("node.exe", "bun.exe")
            .replacen("_prog=node", "_prog=bun", 1);
        assert_eq!(
            parse_npm_cmd_shim(&shim(), &bun)
                .unwrap()
                .interpreter
                .as_deref(),
            Some("bun")
        );
        let py =
            modern()
                .replace("node.exe", "python.exe")
                .replacen("_prog=node", "_prog=python", 1);
        assert_eq!(parse_npm_cmd_shim(&shim(), &py), None);
    }

    #[test]
    fn shim_refusals() {
        let cases = [
            String::new(),
            "@echo off\r\necho hello world\r\n".into(),
            "@echo off\r\nmytool.exe %*\r\n".into(),
            "@ECHO off\r\nSET dp0=%~dp0\r\n".into(),
            "\"%_prog%\" \"%SOMETHING%\\cli.js\" %*".into(),
            "\"%_prog%\"  \"%dp0%\\node_modules\\x\\cli.js\" %*".into(),
            "node \"cli.js\" %*".into(),
            "\"%_prog%\"  \"%dp0%\\node_modules\\x\\bin\\tool.ps1\" %*".into(),
            "@ECHO off\0\r\n\"%_prog%\" \"%dp0%\\a.js\" %*".into(),
            format!(
                "@ECHO off\r\n{}\"%_prog%\" \"%dp0%\\a.js\" %*",
                "REM padding\r\n".repeat(900)
            ),
        ];
        for c in &cases {
            assert_eq!(parse_npm_cmd_shim(&shim(), c), None, "{c:?}");
        }
        assert_eq!(parse_npm_cmd_shim("", &modern()), None);
        let flags = modern().replace(
            "\"%_prog%\"  \"%dp0%",
            "\"%_prog%\" --experimental-vm-modules  \"%dp0%",
        );
        assert_eq!(parse_npm_cmd_shim(&shim(), &flags), None);
    }

    #[test]
    fn shim_probe_platform_gated() {
        if cfg!(windows) {
            return;
        }
        let m = PtyManager::new();
        assert_eq!(m.resolve_windows_shim_spawn(&shim()), None);
        assert_eq!(
            m.resolve_windows_shim_spawn(&format!("{NPM_DIR}\\opencode")),
            None
        );
    }

    fn hostile() -> String {
        [
            "You are \"Durin\" (god-1), an autonomous agent in a collaborating hive.",
            "Your private workspace is C:\\Users\\Tester\\.ereboard\\hive\\agents\\god-1.",
            "",
            "HIVE PROTOCOL — follow it every task:",
            "1. Read EVERY file in C:\\Users\\Tester\\.ereboard\\hive\\agents\\god-1\\inbox (messages",
            "   other agents sent you) & move handled ones to inbox\\.done.",
            "3. To ask another agent, write ONE message JSON into your outbox\\ (schema in",
            "   PROTOCOL.md) | NEVER write into another agent's folder.",
            "Trailing backslash torture: C:\\dir\\",
        ]
        .join("\n")
    }

    #[test]
    fn cmd_line_destroys_multiline_prompt() {
        let line = build_cmd_command_line(
            &format!("{NPM_DIR}\\opencode.cmd"),
            &["--prompt".into(), hostile()],
        );
        let first = line.split('\n').next().unwrap();
        assert!(line.contains('\n'));
        assert!(!first.contains("HIVE PROTOCOL"));
        assert!(!first.contains("inbox"));
        let inner = &first["/d /s /c \"".len()..];
        let at = inner.find("Durin").unwrap();
        assert_eq!(inner[..at].matches('"').count() % 2, 0);
    }

    #[test]
    fn cmd_line_single_line_unchanged() {
        assert_eq!(
            build_cmd_command_line(
                "C:\\Program Files\\x\\tool.cmd",
                &["--model".into(), "gpt-5-codex".into()]
            ),
            "/d /s /c \"\"C:\\Program Files\\x\\tool.cmd\" --model gpt-5-codex\""
        );
    }

    #[test]
    fn direct_exe_shim() {
        let s = [
            "@ECHO off",
            "GOTO start",
            ":find_dp0",
            "SET dp0=%~dp0",
            "EXIT /b",
            ":start",
            "SETLOCAL",
            "CALL :find_dp0",
            "\"%dp0%\\..\\opencode-ai\\bin\\opencode.exe\"   %*",
        ]
        .join("\r\n");
        assert_eq!(
            parse_npm_cmd_shim("C:\\Users\\r\\AppData\\Roaming\\npm\\opencode.cmd", &s),
            target(
                None,
                "C:\\Users\\r\\AppData\\Roaming\\opencode-ai\\bin\\opencode.exe"
            )
        );
        let odd = s.replace("opencode.exe", "opencode.txt");
        assert_eq!(parse_npm_cmd_shim("C:\\npm\\opencode.cmd", &odd), None);
        let via = build_cmd_command_line(
            "C:\\x\\opencode.cmd",
            &["--prompt".into(), "a\n\nHIVE PROTOCOL".into()],
        );
        assert!(via.split('\n').next().unwrap().len() < via.len());
    }

    #[test]
    fn win_path_helpers() {
        assert_eq!(win_dirname("C:\\a\\b.cmd"), "C:\\a");
        assert_eq!(win_dirname("C:\\b.cmd"), "C:\\");
        assert_eq!(win_dirname("b.cmd"), ".");
        assert!(win_is_absolute("C:\\x"));
        assert!(win_is_absolute("\\x"));
        assert!(!win_is_absolute("x\\y"));
        assert_eq!(win_normalize("C:\\a\\..\\b\\.\\c"), "C:\\b\\c");
        assert_eq!(
            win_normalize("\\\\srv\\share\\a\\..\\b"),
            "\\\\srv\\share\\b"
        );
    }

    // ── hive-runtime-path.test.cjs (withHiveRuntimeFallback part) ──
    #[test]
    fn runtime_dir_appended_once() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_string_lossy().into_owned();
        let original = "/usr/local/bin:/usr/bin";
        assert_eq!(with_hive_runtime_fallback(original, None), original);
        assert_eq!(with_hive_runtime_fallback(original, Some(&root)), original);
        let dir = join(&[root.as_str(), "bin", "runtime"]);
        std::fs::create_dir_all(&dir).unwrap();
        let out = with_hive_runtime_fallback(original, Some(&root));
        assert_eq!(out, format!("{original}:{dir}"));
        assert_eq!(with_hive_runtime_fallback(&out, Some(&root)), out);
    }

    // ── utilities ──
    #[test]
    fn utf8_decoding_keeps_partial_sequences() {
        let bytes = "é—x".as_bytes();
        let mut p = bytes[..1].to_vec();
        assert_eq!(decode_utf8(&mut p), "");
        p.extend_from_slice(&bytes[1..3]);
        assert_eq!(decode_utf8(&mut p), "é");
        p.extend_from_slice(&bytes[3..]);
        assert_eq!(decode_utf8(&mut p), "—x");
        let mut bad = vec![b'a', 0xff, b'b'];
        assert_eq!(decode_utf8(&mut bad), "a\u{FFFD}b");
    }

    #[test]
    fn tail_is_bounded() {
        let mut s = "x".repeat(TAIL_MAX + 10) + "END";
        keep_tail(&mut s);
        assert_eq!(s.len(), TAIL_MAX);
        assert!(s.ends_with("END"));
    }

    // ── agent-exit-signal-e2e.test.cjs + real-shell routing ──
    fn wait_for_exit(m: &PtyManager) -> mpsc::Receiver<(String, Option<i32>, PtyExitInfo)> {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        m.set_exit_handler(Arc::new(move |id, code, info| {
            let _ = tx.lock().send((id.to_string(), code, info));
        }));
        rx
    }

    fn sh(id: &str, script: &str) -> SpawnOptions {
        SpawnOptions {
            id: id.into(),
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            command: "/bin/sh".into(),
            args: Some(vec!["-c".into(), script.into()]),
            ..Default::default()
        }
    }

    const T: Duration = Duration::from_secs(10);

    #[test]
    fn data_reaches_owner_sink_and_exit_is_signalled() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        let owner = Arc::new(RecordingSink {
            sink_id: 7,
            ..Default::default()
        });
        let other = Arc::new(RecordingSink {
            sink_id: 8,
            ..Default::default()
        });
        m.attach_web_contents(other.clone());
        let owner_ref: SinkRef = owner.clone();
        let r = m.spawn(sh("p1", "echo hi"), Some(owner_ref.clone()), false);
        assert!(r.ok, "{:?}", r.error);
        let (id, code, info) = rx.recv_timeout(T).expect("exit");
        assert_eq!(id, "p1");
        assert_eq!(code, Some(0));
        assert_eq!(
            info.signal,
            Some(0),
            "node-pty reports signal 0 on a clean exit"
        );
        assert!(info.tail.unwrap().contains("hi"));
        let sent = owner.sent.lock();
        let data: String = sent
            .iter()
            .filter(|(c, _)| c == "pty:data:p1")
            .filter_map(|(_, v)| v.as_str().map(String::from))
            .collect();
        assert!(data.contains("hi"), "{data:?}");
        let exit = sent
            .iter()
            .find(|(c, _)| c == "pty:exit:p1")
            .expect("exit event");
        assert_eq!(exit.1, json!({ "exitCode": 0, "signal": 0 }));
        assert!(other.sent.lock().is_empty(), "owned output must not leak");
        assert!(m.list().is_empty());
        assert_eq!(m.count_by_owner(&owner_ref), 0);
    }

    #[test]
    fn shared_pty_broadcasts_and_ownerless_falls_back() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        let a = Arc::new(RecordingSink {
            sink_id: 1,
            ..Default::default()
        });
        let b = Arc::new(RecordingSink {
            sink_id: 2,
            ..Default::default()
        });
        let primary = Arc::new(RecordingSink {
            sink_id: 3,
            ..Default::default()
        });
        m.attach_web_contents(primary.clone());
        let (ac, bc): (SinkRef, SinkRef) = (a.clone(), b.clone());
        m.set_broadcast_sinks(Arc::new(move |_| vec![ac.clone(), bc.clone()]));
        assert!(m.spawn(sh("god", "echo shared"), Some(a.clone()), true).ok);
        rx.recv_timeout(T).expect("exit");
        assert!(m.spawn(sh("lone", "echo lone"), None, false).ok);
        rx.recv_timeout(T).expect("exit");
        let has = |s: &RecordingSink, ch: &str| s.sent.lock().iter().any(|(c, _)| c == ch);
        assert!(has(&a, "pty:exit:god") && has(&b, "pty:exit:god"));
        assert!(!has(&primary, "pty:exit:god"));
        assert!(has(&primary, "pty:exit:lone"));
        assert!(!has(&a, "pty:exit:lone"));
    }

    #[test]
    fn sigill_forwards_signal_and_tail() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        let r = m.spawn(
            sh(
                "e2e-sigill",
                "echo \"panic(main thread): Illegal instruction\"; sleep 0.2; kill -ILL $$",
            ),
            None,
            false,
        );
        assert!(r.ok, "{:?}", r.error);
        let (id, _code, info) = rx.recv_timeout(T).expect("exit");
        assert_eq!(id, "e2e-sigill");
        assert_eq!(info.signal, Some(4));
        assert!(
            info.tail
                .unwrap_or_default()
                .contains("Illegal instruction")
        );
        assert!(!info.command.unwrap_or_default().is_empty());
    }

    #[test]
    fn concurrent_spawns_of_one_id_start_a_single_pty() {
        let m = Arc::new(PtyManager::new());
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (m, barrier) = (m.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    m.spawn(sh("e2e-race", "sleep 5"), None, false).ok
                })
            })
            .collect();
        let started = handles
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .filter(|ok| *ok)
            .count();
        assert_eq!(started, 1, "one agent id, one process");
        assert_eq!(m.list().len(), 1);
        assert!(m.kill("e2e-race").ok);
        // The reservation is released: the id can be spawned again.
        assert!(m.spawn(sh("e2e-race", "true"), None, false).ok);
    }

    #[test]
    fn a_pty_being_spawned_counts_as_live() {
        let m = PtyManager::new();
        assert!(!m.is_live_or_spawning("e2e-inflight"));
        m.inner.spawning.lock().insert("e2e-inflight".into());
        assert!(m.is_live_or_spawning("e2e-inflight"));
        let dup = m.spawn(sh("e2e-inflight", "true"), None, false);
        assert!(!dup.ok, "a spawn in flight refuses a duplicate");
        assert!(
            m.is_live_or_spawning("e2e-inflight"),
            "the refusal keeps the reservation"
        );
        m.inner.spawning.lock().remove("e2e-inflight");
        assert!(m.spawn(sh("e2e-inflight", "sleep 5"), None, false).ok);
        assert!(m.is_live_or_spawning("e2e-inflight"));
        assert!(m.kill("e2e-inflight").ok);
        assert!(!m.is_live_or_spawning("e2e-inflight"));
    }

    #[test]
    fn redraw_makes_the_program_see_a_size_change_and_ends_at_its_size() {
        let m = PtyManager::new();
        let sink = Arc::new(RecordingSink {
            sink_id: 1,
            ..Default::default()
        });
        let sref: SinkRef = sink.clone();
        let script = "trap 'echo WINCH:$(stty size)' WINCH; echo READY; \
                      while :; do sleep 0.02; done";
        assert!(m.spawn(sh("e2e-redraw", script), Some(sref), false).ok);
        let output = || -> String {
            sink.sent
                .lock()
                .iter()
                .filter_map(|(_, v)| v.as_str().map(String::from))
                .collect()
        };
        let wait_for = |needle: &str| {
            let start = std::time::Instant::now();
            while !output().contains(needle) {
                assert!(start.elapsed() < T, "no {needle:?} in {:?}", output());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for("READY");
        assert!(m.resize("e2e-redraw", 120, 40).ok);
        wait_for("WINCH:40 120");
        sink.sent.lock().clear();
        // A same-size resize raises nothing; redraw must still reach the program.
        assert!(m.redraw("e2e-redraw").ok);
        wait_for("WINCH:39 120");
        wait_for("WINCH:40 120");
        let size = m
            .get("e2e-redraw")
            .unwrap()
            .master
            .lock()
            .get_size()
            .unwrap();
        assert_eq!((size.cols, size.rows), (120, 40));
        assert!(m.kill("e2e-redraw").ok);
    }

    #[test]
    fn non_zero_exit_is_a_code() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        assert!(
            m.spawn(
                sh("e2e-code", "echo \"command not found\"; exit 127"),
                None,
                false
            )
            .ok
        );
        let (_, code, info) = rx.recv_timeout(T).expect("exit");
        assert_eq!(code, Some(127));
        assert_eq!(info.signal, Some(0));
        assert!(info.tail.unwrap_or_default().contains("command not found"));
    }

    #[test]
    fn write_resize_kill_and_errors() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        let sink = Arc::new(RecordingSink {
            sink_id: 1,
            ..Default::default()
        });
        let sref: SinkRef = sink.clone();
        assert!(
            m.spawn(
                sh("cat", "read line; echo got:$line; sleep 5"),
                Some(sref.clone()),
                false
            )
            .ok
        );
        let dup = m.spawn(sh("cat", "true"), None, false);
        assert!(!dup.ok);
        assert_eq!(dup.error.as_deref(), Some("pty already exists for id cat"));
        assert_eq!(m.count_by_owner(&sref), 1);
        assert!(m.resize("cat", 120, 40).ok);
        assert!(m.redraw("cat").ok);
        assert!(m.write("cat", "ping\r").ok);
        let start = std::time::Instant::now();
        loop {
            let all: String = sink
                .sent
                .lock()
                .iter()
                .filter_map(|(_, v)| v.as_str().map(String::from))
                .collect();
            if all.contains("got:ping") {
                break;
            }
            assert!(start.elapsed() < T, "no echo: {all:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(m.last_output_at("cat").is_some());
        assert!(m.idle_for("cat").unwrap() >= 0);
        let l = m.list();
        assert_eq!(l.len(), 1);
        assert!(l[0].has_output && l[0].pid > 0);
        assert!(m.kill("cat").ok);
        assert!(m.list().is_empty());
        // An explicit kill removes the session first: no exit handler, no pty:exit.
        assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
        assert!(!sink.sent.lock().iter().any(|(c, _)| c == "pty:exit:cat"));
        assert_eq!(m.kill("cat").error.as_deref(), Some("no pty: cat"));
        assert_eq!(m.write("x", "y").error.as_deref(), Some("no pty: x"));
        assert_eq!(m.resize("x", 1, 1).error.as_deref(), Some("no pty: x"));
        let bad = m.spawn(
            SpawnOptions {
                cwd: "/nonexistent/dir".into(),
                ..sh("bad", "true")
            },
            None,
            false,
        );
        assert_eq!(
            bad.error.as_deref(),
            Some("cwd does not exist: /nonexistent/dir")
        );
    }

    #[test]
    fn kill_all_suppresses_teardown_and_respawn_reuses_id() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        assert!(m.spawn(sh("r", "sleep 5"), None, false).ok);
        assert!(m.kill("r").ok);
        // Same id respawned right away: the old process's exit must not touch it.
        assert!(m.spawn(sh("r", "sleep 5"), None, false).ok);
        assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
        assert_eq!(m.list().len(), 1);
        m.kill_all();
        assert!(m.list().is_empty());
        assert!(rx.recv_timeout(Duration::from_millis(800)).is_err());
    }

    #[test]
    fn shell_script_runs_instead_of_command() {
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        let r = m.spawn(
            SpawnOptions {
                command: "definitely-not-installed-cli".into(),
                shell_script: Some("echo installing; exit 3".into()),
                ..sh("inst", "")
            },
            None,
            false,
        );
        assert!(r.ok, "{:?}", r.error);
        let (_, code, info) = rx.recv_timeout(T).expect("exit");
        assert_eq!(code, Some(3));
        assert!(info.tail.unwrap_or_default().contains("installing"));
        assert!(!m.is_command_available("definitely;not"));
        assert!(m.is_command_available("/bin/sh"));
        assert_eq!(m.command_path("/bin/sh").as_deref(), Some("/bin/sh"));
    }

    #[test]
    fn destroyed_sink_is_skipped() {
        struct Dead;
        impl Sink for Dead {
            fn id(&self) -> u32 {
                9
            }
            fn send(&self, _: &str, _: Value) {
                panic!("send on a destroyed sink");
            }
            fn is_destroyed(&self) -> bool {
                true
            }
        }
        let m = PtyManager::new();
        let rx = wait_for_exit(&m);
        assert!(m.spawn(sh("d", "echo x"), Some(Arc::new(Dead)), false).ok);
        rx.recv_timeout(T).expect("exit");
    }
}
