import type { CthApi } from '../renderer/src/bridge/cth';

declare global {
  interface Window {
    cth: CthApi;
  }
}

export {};
