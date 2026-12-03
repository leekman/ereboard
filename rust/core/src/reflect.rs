//! Port of `src/main/reflect.ts`: the MemoryReflector, the CONDENSE half of the janitor.
//! Oversized `agents/<id>/memory.md` files are rewritten into a bounded 3-region shape
//! (pinned facts, one rolling summary, newest K sections) via a hidden Haiku session,
//! behind backup-first → verify-don't-trust → atomic swap.
//!
//! API publique :
//! - `ReflectSettings`, `ReflectResult`, `Section`, `Parsed`, `Summary`, `Verdict`
//! - `MemoryReflector::new(get_home, get_command, get_settings, append_log)`, `start()`,
//!   `stop()`, `reflect_now(only_id) -> Vec<ReflectResult>` (BLOCKING: one hidden claude
//!   session per condensed file)
//! - pure helpers: `count_sections`, `parse_memory`, `pinned_lines`, `merge_pinned`,
//!   `rebuild`, `verify`, `parse_summary`

use crate::hidden_claude::{HiddenClaudeOptions, HiddenClaudeResult, run_hidden_claude};
use crate::path_util::{dirname, join};
use parking_lot::Mutex;
use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread::JoinHandle;
use std::time::Duration;

/// Total memory.md budget — mirrors the janitor's CONTEXT_BUDGET_BYTES (128 KB).
const BUDGET_BYTES: f64 = 131_072.0;
const CONDENSE_MODEL: &str = "claude-haiku-4-5";
const DEFAULT_TIMEOUT_MS: u64 = 180_000;

const PINNED_HEADING: &str = "## 📌 Durable facts (pinned — never condensed)";
const CONDENSED_HEADING: &str = "## 🗜 Condensed history";
const RECENT_HEADING: &str = "## Recent";

const CONDENSED_MARKER: &str = "<<<CONDENSED>>>";
const HOIST_MARKER: &str = "<<<HOIST>>>";
const END_MARKER: &str = "<<<END>>>";
const HOIST_BULLET_PREFIX: &str = "- ";
const SUMMARY_MARKERS: [&str; 3] = [CONDENSED_MARKER, HOIST_MARKER, END_MARKER];

fn condense_system() -> String {
    [
        "You are compacting one AI agent's long-term memory file. You will receive:".to_string(),
        "(A) the current CONDENSED summary, (B) older RECENT sections being evicted,".into(),
        "(C) the PINNED durable-facts block (for context only — do not rewrite it).".into(),
        "Output exactly one block in this format:".into(),
        CONDENSED_MARKER.into(),
        "<free-form condensed summary>".into(),
        HOIST_MARKER.into(),
        format!("{HOIST_BULLET_PREFIX}<new durable fact, one per line>"),
        END_MARKER.into(),
        "RULES:".into(),
        "- The condensed section = a single bounded summary of (A)+(B). Re-summarize (A) together"
            .into(),
        "  with (B) so the result does not grow unbounded. Target <= 1500 words. Preserve".into(),
        "  every decision, root cause, protocol, file path, commit SHA, and numeric result.".into(),
        "  Drop routine standup chatter, resolved blockers, and superseded plans.".into(),
        "- Write the condensed section as literal free-form text; do not JSON-encode or escape it."
            .into(),
        "- The hoist section = any NEW high-importance durable fact found in (B) that belongs"
            .into(),
        "  in the pinned block and is not already in (C). Prefix every fact with \"- \".".into(),
        "- Leave the hoist section empty when there are no new durable facts.".into(),
        format!(
            "- {} must each appear exactly once on a line by itself,",
            SUMMARY_MARKERS.join(", ")
        ),
        "  in that order. Never copy these marker strings into either section.".into(),
        "- Output ONLY the framed block. No surrounding prose or code fence.".into(),
    ]
    .join("\n")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReflectSettings {
    pub enabled: bool,
    pub interval_ms: u64,
    pub byte_trigger_pct: f64,
    pub section_trigger: usize,
    pub recent_keep: usize,
    pub min_bytes: u64,
}

/// A `## ` section: its heading line and the body text beneath it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    pub body: String,
}

/// A parsed memory.md split into the three regions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub header: String,
    pub pinned: Option<String>,
    pub condensed: Option<String>,
    pub recent: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReflectResult {
    pub id: String,
    pub condensed: bool,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub condensed: String,
    pub hoist: Vec<String>,
}

