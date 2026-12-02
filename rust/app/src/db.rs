//! Port of `src/main/db.ts`: durable harness state in SQLite (rusqlite, synchronous).
//!
//! API publique : [`PersistStore`] — `new(db_path)`, `open()`, `close()`, `is_open()`,
//! `get_kv(key)`, `set_kv(key, value)`, `delete_kv(key)`.
//!
//! Même schéma que l'original (table `kv`, migrations par `PRAGMA user_version`,
//! append-only), même fichier `userData/harness.db`, WAL.

use crate::path_util::join;
use crate::platform::user_data_dir;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

type Migration = fn(&Connection) -> rusqlite::Result<()>;

/// Ordered, append-only migrations. Index N takes the DB from user_version N to N+1.
const MIGRATIONS: &[Migration] = &[
    // → user_version 1: scalar kv.
    |db| {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS kv (
               key        TEXT PRIMARY KEY,
               value      TEXT NOT NULL,     -- JSON-encoded
               updated_at INTEGER NOT NULL
             );",
        )
    },
    // → user_version 2: no-op now; kept so shipped version numbers stay meaningful.
    |_| Ok(()),
    // → user_version 3: drop the never-read command history.
    |db| db.execute_batch("DROP TABLE IF EXISTS command_history"),
];

/// `PersistStore`.
pub struct PersistStore {
    db: Option<Connection>,
    db_path: Option<String>,
}

impl PersistStore {
    /// `db_path` overrides the DB location (tests). Defaults to `userData/harness.db`.
    pub fn new(db_path: Option<String>) -> Self {
        Self { db: None, db_path }
    }

    /// Open (creating if needed) and migrate the DB. Idempotent. Errors if the file is
    /// unusable; callers should guard so a DB failure can't crash app startup.
    pub fn open(&mut self) -> Result<(), String> {
        if self.db.is_some() {
            return Ok(());
        }
        let path = self
            .db_path
            .clone()
            .unwrap_or_else(|| join(&[user_data_dir().to_string_lossy().as_ref(), "harness.db"]));
        let mut db = Connection::open(&path).map_err(|e| e.to_string())?;
        db.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        db.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| e.to_string())?;
        db.busy_timeout(std::time::Duration::from_millis(5000))
            .map_err(|e| e.to_string())?;
        db.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| e.to_string())?;
        Self::migrate(&mut db).map_err(|e| e.to_string())?;
        self.db = Some(db);
        Ok(())
    }

    fn migrate(db: &mut Connection) -> rusqlite::Result<()> {
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, m) in MIGRATIONS.iter().enumerate().skip(version.max(0) as usize) {
            // Each migration + its version bump run in one transaction.
            let tx = db.transaction()?;
            m(&tx)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Close the handle (checkpoints WAL). Safe to call when already closed.
    pub fn close(&mut self) {
        if let Some(db) = self.db.take() {
            let _ = db.close();
        }
    }

    pub fn is_open(&self) -> bool {
        self.db.is_some()
    }

    /// Read a JSON-decoded scalar, or `None` if absent/unparseable.
    pub fn get_kv(&self, key: &str) -> Option<Value> {
        let db = self.db.as_ref()?;
        let raw: Option<String> = db
            .query_row("SELECT value FROM kv WHERE key = ?", params![key], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten();
        serde_json::from_str(&raw?).ok()
    }

    /// Upsert a JSON-encoded scalar.
    pub fn set_kv(&self, key: &str, value: &Value) -> Result<(), String> {
        let Some(db) = self.db.as_ref() else {
            return Ok(());
        };
        let now = chrono::Utc::now().timestamp_millis();
        db.execute(
            "INSERT INTO kv (key, value, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value.to_string(), now],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    /// Remove a kv entry (no-op if absent).
    pub fn delete_kv(&self, key: &str) -> Result<(), String> {
        let Some(db) = self.db.as_ref() else {
            return Ok(());
        };
        db.execute("DELETE FROM kv WHERE key = ?", params![key])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db_path(dir: &tempfile::TempDir) -> String {
        join(&[dir.path().to_string_lossy().as_ref(), "harness.db"])
    }

    #[test]
    fn retired_command_history_migrates_to_kv_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = db_path(&dir);
        {
            let old = Connection::open(&path).expect("open");
            old.execute_batch(
                "CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE TABLE command_history (id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, cwd TEXT, text TEXT NOT NULL, ts INTEGER NOT NULL, harness TEXT);
                 INSERT INTO kv (key, value, updated_at) VALUES ('window.bounds', '{\"x\":1}', 1);
                 PRAGMA user_version = 2;",
            )
            .expect("seed");
        }
        let mut store = PersistStore::new(Some(path.clone()));
        store.open().expect("open");
        assert_eq!(store.get_kv("window.bounds"), Some(json!({ "x": 1 })));
        store.close();
        let check = Connection::open(&path).expect("open");
        let n: i64 = check
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'command_history'",
                [],
                |r| r.get(0),
            )
            .expect("query");
        assert_eq!(n, 0);
        let v: i64 = check
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .expect("version");
        assert_eq!(v, 3);
    }

    #[test]
    fn kv_round_trip_and_closed_store_is_inert() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = PersistStore::new(Some(db_path(&dir)));
        assert!(!store.is_open());
        assert_eq!(store.get_kv("k"), None);
        store.set_kv("k", &json!(1)).expect("noop");
        store.open().expect("open");
        store.open().expect("idempotent");
        assert!(store.is_open());
        store
            .set_kv("layout", &json!({ "windows": [] }))
            .expect("set");
        store
            .set_kv("layout", &json!({ "windows": [1] }))
            .expect("upsert");
        assert_eq!(store.get_kv("layout"), Some(json!({ "windows": [1] })));
        store.delete_kv("layout").expect("delete");
        assert_eq!(store.get_kv("layout"), None);
        store.delete_kv("absent").expect("noop");
        store.close();
        store.close();
        assert!(!store.is_open());
    }
}
