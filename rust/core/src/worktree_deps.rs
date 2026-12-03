//! Port of `src/main/worktreeDeps.ts`: the base checkout's `node_modules` symlinked into an
//! isolated worktree (and removed again before a dirty check).
//!
//! Public API: `DepLink`, `DepUnlink`, `link_worktree_deps(base, wt, subdir)`,
//! `unlink_worktree_deps(base, wt, subdir)`.

use crate::fs::{errno_code, node_error};
use crate::path_util::{join, resolve};
use serde::Serialize;

/// `{ ok: true, skipped } | { ok: false, error }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum DepLink {
    Ok { ok: bool, skipped: bool },
    Err { ok: bool, error: String },
}

/// `{ ok: true, removed } | { ok: false, error }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum DepUnlink {
    Ok { ok: bool, removed: bool },
    Err { ok: bool, error: String },
}

fn linked(skipped: bool) -> DepLink {
    DepLink::Ok { ok: true, skipped }
}

fn unlinked(removed: bool) -> DepUnlink {
    DepUnlink::Ok { ok: true, removed }
}

/// `String(error)` of a Node fs error: `Error: EEXIST: file already exists, symlink 'a' -> 'b'`.
fn string_error(e: &std::io::Error, syscall: &str, path: &str, dest: Option<&str>) -> String {
    let mut msg = node_error(e, syscall, path);
    if let Some(d) = dest {
        msg.push_str(&format!(" -> '{d}'"));
    }
    format!("Error: {msg}")
}

fn link_one(base_dir: &str, worktree_dir: &str) -> DepLink {
    let base_nm = join(&[base_dir, "node_modules"]);
    let wt_nm = join(&[worktree_dir, "node_modules"]);
    if !std::path::Path::new(&base_nm).exists() {
        return linked(true);
    }
    if std::fs::symlink_metadata(&wt_nm).is_ok() {
        return linked(true);
    }
    match link_dir(&base_nm, &wt_nm) {
        Ok(()) => linked(false),
        Err(e) => DepLink::Err {
            ok: false,
            error: string_error(&e, "symlink", &base_nm, Some(&wt_nm)),
        },
    }
}

fn unlink_one(base_dir: &str, worktree_dir: &str) -> DepUnlink {
    let base_nm = join(&[base_dir, "node_modules"]);
    let wt_nm = join(&[worktree_dir, "node_modules"]);
    let fail = |e: std::io::Error, syscall: &str, path: &str| {
        if errno_code(&e) == "ENOENT" {
            unlinked(false)
        } else {
            DepUnlink::Err {
                ok: false,
                error: string_error(&e, syscall, path, None),
            }
        }
    };
    let st = match std::fs::symlink_metadata(&wt_nm) {
        Ok(s) => s,
        Err(e) => return fail(e, "lstat", &wt_nm),
    };
    if !st.file_type().is_symlink() {
        return unlinked(false);
    }
    let target = match std::fs::read_link(&wt_nm) {
        Ok(t) => t.to_string_lossy().into_owned(),
        Err(e) => return fail(e, "readlink", &wt_nm),
    };
    let base_real = match std::fs::canonicalize(&base_nm) {
        Ok(r) => r,
        Err(e) => return fail(e, "realpath", &base_nm),
    };
    let link_abs = resolve(&[worktree_dir, target.as_str()]);
    let wt_real = match std::fs::canonicalize(&link_abs) {
        Ok(r) => r,
        Err(e) => return fail(e, "realpath", &link_abs),
    };
    if base_real != wt_real {
        return unlinked(false);
    }
    match std::fs::remove_file(&wt_nm) {
        Ok(()) => unlinked(true),
        Err(e) => fail(e, "unlink", &wt_nm),
    }
}

/// Link the checkout's dependencies into the worktree, and the sub-project's own
/// `node_modules` too when the agent works in `subdir` (relative to the checkout).
pub fn link_worktree_deps(base_dir: &str, worktree_dir: &str, subdir: Option<&str>) -> DepLink {
    let root = link_one(base_dir, worktree_dir);
    let (
        DepLink::Ok {
            skipped: root_skipped,
            ..
        },
        Some(sub),
    ) = (&root, subdir.filter(|s| !s.is_empty()))
    else {
        return root;
    };
    match link_one(&join(&[base_dir, sub]), &join(&[worktree_dir, sub])) {
        DepLink::Ok { skipped, .. } => linked(*root_skipped && skipped),
        err => err,
    }
}

