//! Port-specific tests of the `HiveManager` surface the original only exercised through
//! the app: event callbacks, the routed observer, the background router, sharing behind
//! an `Arc` across threads, and the small registry mutators (role, session, archive).

use super::*;

type Events = Arc<parking_lot::Mutex<Vec<(String, Value)>>>;
type Seen = Arc<parking_lot::Mutex<Vec<(String, Vec<String>)>>>;

fn recording(answer: bool) -> (Events, EmitFn) {
    let events: Events = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let e = events.clone();
    let emit: EmitFn = Arc::new(move |channel: &str, payload: Value| {
        e.lock().push((channel.to_string(), payload));
        answer
    });
    (events, emit)
}

#[test]
fn hive_manager_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<HiveManager>();
    assert_send_sync::<Arc<HiveManager>>();
}

#[test]
fn a_hive_without_a_home_is_disabled_and_every_call_is_a_no_op() {
    let hive = HiveManager::new(Box::new(|| None), None);
    assert!(!hive.enabled());
    assert_eq!(hive.root(), None);
    assert_eq!(hive.sock_path(), None);
    assert_eq!(
        hive.ensure_agent(
            meta("a1", "A", "claude", "/tmp"),
            EnsureAgentOpts::default()
        ),
        Ok(SpawnInjection::default())
    );
    assert_eq!(hive.route_once(), Ok(0));
    assert!(hive.inbox("a1").is_empty());
    assert_eq!(hive.tasks(), json!({"tasks": []}));
    assert_eq!(hive.registry(), Registry::default());
    assert_eq!(hive.roster_context(None), None);
    assert!(!hive.patch_agent_role("a1", "dev").ok);
    assert!(!hive.set_agent_hold("a1", true).ok);
    assert!(
        hive.send(&json!({"to": "god"}), "system").is_err(),
        "no hive to route into"
    );
    let empty = HiveManager::new(Box::new(|| Some(String::new())), None);
    assert!(!empty.enabled(), "an empty home is no home");
}

#[test]
fn every_routed_message_is_emitted_with_its_targets_and_seen_by_the_observer() {
    let (events, emit) = recording(false);
    let f = Floor::with_emit("md-api-", Some(emit));
    f.god("god-1", "Durin");
    f.agent("balin-1", "Balin", "claude");
    let seen: Seen = Arc::default();
    let s = seen.clone();
    f.hive
        .set_routed_observer(Some(Arc::new(move |m: &HiveMessage, t: &[String]| {
            s.lock().push((m.subject.clone(), t.to_vec()));
        })));

    let sent = f.send(
        json!({"to": "human", "act": "query", "subject": "need a call"}),
        "balin-1",
    );
    let ev = events.lock().clone();
    let (channel, payload) = ev.last().expect("an event");
    assert_eq!(channel, "hive:message");
    assert_eq!(
        payload,
        &json!({"id": sent.id, "from": "balin-1", "to": "human", "act": "query", "subject": "need a call",
                "targets": ["god-1"], "needsHuman": true})
    );
    assert_eq!(
        f.hive.inbox("god-1").len(),
        1,
        "\"human\" is routed to the god proxy"
    );
    assert_eq!(
        seen.lock().clone(),
        vec![("need a call".to_string(), vec!["god-1".to_string()])]
    );

    // A panicking observer never breaks routing.
    f.hive
        .set_routed_observer(Some(Arc::new(|_: &HiveMessage, _: &[String]| {
            panic!("observer bug")
        })));
    f.send(json!({"to": "balin-1", "subject": "still routed"}), "god-1");
    assert_eq!(f.hive.inbox("balin-1").len(), 1);
    f.hive.set_routed_observer(None);
}

#[test]
fn a_hookless_agent_gets_a_terminal_handoff_when_the_renderer_takes_it() {
    let (events, emit) = recording(true);
    let f = Floor::with_emit("md-api-", Some(emit));
    f.god("god-1", "Durin");
    f.agent("cust-1", "Cust", "custom");
    let sent = f.send(
        json!({"to": "cust-1", "act": "request", "subject": "do it", "body": "now"}),
        "god-1",
    );
    let handoff = events
        .lock()
        .iter()
        .find(|(c, _)| c == "hive:terminalHandoff")
        .map(|(_, p)| p.clone())
        .expect("handoff");
    assert_eq!(
        handoff,
        json!({"id": sent.id, "from": "god-1", "to": "cust-1", "act": "request", "subject": "do it", "body": "now",
               "requiresReply": true, "createdAt": sent.created_at})
    );
    assert!(
        f.hive.inbox("god-1").is_empty(),
        "no bounce when the renderer took the work order"
    );
    assert!(
        f.hive.inbox("cust-1").is_empty(),
        "a hookless agent never gets inbox mail it cannot drain"
    );
    let logged = &f.entries("terminal-handoff")[0];
    assert_eq!(logged["delivered"], true);
    assert_eq!(f.entries("message")[0]["delivered"], json!(["cust-1"]));
}

