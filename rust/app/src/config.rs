//! Port of `src/main/config.ts`: the app's `config.json` under `userData`.
//!
//! API publique :
//! - [`HarnessConfig`], [`ScheduledMission`], [`WeeklySchedule`], [`MissionKind`],
//!   [`ContextTriggerConfig`], [`ContextRule`], [`McpConsent`], [`RoleHint`] ;
//! - [`ops_standup_mission`], [`heartbeat_mission`], [`compact_maintenance_mission`]
//!   (fonctions, les structs portent des `String`), [`default_context_trigger`] ;
//! - [`read_config`], [`write_config`] (patch JSON partiel, fusion à un niveau comme
//!   `{ ...current, ...patch }`), [`reset_config`], [`on_config_written`] ;
//! - [`model_for_role`], [`ensure_harness_home`], [`ensure_claude_permissions_accepted`].
//!
//! La fusion se fait sur du JSON (`serde_json::Map`), comme les spreads de l'original,
//! puis le résultat est désérialisé en [`HarnessConfig`]. Chaque champ est lu en mode
//! tolérant : une valeur du mauvais type est ignorée (valeur par défaut) au lieu de
//! faire échouer la lecture entière, et les clés inconnues sont conservées (`extra`).

use crate::fs::{expand_tilde, normalize_hive_home};
use crate::path_util::{dirname, is_absolute, join};
use crate::platform::{home_dir, user_data_dir};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

// ─── Appels à shared-core ──────────────────────────────────────────────────────

/// Appelle une fonction de `shared_core::port`. Une erreur (`Err`, l'équivalent d'un
/// `throw` côté TS) donne `fallback`. Tant que shared-core n'est pas entièrement porté,
/// une fonction absente panique (`unimplemented!`) : en test seulement, la panique est
/// rattrapée et donne aussi `fallback`, pour que les tests qui n'en dépendent pas
/// tournent. Les tests qui vérifient le résultat de shared-core sont `#[ignore]`.
pub(crate) fn shared_or<T>(f: impl FnOnce() -> Result<T, String>, fallback: T) -> T {
    #[cfg(test)]
    {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(v)) => v,
            _ => fallback,
        }
    }
    #[cfg(not(test))]
    {
        f().unwrap_or(fallback)
    }
}

// ─── Sérialisation ────────────────────────────────────────────────────────────

/// Désérialise un champ sans jamais échouer : un type inattendu donne `T::default()`.
fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

/// Comme [`lenient`] pour une liste optionnelle : les éléments illisibles sont écartés
/// un par un, au lieu de perdre toute la liste.
fn lenient_vec<'de, D, T>(d: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let v = Value::deserialize(d)?;
    Ok(match v {
        Value::Array(items) => Some(
            items
                .into_iter()
                .filter_map(|i| serde_json::from_value(i).ok())
                .collect(),
        ),
        _ => None,
    })
}

/// Les nombres JS : un entier s'écrit sans `.0` (comme `JSON.stringify`).
mod js_num {
    use serde::Serializer;

    pub fn ser<S: Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
        if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
            s.serialize_i64(*n as i64)
        } else {
            s.serialize_f64(*n)
        }
    }

    pub fn opt<S: Serializer>(n: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
        match n {
            Some(x) => ser(x, s),
            None => s.serialize_none(),
        }
    }
}

// ─── Types ────────────────────────────────────────────────────────────────────

/// Day-of-week + time-of-day schedule (see shared/weeklySchedule.ts).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklySchedule {
    #[serde(default)]
    pub days: Vec<i64>,
    #[serde(default, serialize_with = "js_num::ser")]
    pub minute: f64,
}

/// Mission flavor. Absent ⇒ `Dispatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MissionKind {
    Dispatch,
    Heartbeat,
    Compact,
}

/// A recurring auto-dispatched mission fired by the scheduler.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScheduledMission {
    pub id: String,
    pub label: String,
    #[serde(serialize_with = "js_num::ser")]
    pub interval_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub weekly: Option<WeeklySchedule>,
    pub to: String,
    pub body: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_compact: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_num::opt"
    )]
    pub last_fired_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub kind: Option<MissionKind>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_num::opt"
    )]
    pub quiet_threshold_ms: Option<f64>,
    /// Clés inconnues, conservées telles quelles.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

const OPS_STANDUP_BODY: &str = concat!(
    "Hourly ops standup. Review every agent: who is doing what, and confirm each ",
    "is still running (not stalled or idle-stale). Check the task board — are ",
    "in-flight tasks on track, and is anything blocked or unowned? Flag stale ",
    "agents and at-risk tasks, and keep the board accurate. (As part of this ",
    "standup each working agent is asked to summarise its current task and the ",
    "next step, then compact and resume from the same point — so terminal ",
    "contexts stay bounded without losing work. The compaction is queued and ",
    "runs when an agent is idle, so it never interrupts work mid-step.)"
);

/// `OPS_STANDUP_MISSION`: the built-in hourly ops standup (enabled, no autoCompact).
pub fn ops_standup_mission() -> ScheduledMission {
    ScheduledMission {
        id: "ops-standup".into(),
        label: "Hourly ops standup".into(),
        interval_ms: 3_600_000.0,
        to: "god".into(),
        body: OPS_STANDUP_BODY.into(),
        enabled: true,
        ..Default::default()
    }
}

