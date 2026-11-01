#!/usr/bin/env node
/**
 * 三个内置办公插件的**进程级**冒烟：启动 `macrpa-app --mcp <flavor>`，
 * 走 stdio JSON-RPC，跑一遍「写 → 读回」。
 *
 * 为什么单测不够：`crates/macrpa-office` 的测试只覆盖纯函数（表格/CSV 解析、
 * 类型收敛）。而用户踩的坑几乎都在**边界**上——参数名写错（`word_write` 要的是
 * `markdown` 不是 `text`）、stdout 被日志污染导致父进程解析失败、写出去的文件
 * 读不回来。这三类只有真起进程才看得见。
 *
 * 用法：
 *   npm run smoke:office              # 用 target/debug/macrpa-app
 *   npm run smoke:office -- --release # 用 target/release/macrpa-app
 */

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const ROOT = new URL("..", import.meta.url).pathname;
const release = process.argv.includes("--release");
const profile = release ? "release" : "debug";
const BIN = join(ROOT, "target", profile, "macrpa-app");

if (!existsSync(BIN)) {
  console.error(
    `找不到 ${BIN}\n先构建一次：cargo build ${release ? "--release " : ""}-p macrpa-app`,
  );
  process.exit(1);
}

const DIR = mkdtempSync(join(tmpdir(), "mcp-smoke-"));
let failed = 0;

function ok(cond, msg) {
  if (cond) {
    console.log(`  ✓ ${msg}`);
  } else {
    console.log(`  ✗ ${msg}`);
    failed += 1;
  }
}

/** 一个插件进程。stdin 写一行、stdout 读一行，就是这个协议的全文。 */
class Plugin {
  constructor(flavor) {
    this.flavor = flavor;
    this.nextId = 0;
    this.child = spawn(BIN, ["--mcp", flavor], { stdio: ["pipe", "pipe", "pipe"] });
    this.stderr = "";
    this.child.stderr.on("data", (d) => (this.stderr += d.toString()));
    this.lines = createInterface({ input: this.child.stdout });
    this.queue = [];
    this.waiters = [];
    this.lines.on("line", (line) => {
      const w = this.waiters.shift();
      if (w) w(line);
      else this.queue.push(line);
    });
  }

  readLine() {
    if (this.queue.length) return Promise.resolve(this.queue.shift());
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`${this.flavor} 10s 没回包，stderr=${this.stderr}`)), 10_000);
      this.waiters.push((line) => {
        clearTimeout(timer);
        resolve(line);
      });
    });
  }

  async send(method, params) {
    this.nextId += 1;
    const msg = { jsonrpc: "2.0", id: this.nextId, method };
    if (params !== undefined) msg.params = params;
    this.child.stdin.write(JSON.stringify(msg) + "\n");
    const line = await this.readLine();
    let parsed;
    try {
      parsed = JSON.parse(line);
    } catch {
      throw new Error(`${this.flavor} 的 stdout 不是纯 JSON（被日志污染了？）：${line.slice(0, 200)}`);
    }
    return parsed;
  }

  async call(tool, args) {
    const r = await this.send("tools/call", { name: tool, arguments: args });
    if (r.error) throw new Error(`${this.flavor}.${tool} 报错：${JSON.stringify(r.error)}`);
    const res = r.result || {};
    const text = (res.content && res.content[0] && res.content[0].text) || "";
    if (res.isError) throw new Error(`${this.flavor}.${tool} isError：${text}`);
    return { data: res.structuredContent || {}, text };
  }

  close() {
    this.child.stdin.end();
    this.child.kill();
  }
}

async function boot(flavor) {
  const p = new Plugin(flavor);
  const init = await p.send("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "smoke", version: "1" },
  });
  ok(!!init.result, `${flavor} initialize 有 result`);
  ok(init.result?.protocolVersion === "2025-06-18", `${flavor} 协议版本原样回`);

  // 通知没有 id，回了就是 bug（会让父进程的 id 序列错位）
  p.child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
  const pong = await p.send("ping");
  ok(pong.id === 2, `${flavor} 通知没被当成请求回包`);

  const tools = (await p.send("tools/list")).result.tools.map((t) => t.name);
  console.log(`  · ${flavor} 暴露 ${tools.length} 个工具：${tools.join(", ")}`);
  return { p, tools };
}

console.log(`二进制 ${BIN}\n临时目录 ${DIR}`);

// ---------------- Excel：写表 → 读回，重点看类型没被字符串化
{
  console.log("\n[excel]");
  const { p, tools } = await boot("excel");
  for (const t of ["excel_write", "excel_read"]) ok(tools.includes(t), `有 ${t}`);
  const file = join(DIR, "t.xlsx");
  await p.call("excel_write", {
    path: file,
    sheet: "Sheet1",
    rows: [
      ["姓名", "金额"],
      ["张三", 12.5],
      ["李四", 30],
    ],
  });
  ok(existsSync(file), "文件真的落盘了");
  const { data } = await p.call("excel_read", { path: file });
  ok(data.row_count === 3, `读回 3 行（实际 ${data.row_count}）`);
  ok(data.records?.[0]?.["姓名"] === "张三", "records 是对象数组（$row.列名 才有效）");
  ok(data.records?.[1]?.["金额"] === 30, "数字类型没被写成字符串");
  p.close();
}

// ---------------- Word：内容参数叫 markdown，不是 text
{
  console.log("\n[word]");
  const { p, tools } = await boot("word");
  for (const t of ["word_write", "word_read"]) ok(tools.includes(t), `有 ${t}`);
  const file = join(DIR, "t.docx");
  await p.call("word_write", { path: file, markdown: "第一段\n\n第二段：MacRPA 冒烟" });
  ok(existsSync(file), "文件真的落盘了");
  const { data, text } = await p.call("word_read", { path: file });
  ok(((data.text || text) || "").includes("冒烟"), "读回的正文含写入内容");
  p.close();
}

// ---------------- PDF：字体子集化生效 = 体积不炸
{
  console.log("\n[pdf]");
  const { p, tools } = await boot("pdf");
  for (const t of ["pdf_create", "pdf_extract"]) ok(tools.includes(t), `有 ${t}`);
  const file = join(DIR, "t.pdf");
  await p.call("pdf_create", { path: file, markdown: "MacRPA PDF 冒烟测试" });
  ok(existsSync(file), "文件真的落盘了");
  const size = statSync(file).size;
  // 不做子集化时 23 MB 字体整份嵌进去，一行字也是 23 MB
  ok(size < 200_000, `体积正常（${size} 字节，字体子集化生效）`);
  const { data, text } = await p.call("pdf_extract", { path: file });
  ok(((data.text || text) || "").includes("冒烟"), "提取的文本含写入内容");
  p.close();
}

if (failed) {
  console.error(`\n${failed} 项失败`);
  process.exit(1);
}
console.log("\n全部通过");
