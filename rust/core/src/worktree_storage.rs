//! Port of `src/main/worktreeStorage.ts`: disk usage of the agents' worktrees
//! (`<harness>/worktrees/*`) for the Storage settings tab, and their guarded removal.
//! Nothing runs in the background: a scan happens on demand.
//!
//! Public API:
//! - `WorktreeState`, `WorktreeEntry`, `HarnessEntry`, `StorageScan`, `RemoveResult`,
//!   `RefuseReason`, `RemoveOpts`, `AutoPurgeResult`.
//! - `is_inside(child, parent)`, `harness_homes(parent, repo_harnesses)`, `dir_size_bytes(p)`.
//! - `classify_worktree(wt, live_cwds)`, `scan_storage(homes, live_cwds)`.
//! - `remove_worktrees(paths, opts)`, `auto_purge(homes, live_cwds)`.

use crate::fs::rm_recursive_force;
use crate::git::{git_program, parse_int, run_process};
use crate::path_util::{basename, dirname, is_absolute, join, relative, resolve, resolve1};
use regex::Regex;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// `unknown`: git could not tell — treated as at risk, like `dirty`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorktreeState {
    Safe,
    Unmerged,
    Dirty,
    Unknown,
    Active,
    Orphan,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeEntry {
    pub path: String,
    pub name: String,
    /// Root of the repo this worktree belongs to; `None` for an orphan.
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub state: WorktreeState,
    /// Commits on HEAD missing from the closest base branch.
    pub ahead_count: u64,
    /// Modified or untracked entries, `node_modules` excluded.
    pub dirty_count: u64,
    /// 0 from `classify_worktree`; measured by `scan_storage`.
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessEntry {
    pub home: String,
    pub name: String,
    pub size_bytes: u64,
    pub worktrees: Vec<WorktreeEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageScan {
    pub total_bytes: u64,
    pub harnesses: Vec<HarnessEntry>,
}

const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const DU_TIMEOUT: Duration = Duration::from_secs(120);

/// git with `GIT_OPTIONAL_LOCKS=0`, stderr dropped, a 30 s timeout.
fn git(cwd: &str, args: &[&str]) -> (bool, String) {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    match run_process(
        &git_program(),
        &args,
        Some(cwd),
        &[("GIT_OPTIONAL_LOCKS", "0")],
        GIT_TIMEOUT,
    ) {
        Ok(r) => (r.code == Some(0), r.stdout),
        Err(_) => (false, String::new()),
    }
}

fn real(p: &str) -> String {
    std::fs::canonicalize(p)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_else(|_| resolve1(p))
}

/// True when `child` is `parent` or lies inside it.
pub fn is_inside(child: &str, parent: &str) -> bool {
    let rel = relative(&real(parent), &real(child));
    rel.is_empty() || (!rel.starts_with("..") && !is_absolute(&rel))
}

fn is_dir(p: &str) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// A harness holds its hive or its rosters; anything else under the parent is the user's.
fn looks_like_harness(p: &str) -> bool {
    is_dir(&join(&[p, "hive"]))
        || is_dir(&join(&[p, "rosters"]))
        || Path::new(&join(&[p, "roster.json"])).exists()
}

/// Harness folders: sub-folders of `parent` plus the mapped homes, deduped, sorted.
pub fn harness_homes<'a>(
    parent: &str,
    repo_harnesses: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |p: String| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                add(join(&[parent, &e.file_name().to_string_lossy()]));
            }
        }
    }
    for h in repo_harnesses {
        if is_dir(h) {
            add(resolve1(h));
        }
    }
    let mut homes: Vec<String> = out
        .into_iter()
        .filter(|p| is_dir(p) && looks_like_harness(p))
        .collect();
    homes.sort();
    homes
}

fn walk_size(d: &str) -> u64 {
    let Ok(rd) = std::fs::read_dir(d) else {
        return 0;
    };
    let mut total = 0;
    for e in rd.flatten() {
        let f = join(&[d, &e.file_name().to_string_lossy()]);
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            total += walk_size(&f);
        } else if let Ok(m) = std::fs::symlink_metadata(&f) {
            total += m.len();
        }
    }
    total
}

/// Size on disk via `du -sk`; a recursive lstat walk if `du` is unavailable. A timed-out
/// `du` counts as 0 (unknown), not a reason to walk it again.
pub fn dir_size_bytes(p: &str) -> u64 {
    let du = match run_process(
        "du",
        &["-sk".to_string(), p.to_string()],
        None,
        &[],
        DU_TIMEOUT,
    ) {
        Err(_) => None,
        Ok(r) if r.signaled => Some(0),
        Ok(r) => {
            let first = r.stdout.split_whitespace().next().unwrap_or("");
            parse_int(first).map(|kb| kb.max(0) as u64 * 1024)
        }
    };
    du.unwrap_or_else(|| walk_size(p))
}

