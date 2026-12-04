//! Port of `src/main/teamComposer.ts`: the hidden team analysis (one retry on bad
//! JSON), the single-agent draft, sanitizing of renderer input, and writing the chosen
//! hire manifests under `<home>/hires/<repoSlug>/`.
//!
//! API publique :
//! - [`TeamRunResult`] (ce que rend le `TeamRunner`), [`TeamResponse`], [`AgentPick`],
//!   [`InvalidAgent`], [`TeamPromptInput`], [`AgentDraftInput`], [`ExistingAgent`],
//!   [`TeamAnswer`], [`TeamInputCaps`], [`TEAM_INPUT_CAPS`], [`WriteHiresResult`] ;
//! - [`run_team_analysis`], [`run_agent_draft`] (async, `run: FnMut(String) -> Future`) ;
//! - [`sanitize_team_input`], [`sanitize_agent_draft_input`] ;
//! - [`hires_dir`], [`write_team_hires`].
//!
//! Les prompts, le parsing de la réponse et la validation des manifests viennent de
//! shared-core (`build_team_prompt`, `build_agent_draft_prompt`, `parse_team_response`,
//! `validate_hire_manifest`, `is_safe_rel_path`) ; un manifest reste un `Value` JSON.

use crate::config::shared_or;
use crate::path_util::join;
use crate::roster::{repo_slug, slug40};
use chrono::{DateTime, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::io::Write;
use std::path::Path;

// miroir de src/shared/hire.ts (HIRE_LIMITS.description)
const HIRE_LIMIT_DESCRIPTION: usize = 200;
// miroir de src/shared/hire.ts
pub const HIRE_PROVIDERS: [&str; 3] = ["claude", "codex", "gemini"];
// miroir de src/shared/teamPrompt.ts
pub const MAX_AGENT_REQUEST: usize = 2000;
// miroir de src/shared/teamPrompt.ts (TEAM_SIZE.max)
const TEAM_SIZE_MAX: usize = 12;
// miroir de src/shared/scopeLimits.ts
const MAX_SCOPE: usize = 40;

const RETRY_SUFFIX: &str = "\n\nTa réponse précédente n'était pas un JSON valide : réponds uniquement avec l'objet JSON demandé.";

static MODEL_ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[A-Za-z0-9 ._()\[\]/:@+-]{1,80}$").expect("static regex"));

/// What a `TeamRunner` resolves to (`{ ok, text?, error? }`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TeamRunResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentPick {
    /// Un `HireManifest` validé (JSON).
    pub manifest: Value,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InvalidAgent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub errors: Vec<String>,
}

/// Miroir de `TeamResponse` (src/shared/teamPrompt.ts).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TeamResponse {
    Questions {
        analysis: String,
        questions: Vec<String>,
    },
    Agents {
        agents: Vec<AgentPick>,
        #[serde(
            rename = "teamSummary",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        team_summary: Option<String>,
        #[serde(default)]
        invalid: Vec<InvalidAgent>,
    },
    Error {
        error: String,
    },
}

