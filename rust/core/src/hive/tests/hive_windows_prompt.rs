//! Port of `test/hive-windows-prompt.test.cjs`.
//!
//! Not ported: "the injected prompt survives the Windows ARRAY argv path" checks
//! node-pty's `argsToCommandLine` (gone with node-pty; the pty layer is another
//! perimeter). The multi-line / paren / quote shape of the prompt is still asserted.

use super::*;

fn floor(provider: &str) -> (Floor, SpawnInjection) {
    let f = Floor::new("md-winprompt-");
    let mut m = meta("god-1", "Durin", provider, &f.home);
    m.is_god = Some(true);
    let inj = f.spawn(m, EnsureAgentOpts::default());
    (f, inj)
}

fn prompt_of(inj: &SpawnInjection) -> String {
    let i = inj
        .args
        .iter()
        .position(|a| a == "--append-system-prompt" || a == "--prompt")
        .expect("protocol on argv");
    inj.args[i + 1].clone()
}

#[test]
fn no_posix_shell_variables_survive_into_agent_facing_text() {
    let (_, inj) = floor("claude");
    assert!(!prompt_of(&inj).contains("$HIVE_NODE"));
}

#[test]
fn protocol_paths_use_native_separators() {
    let (f, inj) = floor("claude");
    let prompt = prompt_of(&inj);
    let (dir, root) = (f.agent_dir("god-1"), f.root());
    for p in [
        join(&[dir.as_str(), "memory.md"]),
        join(&[dir.as_str(), "inbox"]),
        join(&[dir.as_str(), "inbox", ".done"]),
        join(&[dir.as_str(), "outbox"]),
        join(&[root.as_str(), "PROTOCOL.md"]),
        join(&[root.as_str(), "fleet.json"]),
        join(&[root.as_str(), "registry.json"]),
    ] {
        assert!(prompt.contains(&p), "missing native-separator path: {p}");
    }
    for old in ["/inbox/ (messages", "/inbox/.done/.", "/outbox/ (schema"] {
        assert!(
            !prompt.contains(old),
            "old mixed-separator form leaked back in: {old}"
        );
    }
    assert!(prompt.split('\n').count() > 5);
    assert!(prompt.contains('(') && prompt.contains('"'));
}

#[test]
fn the_stop_hook_drain_text_uses_native_separators_too() {
    let (f, _) = floor("claude");
    f.send(
        json!({"to": "god-1", "act": "request", "subject": "ping", "body": "hello"}),
        "tester",
    );
    let d = f.hive.drain_for_stop("god-1").expect("drain");
    assert!(d.block);
    let reason = d.reason.expect("reason");
    let dir = f.agent_dir("god-1");
    assert!(reason.contains(&join(&[dir.as_str(), "inbox"])));
    assert!(reason.contains(&join(&[dir.as_str(), "inbox", ".done"])));
    assert!(!reason.contains("/inbox/ for full detail"));
    assert!(!reason.contains("inbox/.done/"));
}

#[test]
fn the_opencode_plugin_lands_in_both_plugin_and_plugins() {
    let (f, _) = floor("opencode");
    for name in ["plugin", "plugins"] {
        let p = join(&[
            f.agent_dir("god-1").as_str(),
            ".opencode",
            name,
            "hive-bridge.js",
        ]);
        assert!(exists(&p), "missing {p}");
        assert!(read(&p).contains("HIVE_SOCK"));
    }
}

#[test]
fn opencode_carries_the_protocol_on_prompt() {
    let (_, inj) = floor("opencode");
    assert!(inj.args.iter().any(|a| a == "--prompt"));
    assert!(prompt_of(&inj).contains("HIVE PROTOCOL"));
}
