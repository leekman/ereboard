/** État de la carte PO : indisponible (pas de repo / hive pas prête), arrêtée, ou en cours. */
export type PoCardState = 'unavailable' | 'stopped' | 'running';

export function poCardState(input: {
  floorRepo: string | null;
  hiveReady: boolean;
  agent?: { ptyId?: string };
}): PoCardState {
  if (input.floorRepo === null || !input.hiveReady) return 'unavailable';
  return input.agent?.ptyId ? 'running' : 'stopped';
}
