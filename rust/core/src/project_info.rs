//! Port of `src/main/projectInfo.ts`.
//!
//! Public API: `ProjectInfo`, `worktree_cwd(wt, repo_root, orig_cwd)`,
//! `resolve_project_info(cwd, base_branch_hint)`, `project_block(info)`.

use crate::git::{OrError, get_branch, main_repo_root, run_git};
use crate::path_util::{basename, escapes, is_absolute, join, relative};
use serde::{Deserialize, Serialize};

/// Which project an agent works on, and whether it sits in its own worktree.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub repo_root: String,
    pub is_git: bool,
    pub isolated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Sub-project the agent works in, relative POSIX to the checkout root. Absent at the root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
}

/// `worktreeCwd`: the same sub-folder inside the worktree, else the worktree root.
pub fn worktree_cwd(wt_path: &str, repo_root: &str, orig_cwd: &str) -> String {
    let rel = relative(repo_root, orig_cwd);
    if rel.is_empty() || escapes(&rel) || is_absolute(&rel) {
        return wt_path.to_string();
    }
    join(&[wt_path, rel.as_str()])
}

/// `projectBlock`: agent-facing description (French, like identity.md).
pub fn project_block(info: &ProjectInfo) -> String {
    if !info.is_git {
        return format!("Projet : `{}`.", info.repo_root);
    }
    let sub = info
        .subdir
        .as_ref()
        .map(|s| format!(" Sous-projet : `{s}`."))
        .unwrap_or_default();
    let head = format!(
        "Projet : `{}` (`{}`).{sub}",
        basename(&info.repo_root),
        info.repo_root
    );
    let branch = info.branch.as_deref().unwrap_or("inconnue");
    if !info.isolated {
        return format!(
            "{head} Tu travailles directement dans ce repo, branche `{branch}`. D'autres agents peuvent travailler dans le même arbre."
        );
    }
    let from = info
        .base_branch
        .as_ref()
        .map(|b| format!(" créée depuis `{b}`"))
        .unwrap_or_default();
    format!(
        "{head} Tu travailles dans un worktree isolé `{}`, branche `{branch}`{from}. Tes changements n'arrivent dans le repo qu'une fois mergés.",
        info.worktree_path.as_deref().unwrap_or("undefined")
    )
}

fn canon(p: &str) -> String {
    std::fs::canonicalize(p)
        .map(|r| r.to_string_lossy().into_owned())
        .unwrap_or_else(|_| p.to_string())
}

