'use strict';
/**
 * Ereboard brand mark — a dwarven forge: hammer over anvil, sparks flying,
 * on a dark ember tile.
 *
 * THE SPRITE BELOW IS THE SOURCE OF TRUTH. build/icon.svg is authored from it
 * as pure vector (row runs merged into <rect>s, no fonts, gradients or filters)
 * and every raster is generated from the same geometry, never traced back.
 *
 * Writes, from one source:
 *   build/icon.svg                      design source of the app icon
 *   build/icon.png               1024   Linux, and the source of the app icons
 *   build/icon.ico                      Windows, 16..256
 *   build/icon.icns                     macOS, 16..1024 (iconutil, macOS only)
 *   src/renderer/src/assets/brand/logo.png  512, square, no tile — in-app chrome
 *
 *   node tools/make-logo.cjs
 *
 * Then refresh the Tauri bundle icons. `tauri icon` would build its .icns from
 * the full-bleed png, so the macOS one is copied over afterwards:
 *   npx tauri icon build/icon.png -o rust/app/icons && rm -rf rust/app/icons/{android,ios}
 *   cp build/icon.icns rust/app/icons/icon.icns
 */

const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');
const { execFileSync } = require('node:child_process');

const ROOT = path.resolve(__dirname, '..');

// ── sprite ────────────────────────────────────────────────────────────────
// 24x24, one char per pixel; '.' is the tile ground.
const GROUND = '#2B211C';
const PALETTE = {
  k: '#120D0B',  // outline
  H: '#9AA3AE',  // hammer head
  h: '#D7DDE3',  // hammer head / anvil face highlight
  w: '#8A5A33',  // handle
  A: '#6E7682',  // anvil, lit
  a: '#4B515B',  // anvil, shade
  Y: '#FFD15C',  // spark, hot
  y: '#FF8A2A',  // spark, cooling
  r: '#E0472B'   // ember
};
// Centred on the hammer/anvil axis (cols 11-12 of 24): the horn reaches left,
// the sparks mirror each other, so the eye reads the mark as centred.
const SPRITE = [
  '........................',
  '...y................y...',
  '........kkkkkkkk........',
  '..Y.....kHhhhhHk.....Y..',
  '........kHHHHHHk........',
  '........kkkwwkkk........',
  '..........kwwk..........',
  '....y.....kwwk.....y....',
  '..........kwwk..........',
  '..Y.......kwwk.......Y..',
  '....YY....kkkk....YY....',
  '.....Yy.r......r.yY.....',
  '....kkkkkkkkkkkkkkkkk...',
  '.kkkhhhhhhhhhhhhhhhhk...',
  '..kkAAAAAAAAAAAAAAAAk...',
  '...kkaaaaaaaaaaaaaaak...',
  '.......kaaaaaaaak.......',
  '........kaaaaaak........',
  '........kaaaaaak........',
  '.......kaaaaaaaak.......',
  '......kAAAAAAAAAAk......',
  '.....kaaaaaaaaaaaak.....',
  '.....kkkkkkkkkkkkkk.....',
  '........................'
];
const SW = SPRITE[0].length, SH = SPRITE.length;
for (const [i, row] of SPRITE.entries()) {
  if (row.length !== SW) throw new Error(`sprite row ${i} is ${row.length} wide, expected ${SW}`);
  for (const ch of row) if (ch !== '.' && !PALETTE[ch]) throw new Error(`sprite row ${i}: unknown colour '${ch}'`);
}

const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const BORDER = rgb('#1A1320');
const GROUND_RGB = rgb(GROUND);

// Tile geometry: rounded square with an ink border. The macOS icon (.icns)
// follows the macOS icon grid: an 824/1024 tile centred on a transparent canvas,
// so it sits at the same visual size as its neighbours in the Dock and the DMG
// window. Windows and Linux icons stay full bleed, as those platforms expect.
const R_TILE = 824 / 1024;
const R_RADIUS = 144 / 800;   // of the tile
const R_STROKE = 26 / 800;    // of the tile
// The sprite spans this share of the tile, centred.
const R_SPRITE = 960 / 1024;

