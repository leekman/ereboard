import { contextBridge, ipcRenderer, type IpcRendererEvent } from './electron';
import type { TabBarState } from '@shared/tabs';
import { installDragRegions } from './dragRegion';

const tabBar = {
  onState(cb: (s: TabBarState) => void): () => void {
    const handler = (_e: IpcRendererEvent, s: TabBarState): void => cb(s);
    // The state main sent when this page loaded may have gone before the listener
    // existed: ask for it again once registered.
    void ipcRenderer.on('tabs:state', handler).then(() => ipcRenderer.send('tabs:ready'));
    return () => { ipcRenderer.removeListener('tabs:state', handler); };
  },
  activate: (id: number): void => ipcRenderer.send('tabs:activate', id),
  close: (id: number): void => ipcRenderer.send('tabs:close', id),
  newTab: (): void => ipcRenderer.send('tabs:new'),
  contextMenu: (id: number): void => ipcRenderer.send('tabs:contextMenu', id),
  dragEnd: (id: number, screenX: number, screenY: number): void =>
    ipcRenderer.send('tabs:dragEnd', id, screenX, screenY)
};

export type TabBarApi = typeof tabBar;

contextBridge.exposeInMainWorld('tabBar', tabBar);

installDragRegions();
