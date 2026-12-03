//! Port of `src/main/hooks.ts`: `HookServer`, the bridge between the agents' CLI lifecycle
//! hooks and the harness.
//!
//! Each spawned agent is launched with hooks pointing at a tiny shim (`HOOK_SHIM` in the
//! hive) that forwards the hook payload to the local socket this server listens on
//! (`HiveManager::sock_path`: `<hive>/hooks.sock`, or a named pipe on Windows). The server
//! drives avatar state (`hive:hookEvent`), the context gauge (`hive:contextUpdate`), the
//! operator controls (halt, deny, steer) and the god's roster / standing-goal injection.
//!
//! # Protocol (unchanged from the original)
//! One connection = one request. The shim writes ONE newline-delimited JSON frame (at most
//! [`MAX_HOOK_FRAME_BYTES`] bytes, newline excluded) and the server answers with one JSON
//! document, then ends the connection. A larger frame is logged (`hook-frame-rejected`) and
//! the connection is dropped without a reply. `{"ping": "<nonce>"}` is the ownership probe:
//! answered `{"pong": "<nonce>", "instance": "<this server's uuid>"}`, never a hook.
//!
//! # Public API
//! - trait [`HookHive`]: the part of the hive the server uses (`sock_path`, `append_log`,
//!   `record_session`, `is_god`, `roster_context`), implemented by `HiveManager`; every
//!   method has a neutral default so tests can fake a hive with a few lines.
//! - [`HookServer::new`]`(hive, emit, get_config, control, get_standing_goal, on_event)
//!   -> Arc<HookServer>` (the TS constructor; `control`, `get_standing_goal`, `on_event`
//!   optional).
//! - `start(&self)`: arms the server and binds asynchronously (needs a tokio runtime).
//! - `async ensure_listening(&self) -> HookSocketHealth`: bind / verify / re-bind (the beat).
//! - `health(&self) -> HookSocketHealth` (written into fleet.json by the beat).
//! - `stop(&self)`: synchronous; removes only the socket file it bound.
//! - `transcript_path(&self, agent_id) -> Option<String>`,
//!   `context_for(&self, agent_id) -> Option<AgentContext>`.
//! - `handle(&self, payload: &Value) -> Value`: one hook decision (what a connection runs).
//!
//! `HookServer` is `Send + Sync`, shared as `Arc<HookServer>`. Background work (accept loop,
//! connections, retry timer) runs on tokio tasks holding a `Weak`, so dropping the last
//! `Arc` ends them.
//!
//! Differences from the original: the socket file is unlinked explicitly when a listener we
//! own is closed (libuv did it on `close()`); a tokio listener binds synchronously, so the
//! "listening" event wait disappears; a frame that parses to a non-object JSON value is
//! handled as an empty payload (the original crashed its data handler on `null`).

use crate::config::HarnessConfig;
use crate::control::ControlRegistry;
use crate::hive::{ContextWindow, CtxOf, HiveManager};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::JoinHandle;

/// Maximum JSON payload bytes in one newline-delimited hook frame.
pub const MAX_HOOK_FRAME_BYTES: usize = 256 * 1024;

/// Back-off between automatic re-bind attempts after a failure. Once spent, the beat still
/// calls `ensure_listening` on its own cadence; the server just stops toasting.
const BIND_RETRY_MS: [u64; 5] = [500, 1_000, 2_000, 4_000, 8_000];

/// Ceiling of the ownership probe.
const PROBE_TIMEOUT_MS: u64 = 750;

/// Live health of the hook socket, the ONE endpoint every lifecycle hook travels through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSocketHealth {
    /// HIVE_SOCK, where the shims connect. `None` while the hive has no root.
    pub path: Option<String>,
    /// True only while our server is listening (and, POSIX, was last verified as ours).
    pub listening: bool,
    /// Epoch ms of the current bind; `None` when not listening.
    pub since: Option<i64>,
    /// The last bind/verify failure (`EADDRINUSE`, `ENOENT`, `NOROOT`, …) or `None`.
    pub last_error: Option<String>,
    /// Bind attempts since the last successful listen (0 when healthy).
    pub attempts: u32,
    /// Listeners abandoned because a stranger took the path.
    pub orphans: usize,
}

