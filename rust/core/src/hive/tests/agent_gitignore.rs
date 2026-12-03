//! Port of `test/agent-gitignore.test.cjs`. The first original test greps the TS source
//! for the constant; here it reads the constant itself.

use super::*;

#[test]
fn agent_gitignore_lines_keep_codex_homes_out_of_the_hive_repo() {
    assert!(AGENT_GITIGNORE_LINES.contains(&".codex/"));
}

#[test]
fn a_spawned_agent_gets_the_gitignore() {
    let f = Floor::new("md-agent-gitignore-");
    f.agent("w-1", "Worker", "claude");
    let ignore = read(&join(&[f.agent_dir("w-1").as_str(), ".gitignore"]));
    for line in [
        "settings.json",
        "cursor.json",
        "inbox/",
        "outbox/",
        ".codex/",
    ] {
        assert!(ignore.split('\n').any(|l| l == line), "missing {line}");
    }
}