type HomeFn = Arc<dyn Fn() -> Option<String> + Send + Sync>;
type CommandFn = Arc<dyn Fn() -> String + Send + Sync>;
type SettingsFn = Arc<dyn Fn() -> ReflectSettings + Send + Sync>;
type LogFn = Arc<dyn Fn(Value) + Send + Sync>;
/// The hidden-session runner (`run_hidden_claude`), swappable in tests.
type RunnerFn = Arc<dyn Fn(&str, HiddenClaudeOptions) -> HiddenClaudeResult + Send + Sync>;

struct Inner {
    get_home: HomeFn,
    get_command: CommandFn,
    get_settings: SettingsFn,
    append_log: LogFn,
    runner: RunnerFn,
    reflecting: AtomicBool,
}

pub struct MemoryReflector {
    inner: Arc<Inner>,
    started: bool,
    stop_flag: Arc<AtomicBool>,
    timer: Option<JoinHandle<()>>,
}

impl MemoryReflector {
    pub fn new(
        get_home: HomeFn,
        get_command: CommandFn,
        get_settings: SettingsFn,
        append_log: LogFn,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                get_home,
                get_command,
                get_settings,
                append_log,
                runner: Arc::new(run_hidden_claude),
                reflecting: AtomicBool::new(false),
            }),
            started: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
            timer: None,
        }
    }

    #[cfg(test)]
    fn with_runner(mut self, runner: RunnerFn) -> Self {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.runner = runner;
        }
        self
    }

    /// Start the interval loop (first scan one interval out, never under 60 s).
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        if !(self.inner.get_settings)().enabled {
            return;
        }
        if (self.inner.get_home)().is_none() {
            return;
        }
        self.started = true;
        let ms = 60_000u64.max((self.inner.get_settings)().interval_ms);
        let inner = self.inner.clone();
        let stop = Arc::new(AtomicBool::new(false));
        self.stop_flag = stop.clone();
        // setInterval stand-in: a detached thread that wakes every `ms` until stopped.
        self.timer = Some(std::thread::spawn(move || {
            let tick = Duration::from_millis(200);
            let mut waited = 0u64;
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(tick);
                waited += tick.as_millis() as u64;
                if waited >= ms {
                    waited = 0;
                    if !stop.load(Ordering::SeqCst) {
                        reflect_now(&inner, None);
                    }
                }
            }
        }));
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.timer = None;
        self.started = false;
    }

    /// Reflect every agent whose memory crossed a threshold (or just `only_id`, which
    /// skips the trigger), one at a time. Serialized: an overlapping call returns `[]`.
    pub fn reflect_now(&self, only_id: Option<&str>) -> Vec<ReflectResult> {
        reflect_now(&self.inner, only_id)
    }
}

impl Drop for MemoryReflector {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

fn file_size(p: &str) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.len())
}

fn reflect_now(inner: &Inner, only_id: Option<&str>) -> Vec<ReflectResult> {
    let Some(home) = (inner.get_home)() else {
        return vec![];
    };
    if inner.reflecting.load(Ordering::SeqCst) {
        return vec![];
    }
    let agents_dir = join(&[home.as_str(), "hive", "agents"]);
    if !Path::new(&agents_dir).exists() {
        return vec![];
    }
    let settings = (inner.get_settings)();
    let Ok(rd) = std::fs::read_dir(&agents_dir) else {
        return vec![];
    };
    let mut ids: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    if let Some(only) = only_id.filter(|o| !o.is_empty()) {
        ids.retain(|id| id == only);
    }
    // Test-and-set in one step: the timer thread and a manual IPC call may race here,
    // where the original's single JS thread could not.
    if inner
        .reflecting
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return vec![];
    }
    // `finally { this.reflecting = false }`, panics included.
    struct Release<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release(&inner.reflecting);
    let mut results = Vec::new();
    for id in ids {
        let mem = join(&[agents_dir.as_str(), &id, "memory.md"]);
        if !Path::new(&mem).exists() {
            continue;
        }
        let Some(bytes) = file_size(&mem) else {
            continue;
        };
        if only_id.is_none_or(str::is_empty) && !should_condense(bytes, &mem, &settings) {
            continue;
        }
        // `readFileSync(mem, 'utf8')` decodes invalid bytes as U+FFFD.
        let Ok(raw) = std::fs::read(&mem) else {
            continue;
        };
        let text = String::from_utf8_lossy(&raw).into_owned();
        results.push(condense(inner, &home, &id, &mem, &text, &settings));
    }
    results
}

