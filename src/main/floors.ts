import { existsSync } from 'node:fs';
import { canonicalPath } from './fs';

/**
 * Canonical repo root for a floor: `~` expanded, absolute, symlinks resolved,
 * no trailing slash, on-disk case restored (`realpathSync.native`, macOS is
 * case-insensitive). Subfolders and linked worktrees collapse to the main repo
 * root via `mainRoot`. Null when the folder does not exist.
 */
export async function normalizeFloorRepo(
  path: string,
  mainRoot: (p: string) => Promise<string | null>
): Promise<string | null> {
  const real = canonicalPath(path);
  if (!existsSync(real)) return null;
  const root = await mainRoot(real);
  return root ? canonicalPath(root) : real;
}

/** window (webContents id) <-> repo registry. One repo = at most one window. */
export class FloorRegistry {
  private byOwner = new Map<number, string>();

  bind(ownerId: number, repoRoot: string): { ok: true } | { ok: false; ownerId: number } {
    const other = this.ownerOf(repoRoot);
    if (other !== null && other !== ownerId) return { ok: false, ownerId: other };
    this.byOwner.delete(ownerId);
    this.byOwner.set(ownerId, repoRoot);
    return { ok: true };
  }

  unbind(ownerId: number): void {
    this.byOwner.delete(ownerId);
  }

  repoOf(ownerId: number): string | null {
    return this.byOwner.get(ownerId) ?? null;
  }

  ownerOf(repoRoot: string): number | null {
    for (const [id, repo] of this.byOwner) if (repo === repoRoot) return id;
    return null;
  }

  openRepos(): string[] {
    return [...this.byOwner.values()];
  }
}
