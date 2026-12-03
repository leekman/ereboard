//! Port of `test/task-ledger.test.cjs`, the `hive.writeTasks` part.
//!
//! Not ported here: the seven `mergeTaskLedger` / `patchTaskInLedger` tests exercise
//! `src/shared/taskLedger.ts`, ported by shared-core (another perimeter).

use super::*;

fn rich_card() -> Value {
    json!({
        "id": "vxr-onboarding-review", "title": "Review the onboarding doc", "status": "blocked",
        "deps": ["vxr-intake"], "priority": "high", "createdAt": "2026-08-14T09:00:00.000Z",
        "repo": "vxretail-migration", "origin": "slack", "scope": "docs/onboarding/**",
        "deliverable": "a reviewed doc + summary", "commit": "a1b2c3d",
        "result": "Reviewed. Three gaps found — posted verbatim to the Slack thread.",
        "humanQA": [{"q": "Which branch should I read?", "askedAt": "2026-08-14T09:05:00.000Z"}]
    })
}

fn ledger(f: &Floor) -> Vec<Value> {
    let v: Value =
        serde_json::from_str(&read(&join(&[f.home.as_str(), "hive", "tasks.json"]))).expect("json");
    v["tasks"].as_array().cloned().unwrap_or_default()
}

#[test]
fn answering_a_question_through_write_tasks_preserves_the_whole_board() {
    let f = Floor::new("md-task-ledger-");
    let mut second = rich_card();
    second["id"] = json!("hive-delivery-pump-down");
    second["result"] = json!("Root-caused and fixed; replied in thread.");
    f.hive
        .write_tasks(&[rich_card(), second.clone()])
        .expect("write");
    f.hive
        .write_tasks(&[
            json!({"id": "vxr-onboarding-review", "title": "Review the onboarding doc", "status": "blocked",
                   "humanQA": [{"q": "Which branch should I read?", "a": "main", "answeredAt": "2026-08-16T10:00:00.000Z"}]}),
            json!({"id": "hive-delivery-pump-down", "title": second["title"], "status": "blocked"}),
        ])
        .expect("write");
    let l = ledger(&f);
    let (answered, untouched) = (&l[0], &l[1]);
    assert_eq!(answered["humanQA"][0]["a"], "main");
    assert_eq!(
        answered["result"],
        "Reviewed. Three gaps found — posted verbatim to the Slack thread."
    );
    assert_eq!(answered["commit"], "a1b2c3d");
    assert_eq!(answered["priority"], "high");
    assert_eq!(
        untouched["result"],
        "Root-caused and fixed; replied in thread."
    );
    assert_eq!(untouched["deps"], json!(["vxr-intake"]));
}

#[test]
fn write_tasks_can_still_empty_the_ledger() {
    let f = Floor::new("md-task-ledger-del-");
    let other = json!({"id": "other", "title": "Other", "status": "todo"});
    f.hive
        .write_tasks(&[rich_card(), other.clone()])
        .expect("write");
    f.hive
        .write_tasks(std::slice::from_ref(&other))
        .expect("write");
    let ids: Vec<Value> = ledger(&f).iter().map(|t| t["id"].clone()).collect();
    assert_eq!(ids, vec![json!("other")]);
    f.hive.write_tasks(&[]).expect("write");
    assert!(ledger(&f).is_empty());
}

#[test]
fn a_ledger_merge_never_writes_the_undefined_marker_to_disk() {
    let f = Floor::new("md-task-ledger-undef-");
    f.hive
        .write_tasks(&[json!({"id": "a", "title": "A", "status": "todo"})])
        .expect("write");
    f.hive
        .write_tasks(&[
            json!({"id": "a", "status": "doing"}),
            json!({"title": "no id"}),
        ])
        .expect("write");
    let raw = read(&join(&[f.home.as_str(), "hive", "tasks.json"]));
    assert!(!raw.contains("$undefined"), "{raw}");
    assert_eq!(ledger(&f)[0]["title"], "A");
}
