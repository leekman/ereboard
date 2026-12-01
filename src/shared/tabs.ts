export const TAB_BAR_HEIGHT = 36;
export const TAB_BAR_LEFT_INSET = 78;

export interface TabInfo { id: number; label: string; askCount: number; active: boolean }
export interface TabBarState { tabs: TabInfo[] }

/** Tab label for a floor: the repo folder name, or 'New floor' when none. */
export function tabLabel(repoRoot: string | null): string {
  if (!repoRoot) return 'New floor';
  const parts = repoRoot.split(/[\\/]+/).filter(Boolean);
  return parts[parts.length - 1] || 'New floor';
}

/** True when the point lies outside the bounds (right/bottom edges excluded from inside). */
export function isOutside(
  p: { x: number; y: number },
  b: { x: number; y: number; width: number; height: number }
): boolean {
  return p.x < b.x || p.y < b.y || p.x >= b.x + b.width || p.y >= b.y + b.height;
}
