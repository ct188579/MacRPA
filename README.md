<div align="center">

简体中文 · [English](README.en.md)

# MacRPA

<img src="images/icon.png" width="120" alt="MacRPA" />

**把重复的事，交给一条画好的流程。**

[![Version](https://img.shields.io/badge/version-0.1.0-emerald)](https://github.com/ct188579/MacRPA/releases)
[![macOS](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)](https://github.com/ct188579/MacRPA#readme)
[![Tests](https://img.shields.io/badge/tests-926%20passing-green)](https://github.com/ct188579/MacRPA/actions)
[![License](https://img.shields.io/badge/license-AGPL--3.0%20%2B%20Commercial-blue)](LICENSE)

**macOS 原生可视化自动化工作台** —— 拖拽节点连成流程图，可录制、可定时、
可热键触发、可让 AI 帮你搭。本地运行，无服务器、无遥测。

**官网：<https://www.macrpa.cn>**

[官网首页](https://www.macrpa.cn) · [下载](#下载) · [功能](#功能特性) · [技术栈](#技术栈) ·
[许可证与定价](#许可证与定价) · [文档](#文档)

</div>

---

## 简介

MacRPA 是一款面向 macOS 的 **RPA（机器人流程自动化）工作台**：读取其他应用的
辅助功能（AX）元素树，让你把「点击、输入、读表格、浏览器、AI」在画布上连成流程，
也能用 ADB 直接驱动 USB / 无线连接的 Android 手机，
再交给定时任务、全局热键、Webhook 或收到的邮件去触发。基于 **Tauri 2 + Rust**
构建——安装包约 20 MB，无 Electron、无遥测，数据永不离开你的电脑。

| 项目 | 值 |
| --- | --- |
| 当前版本 | v0.1.0 |
| 平台 | macOS 13.0+（Apple Silicon） |
| Bundle ID | `com.macrpa.app` |
| 可用节点 | **116** 个（9 大类，另有 1 个占位节点） |
| 触发器 | **7 种** + `macrpa://` 深链 |
| MCP 插件 | **22** 个一键预设 |
| 安装包大小 | ≈ 20 MB DMG（无 Electron） |
| 后端命令 | 113 个 `#[tauri::command]` 处理器 |
| 单元测试 | **926** 个（`cargo test --workspace` 全绿） |
| 服务器 / 遥测 | 无——完全本地 |
| 许可证 | AGPL-3.0 + 商业双授权（见[许可证与定价](#许可证与定价)） |

---

## 功能特性

### 亮点

- **可视化编排**：拖拽节点连成流程图，支持分支、汇合、并行、循环与子流程；
  `$` 变量补全、50 步撤销重做、**编辑自动保存**（内容与画布位置都会落盘，⌘S 可立即保存）、保存前校验
- **模板库**：17 条官方模板一键复制成流程；画布上任意一条调好的流程也能
  「创建模板」另存，之后从模板库直接复制（不带走定时 / 热键触发器）
- **录制**：录制真实的鼠标 / 键盘操作自动生成流程；录制前会检查「安全输入」状态
- **Android 手机自动化**：通过 ADB 直接控制 USB / 无线连接的手机或平板——
  启动应用、点击控件或坐标、输入、滑动、按键、读取界面文本、截图，
  不需要在手机上安装常驻代理
- **真调试器**：断点支持条件表达式与命中计数，暂停时可修改变量，支持单步 /
  继续 / 从任意节点运行；另有**演练模式**（只解析不执行，零副作用）安全试跑
- **8 种启动方式**：手动、cron 定时（launchd）、文件夹监听、全局热键、
  Webhook、收邮件、登录项、`macrpa://` 深链
- **本地优先**：密钥存入 macOS 钥匙串，流程 / 设置 / 历史都是本地文件，
  OCR 用系统 Vision 框架——完全离线
- **深度 AI 集成**：五类模型（对话 / 生图 / 生视频 / 向量化 / 验证码 OCR）；RPABot
  独立对话页（历史会话、模型切换、**语音输入**），能搭流程也能修流程，
  Agent 循环（观察 → 决策 → 执行 → 交付）
- **可扩展**：22 个 MCP 插件预设一键变成画布节点；一个 JSON 文件即可定义自定义节点

### 节点：116 个可用（9 大类）

| 分类 | 数量 | 示例 |
| --- | --- | --- |
| 界面操作 | 11 | 点击、输入文本、读取文本、拖拽、找图点击、滚动、断言 |
| 数据 | 12 | 设置变量、计算、正则提取、JSON 解析、表格筛选 / 排序 / 去重 / 分组 / 连接、数据库 |
| 控制流 | 8 | 条件、循环、并行、等待直到、跳出 / 继续、Agent 路由 |
| 系统 | 31 | 打开 App、HTTP、WebSocket、SSH、Shell、AppleScript、文件操作、窗口管理、截图、Spotlight、剪贴板、电源控制、压缩 / 解压、文件夹对比、Android 手机操作 |
| 工具 | 13 | M3U8 下载、二维码、随机密码、模拟数据、敏感词检查、站点监测、站点抓取 |
| AI | 15 | AI 对话、AI 生图、AI 生视频、OCR、视觉点击、批量表格处理、Agent（5 个节点）、子 Agent、向量库、百度翻译 |
| 浏览器 | 19 | 打开页面、点击、输入、执行 JS、读取页面、提取表格、请求拦截、网络捕获、视觉回归、Cookie |
| 人机协作 | 6 | 系统通知、Bark 推送、Webhook 推送（企业微信 / 飞书 / Slack）、人工接管、邮件发送 / 接收 |
| 扩展 | 3 | 子流程、MCP 插件调用 |

> 共 117 个条目：**116 个可用** + 1 个占位。「移到废纸篓 / 清倒废纸篓 / 关机 /
> 重启 / 注销 / 发邮件」等破坏性节点，建议先在演练模式里验证。

### 触发器

| 触发器 | 说明 |
| --- | --- |
| 手动 | 从画布运行，或从任意节点开始跑 |
| 定时 | cron 表达式（经 launchd），支持并发策略与重试 |
| 文件夹监听 | 目录里出现新文件时触发 |
| 全局热键 | 系统级快捷键运行流程 |
| Webhook | HTTP 回调触发 |
| 邮件 | 监听 IMAP 邮箱，按主题 / 发件人匹配 |
| 登录项 | 登录时启动 |
| 深链 | `macrpa://` 或 `#flows/<id>` 直接打开流程 |

### Android 手机自动化（ADB）

一个「Android 手机操作」节点覆盖 7 种动作：**启动应用**（包名）、**点击**
（屏幕坐标 / 文本 / 资源 ID / 无障碍描述）、**输入文本**、**滑动**、**按键**
（BACK / HOME / ENTER 等）、**读取界面文本**（可存入变量）、**截图**（可指定保存路径）。

- **准备**：安装 Android SDK Platform-Tools，把 `adb` 放进 PATH；手机开启
  「开发者选项 → USB 调试」，连接后在手机上授权这台电脑。运行 `adb devices`
  确认状态是 `device`（`unauthorized` = 还没授权）
- **选设备**：属性面板会列出 `adb devices` 里的设备，多个设备同时连接时每个节点填各自的序列号；
  USB 与 `adb connect` 的无线调试都支持
- **定位**：按控件定位时走 UIAutomator，控件还没出现会按「等待控件超时」每 400ms 重试；
  游戏 / 自绘界面拿不到控件树时改用坐标点击
- **限制**：`adb shell input text` 对中文、表情和部分特殊字符支持有限；读取文本需要界面
  暴露可访问性节点

### AI

- **五类模型**：对话 / 生图 / 生视频 / 向量化 / 验证码 OCR，各自独立配置端点、模型与 API Key
  （OpenAI 兼容），支持字段级回退
- **AI 助手**：用自然语言搭流程或改流程，感知当前画布；结果直接存进工作区文件夹
- **Agent 节点**：观察 → 决策 → 执行 → 交付循环，子 Agent 交接与记忆
- **视觉**：OCR（系统 Vision，离线）、验证码识别（优先用「验证码模型」看图，没配时回落系统 OCR）、
  视觉点击、AI 生图 / 生视频（需配置对应模型）
- **百度翻译**：通用文本翻译与 LLM 翻译节点

### MCP 与扩展

- **22 个 MCP 插件预设**：filesystem、memory、sqlite、office-excel / word / pdf、
  time、markitdown、sequential-thinking、context7、git、fetch、firecrawl、
  github、tavily、amap、lark、notion、playwright、chrome-devtools、puppeteer……
- 插件市场安装 → 测试连接 → 生成参数可编辑的 `mcp_call` 画布节点
- **自定义节点**：一个 JSON 文件定义新节点；设置里可导入 / 导出

---

## 界面预览

<table>
  <tr>
    <td width="50%" align="center">
      <img src="images/home_zh.png" alt="可视化画布" />
      <br /><sub><b>可视化画布</b> —— 116 个节点拖拽连线，分支 / 循环 / 并行随你搭</sub>
    </td>
    <td width="50%" align="center">
      <img src="images/ai_zh.png" alt="RPABot" />
      <br /><sub><b>RPABot</b> —— 一句话生成完整流程，支持语音输入，坏了还能让它自己修</sub>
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
      <br /><sub><b>官方模板库</b> —— 常见场景开箱即用，也能把当前流程另存为模板</sub>
    </td>
  </tr>
</table>

---

## 下载

从 [Releases](https://github.com/ct188579/MacRPA/releases/latest) 下载
[`MacRPA_0.1.0_aarch64.dmg`](https://github.com/ct188579/MacRPA/releases/latest/download/MacRPA_0.1.0_aarch64.dmg)
（Apple Silicon，macOS 13+）。

> **首次启动**：应用暂未做苹果签名公证，首次打开需要右键 → 打开，
> 或在终端执行 `xattr -cr /Applications/MacRPA.app`。
> 只需要一次——之后的应用内热更新不会再触发 Gatekeeper。

**安装后请授予三项 macOS 权限**（辅助功能 / 屏幕录制 / 自动化）——见
[权限](#权限macos)一节。内置「概览」页会带你逐项排查，并提供「重启应用」按钮。

---

## 系统要求

**硬性要求**：macOS 13.0 或更高，Apple Silicon（`aarch64`）。

> 预编译包目前仅提供 Apple Silicon 版本；暂无 Intel 版（可尝试从源码构建，
> 但该路径未经测试）。

> **macOS 26（Tahoe）已适配**：26+ 截图走 ScreenCaptureKit 原生路径（26 以下用
> 系统 `screencapture`，同样正常）；未授权时明确报错提示授权，不会产出只含壁纸
> 的假截图。如遇异常欢迎提 [Issue](https://github.com/ct188579/MacRPA/issues)。

### 运行时依赖

| 依赖 | 是否必须 | 说明 |
| --- | --- | --- |
| Rust | ❌ 不需要 | 拿到的是编译好的 `.app` |
| Node.js 20+ | ⚠️ 可选 | 仅经 `npx` 启动的 MCP 插件需要（办公三插件已编译进主程序） |
| uv | ⚠️ 可选 | 仅 Python 系 MCP 插件需要 |
| Google Chrome / Edge | ⚠️ 可选 | CDP 模式的浏览器节点（Safari 走系统自带 WebDriver） |
| ffmpeg | ⚠️ 可选 | 仅 M3U8 分片合并 / 转码需要 |
| adb（Android Platform-Tools） | ⚠️ 可选 | 仅「Android 手机操作」节点需要；手机需开启 USB 调试并授权这台电脑 |

其余依赖（curl、openssl、osascript、sqlite3、mdfind 等）macOS 自带。

---

## 权限（macOS）

MacRPA 需要三项系统权限，**缺一不可**：

| 权限 | 用途 | 受影响功能 |
| --- | --- | --- |
| **辅助功能** | 读取 UI 元素树、合成鼠标 / 键盘（CGEvent） | 全部界面自动化节点、窗口管理、Agent |
| **屏幕录制** | 截图用于找图匹配、OCR、视觉能力 | 截图、找图点击、OCR、视觉点击 |
| **自动化** | 通过 Apple Events 控制其他应用 | AppleScript、快捷指令、部分邮件 / Office 操作 |

**要点**：

- 你授权的是安装好的 **`MacRPA.app` 本身**——不是终端，也不是 `node`
- 屏幕录制**重启应用后才生效**（系统按进程启动判定一次）；重新授予辅助功能后
  也建议重启一次
- 每项权限同时用系统 API 和**跨进程能力探测**双重校验；
  「概览 → 权限诊断」页会展示原始判定结果
- 一旦拒绝过，macOS 不会再弹窗询问——请在 系统设置 → 隐私与安全性 里手动开启
  （应用内有直达按钮）

**为什么每次安装都要重新授权？**
应用目前是 ad-hoc 签名，每次构建的签名指纹（CDHash）都会变化，而 macOS 的
权限记录（TCC）绑定在旧指纹上。这是平台机制，不是 bug。用稳定的代码签名证书
签名即可根治：`npm run sign:app`。

---

## 技术栈

### 架构

![MacRPA 系统架构](images/macrpa-architecture.svg)

```
MacRPA
├── src/                    前端（React 18 + TypeScript + Vite）
│   ├── views/              流程库、概览、录制器、定时任务、插件市场、设置……
│   ├── views/canvas/       画布（React Flow）/ 节点渲染 / 检查器 / 文件树
│   ├── components/         抽屉面板、命令面板、变量补全、AI 助手……
│   └── lib/                API 层、节点目录（唯一事实源）、i18n
├── src-tauri/              Tauri 2 壳 + 113 个 #[tauri::command] 处理器
└── crates/
    ├── macrpa-core/        流程模型、执行引擎、表达式、AI、浏览器、MCP、模板、调度
    ├── macrpa-platform/    AX、截图、CGEvent、权限检查、AppKit 桥、钥匙串 FFI
    ├── macrpa-ax/          元素树快照与稳定选择器（打分定位）
    └── macrpa-office/      Excel / Word / PDF 处理
```

### 选型

| 层 | 选型 | 说明 |
| --- | --- | --- |
| 前端 | React 18.3 + TypeScript 5.6 | Vite 5 构建 |
| 画布 | `@xyflow/react`（React Flow 12） | 自定义节点、连线校验、缩放 / 平移 |
| 样式 | Tailwind CSS 4 + Radix UI | shadcn 风格组件（cva / tailwind-merge / cmdk / sonner / lucide-react） |
| 动画 | `motion` | 面板与状态过渡；`prefers-reduced-motion` 下自动降级 |
| 桌面壳 | **Tauri 2**（WKWebView + Rust 后端） | 无 Electron；官方 deep-link / updater / process 插件 |
| Rust workspace | Rust（edition 2021），4 个 crate | 见下表 |
| 存储 | 本地 JSON（`~/Library/Application Support/MacRPA/`） | 流程、设置、运行历史、向量库、自定义节点 |
| 密钥 | macOS 钥匙串（手写 SecItem FFI） | API Key 永不明文落盘 |
| 浏览器自动化 | Chrome / Edge 走 **CDP**；Safari 走 `safaridriver` | 19 个浏览器节点共享一个会话 |
| OCR | 系统 Vision 框架 + 可选验证码模型 | 默认离线；配了「验证码模型」时验证码图片才会发给该端点 |
| AI 接口 | OpenAI 兼容端点 | 五类可配置（对话 / 生图 / 生视频 / 向量化 / 验证码 OCR） |
| 更新 | `tauri-plugin-updater` + **minisign 签名校验** | 校验后原地替换；不重新触发 Gatekeeper |
| i18n | 自研轻量 i18n | 中 / 英 |

### Rust crates

| Crate | 职责 |
| --- | --- |
| `macrpa-core` | 流程模型、执行引擎（条件 / 循环 / 并行 / 子流程 / Agent）、手写表达式引擎、调度、AI 对话 / 生图 / 生视频 / 向量化 / 验证码 OCR、浏览器（CDP + WebDriver）、Android ADB、MCP 客户端、模板、百度翻译 |
| `macrpa-platform` | 辅助功能（AX）、截图（CoreGraphics / CGWindowList）、CGEvent 输入合成、TCC 权限检查与修复、AppKit 桥、钥匙串 FFI |
| `macrpa-ax` | 元素树快照、稳定选择器（打分定位 + 自愈） |
| `macrpa-office` | Excel / Word / PDF 读写 |

值得注意的 Rust 依赖：`reqwest 0.12`、`tokio`、`serde / serde_json`、
`tungstenite`（WebSocket）、`image`（模板匹配）、`qrcode`、`aes / cbc`（HLS 解密）、
`md-5`（翻译签名）、`core-foundation`（钥匙串）。

---

## 从源码构建

```bash
# 前置：Rust 1.80+、Node.js 20+
git clone https://github.com/ct188579/MacRPA.git
cd MacRPA
npm install

npm run tauri:dev      # 开发模式（带 Rust 后端）
npm run tauri:build    # 打包 .app / .dmg
npm run check          # 节点清单契约检查 + TS 类型
cargo test --workspace # 926 个单元测试
```

其他常用命令：

```bash
npm run dev            # 仅前端热更新（浏览器里用 mock 数据）
npm run audit:nodes    # 逐节点可用性审计（依赖、权限、配置）
npm run icon:make -- icon.png   # 从方形源图生成整套应用图标
npm run sign:app       # 用稳定证书签名 .app（终结重复授权）
```

---

## 测试与验证

| 项目 | 结果 |
| --- | --- |
| 单元测试 | **926 通过**（core 749 / app 123 / platform 48 / ax 2 / office 4；11 个 ignored） |
| `npm run check` | 节点清单契约（前端目录 ↔ flow.rs ↔ 引擎 ↔ 文档数字）+ TS 类型 |
| `npm run audit:nodes` | 逐节点可用性审计（依赖、权限、配置） |

---

## 热更新

应用启动时自动检查更新，每个更新包都先经 **minisign 签名校验**（与苹果签名体系
无关），再原地替换 `/Applications/MacRPA.app`。流程与设置不受影响，也不会重新
触发 Gatekeeper。

---

## 已知限制

1. **安全输入**：密码框 / 1Password 激活期间，全局键盘监听会静默失效
   （录制器启动前会检查该状态）
2. **浏览器节点共享一个会话**：19 个浏览器节点驱动同一个浏览器实例；
   用「切换标签页」节点换页签
3. **演练模式例外**：「等待」「等待直到」在演练模式下仍会真实等待
   （否则时序类流程没法验证）
4. **Agent 节点开销大**：Agent 循环会反复调用模型——注意配额与循环上限
5. **Android 输入中文**：`adb shell input text` 对中文、表情支持有限，中文输入建议
   改用手机自带输入法配合坐标点击，或先复制再在手机上粘贴
6. **Intel Mac**：暂无预编译包

---

## 许可证与定价

MacRPA 采用**双授权**：AGPL-3.0 + 商业授权（完整文本见 [LICENSE](LICENSE)）。
按 AGPL 触发场景分档，选适合你的那一档。全部为**一次性买断**：免费版是不限量
的获客入口；商业授权对应的是**分发、集成与合规**三种真实需求。

| 档位 | 价格 | 说明 |
| --- | --- | --- |
| **免费开源** | **¥0**（永久免费） | 个人学习、开源项目、公司内部使用；全功能，修改与分发需遵守 AGPL-3.0 开源 |
| **个人商用** | **¥249**（一次性买断） | 自由职业者、独立开发者；免 AGPL 义务，限 1 名使用者（不限本人设备数） |
| **团队授权 · ≤10 人** | **¥1,499**（一次性买断） | 公司内部商用；全员合规证明（采购与法务直接可用）；免开源义务 |
| **团队授权 · ≤50 人** | **¥3,999**（一次性买断） | 同上 |
| **企业 / OEM** | **¥7,999**（一次性买断） | 集成到自家产品分发、SaaS 化；免 AGPL 义务，代码可自由修改 |

**买断制说明**

- 所有档位均为一次性买断：永久使用，功能更新全免费
- 未购买商业授权时，本软件按 AGPL-3.0 提供——不分发、不对外提供服务即永久免费
  （含公司内部使用）
- 团队授权的核心价值是**全员合规证明**：采购与法务流程直接可用
- 购买后交付《商业授权证书》与《授权协议》，电子版发送

**购买与询价**

邮件请说明所需档位与授权抬头（公司名称或个人姓名），24 小时内回复：

- [ct188579@gmail.com](mailto:ct188579@gmail.com)
- [ct188579@163.com](mailto:ct188579@163.com)

也欢迎通过文末微信 / QQ 二维码直接联系。

---

## 常见问题

**为什么每次安装都要重新授权？**
应用是 ad-hoc 签名，每次构建指纹（CDHash）都会变，而 macOS 的权限记录（TCC）
绑定旧指纹。用稳定证书签名（`npm run sign:app`）即可终结这个循环。

**我的数据会被上传吗？**
不会。流程、设置、历史都在你机器上；密钥进 macOS 钥匙串；零遥测。AI 节点只向
**你自己配置的端点**发请求。

**商用可以免费吗？**
公司内部使用可以：只要不分发、不对外提供服务，按 AGPL-3.0 永久免费——含公司
内部使用。需要付费的场景：再分发、集成进自家产品 / SaaS、或需要免除 AGPL 义务
并拿到合规证明——见[许可证与定价](#许可证与定价)。

**支持 Intel Mac 吗？**
预编译包目前只有 Apple Silicon。Intel 上从源码构建或许能成，但未测试。

**流程是什么格式？能进版本控制吗？**
流程是工作区文件夹里的本地 JSON 文件——对 Git 友好，支持导入 / 导出与快照恢复。

---

## 文档

| 文档 | 内容 |
| --- | --- |
| [在线教程](https://www.macrpa.cn/#/tutorial/introduction) | 官网教程：安装、节点、触发器、实战（中英双语） |
| [功能总览.md](功能总览.md) | 功能地图 + 116 节点全目录 + 自测路线（最全） |
| [docs-content/](docs-content/) | 教程正文与节点参数参考（唯一事实源；加节点 / 插件后手动同步官网与 AI 手册） |
| [LICENSE](LICENSE) | 双授权声明 + AGPL-3.0 全文 |

---

## 参与贡献

欢迎提交 Issue 和 PR。

---

## 免责声明

- 本软件按「原样」提供，不含任何形式的担保；使用风险自负
- 「移到废纸篓 / 清倒废纸篓 / 关机 / 重启 / 注销 / 发邮件 / SSH / Shell」等节点
  具有破坏性或外部副作用——**务必先在演练模式里验证**
- 使用抓取 / 采集节点时，请遵守目标站点 robots.txt 与当地法律
- MacRPA 与 Apple Inc. 无关；macOS 和 Safari 是 Apple Inc. 的商标

---

## 联系与支持

<table>
  <tr>
    <td width="33%" align="center">
      <img src="images/vx_qr.jpg" width="220" alt="微信" />
      <br /><sub><b>微信</b> —— 加好友</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/qq_qr.jpg" width="220" alt="QQ" />
      <br /><sub><b>QQ</b> —— 加好友</sub>
    </td>
    <td width="33%" align="center">
      <img src="images/gift.jpg" width="220" alt="赞赏码" />
      <br /><sub><b>请作者喝杯咖啡 ☕</b> —— 赞赏码</sub>
    </td>
  </tr>
</table>

联系邮箱：

- [ct188579@gmail.com](mailto:ct188579@gmail.com)
- [ct188579@163.com](mailto:ct188579@163.com)

问题反馈与功能建议请到
[GitHub Issues](https://github.com/ct188579/MacRPA/issues)；商业授权与购买询价
也欢迎直接扫码或邮件联系。

完整许可文本见 [LICENSE](LICENSE)（AGPL-3.0 官方全文 + 双授权声明）。

---

<div align="center">

Copyright (c) 2026 MacRPA. 保留所有权利。

简体中文 · [English](README.en.md)

</div>
