//! Ports of the `test/*.test.cjs` files that drive `HookServer`:
//! `hooks-socket`, `hooks-framing`, `hooks-notification`, `standing-goal-injection`, and
//! the hook half of `hive-roster-injection` (the `HiveManager` half lives in
//! `hive/tests/hive_roster_injection.rs`). Plus an end-to-end test (real socket, real hive).
//!
//! Every wait is bounded (polls with a deadline, `tokio::time::timeout` on each client
//! round trip) and every server is stopped at the end of its test.

use super::*;
use crate::hive::{AgentMeta, EnsureAgentOpts};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const IO_TIMEOUT: Duration = Duration::from_secs(3);

fn config(notifications: bool) -> ConfigFn {
    Arc::new(move || HarnessConfig {
        notifications: Some(notifications),
        ..HarnessConfig::default()
    })
}

fn noop_emit() -> HookEmit {
    Arc::new(|_, _| {})
}

type Toasts = Arc<Mutex<Vec<(String, String)>>>;

fn capture_toasts(server: &HookServer) -> Toasts {
    let toasts: Toasts = Arc::default();
    let t = toasts.clone();
    server.set_notifier(Arc::new(move |title, body| {
        t.lock().push((title.to_string(), body.to_string()))
    }));
    toasts
}

struct Floor {
    _tmp: TempDir,
    home: String,
    hive: Arc<HiveManager>,
    servers: Mutex<Vec<Arc<HookServer>>>,
}

impl Drop for Floor {
    fn drop(&mut self) {
        for s in self.servers.lock().iter() {
            s.stop();
        }
    }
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

impl Floor {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("mdh-")
            .tempdir()
            .expect("tempdir");
        let home = tmp.path().to_string_lossy().into_owned();
        let h = home.clone();
        let hive = Arc::new(HiveManager::new(Box::new(move || Some(h.clone())), None));
        hive.set_user_home(Some(crate::path_util::join(&[home.as_str(), "user-home"])));
        hive.ensure_agent(
            meta("balin-1", "Balin", &home, false),
            EnsureAgentOpts::default(),
        )
        .expect("ensure_agent");
        Floor {
            _tmp: tmp,
            home,
            hive,
            servers: Mutex::new(Vec::new()),
        }
    }

    fn sock(&self) -> String {
        self.hive.sock_path().expect("sock path")
    }

    fn make(&self) -> Arc<HookServer> {
        let s = HookServer::new(
            self.hive.clone(),
            noop_emit(),
            config(true),
            None,
            None,
            None,
        );
        self.servers.lock().push(s.clone());
        s
    }

    fn hook_log(&self) -> Vec<Value> {
        self.hive
            .log_tail(5000)
            .into_iter()
            .filter(|e| e["kind"] == "hooks")
            .collect()
    }
}

/// What a shim does: connect, send one JSON line, read the reply.
async fn round_trip(sock: &str, payload: Value) -> io::Result<String> {
    timeout(IO_TIMEOUT, async {
        let mut c = transport::connect(sock).await?;
        c.write_all(format!("{payload}\n").as_bytes()).await?;
        let mut out = Vec::new();
        c.read_to_end(&mut out).await?;
        Ok(String::from_utf8_lossy(&out).into_owned())
    })
    .await
    .unwrap_or_else(|_| Err(io::Error::new(io::ErrorKind::TimedOut, "round trip")))
}

fn unknown_hook() -> Value {
    json!({ "hook_event_name": "Unknown", "agent_id": "balin-1" })
}

/// Poll until `f()` is true, at most `ms`.
async fn wait_for(mut f: impl FnMut() -> bool, ms: u64) -> bool {
    let until = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < until {
        if f() {
            return true;
        }
        sleep(Duration::from_millis(20)).await;
    }
    f()
}

fn exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}

// ───────────────────────── hooks-socket.test.cjs ─────────────────────────

