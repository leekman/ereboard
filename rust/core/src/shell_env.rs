//! Port of `src/main/shellEnv.ts`: the user's login-shell PATH and command resolution,
//! for headless children that must see the same PATH as the interactive shell.
//!
//! API publique :
//! - `capture_from_login_shell(script) -> Option<String>` (memoised on success)
//! - `user_shell_path() -> String` (cached for the process)
//! - `is_safe_command_name(command) -> bool`
//! - `windows_fallback_candidates(command, env) -> Vec<String>`
//! - `resolve_command(command) -> String`

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

static CACHED_PATH: Mutex<Option<String>> = Mutex::new(None);
static SHELL_CAPTURE: Lazy<Mutex<HashMap<String, String>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static SAFE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._+-]+$").expect("static regex"));

/// Run `script` in the user's interactive login shell and return only what the
/// script printed (fenced between two markers). `None` when the shell fails or the
/// fence never appears. Successful captures are memoised.
pub fn capture_from_login_shell(script: &str) -> Option<String> {
    if let Some(v) = SHELL_CAPTURE.lock().get(script) {
        return Some(v.clone());
    }
    let value = capture_from_login_shell_uncached(script);
    if let Some(v) = &value {
        SHELL_CAPTURE.lock().insert(script.to_string(), v.clone());
    }
    value
}

/// `spawnSync(..., { timeout })`: runs `cmd`, kills it after `timeout`, returns stdout.
pub(crate) fn output_with_timeout(cmd: Command, timeout: Duration) -> Option<String> {
    run_with_timeout(cmd, timeout, true).map(|(_, out)| out)
}

/// `spawnSync`/`execFileSync` with a timeout: `(status, stdout)`, `status` being `None`
/// when the timeout fired. `own_group` puts the child in its own process group so the
/// timeout can kill its grandchildren too; Node did not, so a login shell (`zsh -i`,
/// which may grab the terminal) runs without it.
pub(crate) fn run_with_timeout(
    mut cmd: Command,
    timeout: Duration,
    own_group: bool,
) -> Option<(Option<std::process::ExitStatus>, String)> {
    #[cfg(unix)]
    if own_group {
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    }
    #[cfg(not(unix))]
    let _ = own_group;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buf);
        let _ = tx.send(buf);
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() >= timeout => {
                // Kill the whole group: a grandchild holding the pipe would block the read.
                #[cfg(unix)]
                if own_group {
                    crate::proc_kill::hard_kill_tree(child.id() as i32);
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break None,
        }
    };
    let buf = rx.recv_timeout(Duration::from_millis(500)).ok()?;
    Some((status, String::from_utf8_lossy(&buf).into_owned()))
}

fn capture_from_login_shell_uncached(script: &str) -> Option<String> {
    let mark = "__MD_SHELL_FENCE__";
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut cmd = Command::new(shell);
    cmd.args([
        "-ilc",
        &format!("printf %s {mark}; {script}; printf %s {mark}"),
    ]);
    let out = run_with_timeout(cmd, Duration::from_millis(3000), false)
        .map(|(_, out)| out)
        .unwrap_or_default();
    let start = out.find(mark)?;
    let end = out.rfind(mark)?;
    if end <= start {
        return None;
    }
    Some(out[start + mark.len()..end].to_string())
}

/// The user's interactive-shell PATH, queried once and cached for the session.
pub fn user_shell_path() -> String {
    if let Some(p) = CACHED_PATH.lock().clone() {
        return p;
    }
    let env_path = std::env::var("PATH").unwrap_or_default();
    let p = if cfg!(windows) {
        env_path
    } else {
        match capture_from_login_shell("printf %s \"$PATH\"").map(|s| s.trim().to_string()) {
            Some(s) if !s.is_empty() && !s.contains('\n') => s,
            _ => env_path,
        }
    };
    *CACHED_PATH.lock() = Some(p.clone());
    p
}

/// A plain executable name (`[A-Za-z0-9._+-]+`), the only shape resolved against PATH.
pub fn is_safe_command_name(command: &str) -> bool {
    SAFE_NAME.is_match(command)
}

/// Windows fallback candidates (the provider-specific location list is empty in the
/// original, so only the generic npm/Claude ones remain).
pub fn windows_fallback_candidates(command: &str, env: &HashMap<String, String>) -> Vec<String> {
    let get = |k: &str| env.get(k).cloned();
    let app_data = get("APPDATA").unwrap_or_default();
    let local_app_data = get("LOCALAPPDATA").unwrap_or_default();
    let home = get("USERPROFILE")
        .or_else(|| get("HOME"))
        .unwrap_or_default();
    vec![
        format!("{app_data}\\npm\\{command}.cmd"),
        format!("{app_data}\\npm\\{command}"),
        format!("{local_app_data}\\Programs\\claude\\{command}.exe"),
        format!("{home}\\.claude\\local\\{command}.cmd"),
        format!("{home}\\.claude\\local\\{command}"),
    ]
}

