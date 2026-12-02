//! Port of `src/main/cliInstall.ts`: the missing-engine-CLI install ladder.
//!
//! API publique :
//! - `ProviderInstallInfo` (miroir de `src/shared/agentProvider.ts`)
//! - `InstallRungKind`, `InstallRung`
//! - `choose_install_rung(info, npm_available, node_installer) -> InstallRung`
//! - `build_missing_cli_script(bin, provider, npm_available, platform, node_installer)`

use crate::node_install::{NodeInstaller, build_node_install_script};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// miroir de `ProviderInstallInfo` (src/shared/agentProvider.ts)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstallInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_command: Option<String>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallRungKind {
    Npm,
    NodeThenNpm,
    Native,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRung {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub kind: InstallRungKind,
    pub node_missing: bool,
}

/// Pick which rung of the install ladder to run, given what this machine has.
pub fn choose_install_rung(
    info: &ProviderInstallInfo,
    npm_available: bool,
    node_installer: Option<&NodeInstaller>,
) -> InstallRung {
    let rung = |command: Option<String>, kind, node_missing| InstallRung {
        command,
        kind,
        node_missing,
    };
    if let Some(c) = info.command.as_ref().filter(|c| !c.is_empty()) {
        if npm_available {
            return rung(Some(c.clone()), InstallRungKind::Npm, false);
        }
        if node_installer.is_some() {
            return rung(Some(c.clone()), InstallRungKind::NodeThenNpm, true);
        }
    }
    if let Some(n) = info.native_command.as_ref().filter(|c| !c.is_empty()) {
        return rung(Some(n.clone()), InstallRungKind::Native, !npm_available);
    }
    rung(None, InstallRungKind::Manual, !npm_available)
}

static UNSAFE_BIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^A-Za-z0-9._-]").expect("static regex"));