/// Remove the dependency links (root and, if given, sub-project) before a dirty check.
pub fn unlink_worktree_deps(base_dir: &str, worktree_dir: &str, subdir: Option<&str>) -> DepUnlink {
    let root = unlink_one(base_dir, worktree_dir);
    let (
        DepUnlink::Ok {
            removed: root_removed,
            ..
        },
        Some(sub),
    ) = (&root, subdir.filter(|s| !s.is_empty()))
    else {
        return root;
    };
    match unlink_one(&join(&[base_dir, sub]), &join(&[worktree_dir, sub])) {
        DepUnlink::Ok { removed, .. } => unlinked(*root_removed || removed),
        err => err,
    }
}

/// Links `link` to the directory `target`: a symlink on Unix, a junction on Windows
/// (`symlink(base, wt, 'junction')` in the original), which needs no privilege.
#[cfg(unix)]
fn link_dir(target: &str, link: &str) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn link_dir(target: &str, link: &str) -> std::io::Result<()> {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J", link, target])
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::remove_worktree;
    use crate::git::tests::g;
    use std::path::Path;

    struct H {
        _d: tempfile::TempDir,
        repo: String,
        wt_root: String,
    }

    fn make_harness() -> H {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().to_string_lossy().into_owned();
        let repo = join(&[home.as_str(), "repo"]);
        std::fs::create_dir(&repo).unwrap();
        g(&repo, &["init", "-q", "-b", "main"]);
        g(&repo, &["config", "user.email", "test@example.com"]);
        g(&repo, &["config", "user.name", "Test"]);
        std::fs::write(join(&[repo.as_str(), "README.md"]), "base\n").unwrap();
        g(&repo, &["add", "-A"]);
        g(&repo, &["commit", "-q", "-m", "base"]);
        let wt_root = join(&[home.as_str(), "worktrees"]);
        std::fs::create_dir(&wt_root).unwrap();
        H {
            _d: d,
            repo,
            wt_root,
        }
    }

    fn add(h: &H, name: &str) -> String {
        let wt = join(&[h.wt_root.as_str(), name]);
        g(
            &h.repo,
            &[
                "worktree",
                "add",
                "-q",
                &wt,
                "-b",
                &format!("agent/{name}"),
                "main",
            ],
        );
        wt
    }

    fn nm(dir: &str) -> String {
        join(&[dir, "node_modules"])
    }

    #[test]
    fn links_base_node_modules() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        std::fs::write(join(&[nm(&h.repo).as_str(), "sentinel.txt"]), "base\n").unwrap();
        let wt = add(&h, "agent-a");
        assert_eq!(link_worktree_deps(&h.repo, &wt, None), linked(false));
        assert!(
            std::fs::symlink_metadata(nm(&wt))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_link(nm(&wt)).unwrap().to_string_lossy(),
            nm(&h.repo)
        );
        assert_eq!(
            std::fs::read_to_string(join(&[nm(&wt).as_str(), "sentinel.txt"])).unwrap(),
            "base\n"
        );
    }

    #[test]
    fn skips_without_base_node_modules() {
        let h = make_harness();
        let wt = add(&h, "agent-b");
        assert_eq!(link_worktree_deps(&h.repo, &wt, None), linked(true));
        assert!(std::fs::symlink_metadata(nm(&wt)).is_err());
    }

    #[test]
    fn keeps_an_existing_entry_and_a_dangling_link() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        let wt = add(&h, "agent-c");
        std::fs::create_dir(nm(&wt)).unwrap();
        assert_eq!(link_worktree_deps(&h.repo, &wt, None), linked(true));
        assert!(
            !std::fs::symlink_metadata(nm(&wt))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let wt2 = add(&h, "agent-e");
        std::os::unix::fs::symlink("/does-not-exist", nm(&wt2)).unwrap();
        assert_eq!(link_worktree_deps(&h.repo, &wt2, None), linked(true));
        assert_eq!(
            std::fs::read_link(nm(&wt2)).unwrap().to_string_lossy(),
            "/does-not-exist"
        );
    }

    #[test]
    fn removing_the_worktree_does_not_follow_the_link() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        let sentinel = join(&[nm(&h.repo).as_str(), "must-survive.txt"]);
        std::fs::write(&sentinel, "still here\n").unwrap();
        let wt = add(&h, "agent-d");
        assert_eq!(link_worktree_deps(&h.repo, &wt, None), linked(false));
        assert!(remove_worktree(&h.repo, &wt).ok);
        assert!(!Path::new(&wt).exists());
        assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "still here\n");
    }

    #[test]
    fn reports_a_failed_link() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        let not_dir = join(&[h.repo.as_str(), "not-a-directory"]);
        std::fs::write(&not_dir, "file\n").unwrap();
        match link_worktree_deps(&h.repo, &not_dir, None) {
            DepLink::Err { ok, error } => {
                assert!(!ok);
                assert!(
                    error.contains("EEXIST") || error.contains("ENOTDIR"),
                    "{error}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unlink_removes_only_our_link() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        let wt = add(&h, "agent-f");
        assert_eq!(link_worktree_deps(&h.repo, &wt, None), linked(false));
        assert_ne!(g(&wt, &["status", "--porcelain"]), "");
        assert_eq!(unlink_worktree_deps(&h.repo, &wt, None), unlinked(true));
        assert!(std::fs::symlink_metadata(nm(&wt)).is_err());
        assert_eq!(g(&wt, &["status", "--porcelain"]), "");
        assert!(Path::new(&nm(&h.repo)).exists());
    }

    #[test]
    fn unlink_leaves_a_real_dir_and_a_foreign_link() {
        let h = make_harness();
        std::fs::create_dir(nm(&h.repo)).unwrap();
        let wt = add(&h, "agent-g");
        std::fs::create_dir(nm(&wt)).unwrap();
        assert_eq!(unlink_worktree_deps(&h.repo, &wt, None), unlinked(false));
        assert!(std::fs::metadata(nm(&wt)).unwrap().is_dir());
        let foreign = join(&[h.repo.as_str(), "foreign-node-modules"]);
        std::fs::create_dir(&foreign).unwrap();
        let wt2 = add(&h, "agent-h");
        std::os::unix::fs::symlink(&foreign, nm(&wt2)).unwrap();
        assert_eq!(unlink_worktree_deps(&h.repo, &wt2, None), unlinked(false));
        assert_eq!(
            std::fs::read_link(nm(&wt2)).unwrap().to_string_lossy(),
            foreign
        );
        // nothing there at all: not removed, not an error
        let wt3 = add(&h, "agent-i");
        assert_eq!(unlink_worktree_deps(&h.repo, &wt3, None), unlinked(false));
    }

    #[test]
    fn sub_project_links() {
        let h = make_harness();
        let sub_nm = join(&[h.repo.as_str(), "packages", "x", "node_modules"]);
        std::fs::create_dir_all(&sub_nm).unwrap();
        std::fs::write(join(&[h.repo.as_str(), "packages", "x", "index.js"]), "x\n").unwrap();
        g(&h.repo, &["add", "-A"]);
        g(&h.repo, &["commit", "-q", "-m", "sub"]);
        let wt = add(&h, "agent-sub");
        let sub_link = join(&[wt.as_str(), "packages", "x", "node_modules"]);
        assert_eq!(
            link_worktree_deps(&h.repo, &wt, Some("packages/x")),
            linked(false)
        );
        assert!(
            std::fs::symlink_metadata(&sub_link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::canonicalize(&sub_link).unwrap(),
            std::fs::canonicalize(&sub_nm).unwrap()
        );
        assert_eq!(
            link_worktree_deps(&h.repo, &wt, Some("packages/x")),
            linked(true)
        );
        assert_eq!(
            unlink_worktree_deps(&h.repo, &wt, Some("packages/x")),
            unlinked(true)
        );
        assert!(!Path::new(&sub_link).exists());
        assert!(Path::new(&sub_nm).exists());
        assert_eq!(g(&wt, &["status", "--porcelain"]), "");
        let wt2 = add(&h, "agent-own");
        std::fs::create_dir(join(&[wt2.as_str(), "packages", "x", "node_modules"])).unwrap();
        assert_eq!(
            unlink_worktree_deps(&h.repo, &wt2, Some("packages/x")),
            unlinked(false)
        );
    }

    #[test]
    fn serializes_like_the_original() {
        assert_eq!(
            serde_json::to_string(&linked(true)).unwrap(),
            r#"{"ok":true,"skipped":true}"#
        );
    }
}
