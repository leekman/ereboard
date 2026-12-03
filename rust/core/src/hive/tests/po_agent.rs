//! The PO (product owner) is a design partner, not a worker: the router closes all
//! hive messaging to and from it.

use super::*;

fn po_floor() -> Floor {
    let f = Floor::new("md-po-");
    f.god("god-1", "Durin");
    f.agent("a", "A", "claude");
    let mut po = meta("po-web", "PO", "claude", &f.home);
    po.is_po = Some(true);
    f.spawn(po, EnsureAgentOpts::default());
    f
}

#[test]
fn broadcast_and_direct_mail_never_reach_the_po() {
    let f = po_floor();
    f.send(json!({"to": "broadcast", "subject": "all hands"}), "a");
    assert!(f.hive.inbox("po-web").is_empty());
    assert_eq!(f.hive.inbox("god-1").len(), 1);
    f.send(json!({"to": "po-web", "subject": "brief"}), "a");
    assert!(f.hive.inbox("po-web").is_empty());
    assert!(
        f.hive
            .inbox("god-1")
            .iter()
            .any(|m| m.subject.starts_with("[bounced — \"po-web\" is the PO"))
    );
}

#[test]
fn a_po_outbox_file_is_never_delivered() {
    let f = po_floor();
    let outbox = join(&[f.agent_dir("po-web").as_str(), "outbox"]);
    std::fs::write(
        join(&[outbox.as_str(), "x.json"]),
        r#"{"to":"god-1","subject":"go"}"#,
    )
    .expect("w");
    assert_eq!(f.hive.route_once(), Ok(0));
    assert!(f.hive.inbox("god-1").is_empty());
    assert!(exists(&join(&[outbox.as_str(), ".sent", "refused-x.json"])));
    assert!(!exists(&join(&[outbox.as_str(), "x.json"])));
    assert_eq!(f.entries("po-outbox-refused").len(), 1);
}
