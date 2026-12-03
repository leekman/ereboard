//! Port of `src/main/skills.ts`: installed skills (local discovery), the browsable catalog
//! (a markdown README parsed and cached), and the guarded install/uninstall.
//!
//! Public API:
//! - `LocalSkill`, `SkillProvider`, `SkillScope`, `CatalogSkill`, `Catalog`, `GhEntry`,
//!   `GitHubSource`, `RootSkillDir`, `InstallResult`, `UninstallResult`, `Frontmatter`.
//! - `parse_skill_frontmatter(md)`, `list_local_skills(cwds, bundled_dir)`.
//! - `parse_catalog_markdown(md)`, `load_catalog(cache_path, force)` (network, blocking).
//! - `parse_git_hub_source_url(url)`, `safe_skill_dir_name(raw)`,
//!   `resolve_repo_root_skill_dir(list_dir, entry_name)`.
//! - `install_skill(entry_url, entry_name)` (network, blocking), `uninstall_skill(path, cwds)`.

use crate::fetch_text::get_text;
use crate::fs::{locale_compare, rm_recursive_force};
use crate::path_util::{basename, dirname, join, resolve, resolve1};
use crate::platform::home_dir;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillProvider {
    Claude,
    Opencode,
    Codex,
}

impl SkillProvider {
    fn as_str(self) -> &'static str {
        match self {
            SkillProvider::Claude => "claude",
            SkillProvider::Opencode => "opencode",
            SkillProvider::Codex => "codex",
        }
    }
}

/// 'user' = global, 'project' = one repo, 'bundled' = ships with the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillScope {
    User,
    Project,
    Bundled,
}

