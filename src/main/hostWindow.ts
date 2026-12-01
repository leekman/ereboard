// A host window: one native BaseWindow holding a tab bar and the floors (repo
// pages) as WebContentsViews. A floor's identity stays its webContents.id; the
// host only lays views out and never loads, reloads or destroys a floor.

import { BaseWindow, WebContentsView } from 'electron';
import { TAB_BAR_HEIGHT, type TabBarState } from '../shared/tabs';

/** Minimum host size (a floor's layout needs it). */
export const MIN_WIN = { width: 1280, height: 800 };
/** Host size when no geometry is saved. */
export const DEFAULT_WIN = { width: 1440, height: 900 };
/** Window and floor background: matches the splash, so no cream flash at boot. */
export const BACKGROUND = '#0a0a0a';

export class HostWindow {
  readonly win: Electron.BaseWindow;
  readonly id: number;
  readonly barContents: Electron.WebContents;
  private readonly bar: WebContentsView;
  private readonly floors = new Set<Electron.WebContentsView>();
  private active: Electron.WebContentsView | null = null;
  private barVisible = false;
  private lastState: TabBarState | null = null;

  constructor(opts: { bounds?: Partial<Electron.Rectangle>; tabBarPreload: string; tabBarUrl: { url?: string; file?: string } }) {
    const b = opts.bounds ?? {};
    this.win = new BaseWindow({
      width: b.width ?? DEFAULT_WIN.width,
      height: b.height ?? DEFAULT_WIN.height,
      ...(b.x !== undefined && b.y !== undefined ? { x: b.x, y: b.y } : {}),
      minWidth: MIN_WIN.width,
      minHeight: MIN_WIN.height,
      title: 'Ereboard',
      backgroundColor: BACKGROUND,
      titleBarStyle: 'hiddenInset',
      show: false
    });
    this.id = this.win.id;

    this.bar = new WebContentsView({
      webPreferences: {
        preload: opts.tabBarPreload,
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false
      }
    });
    this.bar.setBackgroundColor(BACKGROUND);
    this.bar.setVisible(false);
    this.barContents = this.bar.webContents;
    // The bar never opens a window.
    this.barContents.setWindowOpenHandler(() => ({ action: 'deny' }));
    // Nor navigates away from its page (a dropped link, a stray anchor).
    this.barContents.on('will-navigate', (e) => e.preventDefault());
    this.win.contentView.addChildView(this.bar);
    // A state set before the bar page loaded would be lost: replay it.
    this.barContents.on('did-finish-load', () => {
      if (this.lastState) this.barContents.send('tabs:state', this.lastState);
    });
    if (opts.tabBarUrl.url) void this.barContents.loadURL(opts.tabBarUrl.url);
    else if (opts.tabBarUrl.file) void this.barContents.loadFile(opts.tabBarUrl.file);

    for (const ev of ['resize', 'maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen'] as const) {
      this.win.on(ev as 'resize', () => this.layout());
    }
    // Focusing the native window does not focus a child view by itself.
    this.win.on('focus', () => {
      const wc = this.active?.webContents;
      if (wc && !wc.isDestroyed()) wc.focus();
    });
    // The bar is ours: a closed host takes it along (floors are the caller's).
    this.win.on('closed', () => {
      if (!this.barContents.isDestroyed()) this.barContents.close();
    });
  }

  /** Adds the floor view (hidden until shown, unless it is the only one). */
  attach(view: Electron.WebContentsView): void {
    this.floors.add(view);
    this.win.contentView.addChildView(view);
    if (this.active === null) this.active = view;
    else view.setVisible(false);
    // The bar stays above the floors.
    this.win.contentView.addChildView(this.bar);
    this.layout();
  }

  /** Removes the floor view; the view (and its page) stays alive. */
  detach(view: Electron.WebContentsView): void {
    if (!this.floors.delete(view)) return;
    this.win.contentView.removeChildView(view);
    if (this.active === view) this.active = null;
  }

  /** Makes this floor the only visible one and gives it the keyboard focus. */
  show(view: Electron.WebContentsView): void {
    if (!this.floors.has(view)) return;
    for (const v of this.floors) v.setVisible(v === view);
    this.active = view;
    this.layout();
    // On macOS focusing a webContents also brings its window front: a host
    // still hidden (first floor loading) gets the focus when it is shown.
    if (this.win.isVisible() && !view.webContents.isDestroyed()) view.webContents.focus();
  }

  /** Bar visible only with at least two tabs; the page gets the state. */
  setTabs(state: TabBarState): void {
    this.lastState = state;
    this.barVisible = state.tabs.length >= 2;
    this.bar.setVisible(this.barVisible);
    this.layout();
    if (!this.barContents.isDestroyed() && !this.barContents.isLoading()) {
      this.barContents.send('tabs:state', state);
    }
  }

  private layout(): void {
    if (this.win.isDestroyed()) return;
    const [width, height] = this.win.getContentSize();
    if (this.barVisible) this.bar.setBounds({ x: 0, y: 0, width, height: TAB_BAR_HEIGHT });
    const y = this.barVisible ? TAB_BAR_HEIGHT : 0;
    for (const v of this.floors) v.setBounds({ x: 0, y, width, height: Math.max(0, height - y) });
  }
}