#[tokio::test]
async fn a_successful_bind_is_reported() {
    let f = Floor::new();
    let sock = f.sock();
    let a = f.make();
    a.start();
    assert!(
        wait_for(|| exists(&sock), 3000).await,
        "socket file appears"
    );
    assert_eq!(round_trip(&sock, unknown_hook()).await.expect("rt"), "{}");
    let log = f.hook_log();
    let states: Vec<&Value> = log.iter().map(|e| &e["state"]).collect();
    assert_eq!(states, vec![&json!("listening")]);
    assert_eq!(log[0]["path"], json!(sock));
    let h = a.health();
    assert!(h.listening, "{h:?}");
    assert_eq!(h.path.as_deref(), Some(sock.as_str()));
    assert_eq!(h.last_error, None);
    assert_eq!(h.attempts, 0);
    assert_eq!(h.orphans, 0);
    assert!(h.since.is_some());
}

#[derive(Default)]
struct FakeHive {
    sock: Mutex<Option<String>>,
    logs: Mutex<Vec<Value>>,
}

impl HookHive for FakeHive {
    fn sock_path(&self) -> Option<String> {
        self.sock.lock().clone()
    }
    fn append_log(&self, event: Value) {
        self.logs.lock().push(event);
    }
}

#[tokio::test]
async fn a_failed_bind_is_loud_and_retried_and_toasts_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let hive = Arc::new(FakeHive::default());
    *hive.sock.lock() = Some(
        tmp.path()
            .join("nope")
            .join("hooks.sock")
            .to_string_lossy()
            .into_owned(),
    );
    let a = HookServer::new(hive.clone(), noop_emit(), config(true), None, None, None);
    let toasts = capture_toasts(&a);
    let h = a.ensure_listening().await;
    assert!(!h.listening);
    assert!(
        ["ENOENT", "EACCES"].contains(&h.last_error.as_deref().unwrap_or("")),
        "{h:?}"
    );
    assert_eq!(h.attempts, 1);
    {
        let logs = hive.logs.lock();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["kind"], "hooks");
        assert_eq!(logs[0]["state"], "bind-failed");
        assert_eq!(logs[0]["code"], json!(h.last_error));
    }
    assert_eq!(toasts.lock().len(), 0, "the first failure retries quietly");
    for _ in 0..6 {
        a.ensure_listening().await;
    }
    assert!(a.health().attempts >= 6, "attempts={}", a.health().attempts);
    let t = toasts.lock().clone();
    assert_eq!(t.len(), 1, "exactly one toast per outage");
    assert!(t[0].0.to_lowercase().contains("hooks are down"));
    assert!(t[0].1.to_lowercase().contains("allowed"));
    a.stop();
}

#[cfg(unix)]
#[tokio::test]
async fn stop_removes_only_the_socket_file_it_bound() {
    let f = Floor::new();
    let sock = f.sock();
    let a = f.make();
    a.start();
    assert!(wait_for(|| exists(&sock), 3000).await);
    // The #277 shape: A lingers on quit, its file goes away, B binds the same path.
    std::fs::remove_file(&sock).expect("rm");
    let b = f.make();
    b.start();
    assert!(wait_for(|| exists(&sock), 3000).await);
    assert_eq!(
        round_trip(&sock, unknown_hook()).await.expect("B serves"),
        "{}"
    );
    a.stop();
    sleep(Duration::from_millis(50)).await;
    assert!(exists(&sock), "B's socket file survives A.stop()");
    assert_eq!(
        round_trip(&sock, unknown_hook())
            .await
            .expect("B still serves"),
        "{}"
    );
    b.stop();
    sleep(Duration::from_millis(50)).await;
    assert!(!exists(&sock), "B removes its own file");
}

#[cfg(unix)]
#[tokio::test]
async fn the_beat_rebinds_when_the_socket_file_disappears() {
    let f = Floor::new();
    let sock = f.sock();
    let a = f.make();
    a.ensure_listening().await;
    std::fs::remove_file(&sock).expect("rm");
    let err = round_trip(&sock, unknown_hook())
        .await
        .expect_err("no file");
    assert_eq!(
        err.kind(),
        io::ErrorKind::NotFound,
        "every shim fails to connect"
    );
    assert!(a.health().listening, "and the server itself cannot tell");
    let h = a.ensure_listening().await;
    assert!(h.listening, "{h:?}");
    assert_eq!(round_trip(&sock, unknown_hook()).await.expect("rt"), "{}");
    let seq: Vec<String> = f
        .hook_log()
        .iter()
        .map(|e| {
            let state = e["state"].as_str().unwrap_or("").to_string();
            match e["code"].as_str() {
                Some(c) => format!("{state}:{c}"),
                None => state,
            }
        })
        .collect();
    assert_eq!(seq, vec!["listening", "lost:ENOENT", "listening"]);
}

