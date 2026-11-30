/**
 * Agent ids repeat across hives (every hive has a `god`), so app-global stores
 * (config, SQLite, telemetry) key an agent by `${hiveKey}:${agentId}`.
 * Pure — no Electron imports, unit-tested in test/agent-keys.test.cjs.
 */

/** The app-global key of an agent: `<8-hex hive key>:<agent id>`. */
export function qualify(key: string, agentId: string): string {
  return `${key}:${agentId}`;
}

/**
 * Qualify every legacy (colon-less) entry with `legacyKey`; entries already
 * qualified are kept. Sorted, de-duplicated, idempotent. Agent ids never
 * contain `:`, which is what tells the two forms apart.
 */
export function migratePausedAgents(list: string[], legacyKey: string): string[] {
  const out = new Set<string>();
  for (const entry of list) {
    if (typeof entry !== 'string' || !entry) continue;
    out.add(entry.includes(':') ? entry : qualify(legacyKey, entry));
  }
  return Array.from(out).sort();
}

/** The bare agent ids of hive `key` found in the qualified list. */
export function pausedAgentsOfHive(key: string, list: readonly string[]): string[] {
  const prefix = `${key}:`;
  return list.filter((e) => e.startsWith(prefix)).map((e) => e.slice(prefix.length));
}

/** The list after setting/clearing the pause of one hive's agent. Sorted. */
export function withAutoDeliveryPaused(key: string, agentId: string, paused: boolean, list: readonly string[]): string[] {
  const set = new Set(list);
  if (paused) set.add(qualify(key, agentId)); else set.delete(qualify(key, agentId));
  return Array.from(set).sort();
}

/** The list after a hive changed key (its folder moved): every `oldKey:` entry
 *  becomes `newKey:`, the other hives' entries are kept. Sorted, de-duplicated. */
export function rekeyPausedAgents(list: readonly string[], oldKey: string, newKey: string): string[] {
  const prefix = `${oldKey}:`;
  const out = new Set<string>();
  for (const e of list) out.add(e.startsWith(prefix) ? qualify(newKey, e.slice(prefix.length)) : e);
  return Array.from(out).sort();
}

/** Split an app-global agent key back into its parts. A bare id (a legacy,
 *  hive-less telemetry entry) has no `key`. */
export function unqualify(k: string): { key?: string; agentId: string } {
  const i = k.indexOf(':');
  return i < 0 ? { agentId: k } : { key: k.slice(0, i), agentId: k.slice(i + 1) };
}
