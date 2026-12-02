import { useTranslation } from 'react-i18next';
import { CliSpinner } from './CliSpinner';
import { PixelButton } from './PixelButton';
import { Icon } from './Icon';
import { progressCounts, type RestoreEntry, type RestoreProgress } from '@/hooks/restoreProgress';

/** Live, per-agent view of a "restore team" run: who is relaunching, who is back,
 *  who failed and why. Shared by the floor strip and the fullscreen rail. */
export function RestoreProgressPanel({ progress, onRetry, onDismiss }: {
  progress: RestoreProgress;
  onRetry: () => void;
  onDismiss: () => void;
}) {
  const { t } = useTranslation();
  const { total, settled, failed } = progressCounts(progress);
  const running = !progress.finished;

  const title = running
    ? t('restoreProgress.running', { settled, total })
    : failed > 0
      ? t('restoreProgress.failed', { count: failed })
      : t('restoreProgress.done');

  return (
    <div
      role="status"
      aria-live="polite"
      style={{
        display: 'flex', flexDirection: 'column', gap: 6,
        padding: 8,
        fontFamily: 'var(--cth-font-ui)',
        background: 'var(--cth-paper-100)',
        border: `1px solid ${failed > 0 && !running ? 'var(--cth-danger)' : 'var(--cth-ink-300)'}`,
        borderRadius: 'var(--cth-radius-lg)'
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12, fontWeight: 600, color: 'var(--cth-ink-900)' }}>
        {running
          ? <CliSpinner />
          : failed > 0
            ? <span style={{ color: 'var(--cth-danger)' }}>⚠</span>
            : <span style={{ color: 'var(--cth-mint-700)' }}><Icon name="check" /></span>}
        <span style={{ flex: 1, minWidth: 0 }}>{title}</span>
      </div>
      <div style={{ display: 'flex', flexDirection: 'column', gap: 2, maxHeight: 220, overflowY: 'auto' }}>
        {progress.entries.map((e) => <RestoreRow key={e.id} entry={e} />)}
      </div>
      {!running && failed > 0 && (
        <div style={{ display: 'flex', gap: 6 }}>
          <PixelButton variant="primary" size="sm" onClick={onRetry} style={{ flex: 1 }}>
            <span style={{ display: 'inline-flex', gap: 6, alignItems: 'center' }}>
              <Icon name="play" /> {t('restoreProgress.retry', { count: failed })}
            </span>
          </PixelButton>
          <PixelButton variant="secondary" size="sm" onClick={onDismiss}>
            {t('restoreProgress.dismiss')}
          </PixelButton>
        </div>
      )}
    </div>
  );
}

function RestoreRow({ entry }: { entry: RestoreEntry }) {
  const { t } = useTranslation();
  const icon = entry.status === 'running'
    ? <CliSpinner style={{ fontSize: '1em' }} />
    : entry.status === 'failed'
      ? <span style={{ color: 'var(--cth-danger)' }}>⚠</span>
      : <span style={{ color: 'var(--cth-mint-700)' }}><Icon name="check" /></span>;
  const label = entry.status === 'running'
    ? t('restoreProgress.rowRunning')
    : entry.status === 'done'
      ? t('restoreProgress.rowDone')
      : entry.status === 'already'
        ? t('restoreProgress.rowAlready')
        : entry.error ?? t('restoreProgress.rowFailed');
  return (
    <div style={{ display: 'flex', alignItems: 'flex-start', gap: 6, fontSize: 12, lineHeight: '18px' }}>
      <span style={{ width: 14, flexShrink: 0, display: 'inline-flex', justifyContent: 'center' }}>{icon}</span>
      <span style={{ display: 'flex', flexDirection: 'column', minWidth: 0, flex: 1 }}>
        <span style={{ color: 'var(--cth-ink-900)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
          {entry.name}
        </span>
        <span style={{
          fontSize: 11, lineHeight: '15px',
          color: entry.status === 'failed' ? 'var(--cth-danger)' : 'var(--cth-ink-500)',
          overflowWrap: 'anywhere'
        }}>
          {label}
        </span>
      </span>
    </div>
  );
}
