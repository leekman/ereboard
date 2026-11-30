import { createHash } from 'node:crypto';
import { existsSync, realpathSync } from 'node:fs';
import { resolve } from 'node:path';
import { expandTilde } from './fs';

/** Canonical form of a hive home: tilde expanded, absolute, symlinks resolved when it exists, no trailing slash. */
export function normalizeHome(home: string): string {
  const abs = resolve(expandTilde(home));
  if (existsSync(abs)) {
    try {
      return realpathSync.native(abs);
    } catch {
      /* fall through */
    }
  }
  return abs;
}

/** Stable 8-hex key identifying a hive by its normalized home. */
export function harnessKey(home: string): string {
  return createHash('sha1').update(normalizeHome(home)).digest('hex').slice(0, 8);
}
