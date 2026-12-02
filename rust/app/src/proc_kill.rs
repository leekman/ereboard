//! Port of `src/main/procKill.ts`: process-tree termination (PID-release hardening).
//!
//! API publique :
//! - `KILL_GRACE_MS`
//! - `is_alive(pid) -> bool`
//! - `hard_kill_tree(pid)`
//! - `group_members(pgid) -> Option<HashMap<i32, String>>`
//! - `should_sweep(before, after) -> bool`
//! - `ensure_killed(pid, grace_ms)` (the delayed sweep runs on a detached thread,
//!   the stand-in for the original's unref'd timer: it never keeps the app alive)

use regex::Regex;
use std::collections::HashMap;
use std::process::Command;
use std::time::Duration;

/// Grace between the polite signal and the SIGKILL escalation.
pub const KILL_GRACE_MS: u64 = 4_000;

/// Is the process still alive? Signal 0 probes without touching it.
pub fn is_alive(pid: i32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: kill(2) with signal 0 only checks for existence/permission.
        unsafe { libc::kill(pid, 0) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Forcefully kill pid and its descendants NOW. Group-SIGKILL on POSIX (falls back to
/// the single pid when the group id is gone); `taskkill /T /F` on Windows.
pub fn hard_kill_tree(pid: i32) {
    if pid <= 0 {
        return;
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(unix)]
    {
        // SAFETY: plain kill(2) calls on a positive pid / its negated group id.
        unsafe {
            if libc::kill(-pid, libc::SIGKILL) != 0 {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

/// Snapshot the live members of process group `pgid` as pid -> start time (`lstart`).
/// `None` when `ps` itself fails: callers treat it as "cannot verify".
pub fn group_members(pgid: i32) -> Option<HashMap<i32, String>> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,pgid=,lstart="])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let re = Regex::new(r"^\s*(\d+)\s+(\d+)\s+(.+\S)\s*$").ok()?;
    let mut map = HashMap::new();
    for line in String::from_utf8_lossy(&out.stdout).split('\n') {
        if let Some(c) = re.captures(line) {
            let g: i64 = c[2].parse().unwrap_or(-1);
            if g == pgid as i64
                && let Ok(p) = c[1].parse::<i32>()
            {
                map.insert(p, c[3].to_string());
            }
        }
    }
    Some(map)
}

/// Whether the delayed sweep may group-SIGKILL: only when the group still holds a member
/// of the original snapshot (same pid AND start time). `None` on either side: sweep.
pub fn should_sweep(
    before: Option<&HashMap<i32, String>>,
    after: Option<&HashMap<i32, String>>,
) -> bool {
    let (Some(before), Some(after)) = (before, after) else {
        return true;
    };
    if after.is_empty() {
        return false;
    }
    after
        .iter()
        .any(|(pid, started)| before.get(pid) == Some(started))
}

/// After a graceful kill, wait `grace_ms` then sweep the process tree, unless the
/// group was recycled meanwhile (see `should_sweep`).
pub fn ensure_killed(pid: Option<i32>, grace_ms: u64) {
    let Some(pid) = pid else { return };
    if pid <= 0 {
        return;
    }
    if cfg!(windows) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(grace_ms));
            hard_kill_tree(pid);
        });
        return;
    }
    let before = group_members(pid);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(grace_ms));
        if should_sweep(before.as_ref(), group_members(pid).as_ref()) {
            hard_kill_tree(pid);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(pairs: &[(i32, &str)]) -> HashMap<i32, String> {
        pairs.iter().map(|(p, s)| (*p, s.to_string())).collect()
    }

    #[test]
    fn should_sweep_rules() {
        assert!(should_sweep(None, Some(&m(&[]))));
        assert!(should_sweep(Some(&m(&[])), None));
        assert!(!should_sweep(Some(&m(&[(1, "a")])), Some(&m(&[]))));
        assert!(should_sweep(
            Some(&m(&[(1, "a"), (2, "b")])),
            Some(&m(&[(2, "b")]))
        ));
        // pgid recycled: same pid, different start time
        assert!(!should_sweep(Some(&m(&[(1, "a")])), Some(&m(&[(1, "z")]))));
    }

    #[test]
    fn hard_kill_tree_kills_a_group() {
        // A group leader, like a pty child (setsid): the group kill must reach it even
        // when the runner has recycled-pid groups around.
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30"]);
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().expect("spawn sh");
        let pid = child.id() as i32;
        assert!(is_alive(pid));
        assert!(group_members(std::process::id() as i32).is_some());
        hard_kill_tree(pid);
        let st = child.wait().expect("wait");
        assert!(!st.success());
        assert!(!is_alive(pid));
        hard_kill_tree(0);
        ensure_killed(None, 0);
    }
}
