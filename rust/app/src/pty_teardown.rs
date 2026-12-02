//! Port of `src/main/ptyTeardown.ts`: pure decision of `teardownPty`.
//!
//! API publique :
//! - `WorktreeFate` (none | keep | gated | remove), `TeardownPlan`
//! - `teardown_plan(has_worktree, is_worker, keep_worktree) -> TeardownPlan`

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorktreeFate {
    None,
    Keep,
    Gated,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeardownPlan {
    pub worktree: WorktreeFate,
    pub archive_card: bool,
}

pub fn teardown_plan(has_worktree: bool, is_worker: bool, keep_worktree: bool) -> TeardownPlan {
    let worktree = if !has_worktree {
        WorktreeFate::None
    } else if keep_worktree {
        WorktreeFate::Keep
    } else if is_worker {
        WorktreeFate::Gated
    } else {
        WorktreeFate::Remove
    };
    TeardownPlan {
        worktree,
        archive_card: is_worker && !keep_worktree,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WorktreeFate::*;

    fn p(w: WorktreeFate, a: bool) -> TeardownPlan {
        TeardownPlan {
            worktree: w,
            archive_card: a,
        }
    }

    #[test]
    fn park_keeps_and_never_archives() {
        assert_eq!(teardown_plan(true, false, true), p(Keep, false));
        assert_eq!(teardown_plan(true, true, true), p(Keep, false));
        assert_eq!(teardown_plan(false, true, true), p(None, false));
    }

    #[test]
    fn kill_removes_and_archives_worker() {
        assert_eq!(teardown_plan(true, false, false), p(Remove, false));
        assert_eq!(teardown_plan(true, true, false), p(Gated, true));
        assert_eq!(teardown_plan(false, false, false), p(None, false));
        assert_eq!(
            serde_json::to_value(p(Gated, true)).unwrap(),
            serde_json::json!({"worktree": "gated", "archiveCard": true})
        );
    }
}
