import type { TabBarState } from '@shared/tabs';

declare global {
  interface Window {
    tabBar: {
      onState(cb: (s: TabBarState) => void): () => void;
      activate(id: number): void;
      close(id: number): void;
      newTab(): void;
      contextMenu(id: number): void;
      dragEnd(id: number, screenX: number, screenY: number): void;
    };
  }
}
export {};