impl TeamResponse {
    fn error(e: impl Into<String>) -> Self {
        TeamResponse::Error { error: e.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExistingAgent {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamAnswer {
    pub question: String,
    pub answer: String,
}

/// Miroir de `TeamPromptInput`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamPromptInput {
    pub repo_root: String,
    pub existing_agents: Vec<ExistingAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<BTreeMap<String, Vec<String>>>,
    /// 1 or 2.
    pub round: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<TeamAnswer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<String>,
}

/// Miroir de `AgentDraftInput` (`repoRoot` est `null` sans dépôt).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDraftInput {
    pub repo_root: Option<String>,
    pub request: String,
    pub existing_agents: Vec<ExistingAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<BTreeMap<String, Vec<String>>>,
}

fn to_response(v: Value) -> TeamResponse {
    serde_json::from_value(crate::js_value::strip_undefined(v))
        .unwrap_or_else(|e| TeamResponse::error(e.to_string()))
}

/// `runTeamAnalysis`: runs the hidden analysis; one retry when the answer is not JSON.
pub async fn run_team_analysis<F, Fut>(input: &TeamPromptInput, run: F) -> TeamResponse
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = TeamRunResult>,
{
    let payload = serde_json::to_value(input).unwrap_or(Value::Null);
    let prompt = match shared_or(
        || shared_core::port::build_team_prompt(payload).map(Some),
        None,
    ) {
        Some(p) => p,
        None => return TeamResponse::error("could not build the team prompt"),
    };
    run_json_prompt(prompt, run).await
}

/// `runAgentDraft`: drafts ONE agent; more than one is trimmed to the first, none
/// (or questions) is an error.
pub async fn run_agent_draft<F, Fut>(input: &AgentDraftInput, run: F) -> TeamResponse
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = TeamRunResult>,
{
    let payload = serde_json::to_value(input).unwrap_or(Value::Null);
    let prompt = match shared_or(
        || shared_core::port::build_agent_draft_prompt(payload).map(Some),
        None,
    ) {
        Some(p) => p,
        None => return TeamResponse::error("could not build the agent prompt"),
    };
    match run_json_prompt(prompt, run).await {
        TeamResponse::Questions { .. } => TeamResponse::error("expected an agent, got questions"),
        TeamResponse::Agents {
            agents,
            team_summary,
            invalid,
        } => {
            if agents.is_empty() {
                let why = invalid.first().map(|i| i.errors.join("; "));
                return TeamResponse::error(match why {
                    Some(w) if !w.is_empty() => format!("invalid agent: {w}"),
                    // `errors.join` of an empty list is '' (falsy) in the original.
                    _ => "no agent in the response".into(),
                });
            }
            TeamResponse::Agents {
                agents: agents.into_iter().take(1).collect(),
                team_summary,
                invalid,
            }
        }
        e => e,
    }
}

async fn run_json_prompt<F, Fut>(prompt: String, mut run: F) -> TeamResponse
where
    F: FnMut(String) -> Fut,
    Fut: Future<Output = TeamRunResult>,
{
    let mut last = TeamResponse::error("no response");
    for attempt in 0..2 {
        let p = if attempt == 0 {
            prompt.clone()
        } else {
            format!("{prompt}{RETRY_SUFFIX}")
        };
        let r = run(p).await;
        let text = r.text.clone().filter(|t| !t.is_empty());
        let Some(text) = text.filter(|_| r.ok) else {
            last = TeamResponse::error(r.error.clone().unwrap_or_else(|| "no response".into()));
            // A cancelled/timed-out run is not a formatting problem: do not retry.
            if !r.ok {
                return last;
            }
            continue;
        };
        let parsed = shared_or(
            || shared_core::port::parse_team_response(text).map(to_response),
            TeamResponse::error("could not parse the response"),
        );
        if !matches!(parsed, TeamResponse::Error { .. }) {
            return parsed;
        }
        last = parsed;
    }
    last
}

/// Caps on what the renderer may send to the `team:*` IPC handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamInputCaps {
    pub existing_agents: usize,
    pub answers: usize,
    pub answer_chars: usize,
    pub analysis_chars: usize,
    pub manifests: usize,
    pub scope: usize,
    pub mission_chars: usize,
}

pub const TEAM_INPUT_CAPS: TeamInputCaps = TeamInputCaps {
    existing_agents: 50,
    answers: 3,
    answer_chars: 2000,
    analysis_chars: 6000,
    manifests: TEAM_SIZE_MAX,
    scope: MAX_SCOPE,
    mission_chars: 2000,
};

/// `s.slice(0, n)` (compté en caractères ; l'original compte en unités UTF-16).
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn is_safe_rel_path(p: &str) -> bool {
    shared_or(|| shared_core::port::is_safe_rel_path(p.to_string()), true)
}

/// `sanitizeTeamInput`: untrusted renderer input → a bounded [`TeamPromptInput`] for
/// `repo_root` (the sender's bound floor repo, never the path the renderer sent).
pub fn sanitize_team_input(
    raw: &Value,
    repo_root: &str,
    default_model: Option<&str>,
    allowed_scope: Option<&HashSet<String>>,
) -> Option<TeamPromptInput> {
    let o = raw.as_object()?;
    let c = TEAM_INPUT_CAPS;
    let round = if o.get("round").and_then(Value::as_f64) == Some(2.0) {
        2
    } else {
        1
    };
    let existing_agents = match o.get("existingAgents") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?;
                Some(ExistingAgent {
                    name: cut(name, 80),
                    description: a
                        .get("description")
                        .and_then(Value::as_str)
                        .map(|d| cut(d, HIRE_LIMIT_DESCRIPTION)),
                })
            })
            .take(c.existing_agents)
            .collect(),
        _ => vec![],
    };
    let answers = match o.get("answers") {
        Some(Value::Array(list)) => Some(
            list.iter()
                .filter_map(|a| {
                    let q = a.get("question")?.as_str()?;
                    let r = a.get("answer")?.as_str()?;
                    Some(TeamAnswer {
                        question: cut(q, c.answer_chars),
                        answer: cut(r, c.answer_chars),
                    })
                })
                .take(c.answers)
                .collect(),
        ),
        _ => None,
    };
    let models = match o.get("models") {
        Some(Value::Object(m)) => {
            let mut out = BTreeMap::new();
            for p in HIRE_PROVIDERS {
                let Some(Value::Array(list)) = m.get(p) else {
                    continue;
                };
                let ids: Vec<String> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|m| MODEL_ID_RE.is_match(m))
                    .take(24)
                    .map(String::from)
                    .collect();
                if !ids.is_empty() {
                    out.insert(p.to_string(), ids);
                }
            }
            Some(out)
        }
        _ => None,
    };
    let scope_list: Vec<String> = match o.get("scope") {
        Some(Value::Array(list)) => {
            let mut uniq: Vec<String> = vec![];
            for p in list.iter().filter_map(Value::as_str) {
                if is_safe_rel_path(p)
                    && allowed_scope.is_none_or(|a| a.contains(p))
                    && !uniq.iter().any(|u| u == p)
                {
                    uniq.push(p.to_string());
                }
            }
            uniq.sort();
            uniq.truncate(c.scope);
            uniq
        }
        _ => vec![],
    };
    Some(TeamPromptInput {
        repo_root: repo_root.to_string(),
        existing_agents,
        round,
        models,
        scope: if scope_list.is_empty() {
            None
        } else {
            Some(scope_list)
        },
        analysis: o
            .get("analysis")
            .and_then(Value::as_str)
            .map(|a| cut(a, c.analysis_chars)),
        answers,
        mission: o
            .get("mission")
            .and_then(Value::as_str)
            .map(|m| cut(m, c.mission_chars))
            .filter(|m| !m.trim().is_empty()),
        default_model: default_model.map(String::from),
    })
}

