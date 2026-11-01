#!/usr/bin/env node
// 用 Chrome DevTools Protocol 做「真交互」截图，不依赖 playwright。
//
// 用法：
//   node scripts/shot.cjs <url> <out.png> [--w=1440] [--h=900] [--wait=600]
//                         [--eval="js"] [--click=x,y] [--click=shift+x,y]
//                         [--click-sel=".css"] [--key=Delete]
//                         [--keydown=Meta] [--keyup=Meta] ...
//
// 多个步骤会**按命令行顺序**执行，每步之间等待 --wait 毫秒。
// --click / --key 走的是 CDP 的真实输入事件，不是 JS 合成事件——
// 这一点很关键：React Flow 的选中、节点拖拽只认真实 pointer 事件，
// `new PointerEvent(...)` 派发出去它不认（isTrusted 之外还有 pointerType 等细节）。
// --click-sel 先取元素中心点，再在中心点发真实鼠标事件。

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");

const CHROME =
  process.env.CHROME_PATH ||
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

/** 常用按键的 key / code / 虚拟键码，够覆盖快捷键验证 */
const KEYS = {
  Delete: { key: "Delete", code: "Delete", vk: 46 },
  Backspace: { key: "Backspace", code: "Backspace", vk: 8 },
  Escape: { key: "Escape", code: "Escape", vk: 27 },
  Enter: { key: "Enter", code: "Enter", vk: 13 },
  Tab: { key: "Tab", code: "Tab", vk: 9 },
  // 修饰键单独列出：⌘ 多选这类交互要「按住不放」再点，
  // React Flow 看的是 keydown 状态而不是鼠标事件的 metaKey
  Meta: { key: "Meta", code: "MetaLeft", vk: 91, mod: 4 },
  Shift: { key: "Shift", code: "ShiftLeft", vk: 16, mod: 8 },
  Control: { key: "Control", code: "ControlLeft", vk: 17, mod: 2 },
  Alt: { key: "Alt", code: "AltLeft", vk: 18, mod: 1 },
};

/** 鼠标修饰键位掩码（CDP 的 Input.dispatchMouseEvent.modifiers） */
const MODS = { alt: 1, ctrl: 2, meta: 4, shift: 8 };

function parseArgs(argv) {
  const out = { url: "", out: "", steps: [], w: 1440, h: 900, wait: 600, port: 9333 };
  const rest = [];
  for (const a of argv.slice(2)) {
    if (a.startsWith("--w=")) out.w = Number(a.slice(4));
    else if (a.startsWith("--h=")) out.h = Number(a.slice(4));
    else if (a.startsWith("--wait=")) out.wait = Number(a.slice(7));
    else if (a.startsWith("--port=")) out.port = Number(a.slice(7));
    else if (a.startsWith("--eval=")) out.steps.push({ kind: "eval", js: a.slice(7) });
    else if (a.startsWith("--click-sel="))
      out.steps.push({ kind: "clickSel", sel: a.slice(12) });
    else if (a.startsWith("--click=")) {
      // --click=700,480 或 --click=shift+700,480（多选验证要带修饰键）
      const [head, ...restParts] = a.slice(8).split("+");
      let modifiers = 0;
      let xy = head;
      if (restParts.length) {
        modifiers = MODS[head] ?? 0;
        xy = restParts.join("+");
      }
      const [x, y] = xy.split(",").map(Number);
      out.steps.push({ kind: "click", x, y, modifiers });
    } else if (a.startsWith("--key=")) out.steps.push({ kind: "key", name: a.slice(6) });
    else if (a.startsWith("--keydown=")) out.steps.push({ kind: "keydown", name: a.slice(10) });
    else if (a.startsWith("--keyup=")) out.steps.push({ kind: "keyup", name: a.slice(8) });
    else rest.push(a);
  }
  out.url = rest[0] || "http://localhost:5183/";
  out.out = rest[1] || "shot.png";
  return out;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitForDevtools(port, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(`http://127.0.0.1:${port}/json/list`);
      const list = await r.json();
      const page = list.find((t) => t.type === "page");
      if (page?.webSocketDebuggerUrl) return page.webSocketDebuggerUrl;
    } catch {
      /* 还没起来 */
    }
    await sleep(200);
  }
  throw new Error("Chrome DevTools 未就绪");
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    ws.addEventListener("message", (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        msg.error ? reject(new Error(JSON.stringify(msg.error))) : resolve(msg.result);
      }
    });
    ws.addEventListener("close", () => {
      for (const { reject } of this.pending.values()) {
        reject(new Error("DevTools 连接已断开"));
      }
      this.pending.clear();
    });
  }
  send(method, params = {}, timeoutMs = 15000) {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`CDP ${method} 超时（${timeoutMs}ms）`));
      }, timeoutMs);
      this.pending.set(id, {
        resolve: (v) => {
          clearTimeout(timer);
          resolve(v);
        },
        reject: (e) => {
          clearTimeout(timer);
          reject(e);
        },
      });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
}

