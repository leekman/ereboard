//! Port of `test/hive-malformed-outbox.test.cjs`.

use super::*;

fn floor() -> (Floor, String) {
    let f = Floor::new("md-malformed-outbox-");
    f.god("god-1", "Durin");
    f.agent("worker-1", "Thrain", "claude");
    let outbox = join(&[f.agent_dir("worker-1").as_str(), "outbox"]);
    (f, outbox)
}

fn write_outbox(outbox: &str, filename: &str, raw: &str) -> String {
    let file = join(&[outbox, filename]);
    std::fs::write(&file, raw).expect("write");
    file
}

fn events_for(f: &Floor, filename: &str) -> Vec<Value> {
    f.hive
        .log_tail(500)
        .into_iter()
        .filter(|e| e["file"] == filename)
        .collect()
}

fn sent(outbox: &str, name: &str) -> bool {
    exists(&join(&[outbox, ".sent", name]))
}

#[test]
fn valid_json_with_an_escaped_newline_keeps_the_fast_path() {
    let (f, outbox) = floor();
    let body = "first line\nsecond line";
    write_outbox(
        &outbox,
        "valid.json",
        &json!({"to": "god", "act": "done", "subject": "done", "body": body, "requires_reply": false}).to_string(),
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, body);
    assert!(sent(&outbox, "valid.json"));
    assert!(events_for(&f, "valid.json").is_empty());
}

#[test]
fn literal_lf_inside_a_json_string_is_repaired_and_routed() {
    let (f, outbox) = floor();
    let name = "literal-lf.json";
    let raw = "{\"to\":\"god\",\"act\":\"done\",\"subject\":\"done\",\"body\":\"first line\nsecond line\",\"requires_reply\":false}";
    let file = write_outbox(&outbox, name, raw);
    assert!(std::fs::read(&file).expect("read").contains(&0x0A));
    assert!(serde_json::from_str::<Value>(raw).is_err());
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, "first line\nsecond line");
    assert!(sent(&outbox, name));
    assert!(!sent(&outbox, &format!("bad-{name}")));
    let events = events_for(&f, name);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "outbox-repair");
    assert_eq!(events[0]["from"], "worker-1");
    assert_eq!(events[0]["repair"], "literal-line-break");
}

#[test]
fn literal_crlf_inside_a_json_string_is_repaired_and_preserved() {
    let (f, outbox) = floor();
    let name = "literal-crlf.json";
    let raw = "{\"to\":\"god\",\"act\":\"done\",\"subject\":\"done\",\"body\":\"first line\r\nsecond line\",\"requires_reply\":false}";
    write_outbox(&outbox, name, raw);
    assert!(serde_json::from_str::<Value>(raw).is_err());
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, "first line\r\nsecond line");
    let events = events_for(&f, name);
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "outbox-repair")
            .count(),
        1
    );
    assert!(!events.iter().any(|e| e["kind"] == "drop"));
}

#[test]
fn irreparable_structural_json_is_logged_and_quarantined() {
    let (f, outbox) = floor();
    let name = "structural.json";
    write_outbox(&outbox, name, "{\"to\":\"god\",\"body\":");
    assert_eq!(f.hive.route_once().expect("route"), 0);
    assert_eq!(f.hive.inbox("god-1").len(), 0);
    assert!(!exists(&join(&[outbox.as_str(), name])));
    assert!(sent(&outbox, &format!("bad-{name}")));
    let events = events_for(&f, name);
    assert_eq!(
        events
            .iter()
            .filter(|e| e["kind"] == "outbox-repair")
            .count(),
        0
    );
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "drop");
    assert_eq!(events[0]["reason"], "malformed-json");
    assert_eq!(events[0]["from"], "worker-1");
    assert!(events[0].get("error").is_none());
}

#[test]
fn escaped_quotes_and_backslashes_keep_their_json_semantics() {
    let (f, outbox) = floor();
    let body = "quoted: \"hello\"; path: C:\\tmp; escaped newline: \\n";
    write_outbox(
        &outbox,
        "escaped.json",
        &json!({"to": "god", "body": body}).to_string(),
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, body);
    assert!(events_for(&f, "escaped.json").is_empty());
}

#[test]
fn an_irreparable_poison_file_does_not_block_a_valid_file_in_the_same_pass() {
    let (f, outbox) = floor();
    write_outbox(&outbox, "a-poison.json", "{\"to\":\"god\",\"body\":");
    write_outbox(
        &outbox,
        "b-good.json",
        &json!({"to": "god", "act": "inform", "body": "still routed"}).to_string(),
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    let inbox = f.hive.inbox("god-1");
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].body, "still routed");
    assert!(sent(&outbox, "bad-a-poison.json"));
    assert!(sent(&outbox, "b-good.json"));
    assert_eq!(
        events_for(&f, "a-poison.json")[0]["reason"],
        "malformed-json"
    );
}

#[test]
fn lone_backslashes_in_a_windows_path_are_repaired_and_routed() {
    let (f, outbox) = floor();
    let name = "windows-path.json";
    let raw = "{\n  \"to\": \"god\",\n  \"act\": \"done\",\n  \"subject\": \"A2 \u{2014} termin\u{e9}\",\n  \"body\": \"Rapport : C:\\Users\\damien\\sites\\aa-l1d-wt\\audit.md\\nsuite\",\n  \"in_reply_to\": \"x\"\n}";
    write_outbox(&outbox, name, raw);
    assert!(serde_json::from_str::<Value>(raw).is_err());
    assert_eq!(f.hive.route_once().expect("route"), 1);
    let msg = &f.hive.inbox("god-1")[0];
    assert_eq!(
        msg.body,
        "Rapport : C:\\Users\\damien\\sites\\aa-l1d-wt\\audit.md\nsuite"
    );
    assert_eq!(msg.act, MessageAct::Done);
    assert!(!sent(&outbox, &format!("bad-{name}")));
    let events = events_for(&f, name);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["kind"], "outbox-repair");
    assert_eq!(events[0]["repair"], "invalid-escape");
}

#[test]
fn backslash_u_not_followed_by_four_hex_digits_is_a_literal_backslash() {
    let (f, outbox) = floor();
    write_outbox(
        &outbox,
        "lower-u.json",
        "{\"to\":\"god\",\"body\":\"C:\\users\\caf\\u00e9\"}",
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, "C:\\users\\caf\u{e9}");
}

#[test]
fn both_repairs_together_literal_line_break_and_lone_backslash() {
    let (f, outbox) = floor();
    write_outbox(
        &outbox,
        "both.json",
        "{\"to\":\"god\",\"body\":\"line one\nC:\\Temp\\x\"}",
    );
    assert_eq!(f.hive.route_once().expect("route"), 1);
    assert_eq!(f.hive.inbox("god-1")[0].body, "line one\nC:\\Temp\\x");
    let repair = events_for(&f, "both.json")[0]["repair"]
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(
        repair.contains("literal-line-break") && repair.contains("invalid-escape"),
        "{repair}"
    );
}

#[test]
fn a_quarantined_file_tells_its_sender_it_was_not_delivered() {
    let (f, outbox) = floor();
    write_outbox(&outbox, "broken.json", "{\"to\":\"god\",\"body\":");
    assert_eq!(f.hive.route_once().expect("route"), 0);
    assert_eq!(f.hive.inbox("god-1").len(), 0);
    let notices = f.hive.inbox("worker-1");
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].from, "system");
    assert_eq!(notices[0].act, MessageAct::Inform);
    assert!(notices[0].subject.contains("NOT delivered"));
    assert!(notices[0].body.contains("broken.json"));
}
