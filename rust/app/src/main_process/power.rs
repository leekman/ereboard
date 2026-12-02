//! Surviving sleep: `power:resume`.
//!
//! Electron's `powerMonitor` (resume / unlock-screen / suspend / lock-screen) has no
//! Tauri counterpart. A wake is detected instead as a clock jump on a 15 s tick: the
//! monotonic clock (tokio `Instant`) stops during system sleep on macOS and Linux while
//! the wall clock keeps running, so a tick whose wall-clock gap exceeds its monotonic
//! gap by more than 30 s means the machine slept that long. Limits: a screen lock
//! without sleep is not seen (nothing froze, nothing to re-arm), and a manual wall
//! clock change forward of more than 30 s reads as a wake (the catch-up is harmless:
//! every re-arm below is clear-then-set).

use super::runtime::{Hive, floor_sinks, hive_pty_ids, spawn_task, sync_keep_awake};
use super::state::{HARNESSES, PTY, app, floor_label};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::AbortHandle;

/// Cadence of the wake watch.
const TICK_MS: u64 = 15_000;
/// Wall-clock gap beyond the monotonic one that counts as a sleep.
const WAKE_GAP_MS: i64 = 30_000;
/// Grace before judging PTYs wedged after a wake.
const HEALTH_DELAY_MS: u64 = 15_000;

/// How long the machine slept between two ticks, if it did.
pub fn sleep_gap(wall_delta_ms: i64, mono_delta_ms: i64) -> Option<i64> {
    let gap = wall_delta_ms - mono_delta_ms;
    (gap > WAKE_GAP_MS).then_some(gap)
}

fn wall_ms() -> i64 {
    crate::worker_wake::now_ms()
}

/// Watch for wakes for the app's lifetime.
pub fn start_wake_watch() {
    spawn_task(async {
        let mut last_wall = wall_ms();
        let mut last_mono = tokio::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(TICK_MS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let (wall, mono) = (wall_ms(), tokio::time::Instant::now());
            let mono_delta = mono.duration_since(last_mono).as_millis() as i64;
            if let Some(gap) = sleep_gap(wall - last_wall, mono_delta) {
                log::info!("[power] suspend detected (~{}s) — system woke", gap / 1000);
                // lastSuspendAt ≈ the last tick before the sleep.
                on_system_resume("resume", Some(wall - last_wall));
            }
            last_wall = wall;
            last_mono = mono;
        }
    });
}

static RESUME_HEALTH: Lazy<Mutex<Option<AbortHandle>>> = Lazy::new(|| Mutex::new(None));

/// Re-arm everything that ran on a frozen timer, then health-check the terminals.
pub fn on_system_resume(reason: &'static str, away_ms: Option<i64>) {
    log::info!("[power] {reason} — re-arming scheduler, beats, router, keep-awake");
    super::schedule::sync_missions();
    super::schedule::sync_context_triggers();
    let all = HARNESSES.all();
    for h in &all {
        super::workers::arm_runtime_beats(h);
    }
    // The hive router froze too: re-arm it and flush the backlog at once.
    let routers = all.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for h in routers {
            h.hive.stop_router();
            h.hive.start_router(1500);
            match h.hive.route_once() {
                Ok(n) if n > 0 => {
                    log::info!(
                        "[power] {reason} — flushed {n} queued hive message(s) ({})",
                        h.key
                    )
                }
                Ok(_) => {}
                Err(e) => log::error!("[power] router re-arm on resume: {e}"),
            }
        }
    });
    sync_keep_awake();
    let task = spawn_task(async move {
        tokio::time::sleep(Duration::from_millis(HEALTH_DELAY_MS)).await;
        *RESUME_HEALTH.lock() = None;
        for h in HARNESSES.all() {
            health_check_ptys(&h, reason, away_ms);
        }
    });
    if let Some(prev) = RESUME_HEALTH.lock().replace(task.abort_handle()) {
        prev.abort();
    }
}

fn pid_alive(pid: i64) -> bool {
    #[cfg(unix)]
    {
        // Signal 0 is a pure existence probe; EPERM still means alive.
        let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
        r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

/// Probe each live PTY of the hive and tell ONE floor of it which did not survive.
fn health_check_ptys(h: &Arc<Hive>, reason: &str, away_ms: Option<i64>) {
    let ids = hive_pty_ids(h.home());
    let ptys: Vec<_> = PTY
        .list()
        .into_iter()
        .filter(|p| ids.contains(&p.id))
        .collect();
    let dead: Vec<String> = ptys
        .iter()
        .filter(|p| p.pid > 0 && !pid_alive(p.pid))
        .map(|p| p.id.clone())
        .collect();
    let away = away_ms.map_or(String::new(), |a| format!(" (away ~{}s)", a / 1000));
    if dead.is_empty() {
        log::info!(
            "[power] {reason}{away} ({}): {} PTY(s) healthy",
            h.key,
            ptys.len()
        );
    } else {
        log::warn!(
            "[power] {reason}{away} ({}): {}/{} PTY(s) look wedged (process gone): {}",
            h.key,
            dead.len(),
            ptys.len(),
            dead.join(", ")
        );
        super::schedule::native_toast(
            "Agents need a restart",
            &format!(
                "{} agent terminal(s) didn't survive sleep — re-open them to resume.",
                dead.len()
            ),
        );
    }
    let floors: Vec<u32> = floor_sinks(h.home()).iter().map(|s| s.id()).collect();
    let focused = super::windows::live_web_contents();
    let target = focused
        .filter(|f| floors.contains(f))
        .or_else(|| floors.first().copied());
    if let (Some(f), Some(app)) = (target, app()) {
        crate::events::emit_to(
            &app,
            &floor_label(f),
            "power:resume",
            json!({ "reason": reason, "awayMs": away_ms, "dead": dead, "total": ptys.len() }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_is_a_clock_jump() {
        assert_eq!(sleep_gap(15_000, 15_000), None);
        assert_eq!(sleep_gap(44_000, 15_000), None);
        assert_eq!(sleep_gap(615_000, 15_000), Some(600_000));
        // A stalled process (both clocks advance together) is not a sleep.
        assert_eq!(sleep_gap(120_000, 119_000), None);
    }

    #[test]
    fn own_pid_is_alive() {
        assert!(pid_alive(std::process::id() as i64));
    }
}