async function main() {
  const opt = parseArgs(process.argv);
  const profile = path.join(os.tmpdir(), `macrpa-shot-${process.pid}`);

  const chrome = spawn(
    CHROME,
    [
      "--headless=new",
      "--disable-gpu",
      // Chrome 自己的沙箱在受限环境（CI、Agent 沙箱）里初始化会失败并直接退出，
      // 关掉它只影响这个临时截图进程，不影响用户日常浏览器
      "--no-sandbox",
      "--disable-dev-shm-usage",
      "--no-first-run",
      "--no-default-browser-check",
      "--hide-scrollbars",
      `--remote-debugging-port=${opt.port}`,
      `--user-data-dir=${profile}`,
      `--window-size=${opt.w},${opt.h}`,
      "--force-device-scale-factor=1",
      "about:blank",
    ],
    { stdio: ["ignore", "ignore", "ignore"] }
  );

  try {
    const wsUrl = await waitForDevtools(opt.port);
    const ws = new WebSocket(wsUrl);
    await new Promise((res, rej) => {
      ws.addEventListener("open", res, { once: true });
      ws.addEventListener("error", rej, { once: true });
    });
    const cdp = new Cdp(ws);

    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: opt.w,
      height: opt.h,
      deviceScaleFactor: 2,
      mobile: false,
    });

    await cdp.send("Page.navigate", { url: opt.url });
    await sleep(1200);

    for (const step of opt.steps) {
      if (step.kind === "eval") {
        const r = await cdp.send("Runtime.evaluate", {
          expression: step.js,
          awaitPromise: true,
          returnByValue: true,
        });
        if (r.exceptionDetails) {
          console.error(
            "eval 出错:",
            r.exceptionDetails.text,
            r.exceptionDetails.exception?.description ?? ""
          );
        } else if (r.result?.value !== undefined) {
          console.log("eval →", JSON.stringify(r.result.value).slice(0, 400));
        }
      } else if (step.kind === "clickSel" || step.kind === "click") {
        let { x, y } = step;
        if (step.kind === "clickSel") {
          const r = await cdp.send("Runtime.evaluate", {
            expression: `(() => {
              const el = document.querySelector(${JSON.stringify(step.sel)});
              if (!el) return null;
              const b = el.getBoundingClientRect();
              return { x: b.left + b.width / 2, y: b.top + Math.min(b.height / 2, 14) };
            })()`,
            returnByValue: true,
          });
          const pt = r.result?.value;
          if (!pt) {
            console.error(`click-sel 找不到元素: ${step.sel}`);
            continue;
          }
          ({ x, y } = pt);
        }
        const base = { x, y, button: "left", clickCount: 1, modifiers: step.modifiers ?? 0 };
        await cdp.send("Input.dispatchMouseEvent", {
          type: "mouseMoved",
          x,
          y,
          buttons: 0,
          modifiers: base.modifiers,
        });
        await cdp.send("Input.dispatchMouseEvent", { type: "mousePressed", ...base, buttons: 1 });
        await cdp.send("Input.dispatchMouseEvent", { type: "mouseReleased", ...base, buttons: 0 });
        console.log(
          `click → (${Math.round(x)}, ${Math.round(y)})${base.modifiers ? ` mods=${base.modifiers}` : ""}`
        );
      } else if (step.kind === "key" || step.kind === "keydown" || step.kind === "keyup") {
        const k = KEYS[step.name];
        if (!k) {
          console.error(`未知按键: ${step.name}（可用 ${Object.keys(KEYS).join(" / ")}）`);
          continue;
        }
        const p = {
          key: k.key,
          code: k.code,
          windowsVirtualKeyCode: k.vk,
          nativeVirtualKeyCode: k.vk,
          modifiers: k.mod ?? 0,
        };
        if (step.kind !== "keyup") {
          await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...p });
        }
        if (step.kind !== "keydown") {
          await cdp.send("Input.dispatchKeyEvent", {
            type: "keyUp",
            ...p,
            modifiers: 0,
          });
        }
        console.log(`${step.kind} → ${k.key}`);
      }
      await sleep(opt.wait);
    }

    const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
    fs.writeFileSync(opt.out, Buffer.from(data, "base64"));
    console.log(`已保存 ${opt.out}`);
    ws.close();
  } finally {
    chrome.kill("SIGKILL");
    try {
      fs.rmSync(profile, { recursive: true, force: true });
    } catch {
      /* ignore */
    }
  }
}

main().catch((e) => {
  console.error(e.message);
  process.exit(1);
});
