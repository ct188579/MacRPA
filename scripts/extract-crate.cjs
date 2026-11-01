// 手动解压 .crate（gzip + tar），用于绕过 macOS 大小写不敏感文件系统上的
// README.md / Readme.md 冲突。cargo 遇到这种冲突时会尝试删除文件，
// 在某些受限环境下会失败。
//
// 用法: node scripts/extract-crate.cjs <path/to/crate> <dest/dir>

const fs = require("fs");
const path = require("path");
const zlib = require("zlib");

const [cratePath, destDir] = process.argv.slice(2);
if (!cratePath || !destDir) {
  console.error("用法: node extract-crate.cjs <crate> <dest>");
  process.exit(1);
}

const buf = zlib.gunzipSync(fs.readFileSync(cratePath));

let off = 0;
let count = 0;

while (off + 512 <= buf.length) {
  const header = buf.subarray(off, off + 512);
  // 全零块表示归档结束
  if (header.every((b) => b === 0)) break;

  const rawName = header.subarray(0, 100).toString("utf8").replace(/\0.*$/, "");
  const sizeStr = header
    .subarray(124, 136)
    .toString("ascii")
    .replace(/\0.*$/, "")
    .trim();
  const size = parseInt(sizeStr, 8) || 0;
  const type = String.fromCharCode(header[156] || 48);

  off += 512;

  if (rawName) {
    // 去掉顶层目录，例如 static_vcruntime-3.0.0/src/lib.rs -> src/lib.rs
    const parts = rawName.split("/");
    const rel = parts.slice(1).join("/");
    if (rel) {
      const out = path.join(destDir, rel);
      if (type === "5") {
        fs.mkdirSync(out, { recursive: true });
      } else if (type === "0" || type === "\0" || type === "48") {
        fs.mkdirSync(path.dirname(out), { recursive: true });
        fs.writeFileSync(out, buf.subarray(off, off + size));
        count++;
      }
    }
  }

  off += Math.ceil(size / 512) * 512;
}

// 标记为已解压，cargo 会跳过重新解包
fs.writeFileSync(path.join(destDir, ".cargo-ok"), "");
console.log(`extracted ${count} files -> ${destDir}`);
