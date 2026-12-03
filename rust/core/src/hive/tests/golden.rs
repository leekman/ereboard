//! Replays `golden.cjs` against the port and compares with `golden.json`, recorded from
//! `src/main/hive.ts`: injected prompts, identity.md, generated docs, hook settings and
//! bridge files, spawn injections, notices and the registry. Byte-exact for text.
//!
//! Known, accepted difference: the KEY ORDER of a registry entry follows the struct
//! (`AgentMeta`) instead of the caller's object literal, so the registry is compared as
//! JSON values, not as text (ADR-003; the order carries no meaning).
//!
//! The TypeScript original is gone, so the Rust is now the source of truth for the prompts:
//! `EREBOARD_GOLDEN_UPDATE=1` makes `identity_md` and the injected-prompt checks write the
//! current output into `golden.json` instead of comparing (review the diff before committing).

use super::*;
use std::sync::{LazyLock, Mutex};

static GOLDEN: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../golden.json")).expect("golden.json"));

const EXEC: &str = "/opt/golden/node";

fn g(path: &[&str]) -> Value {
    let mut v = &*GOLDEN;
    for k in path {
        v = &v[*k];
    }
    assert!(!v.is_null(), "golden.json has no {path:?}");
    v.clone()
}

fn gs(path: &[&str]) -> String {
    g(path).as_str().expect("string").to_string()
}

fn updating() -> bool {
    std::env::var("EREBOARD_GOLDEN_UPDATE").as_deref() == Ok("1")
}

/// Serializes the read-modify-write of `golden.json` across parallel tests.
static GOLDEN_WRITE: Mutex<()> = Mutex::new(());

/// Writes `value` at `path` in the golden.json on disk, keeping the file's layout
/// (`JSON.stringify(_, null, 2)` + newline, key order preserved).
fn record(path: &[&str], value: &str) {
    let _guard = GOLDEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/src/hive/golden.json");
    let mut root: Value =
        serde_json::from_str(&std::fs::read_to_string(file).expect("read golden.json"))
            .expect("golden.json");
    let mut v = &mut root;
    for k in path {
        v = &mut v[*k];
    }
    *v = Value::String(value.to_string());
    let text = serde_json::to_string_pretty(&root).expect("ser") + "\n";
    std::fs::write(file, text).expect("write golden.json");
}

/// Compares with golden.json, or records into it under `EREBOARD_GOLDEN_UPDATE=1`.
fn check_text(actual: &str, path: &[&str], what: &str) {
    if updating() {
        record(path, actual);
    } else {
        assert_text(actual, &gs(path), what);
    }
}

struct Env {
    _tmp: TempDir,
    base: String,
    user_home: String,
    harness: String,
    hive: Arc<HiveManager>,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("md-golden-")
            .tempdir()
            .expect("tmp");
        let base = std::fs::canonicalize(tmp.path())
            .expect("realpath")
            .to_string_lossy()
            .into_owned();
        let user_home = join(&[base.as_str(), "user"]);
        let harness = join(&[base.as_str(), "harness"]);
        let h = harness.clone();
        let hive = Arc::new(HiveManager::new(Box::new(move || Some(h.clone())), None));
        hive.set_user_home(Some(user_home.clone()));
        hive.set_node_exec_path(Some(EXEC.into()));
        Self {
            _tmp: tmp,
            base,
            user_home,
            harness,
            hive,
        }
    }

    fn scrub_str(&self, s: &str) -> String {
        s.replace(&self.base, "<BASE>").replace(EXEC, "<EXEC>")
    }

    fn scrub(&self, v: &Value) -> Value {
        serde_json::from_str(&self.scrub_str(&v.to_string())).expect("scrubbed json")
    }

    fn root(&self) -> String {
        join(&[self.harness.as_str(), "hive"])
    }

    fn dir_of(&self, id: &str) -> String {
        join(&[self.root().as_str(), "agents", id])
    }

    fn ensure(&self, m: Value, opts: EnsureAgentOpts) -> SpawnInjection {
        let meta: AgentMeta = serde_json::from_value(m).expect("meta");
        self.hive.ensure_agent(meta, opts).expect("ensure_agent")
    }
}

