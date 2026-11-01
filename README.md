<div align="center">

# MacRPA

<img src="images/icon.png" width="120" alt="MacRPA" />

**把重复的事，交给一条画好的流程。**
**Give the repetitive stuff to a flow you drew once.**

[![Version](https://img.shields.io/badge/version-0.1.0-emerald)](https://github.com/ct188579/MacRPA/releases)
[![macOS](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)](https://github.com/ct188579/MacRPA#readme)
[![Tests](https://img.shields.io/badge/tests-926%20passing-green)](https://github.com/ct188579/MacRPA/actions)
[![License](https://img.shields.io/badge/license-AGPL--3.0%20%2B%20Commercial-blue)](LICENSE)

**macOS 原生可视化自动化工作台** —— 拖拽节点连成流程图，可录制、可定时、
可热键触发、可让 AI 帮你搭，单机运行，不依赖服务器。

**Visual automation workbench for macOS** — drag nodes onto a canvas, wire them
into flows, trigger by schedule / hotkey / webhook, and let AI build or fix them.
Runs locally, no server.

[下载 Download](#下载) · [界面预览 Screenshots](#界面预览) · [文档 Docs](#文档) · [商业授权 Pricing](#商业授权价格表) · [English](README.en.md)

</div>

---

## 中文

### 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="images/home_zh.png" alt="可视化画布" />
      <br /><sub><b>可视化画布</b> —— 116 个节点拖拽连线，分支 / 循环 / 并行随你搭</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/ai_zh.png" alt="AI 小助手" />
      <br /><sub><b>AI 小助手</b> —— 一句话生成完整流程，坏了还能让它自己修</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="images/dashboard_zh.png" alt="概览" />
      <br /><sub><b>概览</b> —— 权限诊断、最近运行与快速开始，一眼见底</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/schedule_zh.png" alt="触发中心" />
      <br /><sub><b>触发中心</b> —— launchd 定时 / 邮件 / Webhook / 全局热键</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="images/marketplace_zh.png" alt="插件市场" />
      <br /><sub><b>插件市场</b> —— 22 个 MCP 插件一键装成画布节点</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/template_zh.png" alt="模板库" />
      <br /><sub><b>官方模板库</b> —— 网页采集、磁盘巡检、OCR 通知等常见场景开箱即用</sub>
    </td>
  </tr>
</table>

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

### 商业授权价格表

按 AGPL 触发场景分档，选适合你的那一档。
全部为**一次性买断**：免费版是不限量的获客入口；商业授权对应的是**分发、集成与合规**三种真实需求。

| 档位 | 价格 | 说明 |
| --- | --- | --- |
| **免费开源** | **¥0**（永久免费） | 个人学习、开源项目、公司内部使用；全功能，修改与分发需遵守 AGPL-3.0 开源 |
| **个人商用** | **¥249**（一次性买断） | 自由职业者、独立开发者；免 AGPL 义务，限 1 名使用者（不限本人设备数） |
| **团队授权 · ≤10 人** | **¥1,499**（一次性买断） | 公司内部商用；全员合规证明（采购与法务直接可用）；免开源义务 |
| **团队授权 · ≤50 人** | **¥3,999**（一次性买断） | 同上 |
| **企业 / OEM** | **¥7,999**（一次性买断） | 集成到自家产品分发、SaaS 化；免 AGPL 义务，代码可自由修改 |

**买断制说明**

- 所有档位均为一次性买断：永久使用，功能更新全免费
- 未购买商业授权时，本软件按 AGPL-3.0 提供——不分发、不对外提供服务即永久免费（含公司内部使用）
- 团队授权的核心价值是**全员合规证明**：采购与法务流程直接可用
- 购买后交付《商业授权证书》与《授权协议》，电子版发送

**贡献换授权**

写教程、提交 PR、翻译文档或制作官方模板，可兑换团队授权——用内容换许可，
和我们一起把 MacRPA 的生态做厚。

**购买与询价**

邮件请说明所需档位与授权抬头（公司名称或个人姓名），24 小时内回复；
也欢迎通过文末微信 / QQ 二维码直接联系。

---

## English

### Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="images/home_en.png" alt="Visual canvas" />
      <br /><sub><b>Visual canvas</b> — drag 116 node types onto the canvas and wire them into flows</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/ai_en.png" alt="AI assistant" />
      <br /><sub><b>AI assistant</b> — describe a flow in one sentence; it builds it, and repairs it when it breaks</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="images/dashboard_en.png" alt="Overview" />
      <br /><sub><b>Overview</b> — permission diagnostics, last runs and quick start</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/schedule_en.png" alt="Triggers" />
      <br /><sub><b>Triggers</b> — launchd schedules / email / webhooks / global hotkeys</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="images/marketplace_en.png" alt="Plugin marketplace" />
      <br /><sub><b>Plugin marketplace</b> — 22 MCP plugins, one click to canvas nodes</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/template_en.png" alt="Template library" />
      <br /><sub><b>Template library</b> — ready-made flows for common scenarios</sub>
    </td>
  </tr>
</table>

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

### Commercial License & Pricing

Tiers follow the scenarios where AGPL obligations would actually trigger — pick
the one that fits you. **All paid tiers are one-time buyouts**: the free tier is
the unlimited funnel; the paid licenses exist for three real needs —
**redistribution, integration and compliance**.

| Tier | Price | Notes |
| --- | --- | --- |
| **Free / open source** | **¥0** — free forever | Personal learning, open-source projects, internal company use. All features; modifications & redistribution must follow AGPL-3.0 |
| **Personal commercial** | **¥249** — one-time | Freelancers & independent developers; released from AGPL obligations; 1 named user (unlimited personal devices) |
| **Team · up to 10 people** | **¥1,499** — one-time | Internal commercial use; company-wide compliance certificate (ready for procurement & legal); no open-source obligations |
| **Team · up to 50 people** | **¥3,999** — one-time | Same as above |
| **Enterprise / OEM** | **¥7,999** — one-time | Ship inside your own product or as SaaS; released from AGPL obligations; free to modify the code |

**About the buyout**

- Every tier is a one-time purchase: perpetual use, all future feature updates free
- Without a commercial license, the software is provided under AGPL-3.0 — as
  long as you neither redistribute it nor offer it as a service, it stays free
  forever, **including internal company use**
- The core value of a team license is the **company-wide compliance
  certificate** — usable directly in procurement & legal workflows
- After purchase you receive the *Commercial License Certificate* and the
  *License Agreement*, delivered electronically

**Contribute instead of paying**

Write tutorials, submit PRs, translate the docs or build official templates —
trade content for a team license, and help us thicken the MacRPA ecosystem.

**Purchase & inquiries**

When emailing, state the tier you need and the licensee name (company or
individual) — replies within 24 hours. You are also welcome to reach out via
the WeChat / QQ QR codes at the bottom of this page.

---

<div align="center">

## 联系与支持 / Contact & Support

<table>
  <tr>
    <td width="33%" align="center">
      <img src="images/vx_qr.jpg" width="220" alt="微信" />
      <br /><sub><b>微信 WeChat</b> —— 加好友 · add friend</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/qq_qr.jpg" width="220" alt="QQ" />
      <br /><sub><b>QQ</b> —— 加好友 · add friend</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/gift.jpg" width="220" alt="赞赏码" />
      <br /><sub><b>请作者喝杯咖啡 ☕</b> —— Buy the author a coffee</sub>
    </td>
  </tr>
</table>

问题反馈与功能建议请到 [GitHub Issues](https://github.com/ct188579/MacRPA/issues)；
商业授权与购买询价也欢迎直接扫码联系。
Bug reports & feature requests go to
[GitHub Issues](https://github.com/ct188579/MacRPA/issues);
commercial licensing inquiries are welcome via the QR codes above.

完整许可文本见 [LICENSE](LICENSE)（AGPL-3.0 官方全文 + 双授权声明）。
Full license text in [LICENSE](LICENSE) (official AGPL-3.0 text + the dual-license notice).

</div>
