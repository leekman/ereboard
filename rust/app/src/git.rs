//! Port of `src/main/git.ts`: the git CLI driven through `std::process::Command`.
//!
//! Public API:
//! - `run_git(cwd, args, timeout_ms) -> Result<stdout, error>` (`DEFAULT_GIT_TIMEOUT_MS`).
//! - `get_branch`, `get_status`, `get_branches`, `is_repo`, `main_repo_root`.
//! - `get_diff(cwd, rel) -> Outcome<GitDiff>` (path checked by `fs::safe_resolve`).
//! - `add_worktree(cwd, wt, base, reuse_branch) -> OkFlag`, `remove_worktree`.
//! - `worktree_has_unintegrated_work`, `worktree_is_gc_safe`.
//! - `is_safe_rev`, `get_log_graph`, `get_commit_files`, `get_file_at_rev`, `compare_refs`,
//!   `list_worktrees`, `checkout_ref`.
//! - `OrError<T>`: the `T | { error }` shape; `run_process`: a spawn with a timeout, shared
//!   with the sibling ports (gh, du).

use crate::fs::{Outcome, open_for_read, safe_resolve};
use regex::Regex;
use serde::{Serialize, Serializer};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

// ─── process plumbing ───────────────────────────────────────────────────────

/// `T | { error }`: what the original returns for queries that can fail.
#[derive(Debug, Clone, PartialEq)]
pub enum OrError<T> {
    Ok(T),
    Err(String),
}

impl<T> OrError<T> {
    pub fn ok(self) -> Option<T> {
        match self {
            OrError::Ok(v) => Some(v),
            OrError::Err(_) => None,
        }
    }
    pub fn into_result(self) -> Result<T, String> {
        match self {
            OrError::Ok(v) => Ok(v),
            OrError::Err(e) => Err(e),
        }
    }
}

impl<T: Serialize> Serialize for OrError<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            OrError::Ok(v) => v.serialize(s),
            OrError::Err(e) => serde_json::json!({ "error": e }).serialize(s),
        }
    }
}

/// What a finished child left behind. `code` is `None` when it died on a signal (timeout).
#[derive(Debug, Clone, Default)]
pub struct ProcessRun {
    pub code: Option<i32>,
    pub signaled: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Spawn `program args` in `cwd`, collect its output, SIGKILL it after `timeout`.
/// `Err` is the spawn error worded like Node's (`spawn git ENOENT`).
pub fn run_process(
    program: &str,
    args: &[String],
    cwd: Option<&str>,
    envs: &[(&str, &str)],
    timeout: Duration,
) -> Result<ProcessRun, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {program} {}", crate::fs::errno_code(&e)))?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut b);
        }
        b
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_end(&mut b);
        }
        b
    });
    let deadline = Instant::now() + timeout;
    let mut nap = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(nap);
                nap = (nap * 2).min(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };
    let stdout = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    let code = status.and_then(|s| s.code());
    Ok(ProcessRun {
        code,
        signaled: code.is_none(),
        stdout,
        stderr,
    })
}

#[cfg(test)]
thread_local! {
    /// Tests swap the git binary (a shim, a missing one) without touching the process PATH.
    pub(crate) static GIT_PROGRAM: std::cell::RefCell<String> = std::cell::RefCell::new("git".into());
}

pub(crate) fn git_program() -> String {
    #[cfg(test)]
    {
        GIT_PROGRAM.with(|g| g.borrow().clone())
    }
    #[cfg(not(test))]
    {
        "git".into()
    }
}

/// JS `parseInt(s, 10)`: leading whitespace, optional sign, the digit prefix; `None` for NaN.
pub(crate) fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let (neg, rest) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i64 = digits.parse().ok()?;
    Some(if neg { -n } else { n })
}

