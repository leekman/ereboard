/** Identité du PO (product owner) d'un étage : un agent permanent par repo. */

export const PO_ROLE = 'loremaster (product owner)';
export const PO_NAME = 'Loremaster';

function fnv1a32(input: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h >>> 0;
}

/** `po-<slug>-<h>` : slug = nom de base du repo, h = FNV-1a 32 bits du chemin absolu (6 hex). */
export function poAgentId(floorRepo: string): string {
  const parts = floorRepo.split(/[\\/]+/).filter(Boolean);
  const base = (parts[parts.length - 1] ?? '').toLowerCase();
  const slug = base.replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 24).replace(/-+$/g, '') || 'floor';
  const h = fnv1a32(floorRepo).toString(16).padStart(8, '0').slice(0, 6);
  return `po-${slug}-${h}`;
}
