//! Port of `src/main/workerWake.ts`: main-process inbox-wake watchdog for workers (#151).
//!
//! API publique :
//! - `worker_wake_nudge() -> String` (the `WORKER_WAKE_NUDGE` constant, derived from
//!   `inbox_nudge_text([])`), `WORKER_WAKE_*` constants (ms)
//! - `HookClass`, `classify_hook(event, message) -> Option<HookClass>`
//! - `is_turn_hook(event) -> bool`
//! - `WorkerWakeFacts`, `WorkerWakeHold`
//! - `is_stalled_worker(facts, now) -> bool`
//! - `WorkerWakeWatchdog` : `note_spawn`, `note_hook`, `turn_hook_at`, `forget`, `explain`,
//!   `decide`, `should_report_hold`, `last_nudge`
//! - `now_ms()` (`Date.now()`)
//!
//! Timestamps are epoch milliseconds (`i64`); the original's `now = Date.now()` defaults
//! become an explicit argument.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// The exact nudge the renderer's inbox-wake loop would have typed (no ids).
pub fn worker_wake_nudge() -> String {
    shared_core::port::inbox_nudge_text(vec![]).unwrap_or_default()
}

pub const WORKER_WAKE_IDLE_MS: i64 = 12_000;
pub const WORKER_WAKE_BOOT_GRACE_MS: i64 = 35_000;
pub const WORKER_WAKE_COOLDOWN_MS: i64 = 60_000;
pub const WORKER_WAKE_HITL_REARM_MS: i64 = 5 * 60_000;
pub const WORKER_WAKE_STALL_MS: i64 = 90_000;
pub const WORKER_WAKE_REPORT_MS: i64 = 60_000;

/// `Date.now()`.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HookClass {
    NeedsHuman,
    Idle,
}

pub fn classify_hook(event: Option<&str>, message: Option<&str>) -> Option<HookClass> {
    if event != Some("Notification") {
        return None;
    }
    let msg = message.unwrap_or("").to_lowercase();
    let idle_waiting = msg.is_empty()
        || msg.contains("waiting for your input")
        || msg.contains("is idle")
        || msg.contains("waiting for input");
    let needs_human = msg.contains("permission")
        || msg.contains("approve")
        || msg.contains("confirm")
        || msg.contains("needs your");
    if needs_human && !idle_waiting {
        Some(HookClass::NeedsHuman)
    } else {
        Some(HookClass::Idle)
    }
}

/// A hook event that proves the CLI took a turn.
pub fn is_turn_hook(event: Option<&str>) -> bool {
    matches!(
        event,
        Some(
            "UserPromptSubmit"
                | "PreToolUse"
                | "PostToolUse"
                | "PostToolUseFailure"
                | "Stop"
                | "StopFailure"
                | "SubagentStart"
                | "SubagentStop"
        )
    )
}

/// One worker's live facts, gathered by the caller each beat.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerWakeFacts {
    pub agent_id: String,
    #[serde(default)]
    pub is_god: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pty_id: Option<String>,
    pub last_output_at: i64,
    pub inbox_ids: Vec<String>,
    pub auto_delivery_paused: bool,
    pub paused: bool,
    pub halted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_mail_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkerWakeHold {
    God,
    NoMail,
    NoPty,
    DeliveryPaused,
    Paused,
    Halted,
    Booting,
    MidTurn,
    BootGrace,
    Hitl,
    Announced,
    Cooldown,
}

fn live_inbox_ids(f: &WorkerWakeFacts) -> HashSet<String> {
    f.inbox_ids
        .iter()
        .filter(|id| !id.is_empty())
        .cloned()
        .collect()
}

/// Mail has waited `WORKER_WAKE_STALL_MS` with no session activity since it landed.
pub fn is_stalled_worker(f: &WorkerWakeFacts, now: i64) -> bool {
    let mail_at = f.oldest_mail_at.unwrap_or(0);
    if mail_at <= 0 || live_inbox_ids(f).is_empty() {
        return false;
    }
    if now - mail_at < WORKER_WAKE_STALL_MS {
        return false;
    }
    f.last_activity_at.unwrap_or(0) < mail_at
}

