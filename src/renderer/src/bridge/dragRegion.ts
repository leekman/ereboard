import { getCurrentWindow } from '@tauri-apps/api/window';

/** Electron moved a frameless window through the CSS `-webkit-app-region: drag`;
 *  WKWebView/WebView2 under Tauri ignore it. Same rule, done by hand: the nearest
 *  ancestor of the clicked element that names a region decides, and a drag region
 *  starts a native window drag (double-click: zoom/maximize, like a title bar). */
const DRAG = '.cth-titlebar-drag, .tabbar';
const NO_DRAG =
  '.cth-titlebar-nodrag, .tab, button, a, input, textarea, select, label, [contenteditable]:not([contenteditable="false"]), [role="button"]';

function inDragRegion(e: MouseEvent): boolean {
  for (const node of e.composedPath()) {
    if (!(node instanceof Element)) continue;
    if (node.matches(NO_DRAG)) return false;
    if (node.matches(DRAG)) return true;
  }
  return false;
}

export function installDragRegions(): void {
  document.addEventListener('mousedown', (e) => {
    if (e.button !== 0 || !inDragRegion(e)) return;
    if (e.detail === 2) {
      void getCurrentWindow().toggleMaximize();
    } else {
      void getCurrentWindow().startDragging();
    }
  });
}