#[test]
fn broadcast_skips_the_sender_the_prep_assistant_and_archived_agents() {
    let f = Floor::new("md-api-");
    f.god("god-1", "Durin");
    f.agent("a", "A", "claude");
    f.agent("b", "B", "claude");
    let mut prep = meta("prep", "Prep", "claude", &f.home);
    prep.is_assistant = Some(true);
    f.spawn(prep, EnsureAgentOpts::default());
    f.hive.set_archived("b", true);
    f.send(json!({"to": "broadcast", "subject": "all hands"}), "a");
    assert_eq!(f.hive.inbox("god-1").len(), 1);
    assert!(f.hive.inbox("a").is_empty());
    assert!(f.hive.inbox("b").is_empty());
    assert!(f.hive.inbox("prep").is_empty());
    // Direct mail to the prep assistant bounces to god.
    f.send(json!({"to": "prep", "subject": "brief"}), "a");
    assert!(
        f.hive
            .inbox("god-1")
            .iter()
            .any(|m| m.subject.starts_with("[bounced — \"prep\""))
    );
    // Never to self: god → human does not loop back to god.
    f.send(json!({"to": "human", "subject": "fyi"}), "god-1");
    assert_eq!(f.hive.inbox("god-1").len(), 2);
}

#[test]
fn a_null_outbox_file_is_quarantined_silently() {
    let f = Floor::new("md-api-");
    f.god("god-1", "Durin");
    let outbox = join(&[f.agent_dir("god-1").as_str(), "outbox"]);
    std::fs::write(join(&[outbox.as_str(), "n.json"]), "null").expect("w");
    std::fs::write(join(&[outbox.as_str(), "s.json"]), "\"just text\"").expect("w");
    assert_eq!(
        f.hive.route_once(),
        Ok(1),
        "a non-object that is not null still routes, with defaults"
    );
    assert!(exists(&join(&[outbox.as_str(), ".sent", "bad-n.json"])));
    assert!(exists(&join(&[outbox.as_str(), ".sent", "s.json"])));
}

#[test]
fn normalize_fills_the_harness_owned_fields() {
    let m = HiveManager::normalize(&json!({"to": "x", "act": "query", "hops": -3}), "me");
    assert_eq!(m.from, "me");
    assert_eq!(m.hops, 0, "negative hops buy no free bounces");
    assert!(m.requires_reply, "query defaults to requiring a reply");
    assert!(m.id.len() > 24 && m.conversation.starts_with("conv-"));
    assert_eq!(m.in_reply_to, None);
    let d = HiveManager::normalize(&json!({}), "me");
    assert_eq!(
        (d.to.as_str(), d.act.clone(), d.requires_reply),
        ("god", MessageAct::Inform, false)
    );
    assert_eq!(
        HiveManager::normalize(&json!({"hops": 99}), "me").hops,
        HOP_CAP
    );
}

#[test]
fn the_background_router_drains_outboxes_and_stops() {
    let f = Floor::new("md-api-");
    f.god("god-1", "Durin");
    f.agent("a", "A", "claude");
    f.hive.start_router(20);
    f.hive.start_router(20); // idempotent
    std::fs::write(
        join(&[f.agent_dir("a").as_str(), "outbox", "m.json"]),
        json!({"to": "god", "subject": "via router"}).to_string(),
    )
    .expect("w");
    let mut got = false;
    for _ in 0..200 {
        if f.hive
            .inbox("god-1")
            .iter()
            .any(|m| m.subject == "via router")
        {
            got = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got, "the router never delivered");
    f.hive.stop_router();
    std::fs::write(
        join(&[f.agent_dir("a").as_str(), "outbox", "late.json"]),
        json!({"to": "god"}).to_string(),
    )
    .expect("w");
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        exists(&join(&[f.agent_dir("a").as_str(), "outbox", "late.json"])),
        "a stopped router routes nothing"
    );
}