impl SkillScope {
    fn as_str(self) -> &'static str {
        match self {
            SkillScope::User => "user",
            SkillScope::Project => "project",
            SkillScope::Bundled => "bundled",
        }
    }
    fn rank(self) -> u8 {
        match self {
            SkillScope::Project => 3,
            SkillScope::User => 2,
            SkillScope::Bundled => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub provider: SkillProvider,
    pub scope: SkillScope,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogSkill {
    pub name: String,
    pub description: String,
    pub url: String,
    pub category: String,
    /// The publisher, from the source URL's GitHub owner.
    pub owner: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Frontmatter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

static FM_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^---\r?\n((?s:.*?))\r?\n---").unwrap());
static FM_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?mR)^name:\s*(.+)$").unwrap());
static FM_DESC_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mR)^description:\s*[|>]-?[ \t]*\r?\n((?:[ \t]+.*(?:\r?\n|$))+)").unwrap()
});
static FM_DESC_INLINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?mR)^description:\s*(.+)$").unwrap());
static QUOTES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^["']|["']$"#).unwrap());

fn unquote(s: &str) -> String {
    QUOTES.replace_all(s.trim(), "").into_owned()
}

/// Strip a leading YAML frontmatter block and pull `name` and `description` (a `|`/`>` block
/// description is read whole). Deliberately not a YAML parser.
pub fn parse_skill_frontmatter(md: &str) -> Frontmatter {
    let Some(m) = FM_BLOCK.captures(md) else {
        return Frontmatter::default();
    };
    let body = &m[1];
    let mut out = Frontmatter::default();
    if let Some(n) = FM_NAME.captures(body) {
        out.name = Some(unquote(&n[1]));
    }
    if let Some(b) = FM_DESC_BLOCK.captures(body) {
        let joined: Vec<&str> = b[1]
            .split('\n')
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        out.description = Some(joined.join(" ").trim().to_string());
    } else if let Some(i) = FM_DESC_INLINE.captures(body) {
        out.description = Some(unquote(&i[1]));
    }
    out
}

fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn read_names(dir: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Every folder under `dir` holding a SKILL.md, read into a `LocalSkill`.
fn scan_skill_dir(dir: &str, provider: SkillProvider, scope: SkillScope) -> Vec<LocalSkill> {
    let mut out = Vec::new();
    if !is_dir(dir) {
        return out;
    }
    for entry in read_names(dir) {
        let skill_dir = join(&[dir, entry.as_str()]);
        let md = join(&[skill_dir.as_str(), "SKILL.md"]);
        if !is_dir(&skill_dir) || !Path::new(&md).exists() {
            continue;
        }
        let Ok(text) = std::fs::read(&md) else {
            continue;
        };
        let fm = parse_skill_frontmatter(&String::from_utf8_lossy(&text));
        out.push(LocalSkill {
            id: format!("{}:{entry}", scope.as_str()),
            name: fm
                .name
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| entry.clone()),
            description: fm.description.unwrap_or_default(),
            provider,
            scope,
            path: skill_dir,
        });
    }
    out
}

static JS_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(m|c)?js$").unwrap());

/// Plugin directories of the CLIs that do not use SKILL.md, reported as entries.
fn scan_plugin_dir(dir: &str, provider: SkillProvider, scope: SkillScope) -> Vec<LocalSkill> {
    let mut out = Vec::new();
    if !is_dir(dir) {
        return out;
    }
    for entry in read_names(dir) {
        if entry.starts_with('.') {
            continue;
        }
        out.push(LocalSkill {
            id: format!("{}:{}:{entry}", scope.as_str(), provider.as_str()),
            name: JS_EXT.replace(&entry, "").into_owned(),
            description: format!("Plugin in {}/{}", basename(&dirname(dir)), basename(dir)),
            provider,
            scope,
            path: join(&[dir, entry.as_str()]),
        });
    }
    out
}

/// Everything installed, deduped by (provider, name), the most specific scope winning
/// (project > user > bundled), sorted by name.
pub fn list_local_skills(cwds: &[String], bundled_dir: Option<&str>) -> Vec<LocalSkill> {
    let home = home_dir().to_string_lossy().into_owned();
    let h = home.as_str();
    let mut found: Vec<LocalSkill> = Vec::new();
    if let Some(b) = bundled_dir.filter(|b| !b.is_empty()) {
        found.extend(scan_skill_dir(
            b,
            SkillProvider::Claude,
            SkillScope::Bundled,
        ));
    }
    found.extend(scan_skill_dir(
        &join(&[h, ".claude", "skills"]),
        SkillProvider::Claude,
        SkillScope::User,
    ));
    found.extend(scan_plugin_dir(
        &join(&[h, ".config", "opencode", "plugin"]),
        SkillProvider::Opencode,
        SkillScope::User,
    ));
    found.extend(scan_plugin_dir(
        &join(&[h, ".codex", "plugins"]),
        SkillProvider::Codex,
        SkillScope::User,
    ));
    for cwd in cwds.iter().filter(|c| !c.is_empty()) {
        let c = cwd.as_str();
        found.extend(scan_skill_dir(
            &join(&[c, ".claude", "skills"]),
            SkillProvider::Claude,
            SkillScope::Project,
        ));
        found.extend(scan_plugin_dir(
            &join(&[c, ".opencode", "plugin"]),
            SkillProvider::Opencode,
            SkillScope::Project,
        ));
    }
    let mut best: Vec<(String, LocalSkill)> = Vec::new();
    for s in found {
        let key = format!("{}:{}", s.provider.as_str(), s.name.to_lowercase());
        match best.iter_mut().find(|(k, _)| *k == key) {
            Some((_, prev)) => {
                if s.scope.rank() > prev.scope.rank() {
                    *prev = s;
                }
            }
            None => best.push((key, s)),
        }
    }
    let mut out: Vec<LocalSkill> = best.into_iter().map(|(_, s)| s).collect();
    out.sort_by(|a, b| locale_compare(&a.name, &b.name));
    out
}

const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/abubakarsiddik31/claude-skills-collection/main/README.md";
const CATALOG_TTL_MS: i64 = 24 * 60 * 60 * 1000;

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#{2,3}\s+(.+?)\s*$").unwrap());
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
static EMPHASIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*_`]").unwrap());
static LEADING_PICTO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{Extended_Pictographic}\x{FE0F}\s]+").unwrap());
static RULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-{3,}$").unwrap());
static STAR_TICK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*`]").unwrap());
static LINK_PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((https?://[^)]+)\)").unwrap());
static LINK_BARE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(https?://\S+)").unwrap());
static GH_OWNER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^https://github\.com/([^/]+)").unwrap());

/// Parse the catalog README: markdown tables under `## <emoji> Category` headings. A row
/// needs three cells AND a resolvable link; anything else is dropped, not guessed at.
pub fn parse_catalog_markdown(md: &str) -> Vec<CatalogSkill> {
    let mut out = Vec::new();
    let mut category = "Skills".to_string();
    let mut seen = HashSet::new();
    for raw in md.split('\n') {
        let line = raw.trim();
        if let Some(h) = HEADING.captures(line) {
            let c = MD_LINK.replace_all(&h[1], "$1");
            let c = EMPHASIS.replace_all(&c, "");
            let c = LEADING_PICTO.replace(&c, "");
            let c = c.trim();
            if !c.is_empty() {
                category = c.to_string();
            }
            continue;
        }
        if !line.starts_with('|') {
            continue;
        }
        let parts: Vec<&str> = line.split('|').collect();
        let cells: Vec<&str> = if parts.len() >= 2 {
            parts[1..parts.len() - 1].iter().map(|c| c.trim()).collect()
        } else {
            vec![]
        };
        if cells.len() < 3 {
            continue;
        }
        if RULE.is_match(&cells[0].replace(':', "")) {
            continue;
        }
        let name = STAR_TICK.replace_all(cells[0], "").trim().to_string();
        let description = STAR_TICK.replace_all(cells[1], "").trim().to_string();
        let link = LINK_PAREN
            .captures(cells[2])
            .or_else(|| LINK_BARE.captures(cells[2]));
        let Some(link) = link.filter(|_| !name.is_empty()) else {
            continue;
        };
        let url = link[1].trim().to_string();
        if !seen.insert(format!("{name}|{url}")) {
            continue;
        }
        let owner = GH_OWNER
            .captures(&url)
            .map(|m| m[1].to_lowercase())
            .unwrap_or_else(|| "other".into());
        out.push(CatalogSkill {
            name,
            description,
            url,
            category: category.clone(),
            owner,
        });
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedCatalog {
    skills: Vec<CatalogSkill>,
    fetched_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub skills: Vec<CatalogSkill>,
    pub fetched_at: i64,
    pub stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The catalog from cache when fresh, from the network otherwise; a failed refresh falls back
/// to the cache, flagged stale. Blocking (network).
pub fn load_catalog(cache_path: &str, force: bool) -> Catalog {
    load_catalog_with(cache_path, force, || get_text(CATALOG_URL, None))
}

fn load_catalog_with(
    cache_path: &str,
    force: bool,
    fetch: impl Fn() -> Result<String, String>,
) -> Catalog {
    let cached: Option<CachedCatalog> = std::fs::read_to_string(cache_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    if let Some(c) = &cached
        && now_ms() - c.fetched_at < CATALOG_TTL_MS
        && !force
    {
        return Catalog {
            skills: c.skills.clone(),
            fetched_at: c.fetched_at,
            stale: false,
            error: None,
        };
    }
    let stale = |c: &CachedCatalog, error: String| Catalog {
        skills: c.skills.clone(),
        fetched_at: c.fetched_at,
        stale: true,
        error: Some(error),
    };
    match fetch() {
        Ok(md) => {
            let skills = parse_catalog_markdown(&md);
            if skills.is_empty()
                && let Some(c) = &cached
            {
                return stale(c, "catalog format changed".into());
            }
            let payload = CachedCatalog {
                skills,
                fetched_at: now_ms(),
            };
            let _ = std::fs::create_dir_all(dirname(cache_path));
            if let Ok(text) = serde_json::to_string(&payload) {
                let _ = std::fs::write(cache_path, text);
            }
            Catalog {
                skills: payload.skills,
                fetched_at: payload.fetched_at,
                stale: false,
                error: None,
            }
        }
        Err(e) => match &cached {
            Some(c) => stale(c, e),
            None => Catalog {
                skills: vec![],
                fetched_at: 0,
                stale: true,
                error: Some(e),
            },
        },
    }
}

// ─── install / uninstall (the source is treated as hostile) ─────────────────

/// GitHub's per-directory listing (only the fields we consume).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GhEntry {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub size: Option<u64>,
    pub download_url: Option<String>,
}

const MAX_FILES: usize = 60;
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitHubSource {
    pub owner: String,
    pub repo: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    pub path: String,
}

static URL_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[#?].*$").unwrap());
static GH_TREE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://github\.com/([^/]+)/([^/]+)/tree/([^/]+)/?(.*)$").unwrap()
});
static GH_ROOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://github\.com/([^/]+)/([^/]+)$").unwrap());
static DOT_GIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.git$").unwrap());

/// A GitHub source URL → owner/repo/ref/path. A tree URL (`owner/repo/tree/<ref>/<path>`) or
/// a repo root (`owner/repo`, empty ref = the default branch).
pub fn parse_git_hub_source_url(url: &str) -> Option<GitHubSource> {
    let clean = URL_TAIL.replace(url.trim(), "");
    let clean = clean.trim_end_matches('/');
    if let Some(t) = GH_TREE.captures(clean) {
        let (owner, repo, rf) = (&t[1], &t[2], &t[3]);
        if owner.is_empty() || repo.is_empty() || rf.is_empty() {
            return None;
        }
        return Some(GitHubSource {
            owner: owner.into(),
            repo: repo.into(),
            git_ref: rf.into(),
            path: t[4].trim_end_matches('/').to_string(),
        });
    }
    if let Some(r) = GH_ROOT.captures(clean) {
        let owner = &r[1];
        if ["orgs", "topics", "collections", "sponsors", "features"]
            .contains(&owner.to_lowercase().as_str())
        {
            return None;
        }
        return Some(GitHubSource {
            owner: owner.into(),
            repo: DOT_GIT.replace(&r[2], "").into_owned(),
            git_ref: String::new(),
            path: String::new(),
        });
    }
    None
}

static SAFE_DIR_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$").unwrap());

/// A folder name we are willing to create (the last `/` segment), or `None`.
pub fn safe_skill_dir_name(raw: &str) -> Option<String> {
    let base = raw.trim().split('/').next_back().unwrap_or("");
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    if !SAFE_DIR_NAME.is_match(base) || base.contains("..") {
        return None;
    }
    Some(base.to_string())
}

fn get_entries(url: &str) -> Result<Vec<GhEntry>, String> {
    let text = get_text(url, None)?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let items = match v {
        serde_json::Value::Array(a) => a,
        other => vec![other],
    };
    items
        .into_iter()
        .map(|i| serde_json::from_value(i).map_err(|e| e.to_string()))
        .collect()
}

/// `{ path } | { error, unsupported? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum RootSkillDir {
    Found {
        path: String,
    },
    Refused {
        error: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        unsupported: Option<bool>,
    },
}

/// For a repo-ROOT source, the directory that actually holds SKILL.md: the root, then
/// `skills/<name>`, `.claude/skills/<name>`, `<name>` (probed only when listed), else a refusal
/// before any download. `list_dir` is the contents-API fetch (injected for tests).
pub fn resolve_repo_root_skill_dir(
    list_dir: &dyn Fn(&str) -> Result<Vec<GhEntry>, String>,
    entry_name: &str,
) -> RootSkillDir {
    let root = match list_dir("") {
        Ok(r) => r,
        Err(e) => {
            return RootSkillDir::Refused {
                error: e,
                unsupported: None,
            };
        }
    };
    let has_skill_md = |l: &[GhEntry]| {
        l.iter()
            .any(|it| it.kind == "file" && it.name == "SKILL.md")
    };
    if has_skill_md(&root) {
        return RootSkillDir::Found {
            path: String::new(),
        };
    }
    let has_dir = |name: &str| root.iter().any(|it| it.kind == "dir" && it.name == name);
    let mut candidates = Vec::new();
    if let Some(name) = safe_skill_dir_name(entry_name) {
        if has_dir("skills") {
            candidates.push(format!("skills/{name}"));
        }
        if has_dir(".claude") {
            candidates.push(format!(".claude/skills/{name}"));
        }
        if has_dir(&name) {
            candidates.push(name);
        }
    }
    for c in candidates {
        if let Ok(l) = list_dir(&c)
            && has_skill_md(&l)
        {
            return RootSkillDir::Found { path: c };
        }
    }
    RootSkillDir::Refused {
        unsupported: Some(true),
        error: "couldn't find the skill's SKILL.md in that repository — open Learn more to install it by hand".into(),
    }
}

static OFFICIAL_SKILLS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^https://(www\.)?officialskills\.sh/").unwrap());
static GH_TREE_IN_HTML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://github\.com/[^/"'\s]+/[^/"'\s]+/tree/[^"'\s<>)]+"#).unwrap()
});
static TRAILING_PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.,)]+$").unwrap());

