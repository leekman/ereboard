import { createHash } from 'node:crypto';
import { canonicalPath } from './fs';

/** Canonical form of a hive home: tilde expanded, absolute, symlinks resolved when it exists, no trailing slash. */
export function normalizeHome(home: string): string {
  return canonicalPath(home);
}

/** Stable 8-hex key identifying a hive by its normalized home. */
export function harnessKey(home: string): string {
  return createHash('sha1').update(normalizeHome(home)).digest('hex').slice(0, 8);
}
