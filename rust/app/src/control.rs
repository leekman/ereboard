//! Port of `src/main/control.ts`.
//!
//! `ControlRegistry`: operator control over running agents (pause, steer, halt), read by
//! the hook server when deciding what to return from a hook. Interior mutability
//! (`parking_lot::Mutex`) so it can be shared behind an `Arc` by several threads.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

/// Max steer notes queued per agent before the OLDEST is dropped.
const MAX_PENDING_STEERS: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentControlSnapshot {
    pub paused: bool,
    pub halted: bool,
    pub auto_delivery_paused: bool,
    pub pending_steers: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDecision {
    pub deny: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Default)]
struct AgentControl {
    paused: bool,
    halted: bool,
    auto_delivery_paused: bool,
    steer_queue: VecDeque<String>,
}

/// Insertion-ordered map, like the JS `Map`.
#[derive(Default)]
pub struct ControlRegistry {
    map: Mutex<(Vec<String>, HashMap<String, AgentControl>)>,
}

fn ensure<'a>(
    m: &'a mut (Vec<String>, HashMap<String, AgentControl>),
    id: &str,
) -> &'a mut AgentControl {
    if !m.1.contains_key(id) {
        m.0.push(id.to_string());
        m.1.insert(id.to_string(), AgentControl::default());
    }
    m.1.entry(id.to_string()).or_default()
}

impl ControlRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    // ─── Operator actions (wired to IPC) ───

    pub fn pause(&self, id: &str, on: bool) {
        ensure(&mut self.map.lock(), id).paused = on;
    }

    pub fn pause_auto_delivery(&self, id: &str, on: bool) {
        ensure(&mut self.map.lock(), id).auto_delivery_paused = on;
    }

    pub fn replace_auto_delivery_pauses<I, S>(&self, ids: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let paused: Vec<String> = ids.into_iter().map(|s| s.as_ref().to_string()).collect();
        let set: HashSet<&String> = paused.iter().collect();
        let mut m = self.map.lock();
        for (id, control) in m.1.iter_mut() {
            control.auto_delivery_paused = set.contains(id);
        }
        for id in &paused {
            ensure(&mut m, id).auto_delivery_paused = true;
        }
    }

    pub fn steer(&self, id: &str, text: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        let mut m = self.map.lock();
        let q = &mut ensure(&mut m, id).steer_queue;
        if q.len() >= MAX_PENDING_STEERS {
            log::warn!(
                "[control] {id}: steer queue full ({MAX_PENDING_STEERS}) — dropping oldest note"
            );
            q.pop_front();
        }
        // hook additionalContext cap (10000 UTF-16 code units in the original)
        q.push_back(slice_utf16(t, 10000));
    }

    /// Request a graceful stop at the next hook boundary.
    pub fn halt(&self, id: &str) {
        ensure(&mut self.map.lock(), id).halted = true;
    }

    /// Drop all queued-but-undelivered steer notes.
    pub fn clear_steers(&self, id: &str) {
        if let Some(c) = self.map.lock().1.get_mut(id) {
            c.steer_queue.clear();
        }
    }

    /// Clear pause + halt.
    pub fn resume(&self, id: &str) {
        let mut m = self.map.lock();
        let c = ensure(&mut m, id);
        c.paused = false;
        c.halted = false;
    }

    // ─── Reads (used by HookServer) ───

    pub fn should_halt(&self, id: &str) -> bool {
        self.map.lock().1.get(id).is_some_and(|c| c.halted)
    }

    pub fn is_auto_delivery_paused(&self, id: &str) -> bool {
        self.map
            .lock()
            .1
            .get(id)
            .is_some_and(|c| c.auto_delivery_paused)
    }

    /// Whether a tool call should be denied (paused agent).
    pub fn tool_decision(&self, id: &str) -> ToolDecision {
        let m = self.map.lock();
        match m.1.get(id) {
            Some(c) if c.paused => ToolDecision {
                deny: true,
                reason: Some("Paused by operator — resume from the floor to continue.".into()),
            },
            _ => ToolDecision {
                deny: false,
                reason: None,
            },
        }
    }

    /// Dequeue one pending steer note for delivery.
    pub fn take_steer(&self, id: &str) -> Option<String> {
        self.map
            .lock()
            .1
            .get_mut(id)
            .and_then(|c| c.steer_queue.pop_front())
    }

    pub fn snapshot(&self, id: &str) -> AgentControlSnapshot {
        let m = self.map.lock();
        match m.1.get(id) {
            Some(c) => AgentControlSnapshot {
                paused: c.paused,
                halted: c.halted,
                auto_delivery_paused: c.auto_delivery_paused,
                pending_steers: c.steer_queue.len(),
            },
            None => AgentControlSnapshot::default(),
        }
    }
}

