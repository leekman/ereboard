import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useStore } from '@/store/store';
import type { HarnessConfig } from '@/store/config';
import { finishMission } from '@/store/missionActions';
import { PixelPanel } from '@/components/PixelPanel';
import { PixelButton } from '@/components/PixelButton';
import { agentsToDismiss, unintegrated } from '@/components/missionFlow';

const NEED_MAX = 80;

type Unintegrated = ReturnType<typeof unintegrated>;

/** Banner of the active quest: its need, and "End the quest" (confirmed first,
 *  with the branches whose work is not integrated yet). */
export function MissionBanner({ config }: { config: HarnessConfig }) {
  const { t } = useTranslation();
  const mission = useStore((s) => s.mission);
  const [confirm, setConfirm] = useState<{ count: number; branches: Unintegrated; unknown: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  if (!mission) return null;

  const need = mission.need.length > NEED_MAX ? `${mission.need.slice(0, NEED_MAX - 1)}…` : mission.need;

  const askEnd = async () => {
    setBusy(true);
    const workers = agentsToDismiss(useStore.getState().agents, mission);
    const paths = workers.map((a) => a.worktreePath).filter((p): p is string => !!p);
    let branches: Unintegrated = [];
    let unknown = false;
    try {
      const r = paths.length > 0 ? await window.cth.missionWorktrees(paths) : [];
      if (Array.isArray(r)) branches = unintegrated(r);
      else unknown = true;
    } catch {
      unknown = true;
    }
    setConfirm({ count: workers.length, branches, unknown });
    setBusy(false);
  };

  const end = async () => {
    setBusy(true);
    try {
      const notes = await finishMission(config);
      useStore.getState().setScopeNotice(notes.length ? notes.join(' · ') : null);
    } catch (e) {
      useStore.getState().setScopeNotice(t('mission.endFailed', { error: e instanceof Error ? e.message : String(e) }));
    } finally {
      setBusy(false);
      setConfirm(null);
    }
  };

  return (
    <PixelPanel variant="active" style={{ flexShrink: 0, margin: '8px 16px 0' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 12 }}>
        <span
          title={mission.need}
          style={{
            fontFamily: 'var(--cth-font-ui)', fontSize: 13, fontWeight: 600, color: 'var(--cth-accent)',
            overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', minWidth: 0
          }}
        >
          ⚒ {t('mission.bannerLabel', { need })}
        </span>
        {!confirm && (
          <PixelButton variant="secondary" size="sm" disabled={busy} onClick={() => void askEnd()}>
            {busy ? t('mission.ending') : t('mission.end')}
          </PixelButton>
        )}
      </div>
      {confirm && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8, marginTop: 10 }}>
          <p style={textStyle}>{t(confirm.count === 1 ? 'mission.endConfirmOne' : 'mission.endConfirmMany', { count: confirm.count })}</p>
          {confirm.unknown && <p style={{ ...textStyle, color: 'var(--cth-danger)' }}>{t('mission.unintegratedUnknown')}</p>}
          {confirm.branches.length > 0 && (
            <>
              <p style={textStyle}>{t('mission.unintegrated')}</p>
              <ul style={{ ...textStyle, paddingInlineStart: 18 }}>
                {confirm.branches.map((b) => (
                  <li key={b.name}>
                    {t('mission.unintegratedItem', { branch: b.branch ?? b.name, ahead: b.aheadCount, dirty: b.dirtyCount })}
                  </li>
                ))}
              </ul>
            </>
          )}
          <div style={{ display: 'flex', gap: 8, justifyContent: 'flex-end' }}>
            <PixelButton variant="ghost" size="sm" disabled={busy} onClick={() => setConfirm(null)}>{t('mission.cancel')}</PixelButton>
            <PixelButton variant="primary" size="sm" disabled={busy} onClick={() => void end()}>
              {busy ? t('mission.ending') : t('mission.end')}
            </PixelButton>
          </div>
        </div>
      )}
    </PixelPanel>
  );
}

const textStyle = { margin: 0, fontFamily: 'var(--cth-font-ui)', fontSize: 13, color: 'var(--cth-ink-900)' } as const;
