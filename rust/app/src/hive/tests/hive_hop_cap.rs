//! Port of `test/hive-hop-cap.test.cjs`.

use super::*;

const CAP: i64 = 12;
const RELAYS: usize = 30;

fn floor() -> Floor {
    let f = Floor::new("md-hop-cap-");
    f.god("god-1", "Durin");
    f.agent("worker-1", "Fili", "claude");
    f.agent("hopless-1", "Kimi", "custom");
    f
}

fn write_outbox(f: &Floor, id: &str, filename: &str, partial: Value) {
    let p = join(&[f.agent_dir(id).as_str(), "outbox", filename]);
    std::fs::write(p, partial.to_string()).expect("write outbox");
}

fn drops(f: &Floor, reason: &str) -> usize {
    f.entries("drop")
        .iter()
        .filter(|e| e["reason"] == reason)
        .count()
}

#[test]
fn a_god_hookless_worker_relay_loop_is_bounded_and_hops_climbs_to_the_cap() {
    let f = floor();
    write_outbox(
        &f,
        "god-1",
        "m-000.json",
        json!({"to": "hopless-1", "act": "request", "subject": "PING — coordinate with me",
               "body": "worker asks hookless peer to sync", "conversation": "conv-echo"}),
    );
    let mut hops_seen = Vec::new();
    for i in 1..=RELAYS {
        f.hive.route_once().expect("route");
        let bounces: Vec<HiveMessage> = f
            .hive
            .inbox("god-1")
            .into_iter()
            .filter(|m| m.subject.starts_with("[undeliverable"))
            .collect();
        if bounces.len() < i {
            break;
        }
        let bounce = bounces.last().expect("bounce").clone();
        hops_seen.push(bounce.hops);
        write_outbox(
            &f,
            "god-1",
            &format!("relay-{i:03}.json"),
            json!({"to": "hopless-1", "act": "request", "subject": bounce.subject, "body": bounce.body,
                   "conversation": bounce.conversation, "in_reply_to": bounce.id, "hops": bounce.hops}),
        );
    }
    f.hive.route_once().expect("route");
    let bounces = f
        .hive
        .inbox("god-1")
        .into_iter()
        .filter(|m| m.subject.starts_with("[undeliverable — \"hopless-1\""))
        .count();
    assert!(
        !hops_seen.is_empty() && hops_seen[0] == 1,
        "first bounce read: {hops_seen:?}"
    );
    let expected: Vec<i64> = (1..=hops_seen.len() as i64).collect();
    assert_eq!(hops_seen, expected);
    assert!(bounces <= CAP as usize, "{bounces} relay passes delivered");
    assert!(drops(&f, "hop-cap") > 0);
}

#[test]
fn an_agent_authored_hops_value_cannot_trip_the_fuse_on_a_first_delivery() {
    let f = floor();
    write_outbox(
        &f,
        "god-1",
        "capped.json",
        json!({"to": "worker-1", "act": "inform", "subject": "status report", "body": "all green", "hops": CAP + 1}),
    );
    f.hive.route_once().expect("route");
    assert_eq!(drops(&f, "hop-cap"), 0);
    let inbox = f.hive.inbox("worker-1");
    assert!(inbox.iter().any(|m| m.subject == "status report"));
    assert!(inbox[0].hops <= CAP);
}

#[test]
fn honest_mail_with_no_hops_field_still_delivers() {
    let f = floor();
    write_outbox(
        &f,
        "god-1",
        "ok.json",
        json!({"to": "worker-1", "act": "inform", "subject": "plain mail", "body": "no hops field at all"}),
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("worker-1").len(), 1);
    assert_eq!(drops(&f, "hop-cap"), 0);
}
