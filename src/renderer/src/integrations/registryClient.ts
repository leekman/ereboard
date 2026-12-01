// Integrations registry client — the renderer's single doorway to the
// integrations registry + secret broker, through the preload bridge
// (window.cth.integrations*, the integrations:* IPC handlers in main).
//
// SECURITY INVARIANT: a secret value flows ONE WAY — from the form into save()'s
// setSecret call and onward to the encrypted store. It is NEVER read back.
// list() returns records with secretRef redacted to hasSecret:boolean.

import type { IntegrationRecord, IntegrationTemplate } from '@shared/integrations';

export type { IntegrationRecord, IntegrationTemplate } from '@shared/integrations';
export type { IntegrationKind, IntegrationAuthType } from '@shared/integrations';

/** The renderer-visible record: secretRef is redacted to a presence boolean.
 *  Matches main `integrations.listRecordsRedacted()`. */
export type IntegrationRecordView = Omit<IntegrationRecord, 'secretRef'> & { hasSecret: boolean };

/** Result of a §6 `integrations:test` probe. */
export interface TestResult {
  ok: boolean;
  status?: number;
  error?: string;
}

export interface IntegrationsClient {
  listTemplates(): Promise<IntegrationTemplate[]>;
  list(): Promise<IntegrationRecordView[]>;
  /** §6 upsert (metadata, no secret) + §6 setSecret when a new secret was typed. */
  save(record: IntegrationRecord, secret?: string): Promise<{ ok: boolean; error?: string }>;
  remove(id: string): Promise<{ ok: boolean }>;
  test(id: string): Promise<TestResult>;
}

export const integrationsClient: IntegrationsClient = {
  listTemplates: () => window.cth.integrationsTemplates(),
  list: () => window.cth.integrationsList(),
  save: async (record, secret) => {
    const up = await window.cth.integrationsUpsert(record);
    if (!up.ok) return { ok: false, error: up.error };
    if (secret && secret.length > 0) {
      const ss = await window.cth.integrationsSetSecret({ id: record.id, secret });
      if (!ss.ok) return { ok: false, error: ss.error };
    }
    return { ok: true };
  },
  remove: (id) => window.cth.integrationsRemove({ id }),
  test: (id) => window.cth.integrationsTest({ id })
};

// ───────────────────────── small UI helper ─────────────────────────

/** Best-effort slug from a label (server-side validateIntegrationRecord is authoritative). */
export function slugify(label: string): string {
  const base = label.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40).replace(/-+$/g, '');
  return base.length >= 2 ? base : `${base || 'api'}-x`;
}
