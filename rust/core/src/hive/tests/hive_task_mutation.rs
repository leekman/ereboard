//! Port of `test/hive-task-mutation.test.cjs`.
//!
//! Not ported: "renderer task actions never send a whole stale ledger back to main" greps
//! renderer/preload/index.ts sources (other perimeters).

use super::*;

fn card(id: &str, extra: Value) -> Value {
    let mut c = json!({"id": id, "title": id, "status": "todo", "dependsOn": [], "priority": 3,
                       "createdAt": "2026-08-15T08:00:00.000Z"});
    if let (Some(o), Some(e)) = (c.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            o.insert(k.clone(), v.clone());
        }
    }
    c
}

fn tasks(f: &Floor) -> Vec<Value> {
    f.hive.tasks()["tasks"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn task_ids(f: &Floor) -> Vec<String> {
    tasks(f)
        .iter()
        .map(|t| t["id"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn patching_a_stale_ui_card_preserves_a_concurrently_appended_webhook_card() {
    let f = Floor::new("md-task-mutate-");
    let question = card(
        "needs-human",
        json!({"status": "blocked", "humanQA": [{"q": "Which option?", "askedAt": "2026-08-15T08:00:00.000Z"}]}),
    );
    f.hive.write_tasks(&[question]).expect("write");
    let mut stale = tasks(&f)[0].clone();
    let webhook = card(
        "webhook-1",
        json!({"webhook": {"tokenHash": "a".repeat(64)}}),
    );
    let mut all = tasks(&f);
    all.push(webhook);
    f.hive.write_tasks(&all).expect("write");

    stale["humanQA"][0]["a"] = json!("Option B");
    stale["humanQA"][0]["answeredAt"] = json!("2026-08-15T08:00:01.000Z");
    assert!(
        f.hive
            .patch_task("needs-human", &json!({"humanQA": stale["humanQA"]}))
            .expect("patch")
    );

    assert_eq!(task_ids(&f), vec!["needs-human", "webhook-1"]);
    assert_eq!(tasks(&f)[0]["humanQA"][0]["a"], "Option B");
    assert_eq!(
        tasks(&f)[1]["webhook"]["tokenHash"],
        "a".repeat(64).as_str()
    );
}

#[test]
fn delete_removes_only_the_named_card() {
    let f = Floor::new("md-task-mutate-");
    f.hive
        .write_tasks(&[card("existing", json!({})), card("new", json!({}))])
        .expect("write");
    assert!(f.hive.delete_task("existing").expect("delete"));
    assert!(!f.hive.delete_task("missing").expect("delete"));
    assert_eq!(task_ids(&f), vec!["new"]);
    assert_eq!(tasks(&f)[0]["title"], "new");
}

#[test]
fn patch_refuses_an_unknown_card_without_rewriting_the_ledger() {
    let f = Floor::new("md-task-mutate-");
    f.hive
        .write_tasks(&[card("existing", json!({}))])
        .expect("write");
    assert!(
        !f.hive
            .patch_task("missing", &json!({"status": "done"}))
            .expect("patch")
    );
    assert_eq!(tasks(&f), vec![card("existing", json!({}))]);
}