/// officialskills.sh pages link back to their GitHub folder: one request resolves them.
fn resolve_source_url(url: &str) -> Option<String> {
    if parse_git_hub_source_url(url).is_some() {
        return Some(url.to_string());
    }
    if !OFFICIAL_SKILLS.is_match(url) {
        return None;
    }
    let html = get_text(url, None).ok()?;
    let m = GH_TREE_IN_HTML.find(&html)?;
    Some(TRAILING_PUNCT.replace(m.as_str(), "").into_owned())
}

/// `encodeURI`: everything but the URI-reserved and unreserved characters, percent-encoded.
fn encode_uri(s: &str) -> String {
    percent_encode(s, ";,/?:@&=+$-_.!~*'()#")
}

/// `encodeURIComponent`.
fn encode_uri_component(s: &str) -> String {
    percent_encode(s, "-_.!~*'()")
}

fn percent_encode(s: &str, keep: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || keep.contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// `{ ok: true, path } | { ok: false, error, unsupported? }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<bool>,
}

impl InstallResult {
    fn refused(error: impl Into<String>, unsupported: Option<bool>) -> Self {
        InstallResult {
            ok: false,
            path: None,
            error: Some(error.into()),
            unsupported,
        }
    }
}

struct PlannedFile {
    path: String,
    url: String,
}

