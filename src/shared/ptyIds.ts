// Pure helpers (no Node imports): usable from both main and renderer.

export const GOD_ID = 'god';

export function ptyIdFor(key: string, agentId: string): string {
  return `pty-${key}-${agentId}`;
}

export function godPtyIdFor(key: string): string {
  return ptyIdFor(key, GOD_ID);
}

/** True for the legacy `pty-god` and any `pty-<8hex>-god`. */
export function isGodPtyId(id: string): boolean {
  return id === `pty-${GOD_ID}` || new RegExp(`^pty-[0-9a-f]{8}-${GOD_ID}$`).test(id);
}
