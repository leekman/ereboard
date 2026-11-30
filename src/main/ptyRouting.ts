/**
 * Multi-window PTY routing rules, kept pure for tests.
 *
 * Each floor owns its terminals: output goes only to the owning window and a
 * floor close kills them. A hive's god agent is the exception — one PTY seen by
 * every floor of THAT hive — so it is SHARED: no owner, output broadcast to the
 * floors of its hive (never another hive's), never killed by a floor close
 * (only when its hive's runtime stops).
 */
import { isGodPtyId } from '../shared/ptyIds';

/** The legacy god PTY id (renderer: `pty-${GOD_ID}`). Hive-qualified ids
 *  (`pty-<key>-god`) are recognised by `isGodPtyId`. */
export const GOD_PTY_ID = 'pty-god';

export function isSharedPtySpawn(opts: { id: string; hive?: { isGod?: boolean } | null }): boolean {
  return isGodPtyId(opts.id) || opts.hive?.isGod === true;
}

export interface RoutableSession<W> {
  owner: W | null;
  shared?: boolean;
}

/** Windows a session's `pty:data` / `pty:exit` go to. For a shared session
 *  `all` must list the floors of the PTY's own hive only — and nothing else:
 *  with no floor of its hive left, a shared PTY reaches no window (the primary
 *  fallback may show another hive). */
export function ptyOutputTargets<W>(s: RoutableSession<W>, fallback: W | null, all: () => W[]): W[] {
  if (s.shared) return all();
  const wc = s.owner ?? fallback;
  return wc ? [wc] : [];
}

/** Whether a window owns a session (close-confirmation count + floor-close kill). */
export function ptyOwnedBy<W>(s: RoutableSession<W>, wc: W): boolean {
  return !s.shared && s.owner === wc;
}
