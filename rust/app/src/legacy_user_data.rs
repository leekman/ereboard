//! Port of `src/main/legacyUserData.ts`: one-time carry-over of the data folder from
//! the app's earlier names (`<appData>/Gaffer` → `<appData>/Ereboard`).
//!
//! API publique : [`migrate_legacy_user_data`] (`app_data`, `target`).
//!
//! L'original s'exécute à l'import (premier import de `index.ts`) ; ici l'orchestration
//! l'appelle au démarrage, avant tout accès à `userData`, par exemple avec
//! `dirs::data_dir()` et `platform::user_data_dir()`. Copie (l'ancien dossier reste),
//! seulement tant que la cible n'a pas de `config.json` ; les caches Chromium sont ignorés.

use crate::path_util::join;
use std::path::Path;

const LEGACY_DIRS: [&str; 2] = ["Gaffer", "gaffer"];
/// Top-level entries NOT carried over: caches and locks rebuild themselves.
const SKIP: [&str; 10] = [
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "blob_storage",
    "Shared Dictionary",
    "SingletonLock",
    "SingletonSocket",
    "SingletonCookie",
];
/// Written LAST: the marker for "this folder already holds Ereboard's data".
const MARKER: &str = "config.json";

/// `cpSync(src, dst, { recursive: true })`: files, folders and symlinks (copied as links).
fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, dst);
        #[cfg(not(unix))]
        {
            let _ = target;
            std::fs::copy(src, dst).map(|_| ())
        }
    } else if meta.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dst).map(|_| ())
    }
}

/// `rmSync(p, { recursive: true, force: true })`.
fn rm_force(p: &str) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// `migrateLegacyUserData`.
pub fn migrate_legacy_user_data(app_data: &str, target: &str) {
    if Path::new(&join(&[target, MARKER])).exists() {
        return;
    }
    for name in LEGACY_DIRS {
        let source = join(&[app_data, name]);
        if source == target || !Path::new(&join(&[source.as_str(), MARKER])).exists() {
            continue;
        }
        let run = || -> std::io::Result<()> {
            let mut entries: Vec<String> = std::fs::read_dir(&source)?
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|e| !SKIP.contains(&e.as_str()) && e != MARKER)
                .collect();
            entries.sort();
            // The copied database must not be paired with a stale WAL.
            for stale in ["harness.db-wal", "harness.db-shm"] {
                rm_force(&join(&[target, stale]))?;
            }
            entries.push(MARKER.into());
            for entry in entries {
                let dst = join(&[target, entry.as_str()]);
                rm_force(&dst)?;
                copy_recursive(
                    Path::new(&join(&[source.as_str(), entry.as_str()])),
                    Path::new(&dst),
                )?;
            }
            Ok(())
        };
        match run() {
            Ok(()) => log::info!("[userData] migrated {source} -> {target}"),
            // No marker was written (it goes last), so the next launch retries.
            Err(e) => log::error!("[userData] migration failed: {e}"),
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &str, body: &str) {
        std::fs::create_dir_all(crate::path_util::dirname(p)).expect("mkdir");
        std::fs::write(p, body).expect("write");
    }

    fn run(setup: impl FnOnce(&str, &str)) -> (tempfile::TempDir, String, String) {
        let d = tempfile::tempdir().expect("tempdir");
        let app_data = d.path().to_string_lossy().into_owned();
        let target = join(&[app_data.as_str(), "Ereboard"]);
        std::fs::create_dir_all(&target).expect("mkdir");
        setup(&app_data, &target);
        migrate_legacy_user_data(&app_data, &target);
        (d, app_data, target)
    }

    fn read(p: &str) -> String {
        std::fs::read_to_string(p).expect("read")
    }

    #[test]
    fn copies_the_legacy_folder_into_an_existing_user_data() {
        let (_d, app_data, target) = run(|app_data, target| {
            let src = join(&[app_data, "Gaffer"]);
            write(
                &join(&[src.as_str(), "config.json"]),
                "{\"onboardingComplete\":true}",
            );
            write(&join(&[src.as_str(), "harness.db"]), "OLD");
            write(&join(&[src.as_str(), "teams", "a.json"]), "team");
            write(&join(&[src.as_str(), "Cache", "x"]), "cache");
            write(&join(&[target, "harness.db"]), "FRESH");
            write(&join(&[target, "harness.db-wal"]), "wal");
            write(&join(&[target, "SingletonLock"]), "");
        });
        assert_eq!(
            read(&join(&[target.as_str(), "config.json"])),
            "{\"onboardingComplete\":true}"
        );
        assert_eq!(read(&join(&[target.as_str(), "harness.db"])), "OLD");
        assert_eq!(read(&join(&[target.as_str(), "teams", "a.json"])), "team");
        assert!(!Path::new(&join(&[target.as_str(), "harness.db-wal"])).exists());
        assert!(!Path::new(&join(&[target.as_str(), "Cache"])).exists());
        assert!(Path::new(&join(&[app_data.as_str(), "Gaffer", "config.json"])).exists());
    }

    #[test]
    fn never_touches_an_ereboard_folder_with_its_own_config() {
        let (_d, _a, target) = run(|app_data, target| {
            write(&join(&[app_data, "Gaffer", "config.json"]), "OLD");
            write(&join(&[target, "config.json"]), "MINE");
        });
        assert_eq!(read(&join(&[target.as_str(), "config.json"])), "MINE");
    }

    #[test]
    fn does_nothing_without_a_legacy_folder() {
        let (_d, _a, target) = run(|_, _| {});
        assert!(!Path::new(&join(&[target.as_str(), "config.json"])).exists());
    }
}