/// The latest context-window accounting of an agent (statusLine shim).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AgentContext {
    pub tokens: f64,
    pub limit: f64,
    pub ts: i64,
}

/// The part of the hive the hook server talks to. Defaults are neutral, as the duck-typed
/// fakes of the original tests.
pub trait HookHive: Send + Sync {
    fn sock_path(&self) -> Option<String> {
        None
    }
    fn append_log(&self, _event: Value) {}
    fn record_session(&self, _agent_id: &str, _session_id: &str) {}
    fn is_god(&self, _agent_id: &str) -> bool {
        false
    }
    fn roster_context(&self, _ctx_of: CtxOf<'_>) -> Option<String> {
        None
    }
}

impl HookHive for HiveManager {
    fn sock_path(&self) -> Option<String> {
        HiveManager::sock_path(self)
    }
    fn append_log(&self, event: Value) {
        HiveManager::append_log(self, event)
    }
    fn record_session(&self, agent_id: &str, session_id: &str) {
        HiveManager::record_session(self, agent_id, session_id)
    }
    fn is_god(&self, agent_id: &str) -> bool {
        HiveManager::is_god(self, agent_id)
    }
    fn roster_context(&self, ctx_of: CtxOf<'_>) -> Option<String> {
        HiveManager::roster_context(self, Some(ctx_of))
    }
}

/// Renderer sink for this hive's floors. Never fails.
pub type HookEmit = Arc<dyn Fn(&str, Value) + Send + Sync>;
/// The app config, read live.
pub type ConfigFn = Arc<dyn Fn() -> HarnessConfig + Send + Sync>;
/// Standing goal of an agent (durable roster).
pub type StandingGoalFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// Observer of every hook boundary: (agent id, event, message).
pub type HookObserver = Arc<dyn Fn(Option<&str>, &str, Option<&str>) + Send + Sync>;
type NotifyFn = Arc<dyn Fn(&str, &str) + Send + Sync>;
#[cfg(test)]
type HandlerFn = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

/// Identity of the socket FILE we bound (POSIX).
type FileMark = (u64, u64);

#[cfg(unix)]
fn mark_of(p: &str) -> Option<FileMark> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn mark_of(_p: &str) -> Option<FileMark> {
    None
}

fn same_mark(a: Option<FileMark>, b: Option<FileMark>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a == b)
}

/// Who answers at the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathOwner {
    Nobody,
    Other,
    Me,
}

