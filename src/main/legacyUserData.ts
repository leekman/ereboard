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
 * only when the new folder does not exist yet — a later launch never re-copies
 * over Gaffer's own data. Chromium caches are skipped: they rebuild themselves.
 *
 * Caveat: secrets sealed with safeStorage (integration-secrets.json) are bound
 * to the old app name's keychain entry and will not decrypt; those integrations
 * need their secret entered again.
 */
import { app } from 'electron';
import { cpSync, existsSync, renameSync, rmSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';

const LEGACY_DIRS = ['munder-difflin', 'Munder Difflin'];
const SKIP = new Set([
  'Cache', 'Code Cache', 'GPUCache', 'DawnGraphiteCache', 'DawnWebGPUCache',
  'blob_storage', 'Shared Dictionary', 'SingletonLock', 'SingletonSocket', 'SingletonCookie'
]);

function migrate(): void {
  const target = app.getPath('userData');
  if (existsSync(target)) return;
  const appData = app.getPath('appData');
  for (const name of LEGACY_DIRS) {
    const source = join(appData, name);
    if (source === target || !existsSync(source)) continue;
    // Copy beside the target, then rename: a copy cut short must not leave a
    // half-filled Gaffer folder that the existsSync guard would then trust.
    const staging = `${target}.migrating`;
    try {
      rmSync(staging, { recursive: true, force: true });
      cpSync(source, staging, {
        recursive: true,
        filter: (src) => dirname(src) !== source || !SKIP.has(basename(src))
      });
      renameSync(staging, target);
      console.log(`[userData] migrated ${source} -> ${target}`);
    } catch (e) {
      console.error('[userData] migration failed:', e);
      rmSync(staging, { recursive: true, force: true });
    }
    return;
  }
}

migrate();
