//! Port of `src/main/ptyRouting.ts`: multi-window PTY routing rules, pure.
//!
//! API publique :
//! - `GOD_PTY_ID`
//! - `is_shared_pty_spawn(id, hive_is_god) -> bool`
//! - `RoutableSession<W>` { owner, shared }
//! - `pty_output_targets(s, fallback, all) -> Vec<W>`
//! - `pty_owned_by(s, wc) -> bool`

/// The legacy god PTY id (renderer: `pty-${GOD_ID}`).
pub const GOD_PTY_ID: &str = "pty-god";

/// `isSharedPtySpawn(opts)`: `hive_is_god` is `opts.hive?.isGod === true`.
pub fn is_shared_pty_spawn(id: &str, hive_is_god: bool) -> bool {
    shared_core::port::is_god_pty_id(id.to_string()).unwrap_or(false) || hive_is_god
}

#[derive(Debug, Clone)]
pub struct RoutableSession<W> {
    pub owner: Option<W>,
    pub shared: bool,
}

/// Windows a session's `pty:data` / `pty:exit` go to.
pub fn pty_output_targets<W: Clone>(
    s: &RoutableSession<W>,
    fallback: Option<&W>,
    all: impl FnOnce() -> Vec<W>,
) -> Vec<W> {
    if s.shared {
        return all();
    }
    match s.owner.as_ref().or(fallback) {
        Some(w) => vec![w.clone()],
        None => vec![],
    }
}

/// Whether a window owns a session (close-confirmation count + floor-close kill).
pub fn pty_owned_by<W: PartialEq>(s: &RoutableSession<W>, wc: &W) -> bool {
    !s.shared && s.owner.as_ref() == Some(wc)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "A";
    const B: &str = "B";
    const P: &str = "primary";

    fn rs(owner: Option<&'static str>, shared: bool) -> RoutableSession<&'static str> {
        RoutableSession { owner, shared }
    }

    #[test]
    #[ignore = "attend shared-core: is_god_pty_id"]
    fn god_pty_is_shared() {
        assert_eq!(GOD_PTY_ID, "pty-god");
        assert!(is_shared_pty_spawn("pty-god", false));
        assert!(is_shared_pty_spawn("pty-x", true));
        assert!(!is_shared_pty_spawn("pty-x", false));
        assert!(is_shared_pty_spawn("pty-abcd1234-god", false));
        assert!(!is_shared_pty_spawn("pty-abcd1234-alice", false));
    }

    #[test]
    fn shared_goes_to_own_hive_floors() {
        assert_eq!(
            pty_output_targets(&rs(None, true), Some(&P), || vec![A]),
            vec![A]
        );
        assert_eq!(
            pty_output_targets(&rs(None, true), Some(&P), || vec![A, B, P]),
            vec![A, B, P]
        );
        assert!(pty_output_targets(&rs(None, true), Some(&P), Vec::new).is_empty());
        assert!(pty_output_targets(&rs(None, true), None, Vec::new).is_empty());
    }

    #[test]
    fn owned_goes_to_owner_else_primary() {
        assert_eq!(
            pty_output_targets(&rs(Some(A), false), Some(&P), || vec![A, B, P]),
            vec![A]
        );
        assert_eq!(
            pty_output_targets(&rs(None, false), Some(&P), || vec![A, B, P]),
            vec![P]
        );
    }

    #[test]
    fn nobody_owns_shared() {
        assert!(!pty_owned_by(&rs(Some(A), true), &A));
        assert!(!pty_owned_by(&rs(None, true), &A));
        assert!(pty_owned_by(&rs(Some(A), false), &A));
        assert!(!pty_owned_by(&rs(Some(A), false), &B));
    }
}