/// `String(e)` of a thrown `Error`: `Error: <message>`.
fn js_error(e: &dyn std::fmt::Display) -> String {
    format!("Error: {e}")
}

fn should_condense(bytes: u64, mem: &str, s: &ReflectSettings) -> bool {
    if bytes < s.min_bytes {
        return false;
    }
    if bytes as f64 > (BUDGET_BYTES * s.byte_trigger_pct) / 100.0 {
        return true;
    }
    match std::fs::read(mem) {
        Ok(t) => count_sections(&String::from_utf8_lossy(&t)) > s.section_trigger,
        Err(_) => false,
    }
}

fn result(
    id: &str,
    condensed: bool,
    reason: &str,
    old: usize,
    new: Option<usize>,
) -> ReflectResult {
    ReflectResult {
        id: id.to_string(),
        condensed,
        reason: reason.to_string(),
        old_bytes: Some(old),
        new_bytes: new,
    }
}

fn condense(
    inner: &Inner,
    home: &str,
    id: &str,
    mem: &str,
    text: &str,
    s: &ReflectSettings,
) -> ReflectResult {
    let old_bytes = text.len();
    let parsed = parse_memory(text);
    let keep_count = s.recent_keep.max(1);
    let n = parsed.recent.len();
    let keep: Vec<Section> = parsed.recent[n.saturating_sub(keep_count)..].to_vec();
    let evict: Vec<Section> = parsed.recent[..n.saturating_sub(keep_count)].to_vec();
    if evict.is_empty() {
        return result(id, false, "nothing-to-evict", old_bytes, None);
    }

    // 1) BACK UP first.
    let stamp = utc_stamp();
    let backup = join(&[home, "hive", "backups", stamp.as_str(), id, "memory.md"]);
    if let Err(e) =
        std::fs::create_dir_all(dirname(&backup)).and_then(|_| std::fs::copy(mem, &backup))
    {
        log_abort(inner, id, "backup-failed", Some(&js_error(&e)), None);
        return result(id, false, "backup-failed", old_bytes, None);
    }

    // 2) SUMMARIZE.
    let summary = match summarize(
        inner,
        home,
        parsed.condensed.as_deref(),
        &evict,
        parsed.pinned.as_deref(),
    ) {
        Ok(s) => s,
        Err(e) => {
            log_abort(inner, id, "summarize-failed", Some(&js_error(&e)), None);
            return result(id, false, "summarize-failed", old_bytes, None);
        }
    };

    // 3) REBUILD.
    let old_pinned_lines = pinned_lines(parsed.pinned.as_deref());
    let merged_pinned = merge_pinned(&old_pinned_lines, &summary.hoist);
    let rebuilt = rebuild(&parsed.header, &merged_pinned, &summary.condensed, &keep);
    let new_bytes = rebuilt.len();

    // 4) VERIFY.
    if let Err(reason) = verify(
        &rebuilt,
        new_bytes,
        old_bytes,
        &old_pinned_lines,
        &merged_pinned,
        &summary.condensed,
        &keep,
    ) {
        let mut extra = Map::new();
        extra.insert("oldBytes".into(), json!(old_bytes));
        extra.insert("newBytes".into(), json!(new_bytes));
        log_abort(inner, id, &reason, None, Some(extra));
        return result(id, false, &reason, old_bytes, Some(new_bytes));
    }

    // 5) ATOMIC SWAP.
    if let Err(e) = atomic_write(mem, &rebuilt) {
        let mut extra = Map::new();
        extra.insert("oldBytes".into(), json!(old_bytes));
        extra.insert("newBytes".into(), json!(new_bytes));
        log_abort(inner, id, "swap-failed", Some(&js_error(&e)), Some(extra));
        return result(id, false, "swap-failed", old_bytes, Some(new_bytes));
    }

    (inner.append_log)(json!({
        "kind": "condense", "agentId": id, "oldBytes": old_bytes, "newBytes": new_bytes,
        "evicted": evict.len(), "kept": keep.len(), "hoisted": summary.hoist.len(), "backup": backup
    }));
    result(id, true, "condensed", old_bytes, Some(new_bytes))
}

