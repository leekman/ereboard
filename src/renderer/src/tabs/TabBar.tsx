import { useEffect, useRef, useState } from 'react';
import type { TabBarState, TabInfo } from '@shared/tabs';

const DRAG_THRESHOLD = 8;

export function TabBar(): JSX.Element {
  const [state, setState] = useState<TabBarState>({ tabs: [] });
  const drag = useRef<{ id: number; x: number; y: number; moved: boolean } | null>(null);
  // The tab pressed with the middle button: only it closes on release.
  const middle = useRef<number | null>(null);

  useEffect(() => window.tabBar.onState(setState), []);

  const onPointerDown = (e: React.PointerEvent, t: TabInfo): void => {
    if (e.button === 1) { e.preventDefault(); middle.current = t.id; return; }
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { id: t.id, x: e.clientX, y: e.clientY, moved: false };
  };
  const onPointerMove = (e: React.PointerEvent): void => {
    const d = drag.current;
    if (d && Math.hypot(e.clientX - d.x, e.clientY - d.y) > DRAG_THRESHOLD) d.moved = true;
  };
  const onPointerUp = (e: React.PointerEvent, t: TabInfo): void => {
    const d = drag.current;
    drag.current = null;
    if (e.button === 1) {
      const pressed = middle.current;
      middle.current = null;
      if (pressed === t.id) window.tabBar.close(t.id);
      return;
    }
    if (!d || e.button !== 0) return;
    const far = d.moved || Math.hypot(e.clientX - d.x, e.clientY - d.y) > DRAG_THRESHOLD;
    if (far) window.tabBar.dragEnd(d.id, e.screenX, e.screenY);
    else window.tabBar.activate(d.id);
  };

  return (
    <div className="tabbar">
      {state.tabs.map((t) => (
        <div
          key={t.id}
          className={`tab${t.active ? ' active' : ''}`}
          title={t.label}
          onPointerDown={(e) => onPointerDown(e, t)}
          onPointerMove={onPointerMove}
          onPointerUp={(e) => onPointerUp(e, t)}
          onPointerCancel={() => { drag.current = null; middle.current = null; }}
          onAuxClick={(e) => { if (e.button === 1) e.preventDefault(); }}
          onContextMenu={(e) => { e.preventDefault(); window.tabBar.contextMenu(t.id); }}
        >
          <span className="label">{t.label}</span>
          {t.askCount > 0 && <span className="badge">{t.askCount}</span>}
          <button
            className="close"
            aria-label="Close tab"
            onPointerDown={(e) => e.stopPropagation()}
            onPointerUp={(e) => e.stopPropagation()}
            onClick={(e) => { e.stopPropagation(); window.tabBar.close(t.id); }}
          >
            ×
          </button>
        </div>
      ))}
      <button className="new" aria-label="New floor" onClick={() => window.tabBar.newTab()}>+</button>
    </div>
  );
}
