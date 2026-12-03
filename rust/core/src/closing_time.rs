//! Port of `src/main/closingTime.ts`: "closing time", the graceful, data-loss-free shutdown.
//!
//! 1. The human clicks "closing time" in the quit dialog.
//! 2. We mail the god agent a shutdown brief: broadcast closing time to the team; every
//!    worker commits/parks WIP, appends state + next steps to its memory.md, then replies
//!    with subject CLOSING-TIME-ACK.
//! 3. The god waits for every ACK, saves its own memory, and sends CLOSING-TIME-COMPLETE.
//! 4. The router observer (`on_routed`) spots that message → the app tears down and quits.
//!
//! This module only injects the kickoff mail (plus steers) and watches routed traffic.
//!
//! # Public API
//! - [`ClosingTimePhase`], [`ClosingTimeEvent`] (sent on `app:closingTime`),
//!   [`ClosingTimeStart`] (`{ ok, error? }`).
//! - [`ClosingTimeController::new`]`(hive, get_live_agent_ids, get_web_contents,
//!   on_concluded, control) -> Arc<Self>`.
//! - `is_active()`, `start() -> Result<ClosingTimeStart, String>` (`Err` where the original
//!   threw: the kickoff mail could not be sent), `cancel()`,
//!   `on_routed(&HiveMessage, &[String])` (register it with `HiveManager::set_routed_observer`).
//!
//! Timers (6 min "taking long" timeout, 2.5 s teardown grace) are tokio tasks on the runtime
//! captured at construction (or the current one); without any runtime a plain thread is
//! used, since `on_routed` is called from the hive's router thread. No lock of this module
//! is held while calling the hive, the sink or `on_concluded`.

