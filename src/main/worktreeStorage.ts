/**
 * Disk usage of the agents' worktrees (`<harness>/worktrees/*`), for the
 * Storage settings tab: what each one weighs, and whether it is safe to remove.
 *
 * Nothing here runs in the background: a scan happens when the tab opens or on
 * "refresh", because measuring tens of GB takes seconds.
 */
import { spawn } from 'node:child_process';
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync, statSync } from 'node:fs';
import { readdir, lstat, rm } from 'node:fs/promises';
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path';

/** `unknown`: git could not tell (failed, timed out, or not a linked worktree) —
 *  treated as at risk, like `dirty`, never purged without confirmation. */
export type WorktreeState = 'safe' | 'unmerged' | 'dirty' | 'unknown' | 'active' | 'orphan';

export interface WorktreeEntry {
  path: string;
  name: string;
  /** Root of the repo this worktree belongs to; null for an orphan. */
  repo: string | null;
  branch: string | null;
  state: WorktreeState;
  /** Commits on HEAD missing from the closest base branch. */
  aheadCount: number;
  /** Modified or untracked entries, `node_modules` excluded. */
  dirtyCount: number;
  sizeBytes: number;
}

export interface HarnessEntry { home: string; name: string; sizeBytes: number; worktrees: WorktreeEntry[] }
export interface StorageScan { totalBytes: number; harnesses: HarnessEntry[] }

/** A hung git or du (network volume, stuck disk) must not freeze the tab. */
const GIT_TIMEOUT_MS = 30_000;
const DU_TIMEOUT_MS = 120_000;

function git(cwd: string, args: string[]): Promise<{ ok: boolean; stdout: string }> {
  return new Promise((done) => {
    let stdout = '';
    let child;
    try {
      child = spawn('git', args, {
        cwd, stdio: ['ignore', 'pipe', 'ignore'], timeout: GIT_TIMEOUT_MS,
        env: { ...process.env, GIT_OPTIONAL_LOCKS: '0' }
      });
    } catch { done({ ok: false, stdout: '' }); return; }
    child.stdout.on('data', (d: Buffer) => { stdout += d.toString('utf8'); });
    child.on('error', () => done({ ok: false, stdout }));
    child.on('close', (code) => done({ ok: code === 0, stdout }));
  });
}

function real(p: string): string {
  try { return realpathSync(p); } catch { return resolve(p); }
}