/// `HEARTBEAT_MISSION`: the built-in heartbeat, shipped disabled.
pub fn heartbeat_mission() -> ScheduledMission {
    ScheduledMission {
        id: "heartbeat".into(),
        label: "Floor heartbeat".into(),
        interval_ms: 120_000.0,
        to: "god".into(),
        body: concat!(
            "Floor heartbeat: the team has gone quiet. Review the digest in your inbox, ",
            "re-engage anyone stalled or blocked, and keep the board accurate — or rest ",
            "if the work is genuinely done."
        )
        .into(),
        enabled: false,
        kind: Some(MissionKind::Heartbeat),
        quiet_threshold_ms: Some(300_000.0),
        ..Default::default()
    }
}

/// `COMPACT_MAINTENANCE_MISSION`: the auto-compact maintenance schedule, shipped disabled.
pub fn compact_maintenance_mission() -> ScheduledMission {
    ScheduledMission {
        id: "compact-maintenance".into(),
        label: "Auto-compact (maintenance)".into(),
        interval_ms: 7_200_000.0,
        to: String::new(),
        body: String::new(),
        enabled: false,
        auto_compact: Some(true),
        kind: Some(MissionKind::Compact),
        ..Default::default()
    }
}

/// The 1h cadence `compact-maintenance` was seeded with before Triggers doubled it.
const LEGACY_COMPACT_MAINTENANCE_INTERVAL_MS: f64 = 3_600_000.0;

/// Keys of removed features (spending caps, voice, office themes, …).
static REMOVED_CONFIG_KEY: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?:costCap\w*|agentToken\w*|defaultWorkerTokenCap|freeflow\w*|groqApiKey|realtime\w*|tvShowOffices|officeTheme|orgTrigger|semanticMemory|embeddingModel|knowledgeGraph|kgCliPath|integrations|providerBaseUrls|providerDefaultModels|circuitBreaker)$")
        .expect("static regex")
});

/// One half of the context trigger (miroir de `ContextRule`, src/shared/triggers.ts).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContextRule {
    pub enabled: bool,
    #[serde(serialize_with = "js_num::ser")]
    pub every_ms: f64,
    #[serde(serialize_with = "js_num::ser")]
    pub min_context_pct: f64,
    #[serde(serialize_with = "js_num::ser")]
    pub min_context_pct_large_window: f64,
    pub message: String,
}

/// Miroir de `ContextTriggerConfig` (src/shared/triggers.ts).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContextTriggerConfig {
    pub compact: ContextRule,
    pub clear: ContextRule,
}

// miroir de src/shared/triggers.ts
pub const DEFAULT_COMPACTION_FOCUS: &str = "Keep the current task, recent decisions, open questions, and file paths in play. Drop resolved tangents.";

/// `DEFAULT_CONTEXT_TRIGGER` (miroir de src/shared/triggers.ts).
pub fn default_context_trigger() -> ContextTriggerConfig {
    ContextTriggerConfig {
        compact: ContextRule {
            enabled: true,
            every_ms: 7_200_000.0,
            min_context_pct: 60.0,
            min_context_pct_large_window: 40.0,
            message: DEFAULT_COMPACTION_FOCUS.into(),
        },
        clear: ContextRule {
            enabled: false,
            every_ms: 7_200_000.0,
            min_context_pct: 90.0,
            min_context_pct_large_window: 80.0,
            message: String::new(),
        },
    }
}

/// Per-server consent of the default MCP bundle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct McpConsent {
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audience {
    #[serde(rename = "technical")]
    Technical,
    #[serde(rename = "non-technical")]
    NonTechnical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalTheme {
    Light,
    Dark,
}

/// `HarnessConfig`: mêmes clés JSON que le TS (le renderer le lit et le patche).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessConfig {
    #[serde(default, deserialize_with = "lenient")]
    pub onboarding_complete: bool,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub audience: Option<Audience>,
    /// `string | null` : sérialisé `null` quand absent.
    #[serde(default, deserialize_with = "lenient")]
    pub harness_home: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub recent_hives: Option<Vec<String>>,
    #[serde(default, deserialize_with = "lenient")]
    pub registered_repos: Vec<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub open_floors: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub repo_harnesses: Option<BTreeMap<String, String>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_purge_worktrees: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    pub auto_mode: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub orchestrator_may_spawn: bool,
    #[serde(default, deserialize_with = "lenient")]
    pub default_command: String,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_model: Option<String>,
    /// Un `AgentProvider` (chaîne : une config ancienne peut nommer un moteur retiré).
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub god_provider: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub god_model: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub mcp_defaults: Option<BTreeMap<String, McpConsent>>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub missions: Option<Vec<ScheduledMission>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub ops_standup_seeded: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub heartbeat_seeded: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub compact_maintenance_seeded: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_delivery_paused_agents: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_turns: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_concurrent_workers: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub worker_idle_timeout_minutes: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub notifications: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub strong_keepalive: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub multi_window: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub terminal_theme: Option<TerminalTheme>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub context_trigger: Option<ContextTriggerConfig>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub triggers_migrated_v1: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_interval_ms: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_byte_trigger_pct: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_section_trigger: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_recent_keep: Option<f64>,
    #[serde(
        default,
        deserialize_with = "lenient",
        serialize_with = "js_num::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reflect_min_bytes: Option<f64>,
    /// Clés inconnues (d'une version plus récente, ou posées par le renderer), conservées.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for HarnessConfig {
    /// `DEFAULTS`.
    fn default() -> Self {
        defaults()
    }
}