/// Node-style error code of a bind failure.
fn err_code(e: &io::Error) -> String {
    #[cfg(unix)]
    if let Some(n) = e.raw_os_error() {
        let code = match n {
            libc::ENOENT => Some("ENOENT"),
            libc::EACCES => Some("EACCES"),
            libc::EADDRINUSE => Some("EADDRINUSE"),
            libc::ENOTDIR => Some("ENOTDIR"),
            libc::EPERM => Some("EPERM"),
            libc::EINVAL => Some("EINVAL"),
            libc::ENAMETOOLONG => Some("ENAMETOOLONG"),
            libc::EROFS => Some("EROFS"),
            _ => None,
        };
        if let Some(c) = code {
            return c.to_string();
        }
    }
    match e.kind() {
        io::ErrorKind::NotFound => "ENOENT".into(),
        io::ErrorKind::PermissionDenied => "EACCES".into(),
        io::ErrorKind::AddrInUse => "EADDRINUSE".into(),
        _ => e.to_string(),
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(unix)]
mod transport {
    use std::io;
    use tokio::net::{UnixListener, UnixStream};

    pub struct Listener(UnixListener);

    pub fn listen(path: &str) -> io::Result<Listener> {
        UnixListener::bind(path).map(Listener)
    }

    impl Listener {
        pub async fn accept(&mut self) -> io::Result<UnixStream> {
            self.0.accept().await.map(|(s, _)| s)
        }
    }

    pub async fn connect(path: &str) -> io::Result<UnixStream> {
        UnixStream::connect(path).await
    }
}

#[cfg(windows)]
mod transport {
    use std::io;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    /// A named pipe accepts one client per instance: a fresh instance is created after each
    /// connection, as `net.Server` does under the hood.
    pub struct Listener {
        path: String,
        next: NamedPipeServer,
    }

    pub fn listen(path: &str) -> io::Result<Listener> {
        let next = ServerOptions::new()
            .first_pipe_instance(true)
            .create(path)?;
        Ok(Listener {
            path: path.to_string(),
            next,
        })
    }

    impl Listener {
        pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let fresh = ServerOptions::new().create(&self.path)?;
            Ok(std::mem::replace(&mut self.next, fresh))
        }
    }

    pub async fn connect(path: &str) -> io::Result<NamedPipeClient> {
        ClientOptions::new().open(path)
    }
}

struct Bound {
    path: String,
    since: i64,
}

#[derive(Default)]
struct State {
    /// The accept loop of the current listener.
    server: Option<JoinHandle<()>>,
    mark: Option<FileMark>,
    bound: Option<Bound>,
    /// Listeners abandoned because a stranger owns the path now: closing one would
    /// remove the stranger's live socket. Kept alive until the process exits.
    orphans: Vec<JoinHandle<()>>,
    last_error: Option<String>,
    bind_attempts: u32,
    binding: bool,
    retry_timer: Option<JoinHandle<()>>,
    /// One toast per outage, not one per retry.
    alerted: bool,
    /// Set by `stop()`: only `start()` re-arms.
    stopped: bool,
}

#[derive(Clone)]
struct DeliveredGoal {
    session_id: Option<String>,
    goal: Option<String>,
}

/// The hook server of one hive. See the module docs.
pub struct HookServer {
    me: Weak<HookServer>,
    hive: Arc<dyn HookHive>,
    emit: HookEmit,
    get_config: ConfigFn,
    control: Option<Arc<ControlRegistry>>,
    get_standing_goal: Option<StandingGoalFn>,
    on_event: Option<HookObserver>,
    /// Echoed back by the ownership ping.
    instance_id: String,
    state: Mutex<State>,
    transcript_paths: Mutex<HashMap<String, String>>,
    context_by_id: Mutex<HashMap<String, AgentContext>>,
    delivered_goal_by_agent: Mutex<HashMap<String, DeliveredGoal>>,
    notifier: Mutex<NotifyFn>,
    #[cfg(test)]
    handler: Mutex<Option<HandlerFn>>,
}

fn s<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

fn truthy_str(v: Option<&str>) -> bool {
    v.is_some_and(|s| !s.is_empty())
}