fn log_abort(
    inner: &Inner,
    id: &str,
    reason: &str,
    detail: Option<&str>,
    extra: Option<Map<String, Value>>,
) {
    let mut ev = Map::new();
    ev.insert("kind".into(), json!("condense-abort"));
    ev.insert("agentId".into(), json!(id));
    ev.insert("reason".into(), json!(reason));
    if let Some(d) = detail.filter(|d| !d.is_empty()) {
        ev.insert("detail".into(), json!(d));
    }
    if let Some(x) = extra {
        ev.extend(x);
    }
    (inner.append_log)(Value::Object(ev));
}

fn summarize(
    inner: &Inner,
    home: &str,
    condensed: Option<&str>,
    evict: &[Section],
    pinned: Option<&str>,
) -> Result<Summary, String> {
    let evict_text = evict
        .iter()
        .map(|s| format!("{}\n{}", s.heading, s.body))
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string();
    let or = |v: Option<&str>, d: &str| {
        v.map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    let prompt = [
        condense_system(),
        String::new(),
        "--- INPUT ---".into(),
        "(A) CURRENT CONDENSED SUMMARY:".into(),
        or(condensed, "(none yet)"),
        String::new(),
        "(B) OLDER SECTIONS BEING EVICTED:".into(),
        if evict_text.is_empty() {
            "(none)".into()
        } else {
            evict_text
        },
        String::new(),
        "(C) PINNED DURABLE FACTS (context only — do not rewrite):".into(),
        or(pinned, "(none)"),
    ]
    .join("\n");
    let res = (inner.runner)(
        &prompt,
        HiddenClaudeOptions {
            model: CONDENSE_MODEL.into(),
            cwd: home.into(),
            command: Some((inner.get_command)()),
            disallowed_tools: Some(vec![
                "Edit".into(),
                "Write".into(),
                "NotebookEdit".into(),
                "Bash".into(),
            ]),
            timeout_ms: Some(DEFAULT_TIMEOUT_MS),
            ..Default::default()
        },
    );
    let text = match (res.ok, res.text) {
        (true, Some(t)) if !t.is_empty() => t,
        _ => {
            return Err(res
                .error
                .unwrap_or_else(|| "condense: hidden session returned no text".into()));
        }
    };
    parse_summary(&text).ok_or_else(|| "condense: response contained no parseable summary".into())
}

// ─── pure helpers ──────────────────────────────────────────────────────────────

static SECTION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^##\s").expect("static regex"));

fn is_section_line(l: &str) -> bool {
    l.strip_prefix("##")
        .and_then(|r| r.chars().next())
        .is_some_and(char::is_whitespace)
}

/// Count level-2 (`## `) headings.
pub fn count_sections(text: &str) -> usize {
    SECTION_RE.find_iter(text).count()
}

/// Split a memory.md into header + the three regions.
pub fn parse_memory(text: &str) -> Parsed {
    let lines: Vec<&str> = text.split('\n').collect();
    let first = lines
        .iter()
        .position(|l| is_section_line(l))
        .unwrap_or(lines.len());
    let header = lines[..first].join("\n").trim_end().to_string();
    let mut sections: Vec<Section> = Vec::new();
    let mut cur: Option<Section> = None;
    for line in &lines[first..] {
        if is_section_line(line) {
            if let Some(c) = cur.take() {
                sections.push(c);
            }
            cur = Some(Section {
                heading: line.to_string(),
                body: String::new(),
            });
        } else if let Some(c) = cur.as_mut() {
            if !c.body.is_empty() {
                c.body.push('\n');
            }
            c.body.push_str(line);
        }
    }
    if let Some(c) = cur {
        sections.push(c);
    }
    let mut pinned = None;
    let mut condensed = None;
    let mut recent = Vec::new();
    for s in sections {
        let h = s.heading.trim();
        if h.starts_with("## 📌") {
            pinned = Some(s.body.trim_end().to_string());
        } else if h.starts_with("## 🗜") {
            condensed = Some(s.body.trim_end().to_string());
        } else if h == RECENT_HEADING {
        } else {
            recent.push(s);
        }
    }
    Parsed {
        header,
        pinned,
        condensed,
        recent,
    }
}

/// Non-empty, trimmed lines of the pinned block. (An empty block counts as absent, as
/// the original's `if (!pinned)`.)
pub fn pinned_lines(pinned: Option<&str>) -> Vec<String> {
    match pinned {
        Some(p) if !p.is_empty() => p
            .split('\n')
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
        _ => vec![],
    }
}

/// Append hoisted durable facts to the pinned set, skipping any already present.
pub fn merge_pinned(old_lines: &[String], hoist: &[String]) -> Vec<String> {
    let mut out = old_lines.to_vec();
    for raw in hoist {
        let line = raw.trim();
        if !line.is_empty() && !out.iter().any(|l| l == line) {
            out.push(line.to_string());
        }
    }
    out
}

/// Reassemble the canonical 3-region file.
pub fn rebuild(header: &str, pinned: &[String], condensed: &str, keep: &[Section]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !header.trim().is_empty() {
        parts.push(header.trim().to_string());
    }
    parts.push(PINNED_HEADING.into());
    parts.push(if pinned.is_empty() {
        "_(none yet)_".into()
    } else {
        pinned.join("\n")
    });
    parts.push(CONDENSED_HEADING.into());
    parts.push(condensed.trim().into());
    parts.push(RECENT_HEADING.into());
    for s in keep {
        parts.push(format!("{}\n{}", s.heading, s.body).trim_end().to_string());
    }
    parts.join("\n\n") + "\n"
}

/// The verify-don't-trust gate: `Err(reason)` rejects the rewrite.
pub fn verify(
    rebuilt: &str,
    new_bytes: usize,
    old_bytes: usize,
    old_pinned_lines: &[String],
    merged_pinned: &[String],
    condensed: &str,
    keep: &[Section],
) -> Result<(), String> {
    let re = parse_memory(rebuilt);
    let (Some(pinned), Some(_)) = (re.pinned.as_deref(), re.condensed.as_deref()) else {
        return Err("structure-missing-region".into());
    };
    if new_bytes <= 200 {
        return Err("too-small".into());
    }
    if condensed.trim().is_empty() {
        return Err("empty-condensed".into());
    }
    if (new_bytes as f64) >= old_bytes as f64 * 0.95 {
        return Err("not-smaller".into());
    }
    let new_pinned = pinned_lines(Some(pinned));
    if old_pinned_lines.iter().any(|l| !new_pinned.contains(l)) {
        return Err("pinned-line-dropped".into());
    }
    if merged_pinned.iter().any(|l| !new_pinned.contains(l)) {
        return Err("pinned-merge-mismatch".into());
    }
    if re.recent.len() != keep.len() {
        return Err("recent-count-mismatch".into());
    }
    for (k, r) in keep.iter().zip(&re.recent) {
        let a = format!("{}\n{}", k.heading, k.body);
        let b = format!("{}\n{}", r.heading, r.body);
        if a.trim_end() != b.trim_end() {
            return Err("recent-section-altered".into());
        }
    }
    Ok(())
}

fn unwrap_cli_envelope(raw: &str) -> String {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(o)) => {
            if let Some(Value::String(r)) = o.get("result") {
                r.clone()
            } else if let Some(Value::String(t)) = o.get("text") {
                t.clone()
            } else {
                raw.to_string()
            }
        }
        _ => raw.to_string(),
    }
}

