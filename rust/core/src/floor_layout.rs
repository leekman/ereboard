//! Port of `src/main/floorLayout.ts`: the persisted tab layout (which repos live in
//! which host window, and which tab is primary), pure.
//!
//! API publique : [`FloorLayout`], [`LayoutWindow`], [`LayoutPrimary`], [`HostSnapshot`],
//! [`serialize_layout`], [`parse_layout`] (JSON non fiable → `Option`), [`plan_restore`].

use crate::path_util::is_absolute;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutWindow {
    pub repos: Vec<String>,
    pub active: usize,
    /// The host's geometry (`{x, y, width, height}`, logical), validated and clamped
    /// to a display when restored. Absent in layouts saved before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutPrimary {
    pub window: usize,
    pub tab: usize,
}

/// Persisted tab layout.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloorLayout {
    pub windows: Vec<LayoutWindow>,
    pub primary: Option<LayoutPrimary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    pub repos: Vec<Option<String>>,
    pub active_index: i64,
    pub has_primary: bool,
    pub primary_index: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Value>,
}

fn clamp(n: i64, len: usize) -> usize {
    let hi = len.saturating_sub(1) as i64;
    n.clamp(0, hi.max(0)) as usize
}

/// `serializeLayout`: primary host first, empty hosts and null tabs dropped.
pub fn serialize_layout(hosts: &[HostSnapshot]) -> FloorLayout {
    let ordered = hosts
        .iter()
        .filter(|h| h.has_primary)
        .chain(hosts.iter().filter(|h| !h.has_primary));
    let mut windows = vec![];
    let mut primary = None;
    for h in ordered {
        let mut repos = vec![];
        let mut active = 0usize;
        let mut primary_tab: Option<usize> = None;
        for (i, r) in h.repos.iter().enumerate() {
            let Some(r) = r else { continue };
            if i as i64 == h.active_index {
                active = repos.len();
            }
            if h.has_primary && i as i64 == h.primary_index {
                primary_tab = Some(repos.len());
            }
            repos.push(r.clone());
        }
        if repos.is_empty() {
            continue;
        }
        if let Some(tab) = primary_tab
            && h.has_primary
            && primary.is_none()
        {
            primary = Some(LayoutPrimary {
                window: windows.len(),
                tab,
            });
        }
        let len = repos.len();
        windows.push(LayoutWindow {
            repos,
            active: clamp(active as i64, len),
            bounds: h.bounds.clone(),
        });
    }
    FloorLayout { windows, primary }
}

/// `Number.isInteger(v)` → the integer.
fn js_int(v: Option<&Value>) -> Option<i64> {
    let n = v?.as_f64()?;
    (n.is_finite() && n.fract() == 0.0).then_some(n as i64)
}

/// `parseLayout`: validator for an untrusted layout (kv store / disk). Absolute repos
/// only, `active` clamped; `None` when malformed.
pub fn parse_layout(raw: &Value) -> Option<FloorLayout> {
    // `typeof raw === 'object'`: arrays pass, and then have no `windows`.
    if !(raw.is_object() || raw.is_array()) {
        return None;
    }
    let windows = raw.get("windows")?.as_array()?;
    let mut out = vec![];
    for w in windows {
        if !(w.is_object() || w.is_array()) {
            return None;
        }
        let repos = w.get("repos")?.as_array()?;
        let repos: Vec<String> = repos
            .iter()
            .map(|r| r.as_str().filter(|s| is_absolute(s)).map(String::from))
            .collect::<Option<Vec<_>>>()?;
        let active = js_int(w.get("active"))?;
        let len = repos.len();
        // Geometry is a hint: a malformed one is dropped, not the whole layout.
        let bounds = w.get("bounds").filter(|b| b.is_object()).cloned();
        out.push(LayoutWindow {
            repos,
            active: clamp(active, len),
            bounds,
        });
    }
    let primary = match raw.get("primary") {
        None | Some(Value::Null) => None,
        Some(p) => {
            if !(p.is_object() || p.is_array()) {
                return None;
            }
            let pw = js_int(p.get("window"))?;
            let tab = js_int(p.get("tab"))?;
            let win = usize::try_from(pw).ok().and_then(|i| out.get(i))?;
            if tab < 0 || tab as usize >= win.repos.len() {
                return None;
            }
            Some(LayoutPrimary {
                window: pw as usize,
                tab: tab as usize,
            })
        }
    };
    Some(FloorLayout {
        windows: out,
        primary,
    })
}

