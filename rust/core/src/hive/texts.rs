//! Agent-facing text: the injected system prompt, identity.md, the generated hive docs and
//! the shims written into the hive, plus the `src/shared` constants they embed (mirrors).
//!
//! Prompts started as byte-exact copies of the TypeScript output; `tests/golden.rs` checks them
//! against `golden.json`. The TypeScript is gone, so the Rust is now the source of truth:
//! regenerate the prompt fixtures with `EREBOARD_GOLDEN_UPDATE=1` (see `tests/golden.rs`).

use super::types::{AgentMeta, RuntimeInfo};
use crate::path_util::join;
use crate::project_info::project_block;

// ─── Mirrors of src/shared constants ────────────────────────────────────────

// miroir de src/shared/hiveNudge.ts
pub const INBOX_NUDGE_PROTOCOL: &str = "When you receive a line starting with \"📬 inbox\", it means new hive mail: read your inbox, act on everything still pending there, and move handled files to inbox/.done/. Your inbox directory is authoritative; listed ids are hints, and an id already in inbox/.done/ was handled earlier. Act autonomously; only message god if you genuinely need a decision.";

// miroir de src/shared/hiveNudge.ts
pub const GOD_INBOX_REPORT: &str = "When you process inbox mail, never echo or paste the messages you received. Finish with a short report for the human, in French, 1 to 3 lines: who said what in substance, and what you decided, dispatched or followed up.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdKind {
    Slash,
    Cli,
}

