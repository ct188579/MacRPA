<!--
  发布前请替换的占位符（全文搜索「待补」与「<OWNER>」）：
  1. <OWNER>            → GitHub 用户名 / 组织名（仓库地址、Releases、Issues）
  2. 截图                → 取消「截图」一节中图片注释，替换为实际路径
  3. 主视觉图（可选）     → 顶部 hero 图
  4. 商业授权联系方式     → 邮箱 / 购买链接（授权费用一节）
  5. 定价数字            → 「授权费用」表中「待补」处
-->

<div align="center">

[English](README.en.md) · **简体中文**

# MacRPA

**把重复的事，交给一条画好的流程。**
**Give the repetitive stuff to a flow you drew once.**

[![Version](https://img.shields.io/badge/version-0.1.0-emerald)]()
[![macOS](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)]()
[![Tests](https://img.shields.io/badge/tests-926%20passing-green)]()
[![License](https://img.shields.io/badge/license-AGPL--3.0%20%2B%20Commercial-blue)](#授权费用)

**macOS 原生可视化自动化工作台** —— 拖拽节点连成流程图，可录制生成、可定时 / 热键 /
Webhook / 邮件触发、可让 AI 帮你搭。单机运行，不依赖服务器，无遥测。

[下载安装](#下载安装) · [核心功能](#核心功能) · [技术栈](#技术栈) · [授权费用](#授权费用) · [文档](#文档)

<!-- 占位：主界面截图（建议 1440×900 以上，Retina 2x 最佳） -->
<!-- ![MacRPA 主界面](docs/screenshots/canvas.png) -->

</div>

---

## 简介

MacRPA 是一台跑在 macOS 上的 **RPA（机器人流程自动化）工作台**：读取其他应用的界面元素树（Accessibility），在画布上把「点击、输入、读表、浏览器、AI」拖成一条流程图，再交给定时任务、全局热键、Webhook 或收到的邮件去触发执行。它由 **Tauri 2 + Rust** 构建，安装包约 11 MB，无 Electron、无遥测、数据不出机器。

| 项 | 值 |
| --- | --- |
| 当前版本 | v0.1.0 |
| 运行平台 | macOS 13.0+（Apple Silicon） |
| Bundle ID | `com.macrpa.app` |
| 可用节点 | **116 个**（9 大类，另有 1 个占位留桩） |
| 触发方式 | **7 种触发器** + `macrpa://` 深链直达 |
| MCP 插件 | **22 个**一键安装预设 |
| 安装包体积 | DMG 约 11 MB（`.app` 无 Electron） |
| 后端命令 | 113 个 `#[tauri::command]` |
| 单元测试 | **926 个**（`cargo test --workspace` 全绿） |
| 服务器 / 遥测 | 无，完全本地运行 |
| 开源协议 | AGPL-3.0 + 商业双授权（见 [授权费用](#授权费用)） |

---

## 核心功能

### 功能亮点

- **可视化编排**：拖节点连线成图，支持分支、汇聚、并行、循环、子流程；`$` 变量补全、50 步撤销重做、画布坐标自动保存、保存前校验
- **录制生成**：录制器记录真实鼠标键盘操作，自动生成流程；开录前检查 Secure Input 状态
- **真调试器**：断点支持条件表达式与命中次数，暂停时可查看 / 修改变量，可单步、继续、从任意节点起跑；另有**演练模式**（只解析不执行）安全预演
- **8 种启动方式**：手动、cron 定时（launchd）、文件夹监听、全局热键、Webhook、邮件触发、开机自启、`macrpa://` 深链
- **本地优先**：密钥进 macOS 钥匙串（Keychain），流程 / 设置 / 历史均为本地文件，OCR 用系统 Vision 框架离线运行
- **AI 深度集成**：四档模型配置（对话 / 生图 / 视频 / 向量）、AI 小助手对话式生成与修复流程、Agent 循环（观察 → 决策 → 动作 → 交付）
- **可扩展**：22 个 MCP 插件预设一键变成画布节点；自定义节点用一份 JSON 定义即可导入

### 节点：116 个可用（9 大类）

| 分类 | 数量 | 代表节点 |
| --- | --- | --- |
| 界面操作 | 11 | 点击、输入文本、读取文本、拖拽、找图点击、滚动、断言 |
| 数据 | 12 | 设置变量、计算、正则提取、JSON 解析、表格过滤 / 排序 / 去重 / 分组汇总 / 连接、数据库 |
| 控制流 | 8 | 条件、循环、并行执行、等待条件、跳出 / 下一轮、Agent 路由 |
| 系统 | 30 | 打开 App、HTTP、WebSocket、SSH、Shell、AppleScript、文件操作、窗口管理、截图、Spotlight、剪贴板、电源控制、压缩 / 解压、目录对比 |
| 工具 | 13 | M3U8 下载、二维码生成、随机密码、测试数据 Mock、敏感词检测、网站连通检测、扒站爬虫 |
| AI | 15 | AI 对话、AI 生图、AI 文生视频、文字识别（OCR）、看图点击、批量处理表格、Agent 智能体（5 种）、子 Agent、向量知识库、百度翻译 |
| 浏览器 | 19 | 打开网页、点击、输入、执行 JS、读取网页、抽取表格、请求拦截、网络抓包、视觉回归、Cookie 管理 |
| 人机协作 | 6 | 系统通知、Bark 推送、Webhook 推送（企微 / 飞书 / Slack）、人工接管、邮件收发 |
| 扩展 | 3 | 子流程、MCP 插件调用 |

> 合计 117 项，其中 **116 个可用**、1 个占位留桩。「移入废纸篓 / 关机 / 重启 / 注销 / 发送邮件」等破坏性节点建议先用演练模式验证。

### 触发方式

| 触发器 | 说明 |
| --- | --- |
| 手动 | 画布「运行」，或从任意节点开始执行 |
| 定时 | cron 表达式（launchd 实现），支持并发策略与失败重试 |
| 文件夹监听 | 目录出现新文件时触发 |
| 全局热键 | 系统级快捷键唤起并运行指定流程 |
| Webhook | HTTP 回调触发 |
| 邮件触发 | 监听 IMAP 邮箱，按主题 / 发件人匹配触发 |
| 登录启动 | 开机自动拉起应用与流程 |
| 深链 | `macrpa://` 或 `#flows/<id>` 直达指定流程 |

### AI 能力

- **四档模型配置**：对话 / 生图 / 视频 / 向量，各自可配端点、模型、API Key（OpenAI 兼容接口），字段级自动回落
- **AI 小助手**：用自然语言生成 / 修改流程，理解当前画布上下文；生成结果直接落盘进左侧工作目录
- **Agent 节点**：观察 → 决策 → 动作 → 交付的循环智能体，支持子 Agent 交接与记忆
- **视觉能力**：OCR（系统 Vision，离线）、看图点击、AI 生图 / 文生视频（需配置对应模型）
- **百度翻译**：通用文本翻译与大模型翻译两个节点

### MCP 与扩展

- **22 个 MCP 插件预设**：filesystem、memory、sqlite、office-excel / word / pdf、time、markitdown、sequential-thinking、context7、git、fetch、firecrawl、github、tavily、amap、lark、notion、playwright、chrome-devtools、puppeteer 等
- 插件市场一键安装 → 立即试连 → 生成 `mcp_call` 画布节点，参数可编辑
- **自定义节点**：一份 JSON 定义新节点，设置页可整份导入 / 导出

---

## 截图

<!-- 占位：以下图片待补，取消注释并替换为实际路径 -->
<!-- ![流程画布](docs/screenshots/canvas.png) -->
<!-- ![AI 小助手](docs/screenshots/assistant.png) -->
<!-- ![节点拾取器](docs/screenshots/app-picker.png) -->
<!-- ![命令面板](docs/screenshots/command-palette.png) -->

*（截图待补）*

---

## 下载安装

从 [Releases](https://github.com/<OWNER>/MacRPA/releases/latest) 下载
[`MacRPA_0.1.0_aarch64.dmg`](https://github.com/<OWNER>/MacRPA/releases/latest/download/MacRPA_0.1.0_aarch64.dmg)（Apple Silicon，macOS 13+）。

> **首次启动**：应用暂未做苹果签名公证，首次打开需要右键 → 打开，或在终端执行
> `xattr -cr /Applications/MacRPA.app`。只需要一次——之后的应用内热更新不会再触发 Gatekeeper 验证。

**安装后需要授权三项 macOS 权限**（辅助功能 / 屏幕录制 / 自动化），详见下一节。应用内「概览」页提供一键排查与「重启 App」引导。

---

## 系统要求

**硬性要求**：macOS 13.0 或更高，Apple Silicon（`aarch64`）。

> 当前预编译包仅提供 Apple Silicon 版本；Intel 机型暂无预编译包（可自行从源码构建，但未经实测）。

### 运行时依赖

| 依赖 | 是否需要 | 说明 |
| --- | --- | --- |
| Rust | ❌ 不需要 | 发行版是编译好的 `.app` |
| Node.js 20+ | ⚠️ 可选 | 仅插件市场里经 `npx` 启动的 MCP 插件需要（办公三插件已编译进主程序） |
| uv | ⚠️ 可选 | 仅 Python 系 MCP 插件需要 |
| Google Chrome / Edge | ⚠️ 可选 | 浏览器节点 CDP 模式需要（Safari 走系统自带 WebDriver） |
| ffmpeg | ⚠️ 可选 | 仅 M3U8 下载的分片合并 / 转码 |

其余依赖（curl、openssl、osascript、sqlite3、mdfind 等）macOS 自带。

---

## 权限说明（macOS）

MacRPA 需要三项系统权限，**缺一不可**：

| 权限 | 用途 | 涉及功能 |
| --- | --- | --- |
| **辅助功能**（Accessibility） | 读取界面元素树、模拟鼠标键盘（CGEvent） | 全部界面操作节点、窗口管理、Agent 智能体 |
| **屏幕录制**（Screen Recording） | 截屏：找图定位、OCR、视觉看图 | 截图、找图点击、文字识别、AI 看图 |
| **自动化**（Automation） | 通过 Apple Events 控制其它 App | AppleScript、快捷指令、部分邮件 / Office 操作 |

**授权要点**：

- 授权对象是**安装后的 `MacRPA.app` 本体**，不是终端、不是 `node`
- 屏幕录制授权后**必须重启 App** 才生效（系统只在进程启动时判定一次）；辅助功能重置授权后同样建议重启
- 三项权限在应用内均有状态检测 + 能力探测（跨进程实测），「概览 → 权限排查」可查看判定明细
- 已拒绝过一次时系统不再弹窗，需到「系统设置 → 隐私与安全性」手动勾选（应用内提供直达按钮）

**为什么每次安装新版本都要重新授权？**
应用目前采用 ad-hoc 签名，签名指纹（CDHash）随每次编译变化，而 macOS 的权限记录（TCC）绑定在旧指纹上——这是系统机制，不是 bug。用固定的代码签名证书签名后即不再重复授权：`npm run sign:app`。

---

## 技术栈

### 总体架构

```
MacRPA
├── src/                    前端（React 18 + TypeScript + Vite）
│   ├── views/              流程库、概览、录制器、定时任务、市场、设置…
│   ├── views/canvas/       画布（React Flow）/ 节点渲染 / 属性面板 / 流程文件树
│   ├── components/         Sheet、命令面板、变量补全、AI 小助手…
│   └── lib/                API 层、节点目录（唯一事实来源）、i18n
├── src-tauri/              Tauri 2 壳 + 113 个 #[tauri::command]
└── crates/
    ├── macrpa-core/        流程模型、执行引擎、表达式、AI、浏览器、MCP、模板、调度
    ├── macrpa-platform/    AX、截图、CGEvent、权限检测、AppKit 桥、钥匙串 FFI
    ├── macrpa-ax/          元素树快照与稳定定位（选择器打分）
    └── macrpa-office/      Excel / Word / PDF 处理
```

### 选型明细

| 层 | 选型 | 说明 |
| --- | --- | --- |
| 前端框架 | React 18.3 + TypeScript 5.6 | Vite 5 构建 |
| 画布 | `@xyflow/react`（React Flow 12） | 自定义节点、连线校验、缩放平移 |
| 样式 | Tailwind CSS 4 + Radix UI | shadcn 风格组件（cva / tailwind-merge / cmdk / sonner / lucide-react） |
| 动效 | `motion` | 面板进出、运行状态反馈；支持 `prefers-reduced-motion` 降级 |
| 桌面壳 | **Tauri 2**（WKWebView + Rust 后端） | 非 Electron；含 deep-link / updater / process 官方插件 |
| Rust 工作区 | Rust（edition 2021）× 4 个 crate | 见下方 crate 职责表 |
| 存储 | 本地 JSON（`~/Library/Application Support/MacRPA/`） | 流程、设置、运行历史、向量库、自定义节点 |
| 密钥 | macOS 钥匙串（手写 SecItem FFI） | API Key 等敏感信息不落明文 |
| 浏览器自动化 | Chrome / Edge **CDP 直连**；Safari 走 `safaridriver` | 19 个浏览器节点共用一条会话 |
| OCR | 系统 Vision 框架 | 离线运行，不上传图片 |
| AI 接口 | OpenAI 兼容 API | 四档模型（对话 / 生图 / 视频 / 向量）可各自配置端点 |
| 更新 | `tauri-plugin-updater` + **minisign 签名校验** | 下载校验后原地替换，不触发 Gatekeeper |
| 国际化 | 自研轻量 i18n | 中文 / English |

### Rust crate 职责

| crate | 职责 |
| --- | --- |
| `macrpa-core` | 流程模型、执行引擎（条件 / 循环 / 并行 / 子流程 / Agent）、手写表达式引擎、定时调度、AI 对话 / 生图 / 视频 / 向量、浏览器（CDP + WebDriver）、MCP 客户端、模板、百度翻译 |
| `macrpa-platform` | 辅助功能（AX）、截图（CoreGraphics / CGWindowList）、CGEvent 键鼠模拟、TCC 权限检测与修复、AppKit 桥、钥匙串 FFI |
| `macrpa-ax` | 元素树快照、稳定选择器（打分定位 + 自愈） |
| `macrpa-office` | Excel / Word / PDF 读写 |

常用 Rust 依赖：`reqwest 0.12`、`tokio`、`serde / serde_json`、`tungstenite`（WebSocket）、`image`（模板匹配）、`qrcode`、`aes / cbc`（HLS 解密）、`md-5`（翻译签名）、`core-foundation`（钥匙串）。

---

## 从源码构建

```bash
# 前置：Rust 1.80+、Node.js 20+
git clone https://github.com/<OWNER>/MacRPA.git
cd MacRPA
npm install

npm run tauri:dev      # 开发模式（带 Rust 后端）
npm run tauri:build    # 打包 .app / .dmg
npm run check          # 节点清单 / 文档同步 / TS 类型 全套校验
cargo test --workspace # 926 个单元测试
```

其它常用命令：

```bash
npm run dev            # 仅前端热更（浏览器里跑 mock 数据）
npm run audit:nodes    # 节点可用性审计（依赖、权限、配置逐项检查）
npm run icon:make -- icon.png   # 从正方形原图生成全套 App 图标
npm run sign:app       # 给 .app 补固定代码签名（终结重复授权问题）
```

---

## 测试与校验

| 项 | 结果 |
| --- | --- |
| 单元测试 | **926 个**通过（core 749 / app 123 / platform 48 / ax 2 / office 4，另有 11 个 ignored） |
| `npm run check` | 节点清单、节点参数文档、文档同步、TS 类型全套校验 |
| `npm run audit:nodes` | 按依赖 / 权限 / 配置逐节点审计可用性 |

---

## 热更新

应用启动后自动检查更新，下载的更新包经 **minisign 签名校验**（与苹果签名无关）后原地替换 `/Applications/MacRPA.app`，流程与设置保留，不会重新触发 Gatekeeper 验证。发版流程见 [docs/热更新指南.md](docs/热更新指南.md)。

---

## 已知限制

1. **macOS 26（Tahoe）截图**：系统截图接口有变更，可能只截到壁纸与菜单栏。缓解：确认屏幕录制已授权并重启 App；仍不行则改用「网页截图」节点，或在 macOS 15 及以下使用
2. **Secure Input**：密码框、1Password 等开启安全输入时，全局键盘监听会静默失效（录制器开录前会检查并提示）
3. **浏览器节点共用一个会话**：19 个浏览器节点操作同一浏览器实例；切标签页请用「切换标签页」节点
4. **演练模式的例外**：「等待 / 等待条件」在演练下仍真实等待（否则时序流程无法验证）
5. **Agent 节点消耗较大**：Agent 循环会多次调用模型，请注意额度与循环上限
6. **Intel 机型**：暂无预编译包

---

## 授权费用

MacRPA 采用 **AGPL-3.0 + 商业双授权** 模式（完整条款见 [LICENSE](LICENSE)）：

| 授权 | 适用对象 | 费用 | 获得什么 |
| --- | --- | --- | --- |
| **个人版** | 个人、非商业用途 | **免费** | 依 AGPL-3.0 使用、修改、再分发；若对外提供网络服务，须按 AGPL-3.0 开源你的修改 |
| **团队版** | 公司 / 团队内部业务使用 | **待补**（按团队规模计费） | 商业授权，免除 AGPL-3.0 开源义务 |
| **企业版** | 全组织部署、对外商业服务 | **待补**（按使用范围计费，可定制条款） | 商业授权 + 定制化授权条款 |

> ⚠️ 表中「待补」为占位，发布前将替换为正式定价。

**规则说明**：

- 两种授权**互斥**，选择其一遵循即可
- 个人版免费的前提是「个人 + 非商业」；公司、团队、组织将其用于内部业务或对外提供商业服务，**必须购买商业授权**
- 购买商业授权后，不再受 AGPL-3.0 开源义务约束
- 分发本软件时必须保留版权声明与许可全文，不得移除或修改原有版权与许可信息

**购买 / 联系**：GitHub Issues（<!-- 占位：替换为购买链接或联系邮箱 --> 待补）。

---

## 常见问题

**Q：为什么每次安装新版本都要重新授权权限？**
A：应用目前是 ad-hoc 签名，每次编译的签名指纹（CDHash）都会变，而 macOS 的权限记录绑定在旧指纹上。这是系统机制。用固定签名证书签名后不再重复授权（`npm run sign:app`）。

**Q：我的数据会被上传吗？**
A：不会。流程、设置、运行历史全部保存在本机，密钥存 macOS 钥匙串，无任何遥测。AI 节点只会把请求发送到**你自己配置的**模型端点。

**Q：可以免费商用吗？**
A：个人版仅限个人非商业用途。公司 / 团队使用需购买商业授权，见 [授权费用](#授权费用)。

**Q：支持 Intel Mac 吗？**
A：当前预编译包仅提供 Apple Silicon 版本；Intel 机型可尝试从源码构建，但未经实测。

**Q：流程文件是什么格式？能进版本控制吗？**
A：流程是本地 JSON 文件（工作目录内），可直接进 Git；支持导入 / 导出与快照恢复。

---

## 文档

| 文档 | 内容 |
| --- | --- |
| [功能总览.md](功能总览.md) | 功能地图 + 116 节点清单 + 自测路线（最全） |
| [docs-content/](docs-content/) | 节点参数参考与教程正文（文档唯一权威源） |
| [docs/热更新指南.md](docs/热更新指南.md) | 热更新的密钥、签名与发布流程 |
| [LICENSE](LICENSE) | 双授权声明 + AGPL-3.0 官方全文 |

---

## 贡献

欢迎提交 Issue 与 Pull Request。

<!-- 占位：贡献指南（CONTRIBUTING.md）与行为准则待补 -->

---

## 免责声明

- 本软件按「现状」（AS IS）提供，不提供任何明示或默示担保；使用后果由使用者自行承担
- 「移入废纸篓 / 清倒废纸篓 / 关机 / 重启 / 注销 / 发送邮件 / SSH / Shell」等节点具有破坏性或外部影响，**请先用演练模式验证再实际执行**
- 使用爬虫 / 抓取类节点时请遵守目标网站的 robots 协议与当地法律法规
- MacRPA 与 Apple Inc. 无任何关联；macOS、Safari 等是 Apple Inc. 的商标

---

<div align="center">

Copyright (c) 2026 MacRPA. All rights reserved.

[English](README.en.md) · **简体中文**

</div>
