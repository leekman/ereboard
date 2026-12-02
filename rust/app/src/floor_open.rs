//! Port of `src/main/floorOpen.ts`: where a repo opens when a floor picks it (pure).
//!
//! - a linked repo opens in its hive, without asking;
//! - an unlinked repo with a choice opens there (`own` = its own hive; otherwise a hive
//!   that must still be active);
//! - an unlinked repo with no choice and no active hive opens in its own hive;
//! - an unlinked repo with no choice while hives are active → ask.
//!
//! `link` = the choice must be saved in `config.repoHarnesses`.
//!
//! API publique : [`FloorOpenChoice`], [`FloorOpenDecision`], [`decide_floor_open`].

use serde::{Deserialize, Serialize};

/// `{ hive: 'own' } | { hive: string }` : `hive == "own"` désigne le hive propre du dépôt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloorOpenChoice {
    pub hive: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FloorOpenDecision {
    Open {
        home: String,
        link: bool,
    },
    Ask {
        #[serde(rename = "activeHomes")]
        active_homes: Vec<String>,
    },
}

/// `decideFloorOpen`. `own_home` (the resolveRepoHarness probe) is only called when the
/// answer needs it.
pub fn decide_floor_open(
    repo: &str,
    linked: Option<&str>,
    active_homes: &[String],
    choice: Option<&FloorOpenChoice>,
    own_home: impl FnOnce(&str) -> String,
) -> FloorOpenDecision {
    if let Some(l) = linked.filter(|l| !l.is_empty()) {
        return FloorOpenDecision::Open {
            home: l.to_string(),
            link: false,
        };
    }
    if let Some(c) = choice {
        if c.hive == "own" {
            return FloorOpenDecision::Open {
                home: own_home(repo),
                link: true,
            };
        }
        if active_homes.contains(&c.hive) {
            return FloorOpenDecision::Open {
                home: c.hive.clone(),
                link: true,
            };
        }
        return FloorOpenDecision::Ask {
            active_homes: active_homes.to_vec(),
        };
    }
    if active_homes.is_empty() {
        return FloorOpenDecision::Open {
            home: own_home(repo),
            link: true,
        };
    }
    FloorOpenDecision::Ask {
        active_homes: active_homes.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn own(repo: &str) -> String {
        format!("/ereboard/{}", repo.rsplit('/').next().unwrap_or(""))
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn ch(h: &str) -> FloorOpenChoice {
        FloorOpenChoice { hive: h.into() }
    }

    fn open(home: &str, link: bool) -> FloorOpenDecision {
        FloorOpenDecision::Open {
            home: home.into(),
            link,
        }
    }

    #[test]
    fn decisions() {
        assert_eq!(
            decide_floor_open("/code/app", Some("/h/app"), &s(&["/h/other"]), None, own),
            open("/h/app", false)
        );
        assert_eq!(
            decide_floor_open(
                "/code/app",
                Some("/h/app"),
                &s(&["/h/other"]),
                Some(&ch("/h/other")),
                own
            ),
            open("/h/app", false)
        );
        assert_eq!(
            decide_floor_open("/code/app", None, &s(&["/h/other"]), Some(&ch("own")), own),
            open("/ereboard/app", true)
        );
        assert_eq!(
            decide_floor_open(
                "/code/app",
                None,
                &s(&["/h/a", "/h/b"]),
                Some(&ch("/h/b")),
                own
            ),
            open("/h/b", true)
        );
        assert_eq!(
            decide_floor_open("/code/app", None, &[], None, own),
            open("/ereboard/app", true)
        );
        assert_eq!(
            decide_floor_open("/code/app", None, &s(&["/h/a", "/h/b"]), None, own),
            FloorOpenDecision::Ask {
                active_homes: s(&["/h/a", "/h/b"])
            }
        );
        assert_eq!(
            decide_floor_open("/code/app", None, &s(&["/h/a"]), Some(&ch("/h/gone")), own),
            FloorOpenDecision::Ask {
                active_homes: s(&["/h/a"])
            }
        );
    }

    #[test]
    fn probe_not_consulted_when_not_needed() {
        let calls = std::cell::Cell::new(0);
        let probe = |r: &str| {
            calls.set(calls.get() + 1);
            own(r)
        };
        decide_floor_open("/code/app", Some("/h/app"), &s(&["/h/a"]), None, probe);
        decide_floor_open("/code/app", None, &s(&["/h/a"]), None, probe);
        decide_floor_open("/code/app", None, &s(&["/h/a"]), Some(&ch("/h/a")), probe);
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn wire_shape() {
        assert_eq!(
            serde_json::to_value(open("/h", true)).expect("ser"),
            json!({ "kind": "open", "home": "/h", "link": true })
        );
        assert_eq!(
            serde_json::to_value(FloorOpenDecision::Ask {
                active_homes: s(&["/h"])
            })
            .expect("ser"),
            json!({ "kind": "ask", "activeHomes": ["/h"] })
        );
    }
}
