/** What the Storage tab shows: each harness, its worktrees and their state. */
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

export interface RemoveResult {
  removed: string[];
  refused: Array<{ path: string; reason: 'active' | 'needs-confirmation' | 'outside-harness' | 'failed' }>;
}