impl HookServer {
    pub fn new(
        hive: Arc<dyn HookHive>,
        emit: HookEmit,
        get_config: ConfigFn,
        control: Option<Arc<ControlRegistry>>,
        get_standing_goal: Option<StandingGoalFn>,
        on_event: Option<HookObserver>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| HookServer {
            me: me.clone(),
            hive,
            emit,
            get_config,
            control,
            get_standing_goal,
            on_event,
            instance_id: uuid::Uuid::new_v4().to_string(),
            state: Mutex::new(State::default()),
            transcript_paths: Mutex::new(HashMap::new()),
            context_by_id: Mutex::new(HashMap::new()),
            delivered_goal_by_agent: Mutex::new(HashMap::new()),
            notifier: Mutex::new(Arc::new(crate::platform::notify)),
            #[cfg(test)]
            handler: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn set_notifier(&self, f: NotifyFn) {
        *self.notifier.lock() = f;
    }

    /// Replace `handle` for connection-level tests (the original overwrote the method).
    #[cfg(test)]
    fn set_handler(&self, f: HandlerFn) {
        *self.handler.lock() = Some(f);
    }

    /// Bind the hook socket, asynchronously; safe to call repeatedly. Needs a tokio runtime.
    pub fn start(&self) {
        self.state.lock().stopped = false;
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            log::error!("[hive] hook server start() outside a tokio runtime: not bound");
            return;
        };
        let Some(me) = self.me.upgrade() else { return };
        rt.spawn(async move {
            me.ensure_listening().await;
        });
    }

    /// The hook socket's live state.
    pub fn health(&self) -> HookSocketHealth {
        let path = self.hive.sock_path();
        let st = self.state.lock();
        let listening = st.server.is_some() && st.bound.is_some();
        HookSocketHealth {
            path,
            listening,
            since: if listening {
                st.bound.as_ref().map(|b| b.since)
            } else {
                None
            },
            last_error: st.last_error.clone(),
            attempts: st.bind_attempts,
            orphans: st.orphans.len(),
        }
    }

    /// Make sure something is listening at HIVE_SOCK, and that it is US. Boxed so the retry
    /// timer can spawn it from inside itself.
    pub fn ensure_listening(&self) -> Pin<Box<dyn Future<Output = HookSocketHealth> + Send + '_>> {
        Box::pin(self.ensure_listening_inner())
    }

    async fn ensure_listening_inner(&self) -> HookSocketHealth {
        {
            let st = self.state.lock();
            if st.stopped || st.binding {
                drop(st);
                return self.health();
            }
        }
        let Some(sock) = self.hive.sock_path() else {
            let mut st = self.state.lock();
            if st.last_error.as_deref() != Some("NOROOT") {
                st.last_error = Some("NOROOT".into());
                log::warn!(
                    "[hive] hook socket not bound: the hive has no root yet (the beat will retry)"
                );
            }
            drop(st);
            return self.health();
        };
        let (listening, mark) = {
            let st = self.state.lock();
            (st.server.is_some() && st.bound.is_some(), st.mark)
        };
        if listening {
            // Cheap check first (POSIX): the file at the path is still the one we bound.
            if mark.is_some() && same_mark(mark, mark_of(&sock)) {
                return self.health();
            }
            // Definitive check: does connecting to the path reach US?
            let owner = self.probe(&sock, PROBE_TIMEOUT_MS).await;
            if owner == PathOwner::Me {
                self.state.lock().mark = mark_of(&sock);
                return self.health();
            }
            let code = if owner == PathOwner::Other {
                "REPLACED"
            } else {
                "ENOENT"
            };
            self.detach(owner == PathOwner::Other);
            log::error!(
                "[hive] hook socket LOST ({code}): {sock} no longer reaches our listener — every hook has been allowed meanwhile"
            );
            self.hive.append_log(
                json!({ "kind": "hooks", "state": "lost", "path": sock, "code": code }),
            );
            if owner == PathOwner::Other {
                self.state.lock().bind_attempts += 1;
                self.fail(
                    &sock,
                    "EADDRINUSE",
                    "another process is listening there now",
                );
                return self.health();
            }
        }
        self.bind(&sock).await;
        self.health()
    }

    async fn bind(&self, sock: &str) {
        {
            let mut st = self.state.lock();
            st.binding = true;
            st.bind_attempts += 1;
        }
        self.bind_inner(sock).await;
        self.state.lock().binding = false;
    }

