//! Port of `src/main/harnessRegistry.ts`: floors (window ids) → hive homes → runtimes.
//! One runtime per normalized home, started on the first floor and stopped with the last.
//! Operations on one home are serialized (a FIFO `tokio::sync::Mutex` per home plays the
//! original's promise chain), so attach/detach never race.
//!
//! Public API:
//! - trait `RuntimeLike` (`home`, async `start`, async `stop`).
//! - `HarnessRegistry<R>`: `new(factory)`, async `attach(floor, home) -> Result<Arc<R>>`,
//!   async `detach(floor)`, `runtime_for(floor)`, `by_home(home)`, `floors_of(home)`,
//!   `all()`, async `stop_all()` (rethrows the first stop error after clearing everything).

use crate::harness_key::normalize_home;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub trait RuntimeLike: Send + Sync + 'static {
    fn home(&self) -> &str;
    fn start(&self) -> impl Future<Output = Result<(), String>> + Send;
    fn stop(&self) -> impl Future<Output = Result<(), String>> + Send;
}

struct Entry<R> {
    runtime: Arc<R>,
    /// Insertion-ordered set of floor ids.
    floors: Vec<u32>,
}

struct State<R> {
    /// Insertion-ordered map home → entry.
    entries: Vec<(String, Entry<R>)>,
    floor_home: HashMap<u32, String>,
    floor_token: HashMap<u32, u64>,
    token_seq: u64,
}

impl<R> State<R> {
    fn entry(&self, home: &str) -> Option<&Entry<R>> {
        self.entries.iter().find(|(h, _)| h == home).map(|(_, e)| e)
    }
    fn entry_mut(&mut self, home: &str) -> Option<&mut Entry<R>> {
        self.entries
            .iter_mut()
            .find(|(h, _)| h == home)
            .map(|(_, e)| e)
    }
    fn remove_entry(&mut self, home: &str) {
        self.entries.retain(|(h, _)| h != home);
    }
}

type Factory<R> = Box<dyn Fn(&str) -> R + Send + Sync>;

