//! Port of `src/main/github.ts`: the repo's issues through the `gh` CLI.
//!
//! Public API: `GhIssue`, `IssueList`, `list_issues(cwd) -> IssueList`
//! (`{ ok, issues?, error? }`, never an `Err`).

use crate::git::run_process;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A GitHub issue, normalized for the renderer (labels/assignees flattened to names).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GhIssue {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub url: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IssueList {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issues: Option<Vec<GhIssue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Named {
    name: Option<String>,
    login: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawGhIssue {
    number: Option<i64>,
    title: Option<String>,
    body: Option<String>,
    url: Option<String>,
    labels: Option<Vec<Named>>,
    assignees: Option<Vec<Named>>,
}

fn fail(e: String) -> IssueList {
    IssueList {
        ok: false,
        issues: None,
        error: Some(e),
    }
}

/// Parse `gh issue list --json` output (a non-array parses as no issues).
fn parse_issues(stdout: &str) -> Result<Vec<GhIssue>, String> {
    let v: serde_json::Value = serde_json::from_str(stdout).map_err(|e| e.to_string())?;
    let arr = match v {
        serde_json::Value::Array(a) => a,
        _ => vec![],
    };
    let mut out = Vec::new();
    for item in arr {
        let i: RawGhIssue = serde_json::from_value(item).map_err(|e| e.to_string())?;
        out.push(GhIssue {
            number: i.number.unwrap_or(0),
            title: i.title.unwrap_or_default(),
            body: i.body.unwrap_or_default(),
            url: i.url.unwrap_or_default(),
            labels: i
                .labels
                .unwrap_or_default()
                .into_iter()
                .filter_map(|l| l.name)
                .filter(|s| !s.is_empty())
                .collect(),
            assignees: i
                .assignees
                .unwrap_or_default()
                .into_iter()
                .filter_map(|a| a.login)
                .filter(|s| !s.is_empty())
                .collect(),
        });
    }
    Ok(out)
}

/// List up to 30 issues of the repo at `cwd` via `gh`. Any failure (gh missing,
/// unauthenticated, bad JSON) is `{ ok: false, error }`.
pub fn list_issues(cwd: &str) -> IssueList {
    let args: Vec<String> = [
        "issue",
        "list",
        "--json",
        "number,title,body,assignees,labels,url,state",
        "--limit",
        "30",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // The original has no timeout; a day keeps the type simple without changing behavior.
    let r = match run_process("gh", &args, Some(cwd), &[], Duration::from_secs(86_400)) {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    if r.code != Some(0) {
        let err = r.stderr.trim();
        return fail(if err.is_empty() {
            format!(
                "gh exited {}",
                r.code.map_or("null".into(), |c| c.to_string())
            )
        } else {
            err.to_string()
        });
    }
    match parse_issues(&r.stdout) {
        Ok(issues) => IssueList {
            ok: true,
            issues: Some(issues),
            error: None,
        },
        Err(e) => fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_flattens() {
        let out = r#"[{"number":3,"title":"t","body":"b","url":"u","state":"OPEN",
            "labels":[{"name":"bug"},{"name":""},{}],"assignees":[{"login":"x"}]},{}]"#;
        let issues = parse_issues(out).unwrap();
        assert_eq!(issues[0].labels, vec!["bug"]);
        assert_eq!(issues[0].assignees, vec!["x"]);
        assert_eq!(
            issues[1],
            GhIssue {
                number: 0,
                title: String::new(),
                body: String::new(),
                url: String::new(),
                labels: vec![],
                assignees: vec![]
            }
        );
        assert!(parse_issues("{}").unwrap().is_empty());
        assert!(parse_issues("nope").is_err());
    }

    #[test]
    fn failure_is_a_value() {
        let r = list_issues("/nonexistent/dir");
        assert!(!r.ok);
        assert!(r.error.is_some());
        assert_eq!(serde_json::to_value(&r).unwrap().get("issues"), None);
    }
}
