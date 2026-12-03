//! Port of `test/hive-archived-recipient.test.cjs`.

use super::*;

fn floor() -> Floor {
    let f = Floor::new("md-archived-to-");
    f.god("god-1", "Durin");
    f.agent("worker-balin", "Balin", "claude");
    f.agent("dwalin-1", "Dwalin", "claude");
    f.hive.set_archived("worker-balin", true);
    f
}

#[test]
fn a_request_to_an_archived_agent_is_filed_and_the_sender_is_informed_at_once() {
    let f = floor();
    let sent = f.send(
        json!({"to": "worker-balin", "act": "request", "subject": "T15 — start the build", "body": "go"}),
        "god-1",
    );
    let filed = f.hive.inbox("worker-balin");
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].subject, "T15 — start the build");
    let god = f.hive.inbox("god-1");
    let notice = god.first().expect("the sender hears about it");
    assert_eq!(notice.act, MessageAct::Inform);
    assert_eq!(notice.from, "system");
    assert_eq!(notice.in_reply_to.as_deref(), Some(sent.id.as_str()));
    assert!(!notice.requires_reply);
    assert_eq!(
        notice.subject,
        "[no one is there to answer — \"worker-balin\" is archived] T15 — start the build"
    );
    assert!(notice.body.contains("re-hired under the same id"));
    let logged = &f.entries("archived-recipient")[0];
    assert_eq!(
        json!({"from": logged["from"], "to": logged["to"], "id": logged["id"], "act": logged["act"]}),
        json!({"from": "god-1", "to": "worker-balin", "id": sent.id, "act": "request"})
    );
    let routed: Vec<Value> = f
        .entries("message")
        .into_iter()
        .filter(|e| e["id"] == sent.id.as_str())
        .collect();
    assert_eq!(routed[0]["delivered"], json!(["worker-balin"]));
}

#[test]
fn query_and_propose_are_told_too_inform_and_done_are_filed_quietly() {
    let f = floor();
    f.send(
        json!({"to": "worker-balin", "act": "query", "subject": "status?", "body": ""}),
        "god-1",
    );
    f.send(
        json!({"to": "worker-balin", "act": "propose", "subject": "plan B", "body": ""}),
        "god-1",
    );
    assert_eq!(f.hive.inbox("god-1").len(), 2);
    f.send(
        json!({"to": "worker-balin", "act": "inform", "subject": "FYI", "body": "anchors"}),
        "god-1",
    );
    f.send(
        json!({"to": "worker-balin", "act": "done", "subject": "closing", "body": ""}),
        "dwalin-1",
    );
    assert_eq!(f.hive.inbox("god-1").len(), 2);
    assert_eq!(f.hive.inbox("dwalin-1").len(), 0);
    assert_eq!(f.hive.inbox("worker-balin").len(), 4);
    assert_eq!(f.entries("archived-recipient").len(), 4);
}

#[test]
fn a_live_agent_other_than_god_is_informed_a_sender_off_the_roster_is_not() {
    let f = floor();
    f.send(
        json!({"to": "worker-balin", "act": "request", "subject": "from Dwalin", "body": ""}),
        "dwalin-1",
    );
    assert_eq!(f.hive.inbox("dwalin-1").len(), 1);
    assert_eq!(f.hive.inbox("god-1").len(), 0);
    f.send(
        json!({"to": "worker-balin", "act": "request", "subject": "from the UI", "body": ""}),
        "system",
    );
    assert_eq!(f.hive.inbox("god-1").len(), 0);
    assert_eq!(f.hive.inbox("worker-balin").len(), 2);
}

#[test]
fn an_archived_hookless_agent_is_filed_and_a_hookless_sender_is_told_through_routing() {
    let f = floor();
    f.agent("worker-oin", "Oin", "custom");
    f.hive.set_archived("worker-oin", true);
    let sent = f.send(
        json!({"to": "worker-oin", "act": "request", "subject": "HR audit", "body": ""}),
        "god-1",
    );
    let ids: Vec<String> = f
        .hive
        .inbox("worker-oin")
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, vec![sent.id]);
    assert_eq!(f.hive.inbox("god-1").len(), 1);
    assert_eq!(f.entries("archived-recipient").len(), 1);

    f.agent("thrain-1", "Thrain", "custom");
    let from_creed = f.send(
        json!({"to": "worker-balin", "act": "query", "subject": "still there?", "body": ""}),
        "thrain-1",
    );
    let routed = f
        .entries("message")
        .into_iter()
        .filter(|e| e["from"] == "system" && e["to"] == "thrain-1" && e["act"] == "inform")
        .count();
    assert_eq!(routed, 1);
    assert_eq!(f.hive.inbox("thrain-1").len(), 0);
    assert!(!from_creed.id.is_empty());
}

#[test]
fn once_the_agent_is_back_mail_to_it_is_ordinary_again() {
    let f = floor();
    f.hive.set_archived("worker-balin", false);
    f.send(
        json!({"to": "worker-balin", "act": "request", "subject": "welcome back", "body": ""}),
        "god-1",
    );
    assert_eq!(f.hive.inbox("worker-balin").len(), 1);
    assert_eq!(f.hive.inbox("god-1").len(), 0);
    assert_eq!(f.entries("archived-recipient").len(), 0);
}
