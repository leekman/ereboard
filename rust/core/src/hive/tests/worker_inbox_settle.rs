//! Port of `test/worker-inbox-settle.test.cjs`.
//!
//! Not ported: "the ephemeral-worker tick settles the inbox on the done path" reads
//! `src/main/index.ts` as text (the release path, another perimeter).

use super::*;

fn floor() -> Floor {
    let f = Floor::with_emit("md-inbox-settle-", Some(Arc::new(|_: &str, _: Value| true)));
    f.god("god-1", "Durin");
    f.agent("worker-nori", "Nori", "claude");
    f
}

fn inbox_dir(f: &Floor) -> String {
    join(&[f.agent_dir("worker-nori").as_str(), "inbox"])
}

fn empty() -> SettledInbox {
    SettledInbox {
        moved: 0,
        kept: 0,
        unanswered: vec![],
    }
}

#[test]
fn settling_files_every_unread_message_and_names_the_unanswered_requests() {
    let f = floor();
    f.send(json!({"to": "worker-nori", "act": "request", "subject": "Nori", "body": "yesterday's work order"}), "god-1");
    f.send(json!({"to": "worker-nori", "act": "inform", "subject": "IOCs", "body": "anchors from Bombur"}), "god-1");
    let before = json_files(&inbox_dir(&f));
    assert_eq!(before.len(), 2);

    let settled = f.hive.settle_inbox("worker-nori", None);
    assert_eq!(settled.moved, 2);
    assert_eq!(settled.kept, 0);
    let got: Vec<(String, String, String)> = settled
        .unanswered
        .iter()
        .map(|m| (m.act.to_string(), m.from.clone(), m.subject.clone()))
        .collect();
    assert_eq!(got, vec![("request".into(), "god-1".into(), "Nori".into())]);
    assert!(!settled.unanswered[0].id.is_empty());

    assert!(f.hive.inbox("worker-nori").is_empty());
    assert_eq!(
        json_files(&join(&[inbox_dir(&f).as_str(), ".done"])),
        before
    );
    let logged = &f.entries("inbox-settled")[0];
    assert_eq!(logged["agentId"], "worker-nori");
    assert_eq!(logged["count"], 2);
}

#[test]
fn mail_that_arrived_after_the_done_signal_stays_pending() {
    let f = floor();
    f.send(json!({"to": "worker-nori", "act": "request", "subject": "Nori", "body": "the order she completed"}), "god-1");
    let done_at = later();
    later();
    f.send(
        json!({"to": "worker-nori", "act": "query", "subject": "One more thing", "body": "did you also check the DNS logs?"}),
        "god-1",
    );
    let settled = f.hive.settle_inbox("worker-nori", Some(done_at));
    assert_eq!((settled.moved, settled.kept), (1, 1));
    let subjects: Vec<String> = settled
        .unanswered
        .iter()
        .map(|m| m.subject.clone())
        .collect();
    assert_eq!(subjects, vec!["Nori"]);
    let pending: Vec<String> = f
        .hive
        .inbox("worker-nori")
        .into_iter()
        .map(|m| m.subject)
        .collect();
    assert_eq!(pending, vec!["One more thing"]);
    assert_eq!(f.hive.settle_inbox("worker-nori", None).moved, 1);
}

#[test]
fn a_message_whose_created_at_is_unreadable_is_dated_by_its_file_mtime() {
    let f = floor();
    std::fs::write(
        join(&[inbox_dir(&f).as_str(), "half-written.json"]),
        "{\"act\":\"request\",\"subject\":\"cut off",
    )
    .expect("write");
    assert_eq!(
        f.hive.settle_inbox("worker-nori", Some(0.0)),
        SettledInbox {
            moved: 0,
            kept: 1,
            unanswered: vec![]
        }
    );
    let settled = f.hive.settle_inbox("worker-nori", Some(later() + 1000.0));
    assert_eq!(
        settled,
        SettledInbox {
            moved: 1,
            kept: 0,
            unanswered: vec![]
        }
    );
}

#[test]
fn a_clean_inbox_settles_to_zero_and_an_unknown_agent_is_a_no_op() {
    let f = floor();
    assert_eq!(f.hive.settle_inbox("worker-nori", None), empty());
    assert_eq!(f.hive.settle_inbox("worker-nobody", None), empty());
    assert_eq!(f.entries("inbox-settled").len(), 0);
    f.send(
        json!({"to": "worker-nori", "act": "request", "subject": "Nori", "body": "order"}),
        "god-1",
    );
    assert_eq!(f.hive.settle_inbox("worker-nori", None).moved, 1);
    assert_eq!(f.hive.settle_inbox("worker-nori", None).moved, 0);
}

#[test]
fn a_message_already_filed_under_done_is_left_alone() {
    let f = floor();
    f.send(
        json!({"to": "worker-nori", "act": "request", "subject": "Nori", "body": "order"}),
        "god-1",
    );
    let dir = inbox_dir(&f);
    let file = json_files(&dir).remove(0);
    std::fs::rename(
        join(&[dir.as_str(), file.as_str()]),
        join(&[dir.as_str(), ".done", file.as_str()]),
    )
    .expect("mv");
    assert_eq!(f.hive.settle_inbox("worker-nori", None).moved, 0);
    assert_eq!(json_files(&join(&[dir.as_str(), ".done"])), vec![file]);
}