#[derive(Debug, Default)]
pub struct WorkerWakeWatchdog {
    spawned_at: HashMap<String, i64>,
    last_nudge_at: HashMap<String, i64>,
    announced_inbox_ids: HashMap<String, HashSet<String>>,
    last_human_needs_at: HashMap<String, i64>,
    hook_seen_at: HashMap<String, i64>,
    last_turn_hook_at: HashMap<String, i64>,
    last_hold_report_at: HashMap<String, i64>,
}

impl WorkerWakeWatchdog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a PTY spawn so its boot sequence is left alone.
    pub fn note_spawn(&mut self, pty_id: &str, at: i64) {
        self.spawned_at.insert(pty_id.to_string(), at);
    }

    /// Feed hook events: a HITL prompt blocks nudges; a turn-proving event is activity.
    pub fn note_hook(
        &mut self,
        agent_id: Option<&str>,
        event: Option<&str>,
        message: Option<&str>,
        at: i64,
    ) {
        let Some(agent_id) = agent_id.filter(|a| !a.is_empty()) else {
            return;
        };
        self.hook_seen_at.insert(agent_id.to_string(), at);
        if is_turn_hook(event) && at > self.turn_hook_at(agent_id) {
            self.last_turn_hook_at.insert(agent_id.to_string(), at);
        }
        if classify_hook(event, message) == Some(HookClass::NeedsHuman) {
            self.last_human_needs_at.insert(agent_id.to_string(), at);
        }
    }

    /// When the agent's hooks last proved a turn, or 0.
    pub fn turn_hook_at(&self, agent_id: &str) -> i64 {
        self.last_turn_hook_at.get(agent_id).copied().unwrap_or(0)
    }

    fn is_stalled(&self, f: &WorkerWakeFacts, now: i64) -> bool {
        if !self.hook_seen_at.contains_key(&f.agent_id) {
            return false;
        }
        let last = f
            .last_activity_at
            .unwrap_or(0)
            .max(self.turn_hook_at(&f.agent_id));
        let merged = WorkerWakeFacts {
            last_activity_at: Some(last),
            ..f.clone()
        };
        is_stalled_worker(&merged, now)
    }

    /// Forget per-agent state (e.g. the agent's PTY was closed).
    pub fn forget(&mut self, agent_id: &str, pty_id: Option<&str>) {
        self.last_nudge_at.remove(agent_id);
        self.announced_inbox_ids.remove(agent_id);
        self.last_human_needs_at.remove(agent_id);
        self.hook_seen_at.remove(agent_id);
        self.last_turn_hook_at.remove(agent_id);
        self.last_hold_report_at.remove(agent_id);
        if let Some(p) = pty_id.filter(|p| !p.is_empty()) {
            self.spawned_at.remove(p);
        }
    }

    /// Why this worker is held right now, or `None` when it should be nudged. Pure.
    pub fn explain(&self, f: &WorkerWakeFacts, now: i64) -> Option<WorkerWakeHold> {
        use WorkerWakeHold::*;
        let inbox_ids = live_inbox_ids(f);
        if inbox_ids.is_empty() {
            return Some(NoMail);
        }
        if f.is_god {
            return Some(God);
        }
        let Some(pty_id) = f.pty_id.as_deref().filter(|p| !p.is_empty()) else {
            return Some(NoPty);
        };
        if f.auto_delivery_paused {
            return Some(DeliveryPaused);
        }
        if f.paused {
            return Some(Paused);
        }
        if f.halted {
            return Some(Halted);
        }
        let stalled = self.is_stalled(f, now);
        if f.last_output_at <= 0 && !stalled {
            return Some(Booting);
        }
        if now - f.last_output_at < WORKER_WAKE_IDLE_MS && !stalled {
            return Some(MidTurn);
        }
        let spawned = self.spawned_at.get(pty_id).copied().unwrap_or(0);
        if spawned > 0 && now - spawned < WORKER_WAKE_BOOT_GRACE_MS {
            return Some(BootGrace);
        }
        let last_human = self
            .last_human_needs_at
            .get(&f.agent_id)
            .copied()
            .unwrap_or(0);
        if last_human > 0 && now - last_human < WORKER_WAKE_HITL_REARM_MS {
            return Some(Hitl);
        }
        if let Some(announced) = self.announced_inbox_ids.get(&f.agent_id)
            && !stalled
            && !inbox_ids.iter().any(|id| !announced.contains(id))
        {
            return Some(Announced);
        }
        let last_nudge = self.last_nudge(&f.agent_id);
        if last_nudge > 0 && now - last_nudge < WORKER_WAKE_COOLDOWN_MS {
            return Some(Cooldown);
        }
        None
    }

    /// The worker ids to nudge right now, in input order. Remembers what it announced
    /// and when; a drained inbox forgets the announcement.
    pub fn decide(&mut self, facts: &[WorkerWakeFacts], now: i64) -> Vec<String> {
        let mut out = Vec::new();
        for f in facts {
            let inbox_ids = live_inbox_ids(f);
            if inbox_ids.is_empty() {
                self.announced_inbox_ids.remove(&f.agent_id);
                continue;
            }
            if self.explain(f, now).is_some() {
                continue;
            }
            self.last_nudge_at.insert(f.agent_id.clone(), now);
            self.announced_inbox_ids
                .insert(f.agent_id.clone(), inbox_ids);
            out.push(f.agent_id.clone());
        }
        out
    }

    /// True once per `WORKER_WAKE_COOLDOWN_MS` per worker — the beat's log gate.
    pub fn should_report_hold(&mut self, agent_id: &str, now: i64) -> bool {
        let last = self.last_hold_report_at.get(agent_id).copied().unwrap_or(0);
        if last > 0 && now - last < WORKER_WAKE_COOLDOWN_MS {
            return false;
        }
        self.last_hold_report_at.insert(agent_id.to_string(), now);
        true
    }

    pub fn last_nudge(&self, agent_id: &str) -> i64 {
        self.last_nudge_at.get(agent_id).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::WorkerWakeHold::*;
    use super::*;

    fn fact() -> WorkerWakeFacts {
        WorkerWakeFacts {
            agent_id: "alice".into(),
            pty_id: Some("pty-alice".into()),
            last_output_at: 100_000,
            inbox_ids: vec!["mail-1".into()],
            ..Default::default()
        }
    }
    fn with(f: impl FnOnce(&mut WorkerWakeFacts)) -> WorkerWakeFacts {
        let mut x = fact();
        f(&mut x);
        x
    }
    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }
    fn hook(w: &mut WorkerWakeWatchdog, a: &str, e: &str, m: Option<&str>, at: i64) {
        w.note_hook(Some(a), Some(e), m, at);
    }

    // ── worker-wake.test.cjs ──
    #[test]
    fn nudges_idle_worker() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        let now = 200_000;
        assert_eq!(
            w.decide(
                &[with(|f| f.last_output_at = now - WORKER_WAKE_IDLE_MS - 1)],
                now
            ),
            ["alice"]
        );
    }

    #[test]
    fn never_god_or_no_pty_or_no_mail() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("p1", 0);
        let now = 200_000;
        let out = w.decide(
            &[
                with(|f| {
                    f.agent_id = "god".into();
                    f.is_god = true;
                    f.pty_id = Some("p1".into())
                }),
                with(|f| {
                    f.agent_id = "gone".into();
                    f.pty_id = None
                }),
                with(|f| {
                    f.agent_id = "no-pty".into();
                    f.pty_id = None
                }),
                with(|f| f.inbox_ids = vec![]),
            ],
            now,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn mid_turn_booting_grace() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        let now = 200_000;
        assert!(
            w.decide(&[with(|f| f.last_output_at = now - 1)], now)
                .is_empty()
        );
        assert!(w.decide(&[with(|f| f.last_output_at = 0)], now).is_empty());
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 10_000);
        let now = 10_000 + WORKER_WAKE_BOOT_GRACE_MS - 1;
        assert!(w.decide(&[with(|f| f.last_output_at = 0)], now).is_empty());
        let late = 10_000 + WORKER_WAKE_BOOT_GRACE_MS + WORKER_WAKE_IDLE_MS + 1;
        assert_eq!(
            w.decide(
                &[with(|f| f.last_output_at = late - WORKER_WAKE_IDLE_MS - 1)],
                late
            ),
            ["alice"]
        );
    }

    #[test]
    fn paused_halted_delivery() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("p1", 0);
        let out = w.decide(
            &[
                with(|f| {
                    f.agent_id = "a1".into();
                    f.auto_delivery_paused = true
                }),
                with(|f| {
                    f.agent_id = "a2".into();
                    f.paused = true
                }),
                with(|f| {
                    f.agent_id = "a3".into();
                    f.halted = true
                }),
            ],
            200_000,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn hitl_blocks_then_expires() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        let now = 200_000;
        hook(
            &mut w,
            "alice",
            "Notification",
            Some("Claude needs your permission to use Bash."),
            now - 1_000,
        );
        assert!(w.decide(&[fact()], now).is_empty());
        let later = now + WORKER_WAKE_HITL_REARM_MS + 1;
        assert_eq!(
            w.decide(
                &[with(|f| f.last_output_at = later - WORKER_WAKE_IDLE_MS - 1)],
                later
            ),
            ["alice"]
        );
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        hook(
            &mut w,
            "alice",
            "Notification",
            Some("waiting for your input"),
            now - 1_000,
        );
        assert_eq!(w.decide(&[fact()], now), ["alice"]);
    }

    #[test]
    fn edge_trigger_and_cooldown() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        let now = 200_000;
        assert_eq!(w.decide(&[fact()], now), ["alice"]);
        assert!(
            w.decide(&[fact()], now + WORKER_WAKE_COOLDOWN_MS - 1)
                .is_empty()
        );
        let t = now + WORKER_WAKE_COOLDOWN_MS + 1;
        assert!(
            w.decide(
                &[with(|f| f.last_output_at = t - WORKER_WAKE_IDLE_MS - 1)],
                t
            )
            .is_empty()
        );

        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        assert_eq!(w.decide(&[fact()], now), ["alice"]);
        let during = now + WORKER_WAKE_COOLDOWN_MS - 1;
        let two = |t: i64| {
            with(|f| {
                f.inbox_ids = ids(&["mail-1", "mail-2"]);
                f.last_output_at = t - WORKER_WAKE_IDLE_MS - 1
            })
        };
        assert!(w.decide(&[two(during)], during).is_empty());
        let after = now + WORKER_WAKE_COOLDOWN_MS + 1;
        assert_eq!(w.decide(&[two(after)], after), ["alice"]);
    }

    #[test]
    fn filing_one_does_not_reannounce_and_drain_resets() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        let now = 200_000;
        assert_eq!(
            w.decide(&[with(|f| f.inbox_ids = ids(&["mail-1", "mail-2"]))], now),
            ["alice"]
        );
        let later = now + WORKER_WAKE_COOLDOWN_MS + 1;
        assert!(
            w.decide(
                &[with(|f| {
                    f.inbox_ids = ids(&["mail-2"]);
                    f.last_output_at = later - WORKER_WAKE_IDLE_MS - 1
                })],
                later
            )
            .is_empty()
        );

        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-alice", 0);
        assert_eq!(w.decide(&[fact()], now), ["alice"]);
        assert!(
            w.decide(&[with(|f| f.inbox_ids = vec![])], now + 1)
                .is_empty()
        );
        assert_eq!(
            w.decide(
                &[with(|f| f.last_output_at = later - WORKER_WAKE_IDLE_MS - 1)],
                later
            ),
            ["alice"]
        );
    }

    #[test]
    fn forget_clears_state() {
        let mut w = WorkerWakeWatchdog::new();
        let t = now_ms();
        w.note_spawn("pty-alice", t);
        hook(&mut w, "alice", "Notification", Some("permission"), t);
        w.decide(&[fact()], t);
        w.forget("alice", Some("pty-alice"));
        let now = 200_000;
        assert_eq!(
            w.decide(
                &[with(|f| f.last_output_at = now - WORKER_WAKE_IDLE_MS - 1)],
                now
            ),
            ["alice"]
        );
    }

    #[test]
    fn classify() {
        let n = Some("Notification");
        assert_eq!(
            classify_hook(n, Some("Claude needs your permission to use Bash.")),
            Some(HookClass::NeedsHuman)
        );
        assert_eq!(
            classify_hook(n, Some("Approve tool use?")),
            Some(HookClass::NeedsHuman)
        );
        assert_eq!(
            classify_hook(n, Some("confirm the change?")),
            Some(HookClass::NeedsHuman)
        );
        assert_eq!(
            classify_hook(n, Some("waiting for your input")),
            Some(HookClass::Idle)
        );
        assert_eq!(
            classify_hook(n, Some("Claude is idle — waiting for input")),
            Some(HookClass::Idle)
        );
        assert_eq!(classify_hook(n, Some("")), Some(HookClass::Idle));
        assert_eq!(classify_hook(Some("Stop"), Some("some message")), None);
        assert_eq!(classify_hook(Some("UserPromptSubmit"), None), None);
    }

    #[test]
    #[ignore = "attend shared-core: inbox_nudge_text, is_inbox_nudge"]
    fn nudge_text_matches_shared() {
        let n = worker_wake_nudge();
        assert_eq!(n, shared_core::port::inbox_nudge_text(vec![]).unwrap());
        assert!(shared_core::port::is_inbox_nudge(n).unwrap());
    }

    // ── worker-wake-stall.test.cjs ──
    const NOW: i64 = 10_000_000;

    fn chatty() -> WorkerWakeFacts {
        WorkerWakeFacts {
            agent_id: "dori".into(),
            pty_id: Some("pty-dori".into()),
            last_output_at: NOW - 1_000,
            inbox_ids: vec!["mail-1".into()],
            ..Default::default()
        }
    }
    fn chatty_with(f: impl FnOnce(&mut WorkerWakeFacts)) -> WorkerWakeFacts {
        let mut x = chatty();
        f(&mut x);
        x
    }
    fn codex(f: impl FnOnce(&mut WorkerWakeFacts)) -> WorkerWakeFacts {
        chatty_with(|x| {
            x.agent_id = "kili".into();
            x.pty_id = Some("pty-kili".into());
            x.last_activity_at = Some(0);
            f(x)
        })
    }
    fn watchdog() -> WorkerWakeWatchdog {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-dori", NOW - 20 * 60_000);
        hook(&mut w, "dori", "SessionStart", None, NOW - 20 * 60_000);
        w
    }
    fn stall(mail: i64, act: i64) -> WorkerWakeFacts {
        chatty_with(|f| {
            f.oldest_mail_at = Some(mail);
            f.last_activity_at = Some(act)
        })
    }

    #[test]
    fn is_stalled_worker_rules() {
        let m = NOW - WORKER_WAKE_STALL_MS;
        assert!(is_stalled_worker(&stall(m, 0), NOW));
        assert!(is_stalled_worker(&stall(m, m - 1), NOW));
        assert!(!is_stalled_worker(&stall(m, m + 1), NOW));
        assert!(!is_stalled_worker(&stall(m + 1, 0), NOW));
        assert!(!is_stalled_worker(
            &chatty_with(|f| f.last_activity_at = Some(0)),
            NOW
        ));
        assert!(!is_stalled_worker(&stall(0, 0), NOW));
        let mut e = stall(m, 0);
        e.inbox_ids.clear();
        assert!(!is_stalled_worker(&e, NOW));
    }

    #[test]
    fn stalled_chatty_or_silent_is_nudged() {
        let mut w = watchdog();
        let f = stall(NOW - 17 * 60_000, 0);
        assert_eq!(w.explain(&f, NOW), None);
        assert_eq!(w.decide(&[f], NOW), ["dori"]);
        let mut w = watchdog();
        let mut f = stall(NOW - 2 * 60_000, 0);
        f.last_output_at = 0;
        assert_eq!(w.decide(&[f], NOW), ["dori"]);
    }

    #[test]
    fn stalled_renudged_after_cooldown() {
        let mut w = watchdog();
        let f = stall(NOW - 10 * 60_000, 0);
        assert_eq!(w.decide(std::slice::from_ref(&f), NOW), ["dori"]);
        assert_eq!(
            w.explain(&f, NOW + WORKER_WAKE_COOLDOWN_MS - 1),
            Some(Cooldown)
        );
        assert_eq!(w.decide(&[f], NOW + WORKER_WAKE_COOLDOWN_MS), ["dori"]);
        let awake = stall(NOW - 10 * 60_000, NOW + WORKER_WAKE_COOLDOWN_MS + 5);
        assert_eq!(
            w.explain(
                &awake,
                NOW + 2 * WORKER_WAKE_COOLDOWN_MS + WORKER_WAKE_IDLE_MS + 10
            ),
            Some(Announced)
        );
    }

    #[test]
    fn turn_since_mail_is_mid_turn() {
        let mut w = watchdog();
        let f = stall(NOW - 17 * 60_000, NOW - 5_000);
        assert_eq!(w.explain(&f, NOW), Some(MidTurn));
        assert!(w.decide(&[f], NOW).is_empty());
        let w = watchdog();
        assert_eq!(w.explain(&stall(NOW - 30_000, 0), NOW), Some(MidTurn));
        let mut q = stall(NOW - 30_000, 0);
        q.last_output_at = NOW - WORKER_WAKE_IDLE_MS - 1;
        assert_eq!(w.explain(&q, NOW), None);
    }

    #[test]
    fn turn_hooks() {
        for e in [
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "Stop",
            "StopFailure",
            "SubagentStart",
            "SubagentStop",
        ] {
            assert!(is_turn_hook(Some(e)), "{e}");
        }
        for e in [
            "SessionStart",
            "SessionEnd",
            "Notification",
            "PreCompact",
            "PostCompact",
            "PermissionDenied",
            "Unknown",
        ] {
            assert!(!is_turn_hook(Some(e)), "{e}");
        }
        assert!(!is_turn_hook(None));
    }

    #[test]
    fn no_hook_never_stalled() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-kili", NOW - 20 * 60_000);
        let working = codex(|f| f.oldest_mail_at = Some(NOW - 10 * 60_000));
        assert_eq!(w.explain(&working, NOW), Some(MidTurn));
        assert!(w.decide(&[working], NOW).is_empty());
        let quiet = codex(|f| {
            f.oldest_mail_at = Some(NOW - 10 * 60_000);
            f.last_output_at = NOW - WORKER_WAKE_IDLE_MS - 1
        });
        assert_eq!(w.decide(std::slice::from_ref(&quiet), NOW), ["kili"]);
        assert_eq!(
            w.explain(&quiet, NOW + WORKER_WAKE_COOLDOWN_MS + 1),
            Some(Announced)
        );
    }

    #[test]
    fn hook_only_engine_stalled() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-kili", NOW - 20 * 60_000);
        let mail_at = NOW - 10 * 60_000;
        hook(&mut w, "kili", "SessionStart", None, mail_at + 1_000);
        hook(
            &mut w,
            "kili",
            "Notification",
            Some("Codex is waiting for your input"),
            mail_at + 2_000,
        );
        let f = codex(|x| x.oldest_mail_at = Some(mail_at));
        assert_eq!(w.explain(&f, NOW), None);
        assert_eq!(w.decide(std::slice::from_ref(&f), NOW), ["kili"]);
        assert_eq!(
            w.decide(std::slice::from_ref(&f), NOW + WORKER_WAKE_COOLDOWN_MS),
            ["kili"]
        );
        let mut w2 = WorkerWakeWatchdog::new();
        w2.note_spawn("pty-kili", NOW - 20 * 60_000);
        hook(&mut w2, "kili", "PostToolUse", None, mail_at - 1);
        assert_eq!(w2.explain(&f, NOW), None);
    }

    #[test]
    fn turn_hook_after_mail_is_activity() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-kili", NOW - 20 * 60_000);
        let mail_at = NOW - 10 * 60_000;
        hook(&mut w, "kili", "PreToolUse", None, NOW - 5_000);
        let f = codex(|x| x.oldest_mail_at = Some(mail_at));
        assert_eq!(w.explain(&f, NOW), Some(MidTurn));
        assert!(w.decide(&[f], NOW).is_empty());
        assert_eq!(w.turn_hook_at("kili"), NOW - 5_000);
        let mut c = WorkerWakeWatchdog::new();
        c.note_spawn("pty-dori", NOW - 20 * 60_000);
        hook(&mut c, "dori", "UserPromptSubmit", None, NOW - 3_000);
        assert_eq!(c.explain(&stall(mail_at, 0), NOW), Some(MidTurn));
    }

    #[test]
    fn forget_drops_hook_memory() {
        let mut w = WorkerWakeWatchdog::new();
        w.note_spawn("pty-kili", NOW - 20 * 60_000);
        hook(&mut w, "kili", "SessionStart", None, NOW - 9 * 60_000);
        let f = codex(|x| x.oldest_mail_at = Some(NOW - 10 * 60_000));
        assert_eq!(w.explain(&f, NOW), None);
        w.forget("kili", Some("pty-kili"));
        w.note_spawn("pty-kili", NOW - 20 * 60_000);
        assert_eq!(w.explain(&f, NOW), Some(MidTurn));
        assert_eq!(w.turn_hook_at("kili"), 0);
    }

    #[test]
    fn facts_without_new_fields() {
        let mut w = watchdog();
        assert_eq!(w.explain(&chatty(), NOW), Some(MidTurn));
        assert_eq!(
            w.explain(&chatty_with(|f| f.last_output_at = 0), NOW),
            Some(Booting)
        );
        let quiet = chatty_with(|f| f.last_output_at = NOW - WORKER_WAKE_IDLE_MS - 1);
        assert_eq!(w.decide(std::slice::from_ref(&quiet), NOW), ["dori"]);
        assert_eq!(
            w.explain(&quiet, NOW + WORKER_WAKE_COOLDOWN_MS + 1),
            Some(Announced)
        );
    }

    #[test]
    fn stall_never_overrides_holds() {
        let s = || stall(NOW - 10 * 60_000, 0);
        let mut p = s();
        p.paused = true;
        assert_eq!(watchdog().explain(&p, NOW), Some(Paused));
        let mut h = s();
        h.halted = true;
        assert_eq!(watchdog().explain(&h, NOW), Some(Halted));
        let mut d = s();
        d.auto_delivery_paused = true;
        assert_eq!(watchdog().explain(&d, NOW), Some(DeliveryPaused));
        let mut hitl = watchdog();
        hook(
            &mut hitl,
            "dori",
            "Notification",
            Some("Claude needs your permission to run Bash"),
            NOW - WORKER_WAKE_HITL_REARM_MS + 1,
        );
        assert_eq!(hitl.explain(&s(), NOW), Some(Hitl));
        let mut fresh = WorkerWakeWatchdog::new();
        fresh.note_spawn("pty-dori", NOW - 10_000);
        hook(&mut fresh, "dori", "SessionStart", None, NOW - 9_000);
        assert_eq!(fresh.explain(&s(), NOW), Some(BootGrace));
    }

    #[test]
    fn explain_names_holds() {
        let w = watchdog();
        assert_eq!(w.explain(&chatty_with(|f| f.is_god = true), NOW), Some(God));
        assert_eq!(
            w.explain(&chatty_with(|f| f.inbox_ids = vec![]), NOW),
            Some(NoMail)
        );
        assert_eq!(
            w.explain(&chatty_with(|f| f.inbox_ids = vec![String::new()]), NOW),
            Some(NoMail)
        );
        assert_eq!(
            w.explain(&chatty_with(|f| f.pty_id = None), NOW),
            Some(NoPty)
        );
    }

    #[test]
    fn hold_report_gate() {
        let mut w = watchdog();
        assert!(w.should_report_hold("dori", NOW));
        assert!(!w.should_report_hold("dori", NOW + 1_000));
        assert!(w.should_report_hold("dori", NOW + WORKER_WAKE_COOLDOWN_MS));
        assert!(w.should_report_hold("other", NOW + 2_000));
        w.forget("dori", Some("pty-dori"));
        assert!(w.should_report_hold("dori", NOW + WORKER_WAKE_COOLDOWN_MS + 1_000));
    }
}
