//! Port of `test/hive-generated-docs.test.cjs`.
//!
//! Not ported: "hive runtime start refreshes generated hive docs" greps
//! `src/main/harnessRuntime.ts` / `index.ts` (the caller, another perimeter).

use super::*;

const NOTICE: &str = "<!-- Generated and managed by Ereboard.";
const DOCS: [(&str, &str, &str); 2] = [
    ("PROTOCOL.md", "PROTOCOL_SENTINEL\n", "# Hive protocol"),
    (
        "COMMANDS.md",
        "COMMANDS_SENTINEL\n",
        "# Claude Code commands",
    ),
];

fn floor() -> (Floor, String) {
    let f = Floor::new("md-generated-docs-");
    f.hive.ensure_hive().expect("ensure_hive");
    let root = f.root();
    (f, root)
}

fn write_sentinels(root: &str) {
    for (file, sentinel, _) in DOCS {
        std::fs::write(join(&[root, file]), sentinel).expect("w");
    }
}

fn assert_sentinels(root: &str) {
    for (file, sentinel, _) in DOCS {
        assert_eq!(read(&join(&[root, file])), sentinel);
    }
}

fn assert_generated(root: &str, docs: &[(&str, &str, &str)]) {
    for (file, _, heading) in docs {
        let c = read(&join(&[root, file]));
        assert!(c.starts_with(NOTICE), "{file}");
        assert!(c.split('\n').any(|l| l == *heading), "{file}");
    }
}

#[test]
fn write_tasks_preserves_existing_generated_hive_docs() {
    let (f, root) = floor();
    write_sentinels(&root);
    f.hive.write_tasks(&[]).expect("write");
    assert_sentinels(&root);
}

#[test]
fn ensure_agent_preserves_existing_generated_hive_docs() {
    let (f, root) = floor();
    write_sentinels(&root);
    f.spawn(
        meta("agent-1", "Agent", "claude", &root),
        EnsureAgentOpts::default(),
    );
    assert_sentinels(&root);
}

#[test]
fn refresh_generated_docs_replaces_stale_generated_hive_docs() {
    let (f, root) = floor();
    write_sentinels(&root);
    f.hive.refresh_generated_docs().expect("refresh");
    for (file, sentinel, _) in DOCS {
        assert!(!read(&join(&[root.as_str(), file])).contains(sentinel));
    }
    assert_generated(&root, &DOCS);
}

#[test]
fn ensure_hive_restores_missing_generated_hive_docs() {
    let (f, root) = floor();
    for (file, _, _) in DOCS {
        std::fs::remove_file(join(&[root.as_str(), file])).expect("rm");
    }
    f.hive.ensure_hive().expect("ensure_hive");
    assert_generated(&root, &DOCS);
}

#[test]
fn ensure_hive_restores_only_the_missing_generated_hive_doc() {
    let (f, root) = floor();
    let (missing, preserved) = (DOCS[0], DOCS[1]);
    std::fs::remove_file(join(&[root.as_str(), missing.0])).expect("rm");
    std::fs::write(join(&[root.as_str(), preserved.0]), preserved.1).expect("w");
    f.hive.ensure_hive().expect("ensure_hive");
    assert_generated(&root, &[missing]);
    assert_eq!(read(&join(&[root.as_str(), preserved.0])), preserved.1);
}