/// `DEFAULTS`.
fn defaults() -> HarnessConfig {
    let mcp: BTreeMap<String, McpConsent> =
        serde_json::from_value(crate::js_value::strip_undefined(shared_or(
            shared_core::port::default_mcp_defaults,
            Value::Object(Map::new()),
        )))
        .unwrap_or_default();
    HarnessConfig {
        onboarding_complete: false,
        audience: None,
        harness_home: None,
        recent_hives: Some(vec![]),
        registered_repos: vec![],
        open_floors: Some(vec![]),
        repo_harnesses: None,
        auto_purge_worktrees: None,
        auto_mode: true,
        orchestrator_may_spawn: false,
        default_command: "claude".into(),
        default_model: Some("claude-fable-5".into()),
        god_provider: Some("claude".into()),
        god_model: Some("claude-opus-4-8".into()),
        mcp_defaults: Some(mcp),
        missions: Some(vec![ops_standup_mission()]),
        ops_standup_seeded: None,
        heartbeat_seeded: None,
        compact_maintenance_seeded: None,
        auto_delivery_paused_agents: None,
        max_turns: None,
        max_concurrent_workers: Some(4.0),
        worker_idle_timeout_minutes: Some(20.0),
        notifications: Some(false),
        strong_keepalive: Some(false),
        multi_window: Some(true),
        terminal_theme: None,
        context_trigger: Some(default_context_trigger()),
        triggers_migrated_v1: Some(false),
        reflect_enabled: Some(true),
        reflect_interval_ms: Some(1_800_000.0),
        reflect_byte_trigger_pct: Some(50.0),
        reflect_section_trigger: Some(50.0),
        reflect_recent_keep: Some(12.0),
        reflect_min_bytes: Some(16_384.0),
        extra: Map::new(),
    }
}

fn to_map(cfg: &HarnessConfig) -> Map<String, Value> {
    match serde_json::to_value(cfg) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn from_map(m: Map<String, Value>) -> HarnessConfig {
    serde_json::from_value(Value::Object(m)).unwrap_or_else(|_| defaults())
}

/// `{ ...base, ...over }` (fusion à un niveau).
fn spread(mut base: Map<String, Value>, over: &Map<String, Value>) -> Map<String, Value> {
    for (k, v) in over {
        base.insert(k.clone(), v.clone());
    }
    base
}

fn config_path() -> String {
    join(&[user_data_dir().to_string_lossy().as_ref(), "config.json"])
}

/// Deep-fill the trigger sub-objects (`withTriggerDefaults`), on the JSON form so a
/// half-written `contextTrigger.compact` gets its missing keys from the defaults.
fn with_trigger_defaults(mut m: Map<String, Value>) -> Map<String, Value> {
    let def = match serde_json::to_value(default_context_trigger()) {
        Ok(Value::Object(d)) => d,
        _ => Map::new(),
    };
    let current = m.get("contextTrigger").cloned();
    let mut out = Map::new();
    for half in ["compact", "clear"] {
        let base = match def.get(half) {
            Some(Value::Object(b)) => b.clone(),
            _ => Map::new(),
        };
        let filled = match current.as_ref().and_then(|c| c.get(half)) {
            Some(Value::Object(o)) => spread(base, o),
            _ => base,
        };
        out.insert(half.into(), Value::Object(filled));
    }
    m.insert("contextTrigger".into(), Value::Object(out));
    m
}

/// Set once `migrate_triggers_v1` has run in THIS process (see the TS comment).
static TRIGGERS_MIGRATION_RAN: AtomicBool = AtomicBool::new(false);

/// `migrateTriggersV1`: moves a `compact-maintenance` still on exactly 1h to 2h, once.
fn migrate_triggers_v1(p: &str, cfg: HarnessConfig) -> HarnessConfig {
    if cfg.triggers_migrated_v1 == Some(true) || TRIGGERS_MIGRATION_RAN.load(Ordering::SeqCst) {
        return cfg;
    }
    TRIGGERS_MIGRATION_RAN.store(true, Ordering::SeqCst);
    let mut next = cfg.clone();
    next.triggers_migrated_v1 = Some(true);
    let compact_id = compact_maintenance_mission().id;
    let stale = |m: &ScheduledMission| {
        m.id == compact_id && m.interval_ms == LEGACY_COMPACT_MAINTENANCE_INTERVAL_MS
    };
    let missions = cfg.missions.clone().unwrap_or_default();
    if missions.iter().any(stale) {
        next.missions = Some(
            missions
                .into_iter()
                .map(|mut m| {
                    if stale(&m) {
                        m.interval_ms = compact_maintenance_mission().interval_ms;
                    }
                    m
                })
                .collect(),
        );
    }
    match persist_config(p, &next) {
        Ok(_) => next,
        // Leave the config exactly as read; the latch stays set.
        Err(_) => cfg,
    }
}

/// `readConfig`.
pub fn read_config() -> HarnessConfig {
    read_config_at(&config_path())
}

fn defaults_view() -> HarnessConfig {
    from_map(with_trigger_defaults(to_map(&defaults())))
}

fn read_config_at(p: &str) -> HarnessConfig {
    if !std::path::Path::new(p).exists() {
        return defaults_view();
    }
    let raw = match std::fs::read_to_string(p) {
        Ok(r) => r,
        Err(_) => return defaults_view(),
    };
    let mut parsed = match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Object(o)) => o,
        _ => return defaults_view(),
    };
    parsed.retain(|k, _| {
        !(k.starts_with("slack") || k.starts_with("webhook") || REMOVED_CONFIG_KEY.is_match(k))
    });
    let merged = with_trigger_defaults(spread(to_map(&defaults()), &parsed));
    let cfg = from_map(merged);
    normalize_god_engine(normalize_stored_homes(migrate_triggers_v1(p, cfg)))
}

/// `normalizeGodEngine`: a removed engine as god falls back to Claude (and its model).
fn normalize_god_engine(mut cfg: HarnessConfig) -> HarnessConfig {
    let Some(p) = cfg.god_provider.clone() else {
        return cfg;
    };
    let known = shared_or(
        || shared_core::port::is_agent_provider(Value::String(p.clone())),
        true,
    );
    if known && p != "custom" {
        return cfg;
    }
    let d = defaults();
    cfg.god_provider = d.god_provider;
    cfg.god_model = d.god_model;
    cfg
}