use crate::control::ControlRegistry;
use crate::hive::{HiveManager, HiveMessage};
use crate::platform::SinkRef;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClosingTimePhase {
    Started,
    Progress,
    Complete,
    Timeout,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosingTimeEvent {
    pub phase: ClosingTimePhase,
    /// Workers that have ACKed so far / total workers being waited on.
    pub acked: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosingTimeStart {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Forgiving subject markers (case, -/_/space): agents write these by hand.
static ACK_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)CLOSING[-_\s]*TIME[-_\s]*ACK").expect("ACK_RE"));
static COMPLETE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)CLOSING[-_\s]*TIME[-_\s]*COMPLETE").expect("COMPLETE_RE"));

/// How long before surfacing "this is taking long — force quit?".
const TIMEOUT_MS: u64 = 6 * 60_000;
/// Grace after COMPLETE before tearing down.
const TEARDOWN_GRACE_MS: u64 = 2_500;

pub type LiveAgentsFn = Arc<dyn Fn() -> Vec<String> + Send + Sync>;
pub type WebContentsFn = Arc<dyn Fn() -> Option<SinkRef> + Send + Sync>;
pub type ConcludedFn = Arc<dyn Fn() + Send + Sync>;

/// A cancellable one-shot timer.
enum Timer {
    Tokio(tokio::task::JoinHandle<()>),
    Thread(Arc<AtomicBool>),
}

impl Timer {
    fn cancel(self) {
        match self {
            Timer::Tokio(h) => h.abort(),
            Timer::Thread(flag) => flag.store(true, Ordering::SeqCst),
        }
    }
}

struct State {
    active: bool,
    god_id: String,
    /// Insertion-ordered, like the original `Set`.
    workers: Vec<String>,
    acked: HashSet<String>,
    timeout_timer: Option<Timer>,
    teardown_timer: Option<Timer>,
}

pub struct ClosingTimeController {
    me: Weak<ClosingTimeController>,
    hive: Arc<HiveManager>,
    /// Agent ids with a LIVE PTY right now (the registry alone keeps ghosts).
    get_live_agent_ids: LiveAgentsFn,
    get_web_contents: WebContentsFn,
    /// Called once the god concluded: runs the real teardown + quit.
    on_concluded: ConcludedFn,
    control: Option<Arc<ControlRegistry>>,
    rt: Option<tokio::runtime::Handle>,
    timeout_ms: u64,
    grace_ms: u64,
    state: Mutex<State>,
}

impl ClosingTimeController {
    pub fn new(
        hive: Arc<HiveManager>,
        get_live_agent_ids: LiveAgentsFn,
        get_web_contents: WebContentsFn,
        on_concluded: ConcludedFn,
        control: Option<Arc<ControlRegistry>>,
    ) -> Arc<Self> {
        Self::with_timings(
            hive,
            get_live_agent_ids,
            get_web_contents,
            on_concluded,
            control,
            TIMEOUT_MS,
            TEARDOWN_GRACE_MS,
        )
    }

    fn with_timings(
        hive: Arc<HiveManager>,
        get_live_agent_ids: LiveAgentsFn,
        get_web_contents: WebContentsFn,
        on_concluded: ConcludedFn,
        control: Option<Arc<ControlRegistry>>,
        timeout_ms: u64,
        grace_ms: u64,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| ClosingTimeController {
            me: me.clone(),
            hive,
            get_live_agent_ids,
            get_web_contents,
            on_concluded,
            control,
            rt: tokio::runtime::Handle::try_current().ok(),
            timeout_ms,
            grace_ms,
            state: Mutex::new(State {
                active: false,
                god_id: "god".into(),
                workers: Vec::new(),
                acked: HashSet::new(),
                timeout_timer: None,
                teardown_timer: None,
            }),
        })
    }

    pub fn is_active(&self) -> bool {
        self.state.lock().active
    }

    /// Kick off the protocol. `ok: false` when the floor cannot run it (no live god agent),
    /// so the UI can fall back to the hard quit.
    pub fn start(&self) -> Result<ClosingTimeStart, String> {
        if self.is_active() {
            // Re-pressed while running (e.g. from the timeout view): keep waiting.
            self.arm_timeout();
            self.emit_state(ClosingTimePhase::Progress);
            return Ok(ClosingTimeStart {
                ok: true,
                error: None,
            });
        }
        let reg = self.hive.registry();
        let god_id = reg.god_id.clone().unwrap_or_else(|| "god".into());
        self.state.lock().god_id = god_id.clone();
        let mut live: Vec<String> = Vec::new();
        for id in (self.get_live_agent_ids)() {
            if !live.contains(&id) {
                live.push(id);
            }
        }
        if !reg.agents.contains_key(&god_id) || !live.contains(&god_id) {
            return Ok(ClosingTimeStart {
                ok: false,
                error: Some(
                    "No orchestrator is running — closing time needs the god agent to collect the reports."
                        .into(),
                ),
            });
        }

        // Only agents with a live terminal are waited on.
        let workers: Vec<String> = live
            .into_iter()
            .filter(|id| {
                *id != god_id
                    && reg
                        .agents
                        .get(id)
                        .is_some_and(|a| a.is_god != Some(true) && a.is_po != Some(true))
            })
            .collect();
        {
            let mut st = self.state.lock();
            st.workers = workers.clone();
            st.acked.clear();
            st.active = true;
        }

        let names = workers
            .iter()
            .map(|id| {
                let name = reg.agents.get(id).map(|a| a.name.as_str()).unwrap_or(id);
                format!("{name} ({id})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let names = if names.is_empty() {
            "(none — the floor is just you)".to_string()
        } else {
            names
        };

        let body = [
            "The human pressed \"closing time\": the harness will close as soon as you confirm the floor is safe. Run this protocol now, before anything else:".to_string(),
            String::new(),
            format!("1. BROADCAST closing time to the team (message with \"to\":\"broadcast\"). Current workers: {names}."),
            "   Tell each worker to immediately: park or commit any work-in-progress safely, append its current state + concrete next steps to its memory.md, and then reply to you with a message whose subject is exactly \"CLOSING-TIME-ACK\".".to_string(),
            "2. WAIT and keep draining your inbox until EVERY worker above has sent its CLOSING-TIME-ACK. Nudge stragglers once if needed.".to_string(),
            "3. Save your own state: update board.md and append your shift summary to your memory.md.".to_string(),
            "4. CONCLUDE by sending a message with \"to\":\"human\" and the subject exactly \"CLOSING-TIME-COMPLETE\" — the harness watches for it and closes the app. Do not send it before every worker has acked: the harness independently verifies the ACKs and will reject a premature conclusion.".to_string(),
            String::new(),
            if workers.is_empty() {
                "There are no workers on the floor right now — do steps 3 and 4 immediately.".to_string()
            } else {
                String::new()
            },
            "This is a shutdown: do not start new work and do not accept new tasks.".to_string(),
        ]
        .join("\n");
        self.hive.send(
            &json!({
                "to": "god",
                "act": "request",
                "subject": "CLOSING TIME — run the shutdown protocol now",
                "body": body
            }),
            "human",
        )?;

        // Graceful interrupt for the deeply busy (#7C.2).
        if let Some(c) = &self.control {
            c.steer(
                &god_id,
                "CLOSING TIME was pressed by the human: pause your current work at the next sensible point and drain your inbox NOW — a shutdown brief is waiting there. Coordinate the floor shutdown before anything else.",
            );
            for id in &workers {
                c.steer(
                    id,
                    "CLOSING TIME — the floor is shutting down. Finish your current step but do NOT start new work. Park or commit your work-in-progress safely, append your current state + concrete next steps to your memory.md, then reply to god with a message whose subject is exactly \"CLOSING-TIME-ACK\".",
                );
            }
        }

        self.arm_timeout();
        self.emit_state(ClosingTimePhase::Started);
        Ok(ClosingTimeStart {
            ok: true,
            error: None,
        })
    }

    /// Human changed their mind: stand the floor back up.
    pub fn cancel(&self) {
        let (god_id, workers) = {
            let mut st = self.state.lock();
            if !st.active {
                return;
            }
            Self::cleanup(&mut st);
            (st.god_id.clone(), st.workers.clone())
        };
        // Drop closing-time steers no hook boundary has consumed yet.
        if let Some(c) = &self.control {
            c.clear_steers(&god_id);
            for id in &workers {
                c.clear_steers(id);
            }
        }
        self.emit_state(ClosingTimePhase::Cancelled);
        let _ = self.hive.send(
            &json!({
                "to": "god",
                "act": "inform",
                "subject": "CLOSING TIME CANCELLED",
                "body": "The human cancelled the shutdown — disregard the closing-time protocol and resume normal operation. Any memory saves already done are a bonus, not a problem."
            }),
            "human",
        ); // best-effort
    }

    /// Router observer: called by the hive for every routed message.
    pub fn on_routed(&self, msg: &HiveMessage, targets: &[String]) {
        let (workers, acked) = {
            let mut st = self.state.lock();
            if !st.active {
                return;
            }
            // A worker reporting in, counted only when the ACK actually reached the god.
            if ACK_RE.is_match(&msg.subject)
                && st.workers.contains(&msg.from)
                && targets.contains(&st.god_id)
            {
                let fresh = st.acked.insert(msg.from.clone());
                drop(st);
                if fresh {
                    self.emit_state(ClosingTimePhase::Progress);
                }
                return;
            }
            if !(COMPLETE_RE.is_match(&msg.subject) && msg.from == st.god_id) {
                return;
            }
            (st.workers.clone(), st.acked.clone())
        };
        // The god concluding. Trust but VERIFY: a premature COMPLETE must not close the
        // floor. Workers whose terminal died mid-protocol are excused.
        let reg = self.hive.registry();
        let live_now: HashSet<String> = (self.get_live_agent_ids)().into_iter().collect();
        let pending: Vec<&String> = workers
            .iter()
            .filter(|id| {
                !acked.contains(*id)
                    && live_now.contains(*id)
                    && reg.agents.get(*id).and_then(|a| a.archived) != Some(true)
            })
            .collect();
        if !pending.is_empty() {
            let names = pending
                .iter()
                .map(|id| {
                    let name = reg
                        .agents
                        .get(*id)
                        .map(|a| a.name.as_str())
                        .unwrap_or(id.as_str());
                    format!("{name} ({id})")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let body = [
                format!("The harness is still missing a CLOSING-TIME-ACK from: {names}."),
                "The app stays open until every worker has confirmed its memory is saved."
                    .to_string(),
                "Chase the stragglers (re-send the closing-time instruction to each), wait for their ACKs, then send CLOSING-TIME-COMPLETE again.".to_string(),
            ]
            .join("\n");
            // The original let a send failure propagate into the router's observer guard.
            let _ = self.hive.send(
                &json!({
                    "to": "god",
                    "act": "refuse",
                    "subject": "CLOSING TIME — conclusion rejected, workers still missing",
                    "body": body
                }),
                "human",
            );
            self.emit_state(ClosingTimePhase::Progress);
            return;
        }
        {
            let mut st = self.state.lock();
            Self::cleanup(&mut st);
            st.active = true; // stays "active" through the grace so the UI holds
        }
        self.emit_state(ClosingTimePhase::Complete);
        let timer = self.spawn_after(self.grace_ms, |me| {
            me.state.lock().active = false;
            (me.on_concluded)();
        });
        self.state.lock().teardown_timer = Some(timer);
    }

    fn arm_timeout(&self) {
        if let Some(t) = self.state.lock().timeout_timer.take() {
            t.cancel();
        }
        let timer = self.spawn_after(self.timeout_ms, |me| {
            if me.is_active() {
                me.emit_state(ClosingTimePhase::Timeout);
            }
        });
        self.state.lock().timeout_timer = Some(timer);
    }

    fn cleanup(st: &mut State) {
        if let Some(t) = st.timeout_timer.take() {
            t.cancel();
        }
        if let Some(t) = st.teardown_timer.take() {
            t.cancel();
        }
        st.active = false;
    }

    fn spawn_after(&self, ms: u64, f: impl FnOnce(Arc<Self>) + Send + 'static) -> Timer {
        let weak = self.me.clone();
        let rt = self
            .rt
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok());
        match rt {
            Some(rt) => Timer::Tokio(rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                if let Some(me) = weak.upgrade() {
                    f(me);
                }
            })),
            None => {
                let cancelled = Arc::new(AtomicBool::new(false));
                let flag = cancelled.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    if !flag.load(Ordering::SeqCst)
                        && let Some(me) = weak.upgrade()
                    {
                        f(me);
                    }
                });
                Timer::Thread(cancelled)
            }
        }
    }

    fn emit_state(&self, phase: ClosingTimePhase) {
        let ev = {
            let st = self.state.lock();
            ClosingTimeEvent {
                phase,
                acked: st.acked.len(),
                total: st.workers.len(),
            }
        };
        if let Some(wc) = (self.get_web_contents)()
            && let Ok(v) = serde_json::to_value(&ev)
        {
            wc.send("app:closingTime", v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::{AgentMeta, EnsureAgentOpts};
    use crate::platform::RecordingSink;
    use serde_json::Value;
    use std::sync::atomic::AtomicUsize;
    use tempfile::TempDir;

    struct Floor {
        _tmp: TempDir,
        hive: Arc<HiveManager>,
        live: Arc<Mutex<Vec<String>>>,
        sink: Arc<RecordingSink>,
        control: Arc<ControlRegistry>,
        concluded: Arc<AtomicUsize>,
        ct: Arc<ClosingTimeController>,
    }

    fn meta(id: &str, name: &str, cwd: &str, god: bool) -> AgentMeta {
        AgentMeta {
            id: id.into(),
            name: name.into(),
            provider: Some("claude".into()),
            cwd: cwd.into(),
            is_god: god.then_some(true),
            ..Default::default()
        }
    }

    fn floor(timeout_ms: u64, grace_ms: u64) -> Floor {
        let tmp = tempfile::Builder::new()
            .prefix("md-closing-")
            .tempdir()
            .expect("tempdir");
        let home = tmp.path().to_string_lossy().into_owned();
        let h = home.clone();
        let hive = Arc::new(HiveManager::new(Box::new(move || Some(h.clone())), None));
        hive.set_user_home(Some(crate::path_util::join(&[home.as_str(), "user-home"])));
        for (id, name, god) in [
            ("god-1", "Durin", true),
            ("balin-1", "Balin", false),
            ("dwalin-1", "Dwalin", false),
        ] {
            hive.ensure_agent(meta(id, name, &home, god), EnsureAgentOpts::default())
                .expect("ensure_agent");
        }
        let live = Arc::new(Mutex::new(vec![
            "god-1".to_string(),
            "balin-1".to_string(),
            "dwalin-1".to_string(),
        ]));
        let sink = Arc::new(RecordingSink::default());
        let control = Arc::new(ControlRegistry::new());
        let concluded = Arc::new(AtomicUsize::new(0));
        let (l, s, c) = (live.clone(), sink.clone(), concluded.clone());
        let ct = ClosingTimeController::with_timings(
            hive.clone(),
            Arc::new(move || l.lock().clone()),
            Arc::new(move || Some(s.clone() as SinkRef)),
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
            Some(control.clone()),
            timeout_ms,
            grace_ms,
        );
        Floor {
            _tmp: tmp,
            hive,
            live,
            sink,
            control,
            concluded,
            ct,
        }
    }

    fn events(f: &Floor) -> Vec<Value> {
        f.sink
            .sent
            .lock()
            .iter()
            .filter(|(ch, _)| ch == "app:closingTime")
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn msg(from: &str, subject: &str) -> HiveMessage {
        HiveMessage {
            from: from.into(),
            subject: subject.into(),
            ..Default::default()
        }
    }

    fn god_targets() -> Vec<String> {
        vec!["god-1".to_string()]
    }

    #[tokio::test]
    async fn a_live_po_is_not_waited_on() {
        let f = floor(60_000, 50);
        let home = f._tmp.path().to_string_lossy().into_owned();
        let mut po = meta("po-1", "Gimli", &home, false);
        po.is_po = Some(true);
        f.hive
            .ensure_agent(po, EnsureAgentOpts::default())
            .expect("ensure po");
        f.live.lock().push("po-1".to_string());
        f.ct.start().expect("start");
        f.ct.on_routed(&msg("balin-1", "CLOSING-TIME-ACK"), &god_targets());
        f.ct.on_routed(&msg("dwalin-1", "CLOSING-TIME-ACK"), &god_targets());
        f.ct.on_routed(
            &msg("god-1", "closing time complete"),
            &["human".to_string()],
        );
        assert_eq!(
            events(&f).last(),
            Some(&json!({ "phase": "complete", "acked": 2, "total": 2 }))
        );
        let inbox = f.hive.inbox("god-1");
        assert!(inbox.iter().all(|m| !m.body.contains("po-1")));
    }

    #[test]
    fn start_without_a_live_god_falls_back() {
        let f = floor(60_000, 50);
        f.live.lock().retain(|id| id != "god-1");
        let r = f.ct.start().expect("start");
        assert!(!r.ok);
        assert!(r.error.unwrap_or_default().contains("No orchestrator"));
        assert!(!f.ct.is_active());
        assert!(events(&f).is_empty());
    }

    #[tokio::test]
    async fn start_mails_the_god_steers_everyone_and_reports_started() {
        let f = floor(60_000, 50);
        let r = f.ct.start().expect("start");
        assert!(r.ok && r.error.is_none());
        assert!(f.ct.is_active());
        let inbox = f.hive.inbox("god-1");
        let brief = inbox
            .iter()
            .find(|m| m.subject.starts_with("CLOSING TIME"))
            .expect("brief in god's inbox");
        assert!(brief.body.contains("Balin (balin-1), Dwalin (dwalin-1)"));
        assert!(
            f.control
                .take_steer("god-1")
                .unwrap_or_default()
                .contains("drain your inbox")
        );
        assert!(
            f.control
                .take_steer("balin-1")
                .unwrap_or_default()
                .contains("CLOSING-TIME-ACK")
        );
        assert_eq!(
            events(&f),
            vec![json!({ "phase": "started", "acked": 0, "total": 2 })]
        );
        // Re-pressed while running: progress, still active.
        assert!(f.ct.start().expect("again").ok);
        assert_eq!(
            events(&f).last(),
            Some(&json!({ "phase": "progress", "acked": 0, "total": 2 }))
        );
    }

    #[tokio::test]
    async fn acks_are_counted_once_and_only_from_workers_reaching_the_god() {
        let f = floor(60_000, 50);
        f.ct.start().expect("start");
        f.ct.on_routed(&msg("balin-1", "Closing Time Ack"), &god_targets());
        f.ct.on_routed(&msg("balin-1", "CLOSING-TIME-ACK"), &god_targets()); // duplicate
        f.ct.on_routed(&msg("stranger", "CLOSING-TIME-ACK"), &god_targets()); // not a worker
        f.ct.on_routed(&msg("dwalin-1", "closing_time_ack"), &["human".to_string()]); // not to god
        let ev = events(&f);
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert_eq!(
            ev[1],
            json!({ "phase": "progress", "acked": 1, "total": 2 })
        );
    }

    #[tokio::test]
    async fn a_premature_complete_is_refused_and_a_worker_cannot_conclude() {
        let f = floor(60_000, 50);
        f.ct.start().expect("start");
        f.ct.on_routed(
            &msg("balin-1", "CLOSING-TIME-COMPLETE"),
            &["human".to_string()],
        );
        assert_eq!(events(&f).len(), 1, "a worker's COMPLETE is ignored");
        f.ct.on_routed(&msg("balin-1", "CLOSING-TIME-ACK"), &god_targets());
        f.ct.on_routed(
            &msg("god-1", "CLOSING-TIME-COMPLETE"),
            &["human".to_string()],
        );
        assert!(f.ct.is_active());
        let refusal = f
            .hive
            .inbox("god-1")
            .into_iter()
            .find(|m| m.subject.contains("conclusion rejected"))
            .expect("refusal mailed to god");
        assert!(refusal.body.contains("Dwalin (dwalin-1)"));
        assert!(!refusal.body.contains("Balin (balin-1)"));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(f.concluded.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn complete_after_every_ack_concludes_after_the_grace() {
        let f = floor(60_000, 50);
        f.ct.start().expect("start");
        f.ct.on_routed(&msg("balin-1", "CLOSING-TIME-ACK"), &god_targets());
        // dwalin's terminal died mid-protocol: excused.
        f.live.lock().retain(|id| id != "dwalin-1");
        f.ct.on_routed(
            &msg("god-1", "closing time complete"),
            &["human".to_string()],
        );
        assert_eq!(
            events(&f).last(),
            Some(&json!({ "phase": "complete", "acked": 1, "total": 2 }))
        );
        assert!(f.ct.is_active(), "held active through the grace");
        let mut waited = 0;
        while f.concluded.load(Ordering::SeqCst) == 0 && waited < 2000 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            waited += 10;
        }
        assert_eq!(f.concluded.load(Ordering::SeqCst), 1);
        assert!(!f.ct.is_active());
    }

    #[tokio::test]
    async fn cancel_clears_steers_tells_the_god_and_reports() {
        let f = floor(60_000, 50);
        f.ct.start().expect("start");
        f.ct.cancel();
        assert!(!f.ct.is_active());
        assert_eq!(f.control.take_steer("balin-1"), None);
        assert_eq!(f.control.take_steer("god-1"), None);
        assert!(
            f.hive
                .inbox("god-1")
                .iter()
                .any(|m| m.subject == "CLOSING TIME CANCELLED")
        );
        assert_eq!(
            events(&f).last(),
            Some(&json!({ "phase": "cancelled", "acked": 0, "total": 2 }))
        );
        // Inactive: routed traffic is ignored, a second cancel is a no-op.
        f.ct.on_routed(&msg("balin-1", "CLOSING-TIME-ACK"), &god_targets());
        f.ct.cancel();
        assert_eq!(events(&f).len(), 2);
    }

    #[tokio::test]
    async fn a_long_wait_surfaces_the_timeout() {
        let f = floor(40, 50);
        f.ct.start().expect("start");
        let mut waited = 0;
        while !events(&f).iter().any(|e| e["phase"] == "timeout") && waited < 2000 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            waited += 10;
        }
        assert!(events(&f).iter().any(|e| e["phase"] == "timeout"));
        assert!(f.ct.is_active(), "a timeout only asks, it does not cancel");
    }
}
