/**
 * État de la carte PO : en cours (un terminal vivant reste joignable même si la hive n'est
 * plus prête), indisponible (pas de repo / hive pas prête), ou arrêtée.
 */
export type PoCardState = 'unavailable' | 'stopped' | 'running';

export function poCardState(input: {
  floorRepo: string | null;
  hiveReady: boolean;
  agent?: { ptyId?: string };
}): PoCardState {
  if (input.agent?.ptyId) return 'running';
  if (input.floorRepo === null || !input.hiveReady) return 'unavailable';
  return 'stopped';
}