    async fn bind_inner(&self, sock: &str) {
        let posix = !cfg!(windows);
        if posix && std::path::Path::new(sock).exists() {
            // A file left by a crashed run is normal and is cleared. A file a LIVE stranger
            // accepts on is theirs: report it, never steal it.
            if self.probe(sock, PROBE_TIMEOUT_MS).await == PathOwner::Other {
                self.fail(sock, "EADDRINUSE", "another process is listening there");
                return;
            }
        }
        let outcome = {
            let mut st = self.state.lock();
            // stop() may have run during the probe: a stopped server never binds afterwards,
            // nor touches the path.
            if st.stopped {
                return;
            }
            if posix && std::path::Path::new(sock).exists() {
                let _ = std::fs::remove_file(sock); // listen() below reports it
            }
            match transport::listen(sock) {
                Ok(listener) => {
                    let weak = self.me.clone();
                    st.server = Some(tokio::spawn(accept_loop(weak, listener)));
                    st.mark = if posix { mark_of(sock) } else { None };
                    st.bound = Some(Bound {
                        path: sock.to_string(),
                        since: now_ms(),
                    });
                    st.last_error = None;
                    st.bind_attempts = 0;
                    st.alerted = false;
                    Ok(())
                }
                Err(e) => Err(err_code(&e)),
            }
        };
        match outcome {
            Ok(()) => {
                log::info!("[hive] hook server listening on {sock}");
                self.hive
                    .append_log(json!({ "kind": "hooks", "state": "listening", "path": sock }));
            }
            Err(code) => self.fail(sock, &code, "listen() failed"),
        }
    }

