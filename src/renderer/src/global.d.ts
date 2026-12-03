import type { CthApi } from './bridge/cth';

declare global {
  interface Window {
    cth: CthApi;
  }
}

export {};
