//! Port of `test/agent-exit-record.test.cjs`.

use super::*;

fn fresh() -> Floor {
    let f = Floor::new("md-exit-");
    f.agent("a1", "A", "claude");
    f
}

fn exit(
    code: Option<i64>,
    signal: Option<i64>,
    tail: Option<&str>,
    command: Option<&str>,
) -> AgentExitInfo {
    AgentExitInfo {
        exit_code: code,
        signal,
        tail: tail.map(str::to_string),
        command: command.map(str::to_string),
    }
}

#[test]
fn a_signal_death_is_recorded_even_though_its_exit_code_is_0() {
    let f = fresh();
    f.hive.record_agent_exit(
        "a1",
        &exit(Some(0), Some(4), Some("panic: Illegal instruction\n"), None),
    );
    let rows = f.entries("agent-exit");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["agentId"], "a1");
    assert_eq!(rows[0]["signal"], 4);
    assert_eq!(rows[0]["exitCode"], 0);
    assert_eq!(rows[0]["abnormal"], true);
}

#[test]
fn a_non_zero_exit_code_is_recorded() {
    let f = fresh();
    f.hive.record_agent_exit(
        "a1",
        &exit(Some(127), None, Some("claude: command not found\n"), None),
    );
    let rows = f.entries("agent-exit");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["exitCode"], 127);
    assert_eq!(rows[0]["signal"], Value::Null);
}

#[test]
fn a_clean_exit_records_nothing() {
    let f = fresh();
    f.hive
        .record_agent_exit("a1", &exit(Some(0), Some(0), Some("goodbye\n"), None));
    f.hive
        .record_agent_exit("a1", &exit(Some(0), None, Some("goodbye\n"), None));
    f.hive.record_agent_exit("a1", &AgentExitInfo::default());
    assert_eq!(f.entries("agent-exit").len(), 0);
}

#[test]
fn raw_output_goes_to_a_gitignored_crashes_file_not_into_log_jsonl() {
    let f = fresh();
    let secret = "sk-ant-EXAMPLE-NOT-A-REAL-KEY-000";
    f.hive.record_agent_exit(
        "a1",
        &exit(
            Some(0),
            Some(11),
            Some(&format!("boom {secret}\n")),
            Some("/usr/bin/claude --model x"),
        ),
    );
    let rows = f.entries("agent-exit");
    assert_eq!(rows.len(), 1);
    assert!(!read(&join(&[f.root().as_str(), "log.jsonl"])).contains(secret));
    let tail_path = rows[0]["tailPath"]
        .as_str()
        .expect("the row must point at the dump")
        .to_string();
    let dump = read(&tail_path);
    assert!(dump.contains(secret));
    assert!(dump.contains("signal:   11"));
    assert!(dump.contains("/usr/bin/claude --model x"));
    assert_eq!(
        crate::path_util::basename(&crate::path_util::dirname(&tail_path)),
        "crashes"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&tail_path)
            .expect("stat")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let ignore = read(&join(&[f.root().as_str(), ".gitignore"]));
    assert!(ignore.split('\n').any(|l| l == "crashes/"));
}

#[test]
fn a_death_is_still_recorded_when_there_is_no_output_to_dump() {
    let f = fresh();
    f.hive
        .record_agent_exit("a1", &exit(Some(0), Some(9), Some(""), None));
    let rows = f.entries("agent-exit");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["signal"], 9);
    assert_eq!(rows[0]["tailPath"], Value::Null);
}

#[test]
fn the_crash_directory_is_capped_oldest_first() {
    let f = fresh();
    let crashes = join(&[f.root().as_str(), "crashes"]);
    std::fs::create_dir_all(&crashes).expect("mkdir");
    for i in 0..MAX_CRASH_LOGS + 5 {
        std::fs::write(
            join(&[
                crashes.as_str(),
                &format!("2000-01-01T00-00-{i:02}-000Z-x.log"),
            ]),
            "old",
        )
        .expect("w");
    }
    f.hive
        .record_agent_exit("a1", &exit(Some(1), None, Some("boom\n"), None));
    let logs: Vec<String> = read_dir_names(&crashes)
        .expect("readdir")
        .into_iter()
        .filter(|n| n.ends_with(".log"))
        .collect();
    assert_eq!(logs.len(), MAX_CRASH_LOGS);
    assert!(
        !logs.iter().any(|l| l.starts_with("2000-01-01T00-00-05-")),
        "the oldest are dropped first"
    );
}