    /// A bind (or verify) failed: log it, schedule a retry, and once the back-off is spent,
    /// toast once per outage.
    fn fail(&self, sock: &str, code: &str, detail: &str) {
        let attempts = {
            let mut st = self.state.lock();
            st.last_error = Some(code.to_string());
            st.bind_attempts
        };
        log::error!(
            "[hive] hook socket bind FAILED ({code}) at {sock}: {detail} — attempt {attempts}. Until this recovers every agent hook is ALLOWED and no cost is recorded."
        );
        self.hive.append_log(json!({
            "kind": "hooks", "state": "bind-failed", "path": sock, "code": code, "attempt": attempts
        }));
        let i = attempts.saturating_sub(1) as usize;
        let mut toast = false;
        {
            let mut st = self.state.lock();
            if i < BIND_RETRY_MS.len() {
                if let Some(t) = st.retry_timer.take() {
                    t.abort();
                }
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    let weak = self.me.clone();
                    let ms = BIND_RETRY_MS[i];
                    st.retry_timer = Some(rt.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        let Some(me) = weak.upgrade() else { return };
                        me.state.lock().retry_timer = None;
                        me.ensure_listening().await;
                    }));
                }
            } else if !st.alerted {
                st.alerted = true;
                toast = true;
            }
        }
        if toast {
            self.notify(
                "Hive hooks are down",
                &format!(
                    "Nothing is listening at {sock} ({code}). Every agent hook is being allowed and no cost is recorded until this recovers."
                ),
            );
        }
    }

    /// Connect to the path and ask who is there.
    async fn probe(&self, sock: &str, timeout_ms: u64) -> PathOwner {
        let nonce = uuid::Uuid::new_v4().to_string();
        let connected = AtomicBool::new(false);
        let ask = async {
            let Ok(mut c) = transport::connect(sock).await else {
                return PathOwner::Nobody;
            };
            connected.store(true, Ordering::SeqCst);
            let line = format!("{}\n", json!({ "ping": nonce }));
            if c.write_all(line.as_bytes()).await.is_err() {
                return PathOwner::Other;
            }
            let mut data = Vec::new();
            if c.read_to_end(&mut data).await.is_err() {
                return PathOwner::Other;
            }
            match serde_json::from_slice::<Value>(&data) {
                Ok(r)
                    if r.get("pong").and_then(Value::as_str) == Some(nonce.as_str())
                        && r.get("instance").and_then(Value::as_str)
                            == Some(self.instance_id.as_str()) =>
                {
                    PathOwner::Me
                }
                _ => PathOwner::Other,
            }
        };
        match tokio::time::timeout(Duration::from_millis(timeout_ms), ask).await {
            Ok(owner) => owner,
            Err(_) if connected.load(Ordering::SeqCst) => PathOwner::Other,
            Err(_) => PathOwner::Nobody,
        }
    }

    /// Let go of the current listener. Closing (and unlinking the path) is right ONLY while
    /// the path still leads to our socket or to nothing; when a live stranger has bound it
    /// since, the listener is abandoned instead.
    fn detach(&self, orphan: bool) {
        let mut st = self.state.lock();
        Self::detach_locked(&mut st, orphan);
    }

    fn detach_locked(st: &mut State, orphan: bool) {
        let server = st.server.take();
        let path = st.bound.take().map(|b| b.path);
        st.mark = None;
        let Some(server) = server else { return };
        if orphan {
            st.orphans.push(server);
            return;
        }
        server.abort();
        // libuv unlink(2)ed the path on close(); a tokio listener does not.
        if !cfg!(windows)
            && let Some(p) = path
        {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Synchronous (quit and relaunch paths cannot wait for a probe): the file at the path
    /// is ours → close and remove it; missing → close; a DIFFERENT file → someone else bound
    /// the path after us: leave their socket alone and abandon ours.
    pub fn stop(&self) {
        let mut st = self.state.lock();
        st.stopped = true;
        if let Some(t) = st.retry_timer.take() {
            t.abort();
        }
        let sock = st.bound.as_ref().map(|b| b.path.clone());
        let now = match sock {
            Some(p) if !cfg!(windows) => mark_of(&p),
            _ => None,
        };
        let stranger = st.mark.is_some() && now.is_some() && !same_mark(st.mark, now);
        Self::detach_locked(&mut st, stranger);
    }

    /// The transcript file of an agent's CURRENT session, if any hook has fired.
    pub fn transcript_path(&self, agent_id: &str) -> Option<String> {
        self.transcript_paths.lock().get(agent_id).cloned()
    }

    /// The latest context-window accounting for an agent.
    pub fn context_for(&self, agent_id: &str) -> Option<AgentContext> {
        self.context_by_id.lock().get(agent_id).copied()
    }

    /// What one connection runs: the hook decision for one payload.
    pub fn handle(&self, payload: &Value) -> Value {
        #[cfg(test)]
        if let Some(h) = self.handler.lock().clone() {
            return h(payload);
        }
        // `handle(null)` threw in the original (and the reply was `{}`).
        let empty = Map::new();
        let p = match payload {
            Value::Null => return json!({}),
            Value::Object(m) => m,
            _ => &empty,
        };
        let agent_id = s(p, "agent_id");
        let event = s(p, "hook_event_name").unwrap_or("Unknown");
        let message = s(p, "message");
        if let Some(cb) = &self.on_event {
            cb(agent_id, event, message);
        }
        if let (Some(a), Some(t)) = (agent_id.filter(|a| !a.is_empty()), s(p, "transcript_path"))
            && !t.is_empty()
        {
            self.transcript_paths
                .lock()
                .insert(a.to_string(), t.to_string());
        }
        let agent = agent_id.filter(|a| !a.is_empty());

        // Status-line telemetry: retained and forwarded, never a real hook boundary.
        if event == "Status" {
            let cw = p.get("context_window").and_then(Value::as_object);
            if let (Some(a), Some(cw)) = (agent, cw)
                && let (Some(tokens), Some(limit)) = (
                    cw.get("total_input_tokens").and_then(Value::as_f64),
                    cw.get("context_window_size").and_then(Value::as_f64),
                )
                && limit > 0.0
            {
                self.context_by_id.lock().insert(
                    a.to_string(),
                    AgentContext {
                        tokens,
                        limit,
                        ts: now_ms(),
                    },
                );
                (self.emit)(
                    "hive:contextUpdate",
                    json!({ "agentId": a, "tokens": cw["total_input_tokens"], "limit": cw["context_window_size"] }),
                );
            }
            return json!({});
        }

        // 7C.3: a graceful operator HALT overrides everything.
        if let (Some(a), Some(c)) = (agent, &self.control)
            && c.should_halt(a)
        {
            self.emit_hook(agent_id, event, p, false);
            return json!({ "continue": false, "stopReason": "Halted by the operator from the floor." });
        }

        let session_id = s(p, "session_id");
        if let Some(a) = agent
            && let Some(sid) = session_id.filter(|s| !s.is_empty())
        {
            self.hive.record_session(a, sid);
        }

        if (event == "Stop" || event == "SubagentStop") && agent.is_some() {
            if p.get("stop_hook_active").is_some_and(js_truthy) {
                self.emit_hook(agent_id, event, p, false);
                return json!({});
            }
            self.notify(agent.unwrap_or("Agent"), "finished — idle");
            self.emit_hook(agent_id, event, p, false);
            return json!({});
        }

        // 7C.1: HITL gate at the PreToolUse boundary.
        if event == "PreToolUse"
            && let (Some(a), Some(c)) = (agent, &self.control)
        {
            let d = c.tool_decision(a);
            if d.deny {
                self.emit_hook(agent_id, event, p, false);
                return json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "deny",
                        "permissionDecisionReason": d.reason.unwrap_or_else(|| "Denied by operator.".into())
                    }
                });
            }
        }

        // 7C.2: queued operator guidance, delivered once.
        let mut steer: Option<String> = None;
        if (event == "UserPromptSubmit" || event == "PostToolUse")
            && let (Some(a), Some(c)) = (agent, &self.control)
        {
            steer = c.take_steer(a);
        }

        // God's live roster, at session start and on every prompt.
        let wants_roster = (event == "SessionStart" || event == "UserPromptSubmit")
            && agent.is_some_and(|a| self.hive.is_god(a));
        let roster = if wants_roster {
            let ctx = |id: &str| {
                self.context_for(id).map(|c| ContextWindow {
                    tokens: c.tokens,
                    limit: c.limit,
                })
            };
            self.hive.roster_context(&ctx)
        } else {
            None
        };

        // Standing goal: once per session, then only when it changes.
        let mut goal: Option<String> = None;
        if (event == "SessionStart" || event == "UserPromptSubmit")
            && let Some(a) = agent
        {
            let goal_raw = self.get_standing_goal.as_ref().and_then(|g| g(a));
            let session = session_id.map(str::to_string);
            let mut delivered_map = self.delivered_goal_by_agent.lock();
            let delivered = delivered_map.get(a).cloned();
            let new_session = delivered.as_ref().is_none_or(|d| d.session_id != session);
            let changed = delivered
                .as_ref()
                .is_some_and(|d| d.session_id == session && d.goal != goal_raw);
            if event == "SessionStart" || new_session || changed {
                delivered_map.insert(
                    a.to_string(),
                    DeliveredGoal {
                        session_id: session,
                        goal: goal_raw.clone(),
                    },
                );
                if let Some(g) = goal_raw.as_deref().filter(|g| !g.is_empty()) {
                    goal = Some(format!("<goal>\n{g}\n</goal>"));
                } else if changed && truthy_str(delivered.as_ref().and_then(|d| d.goal.as_deref()))
                {
                    goal = Some(
                        "<goal>\n[Cleared by the operator. Stop following the previous standing goal.]\n</goal>"
                            .into(),
                    );
                }
            }
        }

        let parts: Vec<String> = [roster, goal, steer]
            .into_iter()
            .flatten()
            .filter(|x| !x.is_empty())
            .collect();
        if !parts.is_empty() {
            self.emit_hook(agent_id, event, p, false);
            return json!({
                "hookSpecificOutput": {
                    "hookEventName": event,
                    "additionalContext": parts.join("\n\n")
                }
            });
        }

        // "Blocked waiting for the user" deserves a desktop toast too.
        if event == "Notification"
            && (s(p, "notification_type") == Some("idle")
                || message
                    .unwrap_or("")
                    .to_lowercase()
                    .contains("waiting for your input"))
        {
            self.notify(
                agent.unwrap_or("Agent"),
                message.unwrap_or("needs your attention"),
            );
        }

        self.emit_hook(agent_id, event, p, false);
        json!({})
    }

    /// Native desktop notification, gated on the `notifications` setting. Best-effort.
    fn notify(&self, title: &str, body: &str) {
        if (self.get_config)().notifications != Some(true) {
            return;
        }
        let n = self.notifier.lock().clone();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| n(title, body)));
    }

    fn emit_hook(
        &self,
        agent_id: Option<&str>,
        event: &str,
        p: &Map<String, Value>,
        blocked: bool,
    ) {
        // Key order and omissions as JSON.stringify of the original object literal.
        let mut o = Map::new();
        if let Some(a) = agent_id {
            o.insert("agentId".into(), json!(a));
        }
        o.insert("event".into(), json!(event));
        for (src, dst) in [
            ("tool_name", "tool"),
            ("notification_type", "notificationType"),
            ("source", "source"),
            ("message", "message"),
        ] {
            if let Some(v) = p.get(src) {
                o.insert(dst.into(), v.clone());
            }
        }
        o.insert("blocked".into(), json!(blocked));
        let payload = Value::Object(o);
        if !matches!(
            shared_core::port::validate_hook_event(payload.clone()),
            Ok(true)
        ) {
            log::warn!("[hive] rejected invalid hook event: {event}");
            return;
        }
        (self.emit)("hive:hookEvent", payload);
    }
}