/// Download one skill folder into `~/.claude/skills/<name>`. Writes only after the whole
/// tree resolved; any failure removes the half-written folder. Blocking (network).
pub fn install_skill(entry_url: &str, entry_name: &str) -> InstallResult {
    let Some(source) = resolve_source_url(entry_url) else {
        return InstallResult::refused(
            "No downloadable source — open Learn more to install it by hand.",
            Some(true),
        );
    };
    let Some(gh) = parse_git_hub_source_url(&source) else {
        return InstallResult::refused("Source is not a GitHub folder.", Some(true));
    };
    let api = |p: &str| {
        let mut u = format!(
            "https://api.github.com/repos/{}/{}/contents/{}",
            gh.owner,
            gh.repo,
            if p.is_empty() {
                String::new()
            } else {
                encode_uri(p)
            }
        );
        if !gh.git_ref.is_empty() {
            u.push_str(&format!("?ref={}", encode_uri_component(&gh.git_ref)));
        }
        u
    };
    let list_dir = |p: &str| get_entries(&api(p));

    let mut skill_path = gh.path.clone();
    if skill_path.is_empty() {
        match resolve_repo_root_skill_dir(&list_dir, entry_name) {
            RootSkillDir::Found { path } => skill_path = path,
            RootSkillDir::Refused { error, unsupported } => {
                return InstallResult::refused(error, unsupported);
            }
        }
    }

    let from = if skill_path.is_empty() {
        entry_name
    } else {
        skill_path.as_str()
    };
    let Some(dir_name) = safe_skill_dir_name(from) else {
        return InstallResult::refused(
            "That skill has a name this app will not create a folder for.",
            None,
        );
    };
    let home = home_dir().to_string_lossy().into_owned();
    let root = join(&[home.as_str(), ".claude", "skills"]);
    let dest = join(&[root.as_str(), dir_name.as_str()]);
    if Path::new(&dest).exists() {
        return InstallResult::refused(format!("Already installed at {dest}"), None);
    }

    let mut files: Vec<PlannedFile> = Vec::new();
    let mut total: u64 = 0;
    fn walk(
        path: &str,
        depth: usize,
        skill_path: &str,
        list_dir: &dyn Fn(&str) -> Result<Vec<GhEntry>, String>,
        files: &mut Vec<PlannedFile>,
        total: &mut u64,
    ) -> Option<String> {
        if depth > MAX_DEPTH {
            return Some("the folder nests deeper than this installer will follow".into());
        }
        let listing = match list_dir(path) {
            Ok(l) => l,
            Err(e) => return Some(e),
        };
        for it in listing {
            if files.len() >= MAX_FILES {
                return Some("that skill has more files than this installer will fetch".into());
            }
            if it.kind == "dir" {
                if let Some(err) = walk(&it.path, depth + 1, skill_path, list_dir, files, total) {
                    return Some(err);
                }
                continue;
            }
            // Only regular files: a symlink/submodule entry is skipped, never followed.
            let Some(url) = it
                .download_url
                .filter(|u| it.kind == "file" && !u.is_empty())
            else {
                continue;
            };
            *total += it.size.unwrap_or(0);
            if *total > MAX_TOTAL_BYTES {
                return Some("that skill is larger than this installer will fetch".into());
            }
            let rel = if skill_path.is_empty() {
                it.path.clone()
            } else {
                let tail: String = it.path.chars().skip(skill_path.chars().count()).collect();
                tail.trim_start_matches('/').to_string()
            };
            files.push(PlannedFile { path: rel, url });
        }
        None
    }
    if let Some(err) = walk(
        &skill_path,
        0,
        &skill_path,
        &list_dir,
        &mut files,
        &mut total,
    ) {
        return InstallResult::refused(err, None);
    }
    if files.is_empty() {
        return InstallResult::refused("No files found at that source.", None);
    }

    let write_all = || -> Result<(), String> {
        for f in &files {
            let target = resolve(&[dest.as_str(), f.path.as_str()]);
            // Post-resolution containment: the only check that survives a crafted path.
            if target != dest && !target.starts_with(&format!("{dest}/")) {
                return Err(format!(
                    "refusing to write outside the skill folder: {}",
                    f.path
                ));
            }
            let body = get_text(&f.url, None)?;
            std::fs::create_dir_all(dirname(&target)).map_err(|e| e.to_string())?;
            std::fs::write(&target, body).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    if let Err(e) = write_all() {
        let _ = rm_recursive_force(&dest);
        return InstallResult::refused(e, None);
    }
    InstallResult {
        ok: true,
        path: Some(dest),
        error: None,
        unsupported: None,
    }
}

/// `{ ok: true } | { ok: false, error }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UninstallResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn uninstall_err(e: impl Into<String>) -> UninstallResult {
    UninstallResult {
        ok: false,
        error: Some(e.into()),
    }
}

/// Remove an installed skill. Refuses anything not provably a skill folder (or a plugin
/// file) inside a managed skills root.
pub fn uninstall_skill(skill_path: &str, cwds: &[String]) -> UninstallResult {
    if skill_path.trim().is_empty() {
        return uninstall_err("no path given");
    }
    let target = resolve1(skill_path);
    let home = home_dir().to_string_lossy().into_owned();
    let h = home.as_str();
    let mut roots = vec![
        join(&[h, ".claude", "skills"]),
        join(&[h, ".config", "opencode", "plugin"]),
        join(&[h, ".codex", "plugins"]),
    ];
    for c in cwds.iter().filter(|c| !c.is_empty()) {
        roots.push(join(&[c.as_str(), ".claude", "skills"]));
        roots.push(join(&[c.as_str(), ".opencode", "plugin"]));
    }
    let roots: Vec<String> = roots.iter().map(|r| resolve1(r)).collect();
    let Some(root) = roots.iter().find(|r| target.starts_with(&format!("{r}/"))) else {
        return uninstall_err("That folder is not inside a skills directory this app manages.");
    };
    if target == *root {
        return uninstall_err("refusing to delete the skills directory itself");
    }
    if !Path::new(&target).exists() {
        return uninstall_err("Already gone.");
    }
    match std::fs::metadata(&target) {
        Ok(st) if st.is_dir() => {
            if !Path::new(&join(&[target.as_str(), "SKILL.md"])).exists() {
                return uninstall_err("That folder has no SKILL.md — refusing to delete it.");
            }
        }
        Ok(st) if !st.is_file() => {
            return uninstall_err("Not a file or folder this app will remove.");
        }
        Ok(_) => {}
        Err(_) => return uninstall_err("could not inspect that path"),
    }
    match rm_recursive_force(&target) {
        Ok(()) => UninstallResult {
            ok: true,
            error: None,
        },
        Err(e) => uninstall_err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const MD: &str = "## 📈 Overview\n\n| Category | Skills |\n|----------|--------|\n| 💻 Development & Code Tools | 74 |\n\n## 📄 Document Skills\n\n| Name | Description | Link |\n|------|-------------|------|\n| **docx** | Create and edit Word documents | [Source](https://github.com/anthropics/skills/tree/main/skills/docx) |\n| **pdf** | Extract content from PDFs | [Source](https://github.com/anthropics/skills/tree/main/skills/pdf) |\n\n## 🎨 Creative & Design\n\n| Name | Description | Link |\n|------|-------------|------|\n| **frontend-slides** | Build slide decks | [Source](https://github.com/zarazhangrui/frontend-slides) |";

    #[test]
    fn catalog_rows_parse() {
        let s = parse_catalog_markdown(MD);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].name, "docx");
        assert_eq!(s[0].description, "Create and edit Word documents");
        assert_eq!(
            s[0].url,
            "https://github.com/anthropics/skills/tree/main/skills/docx"
        );
        assert_eq!(s[0].category, "Document Skills");
        assert_eq!(s[2].category, "Creative & Design");
        assert!(!s.iter().any(|x| x.category.contains('📄')));
        assert_eq!(s[0].owner, "anthropics");
        assert_eq!(s[2].owner, "zarazhangrui");
        assert!(
            !s.iter()
                .any(|x| x.description == "74" || x.name.contains("Development & Code Tools"))
        );
        assert!(
            !s.iter()
                .any(|x| x.name == "Name" || x.name.chars().all(|c| c == '-'))
        );
        assert!(parse_catalog_markdown("## X\n| **orphan** | no link at all | TBD |").is_empty());
        // A dotted name survives the pictograph strip.
        assert_eq!(
            parse_catalog_markdown("## .NET\n| a | b | https://x.y |")[0].category,
            ".NET"
        );
    }

    #[test]
    fn frontmatter() {
        let fm = parse_skill_frontmatter(
            "---\nname: eb-audit\ndescription: |\n  Read-only code quality audit — scan the cwd\n  and return a prioritised report.\nversion: 1.0.0\n---\n# body",
        );
        assert_eq!(fm.name.as_deref(), Some("eb-audit"));
        assert!(
            fm.description
                .unwrap()
                .contains("scan the cwd and return a prioritised report")
        );
        assert_eq!(
            parse_skill_frontmatter("---\nname: x\ndescription: one liner\n---")
                .description
                .as_deref(),
            Some("one liner")
        );
        assert_eq!(
            parse_skill_frontmatter("# no frontmatter"),
            Frontmatter::default()
        );
        let crlf = parse_skill_frontmatter("---\r\nname: \"q\"\r\ndescription: d\r\n---\r\n");
        assert_eq!(
            (crlf.name.as_deref(), crlf.description.as_deref()),
            (Some("q"), Some("d"))
        );
    }

    #[test]
    fn github_source_urls() {
        assert_eq!(
            parse_git_hub_source_url(
                "https://github.com/mongodb/agent-skills/tree/main/skills/mongodb-mcp-setup"
            ),
            Some(GitHubSource {
                owner: "mongodb".into(),
                repo: "agent-skills".into(),
                git_ref: "main".into(),
                path: "skills/mongodb-mcp-setup".into()
            })
        );
        assert_eq!(
            parse_git_hub_source_url("https://officialskills.sh/mongodb/skills/x"),
            None
        );
        assert_eq!(
            parse_git_hub_source_url("https://github.com/zarazhangrui/frontend-slides"),
            Some(GitHubSource {
                owner: "zarazhangrui".into(),
                repo: "frontend-slides".into(),
                git_ref: String::new(),
                path: String::new()
            })
        );
        assert_eq!(
            parse_git_hub_source_url("https://github.com/orgs/anthropics"),
            None
        );
    }

    #[test]
    fn skill_dir_names() {
        assert_eq!(
            safe_skill_dir_name("redis-development").as_deref(),
            Some("redis-development")
        );
        assert_eq!(
            safe_skill_dir_name("skills/redis-development").as_deref(),
            Some("redis-development")
        );
        for bad in ["..", ".", "", ".hidden", "x y", "-leading", "a b/../c d"] {
            assert_eq!(safe_skill_dir_name(bad), None, "{bad:?}");
        }
        assert_eq!(safe_skill_dir_name("a/../../b").as_deref(), Some("b"));
    }

    fn file(name: &str, path: &str) -> GhEntry {
        GhEntry {
            name: name.into(),
            path: path.into(),
            kind: "file".into(),
            size: Some(10),
            download_url: Some("x".into()),
        }
    }

    fn dir(name: &str) -> GhEntry {
        GhEntry {
            name: name.into(),
            path: name.into(),
            kind: "dir".into(),
            ..Default::default()
        }
    }

    fn lister(
        dirs: HashMap<&'static str, Vec<GhEntry>>,
    ) -> impl Fn(&str) -> Result<Vec<GhEntry>, String> {
        move |p: &str| {
            dirs.get(p)
                .cloned()
                .ok_or_else(|| "Not Found (404)".to_string())
        }
    }

    fn found(p: &str) -> RootSkillDir {
        RootSkillDir::Found { path: p.into() }
    }

    #[test]
    fn repo_root_skill_dir() {
        let l = lister(HashMap::from([(
            "",
            vec![file("SKILL.md", "SKILL.md"), file("README.md", "README.md")],
        )]));
        assert_eq!(resolve_repo_root_skill_dir(&l, "demo"), found(""));
        let l = lister(HashMap::from([
            (
                "",
                vec![dir("skills"), dir("src"), file("README.md", "README.md")],
            ),
            (
                "skills/frontend-slides",
                vec![file("SKILL.md", "skills/frontend-slides/SKILL.md")],
            ),
        ]));
        assert_eq!(
            resolve_repo_root_skill_dir(&l, "frontend-slides"),
            found("skills/frontend-slides")
        );
        let l = lister(HashMap::from([
            ("", vec![dir(".claude"), file("README.md", "README.md")]),
            (
                ".claude/skills/demo",
                vec![file("SKILL.md", ".claude/skills/demo/SKILL.md")],
            ),
        ]));
        assert_eq!(
            resolve_repo_root_skill_dir(&l, "demo"),
            found(".claude/skills/demo")
        );
        let l = lister(HashMap::from([
            ("", vec![dir("skills"), dir("demo")]),
            ("demo", vec![file("SKILL.md", "demo/SKILL.md")]),
        ]));
        assert_eq!(resolve_repo_root_skill_dir(&l, "demo"), found("demo"));
        let l = lister(HashMap::from([(
            "",
            vec![dir("src"), dir("docs"), file("README.md", "README.md")],
        )]));
        match resolve_repo_root_skill_dir(&l, "demo") {
            RootSkillDir::Refused { error, unsupported } => {
                assert_eq!(unsupported, Some(true));
                assert!(error.contains("SKILL.md"));
            }
            other => panic!("{other:?}"),
        }
        let failing =
            |_: &str| -> Result<Vec<GhEntry>, String> { Err("API rate limit exceeded".into()) };
        match resolve_repo_root_skill_dir(&failing, "demo") {
            RootSkillDir::Refused { error, .. } => assert!(error.contains("rate limit")),
            other => panic!("{other:?}"),
        }
        let l = lister(HashMap::from([("", vec![dir("src")])]));
        assert!(matches!(
            resolve_repo_root_skill_dir(&l, "../../etc"),
            RootSkillDir::Refused {
                unsupported: Some(true),
                ..
            }
        ));
    }

    #[test]
    fn uninstall_guards() {
        let d = tempfile::tempdir().unwrap();
        let tmp = d.path().to_string_lossy().into_owned();
        let cwds = vec![tmp.clone()];
        let victim = join(&[tmp.as_str(), "important-work"]);
        std::fs::create_dir_all(&victim).unwrap();
        let r = uninstall_skill(&victim, &[]);
        assert!(
            !r.ok
                && r.error
                    .unwrap()
                    .to_lowercase()
                    .contains("not inside a skills directory")
        );
        assert!(Path::new(&victim).exists());

        let not_skill = join(&[tmp.as_str(), ".claude", "skills", "src"]);
        std::fs::create_dir_all(&not_skill).unwrap();
        std::fs::write(join(&[not_skill.as_str(), "index.ts"]), "export {}").unwrap();
        let r = uninstall_skill(&not_skill, &cwds);
        assert!(!r.ok && r.error.unwrap().contains("SKILL"));
        assert!(Path::new(&not_skill).exists());

        let skill = join(&[tmp.as_str(), ".claude", "skills", "demo"]);
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            join(&[skill.as_str(), "SKILL.md"]),
            "---\nname: demo\n---\n",
        )
        .unwrap();
        assert!(uninstall_skill(&skill, &cwds).ok);
        assert!(!Path::new(&skill).exists());

        let root = join(&[tmp.as_str(), ".claude", "skills"]);
        assert!(!uninstall_skill(&root, &cwds).ok);
        assert!(Path::new(&root).exists());
    }

    #[test]
    fn local_skills_project_shadows_others() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().to_string_lossy().into_owned();
        let bundled = join(&[base.as_str(), "bundled"]);
        let proj = join(&[base.as_str(), "proj"]);
        let mk = |dir: &str, name: &str, desc: &str| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                join(&[dir, "SKILL.md"]),
                format!("---\nname: {name}\ndescription: {desc}\n---\n"),
            )
            .unwrap();
        };
        mk(
            &join(&[bundled.as_str(), "zz-eb-test"]),
            "zz-eb-test",
            "bundled copy",
        );
        mk(
            &join(&[proj.as_str(), ".claude", "skills", "zz-eb-test"]),
            "ZZ-eb-test",
            "project copy",
        );
        let plugin = join(&[proj.as_str(), ".opencode", "plugin"]);
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(join(&[plugin.as_str(), "zz-eb-plug.mjs"]), "").unwrap();
        let all = list_local_skills(std::slice::from_ref(&proj), Some(&bundled));
        let mine: Vec<&LocalSkill> = all
            .iter()
            .filter(|s| s.name.to_lowercase().starts_with("zz-eb-"))
            .collect();
        assert_eq!(mine.len(), 2, "{mine:?}");
        let skill = mine
            .iter()
            .find(|s| s.provider == SkillProvider::Claude)
            .unwrap();
        assert_eq!(
            (skill.scope, skill.description.as_str()),
            (SkillScope::Project, "project copy")
        );
        assert_eq!(skill.id, "project:zz-eb-test");
        let plug = mine
            .iter()
            .find(|s| s.provider == SkillProvider::Opencode)
            .unwrap();
        assert_eq!(plug.name, "zz-eb-plug");
        assert_eq!(plug.id, "project:opencode:zz-eb-plug.mjs");
        assert_eq!(plug.description, "Plugin in .opencode/plugin");
    }

    #[test]
    fn catalog_cache_and_fallbacks() {
        let d = tempfile::tempdir().unwrap();
        let cache = join(&[d.path().to_string_lossy().as_ref(), "sub", "catalog.json"]);
        let offline = || -> Result<String, String> { Err("offline".into()) };
        let c = load_catalog_with(&cache, false, offline);
        assert_eq!(
            (c.skills.len(), c.fetched_at, c.stale, c.error.as_deref()),
            (0, 0, true, Some("offline"))
        );
        let c = load_catalog_with(&cache, false, || Ok(MD.to_string()));
        assert_eq!((c.skills.len(), c.stale), (3, false));
        // fresh cache: no fetch
        let c = load_catalog_with(&cache, false, || panic!("must not fetch"));
        assert_eq!(c.skills.len(), 3);
        // forced + offline: stale cache
        let c = load_catalog_with(&cache, true, offline);
        assert_eq!((c.skills.len(), c.stale), (3, true));
        // forced + unparseable: keep the cache
        let c = load_catalog_with(&cache, true, || Ok("nothing".into()));
        assert_eq!(c.error.as_deref(), Some("catalog format changed"));
    }

    #[test]
    fn uri_encoding() {
        assert_eq!(encode_uri("skills/a b/é"), "skills/a%20b/%C3%A9");
        assert_eq!(encode_uri_component("feat/x"), "feat%2Fx");
    }
}
