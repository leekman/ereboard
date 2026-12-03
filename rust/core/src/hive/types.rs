//! The hive's public data shapes (`HiveMessage`, `Registry`, `SpawnInjection`…), serde-
//! compatible with the TypeScript interfaces of `src/main/hive.ts`.

use crate::project_info::ProjectInfo;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Speech act carried by a hive message (mirror of `src/shared/messageAct.ts`).
///
/// The router never validated `act` (an agent may write `"ack"`), so an unknown value is
/// kept verbatim in `Other` instead of failing the whole message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MessageAct {
    Request,
    #[default]
    Inform,
    Propose,
    Query,
    Agree,
    Refuse,
    Done,
    Other(String),
}

impl MessageAct {
    pub fn as_str(&self) -> &str {
        match self {
            MessageAct::Request => "request",
            MessageAct::Inform => "inform",
            MessageAct::Propose => "propose",
            MessageAct::Query => "query",
            MessageAct::Agree => "agree",
            MessageAct::Refuse => "refuse",
            MessageAct::Done => "done",
            MessageAct::Other(s) => s,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "request" => MessageAct::Request,
            "inform" => MessageAct::Inform,
            "propose" => MessageAct::Propose,
            "query" => MessageAct::Query,
            "agree" => MessageAct::Agree,
            "refuse" => MessageAct::Refuse,
            "done" => MessageAct::Done,
            other => MessageAct::Other(other.to_string()),
        }
    }
}

impl std::fmt::Display for MessageAct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for MessageAct {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MessageAct {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(MessageAct::parse(&s))
    }
}

/// One hive message, as written into an inbox (`<id>.json`). Field order is the on-disk order.
/// Deserialization is lenient (every field defaults), like the TS cast of a parsed file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HiveMessage {
    pub id: String,
    pub conversation: String,
    pub in_reply_to: Option<String>,
    pub from: String,
    /// An agent id, `god`, `human` or `broadcast`.
    pub to: String,
    pub act: MessageAct,
    pub subject: String,
    pub body: String,
    pub hops: i64,
    pub requires_reply: bool,
    pub needs_human: bool,
    pub created_at: String,
    /// Machine-readable tag (e.g. `plan-handoff`); absent on ordinary mail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// One plan topic of a PO (`agents/<po>/plans/<slug>/`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoPlan {
    pub slug: String,
    pub title: String,
    pub spec_path: Option<String>,
    pub plan_path: Option<String>,
    pub sent_at: Option<String>,
}

/// One unread request/query filed by `settle_inbox`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnansweredMessage {
    pub id: String,
    pub act: MessageAct,
    pub from: String,
    pub subject: String,
    pub conversation: String,
}

/// What `settle_inbox` did to a released worker's mailbox.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SettledInbox {
    pub moved: usize,
    pub kept: usize,
    pub unanswered: Vec<UnansweredMessage>,
}

/// One question→answer exchange with the human, recorded on the task card.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanQA {
    pub q: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dismissed_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    #[default]
    Todo,
    Doing,
    Blocked,
    Done,
}

/// A task card as the UI models it. The ledger itself is hand-written and carries unknown
/// fields, so `HiveManager` reads and writes it as raw JSON (`Value`); this type is for
/// callers that want a typed view. Unknown fields ride in `extra`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiveTask {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    pub status: TaskStatus,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub priority: f64,
    #[serde(default)]
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_qa: Option<Vec<HumanQA>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What a spawn tells the hive about an agent.
///
/// `provider` stays a string (as in `shared_core::port`): a stored value can name a removed
/// engine. Field order mirrors the production call (`{...opts.hive, cwd, provider, project}`)
/// so a new registry entry is written in the same key order as the original.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMeta {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_god: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_po: Option<bool>,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// `None` CLEARS a previous `project` on the registry entry: the production caller
    /// always passes the key (`project: undefined` for god), which the TS spread honoured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectInfo>,
}

impl AgentMeta {
    pub fn is_god(&self) -> bool {
        self.is_god.unwrap_or(false)
    }
    pub fn is_po(&self) -> bool {
        self.is_po.unwrap_or(false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    #[default]
    Idle,
    Working,
    Blocked,
    Gone,
}

/// A registry entry (typed view of `registry.json`). Every field is optional because the
/// file is read leniently (hand edits, older builds); unknown fields ride in `extra`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAgent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_god: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_po: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<AgentStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd_valid: Option<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Typed view of `registry.json`. Agents that do not fit `RegistryAgent` are left out of
/// this view (the file itself is always read and written as raw JSON).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    pub god_id: Option<String>,
    pub agents: BTreeMap<String, RegistryAgent>,
}

/// Env + extra spawn args that make an agent process hive-aware.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpawnInjection {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed_prompt: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
}

/// Consent entry of `config.mcpDefaults`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct McpConsent {
    pub enabled: bool,
}

pub type McpDefaultsMap = BTreeMap<String, McpConsent>;

/// Options of `ensure_agent`.
#[derive(Debug, Clone, Default)]
pub struct EnsureAgentOpts {
    pub theme: Option<Theme>,
    pub mcp_defaults: Option<McpDefaultsMap>,
    pub skills_dir: Option<String>,
    pub extra_writable_dirs: Option<Vec<String>>,
}

/// The build running this hive (`setRuntimeInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub version: String,
    pub packaged: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CwdValidity {
    pub valid: bool,
    pub issue: Option<String>,
}

/// `{ ok, error? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `{ ok, onHold?, error? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `{ ok, name?, error? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `drainForStop` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopDrain {
    pub block: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `recordAgentExit` info.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentExitInfo {
    pub exit_code: Option<i64>,
    pub signal: Option<i64>,
    pub tail: Option<String>,
    pub command: Option<String>,
}

/// Live context-window occupancy of an agent (`rosterContext`'s `ctxOf`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ContextWindow {
    pub tokens: f64,
    pub limit: f64,
}

/// The kinds of lexical damage `repair_json_strings` knows how to undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutboxRepair {
    LiteralLineBreak,
    InvalidEscape,
}

impl OutboxRepair {
    pub fn as_str(&self) -> &'static str {
        match self {
            OutboxRepair::LiteralLineBreak => "literal-line-break",
            OutboxRepair::InvalidEscape => "invalid-escape",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairResult {
    pub text: String,
    pub changed: bool,
    /// In first-seen order.
    pub repairs: Vec<OutboxRepair>,
}