#[cfg(unix)]
#[tokio::test]
async fn the_beat_never_steals_a_socket_another_live_server_owns() {
    let f = Floor::new();
    let sock = f.sock();
    let a = f.make();
    a.ensure_listening().await;
    std::fs::remove_file(&sock).expect("rm");
    let b = f.make();
    b.ensure_listening().await;
    let h = a.ensure_listening().await;
    assert!(!h.listening, "{h:?}");
    assert_eq!(h.last_error.as_deref(), Some("EADDRINUSE"));
    assert_eq!(
        h.orphans, 1,
        "A abandoned its listener rather than closing it"
    );
    assert_eq!(
        round_trip(&sock, unknown_hook()).await.expect("B serves"),
        "{}"
    );
    b.stop();
    for _ in 0..20 {
        if a.ensure_listening().await.listening {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert!(a.health().listening);
    assert_eq!(
        round_trip(&sock, unknown_hook()).await.expect("A serves"),
        "{}"
    );
}

#[tokio::test]
async fn a_hive_with_no_root_is_not_silent_and_binds_once_the_root_appears() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let hive = Arc::new(FakeHive::default());
    let a = HookServer::new(hive.clone(), noop_emit(), config(true), None, None, None);
    let h = a.ensure_listening().await;
    assert!(!h.listening);
    assert_eq!(h.last_error.as_deref(), Some("NOROOT"));
    assert_eq!(h.path, None);
    #[cfg(unix)]
    let sock = tmp.path().join("hooks.sock").to_string_lossy().into_owned();
    #[cfg(windows)]
    let sock = format!(r"\\.\pipe\md-hooks-noroot-{}", uuid::Uuid::new_v4());
    *hive.sock.lock() = Some(sock);
    let h2 = a.ensure_listening().await;
    assert!(h2.listening, "{h2:?}");
    assert_eq!(
        hive.logs.lock().last().map(|e| e["state"].clone()),
        Some(json!("listening"))
    );
    a.stop();
    drop(tmp);
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_stopped_while_its_stale_socket_probe_is_in_flight_never_binds() {
    use std::os::unix::fs::FileTypeExt;
    let f = Floor::new();
    let sock = f.sock();
    // A leftover file at the socket path (a crashed run) makes bind() probe it first.
    std::fs::write(&sock, "").expect("write");
    let a = f.make();
    a.start(); // bind() is about to probe…
    a.stop(); // …and the runtime owning it shuts down meanwhile.
    sleep(Duration::from_millis(1000)).await; // longer than the probe's 750 ms ceiling
    assert!(!a.health().listening, "no listener appears after stop()");
    let ft = std::fs::metadata(&sock).expect("still there").file_type();
    assert!(!ft.is_socket(), "the path was left alone");
}

// ───────────────────────── hooks-framing.test.cjs ─────────────────────────

struct FramingServer {
    _tmp: TempDir,
    sock: String,
    routed: Arc<Mutex<Vec<Value>>>,
    hive: Arc<FakeHive>,
    server: Arc<HookServer>,
}

impl Drop for FramingServer {
    fn drop(&mut self) {
        self.server.stop();
    }
}

async fn open_server() -> FramingServer {
    let tmp = tempfile::Builder::new()
        .prefix("md-hooks-frame-")
        .tempdir()
        .expect("tempdir");
    #[cfg(unix)]
    let sock = tmp.path().join("hooks.sock").to_string_lossy().into_owned();
    #[cfg(windows)]
    let sock = format!(r"\\.\pipe\md-hooks-frame-{}", uuid::Uuid::new_v4());
    let hive = Arc::new(FakeHive::default());
    *hive.sock.lock() = Some(sock.clone());
    let server = HookServer::new(hive.clone(), noop_emit(), config(false), None, None, None);
    let routed: Arc<Mutex<Vec<Value>>> = Arc::default();
    let r = routed.clone();
    server.set_handler(Arc::new(move |p| {
        r.lock().push(p.clone());
        json!({})
    }));
    let h = server.ensure_listening().await;
    assert!(h.listening, "HookServer did not bind: {h:?}");
    FramingServer {
        _tmp: tmp,
        sock,
        routed,
        hive,
        server,
    }
}

struct Sent {
    did_close: bool,
    response: String,
}

async fn send_chunks(sock: &str, chunks: Vec<Vec<u8>>, pause_ms: u64, timeout_ms: u64) -> Sent {
    let c = timeout(IO_TIMEOUT, transport::connect(sock))
        .await
        .expect("connect timeout")
        .expect("connect");
    let (mut rd, mut wr) = tokio::io::split(c);
    let reader = tokio::spawn(async move {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 8192];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break, // end or reset: closed either way
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
        out
    });
    let n = chunks.len();
    for (i, chunk) in chunks.into_iter().enumerate() {
        // Rejection may reset the connection mid-write.
        let _ = wr.write_all(&chunk).await;
        if pause_ms > 0 && i + 1 < n {
            sleep(Duration::from_millis(pause_ms)).await;
        }
    }
    match timeout(Duration::from_millis(timeout_ms), reader).await {
        Ok(Ok(out)) => Sent {
            did_close: true,
            response: String::from_utf8_lossy(&out).into_owned(),
        },
        _ => Sent {
            did_close: false,
            response: String::new(),
        },
    }
}

fn framed_payload_with_byte_length(len: usize) -> Vec<u8> {
    let empty = json!({ "message": "" }).to_string().len();
    assert!(len >= empty);
    let text = json!({ "message": "x".repeat(len - empty) }).to_string();
    assert_eq!(text.len(), len);
    format!("{text}\n").into_bytes()
}

fn split_inside(frame: &[u8], ch: &str) -> usize {
    let needle = ch.as_bytes();
    let start = frame
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("frame contains the character");
    start + 1
}

fn rejections(hive: &FakeHive) -> Vec<Value> {
    hive.logs
        .lock()
        .iter()
        .filter(|l| l["kind"] == "hook-frame-rejected")
        .cloned()
        .collect()
}

#[tokio::test]
async fn cjk_payload_survives_a_split_inside_a_multibyte_code_point() {
    let s = open_server().await;
    let payload = json!({ "message": "靽桀儔皜祈岫" });
    let frame = format!("{payload}\n").into_bytes();
    let split = split_inside(&frame, "靽");
    let r = send_chunks(
        &s.sock,
        vec![frame[..split].to_vec(), frame[split..].to_vec()],
        25,
        1000,
    )
    .await;
    assert!(r.did_close);
    assert_eq!(*s.routed.lock(), vec![payload]);
}

#[tokio::test]
async fn emoji_payload_survives_a_split_inside_a_four_byte_code_point() {
    let s = open_server().await;
    let payload = json!({ "message": "deploy 🚀 ready" });
    let frame = format!("{payload}\n").into_bytes();
    let split = split_inside(&frame, "🚀");
    let r = send_chunks(
        &s.sock,
        vec![frame[..split].to_vec(), frame[split..].to_vec()],
        25,
        1000,
    )
    .await;
    assert!(r.did_close);
    assert_eq!(*s.routed.lock(), vec![payload]);
}

#[tokio::test]
async fn ordinary_fragmented_frame_retains_one_request_behavior() {
    let s = open_server().await;
    let payload = json!({ "hook_event_name": "Stop", "message": "plain ASCII" });
    let frame = format!("{payload}\n").into_bytes();
    let r = send_chunks(
        &s.sock,
        vec![
            frame[..5].to_vec(),
            frame[5..17].to_vec(),
            frame[17..].to_vec(),
        ],
        10,
        1000,
    )
    .await;
    assert!(r.did_close);
    assert_eq!(*s.routed.lock(), vec![payload]);
    assert_eq!(r.response, "{}");
}

#[tokio::test]
async fn oversized_incomplete_frame_is_rejected_without_routing() {
    let s = open_server().await;
    let r = send_chunks(&s.sock, vec![vec![0x78; MAX_HOOK_FRAME_BYTES + 1]], 0, 1000).await;
    assert!(r.did_close, "server retained an oversized incomplete frame");
    assert!(s.routed.lock().is_empty());
    assert_eq!(r.response, "");
    assert_eq!(
        rejections(&s.hive),
        vec![json!({
            "kind": "hook-frame-rejected", "reason": "frame-too-large",
            "bytes": MAX_HOOK_FRAME_BYTES + 1, "limit": MAX_HOOK_FRAME_BYTES
        })]
    );
}

#[tokio::test]
async fn payload_exactly_at_the_byte_limit_is_accepted() {
    let s = open_server().await;
    let frame = framed_payload_with_byte_length(MAX_HOOK_FRAME_BYTES);
    let r = send_chunks(&s.sock, vec![frame], 0, 1000).await;
    assert!(r.did_close);
    let routed = s.routed.lock();
    assert_eq!(routed.len(), 1);
    assert!(!routed[0]["message"].as_str().unwrap_or("").is_empty());
    assert_eq!(r.response, "{}");
}

#[tokio::test]
async fn payload_one_byte_above_the_limit_is_rejected() {
    let s = open_server().await;
    let frame = framed_payload_with_byte_length(MAX_HOOK_FRAME_BYTES + 1);
    let r = send_chunks(&s.sock, vec![frame], 0, 1000).await;
    assert!(r.did_close);
    assert!(s.routed.lock().is_empty());
    assert_eq!(r.response, "");
    assert_eq!(
        rejections(&s.hive),
        vec![json!({
            "kind": "hook-frame-rejected", "reason": "frame-too-large",
            "bytes": MAX_HOOK_FRAME_BYTES + 1, "limit": MAX_HOOK_FRAME_BYTES
        })]
    );
}

// ───────────────────────── hooks-notification.test.cjs ─────────────────────────

struct NotifFloor {
    _f: Floor,
    server: Arc<HookServer>,
    toasts: Toasts,
}

impl NotifFloor {
    fn new(notifications: bool) -> Self {
        let f = Floor::new();
        let server = HookServer::new(
            f.hive.clone(),
            noop_emit(),
            config(notifications),
            None,
            None,
            None,
        );
        let toasts = capture_toasts(&server);
        NotifFloor {
            _f: f,
            server,
            toasts,
        }
    }

    fn fire(&self, extra: Value) -> Value {
        let mut p = json!({ "agent_id": "balin-1", "session_id": "s1" });
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
        self.server.handle(&p)
    }
}

#[test]
fn notification_idle_fires_a_toast() {
    let n = NotifFloor::new(true);
    n.fire(json!({ "hook_event_name": "Notification", "notification_type": "idle", "message": "anything" }));
    let t = n.toasts.lock();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].0, "balin-1");
}