fn install_info(provider: &str, platform: &str) -> ProviderInstallInfo {
    shared_core::port::install_info_for_provider(provider.to_string(), Some(platform.to_string()))
        .ok()
        .map(|mut v| {
            // shared-core encodes JS `undefined` fields as `{"$undefined":true}`: drop them.
            if let Some(o) = v.as_object_mut() {
                o.retain(|_, f| !shared_core::js::is_undefined(f));
            }
            v
        })
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// The script run IN PLACE of a missing engine CLI: a banner, then the runnable rung
/// (visibly), or a manual instruction only. `platform` is Node's `process.platform`.
pub fn build_missing_cli_script(
    bin: &str,
    provider: &str,
    npm_available: bool,
    platform: &str,
    node_installer: Option<&NodeInstaller>,
) -> String {
    let info = install_info(provider, platform);
    build_missing_cli_script_with(
        &info,
        bin,
        provider,
        npm_available,
        platform,
        node_installer,
    )
}

fn build_missing_cli_script_with(
    info: &ProviderInstallInfo,
    bin: &str,
    provider: &str,
    npm_available: bool,
    platform: &str,
    node_installer: Option<&NodeInstaller>,
) -> String {
    let src = if bin.is_empty() { provider } else { bin };
    let mut safe_bin = UNSAFE_BIN.replace_all(src, "").into_owned();
    if safe_bin.is_empty() {
        safe_bin = provider.to_string();
    }
    let rung = choose_install_rung(info, npm_available, node_installer);
    let node_steps = match (rung.kind, node_installer) {
        (InstallRungKind::NodeThenNpm, Some(ni)) => {
            Some((ni, build_node_install_script(ni, platform)))
        }
        _ => None,
    };
    let cmd = rung.command.clone();
    let label = &info.label;
    let docs = info.docs_url.clone().filter(|d| !d.is_empty());
    let rule = "------------------------------------------------------------";

    if platform == "win32" {
        let mut parts: Vec<String> = vec![
            "echo.".into(),
            format!("echo {rule}"),
            format!("echo   Engine CLI not found:  {safe_bin}"),
            "echo.".into(),
        ];
        if let Some((ni, steps)) = &node_steps {
            parts.push("echo   Node.js is not installed on this machine, so the usual npm".into());
            parts.push(format!(
                "echo   installer cannot run yet. Installing Node {} ^(+ npm^) first,",
                ni.version
            ));
            parts.push("echo   straight from nodejs.org, checksum-verified.".into());
            parts.push("echo.".into());
            parts.extend(steps.iter().cloned());
            parts.push("echo.".into());
        } else if rung.node_missing {
            parts.push("echo   Node.js is not installed on this machine, so the usual".into());
            parts.push("echo   npm installer cannot run here.".into());
            parts.push("echo.".into());
        }
        if let Some(cmd) = &cmd {
            if rung.kind == InstallRungKind::Native {
                parts.push(format!(
                    "echo   Using the self-contained {label} installer instead ^(no Node needed^):"
                ));
            } else {
                parts.push(format!(
                    "echo   Installing the {label} CLI now so you can watch:"
                ));
            }
            parts.extend([
                "echo.".into(),
                format!("echo     {cmd}"),
                format!("echo {rule}"),
                "echo.".into(),
                cmd.clone(),
                "echo.".into(),
                "echo   [done] If it succeeded, the agent launches automatically.".into(),
                "echo   If it failed, run the command above manually, then restart the agent."
                    .into(),
            ]);
        } else {
            if rung.node_missing {
                parts.push(format!(
                    "echo   Install Node.js ^(nodejs.org^), then the {label} CLI:"
                ));
                parts.push(format!(
                    "echo     {}",
                    info.command.clone().unwrap_or_default()
                ));
                parts.push(
                    "echo   …or install the CLI by whatever method its docs recommend.".into(),
                );
            } else {
                parts.push(format!(
                    "echo   No bundled installer for the {label} provider."
                ));
                parts.push(
                    "echo   Install it manually, then restart the agent to launch it.".into(),
                );
            }
            if let Some(d) = &docs {
                parts.push(format!("echo   Docs: {d}"));
            }
            parts.push(format!("echo {rule}"));
        }
        return parts.join(" & ");
    }

    let mut lines: Vec<String> = vec![
        "echo ''".into(),
        format!("echo '{rule}'"),
        format!("echo '  Engine CLI not found:  {safe_bin}'"),
        "echo ''".into(),
    ];
    if let Some((ni, steps)) = &node_steps {
        lines.push("echo '  Node.js is not installed on this machine, so the usual npm'".into());
        lines.push(format!(
            "echo '  installer cannot run yet. Installing Node {} (+ npm) first,'",
            ni.version
        ));
        lines.push("echo '  straight from nodejs.org, checksum-verified.'".into());
        lines.push("echo ''".into());
        lines.extend(steps.iter().cloned());
        lines.push("echo ''".into());
    } else if rung.node_missing {
        lines.push("echo '  Node.js is not installed on this machine, so the usual npm'".into());
        lines.push("echo '  installer cannot run here.'".into());
        lines.push("echo ''".into());
    }
    if let Some(cmd) = &cmd {
        if rung.kind == InstallRungKind::Native {
            lines.push(format!(
                "echo '  Using the self-contained {label} installer instead (no Node needed) —'"
            ));
            lines.push(
                "echo '  finish any sign-in it prompts for, then come back to this terminal.'"
                    .into(),
            );
        } else {
            lines.push(format!(
                "echo '  Installing the {label} CLI now so you can watch — finish any'"
            ));
            lines.push("echo '  sign-in it prompts for, then come back to this terminal.'".into());
        }
        lines.extend([
            "echo ''".into(),
            format!("echo '    {cmd}'"),
            format!("echo '{rule}'"),
            "echo ''".into(),
            cmd.clone(),
            "__clirc=$?".into(),
            "echo ''".into(),
            "if [ $__clirc -eq 0 ]; then".into(),
            "  echo '  [done] Installed — launching the agent…'".into(),
            "else".into(),
            "  echo \"  [x] Install exited with code $__clirc — finish it manually:\"".into(),
            format!("  echo '    {cmd}'"),
        ]);
        if let Some(d) = &docs {
            lines.push(format!("  echo '    Docs: {d}'"));
        }
        lines.push("  echo '  Then restart the agent to launch it.'".into());
        lines.push("fi".into());
    } else if rung.node_missing {
        lines.push(format!(
            "echo '  Install Node.js (nodejs.org), then the {label} CLI:'"
        ));
        if let Some(c) = info.command.as_ref().filter(|c| !c.is_empty()) {
            lines.push(format!("echo '    {c}'"));
        }
        lines.push("echo '  …or install the CLI by whatever method its docs recommend.'".into());
        if let Some(d) = &docs {
            lines.push(format!("echo '  Docs: {d}'"));
        }
        lines.push(format!("echo '{rule}'"));
    } else {
        lines.push(format!(
            "echo '  No bundled installer for the {label} provider.'"
        ));
        lines.push("echo '  Install it manually, then restart the agent to launch it.'".into());
        if let Some(d) = &docs {
            lines.push(format!("echo '  Docs: {d}'"));
        }
        lines.push(format!("echo '{rule}'"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node_install::tests::{installer, sha, win_installer};

    // The real `installInfoForProvider` data, as the original tests use.
    fn claude_info(platform: &str) -> ProviderInstallInfo {
        install_info("claude", platform)
    }
    fn codex_info() -> ProviderInstallInfo {
        install_info("codex", "darwin")
    }
    fn script(
        info: &ProviderInstallInfo,
        bin: &str,
        npm: bool,
        platform: &str,
        ni: Option<&NodeInstaller>,
    ) -> String {
        build_missing_cli_script_with(info, bin, "claude", npm, platform, ni)
    }

    #[test]
    fn usable_npm_untouched() {
        let info = ProviderInstallInfo {
            command: Some("npm install -g x".into()),
            native_command: Some("curl x | bash".into()),
            label: "X".into(),
            docs_url: None,
        };
        let r = choose_install_rung(&info, true, Some(&installer()));
        assert_eq!(r.kind, InstallRungKind::Npm);
        assert!(!r.node_missing);
        let s = script(
            &claude_info("darwin"),
            "claude",
            true,
            "darwin",
            Some(&installer()),
        );
        assert!(!s.contains("nodejs.org"));
        assert!(!s.contains("sudo"));
        assert!(
            s.split('\n')
                .any(|l| l == "npm install -g @anthropic-ai/claude-code")
        );
        assert!(!s.contains("Node.js is not installed"));
    }

    #[test]
    fn node_then_npm_above_native() {
        let info = claude_info("darwin");
        let r = choose_install_rung(&info, false, Some(&installer()));
        assert_eq!(r.kind, InstallRungKind::NodeThenNpm);
        assert_eq!(r.command, info.command);
        assert!(r.node_missing);
    }

    #[test]
    fn node_then_npm_order() {
        let s = script(
            &claude_info("darwin"),
            "claude",
            false,
            "darwin",
            Some(&installer()),
        );
        let node_at = s.find("sudo installer -pkg").unwrap();
        let cli_at = s.rfind("npm install -g").unwrap();
        assert!(cli_at > node_at);
        assert!(s.contains("Installing Node v24.19.0 (+ npm) first"));
        let m = s
            .split('\n')
            .find(|l| l.contains("CHECKSUM MISMATCH"))
            .unwrap();
        assert!(m.contains("exit 1"));
        assert!(s.contains(&sha()));
    }

    #[test]
    fn fallbacks_without_installer() {
        let info = claude_info("linux");
        assert_eq!(
            choose_install_rung(&info, false, None).kind,
            InstallRungKind::Native
        );
        let native = choose_install_rung(&info, false, None);
        assert!(native.node_missing);
        assert!(!native.command.unwrap().contains("npm"));
        let manual = choose_install_rung(&codex_info(), false, None);
        assert_eq!(manual.kind, InstallRungKind::Manual);
        assert_eq!(manual.command, None);
        let s = script(&codex_info(), "codex", false, "darwin", None);
        let re = Regex::new(r"^(echo |if |fi$|else$)").unwrap();
        for l in s.split('\n') {
            let t = l.trim();
            if !t.is_empty() {
                assert!(re.is_match(t), "manual rung EXECUTED: {t}");
            }
        }
        assert!(s.contains("Node.js is not installed"));
        assert!(s.contains("nodejs.org"));
        assert!(s.contains("Docs: https"));
    }

    #[test]
    fn native_only_engine() {
        let info = ProviderInstallInfo {
            label: "Native only".into(),
            native_command: Some("curl https://example.test/install -fsS | bash".into()),
            ..Default::default()
        };
        assert_eq!(
            choose_install_rung(&info, true, None).kind,
            InstallRungKind::Native
        );
        let r = choose_install_rung(&info, false, None);
        assert_eq!(r.kind, InstallRungKind::Native);
        assert!(r.command.unwrap().contains("example.test/install"));
    }

    #[test]
    fn native_rung_runs() {
        let info = claude_info("linux");
        let s = script(&info, "claude", false, "linux", None);
        assert!(s.contains("no Node needed"));
        assert!(
            s.split('\n')
                .any(|l| Some(l) == info.native_command.as_deref())
        );
    }

    #[test]
    fn windows_single_quote_free_line() {
        for info in [claude_info("win32"), codex_info()] {
            for npm in [true, false] {
                let out = script(&info, "x", npm, "win32", None);
                assert!(!out.contains('"'));
                assert!(!out.contains('\n'));
            }
        }
        assert!(
            script(&claude_info("win32"), "claude", false, "win32", None).contains("powershell")
        );
        let s = script(
            &claude_info("win32"),
            "claude",
            false,
            "win32",
            Some(&win_installer()),
        );
        assert!(!s.contains('\n'));
        assert!(!s.contains('"'));
        assert!(s.find("msiexec").unwrap() < s.rfind("npm install -g").unwrap());
        assert!(s.contains("set PATH=%ProgramFiles%\\nodejs;%PATH%"));
    }

    #[test]
    fn hostile_bin_sanitized() {
        let info = claude_info("linux");
        let out: Vec<String> = script(&info, "claude", true, "linux", None)
            .split('\n')
            .map(String::from)
            .collect();
        let evil: Vec<String> = script(&info, "x'; rm -rf /; echo '", true, "linux", None)
            .split('\n')
            .map(String::from)
            .collect();
        assert_eq!(evil.len(), out.len());
        assert!(evil.iter().any(|l| l.contains("xrm-rf")));
        assert!(!evil.iter().any(|l| l.contains("rm -rf /")));
    }

    #[test]
    fn real_provider_infos() {
        for p in ["claude", "codex", "gemini", "opencode"] {
            let info = install_info(p, "linux");
            let r = choose_install_rung(&info, true, None);
            assert_eq!(r.kind, InstallRungKind::Npm, "{p}");
            assert_eq!(r.command, info.command);
            assert!(!r.node_missing, "{p}");
        }
        assert_eq!(install_info("codex", "linux").native_command, None);
        let native = choose_install_rung(&install_info("claude", "darwin"), false, None);
        assert_eq!(native.kind, InstallRungKind::Native);
        assert!(native.node_missing);
        assert!(
            !Regex::new(r"\bnpm\b")
                .unwrap()
                .is_match(native.command.as_deref().unwrap())
        );
    }

    // cli-install-ladder: on linux, every executable line of the no-node script is an echo.
    #[test]
    fn no_node_script_only_echoes() {
        let out = build_missing_cli_script("codex", "codex", false, "linux", None);
        let executable: Vec<&str> = out
            .split('\n')
            .filter(|l| !l.trim().is_empty() && !l.trim().starts_with("echo"))
            .collect();
        assert!(executable.is_empty(), "{executable:?}");
        let native = install_info("claude", "linux").native_command.unwrap();
        let claude = build_missing_cli_script("claude", "claude", false, "linux", None);
        assert!(claude.split('\n').any(|l| l == native));
    }

    // node-install: a usable npm never gets a Node install, for every real provider.
    #[test]
    fn usable_npm_untouched_for_every_provider() {
        for p in ["claude", "codex", "opencode", "gemini"] {
            let s = build_missing_cli_script(p, p, true, "darwin", Some(&installer()));
            assert!(!s.contains("nodejs.org"), "{p}");
            assert!(!s.contains("sudo"), "{p}");
        }
        for p in ["claude", "codex"] {
            for npm in [true, false] {
                let out = build_missing_cli_script(p, p, npm, "win32", None);
                assert!(!out.contains('"') && !out.contains('\n'), "{p}/{npm}");
            }
        }
    }
}