/// `resolveProjectInfo(cwd, hint?: { baseBranch })`: the main repo, whether `cwd` sits in a
/// linked worktree (isolated), its branch and its sub-project.
pub fn resolve_project_info(cwd: &str, base_branch: Option<&str>) -> ProjectInfo {
    let Some(root) = main_repo_root(cwd) else {
        return ProjectInfo {
            repo_root: canon(cwd),
            is_git: false,
            isolated: false,
            ..Default::default()
        };
    };
    let repo_root = canon(&root);
    let toplevel = match run_git(
        cwd,
        &["rev-parse".into(), "--show-toplevel".into()],
        crate::git::DEFAULT_GIT_TIMEOUT_MS,
    ) {
        Ok(o) => canon(o.trim()),
        Err(_) => repo_root.clone(),
    };
    let isolated = toplevel != repo_root;
    let br = get_branch(cwd);
    let mut info = ProjectInfo {
        repo_root,
        is_git: true,
        isolated,
        ..Default::default()
    };
    if isolated {
        info.worktree_path = Some(toplevel.clone());
    }
    let rel = relative(&toplevel, &canon(cwd));
    if !rel.is_empty() && !escapes(&rel) {
        info.subdir = Some(rel);
    }
    if let OrError::Ok(b) = br
        && let Some(c) = b.current.filter(|c| !c.is_empty())
    {
        info.branch = Some(c);
    }
    if let Some(b) = base_branch.filter(|b| !b.is_empty()) {
        info.base_branch = Some(b.to_string());
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::{g, make_repo, tmp};

    #[test]
    fn direct_checkout_is_not_isolated() {
        let (_d, repo) = make_repo(true);
        let info = resolve_project_info(&repo, None);
        assert!(info.is_git && !info.isolated);
        assert_eq!(info.repo_root, repo);
        assert_eq!(info.branch.as_deref(), Some("main"));
        assert_eq!(info.worktree_path, None);
        assert_eq!(info.subdir, None);
        assert!(!project_block(&info).contains("Sous-projet"));
    }

    #[test]
    fn linked_worktree_is_isolated() {
        let (_d, repo) = make_repo(true);
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "x"]);
        g(&repo, &["worktree", "add", "-q", "-b", "agent/x", &wt]);
        let info = resolve_project_info(&wt, Some("main"));
        assert!(info.isolated);
        assert_eq!(info.repo_root, repo);
        assert_eq!(info.worktree_path.as_deref(), Some(wt.as_str()));
        assert_eq!(info.branch.as_deref(), Some("agent/x"));
        assert_eq!(info.base_branch.as_deref(), Some("main"));
    }

    #[test]
    fn plain_folder_is_not_git() {
        let (_d, dir) = tmp();
        let info = resolve_project_info(&dir, None);
        assert!(!info.is_git && !info.isolated);
        assert_eq!(info.repo_root, dir);
    }

    #[test]
    fn sub_folder_reports_its_subdir() {
        let (_d, repo) = make_repo(true);
        let sub = join(&[repo.as_str(), "packages", "x"]);
        std::fs::create_dir_all(&sub).unwrap();
        let info = resolve_project_info(&sub, None);
        assert_eq!(info.subdir.as_deref(), Some("packages/x"));
        assert!(!info.isolated);
        assert!(project_block(&info).contains("Sous-projet : `packages/x`"));
    }

    #[test]
    fn worktree_from_a_sub_folder_keeps_it() {
        let (_d, repo) = make_repo(true);
        let orig = join(&[repo.as_str(), "packages", "x"]);
        std::fs::create_dir_all(&orig).unwrap();
        std::fs::write(join(&[orig.as_str(), "b.txt"]), "b").unwrap();
        g(&repo, &["add", "."]);
        g(&repo, &["commit", "-q", "-m", "sub"]);
        assert_eq!(main_repo_root(&orig).as_deref(), Some(repo.as_str()));
        let (_e, home) = tmp();
        let wt = join(&[home.as_str(), "a1"]);
        g(
            &repo,
            &["worktree", "add", "-q", "-b", "agent/a1", &wt, "main"],
        );
        let cwd = worktree_cwd(&wt, &repo, &orig);
        assert_eq!(cwd, join(&[wt.as_str(), "packages", "x"]));
        let info = resolve_project_info(&cwd, None);
        assert_eq!(info.repo_root, repo);
        assert!(info.isolated);
        assert_eq!(info.subdir.as_deref(), Some("packages/x"));
    }

    #[test]
    fn worktree_cwd_cases() {
        assert_eq!(
            worktree_cwd("/h/wt/a1", "/r", "/r/packages/x"),
            "/h/wt/a1/packages/x"
        );
        assert_eq!(worktree_cwd("/h/wt/a1", "/r", "/r"), "/h/wt/a1");
        assert_eq!(worktree_cwd("/h/wt/a1", "/r", "/elsewhere"), "/h/wt/a1");
        assert_eq!(worktree_cwd("/h/wt/a1", "/r", "/r2/x"), "/h/wt/a1");
    }

    #[test]
    fn project_block_texts() {
        let mk = |isolated: bool, wt: Option<&str>, branch: &str, base: Option<&str>| ProjectInfo {
            repo_root: "/r/app".into(),
            is_git: true,
            isolated,
            worktree_path: wt.map(String::from),
            branch: Some(branch.into()),
            base_branch: base.map(String::from),
            subdir: None,
        };
        assert_eq!(
            project_block(&mk(false, None, "main", None)),
            "Projet : `app` (`/r/app`). Tu travailles directement dans ce repo, branche `main`. D'autres agents peuvent travailler dans le même arbre."
        );
        assert_eq!(
            project_block(&mk(true, Some("/w/a1"), "agent/a1", Some("dev"))),
            "Projet : `app` (`/r/app`). Tu travailles dans un worktree isolé `/w/a1`, branche `agent/a1` créée depuis `dev`. Tes changements n'arrivent dans le repo qu'une fois mergés."
        );
        assert_eq!(
            project_block(&mk(true, Some("/w/a1"), "agent/a1", None)),
            "Projet : `app` (`/r/app`). Tu travailles dans un worktree isolé `/w/a1`, branche `agent/a1`. Tes changements n'arrivent dans le repo qu'une fois mergés."
        );
        let plain = ProjectInfo {
            repo_root: "/r/plain".into(),
            ..Default::default()
        };
        assert_eq!(project_block(&plain), "Projet : `/r/plain`.");
    }
}
