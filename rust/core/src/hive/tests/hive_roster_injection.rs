//! Port of `test/hive-roster-injection.test.cjs`, the `HiveManager` side.
//!
//! The original drives part of this through `HookServer` (`src/main/hooks.ts`, not yet
//! ported, another perimeter). Kept here: everything `rosterContext`, `renameAgent` and
//! `setAgentHold` decide. The ctx test feeds occupancy through `roster_context`'s
//! `ctx_of` callback, which is exactly what HookServer passes. Not ported (pure
//! HookServer behaviour): "god gets the roster on SessionStart and on every prompt",
//! "a queued operator steer is not swallowed by the roster", and the hook half of "a
//! corrupt fleet.json degrades to no injection".

use super::*;
use regex::Regex;

fn floor() -> Floor {
    let f = Floor::new("md-roster-inj-");
    f.god("god-1", "Durin");
    f.agent("balin-1", "Balin", "claude");
    f
}

fn snapshot(f: &Floor) {
    f.hive.write_fleet_snapshot(&json!({
        "ts": now_ms() - 4000,
        "agents": [
            {"id": "god-1", "name": "Durin", "role": "orchestrator", "isGod": true, "lastActiveSecAgo": 6, "inboxBacklog": 2},
            {"id": "balin-1", "name": "Balin", "role": "agent", "lastActiveSecAgo": 240, "inboxBacklog": 0},
            {"id": "dwalin-1", "name": "Dwalin", "role": "agent", "lastActiveSecAgo": null, "inboxBacklog": 0}
        ]
    }));
}

fn roster(f: &Floor) -> String {
    f.hive.roster_context(None).expect("roster line")
}

fn m(re: &str, s: &str) -> bool {
    Regex::new(re).expect("re").is_match(s)
}

#[test]
fn the_roster_line_carries_the_whole_floor_and_its_state() {
    let f = floor();
    assert_eq!(f.hive.roster_context(None), None);
    snapshot(&f);
    let line = roster(&f);
    assert!(!line.contains('\n'));
    for id in ["god-1", "balin-1", "dwalin-1"] {
        assert!(line.contains(id), "missing {id}");
    }
    assert!(m("inbox 2", &line));
    assert!(m("balin-1[^;]*active 4m ago", &line));
    assert!(m("god-1[^;]*you", &line));
    assert!(m("no activity yet", &line));
    assert!(m("SUPERSEDES", &line));
    assert!(line.len() < 1200, "too long: {}", line.len());
    assert!(line.contains("snapshot 4s ago"));
}

#[test]
fn each_agent_line_carries_its_live_context_window_occupancy() {
    let f = floor();
    snapshot(&f);
    assert!(!roster(&f).contains("ctx "));
    let ctx_of = |id: &str| match id {
        "god-1" => Some(ContextWindow {
            tokens: 124000.0,
            limit: 200000.0,
        }),
        "balin-1" => Some(ContextWindow {
            tokens: 99000.0,
            limit: 100000.0,
        }),
        _ => None,
    };
    let line = f.hive.roster_context(Some(&ctx_of)).expect("line");
    assert!(line.contains("LIVE ROSTER"));
    assert!(m("god-1[^;]*ctx 62%", &line));
    assert!(m("balin-1[^;]*ctx 99%", &line));
    assert!(m(r"dwalin-1[^;]*\(agent, no activity yet\)", &line));
    assert!(line.contains("`ctx NN%` = live window occupancy"));
    assert!(!line.contains('\n'));
    // Clamp to 0-100 (a fresh meter can briefly overshoot); a zero limit adds nothing.
    let over = |_: &str| {
        Some(ContextWindow {
            tokens: 300.0,
            limit: 100.0,
        })
    };
    assert!(
        f.hive
            .roster_context(Some(&over))
            .expect("line")
            .contains("ctx 100%")
    );
    let zero = |_: &str| {
        Some(ContextWindow {
            tokens: 3.0,
            limit: 0.0,
        })
    };
    assert!(
        !f.hive
            .roster_context(Some(&zero))
            .expect("line")
            .contains("ctx ")
    );
}

#[test]
fn renaming_changes_only_the_display_name_and_reaches_god_immediately() {
    let f = floor();
    snapshot(&f);
    let before = f.hive.registry().agents["balin-1"].clone();
    let result = f.hive.rename_agent("balin-1", "  Kili  ");
    assert_eq!(
        result,
        RenameResult {
            ok: true,
            name: Some("Kili".into()),
            error: None
        }
    );
    let mut expected = before;
    expected.name = "Kili".into();
    assert_eq!(f.hive.registry().agents["balin-1"], expected);
    assert!(exists(&f.agent_dir("balin-1")));
    assert!(m("balin-1 \"Kili\"", &roster(&f)));
    assert!(!m("balin-1 \"Balin\"", &roster(&f)));
}

#[test]
fn rename_rejects_empty_and_unknown_agents_without_changing_the_registry() {
    let f = floor();
    assert!(!f.hive.rename_agent("balin-1", "   ").ok);
    assert!(!f.hive.rename_agent("missing", "Kili").ok);
    assert_eq!(f.hive.registry().agents["balin-1"].name, "Balin");
}

#[test]
fn a_corrupt_fleet_json_degrades_to_no_injection() {
    let f = floor();
    snapshot(&f);
    std::fs::write(join(&[f.root().as_str(), "fleet.json"]), "{ not json").expect("w");
    assert_eq!(f.hive.roster_context(None), None);
}

fn held(on_hold: bool) -> HoldResult {
    HoldResult {
        ok: true,
        on_hold: Some(on_hold),
        error: None,
    }
}

#[test]
fn a_held_agent_is_marked_and_durin_is_told_to_route_around_it() {
    let f = floor();
    snapshot(&f);
    assert!(!m("ON HOLD", &roster(&f)));
    assert_eq!(f.hive.set_agent_hold("balin-1", true), held(true));
    let line = roster(&f);
    assert!(m(r#"balin-1 "Balin" \([^)]*ON HOLD"#, &line));
    assert!(m("Do NOT message them", &line));
    assert!(m("do NOT dispatch to them", &line));
    assert!(!line.contains('\n'));
}

#[test]
fn the_hold_reaches_durin_without_waiting_for_the_next_fleet_snapshot() {
    let f = floor();
    snapshot(&f);
    f.hive.set_agent_hold("balin-1", true);
    let fleet = read_json(&join(&[f.root().as_str(), "fleet.json"])).expect("fleet");
    let row = fleet["agents"]
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == "balin-1"))
        .cloned();
    assert_eq!(row.expect("row")["onHold"], true);
}

#[test]
fn releasing_clears_the_mark_and_the_whole_instruction_block() {
    let f = floor();
    snapshot(&f);
    f.hive.set_agent_hold("balin-1", true);
    assert_eq!(f.hive.set_agent_hold("balin-1", false), held(false));
    let line = roster(&f);
    assert!(!m("ON HOLD", &line));
    assert!(!m("Do NOT message them", &line));
}

#[test]
fn holding_is_idempotent_and_a_bad_id_is_refused() {
    let f = floor();
    assert_eq!(f.hive.set_agent_hold("balin-1", true), held(true));
    assert_eq!(f.hive.set_agent_hold("balin-1", true), held(true));
    assert!(!f.hive.set_agent_hold("nobody-here", true).ok);
}

#[test]
fn the_hold_survives_a_restart_because_the_registry_is_the_record() {
    let f = floor();
    f.hive.set_agent_hold("balin-1", true);
    assert_eq!(f.registry_file()["agents"]["balin-1"]["onHold"], true);
}
