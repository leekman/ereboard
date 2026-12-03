import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

/** Title-bar zoom of the whole floor (same zoom as View ▸ Zoom and ⌘ + / − / 0):
 *  − | 100 % | +, the percentage resets to actual size. Follows every change,
 *  whichever way it was made. */
export function ZoomControl({ style }: { style?: React.CSSProperties }): JSX.Element {
  const { t } = useTranslation();
  const [percent, setPercent] = useState(100);

  useEffect(() => {
    let alive = true;
    void window.cth.floorZoom().then((p) => { if (alive && typeof p === 'number') setPercent(p); });
    const off = window.cth.onFloorZoom(setPercent);
    return () => { alive = false; off(); };
  }, []);

  const btn: React.CSSProperties = {
    display: 'inline-flex', alignItems: 'center', justifyContent: 'center',
    height: 28, padding: 0, border: 'none', cursor: 'pointer',
    background: 'var(--cth-paper-100)', color: 'var(--cth-ink-900)',
    fontFamily: 'var(--cth-font-ui)', fontSize: 13, lineHeight: 1
  };

  return (
    <div
      className="cth-titlebar-nodrag"
      style={{
        display: 'inline-flex', alignItems: 'stretch',
        boxShadow: 'inset 0 0 0 1px var(--cth-ink-300)', borderRadius: 2, overflow: 'hidden',
        ...style
      }}
    >
      <button
        className="cth-titlebar-nodrag cth-tip"
        onClick={() => window.cth.zoomFloor('out')}
        data-tip={t('floor.zoomOut')}
        aria-label={t('floor.zoomOut')}
        style={{ ...btn, width: 26 }}
      >
        −
      </button>
      <button
        className="cth-titlebar-nodrag cth-tip"
        onClick={() => window.cth.zoomFloor('reset')}
        data-tip={t('floor.zoomReset')}
        aria-label={t('floor.zoomReset')}
        style={{
          ...btn, minWidth: 46, padding: '0 4px', fontSize: 11,
          color: 'var(--cth-ink-700)', fontVariantNumeric: 'tabular-nums',
          borderLeft: '1px solid var(--cth-ink-300)', borderRight: '1px solid var(--cth-ink-300)'
        }}
      >
        {percent} %
      </button>
      <button
        className="cth-titlebar-nodrag cth-tip"
        onClick={() => window.cth.zoomFloor('in')}
        data-tip={t('floor.zoomIn')}
        aria-label={t('floor.zoomIn')}
        style={{ ...btn, width: 26 }}
      >
        +
      </button>
    </div>
  );
}
