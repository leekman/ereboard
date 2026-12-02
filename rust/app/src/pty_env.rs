//! Port of `src/main/ptyEnv.ts`: environment of agent PTYs, as a pure function.
//!
//! API publique :
//! - `build_pty_env(parent_env, user_path, agent_env, platform) -> HashMap<String, String>`
//!   (`platform` is Node's `process.platform`: "darwin", "linux", "win32"…)
//! - `current_platform() -> &'static str`
//! - `is_parent_claude_marker(key) -> bool` (also used by `hidden_claude`)

use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

static CLAUDE_MARKER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^CLAUDE(CODE|_)").expect("static regex"));

const CLAUDE_CONFIG_KEEP: [&str; 4] = [
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
];

/// True for a variable describing the PARENT Claude session (stripped from every
/// spawned Claude): CLAUDE_CODE_CHILD_SESSION, for instance, turns transcript
/// saving off, and the hidden runs read their answer from the transcript.
pub fn is_parent_claude_marker(key: &str) -> bool {
    CLAUDE_MARKER_RE.is_match(key) && !CLAUDE_CONFIG_KEEP.contains(&key)
}

/// Node's `process.platform` for this build.
pub fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else {
        "linux"
    }
}

/// Inherited env minus the parent Claude session's identity, then the app defaults,
/// then the per-agent values (which always win).
pub fn build_pty_env(
    parent_env: &HashMap<String, String>,
    user_path: &str,
    agent_env: Option<&HashMap<String, String>>,
    platform: &str,
) -> HashMap<String, String> {
    let mut env: HashMap<String, String> = parent_env
        .iter()
        .filter(|(k, _)| !is_parent_claude_marker(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    env.insert("PATH".into(), user_path.into());
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("FORCE_COLOR".into(), "1".into());
    if platform != "win32" {
        let lang = parent_env.get("LANG").cloned();
        env.insert(
            "LANG".into(),
            lang.clone().unwrap_or_else(|| "en_US.UTF-8".into()),
        );
        let ctype = parent_env
            .get("LC_ALL")
            .or_else(|| parent_env.get("LC_CTYPE"))
            .cloned()
            .or(lang)
            .unwrap_or_else(|| "en_US.UTF-8".into());
        env.insert("LC_CTYPE".into(), ctype);
    }
    if let Some(a) = agent_env {
        for (k, v) in a {
            env.insert(k.clone(), v.clone());
        }
    }
    env
}

#[cfg(test)]
mod tests {
    #[test]
    fn parent_claude_markers() {
        use super::is_parent_claude_marker as m;
        assert!(m("CLAUDE_CODE_CHILD_SESSION"));
        assert!(m("CLAUDECODE"));
        assert!(m("CLAUDE_PID"));
        assert!(!m("CLAUDE_CONFIG_DIR"));
        assert!(!m("CLAUDE_CODE_OAUTH_TOKEN"));
        assert!(!m("PATH"));
    }

    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const LIVE: [(&str, &str); 12] = [
        ("CLAUDE_CODE_CHILD_SESSION", "true"),
        ("CLAUDE_CODE_SESSION_ID", "abc-123"),
        ("CLAUDE_PID", "4242"),
        ("CLAUDE_CODE_MESSAGING_SOCKET", "/tmp/claude.sock"),
        ("CLAUDE_CODE_MESSAGING_TOKEN", "tok"),
        ("CLAUDE_CODE_FORCE_SESSION_PERSISTENCE", "1"),
        ("CLAUDE_EFFORT", "high"),
        ("CLAUDE_CODE_EXECPATH", "/usr/local/bin/claude"),
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_ENTRYPOINT", "cli"),
        ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
        ("CLAUDE_REMOTE_CONTROL_SESSION_NAME_PREFIX", "rc"),
    ];

    #[test]
    fn live_markers_stripped() {
        let mut p = map(&LIVE);
        p.insert("HOME".into(), "/Users/x".into());
        let env = build_pty_env(&p, "/bin", None, "darwin");
        for (k, _) in LIVE {
            assert!(!env.contains_key(k), "{k}");
        }
        assert_eq!(env["HOME"], "/Users/x");
    }

    #[test]
    fn future_markers_stripped_by_prefix() {
        let env = build_pty_env(
            &map(&[
                ("CLAUDE_CODE_SOME_FUTURE_THING", "x"),
                ("CLAUDE_NEXT_YEAR", "y"),
            ]),
            "/bin",
            None,
            "darwin",
        );
        assert!(!env.contains_key("CLAUDE_CODE_SOME_FUTURE_THING"));
        assert!(!env.contains_key("CLAUDE_NEXT_YEAR"));
    }

    #[test]
    fn operator_config_survives() {
        let mut p = map(&LIVE);
        p.extend(map(&[
            ("CLAUDE_CONFIG_DIR", "/Users/x/.claude-alt"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "oauth"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("CLAUDE_CODE_USE_VERTEX", "1"),
        ]));
        let env = build_pty_env(&p, "/bin", None, "darwin");
        assert_eq!(env["CLAUDE_CONFIG_DIR"], "/Users/x/.claude-alt");
        assert_eq!(env["CLAUDE_CODE_OAUTH_TOKEN"], "oauth");
        assert_eq!(env["CLAUDE_CODE_USE_BEDROCK"], "1");
        assert_eq!(env["CLAUDE_CODE_USE_VERTEX"], "1");
        assert!(!env.contains_key("CLAUDE_CODE_SESSION_ID"));
    }

    #[test]
    fn near_prefix_names_survive() {
        let env = build_pty_env(
            &map(&[("CLAUDES_HOUSE", "blue"), ("ANTHROPIC_API_KEY", "k")]),
            "/bin",
            None,
            "darwin",
        );
        assert_eq!(env["CLAUDES_HOUSE"], "blue");
        assert_eq!(env["ANTHROPIC_API_KEY"], "k");
    }

    #[test]
    fn agent_env_wins() {
        let a = map(&[
            ("CLAUDE_CODE_SESSION_ID", "deliberate"),
            ("TERM", "vt100"),
            ("AGENT_ID", "a1"),
        ]);
        let env = build_pty_env(&map(&LIVE), "/bin", Some(&a), "darwin");
        assert_eq!(env["CLAUDE_CODE_SESSION_ID"], "deliberate");
        assert_eq!(env["TERM"], "vt100");
        assert_eq!(env["AGENT_ID"], "a1");
    }

    #[test]
    fn defaults_land() {
        let env = build_pty_env(&map(&[("PATH", "/stale")]), "/resolved/bin", None, "darwin");
        assert_eq!(env["PATH"], "/resolved/bin");
        assert_eq!(env["TERM"], "xterm-256color");
        assert_eq!(env["COLORTERM"], "truecolor");
        assert_eq!(env["FORCE_COLOR"], "1");
    }

    #[test]
    fn locale() {
        let bare = build_pty_env(&map(&[]), "/bin", None, "darwin");
        assert_eq!(bare["LANG"], "en_US.UTF-8");
        assert_eq!(bare["LC_CTYPE"], "en_US.UTF-8");
        let ex = build_pty_env(
            &map(&[("LANG", "es_ES.UTF-8"), ("LC_ALL", "fr_FR.UTF-8")]),
            "/bin",
            None,
            "linux",
        );
        assert_eq!(ex["LANG"], "es_ES.UTF-8");
        assert_eq!(ex["LC_CTYPE"], "fr_FR.UTF-8");
        let win = build_pty_env(&map(&[]), "C:\\bin", None, "win32");
        assert!(!win.contains_key("LANG"));
        assert!(!win.contains_key("LC_CTYPE"));
    }
}
