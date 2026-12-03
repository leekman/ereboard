import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { PixelButton } from './PixelButton';
import { PoPlanViewer } from './PoPlanViewer';
import { resetTerminal } from './terminalPool';
import { floorRepo, useStore } from '@/store/store';
import { poAgentId } from '@/po/poAgent';
import { startPo } from '@/po/poSession';
import { poCardState } from '@/po/poCardState';
import type { PoPlan } from '@/bridge/cth';

export { poCardState } from '@/po/poCardState';

const POLL_MS = 5000;

type Pending = { kind: 'newTopic' } | { kind: 'send'; plan: PoPlan } | null;

export function PoCard() {
  const { t } = useTranslation();
  const godStatus = useStore((s) => s.godStatus);
  const leadName = useStore((s) => s.agents.find((a) => a.isGod)?.name) ?? t('po.leadFallback');
  const poId = floorRepo ? poAgentId(floorRepo) : null;
  const agent = useStore((s) => s.agents.find((a) => a.id === poId));
  const selectedId = useStore((s) => s.selectedId);
  const select = useStore((s) => s.select);

  // The hive is available once the lead (god) has clocked in.
  const hiveReady = godStatus === 'ready';
  const state = poCardState({ floorRepo, hiveReady, agent });

  const [open, setOpen] = useState(false);
  const [plans, setPlans] = useState<PoPlan[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<Pending>(null);
  const [viewer, setViewer] = useState<{ plan: PoPlan; which: 'spec' | 'plan' } | null>(null);

  const refresh = useCallback(async () => {
    if (!poId) return;
    try { setPlans(await window.cth.hivePoPlans(poId)); } catch { /* keep the last list */ }
  }, [poId]);

  useEffect(() => {
    if (!open || !poId) return;
    void refresh();
    const timer = setInterval(() => { void refresh(); }, POLL_MS);
    return () => clearInterval(timer);
  }, [open, poId, refresh]);

  if (!poId) return null;

  const start = async (fresh: boolean) => {
    setBusy(true);
    setError(null);
    try {
      if (fresh && agent?.ptyId) resetTerminal(agent.ptyId);
      const res = await startPo({ fresh });
      if (!res.ok) setError(t('po.startFailed', { error: res.error ?? 'unknown' }));
      else select(poId);
    } catch (e) {
      setError(t('po.startFailed', { error: e instanceof Error ? e.message : String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const send = async (plan: PoPlan) => {
    setBusy(true);
    setError(null);
    try {
      const res = await window.cth.hiveSendPlanHandoff(poId, plan.slug);
      if (!res.ok) setError(t('po.sendFailed', { error: res.error ?? 'unknown' }));
      await refresh();
    } catch (e) {
      setError(t('po.sendFailed', { error: e instanceof Error ? e.message : String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const unavailable = state === 'unavailable';
  const running = state === 'running';
  // Starting / sending need the hive; reaching a live PO terminal does not.
  const canAct = hiveReady && !busy;
  const fmt = (iso: string) => { const d = new Date(iso); return isNaN(d.getTime()) ? iso : d.toLocaleString(); };
  const link = (plan: PoPlan, which: 'spec' | 'plan') => {
    const has = which === 'spec' ? !!plan.specPath : !!plan.planPath;
    return (
      <PixelButton
        key={which} variant="ghost" size="sm" disabled={!has}
        title={has ? undefined : t('po.missingFile')}
        onClick={() => setViewer({ plan, which })}
      >{t(which === 'spec' ? 'po.spec' : 'po.plan')}</PixelButton>
    );
  };

  return (
    <div
      title={unavailable ? t('po.unavailable') : undefined}
      style={{
        flexShrink: 0, margin: '4px 0', padding: 8, display: 'flex', flexDirection: 'column', gap: 6,
        background: 'var(--cth-paper-100)', boxShadow: 'inset 0 0 0 1px var(--cth-ink-300)',
        opacity: unavailable ? 0.5 : 1
      }}
    >
      <div
        onClick={() => { if (running) select(poId); }}
        style={{ display: 'flex', alignItems: 'center', gap: 6, cursor: running ? 'pointer' : 'default',
          background: running && selectedId === poId ? 'var(--cth-paper-200)' : undefined }}
      >
        <span style={{
          fontFamily: 'var(--cth-font-display)', fontSize: 10, padding: '1px 5px',
          background: 'var(--cth-ink-900)', color: 'var(--cth-paper-100)'
        }}>{t('po.badge')}</span>
        <span style={{ flex: 1, minWidth: 0, fontSize: 12, color: 'var(--cth-ink-900)' }}>{t('po.title')}</span>
        <span style={{ fontSize: 11, color: 'var(--cth-ink-500)' }}>
          {unavailable ? '' : t(running ? 'po.running' : 'po.stopped')}
        </span>
      </div>

      {!unavailable && (
        <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
          {!running && (
            <PixelButton size="sm" disabled={!canAct} onClick={() => { void start(false); }}>
              {busy ? t('po.starting') : t('po.start')}
            </PixelButton>
          )}
          {running && (
            <PixelButton variant="secondary" size="sm" disabled={!canAct} onClick={() => setPending({ kind: 'newTopic' })}>
              {t('po.newTopic')}
            </PixelButton>
          )}
          <PixelButton variant="ghost" size="sm" onClick={() => setOpen((o) => !o)}>
            {open ? t('po.hideTopics') : t('po.showTopics')}
          </PixelButton>
        </div>
      )}

      {pending && (
        <div style={{ fontSize: 12, color: 'var(--cth-ink-900)', display: 'flex', flexDirection: 'column', gap: 4 }}>
          <span>
            {pending.kind === 'newTopic'
              ? t('po.newTopicConfirm')
              : (pending.plan.sentAt
                ? t('po.alreadySent', { date: fmt(pending.plan.sentAt) })
                : t('po.sendConfirm', { title: pending.plan.title, lead: leadName }))}
          </span>
          <div style={{ display: 'flex', gap: 4 }}>
            <PixelButton size="sm" disabled={!canAct} onClick={() => {
              const p = pending;
              setPending(null);
              if (p.kind === 'newTopic') void start(true); else void send(p.plan);
            }}>{pending.kind === 'send' ? t('po.send') : t('po.confirm')}</PixelButton>
            <PixelButton variant="ghost" size="sm" onClick={() => setPending(null)}>{t('po.cancel')}</PixelButton>
          </div>
        </div>
      )}

      {error && <div style={{ fontSize: 11, color: 'var(--cth-red-500, #b00020)' }}>{error}</div>}

      {open && !unavailable && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          {plans.length === 0 && <span style={{ fontSize: 11, color: 'var(--cth-ink-500)' }}>{t('po.noTopics')}</span>}
          {plans.map((p) => (
            <div key={p.slug} style={{ display: 'flex', flexDirection: 'column', gap: 2, borderTop: '1px solid var(--cth-ink-100)', paddingTop: 4 }}>
              <span style={{ fontSize: 12, color: 'var(--cth-ink-900)', overflow: 'hidden', textOverflow: 'ellipsis' }}>{p.title}</span>
              {p.sentAt && <span style={{ fontSize: 10, color: 'var(--cth-ink-500)' }}>{t('po.sentOn', { date: fmt(p.sentAt) })}</span>}
              <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
                {link(p, 'spec')}
                {link(p, 'plan')}
                <PixelButton
                  variant="secondary" size="sm" disabled={!p.planPath || !canAct}
                  title={p.planPath ? undefined : t('po.noPlanYet')}
                  onClick={() => setPending({ kind: 'send', plan: p })}
                >{t('po.sendPlan')}</PixelButton>
              </div>
            </div>
          ))}
        </div>
      )}

      {viewer && (
        <PoPlanViewer
          poId={poId} slug={viewer.plan.slug} which={viewer.which}
          title={viewer.plan.title} onClose={() => setViewer(null)}
        />
      )}
    </div>
  );
}
