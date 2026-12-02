// Renderer build for the Tauri app (ADR-001): the same pages electron-vite built,
// served to Tauri's webviews. `npm run dev:web` is Tauri's beforeDevCommand.
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { resolve } from 'node:path';
import { readFileSync } from 'node:fs';

// The version is the Tauri app's (what the release tag and the bundles carry), not
// package.json's, which is still the Electron app's.
const tauriConf = JSON.parse(readFileSync(resolve(__dirname, 'rust/app/tauri.conf.json'), 'utf-8'));

export default defineConfig({
  root: resolve(__dirname, 'src/renderer'),
  define: { __APP_VERSION__: JSON.stringify(tauriConf.version) },
  plugins: [react()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: {
    outDir: resolve(__dirname, 'out/web'),
    emptyOutDir: true,
    target: 'safari15',
    rollupOptions: {
      input: {
        index: resolve(__dirname, 'src/renderer/index.html'),
        tabs: resolve(__dirname, 'src/renderer/tabs.html')
      }
    }
  },
  resolve: {
    alias: {
      '@': resolve(__dirname, 'src/renderer/src'),
      '@brand': resolve(__dirname, 'src/renderer/src/assets/brand'),
      '@shared': resolve(__dirname, 'src/shared')
    }
  }
});