enum Link {
    Repo(String),
    Gone,
    Other,
}

static GITDIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^gitdir:\s*(.+)\s*$").unwrap());

/// What a worktree's `.git` says: its repo root, a dead link (the only true orphan), or
/// anything else (no `.git`, a full clone…).
fn repo_of(wt_path: &str) -> Link {
    let dot_git = join(&[wt_path, ".git"]);
    let Ok(m) = std::fs::symlink_metadata(&dot_git) else {
        return Link::Other;
    };
    if !m.is_file() {
        return Link::Other;
    }
    let Ok(text) = std::fs::read_to_string(&dot_git) else {
        return Link::Other;
    };
    let Some(c) = GITDIR.captures(&text) else {
        return Link::Other;
    };
    let gitdir = resolve(&[wt_path, c[1].trim()]);
    if !Path::new(&gitdir).exists() {
        return Link::Gone;
    }
    // <repo>/.git/worktrees/<name>
    let common = dirname(&dirname(&gitdir));
    if basename(&common) != ".git" {
        return Link::Other;
    }
    Link::Repo(real(&dirname(&common)))
}

fn touches_node_modules(porcelain_line: &str) -> bool {
    let rest: String = porcelain_line.chars().skip(3).collect();
    let rest = rest.strip_prefix('"').unwrap_or(&rest);
    let rest = rest.strip_suffix('"').unwrap_or(rest);
    rest.split(" -> ")
        .any(|x| x.split('/').any(|seg| seg == "node_modules"))
}

fn base_branches(wt_path: &str, repo: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let (ok, o) = git(wt_path, &["rev-parse", "--abbrev-ref", "origin/HEAD"]);
    let o = o.trim();
    if ok && !o.is_empty() && o != "origin/HEAD" {
        out.push(o.to_string());
    }
    for b in ["main", "master"] {
        if git(
            wt_path,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{b}"),
            ],
        )
        .0
        {
            out.push(b.to_string());
        }
    }
    let (ok, c) = git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let c = c.trim();
    if ok && !c.is_empty() && c != "HEAD" {
        out.push(c.to_string());
    }
    let mut seen = HashSet::new();
    out.retain(|b| seen.insert(b.clone()));
    out
}

/// True when HEAD is reachable from some remote-tracking branch (as last fetched).
fn on_remote_branch(wt_path: &str) -> bool {
    let (ok, out) = git(
        wt_path,
        &[
            "for-each-ref",
            "--count=1",
            "--contains",
            "HEAD",
            "--format=%(refname)",
            "refs/remotes",
        ],
    );
    ok && !out.trim().is_empty()
}

/// State of one worktree; precedence active > orphan > unknown > dirty > unmerged > safe.
/// `size_bytes` is left at 0.
pub fn classify_worktree(wt_path: &str, live_cwds: &[String]) -> WorktreeEntry {
    let mut e = WorktreeEntry {
        path: wt_path.to_string(),
        name: basename(wt_path),
        repo: None,
        branch: None,
        state: WorktreeState::Unknown,
        ahead_count: 0,
        dirty_count: 0,
        size_bytes: 0,
    };
    let with = |mut e: WorktreeEntry, s: WorktreeState| {
        e.state = s;
        e
    };
    if live_cwds.iter().any(|c| is_inside(c, wt_path)) {
        return with(e, WorktreeState::Active);
    }
    let repo = match repo_of(wt_path) {
        Link::Gone => return with(e, WorktreeState::Orphan),
        Link::Other => return with(e, WorktreeState::Unknown),
        Link::Repo(r) => r,
    };
    e.repo = Some(repo.clone());
    let (ok, br) = git(wt_path, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if !ok {
        return with(e, WorktreeState::Unknown);
    }
    e.branch = if br.trim() == "HEAD" {
        None
    } else {
        Some(br.trim().to_string())
    };

    let (ok, status) = git(wt_path, &["status", "--porcelain"]);
    if !ok {
        return with(e, WorktreeState::Unknown);
    }
    let keep = |l: &&str| !l.trim().is_empty() && !touches_node_modules(l);
    let lines = status.split('\n').filter(keep).count();
    if lines > 0 {
        // Dirty: count every untracked file, since that count is what a removal loses.
        let (ok, all) = git(wt_path, &["status", "--porcelain", "--untracked-files=all"]);
        let files = if ok {
            all.split('\n').filter(keep).count()
        } else {
            lines
        };
        e.dirty_count = files.max(lines) as u64;
        return with(e, WorktreeState::Dirty);
    }

    let mut ahead: Option<i64> = None;
    for b in base_branches(wt_path, &repo) {
        if git(wt_path, &["merge-base", "--is-ancestor", "HEAD", &b]).0 {
            return with(e, WorktreeState::Safe);
        }
        if let Some(n) = parse_int(
            git(wt_path, &["rev-list", "--count", &format!("{b}..HEAD")])
                .1
                .trim(),
        ) {
            ahead = Some(ahead.map_or(n, |a| a.min(n)));
        }
    }
    // Already on a remote branch (an open PR, a pushed detached HEAD): nothing is lost.
    if on_remote_branch(wt_path) {
        return with(e, WorktreeState::Safe);
    }
    e.ahead_count = ahead.unwrap_or(0).max(0) as u64;
    with(e, WorktreeState::Unmerged)
}

/// `mapLimit`: `f` over `items` with at most `limit` running at once, results in order.
fn map_limit<T: Sync, R: Send>(items: &[T], limit: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let slots: Vec<parking_lot::Mutex<Option<R>>> = items
        .iter()
        .map(|_| parking_lot::Mutex::new(None))
        .collect();
    std::thread::scope(|s| {
        for _ in 0..limit.min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= items.len() {
                        break;
                    }
                    *slots[i].lock() = Some(f(&items[i]));
                }
            });
        }
    });
    slots.into_iter().filter_map(|m| m.into_inner()).collect()
}

