<div align="center">

**English** · [简体中文](README.md)

# MacRPA

<img src="images/icon.png" width="120" alt="MacRPA" />

**Give the repetitive stuff to a flow you drew once.**

[![Version](https://img.shields.io/badge/version-1.0.0-emerald)](https://github.com/ct188579/MacRPA/releases)
[![macOS](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)](https://github.com/ct188579/MacRPA#readme)
[![Tests](https://img.shields.io/badge/tests-932%20passing-green)](https://github.com/ct188579/MacRPA/actions)
[![License](https://img.shields.io/badge/license-AGPL--3.0%20%2B%20Commercial-blue)](LICENSE)

**Visual automation workbench for macOS** — drag nodes onto a canvas and wire them
into flows; record real actions, trigger by schedule / hotkey / webhook / email,
and let AI build or fix flows for you. Runs locally, no server, no telemetry.

**Website: <https://www.macrpa.cn>**

[Website](https://www.macrpa.cn) · [Download](#download) · [Features](#features) · [Tech Stack](#tech-stack) ·
[License & Pricing](#license--pricing) · [Docs](#documentation)

</div>

---

## Introduction

MacRPA is an **RPA (robotic process automation) workbench** for macOS. It reads
other apps' accessibility (AX) element trees, lets you wire "click, type, read
tables, browser, AI" into a flow on a canvas, and can drive Android phones over
USB or wireless ADB as well — then hands execution to schedules, global hotkeys,
webhooks or inbound email. Built with **Tauri 2 + Rust** — the
installer is about 20 MB, no Electron, no telemetry, and your data never leaves
your machine.

| Item | Value |
| --- | --- |
| Current version | v1.0.0 |
| Platform | macOS 13.0+ (Apple Silicon) |
| Bundle ID | `com.macrpa.app` |
| Available nodes | **116** (9 categories, plus 1 placeholder stub) |
| Triggers | **7 trigger types** + `macrpa://` deep links |
| MCP plugins | **20** one-click presets |
| Installer size | ≈ 20 MB DMG (no Electron) |
| Backend commands | 123 `#[tauri::command]` handlers |
| Unit tests | **932** (all green via `cargo test --workspace`) |
| Server / telemetry | None — fully local |
| License | AGPL-3.0 + commercial dual license (see [License & Pricing](#license--pricing)) |

---

## Features

### Highlights

- **Visual orchestration**: drag nodes and wire them into graphs with branches,
  merges, parallelism, loops and sub-flows; `$` variable completion, 50-step
  undo/redo, **autosave** for both flow content and canvas positions (⌘S saves
  immediately), validation before saving
- **Template library**: 17 built-in templates copy into a flow in one click; any
  tuned flow on the canvas can be saved as a template (triggers are not carried
  over) and reused from the library
- **Recording**: record real mouse/keyboard actions and generate a flow
  automatically; checks Secure Input state before recording
- **Android over ADB**: drive a USB or wirelessly connected phone / tablet —
  launch apps, tap a control or coordinate, type, swipe, press keys, read UI
  text, take screenshots; no on-device agent required
- **A real debugger**: breakpoints with conditional expressions and hit counts,
  editable variables while paused, step / continue / run-from-any-node; plus a
  **rehearsal mode** (parse-only, no side effects) for safe dry runs
- **8 ways to start a flow**: manual, cron schedules (launchd), folder watches,
  global hotkeys, webhooks, inbound email, login item, `macrpa://` deep links
- **Local-first**: secrets in the macOS Keychain, flows / settings / history as
  local files, OCR via the system Vision framework — fully offline
- **Deep AI integration**: five model tiers (chat / image / video / embedding /
  captcha OCR), a standalone RPABot chat page (session history, model switching,
  **voice input**) that builds and repairs flows, and Agent loops (observe →
  decide → act → deliver)
- **Extensible**: 20 MCP plugin presets become canvas nodes in one click; define
  custom nodes with a single JSON file

### Nodes: 116 available (9 categories)

| Category | Count | Examples |
| --- | --- | --- |
| UI automation | 11 | click, type text, read text, drag, find-image click, scroll, assert |
| Data | 12 | set variable, compute, regex extract, JSON parse, table filter / sort / dedupe / group / join, database |
| Control flow | 8 | condition, loop, parallel, wait-until, break / continue, agent routing |
| System | 31 | open app, HTTP, WebSocket, SSH, shell, AppleScript, file ops, window management, screenshot, Spotlight, clipboard, power control, zip / unzip, folder diff, Android phone |
| Utilities | 12 | M3U8 download, QR code, random password, mock data, sensitive-word check, site check, site scraper |
| AI | 15 | AI chat, AI image, AI video, OCR, vision click, batch table processing, agent (5 nodes), sub-agent, vector store, Baidu Translate |
| Browser | 19 | open page, click, type, run JS, read page, extract tables, request interception, network capture, visual regression, cookies |
| Human-in-the-loop | 6 | system notification, Bark push, webhook push (WeCom / Feishu / Slack), human takeover, email send / receive |
| Extensions | 2 | sub-flow, MCP plugin call |

> 117 entries in total: **116 usable** + 1 placeholder stub. Destructive nodes
> (move to trash, empty trash, shut down, restart, log out, send email, …)
> should be verified in rehearsal mode first.

### Triggers

| Trigger | Description |
| --- | --- |
| Manual | Run from the canvas, or start from any node |
| Schedule | cron expressions (via launchd), with concurrency policy and retries |
| Folder watch | Fires when a new file appears in a directory |
| Global hotkey | System-wide shortcut to run a flow |
| Webhook | Triggered by an HTTP callback |
| Email | Watches an IMAP mailbox, matches by subject / sender |
| Login item | Launches on login |
| Deep link | `macrpa://` or `#flows/<id>` opens a flow directly |

### Android automation (ADB)

A single "Android phone" node covers 7 actions: **launch app** (package),
**tap** (screen coordinate / text / resource ID / content description), **type**,
**swipe**, **press key** (BACK / HOME / ENTER, …), **read UI text** (into a
variable) and **screenshot** (to a chosen path).

- **Setup**: install Android SDK Platform-Tools and put `adb` on your PATH, enable
  Developer options → USB debugging on the phone, connect and approve the
  authorization prompt. `adb devices` must show `device` (`unauthorized` means
  this computer hasn't been approved yet)
- **Pick a device**: the inspector lists devices from `adb devices`; with several
  phones attached, give each node its own serial. USB and `adb connect` wireless
  debugging both work
- **Locators**: control-based taps/reads use UIAutomator and retry every 400 ms
  until the "wait for control" timeout; games and custom-drawn UIs may expose no
  control tree, so fall back to coordinates
- **Limits**: `adb shell input text` handles Chinese, emoji and some special
  characters poorly; reading text requires accessible nodes

### AI

- **Five model tiers**: chat / image / video / embedding / captcha OCR, each with
  its own endpoint, model and API key (OpenAI-compatible), with field-level fallback
- **RPABot**: a standalone chat page (session history, model switching, **voice
  input**) that builds or modifies flows in natural language, aware of the
  current canvas; results are saved straight into the workspace folder
- **Agent nodes**: observe → decide → act → deliver loops, sub-agent handoff
  and memory
- **Vision**: OCR (system Vision, offline), captcha recognition (uses the
  "Captcha model" to read the image, falling back to system OCR when unset),
  vision-based clicking, AI image / video generation (requires the corresponding model)
- **Baidu Translate**: general text translation and LLM translation nodes

### MCP & extensions

- **20 MCP plugin presets**: filesystem, memory, sqlite, office-excel / word /
  pdf, time, markitdown, sequential-thinking, context7, everything, git, fetch,
  firecrawl, tavily, amap, lark, notion, playwright, chrome-devtools
- Install from the plugin marketplace → test the connection → get an `mcp_call`
  canvas node with editable parameters
- **Custom nodes**: define a new node in a single JSON file; import / export
  from Settings

---

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="images/home_en.png" alt="Visual canvas" />
      <br /><sub><b>Visual canvas</b> — drag 116 node types onto the canvas and wire them into flows</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/ai_en.png" alt="RPABot" />
      <br /><sub><b>RPABot</b> — describe a flow in one sentence; it builds it, takes voice input, and repairs it when it breaks</sub>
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
      <br /><sub><b>Plugin marketplace</b> — 20 MCP plugins, one click to canvas nodes</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/template_en.png" alt="Template library" />
      <br /><sub><b>Template library</b> — ready-made flows for common scenarios</sub>
    </td>
  </tr>
</table>

---

## Download

Grab [`MacRPA_1.0.0_aarch64.dmg`](https://github.com/ct188579/MacRPA/releases/latest/download/MacRPA_1.0.0_aarch64.dmg)
from [Releases](https://github.com/ct188579/MacRPA/releases/latest) (Apple Silicon, macOS 13+).

> **First launch**: the app is not notarized yet, so right-click → Open, or run
> `xattr -cr /Applications/MacRPA.app` in a terminal. You only do this once —
> in-app hot updates never re-trigger Gatekeeper.

**After installing, grant three macOS permissions** (Accessibility / Screen
Recording / Automation) — see the next section. The built-in Overview page walks
you through troubleshooting and offers a "Restart App" button.

---

## System Requirements

**Hard requirement**: macOS 13.0 or later, Apple Silicon (`aarch64`).

> Prebuilt binaries are Apple Silicon only for now; there is no Intel build yet
> (you can try building from source, but that path is untested).

> **macOS 26 (Tahoe) supported**: screenshots on 26+ go through ScreenCaptureKit
> natively (older versions use the system `screencapture`, which behaves fine).
> Without screen-recording permission you get a clear error instead of a
> wallpaper-only snapshot. File an
> [Issue](https://github.com/ct188579/MacRPA/issues) if anything looks off.

### Runtime dependencies

| Dependency | Needed? | Notes |
| --- | --- | --- |
| Rust | ❌ no | You get a compiled `.app` |
| Node.js 20+ | ⚠️ optional | Only for MCP plugins launched via `npx` (the three office plugins are compiled in) |
| uv | ⚠️ optional | Only for Python-based MCP plugins |
| Google Chrome / Edge | ⚠️ optional | Browser nodes in CDP mode (Safari uses the system WebDriver) |
| ffmpeg | ⚠️ optional | Only for M3U8 segment merging / transcoding |
| adb (Android Platform-Tools) | ⚠️ optional | Only for the Android phone node; the phone must enable USB debugging and authorize this computer |

Everything else (curl, openssl, osascript, sqlite3, mdfind, …) ships with macOS.

---

## Permissions (macOS)

MacRPA needs three system permissions, **all of them**:

| Permission | Purpose | Affected features |
| --- | --- | --- |
| **Accessibility** | Read UI element trees, synthesize mouse/keyboard (CGEvent) | All UI automation nodes, window management, agent |
| **Screen Recording** | Screen capture for image matching, OCR, vision | Screenshot, find-image click, OCR, vision click |
| **Automation** | Control other apps via Apple Events | AppleScript, Shortcuts, some email / Office operations |

**Key points**:

- You are authorizing the installed **`MacRPA.app` itself** — not Terminal, not `node`
- Screen Recording takes effect **only after restarting the app** (the system
  decides once per process launch); restarting is also recommended after
  re-granting Accessibility
- Each permission is checked with both the system API and a **cross-process
  capability probe**; the Overview → "Permission diagnostics" page shows the
  raw verdicts
- Once denied, macOS never asks again — enable it manually in
  System Settings → Privacy & Security (the app offers a direct button)

**Why must I re-grant permissions after every install?**
The app is currently ad-hoc signed, so its signature fingerprint (CDHash)
changes with every build, while macOS permission records (TCC) are bound to the
old fingerprint. This is a platform mechanism, not a bug. Sign with a stable
code-signing certificate and the problem goes away: `npm run sign:app`.

---

## Tech Stack

### Architecture

![MacRPA architecture](images/macrpa-architecture-en.svg)

```
MacRPA
├── src/                    Frontend (React 18 + TypeScript + Vite)
│   ├── views/              Flow library, overview, recorder, schedules, market, settings…
│   ├── views/canvas/       Canvas (React Flow) / node rendering / inspector / file tree
│   ├── components/         Sheets, command palette, variable completion, AI assistant…
│   └── lib/                API layer, node catalog (single source of truth), i18n
├── src-tauri/              Tauri 2 shell + 123 #[tauri::command] handlers
└── crates/
    ├── macrpa-core/        Flow model, execution engine, expressions, AI, browser, Android ADB, MCP, templates, scheduling
    ├── macrpa-platform/    AX, screenshots, CGEvent, permission checks, AppKit bridges, Keychain FFI
    ├── macrpa-ax/          Element-tree snapshots & stable selectors (scored locators)
    └── macrpa-office/      Excel / Word / PDF processing
```

### Choices

| Layer | Choice | Notes |
| --- | --- | --- |
| Frontend | React 18.3 + TypeScript 5.6 | Built with Vite 5 |
| Canvas | `@xyflow/react` (React Flow 12) | Custom nodes, edge validation, zoom/pan |
| Styling | Tailwind CSS 4 + Radix UI | shadcn-style components (cva / tailwind-merge / cmdk / sonner / lucide-react) |
| Animation | `motion` | Panel and status transitions; degrades under `prefers-reduced-motion` |
| Desktop shell | **Tauri 2** (WKWebView + Rust backend) | No Electron; official deep-link / updater / process plugins |
| Rust workspace | Rust (edition 2021), 4 crates | See crate table below |
| Storage | Local JSON (`~/Library/Application Support/MacRPA/`) | Flows, settings, run history, vector store, custom nodes |
| Secrets | macOS Keychain (hand-written SecItem FFI) | API keys never stored in plaintext |
| Browser automation | Chrome / Edge via **CDP**; Safari via `safaridriver` | 19 browser nodes share one session |
| OCR | System Vision framework + optional captcha model | Offline by default; captcha images are sent to that endpoint only when a captcha model is configured |
| AI APIs | OpenAI-compatible endpoints | Five configurable tiers (chat / image / video / embedding / captcha OCR) |
| Updates | `tauri-plugin-updater` + **minisign signature verification** | In-place replace after verification; Gatekeeper is not re-triggered |
| i18n | Hand-rolled lightweight i18n | Chinese / English |

### Rust crates

| Crate | Responsibility |
| --- | --- |
| `macrpa-core` | Flow model, execution engine (condition / loop / parallel / sub-flow / agent), hand-written expression engine, scheduling, AI chat / image / video / embedding / captcha OCR, browser (CDP + WebDriver), MCP client, templates, Baidu Translate |
| `macrpa-platform` | Accessibility (AX), screenshots (CoreGraphics / CGWindowList), CGEvent input synthesis, TCC permission checks & repair, AppKit bridges, Keychain FFI |
| `macrpa-ax` | Element-tree snapshots, stable selectors (scored locating + self-healing) |
| `macrpa-office` | Excel / Word / PDF read & write |

Notable Rust dependencies: `reqwest 0.12`, `tokio`, `serde / serde_json`,
`tungstenite` (WebSocket), `image` (template matching), `qrcode`,
`aes / cbc` (HLS decryption), `md-5` (translate signing), `core-foundation`
(Keychain).

---

## Building from Source

```bash
# Prereqs: Rust 1.80+, Node.js 20+
git clone https://github.com/ct188579/MacRPA.git
cd MacRPA
npm install

npm run tauri:dev      # dev mode (with the Rust backend)
npm run tauri:build    # bundle .app / .dmg
npm run check          # node inventory contract + TS types
cargo test --workspace # 932 unit tests
```

Other useful commands:

```bash
npm run dev            # frontend hot reload only (mock data in the browser)
npm run audit:nodes    # per-node availability audit (deps, permissions, config)
npm run icon:make -- icon.png   # generate the full app icon set from a square source
npm run sign:app       # sign the .app with a stable certificate (ends permission re-grants)
```

---

## Testing & Validation

| Item | Result |
| --- | --- |
| Unit tests | **932 passing** (core 756 / app 123 / platform 47 / ax 2 / office 4; 12 ignored) |
| `npm run check` | Node inventory contract (catalog ↔ flow.rs ↔ engine ↔ doc counts) + TS types |
| `npm run audit:nodes` | Per-node availability audit (deps, permissions, config) |

---

## Hot Updates

The app checks for updates on launch and verifies each package with a
**minisign signature** (independent of Apple's signing) before replacing
`/Applications/MacRPA.app` in place. Flows and settings survive, and Gatekeeper
is not re-triggered.

---

## Known Limitations

1. **Secure Input**: global keyboard listening silently stops while a password
   field / 1Password is active (the recorder checks before starting)
2. **Browser nodes share one session**: the 19 browser nodes drive a single
   browser instance; use the "switch tab" node to change tabs
3. **Rehearsal-mode exceptions**: "wait" / "wait until" still really wait in
   rehearsal mode (otherwise timing flows cannot be validated)
4. **Agent nodes are expensive**: agent loops call the model repeatedly — watch
   your quota and loop limits
5. **Android Chinese input**: `adb shell input text` handles Chinese and emoji
   poorly; for CJK text, use the phone's own IME with coordinate taps, or copy
   the text first and paste it on the phone
6. **Intel Macs**: no prebuilt package yet

---

## License & Pricing

MacRPA is **dual-licensed**: AGPL-3.0 + commercial (full text in [LICENSE](LICENSE)).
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

**About the buyout**:

- Every tier is a one-time purchase: perpetual use, all future feature updates free
- Without a commercial license, the software is provided under AGPL-3.0 — as
  long as you neither redistribute it nor offer it as a service, it stays free
  forever, **including internal company use**
- The core value of a team license is the **company-wide compliance
  certificate** — usable directly in procurement & legal workflows
- After purchase you receive the *Commercial License Certificate* and the
  *License Agreement*, delivered electronically
- When redistributing under AGPL-3.0, keep the copyright notice and the full
  license text intact; do not remove or alter the original licensing information

**Purchase / inquiries**: state the tier you need and the licensee name
(company or individual) — replies within 24 hours.

- [ct188579@gmail.com](mailto:ct188579@gmail.com)
- [ct188579@163.com](mailto:ct188579@163.com)

Also reachable via [GitHub Issues](https://github.com/ct188579/MacRPA/issues)
or the WeChat / QQ QR codes in [Contact & Support](#contact--support).

---

## FAQ

**Why must I re-grant permissions after every install?**
The app is ad-hoc signed, so its fingerprint (CDHash) changes with every build
while macOS permission records (TCC) are bound to the old one. Signing with a
stable certificate (`npm run sign:app`) ends the cycle.

**Is my data uploaded anywhere?**
No. Flows, settings and history live on your machine; secrets go to the macOS
Keychain; there is zero telemetry. AI nodes only send requests to **the
endpoints you configure yourself**.

**Can I use it commercially for free?**
Yes for internal company use: as long as you don't redistribute the software or
offer it as a (network) service, it stays free forever under AGPL-3.0 —
including company-internal use. A paid license is needed for redistribution,
bundling into your own product / SaaS, or when you need to be released from
AGPL obligations with a compliance certificate — see [License & Pricing](#license--pricing).

**Do you support Intel Macs?**
Prebuilt packages are Apple Silicon only for now. Building from source on Intel
may work but is untested.

**What format are flows in? Can they go into version control?**
Flows are local JSON files inside your workspace folder — Git-friendly, with
import / export and snapshot restore support.

---

## Documentation

| Document | Contents |
| --- | --- |
| [Online tutorial](https://www.macrpa.cn/#/tutorial/introduction) | Official tutorial: install, nodes, triggers, recipes (bilingual) |
| [docs-content/](docs-content/) | Node parameter reference & tutorial text (single source of truth) |
| [LICENSE](LICENSE) | Dual-license notice + full AGPL-3.0 text |

---

## Contributing

Issues and pull requests are welcome.

---

## Disclaimer

- This software is provided "AS IS", without warranty of any kind; use at your
  own risk
- Nodes such as "move to trash / empty trash / shut down / restart / log out /
  send email / SSH / shell" are destructive or have external effects — **always
  verify them in rehearsal mode first**
- When using scraping / fetching nodes, respect the target site's robots.txt and
  applicable laws
- MacRPA is not affiliated with Apple Inc.; macOS and Safari are trademarks of
  Apple Inc.

---

## Contact & Support

<table>
  <tr>
    <td width="33%" align="center">
      <img src="images/vx_qr.jpg" width="220" alt="WeChat" />
      <br /><sub><b>WeChat</b> — add friend</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/qq_qr.jpg" width="220" alt="QQ" />
      <br /><sub><b>QQ</b> — add friend</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/gift.jpg" width="220" alt="Tip jar" />
      <br /><sub><b>Buy the author a coffee ☕</b> — 请作者喝杯咖啡</sub>
    </td>
  </tr>
</table>

Email:

- [ct188579@gmail.com](mailto:ct188579@gmail.com)
- [ct188579@163.com](mailto:ct188579@163.com)

Bug reports & feature requests go to
[GitHub Issues](https://github.com/ct188579/MacRPA/issues); licensing &
purchase inquiries are also welcome via email or the QR codes above.

---

<div align="center">

Copyright (c) 2026 MacRPA. All rights reserved.

**English** · [简体中文](README.md)

</div>