/// `normalizeStoredHomes`: no consumer ever sees a `~` path, whatever the file's vintage.
fn normalize_stored_homes(mut cfg: HarnessConfig) -> HarnessConfig {
    if let Some(h) = &cfg.harness_home
        && !h.trim().is_empty()
    {
        cfg.harness_home = Some(expand_tilde(h));
    }
    if let Some(list) = &cfg.recent_hives {
        let mut seen = HashSet::new();
        cfg.recent_hives = Some(
            list.iter()
                .filter(|h| !h.trim().is_empty())
                .map(|h| expand_tilde(h))
                .filter(|h| seen.insert(h.clone()))
                .collect(),
        );
    }
    cfg
}

// ─── Listeners ────────────────────────────────────────────────────────────────

type ConfigWriteListener = Arc<dyn Fn(&HarnessConfig) + Send + Sync>;

static LISTENERS: Mutex<Vec<(u64, ConfigWriteListener)>> = Mutex::new(Vec::new());
static NEXT_LISTENER: AtomicU64 = AtomicU64::new(1);

/// `onConfigWritten`: every saved config is announced; returns the unsubscribe function.
pub fn on_config_written(
    listener: impl Fn(&HarnessConfig) + Send + Sync + 'static,
) -> impl FnOnce() + Send + Sync + 'static {
    let id = NEXT_LISTENER.fetch_add(1, Ordering::SeqCst);
    LISTENERS.lock().push((id, Arc::new(listener)));
    move || LISTENERS.lock().retain(|(i, _)| *i != id)
}

/// `persistConfig`: temp + rename, then announce the filled view to subscribers.
fn persist_config(p: &str, next: &HarnessConfig) -> Result<HarnessConfig, String> {
    std::fs::create_dir_all(dirname(p)).map_err(|e| e.to_string())?;
    let suffix: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let tmp = format!("{p}.tmp-{suffix}");
    let body = serde_json::to_string_pretty(next).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, p)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let view = normalize_stored_homes(from_map(with_trigger_defaults(spread(
        to_map(&defaults()),
        &to_map(next),
    ))));
    let listeners: Vec<ConfigWriteListener> =
        LISTENERS.lock().iter().map(|(_, l)| l.clone()).collect();
    for l in listeners {
        // A broken listener is not a failed save.
        let _ = catch_unwind(AssertUnwindSafe(|| l(&view)));
    }
    Ok(next.clone())
}

/// `writeConfig`: `{ ...readConfig(), ...patch }` with the ingestion normalizations
/// (`~` expanded in repos and the hive home, absolute-only floors and repo links).
/// Le patch est un objet JSON partiel (`Partial<HarnessConfig>`), tel qu'envoyé par le
/// renderer. Lève (`Err`) si l'écriture échoue, comme l'original.
pub fn write_config(patch: &Map<String, Value>) -> Result<HarnessConfig, String> {
    write_config_at(&config_path(), patch)
}

fn write_config_at(p: &str, patch: &Map<String, Value>) -> Result<HarnessConfig, String> {
    let current = read_config_at(p);
    // Deep-fill a partial `contextTrigger` before it becomes a struct: missing keys
    // would otherwise be zeros, where the original persists the partial object and
    // fills it from the defaults on the next read (same observable result).
    let mut next = from_map(with_trigger_defaults(spread(to_map(&current), patch)));
    if let Some(Value::Array(repos)) = patch.get("registeredRepos") {
        let mut seen = HashSet::new();
        next.registered_repos = repos
            .iter()
            .filter_map(|r| r.as_str())
            .map(expand_tilde)
            .filter(|r| !r.is_empty() && seen.insert(r.clone()))
            .collect();
    }
    if let Some(Value::Object(links)) = patch.get("repoHarnesses") {
        let mut clean = BTreeMap::new();
        for (repo, home) in links {
            if let Some(h) = home.as_str()
                && is_absolute(repo)
                && is_absolute(h)
            {
                clean.insert(repo.clone(), h.to_string());
            }
        }
        next.repo_harnesses = Some(clean);
    }
    if let Some(Value::Array(floors)) = patch.get("openFloors") {
        let mut seen = HashSet::new();
        next.open_floors = Some(
            floors
                .iter()
                .filter_map(|r| r.as_str())
                .filter(|r| is_absolute(r) && seen.insert(r.to_string()))
                .map(String::from)
                .collect(),
        );
    }
    if let Some(Value::String(h)) = patch.get("harnessHome")
        && !h.is_empty()
    {
        let prior = current.recent_hives.clone().unwrap_or_default();
        let (home, recent) = normalize_hive_home(h, &prior, 8);
        next.harness_home = Some(home);
        next.recent_hives = Some(recent);
    }
    persist_config(p, &next)
}

/// `resetConfig`: back to first-run defaults (announced like any save).
pub fn reset_config() -> Result<HarnessConfig, String> {
    reset_config_at(&config_path())
}

fn reset_config_at(p: &str) -> Result<HarnessConfig, String> {
    persist_config(p, &defaults())?;
    TRIGGERS_MIGRATION_RAN.store(false, Ordering::SeqCst);
    Ok(defaults_view())
}

// ─── Model tiers ──────────────────────────────────────────────────────────────

const MODEL_GOD: &str = "claude-opus-4-8";
const MODEL_WORKER: &str = "claude-sonnet-4-6";
const MODEL_HELPER: &str = "claude-haiku-4-5-20251001";

/// Minimal structural shape for tiering (a subset of AgentMeta).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_god: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
}