static FENCE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^```[A-Za-z0-9_-]*\s*$").expect("static regex"));

fn strip_outer_code_fence(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    if !FENCE_OPEN.is_match(lines[0].trim()) {
        return Some(text.to_string());
    }
    if lines.len() < 2 || lines[lines.len() - 1].trim() != "```" {
        return None;
    }
    Some(lines[1..lines.len() - 1].join("\n").trim().to_string())
}

fn is_marker_line(line: &str, marker: &str) -> bool {
    line.trim() == marker
}

fn has_framed_marker(text: &str) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    SUMMARY_MARKERS
        .iter()
        .any(|m| lines.iter().any(|l| is_marker_line(l, m)))
}

fn find_unique_marker_line(lines: &[&str], marker: &str) -> Option<usize> {
    let mut found = None;
    for (i, l) in lines.iter().enumerate() {
        if !is_marker_line(l, marker) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(i);
    }
    found
}

fn parse_framed_summary(text: &str) -> Option<Summary> {
    let lines: Vec<&str> = text.split('\n').collect();
    let c = find_unique_marker_line(&lines, CONDENSED_MARKER)?;
    let h = find_unique_marker_line(&lines, HOIST_MARKER)?;
    let e = find_unique_marker_line(&lines, END_MARKER)?;
    if c != 0 || e != lines.len() - 1 {
        return None;
    }
    if !(c < h && h < e) {
        return None;
    }
    let condensed = lines[c + 1..h].join("\n").trim().to_string();
    if condensed.is_empty() {
        return None;
    }
    let mut hoist = Vec::new();
    for line in &lines[h + 1..e] {
        let bullet = line.trim();
        if bullet.is_empty() {
            continue;
        }
        let fact = bullet.strip_prefix(HOIST_BULLET_PREFIX)?.trim();
        if fact.is_empty() {
            return None;
        }
        hoist.push(fact.to_string());
    }
    Some(Summary { condensed, hoist })
}