pub struct HarnessRegistry<R: RuntimeLike> {
    factory: Factory<R>,
    state: Mutex<State<R>>,
    chains: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl<R: RuntimeLike> HarnessRegistry<R> {
    pub fn new(factory: impl Fn(&str) -> R + Send + Sync + 'static) -> Self {
        HarnessRegistry {
            factory: Box::new(factory),
            state: Mutex::new(State {
                entries: Vec::new(),
                floor_home: HashMap::new(),
                floor_token: HashMap::new(),
                token_seq: 0,
            }),
            chains: Mutex::new(HashMap::new()),
        }
    }

    /// Run `fut` after every previously queued operation on `home` has settled.
    async fn serial<T>(&self, home: &str, fut: impl Future<Output = T>) -> T {
        let lock = self
            .chains
            .lock()
            .entry(home.to_string())
            .or_default()
            .clone();
        let guard = lock.lock().await;
        let out = fut.await;
        drop(guard);
        let mut chains = self.chains.lock();
        // Ours plus the map's: nobody else is queued on this home.
        if Arc::strong_count(&lock) == 2 {
            chains.remove(home);
        }
        out
    }

    pub async fn attach(&self, floor_id: u32, home: &str) -> Result<Arc<R>, String> {
        let key = normalize_home(home);
        // Record intent before anything awaits: a detach (or newer attach) issued meanwhile
        // invalidates this token, so the floor is never recorded.
        let (token, previous) = {
            let mut s = self.state.lock();
            s.token_seq += 1;
            let t = s.token_seq;
            s.floor_token.insert(floor_id, t);
            (t, s.floor_home.get(&floor_id).cloned())
        };
        if let Some(prev) = previous
            && prev != key
        {
            self.remove_floor(floor_id, &prev).await?;
        }
        self.serial(&key, async {
            let existing = self.state.lock().entry(&key).map(|e| e.runtime.clone());
            let runtime = match existing {
                Some(rt) => rt,
                None => {
                    let rt = Arc::new((self.factory)(&key));
                    rt.start().await?;
                    self.state.lock().entries.push((
                        key.clone(),
                        Entry {
                            runtime: rt.clone(),
                            floors: Vec::new(),
                        },
                    ));
                    rt
                }
            };
            let stop_orphan = {
                let mut s = self.state.lock();
                if s.floor_token.get(&floor_id) != Some(&token) {
                    // Detached (or re-attached elsewhere) meanwhile: do not record it.
                    let empty = s.entry(&key).is_some_and(|e| e.floors.is_empty());
                    if empty {
                        s.remove_entry(&key);
                    }
                    Some(empty)
                } else {
                    if let Some(e) = s.entry_mut(&key)
                        && !e.floors.contains(&floor_id)
                    {
                        e.floors.push(floor_id);
                    }
                    s.floor_home.insert(floor_id, key.clone());
                    None
                }
            };
            if stop_orphan == Some(true) {
                runtime.stop().await?;
            }
            Ok(runtime)
        })
        .await
    }

    pub async fn detach(&self, floor_id: u32) -> Result<(), String> {
        let key = {
            let mut s = self.state.lock();
            s.floor_token.remove(&floor_id);
            s.floor_home.get(&floor_id).cloned()
        };
        match key {
            None => Ok(()),
            Some(k) => self.remove_floor(floor_id, &k).await,
        }
    }

    async fn remove_floor(&self, floor_id: u32, key: &str) -> Result<(), String> {
        self.serial(key, async {
            let to_stop = {
                let mut s = self.state.lock();
                if s.floor_home.get(&floor_id).map(String::as_str) != Some(key) {
                    return Ok(());
                }
                s.floor_home.remove(&floor_id);
                let Some(e) = s.entry_mut(key) else {
                    return Ok(());
                };
                e.floors.retain(|f| *f != floor_id);
                if e.floors.is_empty() {
                    let rt = e.runtime.clone();
                    s.remove_entry(key);
                    Some(rt)
                } else {
                    None
                }
            };
            if let Some(rt) = to_stop {
                rt.stop().await?;
            }
            Ok(())
        })
        .await
    }

    pub fn runtime_for(&self, floor_id: u32) -> Option<Arc<R>> {
        let s = self.state.lock();
        let key = s.floor_home.get(&floor_id)?;
        s.entry(key).map(|e| e.runtime.clone())
    }

    /// Entry for `home`: the exact key first (hot paths pass a normalized home), then the
    /// normalized one.
    fn with_entry<T>(&self, home: &str, f: impl Fn(&Entry<R>) -> T) -> Option<T> {
        {
            let s = self.state.lock();
            if let Some(e) = s.entry(home) {
                return Some(f(e));
            }
        }
        let key = normalize_home(home);
        self.state.lock().entry(&key).map(f)
    }

    pub fn by_home(&self, home: &str) -> Option<Arc<R>> {
        self.with_entry(home, |e| e.runtime.clone())
    }

    pub fn floors_of(&self, home: &str) -> Vec<u32> {
        self.with_entry(home, |e| e.floors.clone())
            .unwrap_or_default()
    }

    pub fn all(&self) -> Vec<Arc<R>> {
        self.state
            .lock()
            .entries
            .iter()
            .map(|(_, e)| e.runtime.clone())
            .collect()
    }

    /// Stop every runtime and clear all state; returns the first stop error afterwards.
    pub async fn stop_all(&self) -> Result<(), String> {
        let pending: Vec<_> = self.chains.lock().values().cloned().collect();
        for lock in pending {
            drop(lock.lock().await);
        }
        let runtimes = self.all();
        {
            let mut s = self.state.lock();
            s.entries.clear();
            s.floor_home.clear();
            s.floor_token.clear();
        }
        let handles: Vec<_> = runtimes
            .into_iter()
            .map(|rt| tokio::spawn(async move { rt.stop().await }))
            .collect();
        let mut first_err = None;
        for h in handles {
            let r = h.await.unwrap_or_else(|e| Err(e.to_string()));
            if let Err(e) = r {
                first_err.get_or_insert(e);
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_util::join;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[derive(Default, Clone, Copy)]
    struct Opts {
        start_delay_ms: u64,
        fail_start: usize,
        fail_stop: bool,
    }

    struct Rt {
        home: String,
        starts: AtomicUsize,
        stops: AtomicUsize,
        opts: Opts,
        nth: usize,
    }

    impl RuntimeLike for Rt {
        fn home(&self) -> &str {
            &self.home
        }
        fn start(&self) -> impl Future<Output = Result<(), String>> + Send {
            self.starts.fetch_add(1, SeqCst);
            let (delay, fail) = (self.opts.start_delay_ms, self.nth <= self.opts.fail_start);
            async move {
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                if fail {
                    Err("start boom".into())
                } else {
                    Ok(())
                }
            }
        }
        fn stop(&self) -> impl Future<Output = Result<(), String>> + Send {
            self.stops.fetch_add(1, SeqCst);
            let fail = self.opts.fail_stop;
            async move {
                if fail {
                    Err("stop boom".into())
                } else {
                    Ok(())
                }
            }
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        a: String,
        b: String,
        base: String,
        reg: HarnessRegistry<Rt>,
        created: Arc<AtomicUsize>,
    }

    fn make(opts: Opts) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_string_lossy().into_owned();
        let created = Arc::new(AtomicUsize::new(0));
        let c = created.clone();
        let reg = HarnessRegistry::new(move |home: &str| {
            let nth = c.fetch_add(1, SeqCst) + 1;
            Rt {
                home: home.to_string(),
                starts: AtomicUsize::new(0),
                stops: AtomicUsize::new(0),
                opts,
                nth,
            }
        });
        Fixture {
            a: join(&[base.as_str(), "a"]),
            b: join(&[base.as_str(), "b"]),
            base,
            _tmp: tmp,
            reg,
            created,
        }
    }

    fn sorted(mut v: Vec<u32>) -> Vec<u32> {
        v.sort();
        v
    }

    #[tokio::test]
    async fn same_home_shares_one_runtime() {
        let f = make(Opts::default());
        let r1 = f.reg.attach(1, &f.a).await.unwrap();
        let r2 = f.reg.attach(2, &f.a).await.unwrap();
        assert!(Arc::ptr_eq(&r1, &r2));
        assert_eq!(f.created.load(SeqCst), 1);
        assert_eq!(r1.starts.load(SeqCst), 1);
        assert_eq!(sorted(f.reg.floors_of(&f.a)), vec![1, 2]);
    }

    #[tokio::test]
    async fn two_homes_two_runtimes() {
        let f = make(Opts::default());
        let a = f.reg.attach(1, &f.a).await.unwrap();
        let b = f.reg.attach(2, &f.b).await.unwrap();
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!(f.reg.all().len(), 2);
        assert!(Arc::ptr_eq(&f.reg.runtime_for(1).unwrap(), &a));
        assert!(Arc::ptr_eq(&f.reg.by_home(&f.b).unwrap(), &b));
    }

    #[tokio::test]
    async fn detach_stops_with_the_last_floor() {
        let f = make(Opts::default());
        let a = f.reg.attach(1, &f.a).await.unwrap();
        f.reg.attach(2, &f.a).await.unwrap();
        let b = f.reg.attach(3, &f.b).await.unwrap();
        f.reg.detach(1).await.unwrap();
        assert_eq!(a.stops.load(SeqCst), 0);
        assert!(f.reg.runtime_for(1).is_none());
        f.reg.detach(2).await.unwrap();
        assert_eq!(a.stops.load(SeqCst), 1);
        assert!(f.reg.by_home(&f.a).is_none());
        assert_eq!(b.stops.load(SeqCst), 0);
        assert!(Arc::ptr_eq(&f.reg.by_home(&f.b).unwrap(), &b));
    }

    #[tokio::test]
    async fn reattach_moves_the_floor() {
        let f = make(Opts::default());
        let a = f.reg.attach(1, &f.a).await.unwrap();
        let b = f.reg.attach(1, &f.b).await.unwrap();
        assert_eq!(a.stops.load(SeqCst), 1);
        assert_eq!(b.starts.load(SeqCst), 1);
        assert!(Arc::ptr_eq(&f.reg.runtime_for(1).unwrap(), &b));
        assert!(f.reg.floors_of(&f.a).is_empty());
    }

    #[tokio::test]
    async fn concurrent_attaches_start_once() {
        let f = make(Opts {
            start_delay_ms: 5,
            ..Default::default()
        });
        let (r1, r2) = tokio::join!(f.reg.attach(1, &f.a), f.reg.attach(2, &f.a));
        let (r1, r2) = (r1.unwrap(), r2.unwrap());
        assert!(Arc::ptr_eq(&r1, &r2));
        assert_eq!(f.created.load(SeqCst), 1);
        assert_eq!(r1.starts.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn attach_twice_is_a_no_op() {
        let f = make(Opts::default());
        let r1 = f.reg.attach(1, &f.a).await.unwrap();
        let r2 = f.reg.attach(1, &f.a).await.unwrap();
        assert!(Arc::ptr_eq(&r1, &r2));
        assert_eq!(f.created.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn unknown_floor() {
        let f = make(Opts::default());
        assert!(f.reg.runtime_for(42).is_none());
        f.reg.detach(42).await.unwrap();
        assert!(f.reg.by_home(&f.a).is_none());
        assert!(f.reg.floors_of(&f.a).is_empty());
    }

    #[tokio::test]
    async fn stop_all_stops_everything() {
        let f = make(Opts::default());
        let a = f.reg.attach(1, &f.a).await.unwrap();
        let b = f.reg.attach(2, &f.b).await.unwrap();
        f.reg.stop_all().await.unwrap();
        assert_eq!((a.stops.load(SeqCst), b.stops.load(SeqCst)), (1, 1));
        assert!(f.reg.all().is_empty());
        assert!(f.reg.runtime_for(1).is_none());
    }

    #[tokio::test]
    async fn stop_all_rethrows_after_clearing() {
        let f = make(Opts {
            fail_stop: true,
            ..Default::default()
        });
        let a = f.reg.attach(1, &f.a).await.unwrap();
        let b = f.reg.attach(2, &f.b).await.unwrap();
        assert_eq!(f.reg.stop_all().await.unwrap_err(), "stop boom");
        assert_eq!((a.stops.load(SeqCst), b.stops.load(SeqCst)), (1, 1));
        assert!(f.reg.all().is_empty());
        assert!(f.reg.runtime_for(1).is_none());
    }

    #[tokio::test]
    async fn failed_start_records_nothing_and_retries() {
        let f = make(Opts {
            fail_start: 1,
            ..Default::default()
        });
        assert_eq!(
            f.reg.attach(1, &f.a).await.err().as_deref(),
            Some("start boom")
        );
        assert!(f.reg.runtime_for(1).is_none());
        assert!(f.reg.by_home(&f.a).is_none());
        let r = f.reg.attach(1, &f.a).await.unwrap();
        assert_eq!(f.created.load(SeqCst), 2);
        assert!(Arc::ptr_eq(&f.reg.runtime_for(1).unwrap(), &r));
    }

    #[tokio::test]
    async fn homes_are_keyed_by_normalized_path() {
        let f = make(Opts::default());
        std::fs::create_dir_all(&f.a).unwrap();
        let link = join(&[f.base.as_str(), "link-a"]);
        std::os::unix::fs::symlink(&f.a, &link).unwrap();
        let r1 = f.reg.attach(1, &f.a).await.unwrap();
        let r2 = f.reg.attach(2, &format!("{link}/")).await.unwrap();
        assert!(Arc::ptr_eq(&r1, &r2));
        assert_eq!(f.created.load(SeqCst), 1);
        assert!(Arc::ptr_eq(&f.reg.by_home(&link).unwrap(), &r1));
        assert_eq!(
            r1.home(),
            std::fs::canonicalize(&f.a).unwrap().to_string_lossy()
        );
    }

    #[tokio::test]
    async fn detach_racing_a_pending_attach() {
        let f = make(Opts {
            start_delay_ms: 5,
            ..Default::default()
        });
        f.reg.attach(1, &f.a).await.unwrap();
        let (p, d) = tokio::join!(f.reg.attach(2, &f.a), f.reg.detach(1));
        p.unwrap();
        d.unwrap();
        let rt = f.reg.runtime_for(2).unwrap();
        assert_eq!(rt.stops.load(SeqCst), 0);
        assert!(Arc::ptr_eq(&f.reg.by_home(&f.a).unwrap(), &rt));
    }

    #[tokio::test]
    async fn detach_last_then_attach_gives_a_fresh_runtime() {
        let f = make(Opts {
            start_delay_ms: 2,
            ..Default::default()
        });
        let first = f.reg.attach(1, &f.a).await.unwrap();
        let (d, p) = tokio::join!(f.reg.detach(1), f.reg.attach(2, &f.a));
        d.unwrap();
        p.unwrap();
        assert_eq!(first.stops.load(SeqCst), 1);
        let second = f.reg.runtime_for(2).unwrap();
        assert!(!Arc::ptr_eq(&second, &first));
        assert_eq!(
            (second.starts.load(SeqCst), second.stops.load(SeqCst)),
            (1, 0)
        );
        assert_eq!(f.created.load(SeqCst), 2);
    }

    #[tokio::test]
    async fn detach_during_a_pending_first_attach() {
        let f = make(Opts {
            start_delay_ms: 5,
            ..Default::default()
        });
        let (p, d) = tokio::join!(f.reg.attach(1, &f.a), f.reg.detach(1));
        let rt = p.unwrap();
        d.unwrap();
        assert_eq!(f.created.load(SeqCst), 1);
        assert_eq!((rt.starts.load(SeqCst), rt.stops.load(SeqCst)), (1, 1));
        assert!(f.reg.runtime_for(1).is_none());
        assert!(f.reg.floors_of(&f.a).is_empty());
        assert!(f.reg.by_home(&f.a).is_none());
    }

    #[tokio::test]
    async fn detach_during_a_pending_reattach_elsewhere() {
        let f = make(Opts {
            start_delay_ms: 5,
            ..Default::default()
        });
        let a = f.reg.attach(1, &f.a).await.unwrap();
        let (p, d) = tokio::join!(f.reg.attach(1, &f.b), f.reg.detach(1));
        let b = p.unwrap();
        d.unwrap();
        assert!(f.reg.runtime_for(1).is_none());
        assert!(f.reg.floors_of(&f.a).is_empty());
        assert!(f.reg.floors_of(&f.b).is_empty());
        assert!(f.reg.all().is_empty());
        assert_eq!((a.stops.load(SeqCst), b.stops.load(SeqCst)), (1, 1));
    }
}
