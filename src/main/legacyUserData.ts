/**
 * One-time carry-over of the data folder from the Munder Difflin days.
 *
 * Electron derives userData from the app name, so renaming the app to Gaffer
 * moved it from `<appData>/munder-difflin` (dev) or `<appData>/Munder Difflin`
 * (packaged) to `<appData>/Gaffer`. Without this, the first launch after the
 * rename would look like a fresh install: no config, no teams, no rosters.
 *
 * Runs at import time and MUST be the first import of src/main/index.ts, so the
 * copy lands before any module opens a file under userData. It COPIES (the old
 * folder stays as a backup and stays usable by an installed Munder Difflin), and
 * only while Gaffer has no config.json yet — a later launch never re-copies over
 * Gaffer's own data. Chromium caches are skipped: they rebuild themselves.
 *
 * Caveat: secrets sealed with safeStorage (integration-secrets.json) are bound
 * to the old app name's keychain entry and will not decrypt; those integrations
 * need their secret entered again.
 */
import { app } from 'electron';
import { cpSync, existsSync, readdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';

const LEGACY_DIRS = ['munder-difflin', 'Munder Difflin'];
/** Top-level entries NOT carried over: Chromium caches and locks rebuild
 *  themselves, and copying a live lock would be wrong anyway. */
const SKIP = new Set([
  'Cache', 'Code Cache', 'GPUCache', 'DawnGraphiteCache', 'DawnWebGPUCache',
  'blob_storage', 'Shared Dictionary', 'SingletonLock', 'SingletonSocket', 'SingletonCookie'
]);
/** Written LAST, and the marker for "this folder already holds Gaffer's data".
 *  The folder itself is no marker: Chromium creates userData before this
 *  module runs, so it always exists by then. */
const MARKER = 'config.json';

function migrate(): void {
  const target = app.getPath('userData');
  if (existsSync(join(target, MARKER))) return;
  const appData = app.getPath('appData');
  for (const name of LEGACY_DIRS) {
    const source = join(appData, name);
    if (source === target || !existsSync(join(source, MARKER))) continue;
    try {
      const entries = readdirSync(source).filter((e) => !SKIP.has(e) && e !== MARKER);
      // A fresh launch may already have created an empty harness.db (+ WAL
      // files) here; the copied database must not be paired with a stale WAL.
      for (const stale of ['harness.db-wal', 'harness.db-shm']) {
        rmSync(join(target, stale), { force: true });
      }
      for (const entry of [...entries, MARKER]) {
        const dst = join(target, entry);
        rmSync(dst, { recursive: true, force: true });
        cpSync(join(source, entry), dst, { recursive: true });
      }
      console.log(`[userData] migrated ${source} -> ${target}`);
    } catch (e) {
      // No marker was written (it goes last), so the next launch retries.
      console.error('[userData] migration failed:', e);
    }
    return;
  }
}

migrate();
