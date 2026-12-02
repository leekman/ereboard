/** Per-agent progress of a "restore team" run, so the floor can show who is being
 *  relaunched, who is back, and who failed (with why) instead of one opaque
 *  "restoring your team…" button. Pure: every function returns a NEW object so it
 *  can serve as a useSyncExternalStore snapshot. */

export type RestoreEntryStatus = 'running' | 'done' | 'already' | 'failed';

export interface RestoreEntry {
  id: string;
  name: string;
  status: RestoreEntryStatus;
  error?: string;
}

export interface RestoreProgress {
  entries: RestoreEntry[];
  /** True once every spawn has settled. */
  finished: boolean;
}

export function startProgress(agents: ReadonlyArray<{ id: string; name: string }>): RestoreProgress {
  return { entries: agents.map((a) => ({ id: a.id, name: a.name, status: 'running' })), finished: false };
}

export function markEntry(
  p: RestoreProgress, id: string, status: Exclude<RestoreEntryStatus, 'running'>, error?: string
): RestoreProgress {
  return {
    ...p,
    entries: p.entries.map((e) => (e.id === id ? { ...e, status, ...(error ? { error } : {}) } : e))
  };
}

export function finishProgress(p: RestoreProgress): RestoreProgress {
  return { ...p, finished: true };
}

export function progressCounts(p: RestoreProgress): { total: number; settled: number; failed: number } {
  const failed = p.entries.filter((e) => e.status === 'failed').length;
  const settled = p.entries.filter((e) => e.status !== 'running').length;
  return { total: p.entries.length, settled, failed };
}

/** Make a raw spawn error readable on a narrow card: drop the long absolute path
 *  of a missing cwd, keep the rest. */
export function shortRestoreError(error: string): string {
  const m = /^cwd does not exist: (.+)$/.exec(error.trim());
  if (m) {
    const parts = m[1].split(/[\\/]/).filter(Boolean);
    return `folder not found (…/${parts.slice(-2).join('/')})`;
  }
  return error.length > 140 ? `${error.slice(0, 137)}…` : error;
}
