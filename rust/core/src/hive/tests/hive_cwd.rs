//! Port of `test/hive-cwd.test.cjs`.

use super::*;

#[test]
fn a_tilde_cwd_is_expanded_before_it_reaches_the_registry() {
    let f = Floor::new("md-hive-cwd-");
    f.spawn(meta("a1", "A", "claude", "~"), EnsureAgentOpts::default());
    let agent = &f.registry_file()["agents"]["a1"];
    let home = crate::platform::home_dir().to_string_lossy().into_owned();
    assert_eq!(agent["cwd"], home.as_str());
    assert!(is_absolute(agent["cwd"].as_str().unwrap_or("")));
    assert_eq!(agent["cwdValid"], true);
}

#[test]
fn an_absolute_cwd_is_unchanged() {
    let f = Floor::new("md-hive-cwd-");
    f.agent("a1", "A", "claude");
    let agent = &f.registry_file()["agents"]["a1"];
    assert_eq!(agent["cwd"], f.home.as_str());
    assert_eq!(agent["cwdValid"], true);
}

#[test]
fn cwd_validity_repairs_a_tilde_left_in_an_older_registry() {
    let f = Floor::new("md-hive-cwd-");
    assert!(f.hive.cwd_validity(Some("~")).valid);
    assert!(
        !f.hive
            .cwd_validity(Some(&join(&["~", "definitely-not-here-xyz"])))
            .valid
    );
    assert!(!f.hive.cwd_validity(Some("relative/path")).valid);
}
