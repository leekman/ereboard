//! Port of `src/main/transcript.ts`: Claude Code transcript locations and reads.
//!
//! API publique :
//! - `project_dir(cwd) -> String`
//! - `seed_session_transcript(cwd, session_id) -> bool`
//! - `resolve_session_cwd(session_id) -> Option<String>`
//! - `read_context_tokens(transcript_path) -> Option<f64>`

use crate::path_util::{dirname, join};
use crate::platform::home_dir;
use regex::Regex;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

static NON_ALNUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^a-zA-Z0-9]").expect("static regex"));
static VALID_SESSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").expect("static regex"));

fn project_key(cwd: &str) -> String {
    NON_ALNUM.replace_all(cwd, "-").into_owned()
}

fn legacy_project_key(cwd: &str) -> String {
    if cfg!(windows) {
        project_key(cwd)
    } else {
        cwd.strip_prefix('/').unwrap_or(cwd).replace('/', "-")
    }
}

fn home() -> String {
    home_dir().to_string_lossy().into_owned()
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

/// `~/.claude/projects/<key>`: the current spelling, else the legacy one when only it
/// exists.
pub fn project_dir(cwd: &str) -> String {
    project_dir_in(&home(), cwd)
}

fn project_dir_in(home: &str, cwd: &str) -> String {
    let root = join(&[home, ".claude/projects"]);
    let current = join(&[root.as_str(), &project_key(cwd)]);
    if exists(&current) {
        return current;
    }
    let legacy_key = legacy_project_key(cwd);
    if legacy_key.is_empty() {
        return current;
    }
    let legacy = join(&[root.as_str(), &legacy_key]);
    if exists(&legacy) { legacy } else { current }
}

/// Ensure `<sessionId>.jsonl` exists in `cwd`'s project dir (copied from another
/// project dir if needed). False when not found anywhere or on any fs error.
pub fn seed_session_transcript(cwd: &str, session_id: &str) -> bool {
    seed_session_transcript_in(&home(), cwd, session_id)
}

fn seed_session_transcript_in(home: &str, cwd: &str, session_id: &str) -> bool {
    if session_id.is_empty() || !VALID_SESSION_ID.is_match(session_id) {
        return false;
    }
    let file = format!("{session_id}.jsonl");
    let target = join(&[project_dir_in(home, cwd).as_str(), &file]);
    if exists(&target) {
        return true;
    }
    let projects_root = join(&[home, ".claude/projects"]);
    let Some(dirs) = sorted_dir_names(&projects_root) else {
        return false;
    };
    for dir in dirs {
        let candidate = join(&[projects_root.as_str(), &dir, &file]);
        if exists(&candidate) {
            if std::fs::create_dir_all(dirname(&target)).is_err() {
                return false;
            }
            return std::fs::copy(&candidate, &target).is_ok();
        }
    }
    false
}

/// `readdirSync` order: libuv's scandir sorts names (strcmp), `read_dir` does not.
/// It decides which copy wins when a session id sits in several project dirs.
fn sorted_dir_names(dir: &str) -> Option<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Some(names)
}

/// The original cwd a session ran in, read from a transcript record's `cwd`.
pub fn resolve_session_cwd(session_id: &str) -> Option<String> {
    resolve_session_cwd_in(&home(), session_id)
}

fn resolve_session_cwd_in(home: &str, session_id: &str) -> Option<String> {
    if session_id.is_empty() || !VALID_SESSION_ID.is_match(session_id) {
        return None;
    }
    let projects_root = join(&[home, ".claude/projects"]);
    let file = format!("{session_id}.jsonl");
    let mut best: Option<(String, std::time::SystemTime)> = None;
    for dir in sorted_dir_names(&projects_root)? {
        let candidate = join(&[projects_root.as_str(), &dir, &file]);
        if let Ok(m) = std::fs::metadata(&candidate).and_then(|m| m.modified())
            && best.as_ref().is_none_or(|(_, t)| m > *t)
        {
            best = Some((candidate, m));
        }
    }
    let (file, _) = best?;
    let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    for line in text.split('\n') {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<Value>(t)
            && let Some(cwd) = rec.get("cwd").and_then(Value::as_str)
            && !cwd.is_empty()
        {
            return Some(cwd.to_string());
        }
    }
    None
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}

const CONTEXT_TAIL_BYTES: u64 = 256 * 1024;

