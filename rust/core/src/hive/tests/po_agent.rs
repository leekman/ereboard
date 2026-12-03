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

fn plan_dir(f: &Floor, slug: &str) -> String {
    let d = join(&[f.agent_dir("po-web").as_str(), "plans", slug]);
    std::fs::create_dir_all(&d).expect("mkdir");
    d
}

fn plan_floor() -> Floor {
    let f = po_floor();
    let a = plan_dir(&f, "2026-12-01-a");
    std::fs::write(join(&[a.as_str(), "plan.md"]), "# Plan : Alpha\nbody\n").expect("w");
    std::fs::write(join(&[a.as_str(), "spec.md"]), "# Spec A\n").expect("w");
    let b = plan_dir(&f, "2026-12-03-b");
    std::fs::write(join(&[b.as_str(), "spec.md"]), "# Beta\n").expect("w");
    f
}

#[test]
fn po_plans_lists_topics_newest_first_with_titles() {
    let f = plan_floor();
    let plans = f.hive.po_plans("po-web");
    let slugs: Vec<&str> = plans.iter().map(|p| p.slug.as_str()).collect();
    assert_eq!(slugs, ["2026-12-03-b", "2026-12-01-a"]);
    assert_eq!(plans[1].title, "Alpha");
    assert!(plans[1].plan_path.is_some());
    assert_eq!(plans[0].plan_path, None);
    assert_eq!(plans[0].title, "Beta");
    assert!(f.hive.po_plans("unknown").is_empty());
}

#[test]
fn po_plans_refuse_a_forged_po_id() {
    let f = plan_floor();
    for id in ["../po-web", "a/b", ".hidden", ""] {
        assert!(f.hive.po_plans(id).is_empty(), "{id}");
        assert_eq!(f.hive.po_plan_file(id, "2026-12-01-a", "plan"), None, "{id}");
    }
}

#[test]
fn po_plan_file_refuses_forged_paths() {
    let f = plan_floor();
    assert_eq!(
        f.hive
            .po_plan_file("po-web", "2026-12-01-a", "plan")
            .as_deref(),
        Some("# Plan : Alpha\nbody\n")
    );
    for slug in ["../god-1", "a/b", ".git", ""] {
        assert_eq!(f.hive.po_plan_file("po-web", slug, "plan"), None, "{slug}");
    }
    assert_eq!(
        f.hive.po_plan_file("po-web", "2026-12-01-a", "memory"),
        None
    );
}

#[test]
fn send_plan_handoff_reaches_god_with_kind_and_paths() {
    let f = plan_floor();
    let msg = f
        .hive
        .send_plan_handoff("po-web", "2026-12-01-a")
        .expect("ok");
    assert_eq!(msg.from, "po-web");
    assert_eq!(msg.kind.as_deref(), Some("plan-handoff"));
    assert_eq!(msg.subject, "Plan: Alpha");
    assert!(!msg.requires_reply);
    let plans = f.hive.po_plans("po-web");
    assert!(
        msg.body
            .contains(plans[1].plan_path.as_deref().expect("plan"))
    );
    assert!(
        msg.body
            .contains(plans[1].spec_path.as_deref().expect("spec"))
    );
    assert_eq!(f.hive.inbox("god-1").len(), 1);
    assert!(plans[1].sent_at.is_some());
}

#[test]
fn send_plan_handoff_without_plan_or_from_a_non_po_fails() {
    let f = plan_floor();
    assert!(f.hive.send_plan_handoff("po-web", "2026-12-03-b").is_err());
    assert!(f.hive.inbox("god-1").is_empty());
    assert_eq!(
        f.hive.send_plan_handoff("a", "2026-12-01-a"),
        Err("not a PO".into())
    );
    let off = HiveManager::with_home("");
    assert_eq!(
        off.send_plan_handoff("po-web", "x"),
        Err("hive disabled".into())
    );
}

fn prompt_vars<'a>(m: &'a AgentMeta, dir: &'a str, root: &'a str) -> [(&'a str, &'a str); 5] {
    [
        ("/@DIR@", dir),
        ("/@ROOT@", root),
        ("@NAME@", m.name.as_str()),
        ("@ID@", m.id.as_str()),
        ("@GOD@", "Durin"),
    ]
}

#[test]
fn po_prompt_carries_the_method_and_none_of_the_mail_protocol() {
    let (dir, root) = ("/h/hive/agents/po-web", "/h/hive");
    let mut po = meta("po-web", "PO", "claude", "/w/repo");
    po.is_po = Some(true);
    let p = texts::injected_prompt(&po, dir, root, "Durin", None, true);
    for needle in [
        "/h/hive/agents/po-web/plans/",
        "Send plan to lead",
        "Depends on",
        "temporary",
        "never edit",
        "Durin",
        "/h/hive/registry.json",
    ] {
        assert!(p.contains(needle), "missing {needle:?} in:\n{p}");
    }
    let vars = prompt_vars(&po, dir, root);
    for absent in [
        INBOX_NUDGE_PROTOCOL.to_string(),
        texts::fill(texts::L_SPAWN_QUEUE, &vars),
        texts::L_PROTOCOL_HEAD.to_string(),
        texts::fill(texts::L_STEP1, &vars),
    ] {
        assert!(!p.contains(&absent), "unexpected {absent:?}");
    }
    assert!(!p.contains("@GOD@") && !p.contains("@DIR@") && !p.contains("@ROOT@"));
}

#[test]
fn god_prompt_has_the_plan_handoff_rule() {
    let mut god = meta("god-1", "Durin", "claude", "/w/repo");
    god.is_god = Some(true);
    let p = texts::injected_prompt(&god, "/h/hive/agents/god-1", "/h/hive", "", None, true);
    for needle in [
        "plan-handoff",
        "board.md",
        "never message the PO",
        "planRef",
        "dependsOn",
        "If you can spawn workers",
        "worker-<id>",
        "Agent field overrides",
    ] {
        assert!(p.contains(needle), "missing {needle:?}");
    }
    let worker = meta("a", "A", "claude", "/w/repo");
    let w = texts::injected_prompt(&worker, "/h/hive/agents/a", "/h/hive", "", None, true);
    assert!(!w.contains("plan-handoff"));
}

#[test]
fn plan_titles_drop_a_leading_plan_prefix() {
    for (h1, want) in [
        ("Plan : Alpha", "Alpha"),
        ("plan:Beta", "Beta"),
        ("PLAN  :  Gamma ", "Gamma"),
        ("Planning poker", "Planning poker"),
        ("Plans: x", "Plans: x"),
        ("Délai", "Délai"),
    ] {
        assert_eq!(strip_plan_prefix(h1), want, "{h1:?}");
    }
}
