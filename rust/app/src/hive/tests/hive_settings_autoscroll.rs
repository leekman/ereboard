//! Port of `test/hive-settings-autoscroll.test.cjs`.

use super::*;

fn settings_for(id: &str, name: &str, god: bool) -> Value {
    let f = Floor::new("md-autoscroll-");
    let mut m = meta(id, name, "claude", &f.home);
    if god {
        m.is_god = Some(true);
    }
    let inj = f.spawn(m, EnsureAgentOpts::default());
    let i = inj
        .args
        .iter()
        .position(|a| a == "--settings")
        .expect("--settings");
    read_json(&inj.args[i + 1]).expect("settings")
}

#[test]
fn god_settings_turn_the_tui_auto_scroll_off() {
    assert_eq!(
        settings_for("god-1", "Durin", true)["autoScrollEnabled"],
        false
    );
}

#[test]
fn worker_settings_turn_the_tui_auto_scroll_off() {
    assert_eq!(
        settings_for("balin-1", "Balin", false)["autoScrollEnabled"],
        false
    );
}

#[test]
fn the_renderer_mode_is_left_to_the_user() {
    assert!(settings_for("balin-1", "Balin", false).get("tui").is_none());
}
