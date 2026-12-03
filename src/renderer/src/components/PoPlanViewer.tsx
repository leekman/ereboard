import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { PixelPanel } from './PixelPanel';
import { PixelButton } from './PixelButton';
import { MarkdownPreview } from '@/markdown/MarkdownPreview';

export interface PoPlanViewerProps {
  poId: string;
  slug: string;
  which: 'spec' | 'plan';
  title?: string;
  onClose: () => void;
}

/** Relecture plein écran d'une spec ou d'un plan du PO (markdown, lecture seule). */
export function PoPlanViewer({ poId, slug, which, title, onClose }: PoPlanViewerProps) {
  const { t } = useTranslation();
  const [content, setContent] = useState<string | null | undefined>(undefined);

  useEffect(() => {
    let cancelled = false;
    setContent(undefined);
    window.cth.hivePoPlanFile(poId, slug, which)
      .then((c) => { if (!cancelled) setContent(c); })
      .catch(() => { if (!cancelled) setContent(null); });
    return () => { cancelled = true; };
  }, [poId, slug, which]);

  const heading = content ? content.match(/^# (.+)$/m)?.[1]?.trim() : undefined;

  return (
    <div
      onClick={onClose}
      style={{
        position: 'fixed', inset: 0, zIndex: 280,
        background: 'rgba(0, 0, 0, 0.6)',
        display: 'flex', alignItems: 'center', justifyContent: 'center', padding: 24
      }}
    >
      <div onClick={(e) => e.stopPropagation()} style={{ width: 900, maxWidth: '96vw', height: '92vh', display: 'flex' }}>
        <PixelPanel
          variant="dialog"
          title={t('po.viewerTitle', { which: t(which === 'spec' ? 'po.spec' : 'po.plan'), title: title ?? heading ?? slug })}
          noPadding
          style={{ display: 'flex', flexDirection: 'column', width: '100%', minHeight: 0 }}
        >
          <div style={{ padding: 14, flex: 1, minHeight: 0, overflowY: 'auto' }}>
            {content === undefined
              ? <span style={{ color: 'var(--cth-ink-500)', fontSize: 12 }}>{t('po.viewerLoading')}</span>
              : content
                ? <MarkdownPreview source={content} />
                : <span style={{ color: 'var(--cth-ink-500)', fontSize: 12 }}>{t('po.viewerEmpty')}</span>}
          </div>
          <div style={{ padding: '8px 14px', display: 'flex', justifyContent: 'flex-end', borderTop: '1px solid var(--cth-ink-300)' }}>
            <PixelButton variant="ghost" size="sm" onClick={onClose}>{t('common.close')}</PixelButton>
          </div>
        </PixelPanel>
      </div>
    </div>
  );
}
