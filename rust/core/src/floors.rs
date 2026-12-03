//! Port of `src/main/floors.ts`: the canonical repo of a floor, and the window <-> repo
//! registry (one repo = at most one window).
//!
//! Public API:
//! - `normalize_floor_repo(path, main_root) -> Option<String>` (`main_root` is usually
//!   `git::main_repo_root`).
//! - `FloorRegistry` (`bind`, `unbind`, `repo_of`, `owner_of`, `open_repos`), `BindResult`.

use crate::fs::canonical_path;
use serde::Serialize;

/// Canonical repo root for a floor: `~` expanded, absolute, symlinks resolved, on-disk case
/// restored; subfolders and linked worktrees collapse to the main repo root via `main_root`.
/// `None` when the folder does not exist.
pub fn normalize_floor_repo(
    path: &str,
    main_root: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let real = canonical_path(path);
    if !std::path::Path::new(&real).exists() {
        return None;
    }
    match main_root(&real) {
        Some(root) => Some(canonical_path(&root)),
        None => Some(real),
    }
}

/// `{ ok: true } | { ok: false, ownerId }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<u32>,
}

/// window (webContents id) <-> repo registry, in insertion order like the original `Map`.
#[derive(Debug, Default)]
pub struct FloorRegistry {
    by_owner: Vec<(u32, String)>,
}

impl FloorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bind(&mut self, owner_id: u32, repo_root: &str) -> BindResult {
        if let Some(other) = self.owner_of(repo_root)
            && other != owner_id
        {
            return BindResult {
                ok: false,
                owner_id: Some(other),
            };
        }
        self.by_owner.retain(|(id, _)| *id != owner_id);
        self.by_owner.push((owner_id, repo_root.to_string()));
        BindResult {
            ok: true,
            owner_id: None,
        }
    }

    pub fn unbind(&mut self, owner_id: u32) {
        self.by_owner.retain(|(id, _)| *id != owner_id);
    }

    pub fn repo_of(&self, owner_id: u32) -> Option<String> {
        self.by_owner
            .iter()
            .find(|(id, _)| *id == owner_id)
            .map(|(_, r)| r.clone())
    }

    pub fn owner_of(&self, repo_root: &str) -> Option<u32> {
        self.by_owner
            .iter()
            .find(|(_, r)| r == repo_root)
            .map(|(id, _)| *id)
    }

    pub fn open_repos(&self) -> Vec<String> {
        self.by_owner.iter().map(|(_, r)| r.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::main_repo_root;
    use crate::git::tests::{g, tmp};
    use crate::path_util::join;

    #[test]
    fn maps_subfolders_and_worktrees_to_the_main_root() {
        let (_d, dir) = tmp();
        let repo = join(&[dir.as_str(), "repo"]);
        std::fs::create_dir_all(join(&[repo.as_str(), "sub"])).unwrap();
        g(&repo, &["init", "-q"]);
        g(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
        let wt = join(&[dir.as_str(), "wt"]);
        g(&repo, &["worktree", "add", "-q", &wt, "-b", "feat"]);
        let mr = |p: &str| main_repo_root(p);
        assert_eq!(
            normalize_floor_repo(&repo, mr).as_deref(),
            Some(repo.as_str())
        );
        assert_eq!(
            normalize_floor_repo(&format!("{repo}/"), mr).as_deref(),
            Some(repo.as_str())
        );
        assert_eq!(
            normalize_floor_repo(&join(&[repo.as_str(), "sub"]), mr).as_deref(),
            Some(repo.as_str())
        );
        assert_eq!(
            normalize_floor_repo(&wt, mr).as_deref(),
            Some(repo.as_str())
        );
        assert_eq!(
            normalize_floor_repo(&join(&[dir.as_str(), "nope"]), mr),
            None
        );
        let plain = join(&[dir.as_str(), "plain"]);
        std::fs::create_dir(&plain).unwrap();
        assert_eq!(
            normalize_floor_repo(&plain, mr).as_deref(),
            Some(plain.as_str())
        );
    }

    #[test]
    fn restores_on_disk_case() {
        let (_d, dir) = tmp();
        let d = join(&[dir.as_str(), "CaseDir"]);
        std::fs::create_dir(&d).unwrap();
        let lower = join(&[dir.as_str(), "casedir"]);
        if !std::path::Path::new(&lower).exists() {
            return; // case-sensitive filesystem
        }
        assert_eq!(
            normalize_floor_repo(&lower, |_| None).as_deref(),
            Some(d.as_str())
        );
        assert_eq!(
            normalize_floor_repo(&lower, |p| Some(p.to_string())).as_deref(),
            Some(d.as_str())
        );
    }

    #[test]
    fn a_repo_binds_to_one_window() {
        let mut r = FloorRegistry::new();
        assert_eq!(
            r.bind(1, "/r"),
            BindResult {
                ok: true,
                owner_id: None
            }
        );
        assert_eq!(
            r.bind(2, "/r"),
            BindResult {
                ok: false,
                owner_id: Some(1)
            }
        );
        assert_eq!(r.owner_of("/r"), Some(1));
        r.unbind(1);
        assert_eq!(r.repo_of(1), None);
        assert_eq!(
            r.bind(2, "/r"),
            BindResult {
                ok: true,
                owner_id: None
            }
        );
        assert_eq!(r.open_repos(), vec!["/r"]);
        assert_eq!(
            serde_json::to_string(&r.bind(3, "/r")).unwrap(),
            r#"{"ok":false,"ownerId":2}"#
        );
    }
}
