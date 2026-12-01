/** The `agent/<slug>` branch an isolated agent works on, derived from its
 *  worktree folder name. Shared by the main process (which creates it) and the
 *  renderer (which checks it still exists before re-isolating an agent). */
export function agentBranchFor(wtPath: string): string {
  const base = wtPath.split(/[\\/]/).filter(Boolean).pop() ?? 'agent';
  const slug = base.toLowerCase().replace(/[^a-z0-9._-]+/g, '-').replace(/^-+|-+$/g, '') || 'agent';
  return `agent/${slug}`;
}