#[test]
fn notification_waiting_for_your_input_fires_a_toast() {
    let n = NotifFloor::new(true);
    n.fire(
        json!({ "hook_event_name": "Notification", "message": "Claude is Waiting For Your Input" }),
    );
    assert_eq!(n.toasts.lock().len(), 1, "must be case-insensitive");
}

#[test]
fn notification_for_a_permission_request_does_not_toast() {
    let n = NotifFloor::new(true);
    n.fire(json!({
        "hook_event_name": "Notification", "notification_type": "permission",
        "message": "Claude wants to run a command"
    }));
    assert_eq!(n.toasts.lock().len(), 0);
}

#[test]
fn notification_with_neither_field_does_not_toast() {
    let n = NotifFloor::new(true);
    n.fire(json!({ "hook_event_name": "Notification" }));
    assert_eq!(n.toasts.lock().len(), 0);
}

#[test]
fn stop_fires_finished_idle() {
    let n = NotifFloor::new(true);
    n.fire(json!({ "hook_event_name": "Stop" }));
    let t = n.toasts.lock();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].1, "finished — idle");
}

#[test]
fn stop_with_stop_hook_active_does_not_renotify() {
    let n = NotifFloor::new(true);
    n.fire(json!({ "hook_event_name": "Stop", "stop_hook_active": true }));
    assert_eq!(n.toasts.lock().len(), 0);
}

