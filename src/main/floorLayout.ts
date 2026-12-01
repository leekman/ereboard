import { isAbsolute } from 'node:path';

/** Persisted tab layout: which repos live in which host window, and which one is primary. */
export interface FloorLayout {
  windows: { repos: string[]; active: number }[];
  primary: { window: number; tab: number } | null;
}

export interface HostSnapshot {
  repos: (string | null)[];
  activeIndex: number;
  hasPrimary: boolean;
  primaryIndex: number;
}

const EMPTY: FloorLayout = { windows: [], primary: null };

function clamp(n: number, len: number): number {
  return Math.max(0, Math.min(n, Math.max(0, len - 1)));
}

export function serializeLayout(hosts: HostSnapshot[]): FloorLayout {
  const ordered = [...hosts.filter((h) => h.hasPrimary), ...hosts.filter((h) => !h.hasPrimary)];
  const windows: FloorLayout['windows'] = [];
  let primary: FloorLayout['primary'] = null;
  for (const h of ordered) {
    const repos: string[] = [];
    let active = 0;
    let primaryTab = -1;
    h.repos.forEach((r, i) => {
      if (r === null || r === undefined) return;
      if (i === h.activeIndex) active = repos.length;
      if (h.hasPrimary && i === h.primaryIndex) primaryTab = repos.length;
      repos.push(r);
    });
    if (repos.length === 0) continue;
    if (h.hasPrimary && primaryTab >= 0 && primary === null) {
      primary = { window: windows.length, tab: primaryTab };
    }
    windows.push({ repos, active: clamp(active, repos.length) });
  }
  return { windows, primary };
}

/**
 * Pure validator for an untrusted layout (config patch / disk). Returns a clean
 * layout (absolute repos only, `active` clamped) or null when malformed.
 */
export function parseLayout(raw: unknown): FloorLayout | null {
  if (!raw || typeof raw !== 'object') return null;
  const { windows, primary } = raw as { windows?: unknown; primary?: unknown };
  if (!Array.isArray(windows)) return null;
  const out: FloorLayout['windows'] = [];
  for (const w of windows) {
    if (!w || typeof w !== 'object') return null;
    const { repos, active } = w as { repos?: unknown; active?: unknown };
    if (!Array.isArray(repos) || !repos.every((r) => typeof r === 'string' && isAbsolute(r))) return null;
    if (!Number.isInteger(active)) return null;
    out.push({ repos: repos as string[], active: clamp(active as number, repos.length) });
  }
  let p: FloorLayout['primary'] = null;
  if (primary !== null && primary !== undefined) {
    if (typeof primary !== 'object') return null;
    const { window: pw, tab } = primary as { window?: unknown; tab?: unknown };
    if (!Number.isInteger(pw) || !Number.isInteger(tab)) return null;
    const win = out[pw as number];
    if (!win || (tab as number) < 0 || (tab as number) >= win.repos.length) return null;
    p = { window: pw as number, tab: tab as number };
  }
  return { windows: out, primary: p };
}

export function planRestore(
  layout: unknown,
  openFloors: string[],
  exists: (p: string) => boolean
): FloorLayout {
  const seen = new Set<string>();
  const take = (r: string): boolean => {
    if (seen.has(r) || !exists(r)) return false;
    seen.add(r);
    return true;
  };
  const parsed = parseLayout(layout);
  if (!parsed) {
    const repos = openFloors.filter(take);
    if (repos.length === 0) return { ...EMPTY };
    return {
      windows: repos.map((r) => ({ repos: [r], active: 0 })),
      primary: { window: 0, tab: 0 },
    };
  }
  const windows: FloorLayout['windows'] = [];
  let primary: FloorLayout['primary'] = null;
  parsed.windows.forEach((w, wi) => {
    const repos: string[] = [];
    let active = 0;
    let primaryTab = -1;
    w.repos.forEach((r, ti) => {
      if (!take(r)) return;
      if (ti === w.active) active = repos.length;
      if (parsed.primary && parsed.primary.window === wi && parsed.primary.tab === ti) primaryTab = repos.length;
      repos.push(r);
    });
    if (repos.length === 0) return;
    if (primaryTab >= 0) primary = { window: windows.length, tab: primaryTab };
    windows.push({ repos, active: clamp(active, repos.length) });
  });
  for (const r of openFloors) if (take(r)) windows.push({ repos: [r], active: 0 });
  if (windows.length === 0) return { ...EMPTY };
  return { windows, primary: primary ?? { window: 0, tab: 0 } };
}
