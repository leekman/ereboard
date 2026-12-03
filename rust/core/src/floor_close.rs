//! Port of `src/main/floorClose.ts`: the confirmations shown when a floor or a host
//! window closes, pure. No terminal at stake → no dialog (`None`).
//!
//! API publique : [`CloseWarning`], [`FloorCloseOpts`], [`HostFloor`],
//! [`floor_close_warning`], [`host_close_warning`].

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseWarning {
    pub message: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FloorCloseOpts {
    /// Terminals this floor owns (killed by the close).
    pub owned: usize,
    /// This floor is the only one left in its hive.
    pub last_of_hive: bool,
    /// Live PTYs of the hive (god included).
    pub hive_live: usize,
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// `floorCloseWarning`.
pub fn floor_close_warning(opts: FloorCloseOpts) -> Option<CloseWarning> {
    let FloorCloseOpts {
        owned,
        last_of_hive,
        hive_live,
    } = opts;
    if last_of_hive && hive_live > 0 {
        return Some(CloseWarning {
            message: format!(
                "Close this floor? It is the last floor of its hive: {} will be stopped.",
                plural(hive_live, "running terminal")
            ),
            detail: "The hive's orchestrator and agents will stop.".into(),
        });
    }
    if owned > 0 {
        return Some(CloseWarning {
            message: format!(
                "Close this floor? {} on it will be stopped.",
                plural(owned, "running terminal")
            ),
            detail: "Other floors keep running.".into(),
        });
    }
    None
}

/// One floor (tab) of the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFloor {
    pub owned: usize,
    pub hive_key: Option<String>,
}

/// `hostCloseWarning`: every floor's own terminals stop, and each hive with no floor
/// left outside this host stops too.
pub fn host_close_warning(
    floors: &[HostFloor],
    hive_floors_elsewhere: impl Fn(&str) -> usize,
    hive_live: impl Fn(&str) -> usize,
) -> Option<CloseWarning> {
    let owned: usize = floors.iter().map(|f| f.owned).sum();
    // Insertion order of the original Set does not show in the output (only counts).
    let mut stopping: BTreeSet<&str> = BTreeSet::new();
    for f in floors {
        if let Some(k) = f.hive_key.as_deref()
            && hive_floors_elsewhere(k) == 0
        {
            stopping.insert(k);
        }
    }
    let hive_terminals: usize = stopping.iter().map(|k| hive_live(k)).sum();
    if owned == 0 && hive_terminals == 0 {
        return None;
    }
    let mut message = if owned > 0 {
        format!(
            "Close this window? {} in this window: {} on them will be stopped.",
            plural(floors.len(), "floor"),
            plural(owned, "running terminal")
        )
    } else {
        format!(
            "Close this window? {} in this window.",
            plural(floors.len(), "floor")
        )
    };
    let mut detail = "Other windows keep running.".to_string();
    if !stopping.is_empty() {
        message.push_str(&format!(
            " {} will stop ({}).",
            plural(stopping.len(), "hive"),
            plural(hive_terminals, "running terminal")
        ));
        detail =
            "The stopped hives' orchestrators and agents will stop. Other windows keep running."
                .into();
    }
    Some(CloseWarning { message, detail })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(owned: usize, key: Option<&str>) -> HostFloor {
        HostFloor {
            owned,
            hive_key: key.map(String::from),
        }
    }

    #[test]
    fn floor_close() {
        assert_eq!(
            floor_close_warning(FloorCloseOpts {
                owned: 0,
                last_of_hive: false,
                hive_live: 3
            }),
            None
        );
        assert_eq!(
            floor_close_warning(FloorCloseOpts {
                owned: 0,
                last_of_hive: true,
                hive_live: 0
            }),
            None
        );
        let w = floor_close_warning(FloorCloseOpts {
            owned: 2,
            last_of_hive: false,
            hive_live: 5,
        })
        .expect("w");
        assert!(w.message.contains("2 running terminals on it"));
        assert_eq!(w.detail, "Other floors keep running.");
        let w = floor_close_warning(FloorCloseOpts {
            owned: 0,
            last_of_hive: true,
            hive_live: 1,
        })
        .expect("w");
        assert!(
            w.message
                .contains("last floor of its hive: 1 running terminal will be stopped")
        );
        assert!(w.detail.contains("orchestrator and agents will stop"));
        assert!(!w.detail.contains("keep running"));
    }

    #[test]
    fn host_close() {
        let w = host_close_warning(
            &[f(1, Some("a")), f(0, Some("b"))],
            |k| if k == "a" { 0 } else { 1 },
            |k| if k == "a" { 3 } else { 7 },
        )
        .expect("w");
        assert!(w.message.contains("2 floors in this window"));
        assert!(w.message.contains("1 running terminal on them"));
        assert!(w.message.contains("1 hive will stop (3 running terminals)"));

        assert_eq!(
            host_close_warning(&[f(0, Some("a")), f(0, Some("b"))], |_| 1, |_| 4),
            None
        );
        assert_eq!(host_close_warning(&[f(0, Some("a"))], |_| 0, |_| 0), None);

        let w = host_close_warning(&[f(2, None), f(0, None)], |_| 0, |_| 9).expect("w");
        assert!(w.message.contains("2 running terminals"));
        assert!(!w.message.contains("hive"));

        let w = host_close_warning(&[f(0, Some("a")), f(1, Some("a"))], |_| 0, |_| 5).expect("w");
        assert!(w.message.contains("1 hive will stop (5 running terminals)"));

        let w = host_close_warning(&[f(0, Some("a")), f(0, Some("a"))], |_| 0, |_| 4).expect("w");
        assert_eq!(
            w.message,
            "Close this window? 2 floors in this window. 1 hive will stop (4 running terminals)."
        );
    }
}
