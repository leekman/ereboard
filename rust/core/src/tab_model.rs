//! Port of `src/main/tabModel.ts`: pure model of which floor (repo window) lives in
//! which host window, and which floor is active in each host. No windowing here.
//!
//! API publique : [`TabModel`] — `add_host`, `remove_host`, `add_tab` (avec
//! [`AddTabOpts`]), `remove_tab` (→ [`RemovedTab`]), `move_floor` (`move` en TS, mot
//! réservé ; → [`MovedTab`]), `activate`, `host_of`, `tabs_of`, `active_of`, `hosts`.

use serde::Serialize;
use std::collections::HashMap;

pub type HostId = u32;
pub type FloorId = u32;

#[derive(Debug, Clone, Default)]
struct HostState {
    tabs: Vec<FloorId>,
    active: Option<FloorId>,
}

/// Options of [`TabModel::add_tab`]: `activate` defaults to true, `index` to the end.
#[derive(Debug, Clone, Copy, Default)]
pub struct AddTabOpts {
    pub activate: Option<bool>,
    pub index: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RemovedTab {
    pub host: HostId,
    pub empty: bool,
    pub active: Option<FloorId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedTab {
    pub from: HostId,
    pub from_empty: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TabModel {
    /// Insertion order of hosts, which is what `hosts()` promises.
    order: Vec<HostId>,
    host_states: HashMap<HostId, HostState>,
    floor_host: HashMap<FloorId, HostId>,
}

impl TabModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_host(&mut self, host: HostId) {
        if let std::collections::hash_map::Entry::Vacant(e) = self.host_states.entry(host) {
            e.insert(HostState::default());
            self.order.push(host);
        }
    }

    /// Returns the floors the host held, in tab order; they become hostless.
    pub fn remove_host(&mut self, host: HostId) -> Vec<FloorId> {
        let Some(state) = self.host_states.remove(&host) else {
            return vec![];
        };
        self.order.retain(|h| *h != host);
        for f in &state.tabs {
            self.floor_host.remove(f);
        }
        state.tabs
    }

    /// An unknown host is added implicitly. A floor already present in another (or the
    /// same) host is detached first, so a floor is in at most one host.
    pub fn add_tab(&mut self, host: HostId, floor: FloorId, opts: AddTabOpts) {
        if self.floor_host.contains_key(&floor) {
            self.detach(floor);
        }
        self.add_host(host);
        let Some(state) = self.host_states.get_mut(&host) else {
            return;
        };
        let len = state.tabs.len();
        let index = match opts.index {
            None => len,
            Some(i) => i.clamp(0, len as i64) as usize,
        };
        state.tabs.insert(index, floor);
        self.floor_host.insert(floor, host);
        if opts.activate.unwrap_or(true) || state.active.is_none() {
            state.active = Some(floor);
        }
    }

    pub fn remove_tab(&mut self, floor: FloorId) -> Option<RemovedTab> {
        let host = *self.floor_host.get(&floor)?;
        self.detach(floor);
        let state = self.host_states.get(&host)?;
        Some(RemovedTab {
            host,
            empty: state.tabs.is_empty(),
            active: state.active,
        })
    }

    /// `move`.
    pub fn move_floor(&mut self, floor: FloorId, to: HostId) -> Option<MovedTab> {
        let from = *self.floor_host.get(&floor)?;
        if from == to {
            return None;
        }
        self.detach(floor);
        let from_empty = self
            .host_states
            .get(&from)
            .is_none_or(|s| s.tabs.is_empty());
        self.add_tab(
            to,
            floor,
            AddTabOpts {
                activate: Some(true),
                index: None,
            },
        );
        Some(MovedTab { from, from_empty })
    }

    pub fn activate(&mut self, floor: FloorId) -> Option<HostId> {
        let host = *self.floor_host.get(&floor)?;
        if let Some(s) = self.host_states.get_mut(&host) {
            s.active = Some(floor);
        }
        Some(host)
    }

    pub fn host_of(&self, floor: FloorId) -> Option<HostId> {
        self.floor_host.get(&floor).copied()
    }

    pub fn tabs_of(&self, host: HostId) -> Vec<FloorId> {
        self.host_states
            .get(&host)
            .map(|s| s.tabs.clone())
            .unwrap_or_default()
    }

    pub fn active_of(&self, host: HostId) -> Option<FloorId> {
        self.host_states.get(&host).and_then(|s| s.active)
    }

    pub fn hosts(&self) -> Vec<HostId> {
        self.order.clone()
    }

    /// Removes the floor from its host; if it was active, the right neighbour (else the
    /// left one) becomes active.
    fn detach(&mut self, floor: FloorId) {
        let Some(host) = self.floor_host.remove(&floor) else {
            return;
        };
        let Some(state) = self.host_states.get_mut(&host) else {
            return;
        };
        let Some(i) = state.tabs.iter().position(|f| *f == floor) else {
            return;
        };
        state.tabs.remove(i);
        if state.active == Some(floor) {
            state.active = state
                .tabs
                .get(i)
                .or_else(|| i.checked_sub(1).and_then(|j| state.tabs.get(j)))
                .copied();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> TabModel {
        let mut m = TabModel::new();
        m.add_host(10);
        m.add_tab(10, 1, AddTabOpts::default());
        m.add_tab(10, 2, AddTabOpts::default());
        m
    }

    #[test]
    fn add_tab_appends_and_activates() {
        let mut m = setup();
        assert_eq!(m.tabs_of(10), vec![1, 2]);
        assert_eq!(m.active_of(10), Some(2));
        m.add_tab(
            10,
            3,
            AddTabOpts {
                activate: Some(false),
                index: None,
            },
        );
        assert_eq!(m.tabs_of(10), vec![1, 2, 3]);
        assert_eq!(m.active_of(10), Some(2));
    }

    #[test]
    fn add_tab_index_and_implicit_host() {
        let mut m = TabModel::new();
        m.add_tab(5, 1, AddTabOpts::default());
        m.add_tab(
            5,
            2,
            AddTabOpts {
                activate: None,
                index: Some(0),
            },
        );
        assert_eq!(m.tabs_of(5), vec![2, 1]);
        assert_eq!(m.hosts(), vec![5]);
    }

    #[test]
    fn add_tab_elsewhere_moves() {
        let mut m = setup();
        m.add_tab(20, 2, AddTabOpts::default());
        assert_eq!(m.tabs_of(10), vec![1]);
        assert_eq!(m.active_of(10), Some(1));
        assert_eq!(m.host_of(2), Some(20));
    }

    #[test]
    fn remove_tab_neighbours() {
        let mut m = TabModel::new();
        m.add_host(1);
        for f in [1, 2, 3] {
            m.add_tab(1, f, AddTabOpts::default());
        }
        m.activate(2);
        assert_eq!(
            m.remove_tab(2),
            Some(RemovedTab {
                host: 1,
                empty: false,
                active: Some(3)
            })
        );
        assert_eq!(
            m.remove_tab(3),
            Some(RemovedTab {
                host: 1,
                empty: false,
                active: Some(1)
            })
        );
        assert_eq!(
            m.remove_tab(1),
            Some(RemovedTab {
                host: 1,
                empty: true,
                active: None
            })
        );
        assert_eq!(m.host_of(1), None);
        let mut m = setup();
        assert_eq!(
            m.remove_tab(1),
            Some(RemovedTab {
                host: 10,
                empty: false,
                active: Some(2)
            })
        );
    }

    #[test]
    fn move_and_noops() {
        let mut m = setup();
        m.add_host(20);
        assert_eq!(
            m.move_floor(2, 20),
            Some(MovedTab {
                from: 10,
                from_empty: false
            })
        );
        assert_eq!(m.tabs_of(10), vec![1]);
        assert!(m.tabs_of(20).contains(&2));
        assert_eq!(m.active_of(20), Some(2));
        assert_eq!(m.host_of(2), Some(20));
        let mut m = setup();
        assert_eq!(m.move_floor(2, 10), None);
        assert_eq!(m.tabs_of(10), vec![1, 2]);
        assert_eq!(m.move_floor(99, 10), None);
        assert_eq!(m.remove_tab(99), None);
        assert_eq!(m.activate(99), None);
        assert_eq!(m.activate(1), Some(10));
        assert_eq!(m.active_of(10), Some(1));
    }

    #[test]
    fn remove_host_and_order() {
        let mut m = setup();
        assert_eq!(m.remove_host(10), vec![1, 2]);
        assert_eq!(m.host_of(1), None);
        assert_eq!(m.host_of(2), None);
        assert!(m.hosts().is_empty());
        assert!(m.remove_host(10).is_empty());
        let mut m = TabModel::new();
        m.add_host(3);
        m.add_host(1);
        m.add_host(3);
        assert_eq!(m.hosts(), vec![3, 1]);
        assert_eq!(m.active_of(3), None);
        assert!(m.tabs_of(99).is_empty());
    }
}
