//! Port of `src/main/projectInfo.ts`.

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

// `resolveProjectInfo` (needs `crate::git`) is ported with the git module.
