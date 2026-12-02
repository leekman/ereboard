//! Port of `src/main/workerLaunch.ts`: a god-hired worker's spawn request → executable +
//! argv, pure.
//!
//! API publique :
//! - `WorkerLaunch` { bin, args, command }
//! - `WorkerLaunchOpts` { request_command, request_provider, request_model,
//!   default_command, auto_mode }
//! - `build_worker_launch(opts) -> WorkerLaunch`

use serde::{Deserialize, Serialize};
use serde_json::Value;
use shared_core::port as sc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerLaunch {
    pub bin: String,
    pub args: Vec<String>,
    pub command: String,
}

/// The request fields are untyped in the original (`unknown`), hence `Value`.
#[derive(Debug, Clone, Default)]
pub struct WorkerLaunchOpts {
    pub request_command: Option<Value>,
    pub request_provider: Option<Value>,
    pub request_model: Option<Value>,
    pub default_command: Option<String>,
    pub auto_mode: bool,
}

fn trimmed_str(v: &Option<Value>) -> String {
    v.as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

pub fn build_worker_launch(opts: WorkerLaunchOpts) -> WorkerLaunch {
    let request_command = trimmed_str(&opts.request_command);
    let request_provider =
        sc::normalize_agent_provider(opts.request_provider.clone().unwrap_or(Value::Null))
            .unwrap_or(None);
    let fallback_command = opts
        .default_command
        .clone()
        .unwrap_or_else(|| "claude".into());
    let mut command = if !request_command.is_empty() {
        request_command
    } else if let Some(p) = &request_provider {
        sc::default_command_for_provider(p.clone(), Some(fallback_command.clone()))
            .unwrap_or(fallback_command)
    } else {
        fallback_command
    };
    let provider = sc::infer_agent_provider(
        Some(command.clone()),
        request_provider.clone().map(Value::String),
    )
    .unwrap_or_else(|_| "custom".into());
    let auto_flag = if opts.auto_mode {
        sc::auto_mode_flag_for_provider(provider.clone()).unwrap_or_default()
    } else {
        String::new()
    };
    if !auto_flag.is_empty() {
        let toks = sc::tokenize_command(command.clone()).unwrap_or_default();
        if !sc::has_auto_mode_stance(toks, provider).unwrap_or(false) {
            command.push(' ');
            command.push_str(&auto_flag);
        }
    }
    let tokens = sc::tokenize_command(command.clone()).unwrap_or_default();
    let bin = tokens
        .first()
        .filter(|t| !t.is_empty())
        .cloned()
        .unwrap_or_else(|| command.clone());
    let flags: Vec<String> = tokens.iter().skip(1).cloned().collect();
    let model = trimmed_str(&opts.request_model);
    let mut args = flags.clone();
    if !model.is_empty() && !flags.iter().any(|f| f == "--model") {
        args.push("--model".into());
        args.push(model);
    }
    WorkerLaunch { bin, args, command }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn launch(cmd: Option<&str>, auto: bool) -> WorkerLaunch {
        build_worker_launch(WorkerLaunchOpts {
            request_command: cmd.map(|c| json!(c)),
            auto_mode: auto,
            ..Default::default()
        })
    }

    #[test]
    #[ignore = "attend shared-core: tokenize_command, infer_agent_provider"]
    fn splits_command_line() {
        let l = launch(Some("claude"), false);
        assert_eq!(l.bin, "claude");
        assert!(l.args.is_empty());
        let l = launch(Some("claude --permission-mode plan --verbose"), false);
        assert_eq!(l.args, ["--permission-mode", "plan", "--verbose"]);
        let l = launch(Some("gemini --model \"Gemini 3.1 Pro (High)\""), false);
        assert_eq!(l.bin, "gemini");
        assert_eq!(l.args, ["--model", "Gemini 3.1 Pro (High)"]);
        let l = launch(Some("claude;rest"), false);
        assert_eq!(l.bin, "claude;rest");
        assert!(!crate::shell_env::is_safe_command_name(&l.bin));
    }

    #[test]
    #[ignore = "attend shared-core: tokenize_command, infer_agent_provider"]
    fn model_field() {
        let mk = |c: &str| WorkerLaunchOpts {
            request_command: Some(json!(c)),
            request_model: Some(json!("opus")),
            ..Default::default()
        };
        assert_eq!(build_worker_launch(mk("claude")).args, ["--model", "opus"]);
        assert_eq!(
            build_worker_launch(mk("claude --model sonnet")).args,
            ["--model", "sonnet"]
        );
    }

    #[test]
    #[ignore = "attend shared-core: auto_mode_flag_for_provider, has_auto_mode_stance"]
    fn auto_mode_flags() {
        let l = launch(Some("claude"), true);
        assert_eq!(l.args, ["--permission-mode", "bypassPermissions"]);
        assert!(l.command.contains("--permission-mode bypassPermissions"));
        assert_eq!(
            launch(Some("claude --permission-mode plan"), true).args,
            ["--permission-mode", "plan"]
        );
        assert!(launch(Some("claude"), false).args.is_empty());
        assert!(launch(Some("codex"), false).args.is_empty());
        assert_eq!(
            launch(Some("codex"), true).args,
            ["-a", "never", "-s", "workspace-write"]
        );
        assert_eq!(launch(Some("gemini"), true).args, ["--approval-mode=yolo"]);
        assert_eq!(
            launch(
                Some("codex --dangerously-bypass-approvals-and-sandbox"),
                true
            )
            .args,
            ["--dangerously-bypass-approvals-and-sandbox"]
        );
        assert!(launch(Some("opencode"), true).args.is_empty());
        assert!(launch(Some("my-own-tool"), true).args.is_empty());
        assert_eq!(
            launch(Some("codex --summarize"), true).args,
            ["--summarize", "-a", "never", "-s", "workspace-write"]
        );
    }

    #[test]
    #[ignore = "attend shared-core: normalize_agent_provider, default_command_for_provider"]
    fn provider_resolution() {
        let l = build_worker_launch(WorkerLaunchOpts {
            request_command: Some(json!("my-codex-wrapper")),
            request_provider: Some(json!("codex")),
            auto_mode: true,
            ..Default::default()
        });
        assert_eq!(l.bin, "my-codex-wrapper");
        assert_eq!(l.args, ["-a", "never", "-s", "workspace-write"]);
        let p = |prov: Value, def: &str, auto: bool| {
            build_worker_launch(WorkerLaunchOpts {
                request_provider: Some(prov),
                default_command: Some(def.into()),
                auto_mode: auto,
                ..Default::default()
            })
        };
        let l = p(json!("codex"), "claude", true);
        assert_eq!(l.bin, "codex");
        assert_eq!(l.args, ["-a", "never", "-s", "workspace-write"]);
        let l = p(json!("opencode"), "claude", true);
        assert_eq!(l.bin, "opencode");
        assert!(l.args.is_empty());
        let l = p(json!("custom"), "company-agent", true);
        assert_eq!(l.bin, "company-agent");
        assert!(l.args.is_empty());
        assert_eq!(p(Value::Null, "opencode", false).bin, "opencode");
        assert_eq!(p(Value::Null, "codex --full-auto", false).bin, "codex");
        assert_eq!(launch(None, false).bin, "claude");
    }
}
