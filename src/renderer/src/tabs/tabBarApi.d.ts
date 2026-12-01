import type { TabBarApi } from '../../../preload/tabs';

declare global {
  interface Window {
    tabBar: TabBarApi;
  }
}
export {};