/// Resolve a bare command against the user's PATH + common install locations.
/// Paths and non-plain names come back unchanged.
pub fn resolve_command(command: &str) -> String {
    if command.contains('/') || command.contains('\\') {
        return command.to_string();
    }
    if !is_safe_command_name(command) {
        return command.to_string();
    }
    if cfg!(windows) {
        let mut cmd = Command::new("where");
        cmd.arg(command);
        if let Some(out) = output_with_timeout(cmd, Duration::from_millis(3000)) {
            let first = out.trim().lines().next().unwrap_or("").to_string();
            if !first.is_empty() && Path::new(&first).exists() {
                return first;
            }
        }
        let env: HashMap<String, String> = std::env::vars().collect();
        for c in windows_fallback_candidates(command, &env) {
            if Path::new(&c).exists() {
                return c;
            }
        }
        return command.to_string();
    }
    if let Some(which) = capture_from_login_shell(&format!("which {command}"))
        && let Some(p) = which
            .trim()
            .split('\n')
            .map(str::trim)
            .rfind(|l| !l.is_empty())
        && Path::new(p).exists()
    {
        return p.to_string();
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates = [
        format!("/opt/homebrew/bin/{command}"),
        format!("/usr/local/bin/{command}"),
        format!("{home}/.local/bin/{command}"),
        format!("{home}/.claude/local/{command}"),
        format!("{home}/.volta/bin/{command}"),
    ];
    for c in candidates {
        if Path::new(&c).exists() {
            return c;
        }
    }
    command.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legit_names_accepted() {
        for n in [
            "claude",
            "codex",
            "grok",
            "kimi",
            "agy",
            "qwen",
            "opencode",
            "crush",
            "pi",
            "copilot",
            "cursor-agent",
            "node",
            "npm",
            "node.js",
            "a_b+c",
        ] {
            assert!(is_safe_command_name(n), "{n}");
        }
    }

    #[test]
    fn bad_names_rejected() {
        for b in [
            "claude;rest",
            "claude&&rest",
            "claude|rest",
            "x`rest`",
            "$(rest)",
            "claude>rest",
            "claude rest",
            "claude\trest",
            "claude$IFS",
            "a&b",
            "",
            "/usr/bin/claude",
            "./claude",
            "a\\b",
        ] {
            assert!(!is_safe_command_name(b), "{b:?}");
        }
    }

    #[test]
    fn resolve_command_returns_non_plain_unchanged() {
        // `touch` would land in the current directory, where the probe looks.
        let probe = std::env::current_dir().unwrap().join("md_wiring_probe");
        let non_plain = format!("claude;touch {}", "md_wiring_probe");
        assert_eq!(resolve_command(&non_plain), non_plain);
        assert!(!probe.exists());
        assert_eq!(resolve_command("/bin/sh"), "/bin/sh");
    }

    #[test]
    fn windows_generic_fallback_order() {
        let env: HashMap<String, String> = [
            ("APPDATA", "C:\\Users\\Tester\\AppData\\Roaming"),
            ("LOCALAPPDATA", "C:\\Users\\Tester\\AppData\\Local"),
            ("USERPROFILE", "C:\\Users\\Tester"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        for c in ["codex", "opencode", "gemini", "claude", "agy"] {
            assert_eq!(
                windows_fallback_candidates(c, &env),
                vec![
                    format!("C:\\Users\\Tester\\AppData\\Roaming\\npm\\{c}.cmd"),
                    format!("C:\\Users\\Tester\\AppData\\Roaming\\npm\\{c}"),
                    format!("C:\\Users\\Tester\\AppData\\Local\\Programs\\claude\\{c}.exe"),
                    format!("C:\\Users\\Tester\\.claude\\local\\{c}.cmd"),
                    format!("C:\\Users\\Tester\\.claude\\local\\{c}"),
                ]
            );
        }
    }

    #[test]
    fn output_with_timeout_kills_slow_child() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "printf hi; sleep 5"]);
        let t = Instant::now();
        let out = output_with_timeout(cmd, Duration::from_millis(200)).unwrap();
        assert_eq!(out, "hi");
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