/// Classify the given worktrees (those inside one of `homes`; others are ignored). Live cwds
/// are deliberately ignored: mission agents are still running when the check is made.
pub fn classify_paths(paths: &[String], homes: &[String]) -> Vec<WorktreeEntry> {
    paths
        .iter()
        .filter(|p| homes.iter().any(|h| is_inside(p, h)))
        .map(|p| classify_worktree(p, &[]))
        .collect()
}

pub fn scan_storage(homes: &[String], live_cwds: &[String]) -> StorageScan {
    let mut harnesses = Vec::new();
    for home in homes {
        let root = join(&[home.as_str(), "worktrees"]);
        let dirs: Vec<String> = std::fs::read_dir(&root)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| join(&[root.as_str(), &e.file_name().to_string_lossy()]))
                    .collect()
            })
            .unwrap_or_default();
        let mut worktrees = map_limit(&dirs, 4, |p| {
            let mut e = classify_worktree(p, live_cwds);
            e.size_bytes = dir_size_bytes(p);
            e
        });
        worktrees.sort_by_key(|w| std::cmp::Reverse(w.size_bytes));
        // The worktrees are already measured: only the rest of the home is walked.
        let mut rest = 0;
        if let Ok(rd) = std::fs::read_dir(home) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name != "worktrees" {
                    rest += dir_size_bytes(&join(&[home.as_str(), name.as_str()]));
                }
            }
        }
        let size_bytes = rest + worktrees.iter().map(|w| w.size_bytes).sum::<u64>();
        harnesses.push(HarnessEntry {
            home: home.clone(),
            name: basename(home),
            size_bytes,
            worktrees,
        });
    }
    harnesses.sort_by_key(|h| std::cmp::Reverse(h.size_bytes));
    StorageScan {
        total_bytes: harnesses.iter().map(|h| h.size_bytes).sum(),
        harnesses,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RefuseReason {
    Active,
    NeedsConfirmation,
    OutsideHarness,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub path: String,
    pub reason: RefuseReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct RemoveResult {
    pub removed: Vec<String>,
    pub refused: Vec<Refused>,
}

pub struct RemoveOpts<'a> {
    pub homes: &'a [String],
    pub confirmed: &'a [String],
    /// Re-read before each entry: a long purge must still see an agent started meanwhile.
    pub live_cwds: &'a dyn Fn() -> Vec<String>,
}

/// A direct child of some `<home>/worktrees`: the only paths this module may delete.
fn under_worktrees(p: &str, homes: &[String]) -> bool {
    let parent = real(&dirname(&resolve1(p)));
    homes
        .iter()
        .any(|h| real(&join(&[h.as_str(), "worktrees"])) == parent)
        && !basename(p).is_empty()
}

/// Removed worktrees land here (`<home>/.worktrees-trash`) by an instant rename; the slow
/// delete then runs off the caller's path ([`empty_trash`]).
pub const TRASH_DIR: &str = ".worktrees-trash";

static TRASH_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Move `p` (a direct child of `<home>/worktrees`) into its home's trash. False when the
/// rename is impossible (another volume…): the caller deletes in place.
fn move_to_trash(p: &str) -> bool {
    let home = dirname(&dirname(&resolve1(p)));
    let trash = join(&[home.as_str(), TRASH_DIR]);
    if std::fs::create_dir_all(&trash).is_err() {
        return false;
    }
    let stamp = chrono::Utc::now().timestamp_millis();
    let seq = TRASH_SEQ.fetch_add(1, Ordering::SeqCst);
    let dest = join(&[trash.as_str(), &format!("{}-{stamp}-{seq}", basename(p))]);
    std::fs::rename(p, dest).is_ok()
}

/// Delete everything in `home`'s trash. Slow on big worktrees: run it off the UI's path.
pub fn empty_trash(home: &str) {
    let trash = join(&[home, TRASH_DIR]);
    if let Ok(rd) = std::fs::read_dir(&trash) {
        for e in rd.flatten() {
            let _ = rm_recursive_force(&join(&[trash.as_str(), &e.file_name().to_string_lossy()]));
        }
    }
}

/// [`empty_trash`] of every home, on a background thread.
pub fn empty_trash_in_background(homes: Vec<String>) {
    std::thread::spawn(move || homes.iter().for_each(|h| empty_trash(h)));
}

/// Remove worktrees, re-checking each one's state first. `dirty`, `unmerged` and `unknown`
/// need the path in `confirmed`; `active` never goes. Branches are kept.
pub fn remove_worktrees(paths: &[String], opts: &RemoveOpts) -> RemoveResult {
    let mut result = RemoveResult::default();
    let confirmed: HashSet<String> = opts.confirmed.iter().map(|p| resolve1(p)).collect();
    let refuse = |r: &mut RemoveResult, p: &str, reason| {
        r.refused.push(Refused {
            path: p.to_string(),
            reason,
        })
    };
    for p in paths {
        if !under_worktrees(p, opts.homes) || !is_dir(p) {
            refuse(&mut result, p, RefuseReason::OutsideHarness);
            continue;
        }
        let e = classify_worktree(p, &(opts.live_cwds)());
        if e.state == WorktreeState::Active {
            refuse(&mut result, p, RefuseReason::Active);
            continue;
        }
        let risky = matches!(
            e.state,
            WorktreeState::Dirty | WorktreeState::Unmerged | WorktreeState::Unknown
        );
        if risky && !confirmed.contains(&resolve1(p)) {
            refuse(&mut result, p, RefuseReason::NeedsConfirmation);
            continue;
        }
        if let Some(repo) = &e.repo {
            // A locked entry survives `prune`: unlock it first.
            git(repo, &["worktree", "unlock", p]);
        }
        // A rename is instant where `git worktree remove` deletes file by file (seconds on
        // a monorepo, with the UI waiting); `prune` then drops the dangling entry.
        if !move_to_trash(p) && Path::new(p).exists() {
            let _ = rm_recursive_force(p);
        }
        if let Some(repo) = &e.repo {
            git(repo, &["worktree", "prune"]);
        }
        if Path::new(p).exists() {
            refuse(&mut result, p, RefuseReason::Failed);
        } else {
            result.removed.push(p.clone());
        }
    }
    result
}

/// Ignored folders an install or a build re-creates: losing them loses no work.
const DISPOSABLE: &[&str] = &[
    "node_modules",
    "vendor",
    ".phpunit.cache",
    ".phpunit.result.cache",
    ".gradle",
    ".kotlin",
    "build",
    "dist",
    "target",
    "coverage",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    "__pycache__",
    ".pytest_cache",
    ".venv",
];

fn is_disposable(porcelain_line: &str) -> bool {
    let rest: String = porcelain_line.chars().skip(3).collect();
    let rest = rest.trim_matches('"');
    rest.split('/').any(|seg| DISPOSABLE.contains(&seg))
}

/// Ignored files other than disposable ones (`node_modules`, `vendor`, build caches…).
fn holds_ignored_files(wt_path: &str) -> bool {
    let (ok, out) = git(
        wt_path,
        &[
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=normal",
        ],
    );
    if !ok {
        return true;
    }
    out.split('\n')
        .any(|l| l.starts_with("!! ") && !is_disposable(l))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoPurgeResult {
    pub removed: Vec<String>,
    pub freed_bytes: u64,
}

/// The opt-in startup purge: remove what is `safe` (holding no ignored files) or `orphan`.
pub fn auto_purge(homes: &[String], live_cwds: &dyn Fn() -> Vec<String>) -> AutoPurgeResult {
    let scan = scan_storage(homes, &live_cwds());
    let candidates = scan
        .harnesses
        .into_iter()
        .flat_map(|h| h.worktrees)
        .filter(|w| matches!(w.state, WorktreeState::Safe | WorktreeState::Orphan));
    let targets: Vec<WorktreeEntry> = candidates
        .filter(|w| !(w.state == WorktreeState::Safe && holds_ignored_files(&w.path)))
        .collect();
    let paths: Vec<String> = targets.iter().map(|w| w.path.clone()).collect();
    let r = remove_worktrees(
        &paths,
        &RemoveOpts {
            homes,
            confirmed: &[],
            live_cwds,
        },
    );
    let gone: HashSet<&String> = r.removed.iter().collect();
    let freed_bytes = targets
        .iter()
        .filter(|w| gone.contains(&w.path))
        .map(|w| w.size_bytes)
        .sum();
    AutoPurgeResult {
        removed: r.removed,
        freed_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::{g, make_repo, tmp};

    struct Setup {
        _r: tempfile::TempDir,
        _h: tempfile::TempDir,
        repo: String,
        home: String,
    }

    impl Setup {
        fn add(&self, name: &str) -> String {
            let wt = join(&[self.home.as_str(), "worktrees", name]);
            g(
                &self.repo,
                &["worktree", "add", "-q", &wt, "-b", name, "main"],
            );
            wt
        }
    }

    fn setup() -> Setup {
        let (r, repo) = make_repo(true);
        let (h, home) = tmp();
        std::fs::create_dir(join(&[home.as_str(), "worktrees"])).unwrap();
        Setup {
            _r: r,
            _h: h,
            repo,
            home,
        }
    }

    fn commit_in(wt: &str, file: &str) {
        std::fs::write(join(&[wt, file]), file).unwrap();
        g(wt, &["add", "."]);
        g(
            wt,
            &[
                "-c",
                "user.email=t@t.t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                file,
            ],
        );
    }

    fn none() -> Vec<String> {
        vec![]
    }

    #[test]
    fn clean_merged_is_safe() {
        let s = setup();
        let wt = s.add("w1");
        let e = classify_worktree(&wt, &[]);
        assert_eq!(e.state, WorktreeState::Safe);
        assert_eq!(e.branch.as_deref(), Some("w1"));
        assert_eq!(e.repo.as_deref(), Some(s.repo.as_str()));
        assert_eq!((e.name.as_str(), e.path.as_str()), ("w1", wt.as_str()));
    }

    #[test]
    fn unmerged_then_merged() {
        let s = setup();
        let wt = s.add("w2");
        commit_in(&wt, "b.txt");
        let e = classify_worktree(&wt, &[]);
        assert_eq!((e.state, e.ahead_count), (WorktreeState::Unmerged, 1));
        g(&s.repo, &["merge", "-q", "w2"]);
        assert_eq!(classify_worktree(&wt, &[]).state, WorktreeState::Safe);
    }

    #[test]
    fn dirty_but_not_node_modules() {
        let s = setup();
        let wt = s.add("w3");
        std::fs::create_dir(join(&[wt.as_str(), "node_modules"])).unwrap();
        std::fs::write(join(&[wt.as_str(), "node_modules", "x"]), "x").unwrap();
        assert_eq!(classify_worktree(&wt, &[]).state, WorktreeState::Safe);
        std::fs::write(join(&[wt.as_str(), "c.txt"]), "c").unwrap();
        let e = classify_worktree(&wt, &[]);
        assert_eq!((e.state, e.dirty_count), (WorktreeState::Dirty, 1));
    }

    #[test]
    fn dirty_count_counts_files() {
        let s = setup();
        let wt = s.add("many");
        std::fs::create_dir(join(&[wt.as_str(), "newdir"])).unwrap();
        std::fs::write(join(&[wt.as_str(), "newdir", "one.txt"]), "1").unwrap();
        std::fs::write(join(&[wt.as_str(), "newdir", "two.txt"]), "2").unwrap();
        let e = classify_worktree(&wt, &[]);
        assert_eq!((e.state, e.dirty_count), (WorktreeState::Dirty, 2));
    }

    #[test]
    fn active_orphan_unknown() {
        let s = setup();
        let wt = s.add("w4");
        std::fs::write(join(&[wt.as_str(), "c.txt"]), "c").unwrap();
        assert_eq!(
            classify_worktree(&wt, &[join(&[wt.as_str(), "sub"])]).state,
            WorktreeState::Active
        );
        let plain = join(&[s.home.as_str(), "worktrees", "plain"]);
        std::fs::create_dir(&plain).unwrap();
        assert_eq!(classify_worktree(&plain, &[]).state, WorktreeState::Unknown);
        let clone = join(&[s.home.as_str(), "worktrees", "clone"]);
        g(&s.home, &["clone", "-q", &s.repo, &clone]);
        assert_eq!(classify_worktree(&clone, &[]).state, WorktreeState::Unknown);
        let o2 = s.add("o2");
        let w5 = s.add("w5");
        std::fs::remove_dir_all(&s.repo).unwrap();
        let e = classify_worktree(&w5, &[]);
        assert_eq!((e.state, e.repo.clone()), (WorktreeState::Orphan, None));
        assert_eq!(
            classify_worktree(&o2, std::slice::from_ref(&o2)).state,
            WorktreeState::Active
        );
    }

    #[test]
    fn git_unavailable_is_unknown() {
        let s = setup();
        let wt = s.add("nogit");
        std::fs::write(join(&[wt.as_str(), "work.txt"]), "w").unwrap();
        crate::git::GIT_PROGRAM.with(|g| *g.borrow_mut() = "/nonexistent/git".into());
        let st = classify_worktree(&wt, &[]).state;
        crate::git::GIT_PROGRAM.with(|g| *g.borrow_mut() = "git".into());
        assert_eq!(st, WorktreeState::Unknown);
    }

    #[test]
    fn detached_head_with_commits() {
        let s = setup();
        let wt = s.add("det");
        g(&wt, &["checkout", "-q", "--detach"]);
        commit_in(&wt, "d.txt");
        let e = classify_worktree(&wt, &[]);
        assert_eq!(
            (e.state, e.branch.clone(), e.ahead_count),
            (WorktreeState::Unmerged, None, 1)
        );
    }

    #[test]
    fn harness_homes_merges_and_filters() {
        let (_d, parent) = tmp();
        let p = |s: &str| join(&[parent.as_str(), s]);
        std::fs::create_dir_all(p("b/hive")).unwrap();
        std::fs::create_dir_all(p("a/rosters")).unwrap();
        std::fs::create_dir(p("c")).unwrap();
        std::fs::write(p("c/roster.json"), "{}").unwrap();
        std::fs::create_dir_all(p("project/worktrees")).unwrap();
        std::fs::write(p("file.txt"), "x").unwrap();
        let mapped = [p("a"), "/nope/does-not-exist".to_string()];
        assert_eq!(
            harness_homes(&parent, mapped.iter()),
            vec![p("a"), p("b"), p("c")]
        );
    }

    #[test]
    fn scan_sorts_by_size() {
        let s = setup();
        s.add("small");
        let big = s.add("big");
        std::fs::write(join(&[big.as_str(), "big.bin"]), vec![0u8; 512 * 1024]).unwrap();
        let (_b, bare) = tmp();
        let scan = scan_storage(&[bare.clone(), s.home.clone()], &[]);
        assert_eq!(scan.harnesses.len(), 2);
        let h = scan.harnesses.iter().find(|x| x.home == s.home).unwrap();
        let b = scan.harnesses.iter().find(|x| x.home == bare).unwrap();
        assert!(b.worktrees.is_empty());
        let names: Vec<&str> = h.worktrees.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, vec!["big", "small"]);
        assert!(h.worktrees[0].size_bytes > h.worktrees[1].size_bytes);
        assert_eq!(scan.harnesses[0].home, s.home);
        assert_eq!(
            scan.total_bytes,
            scan.harnesses.iter().map(|x| x.size_bytes).sum::<u64>()
        );
    }

    #[test]
    fn removes_a_safe_worktree_and_keeps_the_branch() {
        let s = setup();
        let wt = s.add("w1");
        let homes = [s.home.clone()];
        let r = remove_worktrees(
            std::slice::from_ref(&wt),
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert_eq!(
            r,
            RemoveResult {
                removed: vec![wt.clone()],
                refused: vec![]
            }
        );
        assert!(!Path::new(&wt).exists());
        assert!(!g(&s.repo, &["worktree", "list"]).contains("w1"));
        assert!(!g(&s.repo, &["rev-parse", "--verify", "w1"]).is_empty());
    }

    #[test]
    fn risky_needs_confirmation() {
        let s = setup();
        let dirty = s.add("d1");
        std::fs::write(join(&[dirty.as_str(), "x.txt"]), "x").unwrap();
        let unmerged = s.add("u1");
        commit_in(&unmerged, "y.txt");
        let homes = [s.home.clone()];
        let both = [dirty.clone(), unmerged.clone()];
        let first = remove_worktrees(
            &both,
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert!(first.removed.is_empty());
        assert!(
            first
                .refused
                .iter()
                .all(|r| r.reason == RefuseReason::NeedsConfirmation)
        );
        assert_eq!(first.refused.len(), 2);
        let second = remove_worktrees(
            &both,
            &RemoveOpts {
                homes: &homes,
                confirmed: &both,
                live_cwds: &none,
            },
        );
        assert_eq!(second.removed, both.to_vec());
        assert!(!Path::new(&dirty).exists() && !Path::new(&unmerged).exists());
    }

    #[test]
    fn never_removes_active_and_handles_locked_orphan() {
        let s = setup();
        let homes = [s.home.clone()];
        let a1 = s.add("a1");
        let live = || vec![a1.clone()];
        let r = remove_worktrees(
            std::slice::from_ref(&a1),
            &RemoveOpts {
                homes: &homes,
                confirmed: std::slice::from_ref(&a1),
                live_cwds: &live,
            },
        );
        assert_eq!(
            r.refused,
            vec![Refused {
                path: a1.clone(),
                reason: RefuseReason::Active
            }]
        );
        assert!(Path::new(&a1).exists());
        let l1 = s.add("l1");
        g(&s.repo, &["worktree", "lock", &l1]);
        let r = remove_worktrees(
            std::slice::from_ref(&l1),
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert_eq!(r.removed, vec![l1.clone()]);
        let o1 = s.add("o1");
        std::fs::remove_dir_all(&s.repo).unwrap();
        let r = remove_worktrees(
            std::slice::from_ref(&o1),
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert_eq!(r.removed, vec![o1.clone()]);
        assert!(!Path::new(&o1).exists());
    }

    #[test]
    fn refuses_outside_and_unknown() {
        let s = setup();
        let homes = [s.home.clone()];
        let hive = join(&[s.home.as_str(), "hive"]);
        std::fs::create_dir(&hive).unwrap();
        let nested = join(&[s.home.as_str(), "worktrees", "x", "deep"]);
        std::fs::create_dir_all(&nested).unwrap();
        let paths = [
            hive.clone(),
            nested.clone(),
            join(&[s.home.as_str(), "worktrees"]),
        ];
        let r = remove_worktrees(
            &paths,
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert!(r.removed.is_empty());
        assert!(
            r.refused
                .iter()
                .all(|x| x.reason == RefuseReason::OutsideHarness)
                && r.refused.len() == 3
        );
        let plain = join(&[s.home.as_str(), "worktrees", "plain"]);
        std::fs::create_dir(&plain).unwrap();
        let r = remove_worktrees(
            std::slice::from_ref(&plain),
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert_eq!(r.refused[0].reason, RefuseReason::NeedsConfirmation);
        let r = remove_worktrees(
            std::slice::from_ref(&plain),
            &RemoveOpts {
                homes: &homes,
                confirmed: std::slice::from_ref(&plain),
                live_cwds: &none,
            },
        );
        assert_eq!(r.removed, vec![plain]);
    }

    #[test]
    fn live_cwds_are_re_read() {
        let s = setup();
        let homes = [s.home.clone()];
        let first = s.add("r1");
        let second = s.add("r2");
        let calls = AtomicUsize::new(0);
        let live = || {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                vec![]
            } else {
                vec![second.clone()]
            }
        };
        let paths = [first.clone(), second.clone()];
        let r = remove_worktrees(
            &paths,
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &live,
            },
        );
        assert_eq!(r.removed, vec![first]);
        assert_eq!(
            r.refused,
            vec![Refused {
                path: second,
                reason: RefuseReason::Active
            }]
        );
    }

    #[test]
    fn classify_paths_ignores_live_cwds_and_outsiders() {
        let s = setup();
        let wt = s.add("m1");
        commit_in(&wt, "m.txt");
        let (_o, outside) = tmp();
        let r = classify_paths(&[wt.clone(), outside], std::slice::from_ref(&s.home));
        assert_eq!(r.len(), 1);
        assert_eq!(
            (r[0].path.as_str(), r[0].state, r[0].ahead_count),
            (wt.as_str(), WorktreeState::Unmerged, 1)
        );
    }

    #[test]
    fn auto_purge_removes_only_safe_and_orphan() {
        let s = setup();
        let safe = s.add("s1");
        std::fs::write(join(&[safe.as_str(), "big.bin"]), vec![0u8; 256 * 1024]).unwrap();
        g(&safe, &["add", "."]);
        g(
            &safe,
            &[
                "-c",
                "user.email=t@t.t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "big",
            ],
        );
        let dirty = s.add("d1");
        std::fs::write(join(&[dirty.as_str(), "x.txt"]), "x").unwrap();
        let unmerged = s.add("u1");
        commit_in(&unmerged, "y.txt");
        let active = s.add("a1");
        let plain = join(&[s.home.as_str(), "worktrees", "plain"]);
        std::fs::create_dir(&plain).unwrap();
        g(&s.repo, &["merge", "-q", "s1"]);
        let live = || vec![active.clone()];
        let r = auto_purge(std::slice::from_ref(&s.home), &live);
        assert_eq!(r.removed, vec![safe]);
        assert!(r.freed_bytes >= 256 * 1024, "freed {}", r.freed_bytes);
        for kept in [&dirty, &unmerged, &active, &plain] {
            assert!(Path::new(kept).exists(), "{kept} kept");
        }
    }

    #[test]
    fn auto_purge_keeps_ignored_files_but_not_node_modules() {
        let s = setup();
        std::fs::write(
            join(&[s.repo.as_str(), ".gitignore"]),
            ".env\nnode_modules\n",
        )
        .unwrap();
        g(&s.repo, &["add", "."]);
        g(&s.repo, &["commit", "-q", "-m", "ignore"]);
        let with_env = s.add("env1");
        std::fs::write(join(&[with_env.as_str(), ".env"]), "SECRET=1").unwrap();
        let with_deps = s.add("deps1");
        std::fs::create_dir(join(&[with_deps.as_str(), "node_modules"])).unwrap();
        std::fs::write(join(&[with_deps.as_str(), "node_modules", "x.js"]), "x").unwrap();
        assert_eq!(classify_worktree(&with_env, &[]).state, WorktreeState::Safe);
        let r = auto_purge(std::slice::from_ref(&s.home), &none);
        assert_eq!(r.removed, vec![with_deps]);
        assert!(Path::new(&join(&[with_env.as_str(), ".env"])).exists());
    }

    fn with_remote(s: &Setup) -> String {
        let remote = join(&[s.home.as_str(), "remote.git"]);
        g(&s.home, &["clone", "-q", "--bare", &s.repo, &remote]);
        g(&s.repo, &["remote", "add", "origin", &remote]);
        g(&s.repo, &["fetch", "-q", "origin"]);
        remote
    }

    #[test]
    fn pushed_commits_are_safe() {
        let s = setup();
        with_remote(&s);
        let br = s.add("pushed-branch");
        commit_in(&br, "p.txt");
        g(&br, &["push", "-q", "origin", "pushed-branch"]);
        let e = classify_worktree(&br, &[]);
        assert_eq!(e.state, WorktreeState::Safe);
        let det = s.add("det-pushed");
        g(&det, &["checkout", "-q", "--detach"]);
        commit_in(&det, "q.txt");
        g(&det, &["push", "-q", "origin", "HEAD:refs/heads/elsewhere"]);
        assert_eq!(classify_worktree(&det, &[]).state, WorktreeState::Safe);
        let local = s.add("det-local");
        g(&local, &["checkout", "-q", "--detach"]);
        commit_in(&local, "r.txt");
        assert_eq!(
            classify_worktree(&local, &[]).state,
            WorktreeState::Unmerged
        );
    }

    #[test]
    fn auto_purge_treats_vendor_and_caches_as_disposable() {
        let s = setup();
        std::fs::write(
            join(&[s.repo.as_str(), ".gitignore"]),
            ".env\nvendor/\n.phpunit.cache/\n",
        )
        .unwrap();
        g(&s.repo, &["add", "."]);
        g(&s.repo, &["commit", "-q", "-m", "ignore"]);
        let php = s.add("php1");
        for d in ["vendor", ".phpunit.cache"] {
            std::fs::create_dir(join(&[php.as_str(), d])).unwrap();
            std::fs::write(join(&[php.as_str(), d, "x"]), "x").unwrap();
        }
        let with_env = s.add("env2");
        std::fs::write(join(&[with_env.as_str(), ".env"]), "SECRET=1").unwrap();
        let r = auto_purge(std::slice::from_ref(&s.home), &none);
        assert_eq!(r.removed, vec![php]);
        assert!(Path::new(&with_env).exists());
    }

    #[test]
    fn removal_goes_through_the_trash_which_empties() {
        let s = setup();
        let wt = s.add("t1");
        let homes = [s.home.clone()];
        let r = remove_worktrees(
            std::slice::from_ref(&wt),
            &RemoveOpts {
                homes: &homes,
                confirmed: &[],
                live_cwds: &none,
            },
        );
        assert_eq!(r.removed, vec![wt.clone()]);
        assert!(!g(&s.repo, &["worktree", "list", "--porcelain"]).contains("t1"));
        let trash = join(&[s.home.as_str(), TRASH_DIR]);
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 1);
        // The trash is not a worktree: the scan ignores it.
        let scan = scan_storage(&homes, &[]);
        assert!(scan.harnesses[0].worktrees.is_empty());
        empty_trash(&s.home);
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0);
    }
}
