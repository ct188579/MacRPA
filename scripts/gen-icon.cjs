// 生成应用图标源文件（1024x1024 PNG），供 `tauri icon` 切图。
// 纯 Node 实现，不依赖任何第三方包。

const fs = require("fs");
const zlib = require("zlib");

const S = 1024;
const SS = 3; // 超采样倍数，用于抗锯齿

function crc32(buf) {
  let c;
  const table = [];
  for (let n = 0; n < 256; n++) {
    c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i++) crc = table[(crc ^ buf[i]) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const t = Buffer.from(type, "ascii");
  const body = Buffer.concat([t, data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}

// ---- 形状定义 ----
const R = 232; // 圆角半径
const PAD = 64; // 边距（macOS 图标需要留白）

function insideRoundedRect(x, y) {
  const x0 = PAD,
    y0 = PAD,
    x1 = S - PAD,
    y1 = S - PAD;
  if (x < x0 || x > x1 || y < y0 || y > y1) return false;
  const cx = Math.min(Math.max(x, x0 + R), x1 - R);
  const cy = Math.min(Math.max(y, y0 + R), y1 - R);
  const dx = x - cx;
  const dy = y - cy;
  return dx * dx + dy * dy <= R * R;
}

// 播放三角（表示"运行流程"）
const T = [
  [418, 322],
  [418, 702],
  [742, 512],
];

function sign(ax, ay, bx, by, cx, cy) {
  return (ax - cx) * (by - cy) - (bx - cx) * (ay - cy);
}

function insideTriangle(x, y) {
  const [a, b, c] = T;
  const d1 = sign(x, y, a[0], a[1], b[0], b[1]);
  const d2 = sign(x, y, b[0], b[1], c[0], c[1]);
  const d3 = sign(x, y, c[0], c[1], a[0], a[1]);
  const hasNeg = d1 < 0 || d2 < 0 || d3 < 0;
  const hasPos = d1 > 0 || d2 > 0 || d3 > 0;
  return !(hasNeg && hasPos);
}

// ---- 渲染 ----
const raw = Buffer.alloc(S * S * 4);

for (let y = 0; y < S; y++) {
  for (let x = 0; x < S; x++) {
    let bgHits = 0;
    let fgHits = 0;
    for (let sy = 0; sy < SS; sy++) {
      for (let sx = 0; sx < SS; sx++) {
        const px = x + (sx + 0.5) / SS;
        const py = y + (sy + 0.5) / SS;
        if (insideRoundedRect(px, py)) {
          bgHits++;
          if (insideTriangle(px, py)) fgHits++;
        }
      }
    }
    const total = SS * SS;
    const bgA = bgHits / total;
    const fgA = fgHits / total;

    // 背景渐变：#4a9eff -> #0a5bd0（左上到右下）
    const t = (x / S) * 0.45 + (y / S) * 0.55;
    let r = Math.round(74 + (10 - 74) * t);
    let g = Math.round(158 + (91 - 158) * t);
    let b = Math.round(255 + (208 - 255) * t);

    // 叠加白色前景
    const a = bgA === 0 ? 0 : Math.min(1, fgA / Math.max(bgA, 0.0001));
    r = Math.round(r * (1 - a) + 255 * a);
    g = Math.round(g * (1 - a) + 255 * a);
    b = Math.round(b * (1 - a) + 255 * a);

    const i = (y * S + x) * 4;
    raw[i] = r;
    raw[i + 1] = g;
    raw[i + 2] = b;
    raw[i + 3] = Math.round(bgA * 255);
  }
}

// ---- 编码 PNG ----
const rawWithFilter = Buffer.alloc(S * (S * 4 + 1));
for (let y = 0; y < S; y++) {
  rawWithFilter[y * (S * 4 + 1)] = 0; // filter: None
  raw.copy(rawWithFilter, y * (S * 4 + 1) + 1, y * S * 4, (y + 1) * S * 4);
}

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(S, 0);
ihdr.writeUInt32BE(S, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA
ihdr[10] = 0;
ihdr[11] = 0;
ihdr[12] = 0;

const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", zlib.deflateSync(rawWithFilter, { level: 9 })),
  chunk("IEND", Buffer.alloc(0)),
]);

fs.writeFileSync(process.argv[2] || "icon-source.png", png);
console.log("written", (png.length / 1024).toFixed(1) + " KB");