static HELPER_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?-u:\b)(triage|rout|verif|lint|format|summar|classif|label)")
        .expect("static regex")
});

/// `modelForRole`: Opus-tier for god (or the configured god engine), Haiku for narrow
/// helpers, Sonnet otherwise. `config` porte `godProvider` / `godModel`.
pub fn model_for_role(meta: &RoleHint, config: Option<&HarnessConfig>) -> Option<String> {
    if meta.is_god == Some(true) {
        if let Some(m) = config.and_then(|c| c.god_model.clone()) {
            return Some(m);
        }
        let provider = config
            .and_then(|c| c.god_provider.clone())
            .unwrap_or_else(|| "claude".into());
        let preset = shared_or(|| shared_core::port::provider_preset(provider), Value::Null);
        let recommended = preset
            .get("recommendedOrchestratorModel")
            .and_then(|v| v.as_str())
            .map(String::from);
        return Some(recommended.unwrap_or_else(|| MODEL_GOD.into()));
    }
    let hay = format!(
        "{} {}",
        meta.role.as_deref().unwrap_or(""),
        meta.capabilities.clone().unwrap_or_default().join(" ")
    )
    .to_lowercase();
    if HELPER_RE.is_match(&hay) {
        return Some(MODEL_HELPER.into());
    }
    Some(MODEL_WORKER.into())
}

/// Same shape as the TS `{ ok, error? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `ensureHarnessHome`: mkdir -p, `~` expanded first (issue #140).
pub fn ensure_harness_home(path: &str) -> OkResult {
    match std::fs::create_dir_all(expand_tilde(path)) {
        Ok(()) => OkResult {
            ok: true,
            error: None,
        },
        Err(e) => OkResult {
            ok: false,
            error: Some(e.to_string()),
        },
    }
}

fn read_json_object(p: &str) -> Result<Option<Map<String, Value>>, String> {
    if !std::path::Path::new(p).exists() {
        return Ok(Some(Map::new()));
    }
    let raw = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    match serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string())? {
        Value::Object(o) => Ok(Some(o)),
        // Unsafe root shape: leave the file alone.
        _ => Ok(None),
    }
}

