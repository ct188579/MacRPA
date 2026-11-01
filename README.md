<div align="center">

# MacRPA

**把重复的事，交给一条画好的流程。**
**Give the repetitive stuff to a flow you drew once.**

[![Version](https://img.shields.io/badge/version-0.1.0-emerald)
[![macOS](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)
[![Tests](https://img.shields.io/badge/tests-926%20passing-green)
[![License](https://img.shields.io/badge/license-AGPL--3.0%20%2B%20Commercial-blue)](#-许可证--license)

**macOS 原生可视化自动化工作台** —— 拖拽节点连成流程图，可录制、可定时、
可热键触发、可让 AI 帮你搭，单机运行，不依赖服务器。

**Visual automation workbench for macOS** — drag nodes onto a canvas, wire them
into flows, trigger by schedule / hotkey / webhook, and let AI build or fix them.
Runs locally, no server.

[下载 Download](#-下载--download) · [功能 Features](#-功能--features) · [文档 Docs](#-文档--docs) · [License](#-许可证--license)

</div>

---

## 中文

### 它是什么

MacRPA 是一台跑在 macOS 上的 **RPA 自动化工作台**：读取其他应用的界面树（AX），
在画布上把「点击、输入、读表、浏览器、AI」连成流程，然后交给定时任务、全局热键、
Webhook 或收到的邮件去触发。Tauri 2 + Rust 构建，安装包 9.5 MB，无 Electron、无遥测。

- **116 个可用节点**：桌面自动化（三级降级点击 + 选择器自愈）、浏览器（CDP 直连 Chrome/Edge + Safari WebDriver）、
  数据库、表格、SSH、邮件、表达式引擎、AI 对话 / 生图 / OCR
- **22 个 MCP 插件**：Notion、GitHub、Playwright、数据库……一键安装成画布节点
- **8 种触发方式**：launchd 定时、文件夹监听、全局热键、登录项、Webhook、收邮件、macrpa:// 链接、手动
- **真调试器**：断点支持条件表达式和命中计数，暂停时能改变量，失败日志告诉你下一步该干什么
- **本地优先**：密钥进 macOS 钥匙串，数据不出机器，OCR 用系统 Vision 离线跑

### 下载

从 [Releases](https://github.com/ct188579/MacRPA/releases/latest) 下载 [`MacRPA_0.1.0_aarch64.dmg`](https://github.com/ct188579/MacRPA/releases/latest/download/MacRPA_0.1.0_aarch64.dmg)（Apple Silicon，macOS 13+）。

> **首次启动**：应用未做苹果签名公证，首次打开需要右键 → 打开，
> 或在终端执行 `xattr -cr /Applications/MacRPA.app`。
> 只需要一次——之后的应用内热更新不会再触发验证。

### 运行时依赖

| 依赖 | 是否需要 | 说明 |
| --- | --- | --- |
| Rust | ❌ 不需要 | 发行的是编译好的 .app |
| Node.js | ⚠️ 可选 | 仅插件市场里走 npx 的 MCP 插件需要（办公三插件已编译进主程序） |
| uv | ⚠️ 可选 | 仅 Python 系 MCP 插件需要 |
| Chrome / Edge | ⚠️ 可选 | 浏览器节点需要（Safari 走系统自带 WebDriver） |

其余依赖（curl、openssl、osascript、sqlite3、mdfind）macOS 自带。

### 热更新

应用启动后自动检查更新，下载前经 **minisign 签名校验**（与苹果签名无关），
原地替换 `/Applications/MacRPA.app`，流程与设置保留，不会重新触发 Gatekeeper。
发版流程见 [docs/热更新指南.md](docs/热更新指南.md)。

### 从源码构建

```bash
# 前置：Rust 1.80+ 与 Node 20+
npm install
npm run tauri:dev      # 开发模式（带 Rust 后端）
npm run tauri:build    # 打包 .app / .dmg
npm run check          # 节点清单 / 文档同步 / TS 类型 全套校验
cargo test --workspace # 926 个单元测试
```

### 文档

| 文档 | 内容 |
| --- | --- |
| [在线教程](https://www.macrpa.cn/#/tutorial/introduction) | 官网教程：安装、节点、触发器、实战（中英双语） |
| [功能总览.md](功能总览.md) | 功能地图 + 节点清单 + 自测路线（最全） |
| `docs-content/` | 教程正文与节点参数参考（`npm run docs:nodes` 生成参数表） |
| [docs/热更新指南.md](docs/热更新指南.md) | 自动更新的密钥、签名与发布流程 |
| [docs/上线评估报告-2026-10-25.md](docs/上线评估报告-2026-10-25.md) | 上线前的评估结论 |

---

## English

### What it is

MacRPA is an **RPA automation workbench** for macOS: it reads other apps'
accessibility trees (AX), lets you wire clicks, typing, tables, browsers and AI
into a flow on a canvas, then hands it to schedules, global hotkeys, webhooks or
inbound email. Built with Tauri 2 + Rust — a 9.5 MB app, no Electron, no telemetry.

- **116 nodes**: desktop automation (three-tier click fallback + selector
  self-healing), browsers (CDP for Chrome/Edge + Safari WebDriver), databases,
  spreadsheets, SSH, email, a hand-written expression engine, AI chat / image / OCR
- **22 MCP plugins**: Notion, GitHub, Playwright, databases — one click to turn
  them into canvas nodes
- **8 trigger types**: launchd schedules, folder watches, global hotkeys, login
  item, webhooks, inbound email, macrpa:// links, manual
- **A real debugger**: breakpoints with conditions and hit counts, editable
  variables while paused, failure logs that tell you what to do next
- **Local-first**: secrets in the macOS Keychain, data stays on your machine,
  OCR runs offline via the system Vision framework

### Download

Grab [`MacRPA_0.1.0_aarch64.dmg`](https://github.com/ct188579/MacRPA/releases/latest/download/MacRPA_0.1.0_aarch64.dmg) from [Releases](https://github.com/ct188579/MacRPA/releases/latest)
(Apple Silicon, macOS 13+).

> **First launch**: the app is not notarized, so right-click → Open, or run
> `xattr -cr /Applications/MacRPA.app` in a terminal. You only do this once —
> in-app hot updates never re-trigger Gatekeeper.

### Runtime dependencies

| Dependency | Needed? | Notes |
| --- | --- | --- |
| Rust | ❌ no | You get a compiled .app |
| Node.js | ⚠️ optional | Only for MCP plugins launched via npx (office plugins are compiled in) |
| uv | ⚠️ optional | Only for Python-based MCP plugins |
| Chrome / Edge | ⚠️ optional | For browser nodes (Safari uses the system WebDriver) |

Everything else (curl, openssl, osascript, sqlite3, mdfind) ships with macOS.

### Hot updates

The app checks for updates on launch and verifies each package with a
**minisign signature** (nothing to do with Apple's signing) before replacing
`/Applications/MacRPA.app` in place — flows and settings survive, and Gatekeeper
is not re-triggered. Release process: [docs/热更新指南.md](docs/热更新指南.md).

### Building from source

```bash
# Prereqs: Rust 1.80+ and Node 20+
npm install
npm run tauri:dev      # dev mode (with the Rust backend)
npm run tauri:build    # bundle .app / .dmg
npm run check          # node inventory / docs sync / TS types
cargo test --workspace # 926 unit tests
```

### Docs

| Doc | Contents |
| --- | --- |
| [Online tutorial](https://www.macrpa.cn/#/tutorial/introduction) | Official tutorial: install, nodes, triggers, recipes (bilingual) |
| [功能总览.md](功能总览.md) | Feature map + node catalog + test route (most complete, in Chinese) |
| `docs-content/` | Tutorial text & node parameter reference (`npm run docs:nodes` regenerates the table) |
| [docs/热更新指南.md](docs/热更新指南.md) | Keys, signing and the release process for auto-updates |

---

## 许可证 / License

**双授权 / Dual-licensed**：

- **个人使用免费 / Free for personal use** — 遵循 [AGPL-3.0](LICENSE) 条款使用、修改与分发；
  若对外提供网络服务，需按 AGPL-3.0 开源你的修改 / Use, modify and redistribute for free
  under [AGPL-3.0](LICENSE); if you offer it as a network service, your modifications
  must be open-sourced under the same terms.
- **团队 / 商业使用 / Team & commercial use** — 需购买商业授权 / requires a paid
  commercial license。联系 / Contact: GitHub Issues。

完整许可文本见 [LICENSE](LICENSE)（AGPL-3.0 官方全文 + 双授权声明）。
Full text in [LICENSE](LICENSE) (official AGPL-3.0 text + the dual-license notice).
