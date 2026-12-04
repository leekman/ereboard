// Design tokens — single source of truth. Mirrors tokens.css for non-styled consumers.
// Any change here must also update tokens.css.

export const colors = {
  // Pierre & or — light (parchment) palette, mirrors tokens.css :root; dark lives in CSS only
  cream: {
    50: 0xfbf8f2,
    100: 0xf6f2ea,
    200: 0xece5d8,
    300: 0xe2dacb
  },
  paper: {
    100: 0xf0eade,
    200: 0xe8e0d1
  },
  ink: {
    900: 0x24211c,
    700: 0x5a5246,
    500: 0x665d4e,
    300: 0xcfc4b0,
    100: 0xe2dacb
  },
  brand: {
    gold: 0x7a5d17,
    goldHover: 0x6d5418,
    mithril: 0x56636f,
    link: 0x3f6f94
  },
  accent: {
    coral: 0xe07a6e,
    coralLight: 0xf6e4df,
    mint: 0x7fbf8e,
    mintLight: 0xe3eee0,
    sky: 0x7fb0d0,
    skyLight: 0xe2eaee,
    lemon: 0xd9b44a,
    lemonLight: 0xf3ead0,
    lilac: 0xa996d6,
    lilacLight: 0xebe5ef,
    peach: 0xe0935a,
    peachLight: 0xf5e6d6
  },
  status: {
    idle: 0x8f8676,
    thinking: 0x3f6f94,
    working: 0x8a6a14,
    blocked: 0xb03028,
    success: 0x3d7a44,
    ghost: 0x8f8676
  },
  world: {
    grassLight: 0xd4eab0,
    grassDark: 0xb5d589,
    woodLight: 0xe5c896,
    woodDark: 0xc9a66b,
    path: 0xe8d8b0,
    wall: 0x8b6f47
  }
} as const;

export const space = {
  0: 0, 1: 4, 2: 8, 3: 12, 4: 16, 5: 24, 6: 32, 7: 48, 8: 64
} as const;

export const type = {
  display: '"Geist", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Geeza Pro", "Noto Naskh Arabic", "Segoe UI Historic", sans-serif',
  ui: '"Geist", -apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Geeza Pro", "Noto Naskh Arabic", "Segoe UI Historic", sans-serif',
  title: '"Fraunces", Georgia, "Times New Roman", serif',
  mono: '"SF Mono", ui-monospace, SFMono-Regular, Menlo, "JetBrains Mono", Consolas, "PingFang SC", "Microsoft YaHei", "Noto Sans Mono CJK SC", "Noto Sans CJK SC", "Geeza Pro", "Noto Naskh Arabic", "Segoe UI Historic", monospace'
} as const;

export type AccentColorName =
  | 'coral' | 'mint' | 'sky' | 'lemon' | 'lilac' | 'peach';

// Convert 0xRRGGBB to "#RRGGBB"
export function hex(c: number): string {
  return '#' + c.toString(16).padStart(6, '0').toUpperCase();
}
