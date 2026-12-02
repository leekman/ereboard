// The slice of Electron's renderer API the preload used, implemented over Tauri
// (ADR-008). The bridge files import this instead of 'electron', so the preload
// code ports unchanged: one generic `ipc` command, events by channel name,
// sendSync through a synchronous XHR on the `ereboard-sync` protocol.

import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { UnlistenFn } from '@tauri-apps/api/event';

export interface IpcRendererEvent {
  sender: unknown;
}

const fakeEvent: IpcRendererEvent = { sender: null };

/** Tauri event names allow [A-Za-z0-9-/:_]; main encodes channels the same way. */
function eventName(channel: string): string {
  return channel.replace(/[^A-Za-z0-9\-/:_]/g, '_');
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Listener = (event: IpcRendererEvent, ...args: any[]) => void;
const listeners = new Map<string, Map<Listener, Promise<UnlistenFn>>>();

function syncUrl(channel: string): string {
  const isWindows = navigator.userAgent.includes('Windows');
  const path = encodeURIComponent(channel);
  return isWindows ? `http://ereboard-sync.localhost/${path}` : `ereboard-sync://localhost/${path}`;
}

export const ipcRenderer = {
  invoke(channel: string, ...args: unknown[]): Promise<any> {
    return invoke('ipc', { channel, args: args.map((a) => (a === undefined ? null : a)) });
  },
  send(channel: string, ...args: unknown[]): void {
    void invoke('ipc_send', { channel, args: args.map((a) => (a === undefined ? null : a)) });
  },
  sendSync(channel: string): any {
    const xhr = new XMLHttpRequest();
    xhr.open('GET', syncUrl(channel), false);
    xhr.send();
    if (xhr.status !== 200 || !xhr.responseText) return null;
    return JSON.parse(xhr.responseText);
  },
  /** Resolves once the listener is registered: Tauri's `listen` is asynchronous, an
   *  event emitted before then is lost (Electron's `on` was synchronous). */
  on(channel: string, listener: Listener): Promise<void> {
    let byListener = listeners.get(channel);
    if (!byListener) listeners.set(channel, (byListener = new Map()));
    const un = getCurrentWebview().listen(eventName(channel), (e) => {
      if (e.payload === null || e.payload === undefined) listener(fakeEvent);
      else listener(fakeEvent, e.payload);
    });
    byListener.set(listener, un);
    return un.then(() => undefined);
  },
  removeListener(channel: string, listener: Listener): void {
    const byListener = listeners.get(channel);
    const un = byListener?.get(listener);
    if (!un) return;
    byListener!.delete(listener);
    void un.then((f) => f());
  }
};

export const contextBridge = {
  exposeInMainWorld(name: string, api: unknown): void {
    (window as unknown as Record<string, unknown>)[name] = api;
  }
};

// ─── File drops ──────────────────────────────────────────────────────────────
// Tauri takes OS file drops itself and reports paths. Turn each into the DOM
// `drop` the components already handle, with Files whose path `webUtils` knows.
const filePaths = new WeakMap<File, string>();

export const webUtils = {
  getPathForFile(file: File): string {
    return filePaths.get(file) ?? '';
  }
};

function dispatch(type: string, x: number, y: number, files: File[]): void {
  const target = document.elementFromPoint(x, y) ?? document.body;
  const dt = new DataTransfer();
  for (const f of files) dt.items.add(f);
  target.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, dataTransfer: dt }));
}

export function installFileDrops(): void {
  void getCurrentWebview().onDragDropEvent((ev) => {
    const p = ev.payload;
    if (p.type === 'leave') return;
    const ratio = window.devicePixelRatio || 1;
    const x = p.position.x / ratio;
    const y = p.position.y / ratio;
    if (p.type === 'drop') {
      const files = p.paths.map((path) => {
        const name = path.split(/[\\/]/).pop() ?? path;
        const f = new File([], name);
        filePaths.set(f, path);
        return f;
      });
      dispatch('drop', x, y, files);
    } else {
      dispatch('dragover', x, y, []);
    }
  });
}

/** `process.platform` for the bridge. */
export function platform(): string {
  const ua = navigator.userAgent;
  if (ua.includes('Mac')) return 'darwin';
  if (ua.includes('Windows')) return 'win32';
  return 'linux';
}