fn sv(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

pub const DEFAULT_GIT_TIMEOUT_MS: u64 = 8000;

/// `runGit`: stdout on exit 0, else the trimmed stderr (or `git exited <code>`).
pub fn run_git(cwd: &str, args: &[String], timeout_ms: u64) -> Result<String, String> {
    let r = run_process(
        &git_program(),
        args,
        Some(cwd),
        &[],
        Duration::from_millis(timeout_ms),
    )?;
    if r.code == Some(0) {
        return Ok(r.stdout);
    }
    let err = r.stderr.trim();
    if !err.is_empty() {
        return Err(err.to_string());
    }
    Err(match r.code {
        Some(c) => format!("git exited {c}"),
        None => "git exited null".into(),
    })
}

fn git(cwd: &str, args: &[&str]) -> Result<String, String> {
    run_git(cwd, &sv(args), DEFAULT_GIT_TIMEOUT_MS)
}

// ─── types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitBranchInfo {
    pub current: Option<String>,
    pub detached: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusEntry {
    pub path: String,
    pub index: String,
    pub worktree: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitStatus {
    pub staged: Vec<GitStatusEntry>,
    pub unstaged: Vec<GitStatusEntry>,
    pub untracked: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommit {
    pub sha: String,
    pub short_sha: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub author: String,
    pub time: i64,
    pub refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitBranches {
    pub local: Vec<String>,
    pub remote: Vec<String>,
    pub current: Option<String>,
}

// ─── queries ────────────────────────────────────────────────────────────────

pub fn get_branch(cwd: &str) -> OrError<GitBranchInfo> {
    match git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        Err(e) => OrError::Err(e),
        Ok(out) => {
            let name = out.trim();
            if name == "HEAD" {
                OrError::Ok(GitBranchInfo {
                    current: None,
                    detached: true,
                })
            } else {
                OrError::Ok(GitBranchInfo {
                    current: Some(name.to_string()),
                    detached: false,
                })
            }
        }
    }
}

pub fn get_status(cwd: &str) -> OrError<GitStatus> {
    let out = match git(
        cwd,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    ) {
        Ok(o) => o,
        Err(e) => return OrError::Err(e),
    };
    let mut entries: Vec<GitStatusEntry> = Vec::new();
    let mut untracked: Vec<String> = Vec::new();
    let tokens: Vec<&str> = out.split('\0').filter(|t| !t.is_empty()).collect();
    let mut i = 0;
    while i < tokens.len() {
        let token = tokens[i];
        let chars: Vec<char> = token.chars().collect();
        if chars.len() < 3 {
            i += 1;
            continue;
        }
        let index = chars[0].to_string();
        let worktree = chars[1].to_string();
        let path: String = chars[3..].iter().collect();
        if index == "?" && worktree == "?" {
            untracked.push(path);
            i += 1;
            continue;
        }
        let mut entry = GitStatusEntry {
            path,
            index,
            worktree,
            old_path: None,
        };
        // Rename/copy records carry a SECOND null-terminated path (the source).
        let two_path = |c: &str| c == "R" || c == "C";
        if (two_path(&entry.index) || two_path(&entry.worktree))
            && let Some(old) = tokens.get(i + 1)
        {
            entry.old_path = Some(old.to_string());
            i += 1;
        }
        entries.push(entry);
        i += 1;
    }
    OrError::Ok(GitStatus {
        staged: entries
            .iter()
            .filter(|e| e.index != " " && e.index != "?")
            .cloned()
            .collect(),
        unstaged: entries
            .iter()
            .filter(|e| e.worktree != " " && e.worktree != "?")
            .cloned()
            .collect(),
        untracked,
    })
}

pub fn get_branches(cwd: &str) -> OrError<GitBranches> {
    let out = match git(
        cwd,
        &["branch", "-a", "--format=%(HEAD)\x1f%(refname:short)"],
    ) {
        Ok(o) => o,
        Err(e) => return OrError::Err(e),
    };
    let mut current = None;
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for line in out.split('\n') {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split('\x1f');
        let head = parts.next().unwrap_or("");
        let Some(name) = parts.next().filter(|n| !n.is_empty()) else {
            continue;
        };
        if head.trim() == "*" {
            current = Some(name.to_string());
        }
        if let Some(r) = name.strip_prefix("remotes/") {
            remote.push(r.to_string());
        } else {
            local.push(name.to_string());
        }
    }
    OrError::Ok(GitBranches {
        local,
        remote,
        current,
    })
}

/// Best-effort detect: is `cwd` actually a git repo?
pub fn is_repo(cwd: &str) -> bool {
    git(cwd, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|o| o.trim() == "true")
}

const MAX_DIFF_BYTES: u64 = 2 * 1024 * 1024;

/// A file's two sides for a working-tree-vs-HEAD diff (Monaco's DiffEditor input).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    pub path: String,
    pub rel_path: String,
    pub head: String,
    pub working: String,
    pub head_exists: bool,
    pub working_exists: bool,
    pub is_binary: bool,
}

enum Working {
    Text(String),
    Binary,
    Missing,
    TooLarge(u64),
}

fn read_working(abs: &str) -> Working {
    let Ok(mut fh) = open_for_read(abs) else {
        return Working::Missing;
    };
    let Ok(s) = fh.metadata() else {
        return Working::Missing;
    };
    if !s.is_file() {
        return Working::Missing;
    }
    if s.len() > MAX_DIFF_BYTES {
        return Working::TooLarge(s.len());
    }
    let mut buf = Vec::new();
    if fh.read_to_end(&mut buf).is_err() {
        return Working::Missing;
    }
    if buf.contains(&0) {
        Working::Binary
    } else {
        Working::Text(String::from_utf8_lossy(&buf).into_owned())
    }
}

/// `getDiff`: HEAD content vs the working-tree content of one repo-relative file.
pub fn get_diff(cwd: &str, rel_path: &str) -> Outcome<GitDiff> {
    let Some(abs) = safe_resolve(cwd, rel_path) else {
        return Outcome::Err("path escapes repository root".into());
    };
    let (head, head_exists) = match git(cwd, &["show", &format!("HEAD:{rel_path}")]) {
        Ok(s) => (s, true),
        Err(_) => (String::new(), false),
    };
    let (working, working_exists, working_binary) = match read_working(&abs) {
        Working::Text(t) => (t, true, false),
        Working::Binary => (String::new(), true, true),
        Working::Missing => (String::new(), false, false),
        Working::TooLarge(n) => {
            return Outcome::Err(format!(
                "file too large to diff ({:.1} MB)",
                n as f64 / 1048576.0
            ));
        }
    };
    let is_binary = working_binary || head.contains('\0');
    Outcome::Ok(GitDiff {
        path: abs,
        rel_path: rel_path.to_string(),
        head: if is_binary { String::new() } else { head },
        working: if is_binary { String::new() } else { working },
        head_exists,
        working_exists,
        is_binary,
    })
}

static DOT_GIT_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\\/]\.git[\\/]?$").unwrap());

/// `mainRepoRoot`: the MAIN working tree of the repo `cwd` belongs to (the original repo
/// for a linked worktree). `None` when not a repo.
pub fn main_repo_root(cwd: &str) -> Option<String> {
    let out = git(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .ok()?;
    let git_dir = out.trim();
    if git_dir.is_empty() {
        return None;
    }
    let stripped = DOT_GIT_SUFFIX.replace(git_dir, "");
    Some(if stripped.is_empty() {
        git_dir.to_string()
    } else {
        stripped.into_owned()
    })
}

/// `{ ok: boolean; error?: string }`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OkFlag {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl OkFlag {
    fn yes() -> Self {
        OkFlag {
            ok: true,
            error: None,
        }
    }
    fn no(e: String) -> Self {
        OkFlag {
            ok: false,
            error: Some(e),
        }
    }
}

/// `addWorktree(cwd, wtPath, baseBranch, { reuseBranch })`: fresh `agent/<id>` branch first;
/// on a relaunch the existing branch again; else `baseBranch` directly.
pub fn add_worktree(cwd: &str, wt_path: &str, base_branch: &str, reuse_branch: bool) -> OkFlag {
    let branch = match shared_core::port::agent_branch_for(wt_path.to_string()) {
        Ok(b) => b,
        Err(e) => return OkFlag::no(e),
    };
    let _ = git(cwd, &["worktree", "prune"]);
    if git(
        cwd,
        &["worktree", "add", wt_path, "-b", &branch, base_branch],
    )
    .is_ok()
    {
        return OkFlag::yes();
    }
    if reuse_branch && git(cwd, &["worktree", "add", wt_path, &branch]).is_ok() {
        return OkFlag::yes();
    }
    match git(cwd, &["worktree", "add", wt_path, base_branch]) {
        Ok(_) => OkFlag::yes(),
        Err(e) => OkFlag::no(e),
    }
}

/// Forced removal of an agent's worktree.
pub fn remove_worktree(cwd: &str, wt_path: &str) -> OkFlag {
    match git(cwd, &["worktree", "remove", "--force", wt_path]) {
        Ok(_) => OkFlag::yes(),
        Err(e) => OkFlag::no(e),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnintegratedWork {
    pub keep: bool,
    pub detail: String,
    pub branch: String,
    pub dirty: bool,
    pub ahead: i64,
}

/// `worktreeHasUnintegratedWork`: dirty tree or commits ahead of base → keep. Fails safe.
pub fn worktree_has_unintegrated_work(wt_path: &str, base_branch: &str) -> UnintegratedWork {
    let branch = match get_branch(wt_path) {
        OrError::Ok(GitBranchInfo {
            current: Some(c), ..
        }) if !c.is_empty() => c,
        _ => "(detached)".into(),
    };
    let dirty = match git(wt_path, &["status", "--porcelain"]) {
        Ok(o) => !o.trim().is_empty(),
        Err(_) => true,
    };
    let mut ahead = 0;
    let mut ahead_known = true;
    match git(
        wt_path,
        &["rev-list", "--count", &format!("{base_branch}..HEAD")],
    ) {
        Ok(o) => ahead = parse_int(o.trim()).unwrap_or(0),
        Err(_) => ahead_known = false,
    }
    let keep = dirty || ahead > 0 || !ahead_known;
    let detail = format!(
        "dirty={dirty}, commitsAheadOf({base_branch})={}",
        if ahead_known {
            ahead.to_string()
        } else {
            "unknown".into()
        }
    );
    UnintegratedWork {
        keep,
        detail,
        branch,
        dirty,
        ahead,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GcVerdict {
    pub gc: bool,
    pub detail: String,
}

/// `worktreeIsGcSafe`: clean AND (0 commits ahead OR tree identical to base). Fails safe.
pub fn worktree_is_gc_safe(wt_path: &str, base_branch: &str) -> GcVerdict {
    let v = |gc: bool, detail: String| GcVerdict { gc, detail };
    let status = match git(wt_path, &["status", "--porcelain"]) {
        Ok(o) => o,
        Err(_) => return v(false, "status query failed".into()),
    };
    if !status.trim().is_empty() {
        return v(false, "working tree dirty".into());
    }
    if let Ok(o) = git(
        wt_path,
        &["rev-list", "--count", &format!("{base_branch}..HEAD")],
    ) && parse_int(o.trim()) == Some(0)
    {
        return v(true, format!("clean + 0 commits ahead of {base_branch}"));
    }
    if git(wt_path, &["diff", "--quiet", base_branch, "HEAD"]).is_ok() {
        return v(
            true,
            format!("clean + tree identical to {base_branch} (integrated/squashed)"),
        );
    }
    v(false, format!("clean but content not yet in {base_branch}"))
}

// ─── history / compare / checkout ───────────────────────────────────────────

static SAFE_REV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9A-Za-z._/^~@{}-]+$").unwrap());

/// Renderer-supplied revs are untrusted: conservative charset, no leading '-'.
pub fn is_safe_rev(rev: &str) -> bool {
    !rev.is_empty() && rev.chars().count() <= 256 && !rev.starts_with('-') && SAFE_REV.is_match(rev)
}

/// `getLogGraph(cwd, n, skip = 0)`: topo-ordered `--all` history page.
pub fn get_log_graph(cwd: &str, n: i64, skip: i64) -> OrError<Vec<GitCommit>> {
    let sep = '\x1e';
    let fsep = "\x1f";
    let fmt = format!("{}{sep}", ["%H", "%P", "%s", "%an", "%at", "%D"].join(fsep));
    let mut args = vec![
        "log".to_string(),
        "--all".into(),
        "--topo-order".into(),
        format!("--max-count={n}"),
    ];
    if skip > 0 {
        args.push(format!("--skip={skip}"));
    }
    args.push(format!("--pretty=format:{fmt}"));
    let out = match run_git(cwd, &args, 15000) {
        Ok(o) => o,
        Err(e) => return OrError::Err(e),
    };
    let mut commits = Vec::new();
    for rec in out.split(sep) {
        if rec.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = rec.split(fsep).collect();
        let sha = f[0];
        if sha.is_empty() {
            continue;
        }
        let get = |i: usize| f.get(i).copied().unwrap_or("");
        let sha = sha.trim().to_string();
        commits.push(GitCommit {
            short_sha: sha.chars().take(7).collect(),
            sha,
            parents: get(1)
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
            subject: get(2).to_string(),
            author: get(3).to_string(),
            time: parse_int(get(4)).unwrap_or(0),
            refs: get(5)
                .split(", ")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
        });
    }
    OrError::Ok(commits)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitFile {
    pub path: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

/// `-z --name-status` records: STATUS\0path\0, renames/copies STATUS<score>\0old\0new\0.
fn parse_name_status_z(stdout: &str) -> Vec<GitCommitFile> {
    let tokens: Vec<&str> = stdout.split('\0').filter(|t| !t.is_empty()).collect();
    let mut files = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status = tokens[i];
        let Some(kind) = status.chars().next().filter(|c| c.is_ascii_uppercase()) else {
            i += 1;
            continue;
        };
        if kind == 'R' || kind == 'C' {
            let old = tokens.get(i + 1).map(|s| s.to_string());
            let path = tokens.get(i + 2);
            i += 2;
            if let Some(p) = path {
                files.push(GitCommitFile {
                    path: p.to_string(),
                    status: kind.to_string(),
                    old_path: old,
                });
            }
        } else {
            let path = tokens.get(i + 1);
            i += 1;
            if let Some(p) = path {
                files.push(GitCommitFile {
                    path: p.to_string(),
                    status: kind.to_string(),
                    old_path: None,
                });
            }
        }
        i += 1;
    }
    files
}

/// Files touched by one commit (rename-aware).
pub fn get_commit_files(cwd: &str, sha: &str) -> OrError<Vec<GitCommitFile>> {
    if !is_safe_rev(sha) {
        return OrError::Err("invalid revision".into());
    }
    match git(
        cwd,
        &[
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--root",
            "-z",
            "-M",
            "--name-status",
            sha,
            "--",
        ],
    ) {
        Ok(o) => OrError::Ok(parse_name_status_z(&o)),
        Err(e) => OrError::Err(e),
    }
}

const MAX_SHOW_BYTES: i64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAtRev {
    pub exists: bool,
    pub is_binary: bool,
    pub content: String,
}

/// One side of a rev-pinned diff.
pub fn get_file_at_rev(cwd: &str, rev: &str, rel_path: &str) -> Outcome<FileAtRev> {
    if !is_safe_rev(rev) {
        return Outcome::Err("invalid revision".into());
    }
    if safe_resolve(cwd, rel_path).is_none() {
        return Outcome::Err("path escapes repository root".into());
    }
    let absent = || {
        Outcome::Ok(FileAtRev {
            exists: false,
            is_binary: false,
            content: String::new(),
        })
    };
    let spec = format!("{rev}:{rel_path}");
    let Ok(size) = git(cwd, &["cat-file", "-s", &spec]) else {
        return absent();
    };
    if parse_int(size.trim()).unwrap_or(0) > MAX_SHOW_BYTES {
        return Outcome::Err("file too large to diff (>2 MB)".into());
    }
    let Ok(content) = git(cwd, &["show", &spec]) else {
        return absent();
    };
    if content.contains('\0') {
        return Outcome::Ok(FileAtRev {
            exists: true,
            is_binary: true,
            content: String::new(),
        });
    }
    Outcome::Ok(FileAtRev {
        exists: true,
        is_binary: false,
        content,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCompare {
    pub ahead: i64,
    pub behind: i64,
    pub merge_base: Option<String>,
    pub files: Vec<GitCommitFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CompareMode {
    Two,
    Three,
}

/// Compare two refs: `Three` (PR-style, since the merge base) or `Two` (literal state).
pub fn compare_refs(cwd: &str, base: &str, head: &str, mode: CompareMode) -> OrError<GitCompare> {
    if !is_safe_rev(base) || !is_safe_rev(head) {
        return OrError::Err("invalid revision".into());
    }
    let counts = match git(
        cwd,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{base}...{head}"),
        ],
    ) {
        Ok(o) => o,
        Err(e) => return OrError::Err(e),
    };
    let nums: Vec<i64> = counts
        .trim()
        .split('\t')
        .map(|x| parse_int(x).unwrap_or(0))
        .collect();
    let behind = nums.first().copied().unwrap_or(0);
    let ahead = nums.get(1).copied().unwrap_or(0);
    let merge_base = git(cwd, &["merge-base", base, head])
        .ok()
        .map(|s| s.trim().to_string());
    let args = match mode {
        CompareMode::Three => sv(&[
            "diff",
            "-z",
            "-M",
            "--name-status",
            &format!("{base}...{head}"),
            "--",
        ]),
        CompareMode::Two => sv(&["diff", "-z", "-M", "--name-status", base, head, "--"]),
    };
    match run_git(cwd, &args, 15000) {
        Ok(o) => OrError::Ok(GitCompare {
            ahead,
            behind,
            merge_base,
            files: parse_name_status_z(&o),
        }),
        Err(e) => OrError::Err(e),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitWorktreeInfo {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
}

pub fn list_worktrees(cwd: &str) -> OrError<Vec<GitWorktreeInfo>> {
    let out = match git(cwd, &["worktree", "list", "--porcelain"]) {
        Ok(o) => o,
        Err(e) => return OrError::Err(e),
    };
    let mut list = Vec::new();
    let mut cur: Option<GitWorktreeInfo> = None;
    for line in out.split('\n') {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(c) = cur.take() {
                list.push(c);
            }
            cur = Some(GitWorktreeInfo {
                path: p.to_string(),
                head: String::new(),
                branch: None,
            });
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            if let Some(c) = cur.as_mut() {
                c.head = h.to_string();
            }
        } else if let Some(b) = line.strip_prefix("branch ")
            && let Some(c) = cur.as_mut()
        {
            c.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
        }
    }
    if let Some(c) = cur.take() {
        list.push(c);
    }
    OrError::Ok(list)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checkout {
    pub detached: bool,
}

static HELD_ELSEWHERE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)already checked out|already used by worktree").unwrap());

/// Guarded checkout: refuses a dirty tree; names the worktree holding a busy branch.
pub fn checkout_ref(cwd: &str, rf: &str, detach: bool) -> Outcome<Checkout> {
    if !is_safe_rev(rf) {
        return Outcome::Err("invalid revision".into());
    }
    let st = match get_status(cwd) {
        OrError::Ok(s) => s,
        OrError::Err(e) => return Outcome::Err(format!("could not verify a clean tree: {e}")),
    };
    let dirty = st.staged.len() + st.unstaged.len();
    if dirty > 0 {
        return Outcome::Err(format!(
            "working tree has {dirty} uncommitted change{} — commit or stash first",
            if dirty == 1 { "" } else { "s" }
        ));
    }
    let args = if detach {
        sv(&["switch", "--detach", rf])
    } else {
        sv(&["switch", rf])
    };
    match run_git(cwd, &args, 15000) {
        Ok(_) => Outcome::Ok(Checkout { detached: detach }),
        Err(e) => {
            if HELD_ELSEWHERE.is_match(&e) {
                let want = rf.strip_prefix("refs/heads/").unwrap_or(rf);
                if let OrError::Ok(wts) = list_worktrees(cwd)
                    && let Some(h) = wts.iter().find(|w| w.branch.as_deref() == Some(want))
                {
                    return Outcome::Err(format!(
                        "'{rf}' is checked out in another worktree: {}",
                        h.path
                    ));
                }
            }
            Outcome::Err(e)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::path_util::join;
    use std::os::unix::fs::symlink;

    /// `git <args>` in `cwd`, panicking on failure (test setup only).
    pub(crate) fn g(cwd: &str, args: &[&str]) -> String {
        // The machine's global config may sign commits (gpg): never in test repos.
        let out = Command::new("git")
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A canonical temp dir (macOS `/var` → `/private/var`).
    pub(crate) fn tmp() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        let p = std::fs::canonicalize(d.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        (d, p)
    }

    /// A repo on `main` with one commit (`a.txt` when `with_file`, else empty).
    pub(crate) fn make_repo(with_file: bool) -> (tempfile::TempDir, String) {
        let (d, repo) = tmp();
        g(&repo, &["init", "-q", "-b", "main"]);
        g(&repo, &["config", "user.email", "t@t.t"]);
        g(&repo, &["config", "user.name", "t"]);
        if with_file {
            std::fs::write(join(&[repo.as_str(), "a.txt"]), "a").unwrap();
            g(&repo, &["add", "."]);
            g(&repo, &["commit", "-q", "-m", "init"]);
        } else {
            g(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
        }
        (d, repo)
    }

    fn status(repo: &str) -> GitStatus {
        get_status(repo).ok().expect("getStatus failed")
    }

    fn ground_truth(repo: &str) -> Vec<String> {
        let out = g(repo, &["status", "--porcelain=v1", "--untracked-files=all"]);
        let mut paths = Vec::new();
        for line in out.split('\n').filter(|l| !l.is_empty()) {
            // `g` trims, so the first line may have lost its leading space.
            let rest = if line.len() > 3 && &line[2..3] == " " {
                &line[3..]
            } else {
                &line[2..]
            };
            paths.extend(rest.split(" -> ").map(String::from));
        }
        paths
    }

    fn assert_rename(repo: &str, old: &str, new: &str) -> GitStatus {
        let s = status(repo);
        let real = ground_truth(repo);
        let reported: Vec<String> = s
            .staged
            .iter()
            .map(|e| e.path.clone())
            .chain(s.unstaged.iter().map(|e| e.path.clone()))
            .chain(s.untracked.iter().cloned())
            .collect();
        assert!(
            reported.iter().all(|p| real.contains(p)),
            "phantoms: {reported:?} vs {real:?}"
        );
        let staged = s
            .staged
            .iter()
            .find(|e| e.path == new)
            .expect("staged rename target");
        assert_eq!(staged.old_path.as_deref(), Some(old));
        s
    }

    fn commit_file(repo: &str, name: &str, body: &str) {
        std::fs::write(join(&[repo, name]), body).unwrap();
        g(repo, &["add", "-A"]);
        g(repo, &["commit", "-q", "-m", name]);
    }

    #[test]
    fn staged_git_mv_is_one_rename() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "alpha.txt", "hello\n");
        g(&repo, &["mv", "alpha.txt", "beta.txt"]);
        let s = assert_rename(&repo, "alpha.txt", "beta.txt");
        assert!(s.unstaged.is_empty());
    }

    #[test]
    fn editor_rename_parses_the_same() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "old-name.txt", "content\n");
        std::fs::remove_file(join(&[repo.as_str(), "old-name.txt"])).unwrap();
        std::fs::write(join(&[repo.as_str(), "new-name.txt"]), "content\n").unwrap();
        g(&repo, &["add", "-A"]);
        let s = assert_rename(&repo, "old-name.txt", "new-name.txt");
        assert!(s.unstaged.is_empty());
    }

    #[test]
    fn rename_does_not_swallow_the_next_record() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "a.txt", "x\n");
        g(&repo, &["mv", "a.txt", "b.txt"]);
        std::fs::write(join(&[repo.as_str(), "new.txt"]), "n\n").unwrap();
        let s = assert_rename(&repo, "a.txt", "b.txt");
        assert!(s.untracked.contains(&"new.txt".to_string()));
    }

    #[test]
    fn rm_record_keeps_old_path_and_unstaged_modify() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "a.txt", "x\n");
        g(&repo, &["mv", "a.txt", "b.txt"]);
        std::fs::write(join(&[repo.as_str(), "b.txt"]), "y\n").unwrap();
        let s = status(&repo);
        let st = s.staged.iter().find(|e| e.path == "b.txt").unwrap();
        assert_eq!(
            (st.index.as_str(), st.old_path.as_deref()),
            ("R", Some("a.txt"))
        );
        assert!(
            s.unstaged
                .iter()
                .any(|e| e.path == "b.txt" && e.worktree == "M")
        );
    }

    #[test]
    fn two_char_old_path_is_kept() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "ab", "x\n");
        g(&repo, &["mv", "ab", "cd"]);
        assert_rename(&repo, "ab", "cd");
    }

    #[test]
    fn unstaged_rename_is_delete_plus_untracked() {
        let (_d, repo) = make_repo(false);
        commit_file(&repo, "a.txt", "x\n");
        std::fs::rename(
            join(&[repo.as_str(), "a.txt"]),
            join(&[repo.as_str(), "b.txt"]),
        )
        .unwrap();
        let s = status(&repo);
        assert!(
            s.unstaged
                .iter()
                .any(|e| e.path == "a.txt" && e.worktree == "D")
        );
        assert!(s.untracked.contains(&"b.txt".to_string()));
    }

    #[test]
    fn branch_branches_repo_root() {
        let (_d, repo) = make_repo(true);
        assert_eq!(
            get_branch(&repo).ok().unwrap().current.as_deref(),
            Some("main")
        );
        assert!(is_repo(&repo));
        let b = get_branches(&repo).ok().unwrap();
        assert_eq!(b.current.as_deref(), Some("main"));
        assert_eq!(b.local, vec!["main"]);
        std::fs::create_dir_all(join(&[repo.as_str(), "sub"])).unwrap();
        assert_eq!(
            main_repo_root(&join(&[repo.as_str(), "sub"])).as_deref(),
            Some(repo.as_str())
        );
        let (_e, plain) = tmp();
        assert!(!is_repo(&plain));
        assert_eq!(main_repo_root(&plain), None);
        assert!(matches!(get_branch(&plain), OrError::Err(_)));
    }

    #[test]
    fn diff_history_compare_checkout() {
        let (_d, repo) = make_repo(true);
        std::fs::write(join(&[repo.as_str(), "a.txt"]), "b").unwrap();
        let d = get_diff(&repo, "a.txt").ok().unwrap();
        assert_eq!((d.head.as_str(), d.working.as_str()), ("a", "b"));
        assert!(d.head_exists && d.working_exists && !d.is_binary);
        assert_eq!(
            get_diff(&repo, "../x").error(),
            Some("path escapes repository root")
        );
        let new = get_diff(&repo, "new.txt").ok().unwrap();
        assert!(!new.head_exists && !new.working_exists);

        // checkout refuses a dirty tree
        let c = checkout_ref(&repo, "main", true);
        assert!(
            c.error()
                .unwrap()
                .starts_with("working tree has 1 uncommitted change —")
        );
        g(&repo, &["checkout", "-q", "--", "a.txt"]);
        g(&repo, &["checkout", "-q", "-b", "feat"]);
        commit_file(&repo, "f.txt", "f");
        g(&repo, &["mv", "a.txt", "z.txt"]);
        g(&repo, &["commit", "-q", "-m", "mv"]);

        let log = get_log_graph(&repo, 10, 0).ok().unwrap();
        assert_eq!(log.len(), 3);
        assert_eq!(log[0].subject, "mv");
        assert_eq!(log[0].short_sha.len(), 7);
        assert!(log[0].refs.iter().any(|r| r.contains("feat")));
        assert_eq!(log[0].parents, vec![log[1].sha.clone()]);
        assert_eq!(get_log_graph(&repo, 10, 2).ok().unwrap().len(), 1);

        let files = get_commit_files(&repo, &log[0].sha).ok().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, "R");
        assert_eq!(
            (files[0].path.as_str(), files[0].old_path.as_deref()),
            ("z.txt", Some("a.txt"))
        );
        assert_eq!(
            get_commit_files(&repo, "-x").into_result().unwrap_err(),
            "invalid revision"
        );

        let at = get_file_at_rev(&repo, "main", "a.txt").ok().unwrap();
        assert_eq!((at.exists, at.content.as_str()), (true, "a"));
        assert!(!get_file_at_rev(&repo, "main", "f.txt").ok().unwrap().exists);

        let cmp = compare_refs(&repo, "main", "feat", CompareMode::Three)
            .ok()
            .unwrap();
        assert_eq!((cmp.ahead, cmp.behind), (2, 0));
        assert!(cmp.merge_base.is_some());
        assert_eq!(cmp.files.len(), 2);

        let ok = checkout_ref(&repo, "main", false);
        assert!(ok.is_ok(), "{:?}", ok.error());
        assert_eq!(
            get_branch(&repo).ok().unwrap().current.as_deref(),
            Some("main")
        );
    }

    #[test]
    fn checkout_names_the_worktree_holding_the_branch() {
        let (_d, repo) = make_repo(true);
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "w"]);
        g(&repo, &["worktree", "add", "-q", "-b", "side", &wt]);
        let r = checkout_ref(&repo, "side", false);
        assert_eq!(
            r.error().unwrap(),
            format!("'side' is checked out in another worktree: {wt}")
        );
        let wts = list_worktrees(&repo).ok().unwrap();
        assert_eq!(wts.len(), 2);
        assert_eq!(wts[1].branch.as_deref(), Some("side"));
    }

    #[test]
    fn unintegrated_work_and_gc() {
        let (_d, repo) = make_repo(true);
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "w"]);
        g(&repo, &["worktree", "add", "-q", "-b", "agent/w", &wt]);
        let w = worktree_has_unintegrated_work(&wt, "main");
        assert!(!w.keep);
        assert_eq!(w.detail, "dirty=false, commitsAheadOf(main)=0");
        assert_eq!(w.branch, "agent/w");
        assert!(worktree_is_gc_safe(&wt, "main").gc);
        commit_file(&wt, "x.txt", "x");
        let w = worktree_has_unintegrated_work(&wt, "main");
        assert!(w.keep && w.ahead == 1);
        assert!(!worktree_is_gc_safe(&wt, "main").gc);
        std::fs::write(join(&[wt.as_str(), "y"]), "y").unwrap();
        assert_eq!(
            worktree_is_gc_safe(&wt, "main").detail,
            "working tree dirty"
        );
        let w = worktree_has_unintegrated_work(&wt, "nope");
        assert!(w.keep);
        assert!(w.detail.ends_with("=unknown"));
    }

    #[test]
    fn safe_rev() {
        assert!(is_safe_rev("main"));
        assert!(is_safe_rev("HEAD~2"));
        assert!(is_safe_rev("origin/feat-x"));
        assert!(!is_safe_rev(""));
        assert!(!is_safe_rev("-rf"));
        assert!(!is_safe_rev("a b"));
        assert!(!is_safe_rev(&"a".repeat(257)));
    }

    #[test]
    fn name_status_parser() {
        let f = parse_name_status_z("abc123\0M\0a.txt\0R100\0old\0new\0D\0gone\0");
        assert_eq!(f.len(), 3);
        assert_eq!(f[1].old_path.as_deref(), Some("old"));
        assert_eq!(f[2].status, "D");
    }

    #[test]
    fn diff_refuses_a_symlink_escape() {
        let (_d, dir) = tmp();
        let root = join(&[dir.as_str(), "workspace"]);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(join(&[dir.as_str(), "secret.txt"]), "s").unwrap();
        symlink(
            join(&[dir.as_str(), "secret.txt"]),
            join(&[root.as_str(), "innocent.txt"]),
        )
        .unwrap();
        let r = get_diff(&root, "innocent.txt");
        assert!(!r.is_ok());
    }

    #[test]
    fn diff_refuses_a_final_component_swapped_mid_call() {
        let (_d, dir) = tmp();
        let root = join(&[dir.as_str(), "workspace"]);
        std::fs::create_dir_all(&root).unwrap();
        let target = join(&[root.as_str(), "real.txt"]);
        std::fs::write(&target, "in-workspace\n").unwrap();
        let secret = join(&[dir.as_str(), "secret.txt"]);
        std::fs::write(&secret, "s").unwrap();
        let shim = join(&[dir.as_str(), "git-shim"]);
        std::fs::write(
            &shim,
            format!("#!/bin/sh\nrm -f '{target}'\nln -s '{secret}' '{target}'\nexit 1\n"),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        GIT_PROGRAM.with(|g| *g.borrow_mut() = shim.clone());
        let r = get_diff(&root, "real.txt");
        GIT_PROGRAM.with(|g| *g.borrow_mut() = "git".into());
        assert!(
            std::fs::symlink_metadata(&target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let d = r.ok().expect("ok");
        assert!(!d.working_exists);
        assert_eq!(d.working, "");
    }

    #[test]
    #[ignore = "attend shared-core: agent_branch_for"]
    fn add_worktree_relaunch_and_fresh() {
        let (_d, repo) = make_repo(true);
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "balin-1"]);
        assert!(add_worktree(&repo, &wt, "main", false).ok);
        commit_file(&wt, "work.txt", "w");
        g(&repo, &["worktree", "remove", "--force", &wt]);
        assert!(add_worktree(&repo, &wt, "main", true).ok);
        assert_eq!(
            g(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "agent/balin-1"
        );
        assert!(std::path::Path::new(&join(&[wt.as_str(), "work.txt"])).exists());
        // a fresh spawn never picks up the old branch
        g(&repo, &["worktree", "remove", "--force", &wt]);
        add_worktree(&repo, &wt, "main", false);
        assert!(!std::path::Path::new(&join(&[wt.as_str(), "work.txt"])).exists());
        // a folder deleted by hand without prune can be added again
        let wt2 = join(&[home.as_str(), "balin-2"]);
        assert!(add_worktree(&repo, &wt2, "main", false).ok);
        std::fs::remove_dir_all(&wt2).unwrap();
        assert!(add_worktree(&repo, &wt2, "main", true).ok);
        assert!(std::path::Path::new(&join(&[wt2.as_str(), "a.txt"])).exists());
    }

    #[test]
    fn remove_worktree_reports() {
        let (_d, repo) = make_repo(true);
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "w"]);
        g(&repo, &["worktree", "add", "-q", "-b", "x", &wt]);
        assert_eq!(
            remove_worktree(&repo, &wt),
            OkFlag {
                ok: true,
                error: None
            }
        );
        assert!(!remove_worktree(&repo, &wt).ok);
    }

    #[test]
    fn run_git_errors() {
        let (_d, dir) = tmp();
        let e = run_git(&dir, &sv(&["rev-parse", "HEAD"]), 8000).unwrap_err();
        assert!(e.contains("not a git repository"), "{e}");
        let e = run_git("/nonexistent/dir", &sv(&["status"]), 8000).unwrap_err();
        assert_eq!(e, "spawn git ENOENT");
        assert_eq!(parse_int(" 12abc"), Some(12));
        assert_eq!(parse_int("x"), None);
    }

    #[test]
    fn or_error_shape() {
        let e: OrError<GitBranchInfo> = OrError::Err("boom".into());
        assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"error":"boom"}"#);
    }
}
