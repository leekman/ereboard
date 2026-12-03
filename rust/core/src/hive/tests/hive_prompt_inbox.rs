//! Port of `test/hive-prompt-inbox.test.cjs`.

use super::*;

fn prompt_for(id: &str, name: &str, god: bool) -> String {
    let f = Floor::new("md-prompt-inbox-");
    let mut m = meta(id, name, "claude", &f.home);
    if god {
        m.is_god = Some(true);
    }
    let inj = f.spawn(m, EnsureAgentOpts::default());
    let i = inj
        .args
        .iter()
        .position(|a| a == "--append-system-prompt" || a == "--prompt")
        .expect("protocol on argv");
    inj.args[i + 1].clone()
}

#[test]
fn god_prompt_carries_the_nudge_protocol_and_the_short_report_rule() {
    let p = prompt_for("god-1", "Durin", true);
    assert!(p.contains(INBOX_NUDGE_PROTOCOL));
    assert!(p.contains(GOD_INBOX_REPORT));
}

#[test]
fn worker_prompt_carries_the_nudge_protocol_but_not_the_god_report_rule() {
    let p = prompt_for("balin-1", "Balin", false);
    assert!(p.contains(INBOX_NUDGE_PROTOCOL));
    assert!(!p.contains(GOD_INBOX_REPORT));
}
