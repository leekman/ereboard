//! Port of `test/project-info.test.cjs`, the `HiveManager` test ("identity.md carries the
//! project block"). The other tests exercise `src/main/projectInfo.ts` (another module).

use super::*;
use crate::project_info::ProjectInfo;

#[test]
fn identity_md_carries_the_project_block() {
    let f = Floor::new("md-proj-home-");
    let mut a1 = meta("a1", "A", "claude", &f.home);
    a1.project = Some(ProjectInfo {
        repo_root: f.home.clone(),
        is_git: false,
        isolated: false,
        ..Default::default()
    });
    f.spawn(a1, EnsureAgentOpts::default());
    f.agent("a2", "A", "claude");
    let identity = |id: &str| read(&join(&[f.agent_dir(id).as_str(), "identity.md"]));
    assert!(identity("a1").contains("Projet :"));
    assert!(!identity("a2").contains("Projet :"));
}

#[test]
fn a_respawn_without_a_project_drops_the_stale_one_from_the_registry() {
    // The spawn path always passes `project` (possibly undefined), which overrides the
    // prior registry entry in the original's `{ ...prev, ...meta }`.
    let f = Floor::new("md-proj-home-");
    let mut a1 = meta("a1", "A", "claude", &f.home);
    a1.project = Some(ProjectInfo {
        repo_root: f.home.clone(),
        is_git: false,
        isolated: false,
        ..Default::default()
    });
    f.spawn(a1, EnsureAgentOpts::default());
    assert!(f.registry_file()["agents"]["a1"].get("project").is_some());
    f.agent("a1", "A", "claude");
    assert!(f.registry_file()["agents"]["a1"].get("project").is_none());
}