#[test]
fn concurrent_senders_from_several_threads_lose_nothing() {
    let f = Floor::new("md-api-");
    f.god("god-1", "Durin");
    for i in 0..4 {
        f.agent(&format!("w{i}"), "W", "claude");
    }
    let handles: Vec<_> = (0..4)
        .map(|i| {
            let hive = f.hive.clone();
            std::thread::spawn(move || {
                for n in 0..5 {
                    hive.send(
                        &json!({"to": "god", "subject": format!("w{i}-{n}")}),
                        &format!("w{i}"),
                    )
                    .expect("send");
                    hive.record_session(&format!("w{i}"), &format!("s{n}"));
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("thread");
    }
    assert_eq!(f.hive.inbox("god-1").len(), 20);
    assert_eq!(f.hive.inbox_backlog("god-1"), 20);
    let reg = f.hive.registry();
    for i in 0..4 {
        assert_eq!(
            reg.agents[&format!("w{i}")].session_id.as_deref(),
            Some("s4"),
            "no lost registry update"
        );
    }
}

#[test]
fn role_session_archive_and_god_lookups() {
    let f = Floor::new("md-api-");
    f.god("god-1", "Durin");
    f.agent("a", "A", "claude");
    assert!(f.hive.is_god("god-1"));
    assert!(!f.hive.is_god("a"));

    assert_eq!(
        f.hive.patch_agent_role("a", "  backend dev "),
        OpResult {
            ok: true,
            error: None
        }
    );
    assert!(
        read(&join(&[f.agent_dir("a").as_str(), "identity.md"])).contains("- Role: backend dev")
    );
    assert_eq!(f.entries("role").len(), 1);
    assert_eq!(
        f.hive.patch_agent_role("a", "backend dev"),
        OpResult {
            ok: true,
            error: None
        }
    );
    assert_eq!(f.entries("role").len(), 1, "unchanged role writes nothing");
    assert_eq!(
        f.hive.patch_agent_role("a", " "),
        OpResult {
            ok: false,
            error: Some("empty role".into())
        }
    );
    assert_eq!(
        f.hive.patch_agent_role("zz", "x"),
        OpResult {
            ok: false,
            error: Some("unknown agent".into())
        }
    );

    f.hive.record_session("a", "sess-1");
    assert_eq!(f.hive.last_session("a").as_deref(), Some("sess-1"));
    f.hive.record_session("a", "");
    f.hive.record_session("ghost", "s");
    assert_eq!(f.entries("session").len(), 1);

    // A respawn keeps the session id and the durable role, and clears `archived`.
    f.hive.set_archived("a", true);
    assert_eq!(f.registry_file()["agents"]["a"]["archived"], true);
    let mut again = meta("a", "A", "claude", &f.home);
    again.role = Some("on standby".into());
    f.spawn(again, EnsureAgentOpts::default());
    let a = &f.registry_file()["agents"]["a"];
    assert_eq!(a["sessionId"], "sess-1");
    assert_eq!(
        a["role"], "backend dev",
        "a status caption never replaces the durable role"
    );
    assert_eq!(a["archived"], false);
    assert_eq!(f.entries("archive").len(), 1);
}

#[test]
fn memory_board_and_outbox_reads() {
    let f = Floor::new("md-api-");
    f.agent("a", "A", "claude");
    assert!(f.hive.memory("a").starts_with("# Memory — A (a)"));
    assert_eq!(f.hive.memory("nobody"), "");
    assert!(f.hive.board().starts_with("# Hive board"));
    std::fs::write(
        join(&[f.agent_dir("a").as_str(), "outbox", "x.json"]),
        json!({"subject": "draft"}).to_string(),
    )
    .expect("w");
    assert_eq!(f.hive.outbox("a")[0].subject, "draft");
    assert_eq!(f.hive.log_tail(1).len(), 1);
}

#[test]
fn an_invalid_cwd_is_logged_and_flagged_on_the_registry() {
    let f = Floor::new("md-api-");
    f.spawn(
        meta("a", "A", "claude", "relative/dir"),
        EnsureAgentOpts::default(),
    );
    assert_eq!(f.registry_file()["agents"]["a"]["cwdValid"], false);
    let row = &f.entries("cwd_invalid")[0];
    assert_eq!(row["issue"], "not-absolute");
    let file = join(&[f.home.as_str(), "plain-file"]);
    std::fs::write(&file, "").expect("w");
    assert_eq!(
        f.hive.cwd_validity(Some(&file)).issue.as_deref(),
        Some("not-a-directory")
    );
    assert_eq!(f.hive.cwd_validity(None).issue.as_deref(), Some("missing"));
}

#[test]
fn bundled_skills_are_copied_into_the_agent_on_every_spawn() {
    let f = Floor::new("md-api-");
    let skills = join(&[f.home.as_str(), "skills"]);
    std::fs::create_dir_all(join(&[skills.as_str(), "temporal"])).expect("mkdir");
    std::fs::write(join(&[skills.as_str(), "temporal", "SKILL.md"]), "v1").expect("w");
    let opts = || EnsureAgentOpts {
        skills_dir: Some(skills.clone()),
        ..Default::default()
    };
    f.spawn(meta("a", "A", "claude", &f.home), opts());
    let copied = join(&[
        f.agent_dir("a").as_str(),
        ".claude",
        "skills",
        "temporal",
        "SKILL.md",
    ]);
    assert_eq!(read(&copied), "v1");
    std::fs::write(join(&[skills.as_str(), "temporal", "SKILL.md"]), "v2").expect("w");
    f.spawn(meta("a", "A", "claude", &f.home), opts());
    assert_eq!(read(&copied), "v2");
    f.spawn(
        meta("b", "B", "claude", &f.home),
        EnsureAgentOpts {
            skills_dir: Some("/nope".into()),
            ..Default::default()
        },
    );
}