fn metas() -> Vec<(&'static str, AgentMeta)> {
    let raw = json!({
        "god": {"id": "god-1", "name": "Durin", "role": "orchestrator (god)", "capabilities": ["plan", "review"], "cwd": "/w/repo", "isGod": true},
        "worker": {"id": "balin-1", "name": "Balin", "role": "backend dev", "cwd": "/w/repo",
                   "project": {"repoRoot": "/r/app", "isGit": true, "isolated": true, "worktreePath": "/w/a1", "branch": "agent/a1", "baseBranch": "main"}},
        "subdir": {"id": "ori-1", "name": "Ori", "cwd": "/r/mono/packages/x",
                   "project": {"repoRoot": "/r/mono", "isGit": true, "isolated": false, "subdir": "packages/x"}},
        "plain": {"id": "x", "name": "X", "cwd": "/w"},
        "po": {"id": "po-web", "name": "PO", "role": "product owner (PO)", "cwd": "/w/repo", "isPo": true}
    });
    ["god", "worker", "subdir", "plain", "po"]
        .into_iter()
        .map(|k| (k, serde_json::from_value(raw[k].clone()).expect("meta")))
        .collect()
}

fn assert_text(actual: &str, expected: &str, what: &str) {
    if actual != expected {
        let pos = actual
            .chars()
            .zip(expected.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let ctx = |s: &str| {
            s.chars()
                .skip(pos.saturating_sub(40))
                .take(120)
                .collect::<String>()
        };
        panic!(
            "{what} differs at char {pos}:\n  port:     {:?}\n  original: {:?}",
            ctx(actual),
            ctx(expected)
        );
    }
}

#[test]
fn identity_md() {
    for (k, m) in metas() {
        check_text(
            &texts::identity_text(&m),
            &["identity", k],
            &format!("identity.{k}"),
        );
    }
}

#[test]
fn repair_json_strings_cases() {
    for case in g(&["repair"]).as_array().expect("cases") {
        let raw = case["raw"].as_str().expect("raw");
        let got = serde_json::to_value(repair_json_strings(raw)).expect("ser");
        assert_eq!(got["text"], case["text"], "{raw:?}");
        assert_eq!(got["changed"], case["changed"], "{raw:?}");
        assert_eq!(got["repairs"], case["repairs"], "{raw:?}");
    }
}

/// One run of the whole script, in its order (later steps depend on earlier state).
#[test]
fn hive_lifecycle_matches_the_original() {
    let e = Env::new();
    let hive = &e.hive;
    hive.ensure_hive().expect("ensure_hive");
    let root = e.root();

    for f in [
        "PROTOCOL.md",
        "COMMANDS.md",
        "board.md",
        ".gitignore",
        "registry.json",
        "tasks.json",
        "bin/cth-hook.cjs",
    ] {
        assert_text(
            &e.scrub_str(&read(&join(&[root.as_str(), f]))),
            &gs(&["docs", f]),
            f,
        );
    }
    assert_text(
        &e.scrub_str(&read(&join(&[root.as_str(), "bin", "hive-node"]))),
        &gs(&["launcherBody"]),
        "launcher",
    );
    assert_text(
        &e.scrub_str(&read(&join(&[root.as_str(), "bin", "runtime", "node"]))),
        &gs(&["runtimeBody"]),
        "runtime",
    );

    // injected prompts
    e.ensure(json!({"id": "god-1", "name": "Durin", "provider": "claude", "cwd": e.harness, "isGod": true}), EnsureAgentOpts::default());
    let ms = metas();
    for (k, m) in &ms {
        let p = hive
            .injected_prompt_for(m, &e.dir_of(&m.id), &root)
            .expect("prompt");
        check_text(&e.scrub_str(&p), &["prompt", k], &format!("prompt.{k}"));
    }
    let meta = |k: &str| {
        ms.iter()
            .find(|(n, _)| *n == k)
            .map(|(_, m)| m.clone())
            .expect("meta")
    };
    hive.set_orchestrator_may_spawn(true);
    hive.set_runtime_info(Some(RuntimeInfo {
        version: "0.5.0".into(),
        packaged: true,
        app_path: Some("/Applications/Ereboard.app".into()),
    }));
    let p = hive
        .injected_prompt_for(&meta("god"), &e.dir_of("god-1"), &root)
        .expect("prompt");
    check_text(
        &e.scrub_str(&p),
        &["prompt", "godSpawnRuntime"],
        "prompt.godSpawnRuntime",
    );
    hive.set_runtime_info(Some(RuntimeInfo {
        version: "0.5.0-dev".into(),
        packaged: false,
        app_path: None,
    }));
    let p = hive
        .injected_prompt_for(&meta("worker"), &e.dir_of("balin-1"), &root)
        .expect("prompt");
    check_text(
        &e.scrub_str(&p),
        &["prompt", "workerRuntime"],
        "prompt.workerRuntime",
    );
    hive.set_orchestrator_may_spawn(false);
    hive.set_runtime_info(None);

    // per-session Claude settings
    let shim = join(&[root.as_str(), "bin", "cth-hook.cjs"]);
    let ids = [
        "sequential-thinking",
        "time",
        "fetch",
        "context7",
        "filesystem",
        "git",
        "github-token",
        "db",
        "email-calendar",
        "search-with-key",
    ];
    let consent = |on: bool| -> McpDefaultsMap {
        ids.iter()
            .map(|i| (i.to_string(), McpConsent { enabled: on }))
            .collect()
    };
    let cases = [
        (
            "bare",
            hive.hook_settings(&shim, "/w/repo", None, None, &[]),
        ),
        (
            "full",
            hive.hook_settings(
                &shim,
                "/w/repo",
                Some(&consent(true)),
                Some(Theme::Dark),
                &["/a".into(), "/b".into()],
            ),
        ),
        (
            "noneEnabled",
            hive.hook_settings(
                &shim,
                "/w/repo",
                Some(&consent(false)),
                Some(Theme::Light),
                &[],
            ),
        ),
    ];
    for (k, v) in cases {
        // Text, so key order is checked too (the original's object literal order).
        assert_text(
            &pretty(&e.scrub(&v)),
            &pretty(&g(&["hookSettings", k])),
            &format!("hookSettings.{k}"),
        );
    }

    // provider bridges
    std::fs::create_dir_all(join(&[e.user_home.as_str(), ".codex"])).expect("mkdir");
    std::fs::write(
        join(&[e.user_home.as_str(), ".codex", "config.toml"]),
        "model = \"o3\"\n",
    )
    .expect("w");
    let gdir = e.dir_of("gem-1");
    let gpath = hive.install_gemini_hooks(&gdir);
    assert_text(
        &e.scrub_str(&read(&gpath)),
        &gs(&["gemini", "settings"]),
        "gemini.settings",
    );
    assert_text(
        &read(&join(&[gdir.as_str(), ".gemini-hive", "gemini-hook.cjs"])),
        &gs(&["gemini", "shim"]),
        "gemini.shim",
    );
    let chome = hive.install_codex_hooks(&e.dir_of("cdx-1"), "cdx-1");
    assert_text(
        &e.scrub_str(&read(&join(&[chome.as_str(), "config.toml"]))),
        &gs(&["codexConfig"]),
        "codex config.toml",
    );
    let ohome = hive.install_opencode_plugin(&e.dir_of("oc-1"), Some(Theme::Light));
    assert_text(
        &read(&join(&[ohome.as_str(), "plugins", "hive-bridge.js"])),
        &gs(&["opencode", "plugin"]),
        "opencode plugin",
    );
    assert_text(
        &read(&join(&[ohome.as_str(), "tui.json"])),
        &gs(&["opencode", "tui"]),
        "opencode tui.json",
    );
    assert_text(
        &read(&join(&[ohome.as_str(), "opencode.json"])),
        &gs(&["opencode", "config"]),
        "opencode.json",
    );

    // spawn injections
    for p in ["claude", "codex", "gemini", "opencode", "custom"] {
        let inj = e.ensure(
            json!({"id": format!("inj-{p}"), "name": format!("Inj {p}"), "provider": p, "cwd": e.harness}),
            EnsureAgentOpts { theme: Some(Theme::Dark), extra_writable_dirs: Some(vec!["/x".into()]), ..Default::default() },
        );
        let got = e.scrub(&serde_json::to_value(&inj).expect("ser"));
        let want = g(&["injection", p]);
        assert_eq!(got["args"], want["args"], "injection.{p}.args");
        assert_eq!(got["env"], want["env"], "injection.{p}.env");
        assert_eq!(
            got.get("seedPrompt"),
            want.get("seedPrompt"),
            "injection.{p}.seedPrompt"
        );
    }

    // a worker's files
    e.ensure(
        json!({"id": "w-1", "name": "W", "provider": "claude", "cwd": e.harness}),
        EnsureAgentOpts::default(),
    );
    let w = e.dir_of("w-1");
    assert_text(
        &read(&join(&[w.as_str(), "memory.md"])),
        &gs(&["memory"]),
        "memory.md",
    );
    assert_text(
        &read(&join(&[w.as_str(), ".gitignore"])),
        &gs(&["agentGitignore"]),
        "agent .gitignore",
    );
    assert_text(
        &read(&join(&[w.as_str(), "cursor.json"])),
        &gs(&["cursor"]),
        "cursor.json",
    );
    assert_text(
        &e.scrub_str(&read(&join(&[w.as_str(), "identity.md"]))),
        &gs(&["identityFile"]),
        "identity file",
    );

    // the Stop-hook drain
    hive.send(
        &json!({"to": "god-1", "act": "request", "subject": "ping", "body": "hello"}),
        "w-1",
    )
    .expect("send");
    let reason = hive
        .drain_for_stop("god-1")
        .expect("drain")
        .reason
        .expect("reason");
    assert_text(&e.scrub_str(&reason), &gs(&["drain"]), "drain");

    // the malformed-outbox notice
    std::fs::write(
        join(&[w.as_str(), "outbox", "broken.json"]),
        "{\"to\":\"god\",\"body\":",
    )
    .expect("w");
    hive.route_once().expect("route");
    let notice = hive
        .inbox("w-1")
        .into_iter()
        .find(|m| m.subject.starts_with("Message NOT delivered"))
        .expect("notice");
    assert_text(
        &notice.subject,
        &gs(&["undeliverable", "subject"]),
        "undeliverable.subject",
    );
    assert_text(
        &notice.body,
        &gs(&["undeliverable", "body"]),
        "undeliverable.body",
    );

    // archived notice and bounces
    e.ensure(
        json!({"id": "gone", "name": "Gone", "provider": "claude", "cwd": e.harness}),
        EnsureAgentOpts::default(),
    );
    hive.set_archived("gone", true);
    hive.send(
        &json!({"to": "gone", "act": "query", "subject": "still?", "body": ""}),
        "w-1",
    )
    .expect("send");
    let archived = hive
        .inbox("w-1")
        .into_iter()
        .find(|m| m.subject.contains("is archived"))
        .expect("archived notice");
    assert_text(
        &archived.subject,
        &gs(&["archivedNotice", "subject"]),
        "archivedNotice.subject",
    );
    assert_text(
        &archived.body,
        &gs(&["archivedNotice", "body"]),
        "archivedNotice.body",
    );
    e.ensure(
        json!({"id": "po-web", "name": "PO", "provider": "claude", "cwd": e.harness, "isPo": true}),
        EnsureAgentOpts::default(),
    );
    e.ensure(
        json!({"id": "cust", "name": "Cust", "provider": "custom", "cwd": e.harness}),
        EnsureAgentOpts::default(),
    );
    for (to, subject) in [
        ("po-web", "to po-web"),
        ("cust", "to cust"),
        ("nobody", "to nobody"),
    ] {
        hive.send(
            &json!({"to": to, "act": "request", "subject": subject, "body": ""}),
            "w-1",
        )
        .expect("send");
    }
    let mut bounces: Vec<String> = hive
        .inbox("god-1")
        .into_iter()
        .map(|m| m.subject)
        .filter(|s| s.starts_with('['))
        .collect();
    bounces.sort();
    assert_eq!(json!(bounces), g(&["bounces"]));

    // the roster line
    hive.write_fleet_snapshot(&json!({"agents": [
        {"id": "god-1", "name": "Durin", "role": "orchestrator", "isGod": true, "lastActiveSecAgo": 6, "inboxBacklog": 2},
        {"id": "balin-1", "name": "Balin", "role": "agent", "lastActiveSecAgo": 240, "inboxBacklog": 0, "onHold": true},
        {"id": "dwalin-1", "role": "agent", "lastActiveSecAgo": 7200},
        {"id": "kili", "name": "Kili", "lastActiveSecAgo": null}
    ]}));
    let plain = hive.roster_context(None).expect("roster");
    assert_text(
        &e.scrub_str(&plain),
        &gs(&["roster", "plain"]),
        "roster.plain",
    );
    let ctx_of = |id: &str| match id {
        "god-1" => Some(ContextWindow {
            tokens: 124000.0,
            limit: 200000.0,
        }),
        "kili" => Some(ContextWindow {
            tokens: 1.0,
            limit: 3.0,
        }),
        _ => None,
    };
    let ctx = hive.roster_context(Some(&ctx_of)).expect("roster");
    assert_text(&e.scrub_str(&ctx), &gs(&["roster", "ctx"]), "roster.ctx");

    // the registry after all of it (values, not key order — see the module docs)
    let mut reg = read_json(&join(&[root.as_str(), "registry.json"])).expect("registry");
    if let Some(agents) = reg["agents"].as_object_mut() {
        for a in agents.values_mut() {
            a["lastSeen"] = json!(0);
        }
    }
    let want = g(&["registryAfter"]);
    let got = e.scrub(&reg);
    assert_eq!(got["godId"], want["godId"]);
    let (ga, wa) = (
        got["agents"].as_object().expect("agents"),
        want["agents"].as_object().expect("agents"),
    );
    assert_eq!(
        ga.keys().collect::<Vec<_>>(),
        wa.keys().collect::<Vec<_>>(),
        "agent order"
    );
    for (id, w) in wa {
        assert_eq!(&ga[id], w, "registry entry {id}");
    }
}