/// Context size (tokens) of a live session: usage of the LAST assistant message,
/// tail-read. `None` when missing/unreadable or no assistant message yet.
pub fn read_context_tokens(transcript_path: &str) -> Option<f64> {
    let mut f = std::fs::File::open(transcript_path).ok()?;
    let size = f.metadata().ok()?.len();
    let len = size.min(CONTEXT_TAIL_BYTES);
    if len == 0 {
        return None;
    }
    f.seek(SeekFrom::Start(size - len)).ok()?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    for line in text.split('\n').rev() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(t) else {
            continue;
        };
        // Original bug kept: a `null` record throws on `rec.type` outside the inner
        // try, so the whole read gives up instead of looking at older lines.
        if rec.is_null() {
            return None;
        }
        if rec.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(u) = rec.get("message").and_then(|m| m.get("usage")) else {
            continue;
        };
        // `if (!u) continue`: every falsy value, not only null.
        let falsy = match u {
            Value::Null => true,
            Value::Bool(b) => !b,
            Value::Number(n) => n.as_f64() == Some(0.0),
            Value::String(s) => s.is_empty(),
            _ => false,
        };
        if falsy {
            continue;
        }
        return Some(
            num(u.get("input_tokens"))
                + num(u.get("output_tokens"))
                + num(u.get("cache_creation_input_tokens"))
                + num(u.get("cache_read_input_tokens")),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_util::basename;

    fn with_home(run: impl FnOnce(&str, &dyn Fn(&str) -> String)) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_string_lossy().into_owned();
        let mk = |key: &str| {
            let d = join(&[home.as_str(), ".claude/projects", key]);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        run(&home, &mk);
    }

    #[test]
    fn current_key_leading_slash_dashed() {
        with_home(|h, _| {
            assert_eq!(
                basename(&project_dir_in(h, "/Users/me/app")),
                "-Users-me-app"
            );
            assert_eq!(
                basename(&project_dir_in(h, "/Users/me/Documents/MDv0.3.0")),
                "-Users-me-Documents-MDv0-3-0"
            );
            assert_eq!(
                basename(&project_dir_in(h, "/Users/me/my_proj (old)/v1.2")),
                "-Users-me-my-proj--old--v1-2"
            );
        });
    }

    #[test]
    fn current_wins_over_legacy() {
        with_home(|h, mk| {
            let legacy = mk("Users-me-app");
            let current = mk("-Users-me-app");
            let r = project_dir_in(h, "/Users/me/app");
            assert_eq!(r, current);
            assert_ne!(r, legacy);
            mk("Users-me-MDv0.3.0");
            let cur2 = mk("-Users-me-MDv0-3-0");
            assert_eq!(project_dir_in(h, "/Users/me/MDv0.3.0"), cur2);
        });
    }

    #[test]
    fn legacy_only_still_resolves() {
        with_home(|h, mk| {
            let legacy = mk("Users-me-app");
            assert_eq!(project_dir_in(h, "/Users/me/app"), legacy);
            let l2 = mk("Users-me-MDv0.3.0");
            assert_eq!(project_dir_in(h, "/Users/me/MDv0.3.0"), l2);
        });
    }

    #[test]
    fn real_failing_path_resolves_to_dashed_dir() {
        with_home(|h, mk| {
            mk("-Users-vyapakgoyal-Documents-HarnessAgents");
            mk("Users-vyapakgoyal-Documents-HarnessAgents");
            assert_eq!(
                basename(&project_dir_in(
                    h,
                    "/Users/vyapakgoyal/Documents/HarnessAgents"
                )),
                "-Users-vyapakgoyal-Documents-HarnessAgents"
            );
        });
    }

    #[test]
    fn first_sorted_project_dir_wins_the_seed() {
        with_home(|h, mk| {
            for (d, body) in [("-b", "B"), ("-a", "A"), ("-c", "C")] {
                std::fs::write(join(&[mk(d).as_str(), "s2.jsonl"]), body).unwrap();
            }
            assert!(seed_session_transcript_in(h, "/x", "s2"));
            let seeded = join(&[project_dir_in(h, "/x").as_str(), "s2.jsonl"]);
            assert_eq!(std::fs::read_to_string(seeded).unwrap(), "A");
        });
    }

    #[test]
    fn root_cwd_never_projects_root() {
        with_home(|h, _| {
            let r = project_dir_in(h, "/");
            assert_ne!(r, join(&[h, ".claude/projects"]));
            assert_eq!(basename(&r), "-");
        });
    }

    #[test]
    fn seed_and_resolve_cwd() {
        with_home(|h, mk| {
            let other = mk("-elsewhere");
            std::fs::write(
                join(&[other.as_str(), "s1.jsonl"]),
                "garbage\n{\"cwd\":\"/elsewhere\"}\n",
            )
            .unwrap();
            assert!(!seed_session_transcript_in(h, "/x", "../../x"));
            assert!(!seed_session_transcript_in(h, "/x", "nope"));
            assert!(seed_session_transcript_in(h, "/x", "s1"));
            assert!(exists(&join(&[
                project_dir_in(h, "/x").as_str(),
                "s1.jsonl"
            ])));
            assert!(seed_session_transcript_in(h, "/x", "s1"));
            assert_eq!(
                resolve_session_cwd_in(h, "s1").as_deref(),
                Some("/elsewhere")
            );
            assert_eq!(resolve_session_cwd_in(h, "zz"), None);
        });
    }

    #[test]
    fn context_tokens_from_last_assistant() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let ps = p.to_string_lossy().into_owned();
        assert_eq!(read_context_tokens(&ps), None);
        std::fs::write(&p, "").unwrap();
        assert_eq!(read_context_tokens(&ps), None);
        std::fs::write(
            &p,
            concat!(
                "{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n",
                "{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":5,",
                "\"cache_creation_input_tokens\":2,\"cache_read_input_tokens\":3}}}\n",
                "{\"type\":\"user\"}\n"
            ),
        )
        .unwrap();
        assert_eq!(read_context_tokens(&ps), Some(20.0));
        // Falsy usage is skipped; a `null` record aborts the scan (original bug).
        std::fs::write(
            &p,
            concat!(
                "{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n",
                "{\"type\":\"assistant\",\"message\":{\"usage\":0}}\n",
            ),
        )
        .unwrap();
        assert_eq!(read_context_tokens(&ps), Some(7.0));
        std::fs::write(
            &p,
            "{\"type\":\"assistant\",\"message\":{\"usage\":{\"input_tokens\":7}}}\nnull\n",
        )
        .unwrap();
        assert_eq!(read_context_tokens(&ps), None);
    }
}