fn js_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

async fn accept_loop(weak: Weak<HookServer>, mut listener: transport::Listener) {
    loop {
        match listener.accept().await {
            Ok(conn) => {
                if weak.strong_count() == 0 {
                    return;
                }
                tokio::spawn(serve(weak.clone(), conn));
            }
            Err(e) => {
                log::error!("[hive] hook server error: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// One shim connection: a bounded, newline-delimited JSON frame in, a JSON reply out.
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(weak: Weak<HookServer>, mut conn: S) {
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let reject = |bytes: usize| {
        if let Some(me) = weak.upgrade() {
            me.hive.append_log(json!({
                "kind": "hook-frame-rejected",
                "reason": "frame-too-large",
                "bytes": bytes,
                "limit": MAX_HOOK_FRAME_BYTES,
            }));
        }
    };
    let frame = loop {
        let n = match conn.read(&mut buf).await {
            Ok(0) | Err(_) => return, // shim hung up
            Ok(n) => n,
        };
        pending.extend_from_slice(&buf[..n]);
        match pending.iter().position(|b| *b == b'\n') {
            None => {
                if pending.len() > MAX_HOOK_FRAME_BYTES {
                    reject(pending.len());
                    return; // dropping the stream destroys the connection
                }
            }
            // The byte limit covers the JSON payload and excludes its newline.
            Some(nl) if nl > MAX_HOOK_FRAME_BYTES => {
                reject(nl);
                return;
            }
            Some(nl) => break String::from_utf8_lossy(&pending[..nl]).into_owned(),
        }
    };
    let Some(me) = weak.upgrade() else { return };
    let payload: Value = serde_json::from_str(&frame).unwrap_or_else(|_| json!({}));
    let reply = if let Some(nonce) = payload.get("ping").and_then(Value::as_str) {
        json!({ "pong": nonce, "instance": me.instance_id })
    } else {
        // The decision may touch the hive's files: off the async workers. A panic is the
        // original's `catch { res = {} }`.
        let server = me.clone();
        tokio::task::spawn_blocking(move || server.handle(&payload))
            .await
            .unwrap_or_else(|_| json!({}))
    };
    drop(me);
    let _ = conn.write_all(reply.to_string().as_bytes()).await;
    let _ = conn.shutdown().await;
}

#[cfg(test)]
mod tests;