function layout(N, flat, margin = false) {
  const T = margin ? N * R_TILE : N;
  const inset = (N - T) / 2;
  const tile = { x: inset, y: inset, w: T, h: T, r: flat ? 0 : T * R_RADIUS };
  const stroke = flat ? 0 : T * R_STROKE;
  // Whole-pixel cells wherever a cell is 2px or more, so the pixel art stays
  // crisp and every cell the same size (40 at 1024, 32 with the macOS margin);
  // fractional below that, where a 24-cell sprite cannot fit whole pixels.
  const raw = (T * R_SPRITE) / SW;
  const scale = raw >= 2 ? Math.floor(raw) : raw;
  const free = inset + (T - scale * SW) / 2;
  const off = raw >= 2 ? Math.round(free) : free;
  return { tile, stroke, scale, ox: off, oy: off };
}

function spriteAt(L, px, py) {
  const gx = Math.floor((px - L.ox) / L.scale), gy = Math.floor((py - L.oy) / L.scale);
  if (gx < 0 || gy < 0 || gx >= SW || gy >= SH) return null;
  const ch = SPRITE[gy][gx];
  return ch === '.' ? null : rgb(PALETTE[ch]);
}

// ── SVG ───────────────────────────────────────────────────────────────────
function buildSvg(N) {
  const L = layout(N, false);
  const t = L.tile, s = L.stroke;
  const rx = t.x + s / 2, ry = t.y + s / 2, rw = t.w - s, rh = t.h - s, rr = t.r - s / 2;
  const rects = [];
  SPRITE.forEach((row, gy) => {
    for (let gx = 0; gx < SW;) {
      const ch = row[gx];
      let n = 1;
      while (gx + n < SW && row[gx + n] === ch) n++;
      if (ch !== '.') {
        rects.push(`    <rect x="${L.ox + gx * L.scale}" y="${L.oy + gy * L.scale}" width="${n * L.scale}" height="${L.scale}" fill="${PALETTE[ch]}"/>`);
      }
      gx += n;
    }
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${N}" height="${N}" viewBox="0 0 ${N} ${N}" shape-rendering="crispEdges">
  <!-- Ereboard — the brand mark, and the source of truth for every raster
       in build/. Generated by tools/make-logo.cjs; edit that, not this.
       Pure vector: no fonts, no gradients, no filters. -->
  <title>Ereboard</title>
  <defs>
    <clipPath id="tile">
      <rect x="${rx}" y="${ry}" width="${rw}" height="${rh}" rx="${rr}"/>
    </clipPath>
  </defs>
  <g clip-path="url(#tile)">
    <rect x="${rx}" y="${ry}" width="${rw}" height="${rh}" fill="${GROUND}"/>
${rects.join('\n')}
  </g>
  <rect x="${rx}" y="${ry}" width="${rw}" height="${rh}" rx="${rr}"
        fill="none" stroke="${'#1A1320'}" stroke-width="${s}" shape-rendering="geometricPrecision"/>
</svg>
`;
}

// ── PNG ───────────────────────────────────────────────────────────────────
const CRC = (() => {
  const t = new Int32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return (buf) => {
    let c = -1;
    for (let i = 0; i < buf.length; i++) c = t[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
    return (c ^ -1) >>> 0;
  };
})();

function chunk(type, data) {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4); crc.writeUInt32BE(CRC(td));
  return Buffer.concat([len, td, crc]);
}

function encodePng(N, rgba) {
  const stride = N * 4 + 1;
  const raw = Buffer.alloc(N * stride);
  for (let y = 0; y < N; y++) {
    raw[y * stride] = 0;                                       // filter: none
    rgba.copy(raw, y * stride + 1, y * N * 4, (y + 1) * N * 4);
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(N, 0); ihdr.writeUInt32BE(N, 4);
  ihdr[8] = 8; ihdr[9] = 6;                                    // 8-bit RGBA
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw, { level: 9 })),
    chunk('IEND', Buffer.alloc(0))
  ]);
}

/** Signed distance to a rounded rect — negative inside. */
function sdRoundRect(px, py, x, y, w, h, r) {
  const cx = x + w / 2, cy = y + h / 2;
  const qx = Math.abs(px - cx) - (w / 2 - r), qy = Math.abs(py - cy) - (h / 2 - r);
  const ax = Math.max(qx, 0), ay = Math.max(qy, 0);
  return Math.hypot(ax, ay) + Math.min(Math.max(qx, qy), 0) - r;
}

const SS = 4;   // 4x4 supersampling — smooth tile edge and small sizes

/** flat: plain square, no rounded tile or border (in-app chrome rounds it itself). */
function rasterise(N, flat = false, margin = false) {
  const L = layout(N, flat, margin);
  const t = L.tile, s = L.stroke;
  const rx = t.x + s / 2, ry = t.y + s / 2, rw = t.w - s, rh = t.h - s, rr = t.r - s / 2;
  const out = Buffer.alloc(N * N * 4);
  for (let y = 0; y < N; y++) {
    for (let x = 0; x < N; x++) {
      let cov = 0, ink = 0, rSum = 0, gSum = 0, bSum = 0;
      for (let sy = 0; sy < SS; sy++) {
        for (let sx = 0; sx < SS; sx++) {
          const px = x + (sx + 0.5) / SS, py = y + (sy + 0.5) / SS;
          const d = flat ? -Infinity : sdRoundRect(px, py, rx, ry, rw, rh, rr);
          if (d > s / 2) continue;
          cov++;
          if (d > -s / 2) { ink++; continue; }
          const c = spriteAt(L, px, py) ?? GROUND_RGB;
          rSum += c[0]; gSum += c[1]; bSum += c[2];
        }
      }
      if (!cov) continue;
      const i = (y * N + x) * 4;
      out[i] = Math.round((rSum + ink * BORDER[0]) / cov);
      out[i + 1] = Math.round((gSum + ink * BORDER[1]) / cov);
      out[i + 2] = Math.round((bSum + ink * BORDER[2]) / cov);
      out[i + 3] = Math.round((cov / (SS * SS)) * 255);
    }
  }
  return encodePng(N, out);
}

// ── ICO ───────────────────────────────────────────────────────────────────
/** ICO container of PNG entries (Vista+). 256px is encoded as width byte 0. */
function buildIco(pngs) {
  const dir = Buffer.alloc(6);
  dir.writeUInt16LE(0, 0); dir.writeUInt16LE(1, 2); dir.writeUInt16LE(pngs.length, 4);
  let offset = 6 + pngs.length * 16;
  const entries = [], bodies = [];
  for (const { size, data } of pngs) {
    const e = Buffer.alloc(16);
    e[0] = size >= 256 ? 0 : size;
    e[1] = size >= 256 ? 0 : size;
    e[2] = 0; e[3] = 0;
    e.writeUInt16LE(1, 4); e.writeUInt16LE(32, 6);
    e.writeUInt32LE(data.length, 8); e.writeUInt32LE(offset, 12);
    entries.push(e); bodies.push(data);
    offset += data.length;
  }
  return Buffer.concat([dir, ...entries, ...bodies]);
}

// ── run ───────────────────────────────────────────────────────────────────
const D = (p) => path.join(ROOT, p);
const wrote = [];
const write = (rel, buf) => {
  fs.writeFileSync(D(rel), buf);
  wrote.push(`${rel.padEnd(40)} ${(buf.length / 1024).toFixed(1)} KB`);
};

write('build/icon.svg', Buffer.from(buildSvg(1024)));
write('build/icon.png', rasterise(1024));
write('build/icon.ico', buildIco([16, 32, 48, 64, 128, 256].map((size) => ({ size, data: rasterise(size) }))));
write('src/renderer/src/assets/brand/logo.png', rasterise(512, true));

if (process.platform === 'darwin') {
  const setDir = D('build/icon.iconset');
  fs.rmSync(setDir, { recursive: true, force: true });
  fs.mkdirSync(setDir, { recursive: true });
  for (const [name, size] of [
    ['icon_16x16', 16], ['icon_16x16@2x', 32], ['icon_32x32', 32], ['icon_32x32@2x', 64],
    ['icon_128x128', 128], ['icon_128x128@2x', 256], ['icon_256x256', 256],
    ['icon_256x256@2x', 512], ['icon_512x512', 512], ['icon_512x512@2x', 1024]
  ]) {
    fs.writeFileSync(path.join(setDir, `${name}.png`), rasterise(size, false, true));
  }
  execFileSync('iconutil', ['-c', 'icns', setDir, '-o', D('build/icon.icns')]);
  fs.rmSync(setDir, { recursive: true, force: true });
  wrote.push(`${'build/icon.icns'.padEnd(40)} ${(fs.statSync(D('build/icon.icns')).size / 1024).toFixed(1)} KB`);
} else {
  wrote.push('build/icon.icns                          skipped (iconutil is macOS-only)');
}

console.log(wrote.join('\n'));
