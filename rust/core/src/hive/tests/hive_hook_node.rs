//! Port of `test/hive-hook-node.test.cjs`.
//!
//! The original's launcher bakes `process.execPath` (node, under the test runner); the
//! port bakes whatever `set_node_exec_path` names, so these tests hand it the real
//! `node` found on PATH (and skip the end-to-end runs when there is none). `os.homedir()`
//! redirection becomes `set_user_home`. The hook shims are the original `.cjs` files,
//! run for real against a Unix socket served by the test.

use super::*;
use regex::Regex;
use std::io::{Read, Write};
use std::path::Path;

const STRIPPED_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

fn node() -> Option<String> {
    which::which("node")
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

fn hive_at(harness: &str, user_home: &str) -> Arc<HiveManager> {
    let h = harness.to_string();
    let hive = Arc::new(HiveManager::new(Box::new(move || Some(h.clone())), None));
    hive.set_user_home(Some(user_home.to_string()));
    hive.set_node_exec_path(node().or_else(|| Some("/usr/local/bin/node".into())));
    hive
}

/// `{ base, home: base/user, harness: base/harness }`, `base` under `root` (default tmp).
fn isolated_homes(root: Option<&str>) -> (TempDir, String, String) {
    let mut b = tempfile::Builder::new();
    b.prefix("md-hive-node-");
    let base = match root {
        Some(r) => b.tempdir_in(r),
        None => b.tempdir(),
    }
    .expect("tempdir");
    let p = base.path().to_string_lossy().into_owned();
    let home = join(&[p.as_str(), "user"]);
    let harness = join(&[p.as_str(), "harness"]);
    (base, home, harness)
}

fn plain_floor() -> Floor {
    let f = Floor::new("md-hive-node-");
    f.hive
        .set_node_exec_path(node().or_else(|| Some("/usr/local/bin/node".into())));
    f.agent("a1", "A", "claude");
    f
}

fn launcher_in(home: &str) -> String {
    join(&[
        home,
        "hive",
        "bin",
        if cfg!(windows) {
            "hive-node.cmd"
        } else {
            "hive-node"
        },
    ])
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn hook_commands_under(home: &str) -> Vec<String> {
    let shim = Regex::new(r"(cth-hook\.cjs|gemini-hook\.cjs)").expect("re");
    let json_cmd = Regex::new(r#""command"\s*:\s*"((?:[^"\\]|\\.)*)""#).expect("re");
    let toml_cmd = Regex::new(r#"(?m)^command\s*=\s*("(?:[^"\\]|\\.)*"|'[^']*')\s*$"#).expect("re");
    let mut files = Vec::new();
    walk(Path::new(home), &mut files);
    let mut found = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if !shim.is_match(&text) {
            continue;
        }
        for c in json_cmd.captures_iter(&text) {
            found.push(
                serde_json::from_str::<String>(&format!("\"{}\"", &c[1])).expect("json literal"),
            );
        }
        for c in toml_cmd.captures_iter(&text) {
            let lit = &c[1];
            found.push(if lit.starts_with('"') {
                serde_json::from_str::<String>(lit).expect("toml literal")
            } else {
                lit[1..lit.len() - 1].to_string()
            });
        }
    }
    found.into_iter().filter(|c| shim.is_match(c)).collect()
}

fn uses_launcher(cmd: &str, launcher: &str) -> bool {
    cmd.starts_with(launcher) || cmd.starts_with(&format!("\"{launcher}\""))
}

/// Run `cmd` under `/bin/sh -c` with exactly `env`, a Stop payload on stdin.
fn run(cmd: &str, env: &[(&str, &str)]) -> (i32, String) {
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", cmd])
        .env_clear()
        .envs(env.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(
            json!({"hook_event_name": "Stop", "session_id": "s1"})
                .to_string()
                .as_bytes(),
        );
    }
    let out = child.wait_with_output().expect("wait");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A hook-socket stand-in: answers `{"ok":true}` and ends, records what each peer wrote.
#[cfg(unix)]
fn serve(sock: &str) -> Arc<parking_lot::Mutex<Vec<String>>> {
    let _ = std::fs::remove_file(sock);
    let listener = std::os::unix::net::UnixListener::bind(sock).expect("bind");
    let received = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let r = received.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let r = r.clone();
            std::thread::spawn(move || {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = conn.write_all(b"{\"ok\":true}\n");
                let _ = conn.shutdown(std::net::Shutdown::Write);
                let mut buf = String::new();
                let _ = conn.read_to_string(&mut buf);
                if !buf.is_empty() {
                    r.lock().push(buf);
                }
            });
        }
    });
    received
}

#[cfg(unix)]
fn wait_for(received: &Arc<parking_lot::Mutex<Vec<String>>>, n: usize) -> Vec<String> {
    for _ in 0..30 {
        if received.lock().len() >= n {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    received.lock().clone()
}

#[test]
fn ensure_hive_writes_an_executable_bundled_node_launcher() {
    let f = plain_floor();
    let launcher = launcher_in(&f.home);
    assert!(exists(&launcher));
    let body = read(&launcher);
    assert!(body.contains("ELECTRON_RUN_AS_NODE=1"));
    let exec = node().unwrap_or_else(|| "/usr/local/bin/node".into());
    assert!(body.contains(&exec));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(
            std::fs::metadata(&launcher)
                .expect("stat")
                .permissions()
                .mode()
                & 0o111
                != 0
        );
    }
}

#[test]
fn without_a_node_runtime_no_launcher_is_written_and_commands_fall_back_to_bare_node() {
    // Port-specific: the original always had process.execPath. Its documented fallback
    // (bare `node`) is what an unset runtime gives.
    let f = Floor::new("md-hive-node-");
    f.agent("a1", "A", "claude");
    assert!(!exists(&launcher_in(&f.home)));
    assert_eq!(f.hive.node_command(), "node");
    let settings =
        read_json(&join(&[f.agent_dir("a1").as_str(), "settings.json"])).expect("settings");
    assert!(
        settings["statusLine"]["command"]
            .as_str()
            .unwrap_or("")
            .starts_with("node \"")
    );
}

#[test]
fn the_claude_hook_and_status_line_commands_run_through_the_launcher() {
    let f = plain_floor();
    let launcher = launcher_in(&f.home);
    let settings =
        read_json(&join(&[f.agent_dir("a1").as_str(), "settings.json"])).expect("settings");
    let mut commands: Vec<String> = Vec::new();
    for matchers in settings["hooks"].as_object().expect("hooks").values() {
        for m in matchers.as_array().expect("matchers") {
            for h in m["hooks"].as_array().expect("hooks") {
                commands.push(h["command"].as_str().expect("command").to_string());
            }
        }
    }
    commands.push(
        settings["statusLine"]["command"]
            .as_str()
            .expect("statusLine")
            .to_string(),
    );
    assert!(!commands.is_empty());
    for c in &commands {
        assert!(uses_launcher(c, &launcher), "{c}");
    }
}

#[test]
fn every_hook_installer_routes_through_the_launcher() {
    let f = plain_floor();
    f.hive.set_user_home(Some(f.home.clone()));
    let dir = f.agent_dir("a1");
    f.hive.install_gemini_hooks(&dir);
    f.hive.install_codex_hooks(&dir, "a1");
    let launcher = launcher_in(&f.home);
    let commands = hook_commands_under(&f.home);
    assert!(commands.len() >= 3, "got {}", commands.len());
    let bare: Vec<&String> = commands
        .iter()
        .filter(|c| !uses_launcher(c, &launcher))
        .collect();
    assert!(bare.is_empty(), "{bare:?}");
    assert!(commands.iter().any(|c| c.contains("gemini-hook.cjs")));
}

#[cfg(unix)]
#[test]
fn codex_hook_commands_survive_a_hive_path_containing_spaces() {
    if node().is_none() {
        return eprintln!("no node on PATH: skipped");
    }
    let (_base, home, harness) = isolated_homes(Some("/tmp"));
    let harness = format!("{harness} space");
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    let agent_dir = join(&[harness.as_str(), "hive", "agents", "a1"]);
    let codex_home = hive.install_codex_hooks(&agent_dir, "a1");
    let config = read(&join(&[codex_home.as_str(), "config.toml"]));
    let re = Regex::new(r"(?m)^command\s*=\s*(.+)$").expect("re");
    let commands: Vec<String> = re
        .captures_iter(&config)
        .map(|c| {
            let lit = c[1].trim();
            if lit.starts_with('"') {
                serde_json::from_str(lit).expect("lit")
            } else {
                lit[1..lit.len() - 1].to_string()
            }
        })
        .collect();
    assert_eq!(commands.len(), 8);
    let launcher = launcher_in(&harness);
    let shim = join(&[harness.as_str(), "hive", "bin", "cth-hook.cjs"]);
    let sock = join(&[harness.as_str(), "hive", "hooks.sock"]);
    let env = [
        ("PATH", STRIPPED_PATH),
        ("HIVE_SOCK", sock.as_str()),
        ("AGENT_ID", "a1"),
        ("HOME", home.as_str()),
    ];
    assert_eq!(
        run(&format!("{launcher} {shim}"), &env).0,
        127,
        "negative control"
    );
    let received = serve(&sock);
    let (code, stderr) = run(&commands[0], &env);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        !wait_for(&received, 1).is_empty(),
        "the quoted hook command never reached HIVE_SOCK"
    );
}

#[cfg(unix)]
#[test]
fn posix_gemini_hooks_survive_a_hive_path_containing_spaces() {
    if node().is_none() {
        return eprintln!("no node on PATH: skipped");
    }
    let (_base, home, harness) = isolated_homes(Some("/tmp"));
    let harness = format!("{harness} space");
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    hive.install_gemini_hooks(&join(&[harness.as_str(), "hive", "agents", "a1"]));
    let command = hook_commands_under(&harness)
        .into_iter()
        .find(|c| c.contains("gemini-hook.cjs"))
        .expect("gemini installer produced no command");
    let sock = join(&[harness.as_str(), "hive", "hooks.sock"]);
    let received = serve(&sock);
    let (code, stderr) = run(
        &command,
        &[
            ("PATH", STRIPPED_PATH),
            ("HOME", home.as_str()),
            ("AGENT_ID", "a1"),
            ("HIVE_SOCK", sock.as_str()),
        ],
    );
    assert_eq!(code, 0, "{command}\n{stderr}");
    assert_eq!(wait_for(&received, 1).len(), 1);
}

fn realpath(p: &str) -> String {
    std::fs::canonicalize(p)
        .expect("realpath")
        .to_string_lossy()
        .into_owned()
}

fn is_symlink(p: &str) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

#[test]
fn codex_rollouts_remain_isolated_and_visible_under_the_standard_scan_roots() {
    let (_base, home, harness) = isolated_homes(None);
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    let agent_dir = join(&[harness.as_str(), "hive", "agents", "a1"]);
    let codex_home = join(&[agent_dir.as_str(), ".codex"]);
    let files = [
        (
            "sessions",
            join(&["2026", "08", "21", "rollout-live.jsonl"]),
        ),
        ("archived_sessions", "rollout-archived.jsonl".to_string()),
    ];
    for (kind, rel) in &files {
        let file = join(&[codex_home.as_str(), kind, rel.as_str()]);
        std::fs::create_dir_all(dirname(&file)).expect("mkdir");
        std::fs::write(&file, format!("{kind}\n")).expect("w");
    }
    hive.install_codex_hooks(&agent_dir, "a1");
    std::fs::create_dir_all(&home).expect("mkdir home");
    let mut targets = Vec::new();
    for (kind, rel) in &files {
        let isolated = join(&[codex_home.as_str(), kind]);
        assert!(
            is_symlink(&isolated),
            "{kind} must stay reachable from the isolated CODEX_HOME"
        );
        let target = realpath(&isolated);
        let scan = format!(
            "{}{}",
            join(&[realpath(&home).as_str(), ".codex", kind, "ereboard"]),
            std::path::MAIN_SEPARATOR
        );
        assert!(target.starts_with(&scan), "{target} is outside {scan}");
        assert_eq!(
            read(&join(&[isolated.as_str(), rel.as_str()])),
            format!("{kind}\n")
        );
        targets.push(target);
    }
    hive.install_codex_hooks(&agent_dir, "a1");
    for ((kind, _), target) in files.iter().zip(&targets) {
        assert_eq!(
            &realpath(&join(&[codex_home.as_str(), kind])),
            target,
            "reinstalling moved {kind} again"
        );
    }
}

#[test]
fn bootstrap_exposes_archived_codex_agents_without_respawning_them() {
    let (_base, home, harness) = isolated_homes(None);
    let root = join(&[harness.as_str(), "hive"]);
    let sessions = join(&[root.as_str(), "agents", "a1", ".codex", "sessions"]);
    std::fs::create_dir_all(&sessions).expect("mkdir");
    std::fs::write(join(&[sessions.as_str(), "rollout-old.jsonl"]), "old\n").expect("w");
    std::fs::write(
        join(&[root.as_str(), "registry.json"]),
        json!({"godId": null, "agents": {"a1": {"id": "a1", "name": "A", "provider": "codex", "cwd": harness, "archived": true}}})
            .to_string(),
    )
    .expect("w");
    hive_at(&harness, &home).ensure_hive().expect("ensure_hive");
    assert!(is_symlink(&sessions));
    let scan = format!(
        "{}{}",
        join(&[realpath(&home).as_str(), ".codex", "sessions", "ereboard"]),
        std::path::MAIN_SEPARATOR
    );
    assert!(realpath(&sessions).starts_with(&scan));
    assert_eq!(
        read(&join(&[sessions.as_str(), "rollout-old.jsonl"])),
        "old\n"
    );
}

#[cfg(unix)]
#[test]
fn a_missing_exposed_directory_is_repaired_on_the_next_spawn() {
    let (_base, home, harness) = isolated_homes(None);
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    let agent_dir = join(&[harness.as_str(), "hive", "agents", "a1"]);
    let sessions = join(&[agent_dir.as_str(), ".codex", "sessions"]);
    let stale = join(&[
        home.as_str(),
        ".codex",
        "sessions",
        "ereboard",
        "stale",
        "a1",
    ]);
    std::fs::create_dir_all(&stale).expect("mkdir");
    std::fs::create_dir_all(dirname(&sessions)).expect("mkdir");
    std::os::unix::fs::symlink(&stale, &sessions).expect("symlink");
    std::fs::remove_dir_all(&stale).expect("rm");
    hive.install_codex_hooks(&agent_dir, "a1");
    assert!(is_symlink(&sessions));
    assert!(std::fs::metadata(&sessions).is_ok_and(|m| m.is_dir()));
}

#[test]
fn an_unsafe_agent_id_cannot_escape_the_ereboard_scan_namespace() {
    let (_base, home, harness) = isolated_homes(None);
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    let codex_home = join(&[harness.as_str(), "hive", "agents", "safe", ".codex"]);
    let sessions = join(&[codex_home.as_str(), "sessions"]);
    std::fs::create_dir_all(&sessions).expect("mkdir");
    std::fs::write(join(&[sessions.as_str(), "rollout.jsonl"]), "safe\n").expect("w");
    let err = hive
        .expose_codex_data_dir(
            &codex_home,
            &join(&[home.as_str(), ".codex"]),
            "../outside",
            "sessions",
        )
        .expect_err("must refuse");
    assert!(err.contains("invalid agent id"), "{err}");
    assert_eq!(read(&join(&[sessions.as_str(), "rollout.jsonl"])), "safe\n");
    assert!(!exists(&join(&[
        home.as_str(),
        ".codex",
        "sessions",
        "ereboard",
        "outside"
    ])));
}

#[test]
fn reset_cleanup_removes_only_exposed_ereboard_rollouts() {
    let (_base, home, harness) = isolated_homes(None);
    let hive = hive_at(&harness, &home);
    hive.ensure_hive().expect("ensure_hive");
    let agent_dir = join(&[harness.as_str(), "hive", "agents", "a1"]);
    let isolated = join(&[agent_dir.as_str(), ".codex", "sessions"]);
    std::fs::create_dir_all(&isolated).expect("mkdir");
    std::fs::write(
        join(&[isolated.as_str(), "rollout-ereboard.jsonl"]),
        "ereboard\n",
    )
    .expect("w");
    let personal = join(&[
        home.as_str(),
        ".codex",
        "sessions",
        "2026",
        "08",
        "21",
        "rollout-personal.jsonl",
    ]);
    std::fs::create_dir_all(dirname(&personal)).expect("mkdir");
    std::fs::write(&personal, "personal\n").expect("w");
    hive.install_codex_hooks(&agent_dir, "a1");
    let exposed = realpath(&isolated);
    hive.remove_exposed_codex_data();
    assert!(!exists(&exposed), "reset left Ereboard rollout data behind");
    assert_eq!(read(&personal), "personal\n");
}

#[test]
fn gemini_gets_isolated_lifecycle_settings_and_an_interactive_protocol_seed() {
    let f = Floor::new("md-hive-node-");
    let inj = f.agent("gemini-1", "Gemini", "gemini");
    let settings_path = inj
        .env
        .get("GEMINI_CLI_SYSTEM_SETTINGS_PATH")
        .expect("settings path")
        .clone();
    assert!(settings_path.starts_with(&join(&[f.home.as_str(), "hive", "agents", "gemini-1"])));
    let settings = read_json(&settings_path).expect("settings");
    let keys: Vec<&String> = settings["hooks"]
        .as_object()
        .expect("hooks")
        .keys()
        .collect();
    assert_eq!(
        keys,
        [
            "SessionStart",
            "BeforeAgent",
            "BeforeTool",
            "AfterTool",
            "AfterAgent"
        ]
    );
    assert_eq!(settings["hooksConfig"]["enabled"], true);
    assert_eq!(settings["hooks"]["BeforeTool"][0]["matcher"], ".*");
    assert!(
        settings["hooks"]["AfterAgent"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap_or("")
            .contains("gemini-hook.cjs")
    );
    assert_eq!(inj.args[0], "-i");
    assert!(inj.args[1].contains("HIVE PROTOCOL"));
}

#[cfg(unix)]
#[test]
fn a_hook_fires_with_no_node_on_path_and_its_payload_reaches_hive_sock() {
    if node().is_none() {
        return eprintln!("no node on PATH: skipped");
    }
    let f = plain_floor();
    let sock = join(&[f.root().as_str(), "hooks.sock"]);
    let received = serve(&sock);
    let env = [
        ("PATH", STRIPPED_PATH),
        ("HIVE_SOCK", sock.as_str()),
        ("AGENT_ID", "a1"),
        ("HOME", f.home.as_str()),
    ];
    let shim = join(&[f.root().as_str(), "bin", "cth-hook.cjs"]);
    if run("command -v node", &env).0 != 0 {
        assert_eq!(run(&format!("node \"{shim}\""), &env).0, 127);
    }
    let settings =
        read_json(&join(&[f.agent_dir("a1").as_str(), "settings.json"])).expect("settings");
    let cmd = settings["hooks"]["Stop"][0]["hooks"][0]["command"]
        .as_str()
        .expect("cmd")
        .to_string();
    let (code, stderr) = run(&cmd, &env);
    assert_eq!(code, 0, "{stderr}");
    let got = wait_for(&received, 1);
    assert!(!got.is_empty(), "nothing arrived at HIVE_SOCK");
    assert!(
        Regex::new(r#""hook_event_name"\s*:\s*"Stop""#)
            .expect("re")
            .is_match(&got[0])
    );
}
