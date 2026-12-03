//! Port of `test/hive-inbox-lookup.test.cjs`.

use super::*;

fn fresh_hive() -> (Floor, String) {
    let f = Floor::new("md-inbox-");
    f.agent("a1", "A", "claude");
    let inbox = join(&[f.agent_dir("a1").as_str(), "inbox"]);
    (f, inbox)
}

fn msg(id: &str, extra: Value) -> String {
    let mut m = json!({
        "id": id, "conversation": id, "in_reply_to": null, "from": "god", "to": "a1", "act": "request",
        "subject": format!("subject {id}"), "body": "body", "hops": 0, "requires_reply": false,
        "needs_human": false, "created_at": "2026-11-10T15:00:00.000Z"
    });
    if let (Some(o), Some(e)) = (m.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            o.insert(k.clone(), v.clone());
        }
    }
    m.to_string()
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn triple(v: &Value) -> (String, String, String) {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    (s("id"), s("from"), s("subject"))
}

#[test]
fn finds_pending_and_filed_mail_in_the_order_asked() {
    let (f, inbox) = fresh_hive();
    std::fs::write(join(&[inbox.as_str(), "m1.json"]), msg("m1", json!({}))).expect("w");
    std::fs::write(
        join(&[inbox.as_str(), ".done", "m2.json"]),
        msg("m2", json!({"from": "b2"})),
    )
    .expect("w");
    let got: Vec<_> = f
        .hive
        .inbox_messages_by_id("a1", &ids(&["m2", "m1", "nope"]))
        .iter()
        .map(triple)
        .collect();
    assert_eq!(
        got,
        vec![
            ("m2".into(), "b2".into(), "subject m2".into()),
            ("m1".into(), "god".into(), "subject m1".into())
        ]
    );
}

#[test]
fn finds_a_message_whose_file_was_renamed_when_filed() {
    let (f, inbox) = fresh_hive();
    std::fs::write(
        join(&[inbox.as_str(), ".done", "handled-m3.json"]),
        msg("m3", json!({})),
    )
    .expect("w");
    assert_eq!(
        f.hive.inbox_messages_by_id("a1", &ids(&["m3"]))[0]["subject"],
        "subject m3"
    );
}

#[test]
fn ignores_ids_that_are_not_plain_file_names() {
    let (f, _) = fresh_hive();
    assert!(
        f.hive
            .inbox_messages_by_id("a1", &ids(&["../../registry", "a/b"]))
            .is_empty()
    );
}

#[test]
fn finds_mail_filed_in_another_sub_folder_of_the_inbox() {
    let (f, inbox) = fresh_hive();
    std::fs::create_dir(join(&[inbox.as_str(), "processed"])).expect("mkdir");
    std::fs::write(
        join(&[inbox.as_str(), "processed", "L3c-fix-head.json"]),
        msg("L3c-fix-head", json!({})),
    )
    .expect("w");
    assert_eq!(
        f.hive.inbox_messages_by_id("a1", &ids(&["L3c-fix-head"]))[0]["subject"],
        "subject L3c-fix-head"
    );
}

#[test]
fn falls_back_to_the_sender_outbox_archive_then_to_the_hive_log() {
    let (f, _) = fresh_hive();
    let root = f.root();
    let sent = join(&[root.as_str(), "agents", "b2", "outbox", ".sent"]);
    std::fs::create_dir_all(&sent).expect("mkdir");
    std::fs::write(
        join(&[sent.as_str(), "whatever.json"]),
        msg("s1", json!({"from": "b2", "body": "full body"})),
    )
    .expect("w");
    use std::io::Write;
    let mut log = std::fs::OpenOptions::new()
        .append(true)
        .open(join(&[root.as_str(), "log.jsonl"]))
        .expect("log");
    writeln!(
        log,
        "{}",
        json!({"ts": 1, "kind": "message", "from": "god", "to": "a1", "act": "inform", "subject": "only in log", "id": "gone"})
    )
    .expect("append");
    let got: Vec<(String, String, String, String)> = f
        .hive
        .inbox_messages_by_id("a1", &ids(&["s1", "gone"]))
        .iter()
        .map(|m| {
            let (a, b, c) = triple(m);
            (a, b, c, m["body"].as_str().unwrap_or("").to_string())
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "s1".into(),
                "b2".into(),
                "subject s1".into(),
                "full body".into()
            ),
            (
                "gone".into(),
                "god".into(),
                "only in log".into(),
                String::new()
            )
        ]
    );
}