/// `planRestore`: the saved layout filtered to repos that still exist (deduped, first
/// occurrence wins), then the remaining `open_floors` one per window. Falls back to
/// `open_floors` alone when the layout is invalid.
pub fn plan_restore(
    layout: &Value,
    open_floors: &[String],
    exists: impl Fn(&str) -> bool,
) -> FloorLayout {
    let mut seen: HashSet<String> = HashSet::new();
    let mut take = |r: &str| -> bool {
        if seen.contains(r) || !exists(r) {
            return false;
        }
        seen.insert(r.to_string());
        true
    };
    let Some(parsed) = parse_layout(layout) else {
        let repos: Vec<String> = open_floors.iter().filter(|r| take(r)).cloned().collect();
        if repos.is_empty() {
            return FloorLayout::default();
        }
        return FloorLayout {
            windows: repos
                .into_iter()
                .map(|r| LayoutWindow {
                    repos: vec![r],
                    active: 0,
                    bounds: None,
                })
                .collect(),
            primary: Some(LayoutPrimary { window: 0, tab: 0 }),
        };
    };
    let mut windows = vec![];
    let mut primary = None;
    for (wi, w) in parsed.windows.iter().enumerate() {
        let mut repos = vec![];
        let mut active = 0usize;
        let mut primary_tab: Option<usize> = None;
        for (ti, r) in w.repos.iter().enumerate() {
            if !take(r) {
                continue;
            }
            if ti == w.active {
                active = repos.len();
            }
            if parsed.primary
                == Some(LayoutPrimary {
                    window: wi,
                    tab: ti,
                })
            {
                primary_tab = Some(repos.len());
            }
            repos.push(r.clone());
        }
        if repos.is_empty() {
            continue;
        }
        if let Some(tab) = primary_tab {
            primary = Some(LayoutPrimary {
                window: windows.len(),
                tab,
            });
        }
        let len = repos.len();
        windows.push(LayoutWindow {
            repos,
            active: clamp(active as i64, len),
            bounds: w.bounds.clone(),
        });
    }
    for r in open_floors {
        if take(r) {
            windows.push(LayoutWindow {
                repos: vec![r.clone()],
                active: 0,
                bounds: None,
            });
        }
    }
    if windows.is_empty() {
        return FloorLayout::default();
    }
    FloorLayout {
        windows,
        primary: primary.or(Some(LayoutPrimary { window: 0, tab: 0 })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "/r/a";
    const B: &str = "/r/b";
    const C: &str = "/r/c";

    fn host(repos: &[Option<&str>], active: i64, has_primary: bool, primary: i64) -> HostSnapshot {
        HostSnapshot {
            repos: repos.iter().map(|r| r.map(String::from)).collect(),
            active_index: active,
            has_primary,
            primary_index: primary,
            bounds: None,
        }
    }

    fn lay(v: Value) -> FloorLayout {
        serde_json::from_value(v).expect("layout")
    }

    fn all(_: &str) -> bool {
        true
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn window_geometry_round_trips_and_a_bad_one_is_dropped() {
        let geo = json!({ "x": 10.0, "y": 33.0, "width": 1440.0, "height": 900.0 });
        let mut h = host(&[Some(A)], 0, true, 0);
        h.bounds = Some(geo.clone());
        let saved = serde_json::to_value(serialize_layout(&[h])).expect("ser");
        let plan = plan_restore(&saved, &[], all);
        assert_eq!(plan.windows[0].bounds, Some(geo));
        // Layouts saved before geometry existed restore without it.
        let old = json!({ "windows": [{ "repos": [A], "active": 0 }], "primary": null });
        assert_eq!(plan_restore(&old, &[], all).windows[0].bounds, None);
        // A malformed geometry is ignored, the layout itself still restores.
        let bad = json!({ "windows": [{ "repos": [A], "active": 0, "bounds": 7 }] });
        let plan = plan_restore(&bad, &[], all);
        assert_eq!(plan.windows[0].repos, s(&[A]));
        assert_eq!(plan.windows[0].bounds, None);
    }

    #[test]
    fn serialize_cases() {
        let l = serialize_layout(&[host(&[Some(A), None, Some(B)], 1, true, 2)]);
        assert_eq!(
            l,
            lay(
                json!({ "windows": [{ "repos": [A, B], "active": 0 }], "primary": { "window": 0, "tab": 1 } })
            )
        );
        let l = serialize_layout(&[
            host(&[None], 0, false, 0),
            host(&[Some(A)], 0, false, 0),
            host(&[Some(B), Some(C)], 1, true, 1),
        ]);
        assert_eq!(
            l,
            lay(
                json!({ "windows": [{ "repos": [B, C], "active": 1 }, { "repos": [A], "active": 0 }], "primary": { "window": 0, "tab": 1 } })
            )
        );
        assert_eq!(
            serialize_layout(&[host(&[Some(A), None], 0, true, 1)]).primary,
            None
        );
        assert_eq!(
            serialize_layout(&[host(&[Some(A), None], 0, true, 0)]),
            serialize_layout(&[host(&[Some(A)], 0, true, 0)])
        );
        assert_eq!(
            serde_json::to_value(FloorLayout::default()).expect("ser"),
            json!({ "windows": [], "primary": null })
        );
    }

    #[test]
    fn restore_fallback_and_filtering() {
        assert_eq!(
            plan_restore(&Value::Null, &s(&[A, B]), all),
            lay(
                json!({ "windows": [{ "repos": [A], "active": 0 }, { "repos": [B], "active": 0 }], "primary": { "window": 0, "tab": 0 } })
            )
        );
        assert_eq!(plan_restore(&Value::Null, &[], all), FloorLayout::default());
        let layout = json!({ "windows": [{ "repos": [A, B], "active": 1 }, { "repos": [C], "active": 0 }], "primary": { "window": 1, "tab": 0 } });
        assert_eq!(
            plan_restore(&layout, &s(&[A, B, C]), |p| p != B),
            lay(
                json!({ "windows": [{ "repos": [A], "active": 0 }, { "repos": [C], "active": 0 }], "primary": { "window": 1, "tab": 0 } })
            )
        );
    }

    #[test]
    fn restore_dedup_append_invalid() {
        let layout = json!({ "windows": [{ "repos": [A], "active": 0 }, { "repos": [A, B], "active": 0 }], "primary": null });
        assert_eq!(
            plan_restore(&layout, &[], all).windows,
            lay(json!({ "windows": [{ "repos": [A], "active": 0 }, { "repos": [B], "active": 0 }], "primary": null })).windows
        );
        let layout = json!({ "windows": [{ "repos": [A], "active": 0 }], "primary": { "window": 0, "tab": 0 } });
        assert_eq!(plan_restore(&layout, &s(&[A, B]), all).windows.len(), 2);
        assert_eq!(
            plan_restore(&json!({ "windows": "x" }), &s(&[A]), all)
                .windows
                .len(),
            1
        );
        assert_eq!(
            parse_layout(
                &json!({ "windows": [{ "repos": ["rel"], "active": 0 }], "primary": null })
            ),
            None
        );
        assert_eq!(
            parse_layout(&json!({ "windows": [{ "repos": [A], "active": 0.5 }] })),
            None
        );
        assert_eq!(
            parse_layout(
                &json!({ "windows": [{ "repos": [A], "active": 0 }], "primary": { "window": 0, "tab": 1 } })
            ),
            None
        );
        assert_eq!(
            parse_layout(&json!({ "windows": [{ "repos": [A], "active": 7.0 }] }))
                .map(|l| l.windows[0].active),
            Some(0)
        );
    }

    #[test]
    fn restore_primary_shifts() {
        let layout = json!({ "windows": [{ "repos": [A], "active": 0 }, { "repos": [B], "active": 0 }], "primary": { "window": 0, "tab": 0 } });
        assert_eq!(
            plan_restore(&layout, &[], |p| p != A).primary,
            Some(LayoutPrimary { window: 0, tab: 0 })
        );
        assert_eq!(
            plan_restore(&json!({ "windows": [], "primary": null }), &s(&[A]), all),
            lay(
                json!({ "windows": [{ "repos": [A], "active": 0 }], "primary": { "window": 0, "tab": 0 } })
            )
        );
        let layout = json!({ "windows": [{ "repos": [A, B, C], "active": 2 }], "primary": { "window": 0, "tab": 2 } });
        assert_eq!(
            plan_restore(&layout, &[], |p| p != A),
            lay(
                json!({ "windows": [{ "repos": [B, C], "active": 1 }], "primary": { "window": 0, "tab": 1 } })
            )
        );
    }
}