#[test]
fn subagent_stop_behaves_like_stop() {
    let n = NotifFloor::new(true);
    n.fire(json!({ "hook_event_name": "SubagentStop" }));
    let t = n.toasts.lock();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].1, "finished — idle");
}

#[test]
fn notifications_off_suppresses_the_toast_but_the_hook_resolves() {
    let n = NotifFloor::new(false);
    let res = n.fire(json!({ "hook_event_name": "Stop" }));
    assert_eq!(n.toasts.lock().len(), 0);
    assert_eq!(res, json!({}));
}

// ───────────────────────── standing-goal-injection.test.cjs ─────────────────────────

struct GoalHive;
impl HookHive for GoalHive {}

struct GoalHarness {
    server: Arc<HookServer>,
    goal: Arc<Mutex<Option<String>>>,
}

impl GoalHarness {
    fn new() -> Self {
        let goal = Arc::new(Mutex::new(Some("Ship the release safely.".to_string())));
        let g = goal.clone();
        let server = HookServer::new(
            Arc::new(GoalHive),
            noop_emit(),
            config(false),
            None,
            Some(Arc::new(move |_| g.lock().clone())),
            None,
        );
        GoalHarness { server, goal }
    }
    fn fire(&self, event: &str, session: &str, agent: &str) -> String {
        let res = self
            .server
            .handle(&json!({ "agent_id": agent, "hook_event_name": event, "session_id": session }));
        context(&res)
    }
    fn set_goal(&self, g: Option<&str>) {
        *self.goal.lock() = g.map(str::to_string);
    }
}