/// `sanitizeAgentDraftInput`: untrusted renderer input → a bounded [`AgentDraftInput`];
/// the repo is the sender's bound floor (or `None`), never a path the renderer sent.
pub fn sanitize_agent_draft_input(
    raw: &Value,
    repo_root: Option<&str>,
    default_model: Option<&str>,
) -> Option<AgentDraftInput> {
    let o = raw.as_object()?;
    let request = cut(
        o.get("request")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim(),
        MAX_AGENT_REQUEST,
    );
    if request.is_empty() {
        return None;
    }
    let mut with_round: Map<String, Value> = o.clone();
    with_round.insert("round".into(), json!(1));
    let base = sanitize_team_input(
        &Value::Object(with_round),
        repo_root.unwrap_or(""),
        default_model,
        None,
    )?;
    Some(AgentDraftInput {
        repo_root: repo_root.map(String::from),
        request,
        existing_agents: base.existing_agents,
        models: base.models,
        default_model: default_model.map(String::from),
    })
}

pub fn hires_dir(home: &str, repo_root: &str) -> String {
    join(&[home, "hires", &repo_slug(repo_root)])
}

/// Latin letters with a diacritic → their base letter (Óin → Oin), so a dwarf's
/// name keeps a readable file name instead of losing its accented letters.
fn fold_accents(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ý' | 'ÿ' => 'y',
            'ç' => 'c',
            'Ç' => 'C',
            'ñ' => 'n',
            'Ñ' => 'N',
            other => other,
        })
        .collect()
}