fn ensure_claude_global_permissions(home: &str) {
    let dir = join(&[home, ".claude"]);
    let p = join(&[dir.as_str(), "settings.json"]);
    let run = || -> Result<(), String> {
        let Some(mut s) = read_json_object(&p)? else {
            return Ok(());
        };
        let set = |s: &Map<String, Value>, k: &str| s.get(k) == Some(&Value::Bool(true));
        if !set(&s, "skipDangerousModePermissionPrompt") || !set(&s, "skipAutoPermissionPrompt") {
            s.insert(
                "skipDangerousModePermissionPrompt".into(),
                Value::Bool(true),
            );
            s.insert("skipAutoPermissionPrompt".into(), Value::Bool(true));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let body = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
            std::fs::write(&p, body).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    if let Err(e) = run() {
        log::warn!("[config] Could not safely update Claude config at {p}: {e}");
    }
}

fn ensure_claude_project_trust(home: &str, cwd: &str) {
    let p = join(&[home, ".claude.json"]);
    let run = || -> Result<(), String> {
        let Some(mut c) = read_json_object(&p)? else {
            return Ok(());
        };
        let mut keys = vec![cwd.replace('\\', "/")];
        if !keys.contains(&cwd.to_string()) {
            keys.push(cwd.to_string());
        }
        let trusted = |c: &Map<String, Value>, k: &str| {
            c.get("projects")
                .and_then(|p| p.get(k))
                .and_then(|e| e.get("hasTrustDialogAccepted"))
                == Some(&Value::Bool(true))
        };
        if keys.iter().any(|k| !trusted(&c, k)) {
            let projects = c
                .entry("projects")
                .or_insert_with(|| Value::Object(Map::new()));
            if !projects.is_object() {
                *projects = Value::Object(Map::new());
            }
            if let Value::Object(projects) = projects {
                for k in &keys {
                    let mut entry = match projects.get(k) {
                        Some(Value::Object(e)) => e.clone(),
                        _ => Map::new(),
                    };
                    entry.insert("hasTrustDialogAccepted".into(), Value::Bool(true));
                    projects.insert(k.clone(), Value::Object(entry));
                }
            }
            let body = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
            std::fs::write(&p, body).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    if let Err(e) = run() {
        log::warn!("[config] Could not safely update Claude config at {p}: {e}");
    }
}

/// `ensureClaudePermissionsAccepted`: pre-accept Claude Code's first-run prompts
/// (`~/.claude/settings.json` and `~/.claude.json` → `projects[cwd]`), best effort.
pub fn ensure_claude_permissions_accepted(cwd: Option<&str>) {
    let home = home_dir().to_string_lossy().into_owned();
    ensure_claude_permissions_accepted_in(&home, cwd);
}

fn ensure_claude_permissions_accepted_in(home: &str, cwd: Option<&str>) {
    if home.is_empty() {
        return;
    }
    ensure_claude_global_permissions(home);
    if let Some(cwd) = cwd
        && !cwd.is_empty()
    {
        ensure_claude_project_trust(home, cwd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Le verrou de migration et les listeners sont globaux : ces tests passent un par un.
    static SERIAL: Mutex<()> = Mutex::new(());

    struct Env {
        _dir: tempfile::TempDir,
        p: String,
        root: String,
    }

    fn env() -> Env {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_string_lossy().into_owned();
        let p = join(&[root.as_str(), "config.json"]);
        TRIGGERS_MIGRATION_RAN.store(false, Ordering::SeqCst);
        Env { _dir: dir, p, root }
    }

    fn patch(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => panic!("patch must be an object"),
        }
    }

    fn on_disk(p: &str) -> Map<String, Value> {
        match serde_json::from_str(&std::fs::read_to_string(p).expect("read")).expect("json") {
            Value::Object(m) => m,
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn defaults_without_file_and_no_write() {
        let _g = SERIAL.lock();
        let e = env();
        let c = read_config_at(&e.p);
        assert!(!c.onboarding_complete);
        assert!(c.auto_mode);
        assert_eq!(c.harness_home, None);
        assert_eq!(c.default_model.as_deref(), Some("claude-fable-5"));
        assert_eq!(c.context_trigger, Some(default_context_trigger()));
        assert!(!std::path::Path::new(&e.p).exists());
        let v = serde_json::to_value(&c).expect("ser");
        assert_eq!(v["harnessHome"], Value::Null);
        assert_eq!(v["missions"][0]["intervalMs"], json!(3_600_000));
        assert_eq!(v["reflectMinBytes"].to_string(), "16384");
    }

    #[test]
    fn write_notifies_with_the_read_view() {
        let _g = SERIAL.lock();
        let e = env();
        write_config_at(&e.p, &Map::new()).expect("write");
        read_config_at(&e.p);
        let seen = Arc::new(Mutex::new(Vec::<HarnessConfig>::new()));
        let s2 = seen.clone();
        let off = on_config_written(move |c| s2.lock().push(c.clone()));
        write_config_at(&e.p, &patch(json!({ "orchestratorMaySpawn": true }))).expect("write");
        {
            let s = seen.lock();
            assert!(!s.is_empty());
            assert_eq!(s.last(), Some(&read_config_at(&e.p)));
            assert!(s.last().expect("one").orchestrator_may_spawn);
        }
        // Partial trigger patch: subscribers get the same filled shape as a read.
        write_config_at(
            &e.p,
            &patch(json!({ "contextTrigger": { "compact": { "enabled": true } } })),
        )
        .expect("write");
        assert_eq!(seen.lock().last(), Some(&read_config_at(&e.p)));
        assert_eq!(
            read_config_at(&e.p)
                .context_trigger
                .expect("ct")
                .compact
                .every_ms,
            7_200_000.0
        );
        off();
        let n = seen.lock().len();
        write_config_at(&e.p, &patch(json!({ "notifications": true }))).expect("write");
        assert_eq!(seen.lock().len(), n);
    }

    #[test]
    fn reset_notifies_and_panicking_listener_is_harmless() {
        let _g = SERIAL.lock();
        let e = env();
        let off_bad = on_config_written(|_| panic!("window is gone"));
        let seen = Arc::new(Mutex::new(Vec::<HarnessConfig>::new()));
        let s2 = seen.clone();
        let off = on_config_written(move |c| s2.lock().push(c.clone()));
        let r = write_config_at(&e.p, &patch(json!({ "autoMode": true }))).expect("write");
        assert!(r.auto_mode);
        assert!(read_config_at(&e.p).auto_mode);
        write_config_at(&e.p, &patch(json!({ "onboardingComplete": true }))).expect("write");
        reset_config_at(&e.p).expect("reset");
        assert!(!seen.lock().last().expect("seen").onboarding_complete);
        off();
        off_bad();
    }

    #[test]
    fn harness_home_tilde_is_expanded_on_write_and_read() {
        let _g = SERIAL.lock();
        let e = env();
        let home = home_dir().to_string_lossy().into_owned();
        let c = write_config_at(&e.p, &patch(json!({ "harnessHome": "~/md-cfg-x" }))).expect("w");
        let expanded = join(&[home.as_str(), "md-cfg-x"]);
        assert_eq!(c.harness_home.as_deref(), Some(expanded.as_str()));
        assert_eq!(c.recent_hives.as_ref().expect("recent")[0], expanded);
        assert_eq!(
            read_config_at(&e.p).harness_home.as_deref(),
            Some(expanded.as_str())
        );

        // A pre-fix file holding literal `~` paths is served expanded.
        std::fs::write(
            &e.p,
            json!({
                "harnessHome": "~/HarnessAgents",
                "recentHives": ["~/HarnessAgents", join(&[home.as_str(), "HarnessAgents"]), "~/OtherHive"]
            })
            .to_string(),
        )
        .expect("write");
        let c = read_config_at(&e.p);
        assert_eq!(
            c.harness_home,
            Some(join(&[home.as_str(), "HarnessAgents"]))
        );
        assert_eq!(
            c.recent_hives,
            Some(vec![
                join(&[home.as_str(), "HarnessAgents"]),
                join(&[home.as_str(), "OtherHive"])
            ])
        );
    }

    #[test]
    fn ensure_harness_home_mkdirs_and_reports_errors() {
        let e = env();
        let target = join(&[e.root.as_str(), "a", "b"]);
        assert_eq!(
            ensure_harness_home(&target),
            OkResult {
                ok: true,
                error: None
            }
        );
        assert!(std::path::Path::new(&target).is_dir());
        let file = join(&[e.root.as_str(), "plain-file"]);
        std::fs::write(&file, "x").expect("write");
        let r = ensure_harness_home(&join(&[file.as_str(), "child"]));
        assert!(!r.ok);
        assert!(r.error.is_some_and(|m| !m.is_empty()));
    }

    #[test]
    fn open_floors_round_trip() {
        let _g = SERIAL.lock();
        let e = env();
        write_config_at(&e.p, &Map::new()).expect("w");
        assert_eq!(read_config_at(&e.p).open_floors, Some(vec![]));
        write_config_at(
            &e.p,
            &patch(json!({ "openFloors": ["/a", "/a", "rel", "/b"] })),
        )
        .expect("w");
        assert_eq!(
            read_config_at(&e.p).open_floors,
            Some(vec!["/a".into(), "/b".into()])
        );
    }

    #[test]
    fn registered_repos_and_repo_links_are_cleaned() {
        let _g = SERIAL.lock();
        let e = env();
        let home = home_dir().to_string_lossy().into_owned();
        let c = write_config_at(
            &e.p,
            &patch(json!({
                "registeredRepos": ["~/dev/foo", "~/dev/foo", "", 3],
                "repoHarnesses": { "/r": "/h", "rel": "/h", "/s": "rel", "/t": 4 }
            })),
        )
        .expect("w");
        assert_eq!(c.registered_repos, vec![join(&[home.as_str(), "dev/foo"])]);
        let links = c.repo_harnesses.expect("links");
        assert_eq!(links.len(), 1);
        assert_eq!(links.get("/r").map(String::as_str), Some("/h"));
    }

    #[test]
    fn legacy_keys_are_dropped_and_unknown_keys_kept() {
        let _g = SERIAL.lock();
        let e = env();
        let home = join(&[e.root.as_str(), "my-hive"]);
        std::fs::write(
            &e.p,
            json!({
                "harnessHome": home,
                "slackEnabled": true, "slackBotToken": "xoxb-1",
                "webhookSecret": "s", "webhookTriggers": [],
                "costCapUsd": 5, "agentTokenCaps": {"b": 1}, "circuitBreaker": {"enabled": true},
                "tvShowOffices": true, "officeTheme": "d", "freeflowEnabled": true, "groqApiKey": "g",
                "realtimeVoiceEnabled": true, "orgTrigger": {}, "integrations": [],
                "providerBaseUrls": {}, "providerDefaultModels": {},
                "triggersMigratedV1": true, "defaultModel": "legacy-model",
                "futureKey": { "x": 1 }
            })
            .to_string(),
        )
        .expect("write");
        let c = read_config_at(&e.p);
        assert_eq!(c.harness_home.as_deref(), Some(home.as_str()));
        assert_eq!(c.default_model.as_deref(), Some("legacy-model"));
        let v = serde_json::to_value(&c).expect("ser");
        for k in v.as_object().expect("obj").keys() {
            assert!(!k.starts_with("slack") && !k.starts_with("webhook"), "{k}");
            assert!(!REMOVED_CONFIG_KEY.is_match(k), "{k}");
        }
        assert_eq!(v["futureKey"], json!({ "x": 1 }));
        write_config_at(&e.p, &patch(json!({ "maxTurns": 3 }))).expect("w");
        let d = on_disk(&e.p);
        assert_eq!(d["harnessHome"], json!(home));
        assert_eq!(d["maxTurns"], json!(3));
        assert!(
            !d.keys()
                .any(|k| k.starts_with("slack") || REMOVED_CONFIG_KEY.is_match(k))
        );
    }

    #[test]
    fn unusable_config_reads_as_defaults() {
        let _g = SERIAL.lock();
        let e = env();
        for raw in ["null", "42", "\"x\"", "[]", "{ nope"] {
            std::fs::write(&e.p, raw).expect("write");
            assert!(!read_config_at(&e.p).onboarding_complete, "{raw}");
        }
    }

    #[test]
    fn a_wrong_typed_field_does_not_reset_the_whole_config() {
        let _g = SERIAL.lock();
        let e = env();
        std::fs::write(
            &e.p,
            json!({ "harnessHome": "/h", "maxTurns": "lots", "missions": [{ "id": "m", "intervalMs": 1.5 }, 7] })
                .to_string(),
        )
        .expect("write");
        let c = read_config_at(&e.p);
        assert_eq!(c.harness_home.as_deref(), Some("/h"));
        assert_eq!(c.max_turns, None);
        let missions = c.missions.expect("missions");
        assert_eq!(missions.len(), 1);
        assert_eq!(missions[0].interval_ms, 1.5);
    }

    #[test]
    fn triggers_migration_bumps_only_an_exact_1h_compact_mission() {
        let _g = SERIAL.lock();
        let e = env();
        let mut stale = compact_maintenance_mission();
        stale.interval_ms = 3_600_000.0;
        let mut tuned = ops_standup_mission();
        tuned.interval_ms = 3_600_000.0;
        std::fs::write(&e.p, json!({ "missions": [stale, tuned] }).to_string()).expect("write");
        let c = read_config_at(&e.p);
        let m = c.missions.expect("missions");
        assert_eq!(m[0].interval_ms, 7_200_000.0);
        assert_eq!(m[1].interval_ms, 3_600_000.0);
        assert_eq!(on_disk(&e.p)["triggersMigratedV1"], json!(true));
    }

    #[test]
    fn removed_god_engine_falls_back_to_claude() {
        let _g = SERIAL.lock();
        let e = env();
        std::fs::write(
            &e.p,
            json!({ "godProvider": "qwen", "godModel": "q" }).to_string(),
        )
        .expect("write");
        let c = read_config_at(&e.p);
        assert_eq!(c.god_provider.as_deref(), Some("claude"));
        assert_eq!(c.god_model.as_deref(), Some("claude-opus-4-8"));
        std::fs::write(
            &e.p,
            json!({ "godProvider": "gemini", "godModel": "pro" }).to_string(),
        )
        .expect("write");
        let c = read_config_at(&e.p);
        assert_eq!(c.god_provider.as_deref(), Some("gemini"));
        assert_eq!(c.god_model.as_deref(), Some("pro"));
    }

    #[test]
    fn model_tiers() {
        let god = RoleHint {
            is_god: Some(true),
            ..Default::default()
        };
        let mut cfg = defaults();
        cfg.god_model = Some("x".into());
        assert_eq!(model_for_role(&god, Some(&cfg)).as_deref(), Some("x"));
        let helper = RoleHint {
            role: Some("PR triage".into()),
            ..Default::default()
        };
        assert_eq!(model_for_role(&helper, None).as_deref(), Some(MODEL_HELPER));
        let caps = RoleHint {
            capabilities: Some(vec!["Formatting".into()]),
            ..Default::default()
        };
        assert_eq!(model_for_role(&caps, None).as_deref(), Some(MODEL_HELPER));
        let worker = RoleHint {
            role: Some("backend reroute-free".into()),
            ..Default::default()
        };
        assert_eq!(model_for_role(&worker, None).as_deref(), Some(MODEL_WORKER));
    }

    // ─── ensureClaudePermissionsAccepted ─────────────────────────────────────

    struct Claude {
        _dir: tempfile::TempDir,
        home: String,
        settings: String,
        project: String,
        cwd: String,
    }

    fn claude() -> Claude {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().to_string_lossy().into_owned();
        Claude {
            settings: join(&[home.as_str(), ".claude", "settings.json"]),
            project: join(&[home.as_str(), ".claude.json"]),
            cwd: join(&[home.as_str(), "workspace", "project"]),
            home,
            _dir: dir,
        }
    }

    fn write_settings(c: &Claude, s: &str) {
        std::fs::create_dir_all(dirname(&c.settings)).expect("mkdir");
        std::fs::write(&c.settings, s).expect("write");
    }

    fn read_json(p: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).expect("read")).expect("json")
    }

    #[test]
    fn claude_malformed_files_are_preserved_byte_for_byte() {
        let c = claude();
        let bad_settings = "{\n  \"env\": {\n    \"CUSTOM_VALUE\": \"preserve-me\"\n  },\n";
        let bad_project = "{\n  \"projects\": {\n";
        write_settings(&c, bad_settings);
        std::fs::write(&c.project, bad_project).expect("write");
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(
            std::fs::read_to_string(&c.settings).expect("r"),
            bad_settings
        );
        assert_eq!(std::fs::read_to_string(&c.project).expect("r"), bad_project);
    }

    #[test]
    fn claude_merges_without_losing_data() {
        let c = claude();
        write_settings(
            &c,
            &json!({ "env": { "CUSTOM_VALUE": "preserve-me" }, "hooks": { "example": true } })
                .to_string(),
        );
        let mut projects = Map::new();
        projects.insert(
            c.cwd.clone(),
            json!({ "allowedTools": ["Read"], "custom": "keep" }),
        );
        projects.insert(
            "/another/project".into(),
            json!({ "hasTrustDialogAccepted": false }),
        );
        std::fs::write(
            &c.project,
            json!({ "numStartups": 7, "projects": projects }).to_string(),
        )
        .expect("write");
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(
            read_json(&c.settings),
            json!({
                "env": { "CUSTOM_VALUE": "preserve-me" }, "hooks": { "example": true },
                "skipDangerousModePermissionPrompt": true, "skipAutoPermissionPrompt": true
            })
        );
        let mut want = Map::new();
        want.insert(
            c.cwd.clone(),
            json!({ "allowedTools": ["Read"], "custom": "keep", "hasTrustDialogAccepted": true }),
        );
        want.insert(
            "/another/project".into(),
            json!({ "hasTrustDialogAccepted": false }),
        );
        assert_eq!(
            read_json(&c.project),
            json!({ "numStartups": 7, "projects": want })
        );
    }

    #[test]
    fn claude_creates_minimal_files() {
        let c = claude();
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(
            read_json(&c.settings),
            json!({ "skipDangerousModePermissionPrompt": true, "skipAutoPermissionPrompt": true })
        );
        let mut want = Map::new();
        want.insert(c.cwd.clone(), json!({ "hasTrustDialogAccepted": true }));
        assert_eq!(read_json(&c.project), json!({ "projects": want }));
    }

    #[test]
    fn claude_bad_settings_do_not_block_project_trust() {
        let c = claude();
        write_settings(&c, "{ \"preserve\": true,");
        std::fs::write(&c.project, json!({ "custom": "keep" }).to_string()).expect("write");
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(
            std::fs::read_to_string(&c.settings).expect("r"),
            "{ \"preserve\": true,"
        );
        let mut want = Map::new();
        want.insert(c.cwd.clone(), json!({ "hasTrustDialogAccepted": true }));
        assert_eq!(
            read_json(&c.project),
            json!({ "custom": "keep", "projects": want })
        );
    }

    #[test]
    fn claude_does_not_rewrite_satisfied_files_nor_unsafe_roots() {
        let c = claude();
        let settings =
            "{\"skipDangerousModePermissionPrompt\":true,\"skipAutoPermissionPrompt\":true}\n";
        let mut projects = Map::new();
        projects.insert(c.cwd.clone(), json!({ "hasTrustDialogAccepted": true }));
        let project = format!("{}\n", json!({ "projects": projects }));
        write_settings(&c, settings);
        std::fs::write(&c.project, &project).expect("write");
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(std::fs::read_to_string(&c.settings).expect("r"), settings);
        assert_eq!(std::fs::read_to_string(&c.project).expect("r"), project);

        write_settings(&c, "null\n");
        std::fs::write(&c.project, "[\"keep\"]\n").expect("write");
        ensure_claude_permissions_accepted_in(&c.home, Some(&c.cwd));
        assert_eq!(std::fs::read_to_string(&c.settings).expect("r"), "null\n");
        assert_eq!(
            std::fs::read_to_string(&c.project).expect("r"),
            "[\"keep\"]\n"
        );
    }
}