/// `s.slice(0, n)` in UTF-16 code units (a split surrogate pair is dropped).
fn slice_utf16(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for ch in s.chars() {
        let w = ch.len_utf16();
        if used + w > n {
            break;
        }
        used += w;
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_delivery_pause_is_independent_from_tool_pause_and_halt() {
        let c = ControlRegistry::new();
        c.pause_auto_delivery("dev1", true);
        assert!(c.is_auto_delivery_paused("dev1"));
        assert!(c.snapshot("dev1").auto_delivery_paused);
        assert!(!c.snapshot("dev1").paused);
        assert!(!c.snapshot("dev1").halted);
        c.resume("dev1");
        assert!(
            c.is_auto_delivery_paused("dev1"),
            "normal resume must not spend queued work"
        );
        c.pause_auto_delivery("dev1", false);
        assert!(!c.is_auto_delivery_paused("dev1"));
    }

    #[test]
    fn persisted_delivery_pauses_replace_stale_in_memory_state() {
        let c = ControlRegistry::new();
        c.pause_auto_delivery("old", true);
        c.replace_auto_delivery_pauses(["dev2", "dev3"]);
        assert!(!c.is_auto_delivery_paused("old"));
        assert!(c.is_auto_delivery_paused("dev2"));
        assert!(c.is_auto_delivery_paused("dev3"));
    }

    #[test]
    fn steer_queue_is_capped() {
        let c = ControlRegistry::new();
        for i in 1..=25 {
            c.steer("dev9", &format!("note {i}"));
        }
        assert_eq!(c.snapshot("dev9").pending_steers, 20);
        assert_eq!(c.take_steer("dev9").as_deref(), Some("note 6"));
        let mut last = None;
        for _ in 0..19 {
            last = c.take_steer("dev9");
        }
        assert_eq!(last.as_deref(), Some("note 25"));
        assert_eq!(c.take_steer("dev9"), None, "queue fully drained");
    }

    #[test]
    fn whitespace_only_steers_are_ignored() {
        let c = ControlRegistry::new();
        c.steer("dev9", "   ");
        c.steer("dev9", "");
        c.steer("dev9", "real guidance");
        assert_eq!(c.snapshot("dev9").pending_steers, 1);
        assert_eq!(c.take_steer("dev9").as_deref(), Some("real guidance"));
    }

    #[test]
    fn pause_denies_tools_and_halt_resume() {
        let c = ControlRegistry::new();
        assert_eq!(
            c.tool_decision("a"),
            ToolDecision {
                deny: false,
                reason: None
            }
        );
        c.pause("a", true);
        assert!(c.tool_decision("a").deny);
        c.halt("a");
        assert!(c.should_halt("a"));
        c.resume("a");
        assert!(!c.should_halt("a"));
        assert!(!c.tool_decision("a").deny);
        c.steer("a", "x");
        c.clear_steers("a");
        assert_eq!(c.take_steer("a"), None);
        assert_eq!(
            slice_utf16(&"é".repeat(10001), 10000).chars().count(),
            10000
        );
    }
}
