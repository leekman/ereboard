import type { TabBarApi } from '../bridge/tabBar';

declare global {
  interface Window {
    tabBar: TabBarApi;
  }
}
export {};
