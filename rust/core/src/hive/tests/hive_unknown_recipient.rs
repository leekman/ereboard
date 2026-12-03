//! Port of `test/hive-unknown-recipient.test.cjs`.

use super::*;

fn floor() -> Floor {
    let f = Floor::new("md-unknown-to-");
    f.god("god-1", "Durin");
    f.agent("balin-1", "Balin", "claude");
    f
}

#[test]
fn mail_to_an_id_with_no_inbox_bounces_to_god_and_is_logged_as_a_drop() {
    let f = floor();
    f.send(
        json!({"to": "balin", "act": "request", "subject": "T15 — start the build", "body": "go"}),
        "god-1",
    );
    assert_eq!(f.hive.inbox("balin-1").len(), 0);
    let dropped: Vec<Value> = f
        .entries("drop")
        .into_iter()
        .filter(|e| e["reason"] == "no-inbox")
        .collect();
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0]["to"], "balin");
    assert_eq!(dropped[0]["from"], "god-1");
    let bounced = f.hive.inbox("god-1");
    assert_eq!(bounced.len(), 1);
    assert!(
        bounced[0]
            .subject
            .starts_with("[undeliverable — no agent \"balin\"")
    );
    assert!(bounced[0].subject.ends_with("T15 — start the build"));
    assert_eq!(bounced[0].body, "go");
}

#[test]
fn the_message_log_records_delivered_targets_not_intent() {
    let f = floor();
    f.send(
        json!({"to": "balin-1", "act": "inform", "subject": "landed"}),
        "god-1",
    );
    f.send(
        json!({"to": "scheduler", "act": "inform", "subject": "standup"}),
        "balin-1",
    );
    let m = f.entries("message");
    assert_eq!(m[0]["delivered"], json!(["balin-1"]));
    assert_eq!(m[1]["delivered"], json!([]));
}

#[test]
fn an_unknown_recipient_does_not_stop_the_rest_of_a_broadcast() {
    let f = floor();
    let mut reg = f.registry_file();
    reg["agents"]["ghost-1"] =
        json!({"id": "ghost-1", "name": "Ghost", "provider": "claude", "cwd": "."});
    f.write_registry(&reg);
    f.send(
        json!({"to": "broadcast", "act": "inform", "subject": "all hands"}),
        "god-1",
    );
    assert_eq!(f.hive.inbox("balin-1").len(), 1);
    assert_eq!(f.entries("message")[0]["delivered"], json!(["balin-1"]));
    assert_eq!(
        f.entries("drop")
            .iter()
            .filter(|e| e["to"] == "ghost-1")
            .count(),
        1
    );
}