fn parse_legacy_json_summary(text: &str) -> Option<Summary> {
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let condensed = o.get("condensed")?.as_str()?;
    if condensed.trim().is_empty() {
        return None;
    }
    let hoist = o
        .get("hoist")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    Some(Summary {
        condensed: condensed.to_string(),
        hoist,
    })
}

/// Pull `{condensed, hoist}` out of CLI output: the literal-text frame, or valid legacy
/// JSON. Any partial frame fails closed.
pub fn parse_summary(stdout: &str) -> Option<Summary> {
    let raw = stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let unwrapped = unwrap_cli_envelope(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string();
    if unwrapped.is_empty() {
        return None;
    }
    let inner = strip_outer_code_fence(&unwrapped)?;
    if inner.is_empty() {
        return None;
    }
    if has_framed_marker(&inner) {
        return parse_framed_summary(&inner);
    }
    parse_legacy_json_summary(&inner)
}

/// `20260606T110912Z`.
fn utc_stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

static TMP_LOCK: Mutex<()> = Mutex::new(());

/// Write atomically: temp sibling → fsync (best-effort) → rename over target.
fn atomic_write(path: &str, text: &str) -> std::io::Result<()> {
    let _g = TMP_LOCK.lock();
    let suffix: String = rand::rng()
        .sample_iter(rand::distr::Alphanumeric)
        .take(8)
        .map(|c| (c as char).to_ascii_lowercase())
        .collect();
    let tmp = format!("{path}.tmp-{suffix}");
    std::fs::write(&tmp, text)?;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&tmp)
    {
        let _ = f.flush();
        let _ = f.sync_all();
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(c: &str, hoist: &[&str]) -> String {
        let mut v = vec![
            CONDENSED_MARKER.to_string(),
            c.to_string(),
            HOIST_MARKER.to_string(),
        ];
        v.extend(hoist.iter().map(|f| format!("- {f}")));
        v.push(END_MARKER.into());
        v.join("\n")
    }
    fn sum(c: &str, h: &[&str]) -> Option<Summary> {
        Some(Summary {
            condensed: c.into(),
            hoist: h.iter().map(|s| s.to_string()).collect(),
        })
    }

    // ── reflect-summary.test.cjs ──
    #[test]
    fn parses_framed_contract() {
        assert_eq!(
            parse_summary(&frame("A bounded summary.", &["fact one", "fact two"])),
            sum("A bounded summary.", &["fact one", "fact two"])
        );
        assert_eq!(
            parse_summary(&frame("No durable facts.", &[])),
            sum("No durable facts.", &[])
        );
    }

    #[test]
    fn framed_text_is_literal() {
        let c = [
            "Mode is \"plan\" and the repo is C:\\D\\ai-agent\\src\\main.",
            "Use `npm run build` and preserve config = {\"mode\":\"safe\"}.",
            "A truncated JSON fragment is still memory content: {\"foo\": \"bar\"",
            "```ts",
            "const path = \"C:\\\\work\\\\repo\";",
            "```",
        ]
        .join("\n");
        assert_eq!(
            parse_summary(&frame(&c, &["Preserve quoted Windows paths"])),
            sum(&c, &["Preserve quoted Windows paths"])
        );
    }

    #[test]
    fn crlf_and_envelopes() {
        let out = frame("line one\nline two", &["durable"]);
        let exp = sum("line one\nline two", &["durable"]);
        assert_eq!(parse_summary(&out.replace('\n', "\r\n")), exp);
        assert_eq!(parse_summary(&json!({ "result": out }).to_string()), exp);
        assert_eq!(parse_summary(&json!({ "text": out }).to_string()), exp);
    }

    #[test]
    fn outer_fence_only() {
        let c = ["Keep this example:", "```json", "{\"ok\": true}", "```"].join("\n");
        let out = frame(&c, &[]);
        for tag in ["", "text", "json"] {
            assert_eq!(
                parse_summary(&format!("```{tag}\n{out}\n```")),
                sum(&c, &[])
            );
        }
    }

    #[test]
    fn rejects_bad_frames() {
        let (c, h, e) = (CONDENSED_MARKER, HOIST_MARKER, END_MARKER);
        let invalid = [
            format!("summary\n{h}\n{e}"),
            format!("{c}\nsummary\n{e}"),
            format!("{c}\nsummary\n{h}"),
            format!("{c}\nsummary\n{c}\n{h}\n{e}"),
            format!("{c}\nsummary\n{h}\n{h}\n{e}"),
            format!("{c}\nsummary\n{h}\n{e}\n{e}"),
            format!("{h}\n{c}\nsummary\n{e}"),
            format!("Here is the summary:\n{}", frame("summary", &[])),
            format!("{}\nHope this helps.", frame("summary", &[])),
            format!("{c}\n \n{h}\n{e}"),
            format!("{c}\nsummary\n{h}\nnot a bullet\n{e}"),
            format!("{c}\nsummary\n{h}\n- \n{e}"),
            format!("```text\n{}", frame("summary", &[])),
        ];
        for o in &invalid {
            assert_eq!(parse_summary(o), None, "{o}");
        }
    }

    #[test]
    fn legacy_json() {
        let legacy = json!({ "condensed": "legacy summary", "hoist": ["fact", 42, null] });
        let exp = sum("legacy summary", &["fact"]);
        assert_eq!(parse_summary(&legacy.to_string()), exp);
        assert_eq!(
            parse_summary(&json!({ "result": legacy.to_string() }).to_string()),
            exp
        );
        assert_eq!(parse_summary(&format!("```json\n{legacy}\n```")), exp);
        assert_eq!(
            parse_summary(&json!({ "condensed": "legacy summary" }).to_string()),
            sum("legacy summary", &[])
        );
        for o in [
            "",
            "random text",
            "{{{{",
            "{\"condensed\":\"unfinished\",\"hoist\":[]",
            r#"{"condensed":"C:\work","hoist":[]}"#,
            "{\"condensed\":\"line one\nline two\",\"hoist\":[]}",
            "{\"hoist\":[]}",
            "{\"condensed\":\"   \",\"hoist\":[]}",
        ] {
            assert_eq!(parse_summary(o), None, "{o}");
        }
    }

    // ── structure helpers ──
    fn memory(n: usize) -> String {
        let mut s = String::from(
            "# Memory — alice\n\nintro\n\n## 📌 Durable facts (pinned — never condensed)\n- keep me\n\n",
        );
        for i in 0..n {
            s.push_str(&format!(
                "## Session {i}\n{}\n\n",
                "lorem ipsum dolor sit amet ".repeat(40)
            ));
        }
        s
    }

    #[test]
    fn parse_and_rebuild_round_trip() {
        let p = parse_memory(&memory(3));
        assert_eq!(p.header, "# Memory — alice\n\nintro");
        assert_eq!(p.pinned.as_deref(), Some("- keep me"));
        assert_eq!(p.condensed, None);
        assert_eq!(p.recent.len(), 3);
        assert_eq!(count_sections(&memory(3)), 4);
        assert_eq!(count_sections("# H1\n### deep\n##x"), 0);
        let merged = merge_pinned(
            &pinned_lines(p.pinned.as_deref()),
            &["- keep me".into(), " new ".into(), "".into()],
        );
        assert_eq!(merged, ["- keep me", "new"]);
        let r = rebuild(&p.header, &merged, "summary", &p.recent[2..]);
        let back = parse_memory(&r);
        assert_eq!(back.condensed.as_deref(), Some("summary"));
        assert_eq!(back.recent.len(), 1);
        assert_eq!(back.recent[0].heading, p.recent[2].heading);
        assert_eq!(back.recent[0].body.trim_end(), p.recent[2].body.trim_end());
        assert_eq!(
            rebuild("", &[], "c", &[]),
            format!(
                "{PINNED_HEADING}\n\n_(none yet)_\n\n{CONDENSED_HEADING}\n\nc\n\n{RECENT_HEADING}\n"
            )
        );
    }

    #[test]
    fn verify_gate() {
        let p = parse_memory(&memory(4));
        let old = memory(4).len();
        let keep = p.recent[3..].to_vec();
        let pins = pinned_lines(p.pinned.as_deref());
        let r = rebuild(&p.header, &pins, "short summary", &keep);
        assert_eq!(
            verify(&r, r.len(), old, &pins, &pins, "short summary", &keep),
            Ok(())
        );
        assert_eq!(
            verify(&r, r.len(), r.len(), &pins, &pins, "x", &keep),
            Err("not-smaller".into())
        );
        assert_eq!(
            verify(&r, 100, old, &pins, &pins, "x", &keep),
            Err("too-small".into())
        );
        assert_eq!(
            verify(&r, r.len(), old, &pins, &pins, " ", &keep),
            Err("empty-condensed".into())
        );
        assert_eq!(
            verify(&r, r.len(), old, &["- gone".into()], &pins, "x", &keep),
            Err("pinned-line-dropped".into())
        );
        assert_eq!(
            verify(&r, r.len(), old, &pins, &pins, "x", &[]),
            Err("recent-count-mismatch".into())
        );
        assert_eq!(
            verify("no regions", 999, 9999, &[], &[], "x", &[]),
            Err("structure-missing-region".into())
        );
    }

    // ── the condense flow, with a stub runner ──
    fn reflector(
        home: &str,
        reply: Option<&'static str>,
        log: Arc<Mutex<Vec<Value>>>,
    ) -> MemoryReflector {
        let h = home.to_string();
        MemoryReflector::new(
            Arc::new(move || Some(h.clone())),
            Arc::new(|| "claude".into()),
            Arc::new(|| ReflectSettings {
                enabled: true,
                interval_ms: 60_000,
                byte_trigger_pct: 1.0,
                section_trigger: 100,
                recent_keep: 1,
                min_bytes: 10,
            }),
            Arc::new(move |v| log.lock().push(v)),
        )
        .with_runner(Arc::new(move |_p, _o| match reply {
            Some(t) => HiddenClaudeResult {
                ok: true,
                text: Some(t.into()),
                error: None,
            },
            None => HiddenClaudeResult {
                ok: false,
                text: None,
                error: Some("boom".into()),
            },
        }))
    }

    fn agent(home: &Path, id: &str, text: &str) -> std::path::PathBuf {
        let d = home.join("hive/agents").join(id);
        std::fs::create_dir_all(&d).unwrap();
        let m = d.join("memory.md");
        std::fs::write(&m, text).unwrap();
        m
    }

    #[test]
    fn condenses_with_backup_and_log() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_string_lossy().into_owned();
        let m = agent(d.path(), "alice", &memory(4));
        agent(d.path(), "tiny", "## a\nb\n");
        let log = Arc::new(Mutex::new(vec![]));
        let r = reflector(
            &home,
            Some("<<<CONDENSED>>>\nshort summary\n<<<HOIST>>>\n- new fact\n<<<END>>>"),
            log.clone(),
        );
        let res = r.reflect_now(None);
        assert_eq!(res.len(), 1, "{res:?}");
        assert!(res[0].condensed, "{res:?}");
        let after = std::fs::read_to_string(&m).unwrap();
        assert!(after.contains("- keep me\nnew fact"));
        assert!(after.contains("## Session 3"));
        assert!(!after.contains("## Session 0"));
        let l = log.lock();
        assert_eq!(l[0]["kind"], "condense");
        assert_eq!(l[0]["evicted"], 3);
        assert!(Path::new(l[0]["backup"].as_str().unwrap()).exists());
    }

    #[test]
    fn aborts_leave_file_untouched() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_string_lossy().into_owned();
        let m = agent(d.path(), "bob", &memory(4));
        let log = Arc::new(Mutex::new(vec![]));
        let res = reflector(&home, None, log.clone()).reflect_now(Some("bob"));
        assert_eq!(res[0].reason, "summarize-failed");
        assert_eq!(std::fs::read_to_string(&m).unwrap(), memory(4));
        assert_eq!(log.lock()[0]["kind"], "condense-abort");
        assert_eq!(log.lock()[0]["detail"], "Error: boom");
        let res = reflector(&home, Some("garbage"), log.clone()).reflect_now(Some("bob"));
        assert_eq!(res[0].reason, "summarize-failed");
        agent(d.path(), "one", "## only\nx\n");
        let res = reflector(&home, Some("x"), log).reflect_now(Some("one"));
        assert_eq!(res[0].reason, "nothing-to-evict");
    }
}
