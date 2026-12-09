import { useCallback, useEffect, useState, type CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';
import { PixelButton } from './PixelButton';
import { formatBytes } from '@shared/formatBytes';
import type { HarnessConfig } from '@/store/config';

/** Settings → Storage: the weight of every harness and of its agents' worktrees,
 *  with a purge of the safe ones and a confirmed removal of the others. Sizes
 *  are measured when the tab opens or on refresh, never in the background. */

type Scan = Awaited<ReturnType<Window['cth']['storageScan']>>;
type ScanOk = Exclude<Scan, { error: string }>;
type Entry = ScanOk['harnesses'][number]['worktrees'][number];
type State = Entry['state'];

const STATE_COLOR: Record<State, string> = {
  safe: 'var(--cth-ink-500)',
  orphan: 'var(--cth-ink-500)',
  unmerged: 'var(--cth-coral)',
  dirty: 'var(--cth-danger)',
  unknown: 'var(--cth-danger)',
  active: 'var(--cth-sky-700)'
};

const head: CSSProperties = {
  fontFamily: 'var(--cth-font-display)', fontSize: 11, lineHeight: '16px', color: 'var(--cth-ink-500)'
};
const small: CSSProperties = { fontSize: 12, lineHeight: '16px', color: 'var(--cth-ink-500)' };

const purgeable = (e: Entry) => e.state === 'safe' || e.state === 'orphan';

export function StorageSettings({ config }: { config: HarnessConfig }) {
  const { t } = useTranslation();
  const [scan, setScan] = useState<ScanOk | null>(null);
  const [error, setError] = useState('');
  /** A scan is running (it re-measures everything: only on open and on refresh). */
  const [busy, setBusy] = useState(false);
  /** Rows whose removal is in flight; the others stay usable meanwhile. */
  const [removing, setRemoving] = useState<ReadonlySet<string>>(new Set());
  const [note, setNote] = useState('');
  /** The at-risk row whose delete button currently reads "confirm". */
  const [arming, setArming] = useState<string | null>(null);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [autoOn, setAutoOn] = useState(config.autoPurgeWorktrees === true);
  const [lastAuto, setLastAuto] = useState<{ count: number; freedBytes: number } | null>(null);

  useEffect(() => { setAutoOn(config.autoPurgeWorktrees === true); }, [config.autoPurgeWorktrees]);
  useEffect(() => {
    void window.cth.storageLastAutoPurge().then(setLastAuto).catch(() => { /* none this session */ });
  }, []);
  const toggleAuto = async () => {
    const next = !autoOn;
    setAutoOn(next);
    try { await window.cth.updateConfig({ autoPurgeWorktrees: next }); }
    catch { setAutoOn(!next); }
  };

  const load = useCallback(async () => {
    setBusy(true);
    setError('');
    setArming(null);
    try {
      const r = await window.cth.storageScan();
      if ('error' in r) setError(r.error);
      else setScan(r);
    } finally { setBusy(false); }
  }, []);

  useEffect(() => { void load(); }, [load]);

  /** Drop removed rows from the scan already shown: no full re-scan after a removal. */
  const dropRows = (gone: ReadonlySet<string>) => setScan((s) => {
    if (!s) return s;
    const harnesses = s.harnesses.map((h) => {
      const freed = h.worktrees.filter((w) => gone.has(w.path)).reduce((n, w) => n + w.sizeBytes, 0);
      return { ...h, sizeBytes: h.sizeBytes - freed, worktrees: h.worktrees.filter((w) => !gone.has(w.path)) };
    });
    return { ...s, harnesses, totalBytes: harnesses.reduce((n, h) => n + h.sizeBytes, 0) };
  });

  const remove = async (paths: string[], confirmed: string[]) => {
    setArming(null);
    setRemoving((cur) => new Set([...cur, ...paths]));
    try {
      const r = await window.cth.storageRemove(paths, confirmed);
      if ('error' in r) { setNote(r.error); return; }
      dropRows(new Set(r.removed));
      const reasons = r.refused.map((x) => `${x.path.split(/[\\/]/).pop()}: ${t(`settings.storage.refused.${
        x.reason === 'needs-confirmation' ? 'needsConfirmation' : x.reason === 'outside-harness' ? 'outsideHarness' : x.reason}`)}`);
      setNote([t('settings.storage.result', { removed: r.removed.length, refused: r.refused.length }), ...reasons].join(' · '));
    } finally {
      setRemoving((cur) => new Set([...cur].filter((p) => !paths.includes(p))));
    }
  };

  const all = scan?.harnesses.flatMap((h) => h.worktrees) ?? [];
  const safe = all.filter((e) => purgeable(e) && !removing.has(e.path));
  const safeBytes = safe.reduce((s, e) => s + e.sizeBytes, 0);

  const lossText = (e: Entry) => {
    if (e.state === 'dirty') return t('settings.storage.lossDirty', { count: e.dirtyCount });
    if (e.state === 'unknown') return t('settings.storage.lossUnknown');
    // A detached HEAD: once the worktree goes, nothing references these commits.
    if (!e.branch) return t('settings.storage.lossDetached', { count: e.aheadCount });
    return t('settings.storage.lossUnmerged', { count: e.aheadCount, branch: e.branch });
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <div>
        <div style={{ ...head, marginBottom: 4 }}>{t('settings.storage.title')}</div>
        <div style={small}>{t('settings.storage.intro')}</div>
      </div>

      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
        <span style={{ fontSize: 13, color: 'var(--cth-ink-900)' }}>
          <strong>{t('settings.storage.totalSize', { size: scan ? formatBytes(scan.totalBytes) : '…' })}</strong>
        </span>
        <span style={{ flex: 1 }} />
        <PixelButton variant="secondary" size="sm" disabled={busy} onClick={() => { void load(); }}>
          {t('settings.storage.refresh')}
        </PixelButton>
        <PixelButton variant="primary" size="sm" disabled={busy || safe.length === 0}
          onClick={() => { void remove(safe.map((e) => e.path), []); }}>
          {safe.length === 0
            ? t('settings.storage.nothingToPurge')
            : t('settings.storage.purgeSafe', { count: safe.length, size: formatBytes(safeBytes) })}
        </PixelButton>
      </div>

      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
          <span style={{ fontSize: 13, lineHeight: '20px', color: 'var(--cth-ink-900)' }}>{t('settings.storage.autoPurge')}</span>
          <span style={small}>{t('settings.storage.autoPurgeDesc')}</span>
          {lastAuto && (
            <span style={small}>{t('settings.storage.autoPurgeLast', { count: lastAuto.count, size: formatBytes(lastAuto.freedBytes) })}</span>
          )}
        </div>
        <PixelButton variant={autoOn ? 'primary' : 'secondary'} size="sm" onClick={() => { void toggleAuto(); }}>
          {autoOn ? t('common.on') : t('common.off')}
        </PixelButton>
      </div>

      {note && <div style={small}>{note}</div>}
      {error && <div style={{ ...small, color: 'var(--cth-danger)' }}>{error}</div>}
      {busy && !scan && <div style={small}>{t('settings.storage.measuring')}</div>}

      {scan?.harnesses.map((h) => {
        const isOpen = open[h.home] ?? h.worktrees.length > 0;
        return (
          <div key={h.home} style={{ borderTop: '2px solid var(--cth-ink-300)', paddingTop: 8 }}>
            <button type="button"
              onClick={() => setOpen((o) => ({ ...o, [h.home]: !isOpen }))}
              style={{ all: 'unset', cursor: 'pointer', display: 'flex', gap: 8, alignItems: 'baseline', width: '100%' }}>
              <span style={{ ...head }}>{isOpen ? '▾' : '▸'}</span>
              <span style={{ fontSize: 13, fontWeight: 500, color: 'var(--cth-ink-900)' }}>{h.name}</span>
              <span style={small}>{formatBytes(h.sizeBytes)} · {h.worktrees.length}</span>
            </button>
            {isOpen && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4, marginTop: 6 }}>
                {h.worktrees.length === 0 && <div style={small}>{t('settings.storage.empty')}</div>}
                {h.worktrees.map((e) => {
                  const armed = arming === e.path;
                  const going = removing.has(e.path);
                  const atRisk = e.state === 'dirty' || e.state === 'unmerged' || e.state === 'unknown';
                  return (
                    <div key={e.path} style={{ display: 'flex', alignItems: 'center', gap: 8, paddingLeft: 16 }}>
                      <div style={{ display: 'flex', flexDirection: 'column', minWidth: 0, flex: 1 }}>
                        <span style={{ fontSize: 13, color: 'var(--cth-ink-900)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                          title={e.path}>{e.name}</span>
                        <span style={small}>
                          {e.branch ?? '—'} · <span style={{ color: STATE_COLOR[e.state] }}>{t(`settings.storage.state.${e.state}`)}</span>
                          {armed && <> · {lossText(e)}</>}
                        </span>
                      </div>
                      <span style={{ ...small, minWidth: 64, textAlign: 'right' }}>{formatBytes(e.sizeBytes)}</span>
                      <PixelButton
                        variant={armed ? 'destructive' : 'secondary'} size="sm"
                        disabled={busy || going || e.state === 'active'}
                        title={e.state === 'active' ? t('settings.storage.activeHint') : atRisk ? lossText(e) : undefined}
                        onClick={() => {
                          if (!atRisk) { void remove([e.path], []); return; }
                          if (!armed) { setArming(e.path); return; }
                          void remove([e.path], [e.path]);
                        }}>
                        {going ? t('settings.storage.removing') : armed ? t('settings.storage.confirm') : t('settings.storage.delete')}
                      </PixelButton>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