/** True when `child` is `parent` or lies inside it. */
export function isInside(child: string, parent: string): boolean {
  const rel = relative(real(parent), real(child));
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

function isDir(p: string): boolean {
  try { return statSync(p).isDirectory(); } catch { return false; }
}

/** A harness holds its hive or its rosters; anything else under the parent is the user's. */
function looksLikeHarness(p: string): boolean {
  return isDir(join(p, 'hive')) || isDir(join(p, 'rosters')) || existsSync(join(p, 'roster.json'));
}

/** Harness folders: sub-folders of `parent` plus the mapped homes, deduped, harnesses only. */
export function harnessHomes(parent: string, repoHarnesses: Record<string, string>): string[] {
  const out = new Set<string>();
  try {
    for (const e of readdirSync(parent, { withFileTypes: true })) {
      if (e.isDirectory()) out.add(join(parent, e.name));
    }
  } catch { /* no parent folder yet */ }
  for (const h of Object.values(repoHarnesses ?? {})) {
    if (typeof h === 'string' && isDir(h)) out.add(resolve(h));
  }
  return [...out].filter((p) => isDir(p) && looksLikeHarness(p)).sort();
}

/** Size on disk, via `du -sk`; a recursive lstat walk if `du` is unavailable. */
export async function dirSizeBytes(p: string): Promise<number> {
  const du = await new Promise<number | null>((done) => {
    let out = '';
    let child;
    try { child = spawn('du', ['-sk', p], { stdio: ['ignore', 'pipe', 'ignore'], timeout: DU_TIMEOUT_MS }); }
    catch { done(null); return; }
    child.stdout.on('data', (d: Buffer) => { out += d.toString('utf8'); });
    child.on('error', () => done(null));
    // du exits 1 on an unreadable sub-entry but still prints the total.
    child.on('close', (_code, signal) => {
      if (signal) { done(0); return; } // timed out: unknown size, not a reason to walk it again
      const kb = parseInt(out.trim().split(/\s+/)[0] ?? '', 10);
      done(Number.isFinite(kb) ? kb * 1024 : null);
    });
  });
  if (du !== null) return du;
  const walk = async (d: string): Promise<number> => {
    let total = 0;
    let entries;
    try { entries = await readdir(d, { withFileTypes: true }); } catch { return 0; }
    for (const e of entries) {
      const f = join(d, e.name);
      if (e.isDirectory()) total += await walk(f);
      else { try { total += (await lstat(f)).size; } catch { /* vanished */ } }
    }
    return total;
  };
  return walk(p);
}

/** What a worktree's `.git` says: its repo root, a link whose target is gone
 *  (the only true orphan), or anything else (no `.git`, a full clone…). */
function repoOf(wtPath: string): { repo: string } | 'gone' | 'other' {
  const dotGit = join(wtPath, '.git');
  try {
    if (!lstatSync(dotGit).isFile()) return 'other';
    const m = /^gitdir:\s*(.+)\s*$/m.exec(readFileSync(dotGit, 'utf8'));
    if (!m) return 'other';
    const gitdir = resolve(wtPath, m[1].trim());
    if (!existsSync(gitdir)) return 'gone';
    // <repo>/.git/worktrees/<name>
    const common = dirname(dirname(gitdir));
    if (basename(common) !== '.git') return 'other';
    return { repo: real(dirname(common)) };
  } catch { return 'other'; }
}

function touchesNodeModules(porcelainLine: string): boolean {
  const p = porcelainLine.slice(3).replace(/^"|"$/g, '');
  return p.split(/ -> /).some((x) => x.split('/').includes('node_modules'));
}

async function baseBranches(wtPath: string, repo: string): Promise<string[]> {
  const out: string[] = [];
  const origin = await git(wtPath, ['rev-parse', '--abbrev-ref', 'origin/HEAD']);
  if (origin.ok && origin.stdout.trim() && origin.stdout.trim() !== 'origin/HEAD') out.push(origin.stdout.trim());
  for (const b of ['main', 'master']) {
    if ((await git(wtPath, ['rev-parse', '--verify', '--quiet', `refs/heads/${b}`])).ok) out.push(b);
  }
  const cur = await git(repo, ['rev-parse', '--abbrev-ref', 'HEAD']);
  const c = cur.stdout.trim();
  if (cur.ok && c && c !== 'HEAD') out.push(c);
  return [...new Set(out)];
}

/** State of one worktree; precedence active > orphan > unknown > dirty > unmerged > safe.
 *  Any doubt lands on an at-risk state: only a provably dead link is an orphan. */
export async function classifyWorktree(
  wtPath: string, liveCwds: string[]
): Promise<Omit<WorktreeEntry, 'sizeBytes'>> {
  const base = { path: wtPath, name: basename(wtPath), repo: null as string | null, branch: null as string | null, aheadCount: 0, dirtyCount: 0 };
  if (liveCwds.some((c) => isInside(c, wtPath))) return { ...base, state: 'active' };
  const link = repoOf(wtPath);
  if (link === 'gone') return { ...base, state: 'orphan' };
  if (link === 'other') return { ...base, state: 'unknown' };
  const repo = link.repo;
  const br = await git(wtPath, ['rev-parse', '--abbrev-ref', 'HEAD']);
  if (!br.ok) return { ...base, repo, state: 'unknown' };
  const branch = br.stdout.trim() === 'HEAD' ? null : br.stdout.trim();
  const entry = { ...base, repo, branch };

  const status = await git(wtPath, ['status', '--porcelain']);
  if (!status.ok) return { ...entry, state: 'unknown' };
  const lines = status.stdout.split('\n').filter((l) => l.trim() && !touchesNodeModules(l));
  if (lines.length > 0) {
    // Dirty: now count every untracked file (one line per folder above), since
    // that count is what a removal loses. Only paid for dirty worktrees.
    const all = await git(wtPath, ['status', '--porcelain', '--untracked-files=all']);
    const files = all.ok ? all.stdout.split('\n').filter((l) => l.trim() && !touchesNodeModules(l)).length : lines.length;
    return { ...entry, state: 'dirty', dirtyCount: Math.max(files, lines.length) };
  }

  let ahead = Infinity;
  for (const b of await baseBranches(wtPath, repo)) {
    if ((await git(wtPath, ['merge-base', '--is-ancestor', 'HEAD', b])).ok) return { ...entry, state: 'safe' };
    const n = parseInt((await git(wtPath, ['rev-list', '--count', `${b}..HEAD`])).stdout.trim(), 10);
    if (Number.isFinite(n)) ahead = Math.min(ahead, n);
  }
  return { ...entry, state: 'unmerged', aheadCount: Number.isFinite(ahead) ? ahead : 0 };
}

async function mapLimit<T, R>(items: T[], limit: number, fn: (t: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  const run = async () => { while (next < items.length) { const i = next++; out[i] = await fn(items[i]); } };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, run));
  return out;
}