fn name_slug(name: &str) -> String {
    let s = slug40(&fold_accents(name));
    if s.is_empty() { "agent".into() } else { s }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WriteHiresResult {
    pub written: Vec<String>,
    pub errors: Vec<String>,
    /// The validated manifests actually written, aligned with `written`.
    pub manifests: Vec<Value>,
}

/// `writeTeamHires`: each manifest (revalidated) as `<YYYY-MM-DD>-<slug>.json` strictly
/// under `<home>/hires/<repoSlug>/`; never overwrites an existing file.
pub fn write_team_hires(
    home: &str,
    repo_root: &str,
    input: &[Value],
    now: DateTime<Utc>,
) -> WriteHiresResult {
    let mut out = WriteHiresResult::default();
    let dir = hires_dir(home, repo_root);
    let day = now.format("%Y-%m-%d").to_string();
    for raw in input {
        let v = shared_or(
            || shared_core::port::validate_hire_manifest(raw.clone()),
            json!({ "ok": false, "errors": ["manifest validation unavailable"] }),
        );
        if v.get("ok") != Some(&Value::Bool(true)) {
            let nm = raw
                .get("name")
                .and_then(Value::as_str)
                .map(|n| cut(n, 40))
                .unwrap_or_else(|| "?".into());
            let errs: Vec<&str> = v
                .get("errors")
                .and_then(Value::as_array)
                .map(|e| e.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            out.errors.push(format!("{nm}: {}", errs.join("; ")));
            continue;
        }
        let Some(manifest) = v.get("manifest").filter(|m| !m.is_null()).cloned() else {
            out.errors.push("invalid manifest".into());
            continue;
        };
        let name = manifest
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let res = (|| -> Result<String, String> {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let base = format!("{day}-{}", name_slug(&name));
            let mut file = join(&[dir.as_str(), &format!("{base}.json")]);
            let mut n = 2;
            while Path::new(&file).exists() {
                file = join(&[dir.as_str(), &format!("{base}-{n}.json")]);
                n += 1;
            }
            let body = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n";
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)
                .map_err(|e| e.to_string())?;
            f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
            Ok(file)
        })();
        match res {
            Ok(file) => {
                out.written.push(file);
                out.manifests.push(manifest);
            }
            Err(e) => out.errors.push(format!("{name}: {e}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_util::{basename, dirname};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn input() -> TeamPromptInput {
        TeamPromptInput {
            repo_root: "/work/my-repo".into(),
            existing_agents: vec![],
            default_model: None,
            models: None,
            round: 1,
            analysis: None,
            answers: None,
            scope: None,
            mission: None,
        }
    }

    const SUMMARY_FMT: &str = "{\"teamSummary\": \"<résumé de l'équipe en une phrase, ≤ 300 caractères>\", \"agents\": [";

    #[test]
    fn mission_prompt_matches_ts_fixtures() {
        let input: Value =
            serde_json::from_str(include_str!("../../../test/fixtures/team-prompt-mission-input.json")).unwrap();
        let fixtures = [
            include_str!("../../../test/fixtures/team-prompt-mission-r1.txt"),
            include_str!("../../../test/fixtures/team-prompt-mission-r2.txt"),
        ];
        for (round, fixture) in [1, 2].into_iter().zip(fixtures) {
            let mut i = input.clone();
            i["round"] = round.into();
            assert_eq!(shared_core::port::build_team_prompt(i).unwrap(), fixture, "round {round}");
        }
    }

    #[test]
    fn mission_is_capped_and_blank_is_ignored() {
        let mut i = serde_json::json!({ "repoRoot": "/r", "existingAgents": [], "round": 1 });
        let plain = shared_core::port::build_team_prompt(i.clone()).unwrap();
        i["mission"] = "   ".into();
        assert_eq!(shared_core::port::build_team_prompt(i.clone()).unwrap(), plain);
        i["mission"] = "x".repeat(2500).into();
        let p = shared_core::port::build_team_prompt(i).unwrap();
        assert!(p.contains(&"x".repeat(2000)) && !p.contains(&"x".repeat(2001)));
    }

    #[test]
    fn no_mission_prompt_matches_noscope_fixture() {
        let input = serde_json::json!({
            "repoRoot": "/work/repo",
            "existingAgents": [{ "name": "Balin", "description": "QA" }],
            "defaultModel": "m1",
            "models": { "claude": ["a", "b"] },
            "analysis": "AN",
            "answers": [{ "question": "Q", "answer": "R" }],
        });
        let fixtures = [
            include_str!("../../../test/fixtures/team-prompt-noscope-r1.txt"),
            include_str!("../../../test/fixtures/team-prompt-noscope-r2.txt"),
        ];
        for (round, fixture) in [1, 2].into_iter().zip(fixtures) {
            let mut i = input.clone();
            i["round"] = round.into();
            let out = shared_core::port::build_team_prompt(i).unwrap().replace(SUMMARY_FMT, "{\"agents\": [");
            assert_eq!(out, fixture, "round {round}");
        }
    }

    #[tokio::test]
    async fn valid_first_answer_needs_no_retry() {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let text = json!({ "kind": "agents", "agents": [{ "manifest": { "spec": "ereboard/hire@1", "name": "Balin" }, "why": "x" }] }).to_string();
        let r = run_team_analysis(&input(), move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            let t = text.clone();
            async move {
                TeamRunResult {
                    ok: true,
                    text: Some(t),
                    error: None,
                }
            }
        })
        .await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(r, TeamResponse::Agents { .. }));
    }

    #[tokio::test]
    async fn invalid_json_is_retried_once() {
        let prompts = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let p2 = prompts.clone();
        let r = run_team_analysis(&input(), move |p| {
            p2.lock().push(p);
            async {
                TeamRunResult {
                    ok: true,
                    text: Some("not json at all".into()),
                    error: None,
                }
            }
        })
        .await;
        assert_eq!(prompts.lock().len(), 2);
        assert!(prompts.lock()[1].contains("Ta réponse précédente n'était pas un JSON valide"));
        assert!(matches!(r, TeamResponse::Error { .. }));
    }

    #[tokio::test]
    async fn json_prompt_retry_and_failed_run() {
        // run_json_prompt directly: no shared prompt needed for the run/retry loop.
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let r = run_json_prompt("p".into(), move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            async {
                TeamRunResult {
                    ok: false,
                    text: None,
                    error: Some("cancelled".into()),
                }
            }
        })
        .await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a failed run is not retried"
        );
        assert_eq!(r, TeamResponse::error("cancelled"));

        let prompts = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let p2 = prompts.clone();
        let r = run_json_prompt("p".into(), move |p| {
            p2.lock().push(p);
            async {
                TeamRunResult {
                    ok: true,
                    text: None,
                    error: None,
                }
            }
        })
        .await;
        assert_eq!(
            *prompts.lock(),
            vec!["p".to_string(), format!("p{RETRY_SUFFIX}")]
        );
        assert_eq!(r, TeamResponse::error("no response"));
    }

    #[test]
    fn team_response_wire_shape() {
        let r: TeamResponse = serde_json::from_value(json!({
            "kind": "agents", "agents": [{ "manifest": { "name": "A" }, "why": "w" }], "invalid": []
        }))
        .expect("de");
        let TeamResponse::Agents { agents, .. } = &r else {
            panic!("agents")
        };
        assert_eq!(agents[0].manifest["name"], "A");
        assert_eq!(
            serde_json::to_value(TeamResponse::error("x")).expect("ser"),
            json!({ "kind": "error", "error": "x" })
        );
    }

    fn tmp() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().expect("tempdir");
        let h = d.path().to_string_lossy().into_owned();
        (d, h)
    }

    fn m(name: &str) -> Value {
        json!({ "spec": "ereboard/hire@1", "name": name })
    }

    fn day() -> DateTime<Utc> {
        "2026-11-09T10:00:00Z".parse().expect("date")
    }

    #[test]
    fn write_team_hires_writes_without_overwriting() {
        let (_d, home) = tmp();
        let repo = "/work/my-repo";
        let r = write_team_hires(&home, repo, &[m("Balin"), m("Dwalin")], day());
        assert!(r.errors.is_empty());
        let mut names: Vec<String> = r.written.iter().map(|f| basename(f)).collect();
        names.sort();
        assert_eq!(
            names,
            vec!["2026-11-09-balin.json", "2026-11-09-dwalin.json"]
        );
        for f in &r.written {
            assert_eq!(dirname(f), hires_dir(&home, repo));
        }
        let r = write_team_hires(&home, "/work/r", &[m("Balin"), m("Balin")], day());
        let names: Vec<String> = r.written.iter().map(|f| basename(f)).collect();
        assert_eq!(
            names,
            vec!["2026-11-09-balin.json", "2026-11-09-balin-2.json"]
        );
        let again = write_team_hires(&home, "/work/r", &[m("Balin")], day());
        assert_eq!(basename(&again.written[0]), "2026-11-09-balin-3.json");
        let bad = json!({ "spec": "ereboard/hire@1", "name": "x".repeat(41) });
        let r = write_team_hires(&home, "/work/r", &[m("Balin"), bad, m("Dwalin")], day());
        assert_eq!(r.errors.len(), 1);
        let names: Vec<&str> = r
            .manifests
            .iter()
            .map(|x| x["name"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(names, vec!["Balin", "Dwalin"]);
        let r = write_team_hires(&home, "/work/r", &[m("../../evil/..")], day());
        assert_eq!(r.written.len(), 1);
        assert_eq!(dirname(&r.written[0]), hires_dir(&home, "/work/r"));
    }

    #[test]
    fn name_slug_cannot_escape() {
        assert_eq!(name_slug("../../evil/.."), "evil");
        assert_eq!(name_slug("..."), "agent");
        assert_eq!(name_slug("Balin"), "balin");
        assert_eq!(name_slug("Óin"), "oin");
        assert_eq!(name_slug("Glóin"), "gloin");
        assert_eq!(name_slug("Azaghâl"), "azaghal");
    }

    #[test]
    fn sanitize_caps_every_field() {
        assert_eq!(
            serde_json::to_value(TEAM_INPUT_CAPS).expect("ser"),
            json!({ "existingAgents": 50, "answers": 3, "answerChars": 2000, "analysisChars": 6000, "manifests": 12, "scope": 40, "missionChars": 2000 })
        );
        let agents: Vec<Value> = (0..60)
            .map(|i| json!({ "name": format!("n{i}"), "description": "d".repeat(500) }))
            .collect();
        let answers: Vec<Value> = (0..5)
            .map(|_| json!({ "question": "q".repeat(3000), "answer": "r".repeat(3000) }))
            .collect();
        let raw = json!({ "repoRoot": "/evil", "round": 2, "analysis": "a".repeat(7000), "existingAgents": agents, "answers": answers });
        let out = sanitize_team_input(&raw, "/bound", Some("model-x"), None).expect("out");
        assert_eq!(out.repo_root, "/bound");
        assert_eq!(out.round, 2);
        assert_eq!(out.default_model.as_deref(), Some("model-x"));
        assert_eq!(out.analysis.as_ref().map(|a| a.len()), Some(6000));
        assert_eq!(out.existing_agents.len(), 50);
        assert!(
            out.existing_agents[0]
                .description
                .as_ref()
                .is_some_and(|d| d.len() <= 200)
        );
        let answers = out.answers.expect("answers");
        assert_eq!(answers.len(), 3);
        for a in answers {
            assert_eq!(a.answer.len(), 2000);
            assert!(a.question.len() <= 2000);
        }
        assert_eq!(sanitize_team_input(&Value::Null, "/r", None, None), None);
        assert_eq!(sanitize_team_input(&json!("x"), "/r", None, None), None);
    }

    #[test]
    fn sanitize_keeps_a_mission_cut_to_cap() {
        let raw = json!({ "round": 1, "mission": "x".repeat(2500) });
        let out = sanitize_team_input(&raw, "/r", None, None).expect("out");
        assert_eq!(out.mission, Some("x".repeat(2000)));
    }

    #[test]
    fn sanitize_drops_non_string_or_blank_mission() {
        for m in [json!(42), json!("  ")] {
            let raw = json!({ "round": 1, "mission": m });
            let out = sanitize_team_input(&raw, "/r", None, None).expect("out");
            assert_eq!(out.mission, None);
        }
    }

    #[test]
    fn sanitize_models() {
        let mut claude: Vec<Value> = vec![json!("claude-opus-5-5"), json!("bad;rm -rf"), json!(42)];
        claude.extend((0..40).map(|_| json!("m")));
        let raw = json!({ "round": 1, "models": { "claude": claude, "custom": ["x"], "codex": "not-a-list" } });
        let out = sanitize_team_input(&raw, "/work/repo", None, None).expect("out");
        let models = out.models.expect("models");
        assert_eq!(models.keys().collect::<Vec<_>>(), vec!["claude"]);
        assert_eq!(models["claude"][0], "claude-opus-5-5");
        assert!(!models["claude"].contains(&"bad;rm -rf".to_string()));
        assert_eq!(models["claude"].len(), 24);
        assert_eq!(
            sanitize_team_input(&json!({ "round": 1 }), "/work/repo", None, None)
                .expect("o")
                .models,
            None
        );
    }

    #[test]
    fn sanitize_scope_allow_list_dedup_sort_cap() {
        let raw = json!({ "round": 1, "scope": ["packages/b", "packages/a", "packages/a", "zzz"] });
        let allowed: HashSet<String> = ["packages/a", "packages/b"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            sanitize_team_input(&raw, "/r", None, Some(&allowed))
                .expect("o")
                .scope,
            Some(vec!["packages/a".into(), "packages/b".into()])
        );
        assert_eq!(
            sanitize_team_input(&raw, "/r", None, None)
                .expect("o")
                .scope,
            Some(vec!["packages/a".into(), "packages/b".into(), "zzz".into()])
        );
        assert_eq!(
            sanitize_team_input(&json!({ "round": 1 }), "/r", None, None)
                .expect("o")
                .scope,
            None
        );
        let many: Vec<String> = (0..60).map(|i| format!("p/{i:02}")).collect();
        let set: HashSet<String> = many.iter().cloned().collect();
        let out =
            sanitize_team_input(&json!({ "scope": many }), "/r", None, Some(&set)).expect("o");
        assert_eq!(out.scope.map(|s| s.len()), Some(40));
    }

    #[test]
    fn sanitize_scope_drops_unsafe_paths() {
        let raw = json!({ "round": 1, "scope": ["packages/b", "../x"] });
        assert_eq!(
            sanitize_team_input(&raw, "/r", None, None)
                .expect("o")
                .scope,
            Some(vec!["packages/b".into()])
        );
    }

    #[test]
    fn sanitize_agent_draft() {
        assert_eq!(
            sanitize_agent_draft_input(&json!({ "request": "   " }), Some("/r"), None),
            None
        );
        let s = sanitize_agent_draft_input(
            &json!({ "request": "x".repeat(5000), "existingAgents": [{ "name": "Balin" }], "repoRoot": "/evil" }),
            None,
            None,
        )
        .expect("s");
        assert_eq!(s.request.len(), 2000);
        assert_eq!(s.repo_root, None);
        assert_eq!(
            s.existing_agents
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Balin"]
        );
        assert_eq!(
            serde_json::to_value(&s).expect("ser")["repoRoot"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn agent_draft_keeps_first_and_rejects_empty_or_questions() {
        let draft = AgentDraftInput {
            repo_root: Some("/r".into()),
            request: "qa".into(),
            existing_agents: vec![],
            default_model: None,
            models: None,
        };
        let reply = |t: &'static str| {
            move |_| async move {
                TeamRunResult {
                    ok: true,
                    text: Some(t.into()),
                    error: None,
                }
            }
        };
        let two = r#"{"agents":[{"spec":"ereboard/hire@1","name":"A","why":"w"},{"spec":"ereboard/hire@1","name":"B"}]}"#;
        let r = run_agent_draft(&draft, reply(two)).await;
        let TeamResponse::Agents { agents, .. } = r else {
            panic!("agents")
        };
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].manifest["name"], "A");
        assert!(matches!(
            run_agent_draft(&draft, reply(r#"{"agents": []}"#)).await,
            TeamResponse::Error { .. }
        ));
        assert!(matches!(
            run_agent_draft(&draft, reply(r#"{"analysis": "a", "questions": ["?"]}"#)).await,
            TeamResponse::Error { .. }
        ));
    }
}
