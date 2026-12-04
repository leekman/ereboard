/**
 * Monaco bootstrap for the renderer (Vite, served to Tauri's webviews).
 *
 * Two things have to be true for Monaco to work in the bundled app:
 *
 *  1. Workers must be SELF-HOSTED, not fetched from a CDN. We import each
 *     language worker through Vite's `?worker` suffix, which emits a real
 *     bundled worker chunk and a constructor. `MonacoEnvironment.getWorker`
 *     hands Monaco the right one per language. This is the bundle-safe
 *     equivalent of the classic `getWorkerUrl` CDN dance — it works offline and
 *     inside the packaged app because the worker URL is resolved by Vite
 *     at build time (relative `base: './'`).
 *
 *  2. `@monaco-editor/react` must use THIS bundled `monaco` instance rather than
 *     its default behaviour of lazy-loading monaco from a CDN via AMD. We pin it
 *     with `loader.config({ monaco })`.
 *
 * Import this module once (for its side effects) before any editor mounts.
 */
import * as monaco from 'monaco-editor';
import { loader } from '@monaco-editor/react';

import EditorWorker from 'monaco-editor/esm/vs/editor/editor.worker?worker';
import JsonWorker from 'monaco-editor/esm/vs/language/json/json.worker?worker';
import CssWorker from 'monaco-editor/esm/vs/language/css/css.worker?worker';
import HtmlWorker from 'monaco-editor/esm/vs/language/html/html.worker?worker';
import TsWorker from 'monaco-editor/esm/vs/language/typescript/ts.worker?worker';

// eslint-disable-next-line @typescript-eslint/no-explicit-any
(self as any).MonacoEnvironment = {
  getWorker(_workerId: string, label: string): Worker {
    switch (label) {
      case 'json':
        return new JsonWorker();
      case 'css':
      case 'scss':
      case 'less':
        return new CssWorker();
      case 'html':
      case 'handlebars':
      case 'razor':
        return new HtmlWorker();
      case 'typescript':
      case 'javascript':
        return new TsWorker();
      default:
        return new EditorWorker();
    }
  }
};

let themesDefined = false;

/** Register the CTH light/dark Monaco themes (idempotent). */
function defineThemes(m: typeof monaco): void {
  if (themesDefined) return;
  themesDefined = true;
  // Fork perso: Pierre & or palettes (Monaco needs literal hex — it cannot
  // read the --cth-* CSS variables). Keep in step with design/tokens.css.
  m.editor.defineTheme('cth-light', {
    base: 'vs',
    inherit: true,
    rules: [
      { token: '', foreground: '24211c', background: 'fbf8f2' },
      { token: 'comment', foreground: '665d4e', fontStyle: 'italic' },
      { token: 'keyword', foreground: '6a55a8' },
      { token: 'string', foreground: '3d7a44' },
      { token: 'number', foreground: 'b03028' },
      { token: 'type', foreground: '3f6f94' },
      { token: 'function', foreground: 'a8521b' },
      { token: 'variable', foreground: '24211c' },
      { token: 'delimiter', foreground: '665d4e' }
    ],
    colors: {
      'editor.background': '#fbf8f2',
      'editor.foreground': '#24211c',
      'editorLineNumber.foreground': '#8f8676',
      'editorLineNumber.activeForeground': '#5a5246',
      'editor.selectionBackground': '#e2dacb',
      'editor.lineHighlightBackground': '#f0eade',
      'editorCursor.foreground': '#7a5d17',
      'editorGutter.background': '#fbf8f2',
      'editorWidget.background': '#f0eade',
      'editorIndentGuide.background1': '#e2dacb',
      'diffEditor.insertedTextBackground': '#3d7a4433',
      'diffEditor.removedTextBackground': '#b0302833',
      'diffEditor.insertedLineBackground': '#3d7a4422',
      'diffEditor.removedLineBackground': '#b0302822'
    }
  });
  m.editor.defineTheme('cth-dark', {
    base: 'vs-dark',
    inherit: true,
    rules: [
      { token: '', foreground: 'eee8dc', background: '191816' },
      { token: 'comment', foreground: 'a19887', fontStyle: 'italic' },
      { token: 'keyword', foreground: 'a996d6' },
      { token: 'string', foreground: '8fbf86' },
      { token: 'number', foreground: 'e07a6e' },
      { token: 'type', foreground: '9fb3c6' },
      { token: 'function', foreground: 'e0935a' },
      { token: 'variable', foreground: 'eee8dc' },
      { token: 'delimiter', foreground: 'b8af9d' }
    ],
    colors: {
      'editor.background': '#191816',
      'editor.foreground': '#eee8dc',
      'editorLineNumber.foreground': '#6b6458',
      'editorLineNumber.activeForeground': '#a19887',
      'editor.selectionBackground': '#433e35',
      'editor.lineHighlightBackground': '#1f1d1a',
      'editorCursor.foreground': '#cfa94e',
      'editorGutter.background': '#191816',
      'editorWidget.background': '#1f1d1a',
      'editorIndentGuide.background1': '#2e2b26',
      'diffEditor.insertedTextBackground': '#8fbf8633',
      'diffEditor.removedTextBackground': '#e0605a33',
      'diffEditor.insertedLineBackground': '#8fbf8622',
      'diffEditor.removedLineBackground': '#e0605a22'
    }
  });
}

let configured = false;

/** Pin @monaco-editor/react to the bundled monaco + register themes. Idempotent. */
export function setupMonaco(): typeof monaco {
  if (!configured) {
    configured = true;
    loader.config({ monaco });
  }
  defineThemes(monaco);
  return monaco;
}

export const CTH_MONACO_THEME = 'cth-light';
/** Monaco theme id matching the app theme (dark by default in this fork). */
export function cthMonacoTheme(app: 'dark' | 'light'): string {
  return app === 'dark' ? 'cth-dark' : 'cth-light';
}

/** Map a filename to a Monaco language id (used to set the model language). */
export function languageForPath(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? path;
  const ext = name.includes('.') ? name.split('.').pop()!.toLowerCase() : '';
  switch (ext) {
    case 'ts': return 'typescript';
    case 'tsx': return 'typescript';
    case 'js':
    case 'jsx':
    case 'mjs':
    case 'cjs': return 'javascript';
    case 'json': return 'json';
    case 'md':
    case 'markdown': return 'markdown';
    case 'py': return 'python';
    case 'rb': return 'ruby';
    case 'go': return 'go';
    case 'rs': return 'rust';
    case 'java': return 'java';
    case 'c':
    case 'h': return 'c';
    case 'cpp':
    case 'cc':
    case 'hpp': return 'cpp';
    case 'cs': return 'csharp';
    case 'php': return 'php';
    case 'sh':
    case 'bash':
    case 'zsh': return 'shell';
    case 'html':
    case 'htm': return 'html';
    case 'css': return 'css';
    case 'scss': return 'scss';
    case 'less': return 'less';
    case 'yml':
    case 'yaml': return 'yaml';
    case 'toml': return 'ini';
    case 'xml': return 'xml';
    case 'sql': return 'sql';
    case 'lua': return 'lua';
    case 'ps1': return 'powershell';
    case 'bat':
    case 'cmd': return 'bat';
    case 'dockerfile': return 'dockerfile';
    default:
      if (name.toLowerCase() === 'dockerfile') return 'dockerfile';
      return 'plaintext';
  }
}