export async function scanStorage(homes: string[], liveCwds: string[]): Promise<StorageScan> {
  const harnesses: HarnessEntry[] = [];
  for (const home of homes) {
    const root = join(home, 'worktrees');
    let dirs: string[] = [];
    try {
      dirs = readdirSync(root, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => join(root, e.name));
    } catch { /* no worktrees folder */ }
    const worktrees = await mapLimit(dirs, 4, async (p) => ({
      ...(await classifyWorktree(p, liveCwds)),
      sizeBytes: await dirSizeBytes(p)
    }));
    worktrees.sort((a, b) => b.sizeBytes - a.sizeBytes);
    // The worktrees are already measured: only the rest of the home is walked.
    let rest = 0;
    try {
      for (const e of readdirSync(home)) {
        if (e !== 'worktrees') rest += await dirSizeBytes(join(home, e));
      }
    } catch { /* unreadable home: its worktrees still count */ }
    const sizeBytes = rest + worktrees.reduce((s, w) => s + w.sizeBytes, 0);
    harnesses.push({ home, name: basename(home), sizeBytes, worktrees });
  }
  harnesses.sort((a, b) => b.sizeBytes - a.sizeBytes);
  return { totalBytes: harnesses.reduce((s, h) => s + h.sizeBytes, 0), harnesses };
}

export interface RemoveResult {
  removed: string[];
  refused: Array<{ path: string; reason: 'active' | 'needs-confirmation' | 'outside-harness' | 'failed' }>;
}

/** A direct child of some `<home>/worktrees`: the only paths this module may delete. */
function underWorktrees(p: string, homes: string[]): boolean {
  const parent = real(dirname(resolve(p)));
  return homes.some((h) => real(join(h, 'worktrees')) === parent) && basename(p) !== '';
}

/**
 * Remove worktrees, re-checking each one's state first (the renderer's view may
 * be stale). `dirty` and `unmerged` need the path in `confirmed`; `active` never
 * goes. Branches are kept: `git worktree remove` leaves them in the repo.
 */
export async function removeWorktrees(
  paths: string[],
  opts: { homes: string[]; confirmed: string[]; liveCwds: string[] | (() => string[]) }
): Promise<RemoveResult> {
  // Re-read before each entry: a long purge must still see an agent started meanwhile.
  const live = typeof opts.liveCwds === 'function' ? opts.liveCwds : () => opts.liveCwds as string[];
  const result: RemoveResult = { removed: [], refused: [] };
  const confirmed = new Set(opts.confirmed.map((p) => resolve(p)));
  for (const p of paths) {
    if (!underWorktrees(p, opts.homes) || !isDir(p)) {
      result.refused.push({ path: p, reason: 'outside-harness' });
      continue;
    }
    const e = await classifyWorktree(p, live());
    if (e.state === 'active') { result.refused.push({ path: p, reason: 'active' }); continue; }
    if ((e.state === 'dirty' || e.state === 'unmerged' || e.state === 'unknown') && !confirmed.has(resolve(p))) {
      result.refused.push({ path: p, reason: 'needs-confirmation' });
      continue;
    }
    if (e.repo) await git(e.repo, ['worktree', 'remove', '--force', '--force', p]);
    if (existsSync(p)) { try { await rm(p, { recursive: true, force: true }); } catch { /* reported below */ } }
    if (e.repo) {
      // A locked entry survives `prune`: unlock it so a folder removed by rm
      // doesn't leave its branch "checked out" by a worktree that no longer exists.
      await git(e.repo, ['worktree', 'unlock', p]);
      await git(e.repo, ['worktree', 'prune']);
    }
    if (existsSync(p)) result.refused.push({ path: p, reason: 'failed' });
    else result.removed.push(p);
  }
  return result;
}

/** Ignored files other than `node_modules` (a symlink the app re-creates). */
async function holdsIgnoredFiles(wtPath: string): Promise<boolean> {
  const r = await git(wtPath, ['status', '--porcelain', '--ignored', '--untracked-files=normal']);
  if (!r.ok) return true; // can't tell: keep it
  return r.stdout.split('\n').some((l) => l.startsWith('!! ') && !touchesNodeModules(l));
}

/**
 * The startup purge (Settings → Storage, opt-in): scan, then remove what is
 * `safe` or `orphan` — never anything needing confirmation. `removeWorktrees`
 * re-checks each one, so an agent started meanwhile is still spared.
 */
export async function autoPurge(
  homes: string[], liveCwds: () => string[]
): Promise<{ removed: string[]; freedBytes: number }> {
  const scan = await scanStorage(homes, liveCwds());
  const candidates = scan.harnesses.flatMap((h) => h.worktrees)
    .filter((w) => w.state === 'safe' || w.state === 'orphan');
  // Unattended, so stricter than the button: a worktree holding ignored files
  // (a hand-made .env, a local database, a venv) is left for the user to decide.
  const targets: WorktreeEntry[] = [];
  for (const w of candidates) {
    if (w.state === 'safe' && await holdsIgnoredFiles(w.path)) continue;
    targets.push(w);
  }
  const r = await removeWorktrees(targets.map((w) => w.path), { homes, confirmed: [], liveCwds });
  const gone = new Set(r.removed);
  const freedBytes = targets.filter((w) => gone.has(w.path)).reduce((s, w) => s + w.sizeBytes, 0);
  return { removed: r.removed, freedBytes };
}
