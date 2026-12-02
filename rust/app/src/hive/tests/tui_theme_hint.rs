//! Port of `test/tui-theme-hint.test.cjs`.

use super::*;

#[test]
fn opencode_theme_lands_in_the_per_agent_config_dir_as_the_system_theme() {
    let f = Floor::new("md-tui-theme-");
    let inj = f.spawn(
        meta("oc-1", "OpenCode", "opencode", &f.home),
        EnsureAgentOpts {
            theme: Some(Theme::Light),
            ..Default::default()
        },
    );
    let dir = inj
        .env
        .get("OPENCODE_CONFIG_DIR")
        .expect("OPENCODE_CONFIG_DIR is set")
        .clone();
    assert!(dir.starts_with(&join(&[f.home.as_str(), "hive", "agents", "oc-1"])));
    assert_eq!(
        read_json(&join(&[dir.as_str(), "tui.json"])).expect("tui")["theme"],
        "system"
    );
    assert_eq!(
        read_json(&join(&[dir.as_str(), "opencode.json"])).expect("cfg")["theme"],
        "system"
    );
    assert_eq!(inj.env.get("COLORFGBG").map(String::as_str), Some("0;15"));
}

#[test]
fn a_dark_theme_hint_is_the_inverse_colorfgbg() {
    let f = Floor::new("md-tui-theme-");
    let inj = f.spawn(
        meta("a1", "A", "claude", &f.home),
        EnsureAgentOpts {
            theme: Some(Theme::Dark),
            ..Default::default()
        },
    );
    assert_eq!(inj.env.get("COLORFGBG").map(String::as_str), Some("15;0"));
    let none = f.agent("a2", "B", "claude");
    assert!(!none.env.contains_key("COLORFGBG"));
}