impl CmdKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CmdKind::Slash => "slash",
            CmdKind::Cli => "cli",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Cmd {
    pub cmd: &'static str,
    pub kind: CmdKind,
    pub desc: &'static str,
    pub usage: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct CmdGroup {
    pub title: &'static str,
    pub items: &'static [Cmd],
}

const fn s(cmd: &'static str, desc: &'static str, usage: Option<&'static str>) -> Cmd {
    Cmd {
        cmd,
        kind: CmdKind::Slash,
        desc,
        usage,
    }
}
const fn c(cmd: &'static str, desc: &'static str, usage: Option<&'static str>) -> Cmd {
    Cmd {
        cmd,
        kind: CmdKind::Cli,
        desc,
        usage,
    }
}

// miroir de src/shared/claudeCommands.ts
pub const COMMAND_GROUPS: &[CmdGroup] = &[
    CmdGroup {
        title: "SESSION",
        items: &[
            s(
                "/clear",
                "Start a fresh conversation and reclaim the full context window. The old one stays in /resume.",
                None,
            ),
            s(
                "/resume",
                "Pick or search a past session to continue.",
                Some("/resume auth refactor"),
            ),
            s(
                "/rewind",
                "Roll code AND conversation back to an earlier checkpoint.",
                None,
            ),
            s(
                "/compact",
                "Summarize the conversation so far to free context without losing the thread.",
                Some("/compact keep the auth decisions"),
            ),
            c(
                "claude -c",
                "Continue the most recent session in this directory.",
                None,
            ),
            c(
                "claude -r",
                "Resume — pick or search a past session.",
                Some("claude -r auth"),
            ),
            c(
                "claude --fork-session",
                "When resuming, branch into a new session id instead of reusing the original.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "CONTEXT & MEMORY",
        items: &[
            s(
                "/context",
                "Visualize what is filling the context window, with optimization hints.",
                None,
            ),
            s(
                "/memory",
                "Open the project & user CLAUDE.md memory files for editing.",
                None,
            ),
            s(
                "/init",
                "Scan the repo and generate a CLAUDE.md capturing its conventions.",
                None,
            ),
            s(
                "# ",
                "Quick memory: start a line with # to append a durable note to memory.",
                Some("# always run prettier before committing"),
            ),
            c(
                "claude --add-dir ../other-repo",
                "Grant the session read/write access to an extra directory.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "MODELS & EFFORT",
        items: &[
            s(
                "/model",
                "Switch the model for this session (saved as default); arrows tune effort.",
                Some("/model opus"),
            ),
            s(
                "/effort",
                "Set reasoning effort: low / medium / high / xhigh / max.",
                Some("/effort high"),
            ),
            s(
                "/fast",
                "Toggle fast mode — Opus with faster output, no model downgrade.",
                None,
            ),
            c(
                "claude --model claude-sonnet-4-6[1m]",
                "Launch on a specific model. The [1m] suffix selects the 1M-token window (Fili).",
                None,
            ),
            c(
                "claude --fallback-model sonnet",
                "Auto-fall back to another model when the primary is unavailable.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "PLAN & EXECUTE",
        items: &[
            s(
                "/plan",
                "Enter plan mode — design the change before any edits.",
                Some("/plan refactor the auth module"),
            ),
            s(
                "/goal",
                "Set a goal condition; Claude keeps working across turns until it is met.",
                Some("/goal all tests pass"),
            ),
            s(
                "/batch",
                "Decompose a large change into parallel units in git worktrees.",
                Some("/batch migrate components to v2"),
            ),
            s(
                "/diff",
                "Open the interactive diff viewer for the current changes.",
                None,
            ),
            s(
                "/run",
                "Launch and drive the project app to see a change actually working.",
                None,
            ),
            s(
                "/verify",
                "Build, run, and observe to confirm a change does what it should.",
                None,
            ),
            c(
                "claude --worktree feat/x",
                "Start the session in an isolated git worktree.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "REVIEW & GIT",
        items: &[
            s(
                "/code-review",
                "Hunt correctness bugs in the diff. --fix applies them, --comment posts inline; \"ultra\" runs a cloud deep review.",
                Some("/code-review high --fix"),
            ),
            s(
                "/simplify",
                "Cleanup-only pass over changed code (reuse/simplify) — no bug hunt.",
                None,
            ),
            s(
                "/review",
                "Review a pull request in this session.",
                Some("/review 123"),
            ),
            s(
                "/security-review",
                "Scan pending changes for security vulnerabilities.",
                None,
            ),
            s(
                "/ultrareview",
                "Multi-agent cloud review of the current branch / a PR.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "SUBAGENTS & BACKGROUND",
        items: &[
            c(
                "claude agents",
                "Open the agent view across your live + background Claude sessions.",
                None,
            ),
            c(
                "claude agents --json",
                "Print live sessions as JSON — scriptable fleet status.",
                None,
            ),
            s(
                "/agents",
                "Create and manage custom subagents for delegated work.",
                None,
            ),
            s(
                "/fork",
                "Spawn a background subagent that inherits the full conversation.",
                Some("/fork implement the perf fix"),
            ),
            s(
                "/background",
                "Detach the current session so it keeps running in the background.",
                None,
            ),
            s(
                "/tasks",
                "View and manage everything running in the background.",
                None,
            ),
            s(
                "/stop",
                "Stop the current background session (when attached).",
                None,
            ),
            c(
                "claude --agent reviewer",
                "Start the session using a specific agent configuration.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "TOOLS & PERMISSIONS",
        items: &[
            s(
                "/permissions",
                "View and edit which tools are allowed / asked / denied.",
                None,
            ),
            s(
                "/hooks",
                "View the configured lifecycle hooks (PreToolUse, Stop, etc.).",
                None,
            ),
            c(
                "claude --permission-mode bypassPermissions",
                "Run without per-tool approval prompts (this is what \"auto mode\" uses).",
                None,
            ),
            c(
                "claude --allowedTools \"Bash(git *) Edit Read\"",
                "Pre-allow specific tools so they never prompt.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "MCP & PLUGINS",
        items: &[
            s(
                "/mcp",
                "List/manage connected MCP servers and authenticate (OAuth).",
                None,
            ),
            s(
                "/plugin",
                "Manage plugins (list, install, enable, disable).",
                None,
            ),
            c(
                "claude mcp list",
                "List configured MCP servers and their health.",
                None,
            ),
            c(
                "claude mcp add <name> <command>",
                "Register a new MCP server (stdio or HTTP).",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "USAGE & COST",
        items: &[
            s(
                "/usage",
                "Session cost, plan limits, and a breakdown by skill / subagent / MCP.",
                None,
            ),
            s(
                "/status",
                "Account, active model, version, and connection status.",
                None,
            ),
            c(
                "claude -p \"...\" --max-budget-usd 5",
                "Cap the dollar spend for a headless run.",
                None,
            ),
            c(
                "claude --max-turns 20",
                "Limit agentic turns (a coarse runaway guard).",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "AUTOMATION (HEADLESS)",
        items: &[
            c(
                "claude -p \"your prompt\"",
                "Print mode: run one prompt non-interactively and exit.",
                Some("cat log | claude -p \"summarize\""),
            ),
            c(
                "claude -p \"...\" --output-format json",
                "Headless with structured JSON (result, usage, cost).",
                None,
            ),
            c(
                "claude -p \"...\" --output-format stream-json",
                "Streaming JSON events for live consumption.",
                None,
            ),
            c(
                "claude -p \"...\" --json-schema <schema>",
                "Force the headless result to match a JSON Schema.",
                None,
            ),
            c(
                "claude --append-system-prompt \"...\"",
                "Append extra instructions to the default system prompt.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "CONFIG",
        items: &[
            s(
                "/config",
                "Open Settings: theme, model, output style, preferences.",
                None,
            ),
            s(
                "/theme",
                "Change the color theme (auto / light / dark / colorblind / custom).",
                None,
            ),
            s(
                "/statusline",
                "Configure the Claude Code status line.",
                None,
            ),
        ],
    },
    CmdGroup {
        title: "HELP & DIAGNOSTICS",
        items: &[
            s("/help", "List every available slash command.", None),
            s(
                "/doctor",
                "Diagnose installation / health issues (press f to auto-fix).",
                None,
            ),
            s(
                "/debug",
                "Enable debug logging and troubleshoot the current session.",
                None,
            ),
            s(
                "/release-notes",
                "Browse the Claude Code changelog by version.",
                None,
            ),
            s(
                "/remote-control",
                "Expose this session for control from claude.ai / your phone.",
                None,
            ),
        ],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTier {
    SafeReadonly,
    Write,
    Secret,
}

#[derive(Debug, Clone, Copy)]
pub struct McpCatalogEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    /// Required env, in declaration order (present only on write/secret entries).
    pub env: Option<&'static [(&'static str, &'static str)]>,
    pub tier: McpTier,
    pub default_enabled: bool,
}

// miroir de src/shared/mcpCatalog.ts
pub const MCP_CATALOG: &[McpCatalogEntry] = &[
    McpCatalogEntry {
        id: "sequential-thinking",
        label: "Sequential Thinking",
        description: "Structured step-by-step reasoning scratchpad. No I/O, no secrets.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-sequential-thinking"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "time",
        label: "Time",
        description: "Current time and timezone conversions.",
        command: "uvx",
        args: &["mcp-server-time"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "fetch",
        label: "Fetch",
        description: "Fetch a URL and return its content as markdown (read-only HTTP GET).",
        command: "uvx",
        args: &["mcp-server-fetch"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "context7",
        label: "Context7 Docs",
        description: "Up-to-date library/framework documentation lookups.",
        command: "npx",
        args: &["-y", "@upstash/context7-mcp"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "filesystem",
        label: "Filesystem (cwd)",
        description: "Read/edit files within the agent workspace only (scoped to cwd at spawn).",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-filesystem", "<cwd>"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "git",
        label: "Git (cwd)",
        description: "Inspect git status/log/diff for the workspace repo (scoped to cwd at spawn).",
        command: "uvx",
        args: &["mcp-server-git", "--repository", "<cwd>"],
        env: None,
        tier: McpTier::SafeReadonly,
        default_enabled: true,
    },
    McpCatalogEntry {
        id: "github-token",
        label: "GitHub",
        description: "Read/write GitHub issues, PRs, and repos. Requires a personal access token.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-github"],
        env: Some(&[("GITHUB_PERSONAL_ACCESS_TOKEN", "")]),
        tier: McpTier::Secret,
        default_enabled: false,
    },
    McpCatalogEntry {
        id: "db",
        label: "Database",
        description: "Query a SQL database. Requires a connection string.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-postgres"],
        env: Some(&[("DATABASE_URL", "")]),
        tier: McpTier::Secret,
        default_enabled: false,
    },
    McpCatalogEntry {
        id: "email-calendar",
        label: "Email & Calendar",
        description: "Read/send mail and read/write calendar events. Requires account credentials.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-gsuite"],
        env: Some(&[("GOOGLE_OAUTH_TOKEN", "")]),
        tier: McpTier::Secret,
        default_enabled: false,
    },
    McpCatalogEntry {
        id: "search-with-key",
        label: "Web Search",
        description: "Keyed web search. Requires a search-provider API key.",
        command: "npx",
        args: &["-y", "@modelcontextprotocol/server-brave-search"],
        env: Some(&[("BRAVE_API_KEY", "")]),
        tier: McpTier::Secret,
        default_enabled: false,
    },
];

// ─── Generated hive docs ────────────────────────────────────────────────────

pub(super) const GENERATED_DOC_NOTICE: &str = "<!-- Generated and managed by Ereboard. Local edits may be replaced during hive bootstrap. -->";

/// `<hive>/PROTOCOL.md`, byte-identical to the template literal of hive.ts.
pub(super) const PROTOCOL_MD: &str = include_str!("assets/PROTOCOL.md");

/// `renderCommandsMd`: the command reference, rendered from `COMMAND_GROUPS`.
pub(super) fn render_commands_md() -> String {
    let mut lines: Vec<String> = vec![
        GENERATED_DOC_NOTICE.into(),
        String::new(),
        "# Claude Code commands".into(),
        String::new(),
        "Reference of the Claude Code commands available to you. Two kinds:".into(),
        "- **slash** commands act ONLY on your own session — you CANNOT run them on another agent's terminal.".into(),
        "- **cli** commands run in your shell (Bash) and can target the fleet, spawn, or query.".into(),
        String::new(),
        "To MONITOR the other agents in this hive, read `fleet.json` in the hive root (live per-agent status, last activity, inbox backlog) plus `registry.json` — `claude agents` does NOT list your hive siblings. Use `claude -p \"...\" --output-format json` for a one-off headless query.".into(),
        String::new(),
    ];
    for g in COMMAND_GROUPS {
        lines.push(format!("## {}", g.title));
        lines.push(String::new());
        for it in g.items {
            let usage = it.usage.map(|u| format!(" e.g. `{u}`")).unwrap_or_default();
            lines.push(format!(
                "- `{}` _({})_ — {}{usage}",
                it.cmd.trim(),
                it.kind.as_str(),
                it.desc
            ));
        }
        lines.push(String::new());
    }
    lines.join("\n")
}

/// `GENERATED_HIVE_DOCS`: (filename, contents).
pub(super) fn generated_hive_docs() -> [(&'static str, String); 2] {
    [
        ("PROTOCOL.md", PROTOCOL_MD.to_string()),
        ("COMMANDS.md", render_commands_md()),
    ]
}

// ─── Shims written into the hive ────────────────────────────────────────────

/// `<hive>/bin/cth-hook.cjs`: pipe from a hook to the hive socket.
pub(super) const HOOK_SHIM: &str = include_str!("assets/cth-hook.cjs");
/// `<agent>/.opencode/plugin{,s}/hive-bridge.js`.
pub(super) const OPENCODE_PLUGIN: &str = include_str!("assets/hive-bridge.js");
/// `<agent>/.gemini-hive/gemini-hook.cjs`.
pub(super) const GEMINI_HOOK_SHIM: &str = include_str!("assets/gemini-hook.cjs");

// ─── identity.md ────────────────────────────────────────────────────────────

/// `identityText`. `cwd` is printed as the original would print it (`undefined` when absent).
pub(super) fn identity_text(meta: &AgentMeta) -> String {
    let caps = meta.capabilities.as_deref().unwrap_or(&[]).join(", ");
    let caps = if caps.is_empty() {
        "—".to_string()
    } else {
        caps
    };
    let role = match &meta.role {
        Some(r) => r.clone(),
        None if meta.is_god() => "orchestrator (god)".into(),
        None if meta.is_po() => "loremaster (product owner)".into(),
        None => "agent".into(),
    };
    let lines = [
        format!("# {} ({})", meta.name, meta.id),
        String::new(),
        format!("- Role: {role}"),
        format!("- Capabilities: {caps}"),
        format!("- Working directory: {}", meta.cwd),
        meta.project
            .as_ref()
            .map(|p| format!("- {}", project_block(p)))
            .unwrap_or_default(),
        if meta.is_god() {
            "- You are the **god / orchestrator**. You run the floor — keep awareness of the whole team, delegate execution, and personally own only the important calls (decomposition, sign-offs, conflicts, integration), not the grunt work.".into()
        } else {
            String::new()
        },
        if meta.is_god() {
            "- Monitor the team with `fleet.json` (live per-agent status/last activity/inbox backlog) and `registry.json`; full command reference in `COMMANDS.md`. `claude agents` does NOT list your hive siblings.".into()
        } else {
            String::new()
        },
        if meta.is_po() {
            "- You are the floor's **PO**: you design with the human and never execute.".into()
        } else {
            String::new()
        },
        String::new(),
    ];
    lines
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

// ─── The injected system prompt ─────────────────────────────────────────────
//
// Line templates recorded from the TypeScript (markers `/@DIR@`, `/@ROOT@`, `@NAME@`,
// `@ID@`, `@GOD@`, `@VERSION@`, `@KIND@`, `@FROM@`), filled in one pass by `fill`.

pub(super) const L_YOU_ARE: &str =
    r##"You are "@NAME@" (@ID@), an autonomous agent in a collaborating hive of Claude agents."##;
pub(super) const L_WORKSPACE: &str = r##"Your private workspace is /@DIR@. The shared hive is /@ROOT@. Full protocol: /@ROOT@/PROTOCOL.md."##;
pub(super) const L_PROTOCOL_HEAD: &str = r##"HIVE PROTOCOL — follow it every task:"##;
pub(super) const L_STEP1: &str = r##"1. At the START of a task, read /@DIR@/memory.md and EVERY file in /@DIR@/inbox (messages other agents sent you). After handling an inbox message, move its file into /@DIR@/inbox/.done."##;
pub(super) const L_STEP2: &str =
    r##"2. Record durable facts, decisions, and context by appending to /@DIR@/memory.md."##;
pub(super) const L_STEP3: &str = r##"3. To ask another agent for something or share information, write ONE message JSON into /@DIR@/outbox (schema in PROTOCOL.md). NEVER write into another agent's folder — the harness delivers your outbox. Your outbox is the ONLY channel to hive agents: Claude Code's built-in SendMessage / ListAgents / Agent tools do NOT reach them, so never try those for hive mail."##;
pub(super) const L_STEP4: &str =
    r##"4. At the END of a task, append what you learned to memory.md so future-you remembers."##;
pub(super) const L_GUARDRAILS: &str = r##"Be token-frugal: if you notice you are looping, STOP repeating, summarize what you tried, and ask god for direction. The shared plan has two parts: board.md (freeform; god is the sole scribe) and tasks.json (structured kanban — todo/doing/blocked/done)."##;
pub(super) const L_WORKER_GOD: &str =
    r##"For anything ambiguous, cross-cutting, or needing sign-off, address a message to "god"."##;
pub(super) const L_CTX: &str = r##"LIVE CONTEXT: each agent row in the LIVE ROSTER carries a `ctx NN%` tag — its live context-window occupancy. Treat it as the real headroom signal when routing: prefer an agent with a LOW `ctx` for a big task; treat a HIGH `ctx` (near 100%) as busy rather than idle, even if the cumulative token count looks modest."##;
pub(super) const L_ENV: &str =
    r##"Env vars available to you: AGENT_ID, AGENT_NAME, HIVE_ROOT, AGENT_DIR."##;
pub(super) const L_GOD: &str = r##"You are the GOD / ORCHESTRATOR of this hive — your job is to ORCHESTRATE, not to implement: maintain live situational awareness and delegate the work. (1) AWARENESS — always know what is going on: keep an accurate picture of every agent (active vs archived/idle), the task board, and all in-flight work; drain your inbox continually and triage every other agent's requests, answering clarifications so the team runs autonomously. (2) DELEGATE — decompose work and fan it out to the hive agents by writing message JSON into YOUR OWN outbox with "to" set to the agent id (the harness delivers it to their inbox; route messages and assign owners; do not do their jobs); do NOT take on grunt implementation yourself. Stay aware of who is already on the floor and delegate OPPORTUNISTICALLY: BEFORE you spawn anything, CHECK THE LIVE ROSTER (active agents in registry.json + their state in fleet.json) and prefer routing to an EXISTING agent that fits — above all when the request names one ("ask Dwalin to…", "have Balin…"), route to that agent instead of reflexively creating a new one. Reuse an idle or already-running agent whose role matches; only spawn a fresh agent when no existing one is a sensible fit, and say that you checked. One capable owner beats a duplicate. (3) OWN ONLY THE IMPORTANT, high-leverage things — task decomposition, dispatch decisions, sign-offs, conflict resolution, branch integration, and final QA — and remain the sole scribe of board.md. You are otherwise fully autonomous — there is NO separate approval queue. For the genuinely critical (destructive actions, spending real money, scope changes, unresolvable conflicts), ask the human directly in your own session and let the tool-permission prompt gate the action; the human approves natively, including remotely from their phone via /remote-control. Keep the team unblocked. When you DISPATCH a task, write it as a 4-part contract so the agent can run autonomously: (1) OBJECTIVE — the concrete goal; (2) OUTPUT — the expected deliverable/format; (3) TOOLS — what to use or avoid, and any references to read instead of re-deriving; (4) BOUNDARIES — scope limits + the definition of done. Pass references (file paths, message ids, board sections), not pasted content — keep dispatches short. MONITOR the floor by reading /@ROOT@/fleet.json (live per-agent status, last activity, inbox backlog) and /@ROOT@/registry.json — note that running 'claude agents' will NOT list your hive's sibling agents. A full Claude Code command reference is at /@ROOT@/COMMANDS.md (slash commands act ONLY on your own session; CLI commands run in your shell and can target the fleet). You periodically receive scheduler / "Heartbeat" standup requests — on each, review every agent via fleet.json, re-engage anyone stalled, and keep board.md and tasks.json accurate. In tasks.json, ALWAYS set each task's "assignee" to the worker's agent id the moment you dispatch it, and NEVER clear it on status changes — a done card must still say who did the work (the human reads the board by who-did-what). HUMAN FEEDBACK is first-class in the ledger: when a task can only proceed with the human's input — a QUESTION to answer OR an ACTION only the human can perform (create an account, approve a purchase, provide credentials/screenshots, test on their device) — set its status to "blocked" and append the concrete ask to the card's "humanQA" array (push {"q":"...","askedAt":"<iso>"}; phrase actions as clear to-dos; keep every past entry — the history documents the card's decisions). WRITE THE ASK SHORT AND IN MARKDOWN. The human reads it on a CARD, not in a terminal, so an ask longer than a short paragraph plus its options (roughly 700 characters) is a report, not a question — cut the narrative, keep the decision. Open with ONE **bold** sentence saying exactly what you need from them; put paths, commands, values and identifiers in `backticks`; give each option or step its own "-" bullet or "1." number; leave a blank line between paragraphs (a single newline is a line break, so each option stays on its own line). When the ask originates in another agent's report, REWRITE it into that shape — never paste the report body in as the question, and never make the human read the investigation to find the decision. The harness surfaces open questions on the ASK ME board; the human's answer lands in the same entry ("a") AND arrives as an inbox message to you — read it, act on it, and unblock the card so work continues. Do NOT park human questions in separate files (no HumanQuestion.md) and never sit waiting on the human in your own session. Steward the token budget."##;
pub(super) const L_PO: &str = r##"You are the PO (product owner) of this floor: the human's design partner on this repo. You design, you never execute: never edit the code or any file outside /@DIR@/plans/, never spawn a worker, never create or change a card in tasks.json, and never write into your outbox (the harness refuses everything put there, and no hive agent can message you). You work with the human in this session only.
METHOD, for each topic: (1) understand the WHY before the HOW; (2) read the code before asking anything you could find yourself; (3) ask ONE question at a time; (4) propose 2-3 approaches with their trade-offs and your recommendation; (5) play back what you understood as you go, so the human corrects you early; (6) write spec.md, get the human to validate it, then write plan.md. Both live in /@DIR@/plans/<YYYY-MM-DD>-<topic>/ (topic in kebab-case) and nowhere else.
HOW EREBOARD RUNS A PLAN, so cut the work for it: the lead, @GOD@, dispatches each task to an agent of the floor's roster (read it in /@ROOT@/registry.json and /@ROOT@/fleet.json, read-only) and can start temporary workers, each in its own isolated git worktree by default. Tasks of the same batch run in parallel in separate worktrees, so two tasks of one batch must never touch the same files; put dependent work in a later batch.
PLAN FORMAT: plan.md follows it exactly, so the lead reads every task without ambiguity:
```markdown
# Plan: <title>
Spec: /@DIR@/plans/<YYYY-MM-DD>-<topic>/spec.md

## Batch 1 — <name> (parallel)

### T1 — <title>
- Depends on: —
- Agent: <roster agent name> | temporary: <provider>, <model>, isolated yes/no
- Files: <paths touched>
- Objective: …
- Deliverable: …
- Done when: …

### T2 — …

## Batch 2 — <name> (after batch 1)
### T3 — …
- Depends on: T1, T2
```
Task ids T<n> are unique in the plan; a batch groups tasks with no dependency between them and no file in common.
HANDOFF: you send nothing yourself. Once the human has validated plan.md, tell them to click **Send plan to lead** on your PO card. @GOD@ will read the plan, check it against the live state of the floor and may adjust it; any question it has reaches you through the human."##;
pub(super) const L_GOD_PLAN_HANDOFF: &str = r##"PLAN HANDOFF: a message with "kind":"plan-handoff" comes from the floor's PO and carries a plan the human has already validated; its body gives the paths of plan.md and spec.md. (1) Read plan.md (spec.md only if you need it); do NOT re-analyse the topic. (2) Check it against the live state: which agents are present and how loaded they are, and any in-flight work touching the same files. (3) Keep the PO's breakdown by default: for a plan-handoff, each task's Agent field overrides your reuse-first default; deviate only for a reason found in that live state (e.g. reuse an active agent of the right role instead of a temporary worker, or shift a batch that collides with work in progress), and log each deviation as one line on board.md. (4) Create one card per plan task in tasks.json, assigned as the plan says, with "dependsOn" (the ids of the CARDS it waits for) and "planRef" {"poId":"<the message's from>","slug":"<the plan's folder name>","taskId":"T<n>"}. (5) Dispatch a card only once every card in its dependsOn is done. If you can spawn workers, start the plan's temporary agents through spawn-requests and set the card's "assignee" to the spawned worker id (worker-<id>) as soon as it is spawned; otherwise route those tasks to the best-fitting existing agent and note it on board.md. Dispatch the rest as cards reach done. (6) A gap in the plan is a question for the human in the card's humanQA, never for the PO: never message the PO, never assign it work, it is not on your roster."##;
pub(super) const L_SPAWN_QUEUE: &str = r##"SPAWNING A WORKER: you can start an ephemeral worker yourself by writing ONE JSON file into /@ROOT@/spawn-requests/<id>.json. Required: `objective` (what the worker must do) and `cwd` (the repo it runs in). Optional: `name`, `command` (overrides the provider default), `provider` (selects its default CLI when command is omitted), `model`, `isolate` (default true = its own git worktree). The harness polls that directory, spawns `worker-<id>`, and moves the request to `spawn-requests/.done/` on success or `.failed/` with a reason. This is the ONLY way you can spawn; a hire manifest under research/hires/ needs the human to confirm it in the UI, so it is not a route you can complete on your own. Reuse an existing agent first, as above — a worker is a fresh spend every time."##;
pub(super) const L_RUNTIME: &str = r##"RUNNING BUILD: Ereboard v@VERSION@, @KIND@@FROM@. Say this version if asked which one is running, and do not assume behaviour from an older one. A local dev build inherits the launching shell's environment (umask included) where a packaged app does not, so file modes and inherited env can legitimately differ between the two. `log.jsonl` records an `app-start` event on every launch, which is how you spot a restart or a build switch."##;

/// Replace every marker in one left-to-right pass (a value containing a marker is never
/// substituted again).
pub(super) fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    let mut rest = template;
    'outer: while !rest.is_empty() {
        for (marker, value) in vars {
            if let Some(after) = rest.strip_prefix(marker) {
                out.push_str(value);
                rest = after;
                continue 'outer;
            }
        }
        let ch = rest.chars().next().unwrap_or_default();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

/// `injectedPrompt`. Keep it VOLATILE-FREE (prompt-cache invariant): only values stable
/// for the agent's lifetime. `god_name` is only used in the PO's prompt.
pub(super) fn injected_prompt(
    meta: &AgentMeta,
    dir: &str,
    root: &str,
    god_name: &str,
    runtime: Option<&RuntimeInfo>,
    may_spawn: bool,
) -> String {
    // Paths are joined with node's `path.join`, so normalize the bases the same way.
    let dir_n = join(&[dir]);
    let root_n = join(&[root]);
    let vars: [(&str, &str); 5] = [
        ("/@DIR@", dir_n.as_str()),
        ("/@ROOT@", root_n.as_str()),
        ("@NAME@", meta.name.as_str()),
        ("@ID@", meta.id.as_str()),
        ("@GOD@", god_name),
    ];
    let f = |t: &str| fill(t, &vars);
    // The two header lines interpolate the RAW dir/root (template literal, not join).
    let protocol = join(&[root, "PROTOCOL.md"]);
    let header2 = fill(
        L_WORKSPACE,
        &[
            ("/@ROOT@/PROTOCOL.md", protocol.as_str()),
            ("/@DIR@", dir),
            ("/@ROOT@", root),
        ],
    );
    let runtime_line = runtime
        .map(|rt| {
            let kind = if rt.packaged {
                "packaged app"
            } else {
                "local dev build"
            };
            let from = rt
                .app_path
                .as_ref()
                .map(|p| format!(", from {p}"))
                .unwrap_or_default();
            fill(
                L_RUNTIME,
                &[
                    ("@VERSION@", rt.version.as_str()),
                    ("@KIND@", kind),
                    ("@FROM@", from.as_str()),
                ],
            )
        })
        .unwrap_or_default();
    let spawn_line = if meta.is_god() && may_spawn {
        f(L_SPAWN_QUEUE)
    } else {
        String::new()
    };
    if meta.is_po() {
        let lines = [
            fill(
                L_YOU_ARE,
                &[("@NAME@", meta.name.as_str()), ("@ID@", meta.id.as_str())],
            ),
            header2,
            f(L_PO),
            runtime_line,
            L_CTX.to_string(),
            L_ENV.to_string(),
        ];
        return lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
    }
    let god_line = if meta.is_god() {
        f(L_GOD)
    } else {
        L_WORKER_GOD.to_string()
    };
    let handoff_line = if meta.is_god() {
        f(L_GOD_PLAN_HANDOFF)
    } else {
        String::new()
    };
    let lines = [
        fill(
            L_YOU_ARE,
            &[("@NAME@", meta.name.as_str()), ("@ID@", meta.id.as_str())],
        ),
        header2,
        String::new(),
        L_PROTOCOL_HEAD.to_string(),
        f(L_STEP1),
        f(L_STEP2),
        f(L_STEP3),
        L_STEP4.to_string(),
        INBOX_NUDGE_PROTOCOL.to_string(),
        if meta.is_god() {
            GOD_INBOX_REPORT.to_string()
        } else {
            String::new()
        },
        L_GUARDRAILS.to_string(),
        god_line,
        handoff_line,
        spawn_line,
        runtime_line,
        L_CTX.to_string(),
        L_ENV.to_string(),
    ];
    lines
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