fn context(res: &Value) -> String {
    res.pointer("/hookSpecificOutput/additionalContext")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

#[test]
fn an_unchanged_standing_goal_is_injected_once() {
    let h = GoalHarness::new();
    assert!(
        h.fire("SessionStart", "session-1", "balin-1")
            .contains("Ship the release safely")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
}

#[test]
fn a_goal_edit_is_delivered_on_the_next_prompt_and_only_once() {
    let h = GoalHarness::new();
    h.fire("SessionStart", "session-1", "balin-1");
    h.set_goal(Some("Prepare the customer handoff."));
    assert!(
        h.fire("UserPromptSubmit", "session-1", "balin-1")
            .contains("Prepare the customer handoff")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
}

#[test]
fn a_new_session_receives_the_goal_even_when_unchanged() {
    let h = GoalHarness::new();
    h.fire("SessionStart", "session-1", "balin-1");
    assert!(
        h.fire("SessionStart", "session-2", "balin-1")
            .contains("Ship the release safely")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-2", "balin-1"), "");
}

#[test]
fn a_prompt_before_session_start_still_receives_the_goal_once() {
    let h = GoalHarness::new();
    assert!(
        h.fire("UserPromptSubmit", "session-1", "balin-1")
            .contains("Ship the release safely")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
}

#[test]
fn clearing_a_goal_explicitly_revokes_the_old_briefing() {
    let h = GoalHarness::new();
    h.fire("SessionStart", "session-1", "balin-1");
    h.set_goal(None);
    assert!(
        h.fire("UserPromptSubmit", "session-1", "balin-1")
            .contains("Cleared by the operator")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
}

#[test]
fn goal_delivery_state_is_isolated_per_agent() {
    let h = GoalHarness::new();
    h.fire("SessionStart", "session-1", "balin-1");
    assert!(
        h.fire("UserPromptSubmit", "session-1", "dwalin-1")
            .contains("Ship the release safely")
    );
    assert_eq!(h.fire("UserPromptSubmit", "session-1", "balin-1"), "");
}

// ───────────────────────── hive-roster-injection.test.cjs (hook half) ─────────────────────────

struct RosterFloor {
    f: Floor,
    server: Arc<HookServer>,
}

impl RosterFloor {
    fn new(steer: Option<&str>) -> Self {
        let f = Floor::new();
        f.hive
            .ensure_agent(
                meta("god-1", "Durin", &f.home, true),
                EnsureAgentOpts::default(),
            )
            .expect("god");
        let control = steer.map(|s| {
            let c = Arc::new(ControlRegistry::new());
            c.steer("god-1", s);
            c
        });
        let server = HookServer::new(
            f.hive.clone(),
            noop_emit(),
            config(false),
            control,
            None,
            None,
        );
        RosterFloor { f, server }
    }

    fn fire(&self, agent: &str, event: &str, extra: Value) -> Value {
        let mut p = json!({ "agent_id": agent, "hook_event_name": event, "session_id": "s1" });
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
        self.server.handle(&p)
    }

    fn snapshot(&self) {
        self.f.hive.write_fleet_snapshot(&json!({
            "ts": now_ms() - 4000,
            "agents": [
                {"id": "god-1", "name": "Durin", "role": "orchestrator", "isGod": true, "lastActiveSecAgo": 6, "inboxBacklog": 2},
                {"id": "balin-1", "name": "Balin", "role": "agent", "lastActiveSecAgo": 240, "inboxBacklog": 0},
                {"id": "dwalin-1", "name": "Dwalin", "role": "agent", "lastActiveSecAgo": null, "inboxBacklog": 0}
            ]
        }));
    }
}

#[test]
fn each_agent_line_carries_its_live_context_occupancy() {
    let r = RosterFloor::new(None);
    r.snapshot();
    assert!(
        !r.f.hive
            .roster_context(None)
            .unwrap_or_default()
            .contains("ctx "),
        "no occupancy when no statusLine tick has fired"
    );
    r.fire(
        "god-1",
        "Status",
        json!({ "context_window": { "total_input_tokens": 124000, "context_window_size": 200000 } }),
    );
    r.fire(
        "balin-1",
        "Status",
        json!({ "context_window": { "total_input_tokens": 99000, "context_window_size": 100000 } }),
    );
    let line = context(&r.fire("god-1", "UserPromptSubmit", json!({})));
    assert!(line.contains("LIVE ROSTER"), "roster injected on prompt");
    let re = |p: &str| regex::Regex::new(p).expect("regex");
    assert!(re(r"god-1[^;]*ctx 62%").is_match(&line), "{line}");
    assert!(re(r"balin-1[^;]*ctx 99%").is_match(&line), "{line}");
    assert!(
        re(r"dwalin-1[^;]*\(agent, no activity yet\)").is_match(&line),
        "{line}"
    );
    assert!(!line.contains('\n'));
}

#[test]
fn god_gets_the_roster_on_session_start_and_every_prompt_nobody_else() {
    let r = RosterFloor::new(None);
    r.snapshot();
    let start = r.fire("god-1", "SessionStart", json!({}));
    assert!(context(&start).contains("LIVE ROSTER"));
    assert_eq!(start["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert!(context(&r.fire("god-1", "UserPromptSubmit", json!({}))).contains("LIVE ROSTER"));
    assert!(!context(&r.fire("balin-1", "SessionStart", json!({}))).contains("LIVE ROSTER"));
    assert!(!context(&r.fire("balin-1", "UserPromptSubmit", json!({}))).contains("LIVE ROSTER"));
    assert!(
        !context(&r.fire("god-1", "PostToolUse", json!({}))).contains("LIVE ROSTER"),
        "prompt boundaries only"
    );
}

#[test]
fn a_queued_operator_steer_is_not_swallowed_by_the_roster() {
    let steer = "OPERATOR: stop and summarize.";
    let r = RosterFloor::new(Some(steer));
    r.snapshot();
    let ctx = context(&r.fire("god-1", "UserPromptSubmit", json!({})));
    assert!(ctx.contains("LIVE ROSTER"));
    assert!(ctx.contains(steer), "the two must merge, not race");
}

#[test]
fn a_corrupt_fleet_json_degrades_to_no_injection() {
    let r = RosterFloor::new(None);
    r.snapshot();
    let fleet = crate::path_util::join(&[r.f.hive.root().expect("root").as_str(), "fleet.json"]);
    std::fs::write(&fleet, "{ not json").expect("write");
    assert_eq!(r.f.hive.roster_context(None), None);
    let res = r.fire("god-1", "SessionStart", json!({}));
    assert!(!context(&res).contains("LIVE ROSTER"));
}

// ───────────────────────── extra: operator control branches ─────────────────────────

#[test]
fn halt_and_deny_and_transcript_capture() {
    let f = Floor::new();
    let control = Arc::new(ControlRegistry::new());
    let emitted: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let e = emitted.clone();
    let server = HookServer::new(
        f.hive.clone(),
        Arc::new(move |ch, p| e.lock().push((ch.to_string(), p))),
        config(false),
        Some(control.clone()),
        None,
        None,
    );
    let res = server.handle(&json!({
        "agent_id": "balin-1", "hook_event_name": "PostToolUse", "tool_name": "Bash",
        "transcript_path": "/tmp/t.jsonl"
    }));
    assert_eq!(res, json!({}));
    assert_eq!(
        server.transcript_path("balin-1").as_deref(),
        Some("/tmp/t.jsonl")
    );
    assert_eq!(
        emitted.lock().last().cloned(),
        Some((
            "hive:hookEvent".to_string(),
            json!({ "agentId": "balin-1", "event": "PostToolUse", "tool": "Bash", "blocked": false })
        ))
    );

    control.pause("balin-1", true);
    let res = server.handle(&json!({ "agent_id": "balin-1", "hook_event_name": "PreToolUse" }));
    assert_eq!(
        res["hookSpecificOutput"]["permissionDecision"], "deny",
        "{res}"
    );

    control.halt("balin-1");
    let res = server.handle(&json!({ "agent_id": "balin-1", "hook_event_name": "PreToolUse" }));
    assert_eq!(
        res,
        json!({ "continue": false, "stopReason": "Halted by the operator from the floor." })
    );

    // An invalid hook event (non-string tool) is never emitted.
    let before = emitted.lock().len();
    server.handle(
        &json!({ "agent_id": "dwalin-1", "hook_event_name": "PostToolUse", "tool_name": 42 }),
    );
    assert_eq!(emitted.lock().len(), before);
}

// ───────────────────────── end to end ─────────────────────────

/// Start the server on a temporary socket, send an event as a CLI shim would, check the
/// effect on the hive and on the renderer stream, stop cleanly.
#[tokio::test]
async fn end_to_end_a_shim_event_reaches_the_hive_and_the_floor() {
    let f = Floor::new();
    let sock = f.sock();
    let emitted: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let e = emitted.clone();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sn = seen.clone();
    let server = HookServer::new(
        f.hive.clone(),
        Arc::new(move |ch, p| e.lock().push((ch.to_string(), p))),
        config(false),
        Some(Arc::new(ControlRegistry::new())),
        None,
        Some(Arc::new(move |a, ev, _| {
            sn.lock().push(format!("{}:{ev}", a.unwrap_or("-")))
        })),
    );
    f.servers.lock().push(server.clone());
    server.start();
    assert!(wait_for(|| server.health().listening, 3000).await, "bound");

    let reply = round_trip(
        &sock,
        json!({
            "hook_event_name": "SessionStart", "agent_id": "balin-1",
            "session_id": "sess-42", "source": "startup"
        }),
    )
    .await
    .expect("round trip");
    assert_eq!(reply, "{}");
    assert_eq!(f.hive.last_session("balin-1").as_deref(), Some("sess-42"));
    assert_eq!(*seen.lock(), vec!["balin-1:SessionStart".to_string()]);
    assert!(emitted.lock().iter().any(|(ch, p)| ch == "hive:hookEvent"
        && p["event"] == "SessionStart"
        && p["source"] == "startup"));

    // The ownership ping is answered and never reaches the hook path.
    let pong = round_trip(&sock, json!({ "ping": "n-1" }))
        .await
        .expect("ping");
    let pong: Value = serde_json::from_str(&pong).expect("json");
    assert_eq!(pong["pong"], "n-1");
    assert_eq!(pong["instance"], json!(server.instance_id));
    assert_eq!(seen.lock().len(), 1);

    server.stop();
    assert!(!server.health().listening);
    #[cfg(unix)]
    assert!(!exists(&sock), "stop() removed its socket file");
    assert!(
        round_trip(&sock, unknown_hook()).await.is_err(),
        "nothing listens anymore"
    );
}
