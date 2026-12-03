//! Port of `test/auto-mode-sandbox.test.cjs`.
//!
//! Not ported here: "codex auto mode is workspace-write" tests `autoModeFlagForProvider`
//! (`src/shared/agentProvider.ts`, shared-core's perimeter).

use super::*;

#[test]
fn a_claude_agent_gets_a_native_sandbox_that_allows_its_agent_dir_and_the_hive_root() {
    let f = Floor::new("md-sandbox-");
    let palace = join(&[f.home.as_str(), "palace"]);
    let inj = f.spawn(
        meta("balin-1", "Balin", "claude", &f.home),
        EnsureAgentOpts {
            extra_writable_dirs: Some(vec![palace.clone()]),
            ..Default::default()
        },
    );
    let i = inj
        .args
        .iter()
        .position(|a| a == "--settings")
        .expect("claude spawn carries --settings");
    let settings = read_json(&inj.args[i + 1]).expect("settings");
    let agent_dir = f.agent_dir("balin-1");
    assert_eq!(settings["sandbox"]["enabled"], true);
    assert_ne!(settings["sandbox"]["failIfUnavailable"], true);
    assert_eq!(
        settings["sandbox"]["filesystem"]["allowWrite"],
        json!([agent_dir, f.root(), palace])
    );
    assert_eq!(
        settings["permissions"]["additionalDirectories"],
        settings["sandbox"]["filesystem"]["allowWrite"]
    );
    assert!(!inj.args.iter().any(|a| a.contains("dangerously")));
}

#[test]
fn a_codex_agent_gets_the_same_writable_dirs_as_add_dir_flags() {
    let f = Floor::new("md-sandbox-");
    let palace = join(&[f.home.as_str(), "palace"]);
    let inj = f.spawn(
        meta("codex-1", "Codex", "codex", &f.home),
        EnsureAgentOpts {
            extra_writable_dirs: Some(vec![palace.clone()]),
            ..Default::default()
        },
    );
    let dir = f.agent_dir("codex-1");
    let root = f.root();
    assert_eq!(
        inj.args[..7],
        [
            "--dangerously-bypass-hook-trust",
            "--add-dir",
            dir.as_str(),
            "--add-dir",
            root.as_str(),
            "--add-dir",
            palace.as_str()
        ]
    );
    assert_eq!(inj.args.len(), 8, "then the positional protocol prompt");
    assert!(inj.args[7].contains("HIVE PROTOCOL"));
    assert_eq!(
        inj.env.get("CODEX_HOME"),
        Some(&join(&[dir.as_str(), ".codex"]))
    );
}
