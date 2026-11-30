import { ptyIdFor } from '@shared/ptyIds';

let cachedKey: string | null | undefined;

/** Clé du hive de cet étage, lue une fois (null tant que l'étage n'est lié à aucun hive). */
export function floorHiveKey(): string | null {
  if (cachedKey) return cachedKey;
  let key: string | null = null;
  try { key = window.cth?.hiveKeySync?.() ?? null; } catch { key = null; }
  cachedKey = key;
  return key;
}

/** Id PTY d'un agent, qualifié par le hive de l'étage ; null si l'étage n'a pas de hive. */
export function floorPtyId(agentId: string): string | null {
  const key = floorHiveKey();
  return key ? ptyIdFor(key, agentId) : null;
}
