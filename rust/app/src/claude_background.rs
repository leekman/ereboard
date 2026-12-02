//! Port of `src/main/claudeBackground.ts`: release a Claude Code session held by the
//! background daemon before `--resume` attaches to it.
//!
//! API publique :
//! - `release_background_session(claude_bin, session_id) -> bool` (blocking, up to 2×8 s)

use serde_json::Value;
use std::process::Command;
use std::time::Duration;

/// `claude agents --json` → if `session_id` is held by a background process, `claude
/// stop <id>`. True when a session was stopped. Best-effort.
pub fn release_background_session(claude_bin: &str, session_id: &str) -> bool {
    let Some(out) = run(claude_bin, &["agents", "--json"]) else {
        return false;
    };
    let Ok(sessions) = serde_json::from_str::<Value>(&out) else {
        return false;
    };
    let Some(arr) = sessions.as_array() else {
        return false;
    };
    let held = arr.iter().find(|s| {
        s.is_object()
            && s.get("sessionId").and_then(Value::as_str) == Some(session_id)
            && s.get("kind").and_then(Value::as_str) == Some("background")
            && s.get("pid").is_some_and(Value::is_number)
    });
    let Some(held) = held else { return false };
    let id = held
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(session_id);
    run(claude_bin, &["stop", id]).is_some()
}

/// `execFile(bin, args, { timeout: 8000 })`: stdout, or `None` on any error/non-zero exit.
fn run(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    run_with_timeout(cmd, Duration::from_millis(8000))
}

fn run_with_timeout(mut cmd: Command, timeout: Duration) -> Option<String> {
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut s);
        let _ = tx.send(s);
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break None,
        }
    }?;
    if !status.success() {
        return None;
    }
    let buf = rx.recv_timeout(Duration::from_millis(500)).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake_claude(dir: &std::path::Path, agents_json: &str) -> String {
        let p = dir.join("claude");
        let log = dir.join("log");
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\nif [ \"$1\" = agents ]; then printf '%s' '{}'; fi\n",
                log.display(),
                agents_json
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn stops_a_held_background_session() {
        let d = tempfile::tempdir().unwrap();
        let bin = fake_claude(
            d.path(),
            r#"[{"id":"bg1","sessionId":"s1","kind":"background","pid":12}]"#,
        );
        assert!(release_background_session(&bin, "s1"));
        let log = std::fs::read_to_string(d.path().join("log")).unwrap();
        assert!(log.contains("stop bg1"));
    }

    #[test]
    fn ignores_foreground_missing_or_bad_json() {
        let d = tempfile::tempdir().unwrap();
        let bin = fake_claude(
            d.path(),
            r#"[{"sessionId":"s1","kind":"interactive","pid":12},{"sessionId":"s2","kind":"background","pid":null}]"#,
        );
        assert!(!release_background_session(&bin, "s1"));
        assert!(!release_background_session(&bin, "s2"));
        let d2 = tempfile::tempdir().unwrap();
        let bin2 = fake_claude(d2.path(), "not json");
        assert!(!release_background_session(&bin2, "s1"));
        assert!(!release_background_session("/nonexistent/claude", "s1"));
    }
}
