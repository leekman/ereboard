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

// The TUI's auto-scroll is left on (Claude Code's default): with it off, neither a new
// message nor the operator's own send brings the view back to the bottom.
#[test]
fn god_settings_leave_the_tui_auto_scroll_on() {
    assert!(settings_for("god-1", "Durin", true).get("autoScrollEnabled").is_none());
}

#[test]
fn worker_settings_leave_the_tui_auto_scroll_on() {
    assert!(settings_for("balin-1", "Balin", false).get("autoScrollEnabled").is_none());
}

#[test]
fn the_renderer_mode_is_left_to_the_user() {
    assert!(settings_for("balin-1", "Balin", false).get("tui").is_none());
}
