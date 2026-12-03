import { ipcRenderer } from './electron';

/** Electron moved a frameless window through the CSS `-webkit-app-region: drag`;
 *  WKWebView/WebView2 under Tauri ignore it. Same rule, done by hand: the nearest
 *  ancestor of the clicked element that names a region decides, and a drag region
 *  starts a native window drag (double-click: zoom/maximize, like a title bar).
 *  The main process resolves the window: `getCurrentWindow()` keeps the label the
 *  webview was created in, so a floor moved to another window would drag its old one. */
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
    ipcRenderer.send(e.detail === 2 ? 'window:toggleMaximize' : 'window:startDragging');
  });
}
