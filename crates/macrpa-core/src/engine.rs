//! 流程执行引擎。
//!
//! 执行模型：从 `entry` 出发，按 **节点 → 带标签的边** 依次推进。
//! 条件节点产生 `true`/`false` 标签，其余节点产生 `None`（无条件边）。
//!
//! 设计取舍（v0）：
//! - 目标解析每次重新抓取 AX 树。性能可接受但不高，v1 应加窗口级缓存 +
//!   `AXObserver` 失效通知。
//! - 未实现的节点类型返回 `Unsupported` 而不是静默跳过，避免"看起来跑通了"。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::flow::{
    Backoff, CompareOp, Edge, ErrorPolicy, Flow, MouseButton, Node, NodeId, NodeKind, RetryPolicy,
    Target, WaitState,
};
use crate::geom::{Point, Rect};
use crate::http;
use crate::ports::{AxAction, AxEngine, ElementHandle, ElementSnapshot, WindowOp};
use crate::selector::{ElementView, MatchOutcome};
use crate::value::{Column, DataTable, Value};

/// 单步日志。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub at: String,
    pub node_id: NodeId,
    pub label: String,
    pub node_type: String,
    pub status: StepStatus,
    pub message: String,
    pub duration_ms: u64,
    /// 实际使用的点击降级层级（仅 UI 动作有值）。
    pub tier: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Ok,
    Failed,
    Skipped,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Completed,
    Failed,
    Paused,
    /// 用户主动中止。和 `Failed` 分开：日志里一眼能看出"是我按停的"，不是流程坏了。
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunReport {
    pub flow_id: String,
    pub flow_name: String,
    pub status: RunStatus,
    pub steps: Vec<LogEntry>,
    pub duration_ms: u64,
    pub error: Option<String>,
    /// 流程结束时仍在上下文中的变量（便于调试）。
    pub variables: HashMap<String, Value>,
}

/// 系统通知发送回调的包装。
///
/// 单独包一层只为两件事：让 `RunOptions` 的 `derive(Debug)` 通过
/// （闭包没有 Debug），以及给这个端口一个具名类型方便壳层构造。
#[derive(Clone)]
pub struct Notifier(pub std::sync::Arc<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>);

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Notifier(<callback>)")
    }
}

#[derive(Debug, Clone)]
pub struct RunOptions {
    /// 只做目标解析与断言，不执行写操作（安全演练）。
    pub dry_run: bool,
    /// 最大步数，防止循环写错导致死循环。
    pub max_steps: usize,
    /// AX 树最大深度。
    pub max_depth: usize,
    /// 元素等待的轮询间隔。
    pub poll_interval_ms: u64,
    /// 从指定节点起跑，跳过它全部上游（调试用）。
    ///
    /// 注意：上游节点产生的变量**不会存在**。这不是 bug，是"只跑这一段"的代价。
    /// 引擎会在日志里列出缺失的变量名，让用户立刻知道为什么后面报"变量不存在"。
    pub start_from: Option<String>,
    /// AI 节点用的模型配置。
    ///
    /// 走 opts 而不是让引擎自己去读设置文件：核心层只做纯逻辑，
    /// 配置从哪来（设置文件 / 环境变量 / 测试桩）由调用方决定。
    pub ai: crate::ai::AiConfig,
    /// 生图节点（ai_image）用的配置；留默认 = 沿用 `ai`。
    pub ai_image: crate::ai::AiConfig,
    /// 文生视频节点（ai_video）用的配置；留默认 = 沿用 `ai`。
    pub ai_video: crate::ai::AiConfig,
    /// 验证码 OCR 用的看图模型（设置 → AI → 验证码模型）。
    ///
    /// `None` = 用户没单独配，验证码节点回落到 macOS 自带 OCR。
    /// 单独一档而不是沿用 `ai`：对话档常常是纯文本模型（DeepSeek / Kimi），
    /// 拿它去读图片只会得到 400。
    pub ai_ocr: Option<crate::ai::AiConfig>,
    /// 向量库节点（vector_store）用的配置；留默认 = 沿用 `ai`。
    pub ai_embed: crate::ai::AiConfig,
    /// 百度翻译节点的凭证（设置 → AI → 百度翻译）。
    ///
    /// 单独一个字段而不是塞进 `ai`：它跟大模型端点没有任何关系，
    /// 混在一起会让"我只想配翻译"的用户被迫填一遍 AI 端点。
    pub baidu: crate::baidu::BaiduConfig,
    /// 向量知识库的存储目录（`<数据目录>/vector_store`）。
    /// `None` 时遇到 vector_store 节点直接报错——测试环境不该悄悄写盘。
    pub vector_dir: Option<std::path::PathBuf>,
    /// 本次运行可用的 MCP 插件。**只放启用的**，且同样是"调用方决定从哪读"。
    ///
    /// 放配置而不是端口：MCP 的传输（子进程 / HTTP）本身就是 core 的能力，
    /// 没有需要替换的实现，塞一个 trait 只是多一层转发。
    pub mcp: Vec<crate::mcp::ServerConfig>,
    /// `tools/call` 的超时。抓网页、跑大查询都可能慢，默认值见 [`crate::mcp::DEFAULT_TIMEOUT_SECS`]
    pub mcp_timeout_secs: u64,
    /// 本次运行可用的邮件账号。和 MCP 一样：配置从哪来由调用方决定
    /// （界面读 `email-accounts.json`，测试直接塞桩数据）。
    pub email: Vec<crate::email::Account>,
    /// 发信 / 收信的超时。收信要连两次服务器（搜索 + 取信），别给太紧。
    pub email_timeout_secs: u64,
    /// Bark 推送的全局默认（服务器 / 设备 Key / 分组 / 铃声 / 级别）。
    ///
    /// `bark` 节点的同名字段留空时回落到这里——设备 Key 只有一串，
    /// 每条流程都抄一遍既啰嗦又容易抄错。节点里填了仍然优先，
    /// 这样"临时推到另一台设备"不需要改设置。
    pub bark: crate::bark::BarkConfig,
    /// 本机系统通知的发送端口。`None` = 走 osascript 兜底（测试 / 裸二进制）。
    ///
    /// 为什么是回调而不是 core 直接依赖通知框架：通知归属哪个 App 由进程的
    /// bundle 决定，只有壳层知道该不该走 UNUserNotificationCenter；
    /// core 保持无 UI / 无框架依赖，测试环境也省得真弹通知。
    pub notify: Option<Notifier>,
    /// 可用的群机器人通道（企业微信 / 飞书 / 钉钉 / Slack）。
    ///
    /// 和 Bark 不同的地方：这里存的是**整张表**，因为一个人可能同时配
    /// 「运维群」和「发布群」。`webhook` 节点用 `channel` 字段按 id 挑一个。
    /// 地址本身就是凭证，所以只能从设置里来，节点里不存。
    pub webhooks: Vec<crate::webhook::Channel>,
    /// 用户自定义节点的清单（`custom-nodes.json`）。
    ///
    /// 和 MCP / 邮件一样：**配置从哪来由调用方决定**，核心层不读文件。
    /// 找不到清单里的 id 时节点会明确报错（而不是静默跳过），
    /// 因为"跳过一个节点继续跑"会产出一份看起来成功、实际少了一步的结果。
    pub custom_nodes: Vec<crate::custom_node::CustomNode>,
    /// 覆盖流程入参的值（手动运行弹窗 / Webhook query / 深链 query 填的）。
    ///
    /// 键必须是**流程声明过的入参名**：未声明的键在这里被丢弃——调用方
    /// （尤其 webhook，请求来自外部）不该能凭空注入变量。
    pub param_overrides: std::collections::HashMap<String, Value>,
    /// AI 语义自愈开关（设置 → AI）。默认关：网络调用慢、花钱、结果不可复现，
    /// 只有用户显式打开才让模型参与"认领元素"。
    pub ai_heal: bool,
    /// 中止信号。置为 `true` 后，引擎在**下一个节点边界**停下。
    ///
    /// 用 `Arc<AtomicBool>` 而不是 channel：中止是"一个状态"，不是"一条消息"——
    /// channel 会带来"没人收就阻塞"和"要不要 drain"的问题，而原子量只需读一次。
    /// 放在 `RunOptions` 里，是为了让界面、热键、定时任务三条路径都能用同一份实现
    /// （现在只有界面按钮接上了）。
    ///
    /// 局限见 [`Engine::cancelled`]。
    pub cancel: Option<Arc<AtomicBool>>,
    /// 调试器（断点 / 单步）。`None` = 一路跑完，不做任何暂停检查。
    ///
    /// 和 `cancel` 一样是"共享状态"而不是回调：引擎在节点边界读一次，
    /// 命令层（界面按钮）写一次。用回调会让 core 依赖 AppHandle，测试也就没法跑了。
    pub debug: Option<Arc<crate::debug::Debugger>>,
    /// 运行进度（跑到哪个节点了）。`None` = 不记录，也就没有"当前节点"高亮。
    ///
    /// 和 `debug` 的区别是它**不阻塞**：纯观测，每个节点进出各写一次。
    /// 所以「我不想调试，但想看着它一步步走」也成立。
    pub progress: Option<Arc<crate::progress::Progress>>,
    /// 试跑到这个节点（含）就停，用于「试跑此节点」。
    ///
    /// 和 `start_from` 配成一对：`start_from = X` + `stop_after = X`
    /// 就是"只跑 X 这一个节点"。单独用则是"从头跑到 X 为止"。
    pub stop_after: Option<String>,
    /// `sub_flow` 节点可引用的流程（由调用方把流程库整个塞进来）。
    ///
    /// 引擎是纯逻辑层，读不到磁盘上的流程文件；传进来也就顺带决定了
    /// "子流程只能是已经保存过的流程"，这正是我们要的语义。
    pub sub_flows: Vec<Flow>,
    /// 子流程嵌套深度。调用方不用设，子流程内部会 +1，用来拦住无限递归。
    pub depth: usize,
}

/// 子流程最多嵌套几层。
///
/// 自调用是最容易犯的错（把「清理桌面」拖进「清理桌面」自己里），
/// 靠深度上限拦住比靠"运行到栈溢出"友好得多。
pub const MAX_SUB_DEPTH: usize = 8;

/// 没有浏览器会话时的提示语。
///
/// 抽成常量是因为它出现在两条路径上（普通网页节点、切标签页节点），
/// 文案漂移会让用户以为遇到的是两个不同的问题。
const NEED_BROWSER: &str =
    "还没有浏览器会话：网页节点必须跟在「打开浏览器」节点后面";

/// 把模型/MacOS OCR 的原始回复清洗成验证码。
///
/// 模型即使被要求"只输出字符"，仍可能回 `验证码：AB12`、`AB12。`、
/// `"a b c d"`。这里只留字母/数字/汉字，去掉标点、引号和空白；
/// 取冒号后的最后一段，避免把"验证码："也当成字符。
fn clean_captcha(raw: &str) -> String {
    let tail = raw.trim().rsplit([':', '：']).next().unwrap_or(raw);
    tail.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
}

/// 临时文件离开作用域时清理，包括 `?` 提前返回的错误路径。
struct RemoveFileOnDrop(std::path::PathBuf);

impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            dry_run: false,
            max_steps: 500,
            max_depth: 40,
            poll_interval_ms: 200,
            start_from: None,
            ai: crate::ai::AiConfig::default(),
            ai_image: crate::ai::AiConfig::default(),
            ai_video: crate::ai::AiConfig::default(),
            ai_ocr: None,
            ai_embed: crate::ai::AiConfig::default(),
            baidu: crate::baidu::BaiduConfig::default(),
            vector_dir: None,
            mcp: Vec::new(),
            mcp_timeout_secs: crate::mcp::DEFAULT_TIMEOUT_SECS,
            email: Vec::new(),
            email_timeout_secs: crate::email::DEFAULT_TIMEOUT_SECS,
            bark: crate::bark::BarkConfig::default(),
            notify: None,
            webhooks: Vec::new(),
            custom_nodes: Vec::new(),
            param_overrides: std::collections::HashMap::new(),
            ai_heal: false,
            cancel: None,
            debug: None,
            progress: None,
            stop_after: None,
            sub_flows: Vec::new(),
            depth: 0,
        }
    }
}

pub struct Engine<'a> {
    ax: &'a dyn AxEngine,
    /// OCR 实现。`None` = 当前环境没有（测试、非 macOS），OCR 节点会明确报错。
    ///
    /// 用可选的第二个依赖而不是塞进 `new()`：绝大多数节点用不到 OCR，
    /// 为它改掉所有 `Engine::new(ax, opts)` 的调用点不值得。
    ocr: Option<&'a dyn crate::ports::OcrEngine>,
    /// 浏览器连接工厂。`None` = 浏览器节点会明确报错（单测环境）。
    browser_driver: Option<&'a dyn crate::ports::BrowserDriver>,
    /// 截屏实现。`None` = 走 `screencapture` 命令行兜底。
    capture: Option<&'a dyn crate::ports::ScreenCapturer>,
    /// 系统控制（剪贴板/音量/亮度/锁屏/深色模式）。`None` = 相关节点明确报错。
    system: Option<&'a dyn crate::ports::SystemControl>,
    /// 本次运行打开的浏览器会话。由「打开浏览器」节点建立，
    /// 后续浏览器节点复用；引擎释放时随之关闭（子进程见 browser_child）。
    browser: Option<crate::browser::BrowserSession>,
    /// MacRPA 自己启动的浏览器进程。Drop 里负责收尾，
    /// 附加模式下（用户已在运行的浏览器）这里是 None。
    browser_child: Option<crate::browser::BrowserChild>,
    opts: RunOptions,
    vars: HashMap<String, Value>,
    log: Vec<LogEntry>,
    /// 循环栈。循环体跑到"没有出边"时就回到栈顶继续下一轮，
    /// 这样画布上不需要画回边（DAG 不会退化成环）。
    loops: Vec<LoopFrame>,
    /// 本步是否发生过选择器自愈。执行完一个节点后取走，拼进日志消息。
    heal_note: Option<String>,
}

#[derive(Debug, Clone)]
struct LoopFrame {
    node_id: String,
    body_entry: String,
    /// 已经执行的轮数
    index: u32,
    /// 还要执行几轮
    remaining: u32,
    /// 被遍历的变量名（不含 `$`）
    source: Option<String>,
}

impl<'a> Engine<'a> {
    pub fn new(ax: &'a dyn AxEngine, opts: RunOptions) -> Self {
        Self {
            ax,
            ocr: None,
            browser_driver: None,
            capture: None,
            system: None,
            browser: None,
            browser_child: None,
            opts,
            vars: HashMap::new(),
            log: Vec::new(),
            loops: Vec::new(),
            heal_note: None,
        }
    }

    pub fn with_vars(mut self, vars: HashMap<String, Value>) -> Self {
        self.vars = vars;
        self
    }

    /// 挂上 OCR 实现。不调用时 OCR 节点会返回"当前环境不支持"。
    pub fn with_ocr(mut self, ocr: &'a dyn crate::ports::OcrEngine) -> Self {
        self.ocr = Some(ocr);
        self
    }

    /// 挂上浏览器连接工厂。不调用时浏览器节点会明确报错，而不是静默失败。
    pub fn with_browser(mut self, driver: &'a dyn crate::ports::BrowserDriver) -> Self {
        self.browser_driver = Some(driver);
        self
    }

    /// 挂上原生截屏实现。不调用时截图节点走 `screencapture` 命令行兜底。
    pub fn with_capture(mut self, capture: &'a dyn crate::ports::ScreenCapturer) -> Self {
        self.capture = Some(capture);
        self
    }

    /// 挂上系统控制实现。不调用时剪贴板/系统控制节点会明确报错。
    pub fn with_system(mut self, system: &'a dyn crate::ports::SystemControl) -> Self {
        self.system = Some(system);
        self
    }

    /// 是否已被要求中止。
    ///
    /// **只在节点边界和可中断的等待里检查**，这是刻意的：
    /// - 已经发出去的单次系统调用（一次 `curl`、一次 CDP 请求、一次 `osascript`）
    ///   没法从外部掐断，硬做要引入线程 + kill，代价远大于收益；它们各自有超时，
    /// - 所以最长响应延迟 = 当前节点的剩余耗时。用户看到的是"点了停止，这一秒还在跑"，
    ///   而不是"点了没反应"（日志会立刻多一行"中止"）。
    fn cancelled(&self) -> bool {
        self.opts
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }

    /// 执行整条流程。
    ///
    /// 顶层放到 8MB 栈的线程里跑：`execute()` 的 match 有上百个分支，单帧很大，
    /// 子流程递归 8 层在默认 2MB 的阻塞线程上会直接栈溢出（整个进程 abort），
    /// 深度上限还没机会报错。子流程递归沿用同一线程，不会每层再开一个。
    pub fn run(self, flow: &Flow) -> RunReport {
        if self.opts.depth > 0 {
            return self.run_flow(flow);
        }
        std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name("macrpa-flow".into())
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, move || self.run_flow(flow))
                .expect("创建流程执行线程失败");
            match handle.join() {
                Ok(report) => report,
                Err(payload) => std::panic::resume_unwind(payload),
            }
        })
    }

    fn run_flow(mut self, flow: &Flow) -> RunReport {
        let started = Instant::now();
        // 进度收尾交给 Drop：run() 有七八个提前返回的分支（校验失败、
        // 起跑节点不存在…），逐个补 finish 迟早漏一个，界面就会永远显示"还在跑"。
        let _progress_done = crate::progress::FinishOnDrop::new(self.opts.progress.clone());
        if let Err(e) = flow.validate() {
            self.push_log(
                "-",
                "流程校验",
                "validate",
                StepStatus::Failed,
                e.to_string(),
                0,
                None,
            );
            return RunReport {
                flow_id: flow.id.clone(),
                flow_name: flow.name.clone(),
                status: RunStatus::Failed,
                steps: self.log,
                duration_ms: started.elapsed().as_millis() as u64,
                error: Some(e.to_string()),
                variables: self.vars,
            };
        }

        // 流程入参：声明的 variables 作为初始 $变量，调用方覆盖只认声明过的名字。
        // 放在起跑点分析之前——从中间起跑时，入参应当作"已经存在"的变量。
        for v in &flow.variables {
            let val = self
                .opts
                .param_overrides
                .get(&v.name)
                .cloned()
                .unwrap_or_else(|| v.value.clone());
            // 必填的入参空着就别开跑：延迟到第一个用到它的节点才报错，
            // 用户看到的是"某个节点里变量是空的"，完全想不到是参数没填。
            if v.required && matches!(&val, Value::Str(s) if s.trim().is_empty()) {
                let what = if v.description.trim().is_empty() {
                    format!("${}", v.name)
                } else {
                    format!("${}（{}）", v.name, v.description)
                };
                let msg = format!("必填的流程入参 {what} 没有填值");
                self.push_log(
                    "-",
                    "流程入参",
                    "params",
                    StepStatus::Failed,
                    msg.clone(),
                    0,
                    None,
                );
                return self.fail_report(flow, started, msg);
            }
            self.vars.insert(v.name.clone(), val);
        }

        let mut status = RunStatus::Completed;
        let mut error = None;
        let mut steps = 0usize;

        // 从指定节点起跑：先确认节点存在，再把"跳过了什么、缺什么变量"说清楚。
        // 静默跳过上游是最糟的设计——用户会在三个节点之后才看到"变量不存在"，
        // 却完全不知道为什么。
        if let Some(id) = self.opts.start_from.clone() {
            if flow.node(&id).is_none() {
                let msg = format!("起跑节点 {id} 不存在");
                self.push_log("-", "起跑点", "start_from", StepStatus::Failed, msg.clone(), 0, None);
                return self.fail_report(flow, started, msg);
            }
            let note = start_from_note(flow, &id);
            self.push_log("-", "起跑点", "start_from", StepStatus::Skipped, note, 0, None);
        }

        let mut cursor = self
            .opts
            .start_from
            .clone()
            .unwrap_or_else(|| flow.entry.clone());

        loop {
            // 中止检查放在最前面：循环体每轮都会回到这里，
            // 所以一个 500 轮的循环点停止后最多再跑完当前节点就停。
            if self.cancelled() {
                status = RunStatus::Cancelled;
                error = Some("已按用户请求中止".into());
                self.push_log(
                    "-",
                    "已中止",
                    "cancel",
                    StepStatus::Skipped,
                    "用户点了停止，未执行的节点全部跳过".into(),
                    0,
                    None,
                );
                break;
            }

            if steps >= self.opts.max_steps {
                status = RunStatus::Failed;
                error = Some(format!("超过最大步数限制 {}", self.opts.max_steps));
                break;
            }
            steps += 1;

            let Some(node) = flow.node(&cursor) else {
                status = RunStatus::Failed;
                error = Some(format!("节点 {cursor} 不存在"));
                break;
            };

            // 断点 / 单步：在**执行前**停下。
            // 位置很关键——停下来时这个节点还没产生副作用，
            // 用户在面板里看到的变量也正好是"它要用到的输入"。
            if let Some(dbg) = self.opts.debug.as_ref() {
                // 条件断点的表达式在这里求值：借用关系决定了它必须在 hit 之前算
                // ——hit 拿走的是 vars 的只读引用，求值也只读，互不打架。
                let decision = dbg.hit(&node.id, &self.vars, &|expr| {
                    self.eval_cond(expr).ok()
                });
                match decision {
                    crate::debug::Decision::Cancel => {
                    status = RunStatus::Cancelled;
                    error = Some("调试中按了停止".into());
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Skipped,
                        "停在断点上时按了停止，这个节点没有执行".into(),
                        0,
                        None,
                    );
                    break;
                    }
                    crate::debug::Decision::Log(msg) => {
                        // 日志断点：写一行就继续。status 是 Skipped——
                        // 这一行不是节点执行，不该进"已跑完"的绿色高亮。
                        self.push_log(
                            &node.id,
                            &node.label,
                            "debug_log",
                            StepStatus::Skipped,
                            msg,
                            0,
                            None,
                        );
                    }
                    crate::debug::Decision::Paused(edits) => {
                        // 暂停期间用户改的变量写回引擎：改动从这里开始生效，
                        // 当前节点用的就是改后的值
                        for (k, v) in edits {
                            self.vars.insert(k, v);
                        }
                    }
                    crate::debug::Decision::Continue => {}
                }
            }

            let begin = Instant::now();
            // 进度：告诉界面"轮到它了"。放在断点检查**之后**：
            // 停在断点上时还没开始执行，高亮应该留在上一个节点上，
            // 而不是先把光标挪过去再停（那会让人以为这一步已经跑了）。
            if let Some(p) = self.opts.progress.as_ref() {
                p.enter(&node.id);
            }
            self.heal_note = None;
            let outcome = self.run_with_retry(flow, node);
            let dur = begin.elapsed().as_millis() as u64;
            if let Some(p) = self.opts.progress.as_ref() {
                p.leave(&node.id, outcome.is_ok());
            }
            let healed = self.heal_note.take();

            match outcome {
                Ok(NodeOutcome::Next { label, message, tier }) => {
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Ok,
                        with_heal(message, &healed),
                        dur,
                        tier,
                    );
                    if self.stop_after_hit(node) {
                        status = RunStatus::Paused;
                        break;
                    }
                    match next_node(flow, &node.id, label.as_deref()) {
                        Some(next) => cursor = next,
                        None => match self.advance_loop(flow) {
                            Some(next) => cursor = next,
                            None => break,
                        },
                    }
                }
                Ok(NodeOutcome::JumpTo(target, message)) => {
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Ok,
                        message,
                        dur,
                        None,
                    );
                    // 跳转节点也算"跑完了它自己"：试跑到这里就停，不要跳到目标去
                    if self.stop_after_hit(node) {
                        status = RunStatus::Paused;
                        break;
                    }
                    cursor = target;
                }
                Ok(NodeOutcome::AfterLoop(loop_id, message)) => {
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Ok,
                        message,
                        dur,
                        None,
                    );
                    if self.stop_after_hit(node) {
                        status = RunStatus::Paused;
                        break;
                    }
                    // 从循环节点的出边继续；没有出边就走外层的循环推进，
                    // 这样"嵌套循环里 break 内层"能自然地回到外层下一轮。
                    cursor = match next_node(flow, &loop_id, None) {
                        Some(next) => next,
                        None => match self.advance_loop(flow) {
                            Some(next) => next,
                            None => break,
                        },
                    };
                }
                Ok(NodeOutcome::Paused { message }) => {
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Paused,
                        with_heal(message, &healed),
                        dur,
                        None,
                    );
                    status = RunStatus::Paused;
                    break;
                }
                Err(e) => {
                    // 中止不是失败：不能走 on_error 策略。
                    // 否则节点设了「继续执行」时按停止，流程会接着往下跑，
                    // 用户会以为按钮没生效。
                    let cancelled = matches!(e, CoreError::Cancelled(_));
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        if cancelled {
                            StepStatus::Skipped
                        } else {
                            StepStatus::Failed
                        },
                        with_heal(e.to_string(), &healed),
                        dur,
                        None,
                    );
                    if cancelled {
                        status = RunStatus::Cancelled;
                        error = Some(e.to_string());
                        break;
                    }
                    match &node.on_error {
                        ErrorPolicy::Abort => {
                            status = RunStatus::Failed;
                            error = Some(e.to_string());
                            break;
                        }
                        ErrorPolicy::Continue => {
                            // 优先走 error 边，否则走默认出边
                            if let Some(next) = next_node(flow, &node.id, Some("error"))
                                .or_else(|| next_node(flow, &node.id, None))
                            {
                                cursor = next;
                            } else {
                                break;
                            }
                        }
                        ErrorPolicy::Goto(target) => {
                            cursor = target.clone();
                        }
                    }
                }
            }
        }

        RunReport {
            flow_id: flow.id.clone(),
            flow_name: flow.name.clone(),
            status,
            steps: self.log,
            duration_ms: started.elapsed().as_millis() as u64,
            error,
            variables: self.vars,
        }
    }

    // ---------------------------------------------------------------- 节点分发

    /// 按节点的 `retry` 策略执行，失败重试。
    ///
    /// 重试字段以前只是流程文件里的死数据（定义了但引擎从不读），
    /// 而"元素还没出现"是网页/界面自动化最常见的失败原因——一次失败就中止，
    /// 等于把等待成本转嫁给用户手工加「等待」节点。这里把策略真正接上：
    /// - 中止（`Cancelled`）不重试：那是用户按了停止，再跑一遍毫无意义
    /// - 演练模式不重试：演练就是为了快速暴露问题，不该被重试拖慢
    /// - 每次失败都写一条日志，用户能看到"第 2/3 次"而不是结果凭空成功
    fn run_with_retry(&mut self, flow: &Flow, node: &Node) -> CoreResult<NodeOutcome> {
        let attempts = node.retry.max_attempts.max(1);
        if attempts == 1 || self.opts.dry_run {
            return self.exec_node(flow, node);
        }
        let mut attempt = 1;
        loop {
            match self.exec_node(flow, node) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if matches!(e, CoreError::Cancelled(_)) || attempt >= attempts {
                        return Err(e);
                    }
                    let wait = retry_delay_ms(&node.retry, attempt);
                    self.push_log(
                        &node.id,
                        &node.label,
                        node.kind.type_name(),
                        StepStatus::Failed,
                        format!("第 {attempt}/{attempts} 次失败，{wait}ms 后重试：{e}"),
                        0,
                        None,
                    );
                    // 分片睡，保证按下停止能在 100ms 内生效
                    let mut left = wait;
                    while left > 0 {
                        if self.cancelled() {
                            return Err(CoreError::Cancelled("已中止".into()));
                        }
                        let step = left.min(100);
                        std::thread::sleep(Duration::from_millis(step));
                        left -= step;
                    }
                    if self.cancelled() {
                        return Err(CoreError::Cancelled("已中止".into()));
                    }
                    attempt += 1;
                }
            }
        }
    }

    /// 打开浏览器。抽成独立方法：它是 exec_node 里局部变量最多的分支，
    /// 留在 match 里会把整个 exec_node 的栈帧撑大（子流程递归时尤其明显）。
    fn exec_browser_open(
        &mut self,
        browser: &Option<String>,
        headless: &bool,
        port: &u16,
        profile: &Option<String>,
        url: &Option<String>,
        keep_open: &bool,
        user_agent: &Option<String>,
        viewport: &Option<String>,
        locale: &Option<String>,
        proxy: &Option<String>,
    ) -> CoreResult<NodeOutcome> {
        let profile = profile.as_ref().map(|p| self.resolve_text(p));
        let url = url.as_ref().map(|u| self.resolve_text(u));
        let user_agent = user_agent
            .as_ref()
            .map(|u| self.resolve_text(u))
            .filter(|s| !s.trim().is_empty());
        let viewport = viewport
            .as_ref()
            .map(|v| self.resolve_text(v))
            .filter(|s| !s.trim().is_empty());
        let locale = locale
            .as_ref()
            .map(|v| self.resolve_text(v))
            .filter(|s| !s.trim().is_empty());
        let proxy = proxy
            .as_ref()
            .map(|v| self.resolve_text(v))
            .filter(|s| !s.trim().is_empty());
        // 端口写 0 = 自动挑一个空闲端口：多流程并行时互不干扰
        let port = if *port == 0 {
            crate::browser::free_debug_port()?
        } else {
            *port
        };

        // Safari 不是"另一个 Chromium"，它连协议都不一样：没有 CDP、没有调试
        // 端口、没有 /json/list、没有无头模式。所以在这里就分流，不往下走
        // 启动参数那一套——否则用户会看到"浏览器启动后立刻退出"这种误导性报错。
        let safari = browser
            .as_deref()
            .map(crate::webdriver::is_safari)
            .unwrap_or(false);

        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(if safari {
                format!(
                    "[演练] 将{} Safari（safaridriver 端口 {port}）",
                    if crate::browser::port_listening(port) {
                        "连接已运行的"
                    } else {
                        "启动"
                    }
                )
            } else {
                format!(
                    "[演练] 将{}浏览器（调试端口 {port}，{}）",
                    if crate::browser::port_listening(port) {
                        "连接已运行的"
                    } else {
                        "启动"
                    },
                    if *headless { "无头模式" } else { "有界面" }
                )
            }));
        }

        if safari {
            let ignored = profile.is_some()
                || user_agent.is_some()
                || viewport.is_some()
                || locale.is_some()
                || proxy.is_some();
            return self.open_safari(port, url.as_deref(), *keep_open, *headless, ignored);
        }

        let driver = self.browser_driver.ok_or_else(|| {
            CoreError::Unsupported("当前环境不支持浏览器自动化".into())
        })?;

        let mut msg = if crate::browser::port_listening(port) {
            format!("已连接 {port} 端口上正在运行的浏览器")
        } else {
            let binary = crate::browser::find_browser_binary(browser.as_deref())?;
            let child = crate::browser::spawn_browser(
                &binary,
                &crate::browser::LaunchOptions {
                    headless: *headless,
                    port,
                    profile: profile.as_deref(),
                    user_agent: user_agent.as_deref(),
                    viewport: viewport.as_deref(),
                    locale: locale.as_deref(),
                    proxy: proxy.as_deref(),
                },
            )?;
            let name = binary.rsplit('/').next().unwrap_or(&binary).to_string();
            self.browser_child =
                Some(crate::browser::BrowserChild::new(child, *keep_open));
            format!("已启动 {name}（调试端口 {port}）")
        };

        let mut session = crate::browser::BrowserSession::attach(driver, port)?;
        // 附加模式下启动参数用不上，这三项改走 CDP 覆盖，
        // 保证"连已有浏览器"时 UA / 语言 / 视口也一致。
        if let Some(ua) = user_agent.as_deref() {
            session.call(
                "Network.setUserAgentOverride",
                &serde_json::json!({
                    "userAgent": ua,
                    "acceptLanguage": locale.clone().unwrap_or_default(),
                })
                .to_string(),
            )?;
        }
        if let Some(l) = locale.as_deref() {
            session.call(
                "Emulation.setLocaleOverride",
                &serde_json::json!({ "locale": l }).to_string(),
            )?;
        }
        if let Some(size) = viewport.as_deref() {
            if let Some((w, h)) = crate::browser::parse_viewport(size) {
                session.call(
                    "Emulation.setDeviceMetricsOverride",
                    &serde_json::json!({
                        "width": w, "height": h, "deviceScaleFactor": 1, "mobile": false,
                    })
                    .to_string(),
                )?;
            } else {
                return Err(CoreError::Other(format!(
                    "视口写法不对：{size}（应形如 1280x800）"
                )));
            }
        }
        if let Some(u) = url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let title = session.navigate(u, 15_000)?;
            msg.push_str(&format!("，已打开 {u}（{title}）"));
        }
        self.browser = Some(session);
        Ok(NodeOutcome::ok(msg))
    
    }

    /// Safari 的打开流程（`safaridriver` + W3C WebDriver）。
    ///
    /// 与 Chrome 的差别不是"少几个参数"，而是**整套协议不同**。这里能做的是
    /// 把不生效的字段一次说清楚，而不是让用户填完发现没反应。
    fn open_safari(
        &mut self,
        port: u16,
        url: Option<&str>,
        keep_open: bool,
        headless: bool,
        ignored: bool,
    ) -> CoreResult<NodeOutcome> {
        let mut notes: Vec<&str> = Vec::new();
        if headless {
            notes.push("Safari 没有无头模式，已按有界面运行");
        }
        if ignored {
            notes.push("Safari 不支持自定义用户目录 / UA / 视口 / 语言 / 代理，这几项已忽略");
        }

        let mut msg = if crate::browser::port_listening(port) {
            format!("已连接 {port} 端口上正在运行的 safaridriver")
        } else {
            let child = crate::webdriver::spawn_safaridriver(port)?;
            self.browser_child = Some(crate::browser::BrowserChild::new(child, keep_open));
            format!("已启动 Safari（safaridriver 端口 {port}）")
        };

        let mut session = match crate::browser::BrowserSession::attach_webdriver(port) {
            Ok(s) => s,
            Err(e) => {
                // 会话没建起来就把刚拉起的 safaridriver 收掉，
                // 否则它一直占着端口，下一次运行会撞上"已有会话"
                self.browser_child = None;
                return Err(e);
            }
        };
        if let Some(u) = url.map(str::trim).filter(|s| !s.is_empty()) {
            let title = session.navigate(u, 15_000)?;
            msg.push_str(&format!("，已打开 {u}（{title}）"));
        }
        self.browser = Some(session);
        if !notes.is_empty() {
            msg.push_str(&format!("。注意：{}", notes.join("；")));
        }
        Ok(NodeOutcome::ok(msg))
    }

    /// 执行一个用户自定义节点。
    ///
    /// 三种执行器共用同一套取值流程，顺序**不能反**：
    /// 1. `render_template` 查**流程变量**（`$result`）；
    /// 2. `fill_fields` 查**节点字段**（`$sku`）。
    ///
    /// 反过来的话，字段值里带一个 `$` 会被当成变量再展开一次——用户填的是
    /// 密码 / 模板文本时，这一步会把它悄悄改掉。
    fn exec_custom(
        &mut self,
        def: &crate::custom_node::CustomNode,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> CoreResult<NodeOutcome> {
        use crate::custom_node::{fill_fields, into_name, run_with_timeout, Exec};

        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(format!(
                "[演练] 将执行自定义节点「{}」（{}）",
                def.label,
                def.summary()
            )));
        }

        // 结果存到哪个变量：`into` 里可能是字面量，也可能是 `$字段`
        let store_into = |into: &Option<String>, engine: &Self| -> String {
            match into {
                Some(raw) => into_name(&engine.custom_text(raw, args), args),
                None => String::new(),
            }
        };

        match &def.exec {
            Exec::Shell {
                program,
                args: argv,
                cwd,
                timeout_secs,
                into,
            } => {
                let program = self.custom_text(program, args);
                if program.trim().is_empty() {
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」没有填要运行的命令",
                        def.label
                    )));
                }
                let mut cmd = std::process::Command::new(program.trim());
                for a in argv {
                    cmd.arg(self.custom_text(a, args));
                }
                if let Some(dir) = cwd {
                    let dir = crate::paths::expand_tilde(&self.custom_text(dir, args));
                    if !dir.trim().is_empty() {
                        cmd.current_dir(dir);
                    }
                }
                let out = run_with_timeout(cmd, *timeout_secs)?;
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let detail = if stderr.is_empty() { stdout } else { stderr };
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」执行失败（退出码 {}）：{}",
                        def.label,
                        out.status.code().unwrap_or(-1),
                        detail.chars().take(300).collect::<String>()
                    )));
                }
                let target = store_into(into, self);
                if !target.is_empty() {
                    self.vars
                        .insert(target.clone(), Value::Str(stdout.clone()));
                }
                Ok(NodeOutcome::ok(format!(
                    "自定义节点「{}」完成（输出 {} 字节{}）",
                    def.label,
                    stdout.len(),
                    if target.is_empty() {
                        String::new()
                    } else {
                        format!("，存到 ${target}")
                    }
                )))
            }

            Exec::Http {
                method,
                url,
                body,
                headers,
                timeout_secs,
                into,
            } => {
                let method = self.custom_text(method, args).to_uppercase();
                let url = self.custom_text(url, args);
                if url.trim().is_empty() {
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」没有填接口地址",
                        def.label
                    )));
                }
                let body = body.as_deref().map(|b| self.custom_text(b, args));
                let hs: Vec<String> = headers.iter().map(|h| self.custom_text(h, args)).collect();
                let resp = crate::http::request(
                    &method,
                    url.trim(),
                    body.as_deref(),
                    &hs,
                    *timeout_secs,
                )?;
                let target = store_into(into, self);
                if !target.is_empty() {
                    self.vars
                        .insert(target.clone(), Value::Str(resp.body.clone()));
                }
                Ok(NodeOutcome::ok(format!(
                    "自定义节点「{}」：{method} {} → HTTP {}（{} 字节{}）",
                    def.label,
                    url.trim(),
                    resp.status,
                    resp.body.len(),
                    if target.is_empty() {
                        String::new()
                    } else {
                        format!("，存到 ${target}")
                    }
                )))
            }

            Exec::Mcp {
                server,
                tool,
                args: tpl,
                into,
            } => {
                let key = self.custom_text(server, args);
                let tool = self.custom_text(tool, args);
                let Some(cfg) = crate::mcp::ServerConfig::find(&self.opts.mcp, &key) else {
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」要用的 MCP 服务「{key}」没有安装或已停用 —— \
                         到「插件市场」装上它",
                        def.label
                    )));
                };
                // 先填字段，再交给 resolve_json 查流程变量：`$rows` 这类
                // 表格字段必须变成真数组，按字符串替换只会得到「[表格 3 行]」
                let tree = if tpl.is_null() {
                    serde_json::json!({})
                } else {
                    fill_fields(tpl, args)
                };
                let parsed = self.resolve_json(&tree);
                if !parsed.is_object() {
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」的 MCP 参数必须是 JSON 对象",
                        def.label
                    )));
                }
                let result = crate::mcp::call_tool(
                    cfg,
                    &tool,
                    &parsed,
                    self.opts.mcp_timeout_secs.max(1),
                )?;
                if result.is_error {
                    return Err(CoreError::Other(format!(
                        "自定义节点「{}」调用 {key}.{tool} 返回错误：{}",
                        def.label,
                        result.text.chars().take(300).collect::<String>()
                    )));
                }
                let target = store_into(into, self);
                let stored = match &result.json {
                    Some(json) => crate::ai::parse_json_value(&json.to_string())
                        .unwrap_or_else(|_| Value::Str(result.text.clone())),
                    None => Value::Str(result.text.clone()),
                };
                if !target.is_empty() {
                    self.vars.insert(target.clone(), stored);
                }
                Ok(NodeOutcome::ok(format!(
                    "自定义节点「{}」：{key}.{tool} 返回 {} 字符{}",
                    def.label,
                    result.text.chars().count(),
                    if target.is_empty() {
                        String::new()
                    } else {
                        format!("，存到 ${target}")
                    }
                )))
            }
        }
    }

    /// 受限并行：N 条已保存流程同时跑，全部结束后合并变量、并回日志。
    ///
    /// 各分支从同一份变量快照**拷贝**出发，跑完按声明顺序合并——
    /// 同名变量后合并的覆盖先合并的（声明顺序就是覆盖顺序，可预期）。
    /// 两支以上都写了同一个变量会在结果里提醒，但**不算失败**：
    /// "两个分支都往 `$日志` 里追加"是合理用法，报错反而碍事。
    fn exec_parallel(&mut self, flows: &[String]) -> CoreResult<NodeOutcome> {
        const MAX_PARALLEL: usize = 8;
        if flows.len() > MAX_PARALLEL {
            return Err(CoreError::Other(format!(
                "并行分支最多 {MAX_PARALLEL} 条（现在 {} 条）——再多的拆成两段串行",
                flows.len()
            )));
        }

        // &mut self 的借用进不了线程，先把要共享的东西全部拷出来
        let mut branches = Vec::with_capacity(flows.len());
        for raw in flows {
            let id = self.render_template(raw).trim().to_string();
            if id.is_empty() {
                continue;
            }
            let Some(sub) = self
                .opts
                .sub_flows
                .iter()
                .find(|f| f.id == id || f.name == id)
                .cloned()
            else {
                return Err(CoreError::InvalidFlow(format!(
                    "并行分支「{id}」不存在（可能已被删除，或还没保存过）"
                )));
            };
            branches.push(sub);
        }
        if branches.is_empty() {
            return Err(CoreError::Other("并行执行没有填任何流程".into()));
        }

        let ax = self.ax;
        let ocr = self.ocr;
        let capture = self.capture;
        let browser_driver = self.browser_driver;
        let system = self.system;
        let vars0 = self.vars.clone();

        let results: Vec<RunReport> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(branches.len());
            for sub in branches {
                let mut opts = self.opts.clone();
                // 与子流程同一套裁剪：起跑 / 试跑 / 断点 / 进度只属于外层
                opts.depth = self.opts.depth + 1;
                opts.start_from = None;
                opts.stop_after = None;
                opts.debug = None;
                opts.progress = None;
                // cancel 保持共享：主流程点停止，分支也会在节点边界停下
                let vars = vars0.clone();
                handles.push(s.spawn(move || {
                    let mut eng = Engine::new(ax, opts).with_vars(vars);
                    if let Some(ocr) = ocr {
                        eng = eng.with_ocr(ocr);
                    }
                    if let Some(driver) = browser_driver {
                        eng = eng.with_browser(driver);
                    }
                    if let Some(capture) = capture {
                        eng = eng.with_capture(capture);
                    }
                    if let Some(system) = system {
                        eng = eng.with_system(system);
                    }
                    eng.run(&sub)
                }));
            }
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| RunReport {
                        flow_id: String::new(),
                        flow_name: String::new(),
                        status: RunStatus::Failed,
                        steps: vec![],
                        duration_ms: 0,
                        error: Some("并行分支线程异常退出".into()),
                        variables: vars0.clone(),
                    })
                })
                .collect()
        });

        // 日志按分支声明顺序并回；变量按同一顺序合并（后者覆盖前者）
        let mut written_by: std::collections::HashMap<String, usize> = Default::default();
        let mut failed: Vec<String> = Vec::new();
        let mut cancelled = false;
        for report in &results {
            for (k, v) in &report.variables {
                if vars0.get(k) != Some(v) {
                    *written_by.entry(k.clone()).or_insert(0) += 1;
                }
            }
            if let Some(e) = &report.error {
                if !e.is_empty() {
                    failed.push(format!(
                        "「{}」：{}",
                        report.flow_name,
                        e.chars().take(200).collect::<String>()
                    ));
                }
            }
            cancelled |= report.status == RunStatus::Cancelled;
            self.log.extend(report.steps.iter().cloned());
            for (k, v) in &report.variables {
                self.vars.insert(k.clone(), v.clone());
            }
        }

        if cancelled {
            return Err(CoreError::Cancelled("并行分支里被中止".into()));
        }
        if failed.len() > 0 {
            return Err(CoreError::NodeFailed {
                node: "并行执行".into(),
                message: failed.join("；"),
            });
        }
        let conflicts = written_by.values().filter(|&&c| c > 1).count();
        Ok(NodeOutcome::ok(match conflicts {
            0 => format!("{} 条分支全部完成", results.len()),
            n => format!(
                "{} 条分支全部完成（{} 个变量被多支写过，按声明顺序以后者为准）",
                results.len(),
                n
            ),
        }))
    }

    /// 自定义节点的文本取值：流程变量 → 节点字段。
    fn custom_text(
        &self,
        raw: &str,
        args: &serde_json::Map<String, serde_json::Value>,
    ) -> String {
        let rendered = self.render_template(raw);
        match crate::custom_node::fill_fields(
            &serde_json::Value::String(rendered),
            args,
        ) {
            serde_json::Value::String(v) => v,
            other => other.to_string(),
        }
    }

    fn exec_browser_extract(
        &mut self,
        row: &str,
        columns: &str,
        into: &str,
        limit: u32,
        next: &str,
        max_pages: u32,
        dedupe: bool,
        append: bool,
    ) -> CoreResult<NodeOutcome> {
        let row = self.resolve_text(row);
        let columns = self.resolve_text(columns);
        let next = self.resolve_text(next);
        if row.trim().is_empty() {
            return Err(CoreError::Other("抽取节点没有填写行选择器".into()));
        }
        let pages = if next.trim().is_empty() {
            1
        } else {
            max_pages.max(1) as usize
        };
        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(if pages > 1 {
                format!("[演练] 将从 {row} 抽取并翻页（最多 {pages} 页）")
            } else {
                format!("[演练] 将从 {row} 抽取")
            }));
        }

        let mut table = match (append, self.vars.get(into)) {
            (true, Some(Value::Table(t))) => t.clone(),
            _ => DataTable::new(Vec::new()),
        };
        let mut seen: std::collections::HashSet<String> = table
            .rows
            .iter()
            .map(|r| row_key(r))
            .collect();
        let mut added = 0usize;
        let mut dupes = 0usize;
        let mut done_pages = 0usize;
        let mut stopped = None;

        for page in 0..pages {
            let got = self.require_browser()?.extract(&row, &columns, limit)?;
            if table.columns.is_empty() {
                table.columns = got.columns.clone();
            }
            for r in got.rows {
                if dedupe && !seen.insert(row_key(&r)) {
                    dupes += 1;
                    continue;
                }
                table.push_row(r);
                added += 1;
            }
            done_pages += 1;
            if page + 1 >= pages {
                break;
            }
            // 翻页：点「下一页」并等第一行文字变化，没变就当到底了
            let changed =
                self.require_browser()?
                    .click_and_wait_change(&next, &row, 8_000)?;
            if !changed {
                stopped = Some("下一页没反应（可能已到最后一页）");
                break;
            }
        }

        let (n, m) = (table.len(), table.columns.len());
        self.vars.insert(into.to_string(), Value::Table(table));
        let mut msg = if n == 0 {
            format!("一行都没抽到：选择器 {row} 在当前页面上匹配不到元素 → ${into}")
        } else {
            format!("已抽取 {n} 行 × {m} 列（本次新增 {added} 行")
        };
        if n > 0 {
            if done_pages > 1 {
                msg.push_str(&format!("，{done_pages} 页"));
            }
            if dupes > 0 {
                msg.push_str(&format!("，去重 {dupes} 行"));
            }
            msg.push_str(&format!("）→ ${into}"));
        }
        if let Some(why) = stopped {
            msg.push_str(&format!("；停在 {done_pages} 页：{why}"));
        }
        Ok(NodeOutcome::ok(msg))
    
    }

    fn exec_browser_key(
        &mut self,
        combo: &str,
        selector: Option<&str>,
        text: &str,
        delay_ms: u64,
    ) -> CoreResult<NodeOutcome> {
        let combo = self.resolve_text(combo);
        let text = self.resolve_text(text);
        let selector = selector
            .as_ref()
            .map(|s| self.resolve_text(s))
            .filter(|s| !s.trim().is_empty());
        if combo.trim().is_empty() && text.is_empty() {
            return Err(CoreError::Other(
                "按键节点至少要填「按键」或「文本」其中一个".into(),
            ));
        }
        if self.opts.dry_run {
            let mut what = Vec::new();
            if !text.is_empty() {
                what.push(format!("逐字输入 {} 字", text.chars().count()));
            }
            if !combo.trim().is_empty() {
                what.push(format!("按 {combo}"));
            }
            return Ok(NodeOutcome::ok(format!("[演练] 将{}", what.join("，再"))));
        }
        if let Some(sel) = selector.as_deref() {
            self.require_browser()?.focus(sel)?;
        }
        if !text.is_empty() {
            self.require_browser()?.type_slow(&text, delay_ms)?;
        }
        if !combo.trim().is_empty() {
            self.require_browser()?.press_key(&combo)?;
        }
        let mut msg = Vec::new();
        if !text.is_empty() {
            msg.push(format!("已逐字输入 {} 字", text.chars().count()));
        }
        if !combo.trim().is_empty() {
            msg.push(format!("已按 {combo}"));
        }
        Ok(NodeOutcome::ok(msg.join("，")))
    
    }

    fn exec_browser_assert(
        &mut self,
        kind: &str,
        selector: &str,
        attr: &str,
        expect: &str,
        js: &str,
        contains: bool,
        screenshot: Option<&str>,
    ) -> CoreResult<NodeOutcome> {
        let kind = self.resolve_text(kind);
        let selector = self.resolve_text(selector);
        let attr = self.resolve_text(attr);
        let expect = self.resolve_text(expect);
        let js = self.resolve_text(js);
        let shot = screenshot
            .as_ref()
            .map(|p| self.resolve_path(p))
            .filter(|p| !p.trim().is_empty());
        let kind_l = kind.trim().to_ascii_lowercase();
        if kind_l != "url"
            && kind_l != "title"
            && kind_l != "js"
            && selector.trim().is_empty()
        {
            return Err(CoreError::Other(format!(
                "断言节点（{kind_l}）要填选择器；只断言网址/标题/JS 才可留空"
            )));
        }
        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(format!(
                "[演练] 将断言 {kind_l} {}",
                if expect.trim().is_empty() {
                    "存在".to_string()
                } else {
                    format!("= {expect}")
                }
            )));
        }
        let r = self.require_browser()?.assert_check(
            &kind_l,
            &selector,
            &attr,
            &expect,
            &js,
            contains,
        )?;
        let target = match kind_l.as_str() {
            "url" => "网址".to_string(),
            "title" => "标题".to_string(),
            "js" => format!("表达式 {js}"),
            "count" => format!("{selector} 的个数"),
            "attr" => format!("{selector} 的 {} 属性", attr.trim()),
            "value" => format!("{selector} 的值"),
            _ => format!("{selector} 的文本"),
        };
        if r.ok {
            return Ok(NodeOutcome::ok(format!("断言通过：{target} = {}", r.actual)));
        }
        let mut msg = format!(
            "断言失败：{target} {}「{}」，实际是「{}」",
            if contains { "不包含" } else { "不等于" },
            if expect.trim().is_empty() {
                "<非空>".to_string()
            } else {
                expect.clone()
            },
            r.actual
        );
        if let Some(path) = shot.as_deref() {
            match self.require_browser()?.screenshot(path) {
                Ok(_) => msg.push_str(&format!("；现场已截图 → {path}")),
                Err(e) => msg.push_str(&format!("；截图也失败了：{e}")),
            }
        }
        Err(CoreError::Other(msg))
    
    }

    fn exec_browser_route(
        &mut self,
        action: &str,
        pattern: &str,
        status: u16,
        body: &str,
        content_type: &str,
    ) -> CoreResult<NodeOutcome> {
        let pattern = self.resolve_text(pattern);
        let body = self.resolve_text(body);
        let act = action.trim().to_ascii_lowercase();
        if act == "clear" || act == "清除" {
            if self.opts.dry_run {
                return Ok(NodeOutcome::ok("[演练] 将撤掉所有请求拦截".into()));
            }
            self.require_browser()?.clear_routes()?;
            return Ok(NodeOutcome::ok("已撤掉全部请求拦截".into()));
        }
        if pattern.trim().is_empty() {
            return Err(CoreError::Other("请求拦截节点要填网址通配（如 */api/user*）".into()));
        }
        let action = if act == "block" || act == "拦截" {
            "block"
        } else {
            "mock"
        };
        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(format!(
                "[演练] 将{}匹配 {pattern} 的请求",
                if action == "block" { "拦截" } else { "打桩" }
            )));
        }
        self.require_browser()?.install_route(crate::browser::RouteRule {
            pattern: pattern.clone(),
            action: action.to_string(),
            status: status,
            body,
            content_type: content_type.to_string(),
        })?;
        Ok(NodeOutcome::ok(if action == "block" {
            format!("已拦截匹配 {pattern} 的请求")
        } else {
            format!("已打桩匹配 {pattern} 的请求（返回 {status}）")
        }))
    
    }

    fn exec_browser_record(
        &mut self,
        action: &str,
        path: &str,
        into: &str,
    ) -> CoreResult<NodeOutcome> {
        let act = action.trim().to_ascii_lowercase();
        let path = self.resolve_path(path);
        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(format!("[演练] 录制 {act}")));
        }
        if act == "stop" || act == "停止" {
            let acts = self.require_browser()?.record_stop()?;
            // 录制时的页面地址：生成流程时作为「打开浏览器」的起始网址
            let current = self.require_browser()?.current_url().unwrap_or_default();
            if path.trim().is_empty() {
                return Err(CoreError::Other(
                    "录制结束要填生成的流程保存路径，否则录了也无处可放".into(),
                ));
            }
            let (flow, skipped) = crate::recorder::build_flow(&acts, &current)?;
            let n = flow.nodes.len();
            crate::recorder::save_flow_file(&flow, &path)?;
            if !into.trim().is_empty() {
                self.vars
                    .insert(into.to_string(), Value::Str(path.to_string()));
            }
            return Ok(NodeOutcome::ok(if n == 0 {
                format!(
                    "录到 {} 个动作，但没有一个能转成节点，未生成流程{skipped}",
                    acts.len()
                )
            } else {
                format!(
                    "已录制 {n} 个节点 → {path}{skipped}"
                )
            }));
        }
        self.require_browser()?.record_start()?;
        // Safari 没有「给新文档预注入脚本」的能力，页面一跳转录制就断——
        // 不说清楚的话，用户会以为"录了但什么都没记到"
        let scope = if self.require_browser()?.record_is_page_scoped() {
            "（Safari 下换页后录制会中断，建议先把要录的页面打开再开始）"
        } else {
            ""
        };
        Ok(NodeOutcome::ok(format!(
            "开始录制：现在在页面上的点击 / 输入都会被记下来{scope}"
        )))
    
    }

    fn exec_browser_visual(
        &mut self,
        baseline: &str,
        path: &str,
        threshold: f64,
        into: &str,
    ) -> CoreResult<NodeOutcome> {
        let baseline = self.resolve_path(baseline);
        let path = self.resolve_path(path);
        if baseline.trim().is_empty() {
            return Err(CoreError::Other("视觉回归节点要填基线截图路径".into()));
        }
        if self.opts.dry_run {
            return Ok(NodeOutcome::ok(format!("[演练] 将比对基线 {baseline}")));
        }
        let current = if path.trim().is_empty() {
            std::env::temp_dir()
                .join(format!("macrpa-visual-{}.png", std::process::id()))
                .to_string_lossy()
                .into_owned()
        } else {
            path.clone()
        };
        self.require_browser()?.screenshot(&current)?;
        if !std::path::Path::new(&baseline).exists() {
            if let Some(dir) = std::path::Path::new(&baseline).parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::copy(&current, &baseline).map_err(|e| {
                CoreError::Other(format!("写基线截图失败：{e}"))
            })?;
            if !into.trim().is_empty() {
                // 和成功路径一样用浮点，避免下游「变化率 > 0.5」这类比较遇到类型不一
                self.vars
                    .insert(into.to_string(), Value::Float(0.0));
            }
            return Ok(NodeOutcome::ok(format!(
                "没有基线，已把当前画面存为基线 → {baseline}（下次运行开始比对）"
            )));
        }
        let diff = crate::browser::compare_images(&baseline, &current)?;
        if !into.trim().is_empty() {
            self.vars
                .insert(into.to_string(), Value::Float(diff.ratio));
        }
        let limit = threshold.max(0.0);
        if diff.ratio > limit {
            return Err(CoreError::Other(format!(
                "视觉回归失败：{}×{} 画面有 {} 个像素变化（{:.3}%），超过阈值 {:.3}%。\
                 当前截图：{current}；基线：{baseline}",
                diff.width, diff.height, diff.changed, diff.ratio, limit
            )));
        }
        Ok(NodeOutcome::ok(format!(
            "视觉回归通过：变化 {:.3}%（{} 像素），阈值 {:.3}%",
            diff.ratio, diff.changed, limit
        )))
    
    }


    /// 执行一个节点。`flow` 是节点所属的流程——`sub_flow` 想校验"没有调用自己"
    /// 需要它；目前这道校验放在保存前的 `validate_flow` 里，引擎侧只靠深度上限兜底。
    fn exec_node(&mut self, flow: &Flow, node: &Node) -> CoreResult<NodeOutcome> {
        match &node.kind {
            NodeKind::Click { target, button, count, point } => {
                let verb = match button {
                    MouseButton::Left => "点击",
                    MouseButton::Right => "右键点击",
                    MouseButton::Middle => "中键点击",
                };
                // 坐标模式：不碰元素树，直接把光标移到 (x, y) 再合成点击。
                // 选择器命中多个元素 / 元素没有稳定标识时，这是能走通的那条路。
                if let Some(p) = point {
                    if self.opts.dry_run {
                        return Ok(NodeOutcome::ok(format!(
                            "[演练] 将移动光标到 ({:.0}, {:.0}) 并{verb}",
                            p.x, p.y
                        )));
                    }
                    for _ in 0..(*count).max(1) {
                        self.ax.click_point_with(*p, *button)?;
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    return Ok(NodeOutcome::ok_tier(
                        format!("{verb} @ ({:.0}, {:.0})", p.x, p.y),
                        Some("Synthetic".into()),
                    ));
                }
                if self.opts.dry_run {
                    let _ = self.resolve(target)?;
                    return Ok(NodeOutcome::ok(format!("[演练] 已定位 {}", target.description)));
                }
                let handle = self.resolve(target)?;
                if matches!(button, MouseButton::Left) {
                    // 左键走三级降级：AXPress 对原生控件最可靠
                    let mut tier = None;
                    for _ in 0..(*count).max(1) {
                        let t = self.ax.perform(handle, AxAction::Click)?;
                        tier = Some(format!("{:?}", t));
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    return Ok(NodeOutcome::ok_tier(
                        format!("{verb} {}", describe(target)),
                        tier,
                    ));
                }
                // 右键 / 中键：AX 没有对应的"按下"动作（AXPress 永远是左键语义），
                // 只有 HID 合成这一条路——读元素几何，把光标送到中心再按。
                let snap = self.ax.read(handle)?;
                let rect = snap.rect().ok_or_else(|| {
                    CoreError::Other(format!(
                        "元素「{}」没有几何信息，无法{}（可能需要先把窗口展开）",
                        describe(target), verb
                    ))
                })?;
                let center = Point::new(
                    rect.origin.x + rect.size.width / 2.0,
                    rect.origin.y + rect.size.height / 2.0,
                );
                for _ in 0..(*count).max(1) {
                    self.ax.click_point_with(center, *button)?;
                    std::thread::sleep(Duration::from_millis(60));
                }
                Ok(NodeOutcome::ok_tier(
                    format!("{verb} {} @ ({:.0}, {:.0})", describe(target), center.x, center.y),
                    Some("Synthetic".into()),
                ))
            }

            NodeKind::TypeText { target, text, clear_first } => {
                if self.opts.dry_run {
                    let _ = self.resolve(target)?;
                    return Ok(NodeOutcome::ok(format!("[演练] 已定位 {}", target.description)));
                }
                let handle = self.resolve(target)?;
                if *clear_first {
                    self.ax.perform(handle, AxAction::SetValue(String::new()))?;
                }
                let value = self.resolve_text(text);
                let n = value.chars().count();
                self.ax.perform(handle, AxAction::SetValue(value))?;
                Ok(NodeOutcome::ok(format!("输入 {n} 字")))
            }

            NodeKind::ReadText { target, into } => {
                let handle = self.resolve(target)?;
                let snap = self.ax.read(handle)?;
                let text = snap
                    .value
                    .or(snap.title)
                    .or(snap.description)
                    .unwrap_or_default();
                self.vars.insert(into.clone(), Value::Str(text.clone()));
                Ok(NodeOutcome::ok(format!("读取到 {:?}", truncate(&text, 60))))
            }

            NodeKind::Press { target } => {
                if self.opts.dry_run {
                    let _ = self.resolve(target)?;
                    return Ok(NodeOutcome::ok("[演练] 已定位".to_string()));
                }
                let handle = self.resolve(target)?;
                let tier = self.ax.perform(handle, AxAction::Press)?;
                Ok(NodeOutcome::ok_tier("执行 AXPress".into(), Some(format!("{:?}", tier))))
            }

            NodeKind::Scroll { target, delta } => {
                // 和 click / hover 一样先拦演练：不拦的话点「演练」会真的把
                // 目标窗口滚走，用户再看界面就和刚才不是同一个位置了。
                if self.opts.dry_run {
                    let _ = self.resolve(target)?;
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 已定位 {}，将滚动 {delta}",
                        target.description
                    )));
                }
                let handle = self.resolve(target)?;
                let tier = self.ax.perform(handle, AxAction::ScrollDown(*delta))?;
                Ok(NodeOutcome::ok_tier(
                    format!("滚动 {delta}"),
                    Some(format!("{:?}", tier)),
                ))
            }

            NodeKind::Hover { target, dwell_ms } => {
                if self.opts.dry_run {
                    let _ = self.resolve(target)?;
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 悬停 {} 停留 {dwell_ms}ms",
                        target.description
                    )));
                }
                let p = self.center_of(target)?;
                self.ax.move_mouse(p)?;
                // 下限 50ms 是给"事件循环至少要跑一轮"的余量；
                // 上限 10s 防止误填一个巨大值把流程卡死
                let dwell = (*dwell_ms).clamp(50, 10_000);
                std::thread::sleep(Duration::from_millis(dwell));
                Ok(NodeOutcome::ok(format!(
                    "悬停 {} @ ({:.0}, {:.0}) {dwell}ms",
                    describe(target),
                    p.x,
                    p.y
                )))
            }

            NodeKind::Drag {
                from,
                to,
                to_point,
                duration_ms,
            } => {
                if self.opts.dry_run {
                    let _ = self.resolve(from)?;
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 从 {} 拖到 {}（{duration_ms}ms）",
                        from.description,
                        match to {
                            Some(t) => t.description.clone(),
                            None => to_point
                                .map(|p| format!("({:.0}, {:.0})", p.x, p.y))
                                .unwrap_or_else(|| "（未指定终点）".into()),
                        }
                    )));
                }
                let start = self.center_of(from)?;
                let end = match to {
                    // 终点给了元素就以元素为准（坐标是"不知道元素在哪"时的退路）
                    Some(t) => self.center_of(t)?,
                    None => to_point.ok_or_else(|| {
                        CoreError::Other("拖拽节点没有指定终点（元素或坐标二选一）".into())
                    })?,
                };
                let ms = (*duration_ms).clamp(80, 10_000);
                self.ax.drag(start, end, ms)?;
                Ok(NodeOutcome::ok(format!(
                    "拖拽 ({:.0}, {:.0}) → ({:.0}, {:.0})，{ms}ms",
                    start.x, start.y, end.x, end.y
                )))
            }

            NodeKind::Key { combo, count } => {
                // 按键发给当前焦点应用，不经过目标解析 ——
                // 真实操作顺序是"先点击输入框，再按回车"，节点顺序本身已经表达了它
                let stroke = crate::keys::parse_combo(combo)?;
                let n = (*count).max(1);
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将发送按键 {combo} ×{n}"
                    )));
                }
                self.ax.send_keys(stroke, n)?;
                Ok(NodeOutcome::ok(format!(
                    "发送按键 {combo}{}",
                    if n > 1 { format!(" ×{n}") } else { String::new() }
                )))
            }

            NodeKind::WaitFor { target, state, timeout_ms } => {
                let deadline = Instant::now() + Duration::from_millis(*timeout_ms);
                loop {
                    // 等 5 分钟的元素也能停：这里不检查的话，"停止"要等到超时才生效，
                    // 那和没有停止没区别。
                    if self.cancelled() {
                        return Err(CoreError::Cancelled("等待元素时被中止".into()));
                    }
                    match self.resolve(target) {
                        Ok(_) if matches!(state, WaitState::Exists | WaitState::Enabled) => {
                            return Ok(NodeOutcome::ok("元素已出现".into()))
                        }
                        Err(CoreError::ElementNotFound(_))
                            if matches!(state, WaitState::NotExists) =>
                        {
                            return Ok(NodeOutcome::ok("元素已消失".into()))
                        }
                        _ => {}
                    }
                    if Instant::now() >= deadline {
                        return Err(CoreError::Timeout(*timeout_ms));
                    }
                    std::thread::sleep(Duration::from_millis(self.opts.poll_interval_ms));
                }
            }

            NodeKind::WaitUntil {
                expr,
                timeout_ms,
                interval_ms,
            } => {
                if expr.trim().is_empty() {
                    return Err(CoreError::Other("等待条件没有填表达式".into()));
                }
                // 间隔下限 20ms：再密就是纯空转，把 CPU 占满也快不了多少
                let interval = (*interval_ms).max(20);
                let started = Instant::now();
                let deadline = started + Duration::from_millis(*timeout_ms);
                let mut rounds: u64 = 0;
                loop {
                    rounds += 1;
                    // 与 wait_for 同理：等 10 分钟的条件也要能停
                    if self.cancelled() {
                        return Err(CoreError::Cancelled("等待条件时被中止".into()));
                    }
                    if self.eval_cond(expr)? {
                        return Ok(NodeOutcome::ok(format!(
                            "条件已满足（第 {rounds} 次检查，用时 {} ms）",
                            started.elapsed().as_millis()
                        )));
                    }
                    if Instant::now() >= deadline {
                        return Err(CoreError::Other(format!(
                            "等待条件超时（{} ms）：{expr} 一直为假",
                            timeout_ms
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(interval));
                }
            }

            NodeKind::Sleep { seconds } => {
                let raw = self.resolve_text(seconds);
                let secs: f64 = raw.trim().parse().map_err(|_| {
                    CoreError::Other(format!(
                        "延时秒数「{}」不是数字，填 1 / 0.5 这类值，也可以用 $变量",
                        raw.trim()
                    ))
                })?;
                if !secs.is_finite() || secs < 0.0 {
                    return Err(CoreError::Other(format!(
                        "延时秒数必须是不小于 0 的数字，当前是「{raw}」"
                    )));
                }
                // 上限 24 小时：定时任务要"等一小时"合情合理，再长就该交给触发器
                const MAX_SECS: f64 = 86_400.0;
                if secs > MAX_SECS {
                    return Err(CoreError::Other(format!(
                        "延时上限 24 小时（86400 秒），当前填了 {secs} 秒"
                    )));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将等待 {secs} 秒")));
                }
                // 分片睡眠：等 10 分钟也要能在「停止」按下后马上退出
                let deadline = Instant::now() + Duration::from_secs_f64(secs);
                loop {
                    if self.cancelled() {
                        return Err(CoreError::Cancelled("延时期间被中止".into()));
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let remain = deadline - now;
                    std::thread::sleep(remain.min(Duration::from_millis(100)));
                }
                Ok(NodeOutcome::ok(format!("已等待 {secs} 秒")))
            }

            NodeKind::Android { action, device, package, by, selector, text, x, y, x2, y2, duration_ms, keycode, path, into, timeout_ms } => {
                let action = action.trim();
                let device = self.resolve_text(device);
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] Android {action}（设备 {}）", if device.is_empty() { "未选择" } else { &device })));
                }
                let by = match by.trim() {
                    "text" => Some(crate::android::SelectorBy::Text),
                    "resource_id" => Some(crate::android::SelectorBy::ResourceId),
                    "content_desc" => Some(crate::android::SelectorBy::ContentDescription),
                    _ => None,
                };
                let selector = self.resolve_text(selector);
                let result = match action {
                    "launch" => crate::android::launch(&device, &self.resolve_text(package)).map(|_| "已启动 Android 应用".to_string()),
                    "tap" => if let Some(by) = by { crate::android::tap_selector(&device, by, &selector, *timeout_ms).map(|_| format!("已点击控件「{selector}」")) } else { crate::android::tap(&device, *x, *y).map(|_| format!("已点击坐标 ({x}, {y})")) },
                    "type" => crate::android::type_text(&device, &self.resolve_text(text)).map(|_| "已输入文本（ADB input text 对中文支持有限）".to_string()),
                    "swipe" => crate::android::swipe(&device, *x, *y, *x2, *y2, *duration_ms).map(|_| "已完成滑动".to_string()),
                    "key" => { let code = self.resolve_text(keycode); crate::android::key(&device, &code).map(|_| format!("已按下 {code}")) },
                    "read_text" => crate::android::read_text(&device, by, (!selector.is_empty()).then_some(selector.as_str()), *timeout_ms).map(|value| {
                        if !into.trim().is_empty() { self.vars.insert(into.trim().to_string(), Value::Str(value.clone())); }
                        format!("已读取 Android 文本（{} 字符）", value.chars().count())
                    }),
                    "screenshot" => crate::android::screenshot(&device).and_then(|bytes| {
                        let output = self.resolve_text(path);
                        if output.trim().is_empty() { return Err(CoreError::Other("请填写 Android 截图保存路径".into())); }
                        std::fs::write(&output, bytes).map_err(|e| CoreError::Other(format!("保存 Android 截图失败：{e}")))?;
                        Ok(format!("Android 截图已保存：{output}"))
                    }),
                    _ => Err(CoreError::Other(format!("未知 Android 操作：{action}"))),
                }?;
                Ok(NodeOutcome::ok(result))
            }
            NodeKind::Assert { target, state } => {
                match self.resolve(target) {
                    Ok(_) if matches!(state, WaitState::Exists | WaitState::Enabled) => {
                        Ok(NodeOutcome::ok("断言通过".into()))
                    }
                    Err(e) => Err(CoreError::Other(format!(
                        "前置断言失败：{}（{}）",
                        describe(target),
                        e
                    ))),
                    _ => Err(CoreError::Other(format!("前置断言失败：{}", describe(target)))),
                }
            }

            NodeKind::SetVar { name, value } => {
                self.vars.insert(name.clone(), value.clone());
                Ok(NodeOutcome::ok(format!("{name} = {}", value.type_name())))
            }

            NodeKind::Compute { name, expr } => {
                let v = self.eval_expr(expr)?;
                self.vars.insert(name.clone(), v.clone());
                Ok(NodeOutcome::ok(format!("{name} = {:?}", v)))
            }

            NodeKind::RegexExtract {
                text,
                pattern,
                all,
                ignore_case,
                into,
            } => {
                let src = self.resolve_text(pattern);
                if src.trim().is_empty() {
                    return Err(CoreError::Other("正则提取节点没有填写正则表达式".into()));
                }
                // 正则写错必须在跑之前就报：运行到第 80 步才炸，前面 79 步白跑
                let re = regex::RegexBuilder::new(&src)
                    .case_insensitive(*ignore_case)
                    .build()
                    .map_err(|e| CoreError::Other(format!("正则写错了：{e}")))?;
                let text = self.resolve_text(text);

                // 结果形状由"有没有命名组"决定，不做两套开关：
                // 有名字 → 对象（字段名就是组名），没名字 → 字符串
                let names: Vec<Option<String>> = re
                    .capture_names()
                    .map(|n| n.map(|s| s.to_string()))
                    .collect();
                let named = names.iter().skip(1).any(|n| n.is_some());

                let mut items: Vec<Value> = Vec::new();
                for cap in re.captures_iter(&text) {
                    if named {
                        let mut m = BTreeMap::new();
                        for (i, name) in names.iter().enumerate() {
                            if let Some(n) = name {
                                let v = cap.get(i).map(|g| g.as_str()).unwrap_or_default();
                                m.insert(n.clone(), Value::Str(v.to_string()));
                            }
                        }
                        items.push(Value::Map(m));
                    } else {
                        // 无命名组：有捕获组取第 1 组（"只要括号里那一段"是绝大多数写法），
                        // 否则取整个匹配
                        let g = if re.captures_len() > 1 {
                            cap.get(1)
                        } else {
                            cap.get(0)
                        };
                        items.push(Value::Str(
                            g.map(|g| g.as_str()).unwrap_or_default().to_string(),
                        ));
                    }
                    if !*all {
                        break;
                    }
                }

                let n = items.len();
                let value = if *all {
                    Value::List(items)
                } else {
                    items.pop().unwrap_or(Value::Null)
                };
                self.vars.insert(into.clone(), value.clone());

                if n == 0 {
                    // 没匹配到不算失败：`$into` 是空列表 / null，由条件节点决定分支
                    return Ok(NodeOutcome::ok(format!(
                        "正则没有匹配到内容（{} 字符文本）→ ${into}",
                        text.chars().count()
                    )));
                }
                Ok(NodeOutcome::ok(format!(
                    "匹配到 {n} 处（{}）→ ${into}",
                    if named {
                        format!("字段 {}", value_field_names(&value))
                    } else {
                        format!("取「{}」", truncate(&value.display(), 40))
                    }
                )))
            }

            NodeKind::TableTransform {
                source,
                op,
                condition,
                column,
                columns,
                ascending,
                agg,
                value_column,
                other,
                right_column,
                into,
            } => {
                let table = match self.lookup(var_key(source)) {
                    Some(v) => match table_from_value(&v) {
                        Some(t) => t,
                        None => {
                            return Err(CoreError::Other(format!(
                                "${source} 不是表格，而是 {}",
                                v.type_name()
                            )))
                        }
                    },
                    None => {
                        return Err(CoreError::Other(format!(
                            "变量 ${source} 不存在：先用「调用 MCP 工具」调 office-excel 的 excel_read（或 JSON 解析的「转表格」）把它填出来"
                        )))
                    }
                };
                let op = op.trim().to_ascii_lowercase();
                let column = column.trim();
                let out = match op.as_str() {
                    "" => {
                        return Err(CoreError::Other(
                            "没有选择变换方式（filter / sort / dedupe / select / group / join）".into(),
                        ))
                    }
                    "filter" => {
                        if condition.trim().is_empty() {
                            return Err(CoreError::Other(
                                "过滤要先填条件，例如 $row.金额 > 1000".into(),
                            ));
                        }
                        // 条件里的 `$row.xxx` 由 eval_cond 逐行解析。
                        // 跑之前先把用户自己的 `$row` 存起来，跑完原样放回——
                        // 这个节点可能出现在一个循环体内部。
                        let saved = self.vars.get("row").cloned();
                        let mut kept: Vec<Vec<Value>> = Vec::new();
                        let mut failure = None;
                        for row in &table.rows {
                            let mut map = BTreeMap::new();
                            for (i, col) in table.columns.iter().enumerate() {
                                map.insert(
                                    col.name.clone(),
                                    row.get(i).cloned().unwrap_or(Value::Null),
                                );
                            }
                            self.vars.insert("row".into(), Value::Map(map));
                            match self.eval_cond(condition) {
                                Ok(true) => kept.push(row.clone()),
                                Ok(false) => {}
                                Err(e) => {
                                    failure = Some(e);
                                    break;
                                }
                            }
                        }
                        match saved {
                            Some(v) => {
                                self.vars.insert("row".into(), v);
                            }
                            None => {
                                self.vars.remove("row");
                            }
                        }
                        if let Some(e) = failure {
                            return Err(e);
                        }
                        DataTable {
                            columns: table.columns.clone(),
                            rows: kept,
                        }
                    }
                    "sort" => {
                        if column.is_empty() {
                            return Err(CoreError::Other("排序要填按哪一列排".into()));
                        }
                        if table.column_index(column).is_none() {
                            return Err(CoreError::Other(format!(
                                "排序列「{column}」不存在，可用列：{}",
                                table_columns(&table)
                            )));
                        }
                        table.sort_by_column(column, *ascending)
                    }
                    "dedupe" => {
                        if column.is_empty() {
                            return Err(CoreError::Other("去重要填按哪一列去重".into()));
                        }
                        if table.column_index(column).is_none() {
                            return Err(CoreError::Other(format!(
                                "去重列「{column}」不存在，可用列：{}",
                                table_columns(&table)
                            )));
                        }
                        table.dedup_by_column(column)
                    }
                    "select" => {
                        let names: Vec<&str> = columns
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect();
                        if names.is_empty() {
                            return Err(CoreError::Other(
                                "选列要填保留哪些列，逗号分隔，例如 姓名,金额".into(),
                            ));
                        }
                        let mut picks = Vec::with_capacity(names.len());
                        let mut cols = Vec::with_capacity(names.len());
                        for name in names {
                            let Some(i) = table.column_index(name) else {
                                return Err(CoreError::Other(format!(
                                    "列「{name}」不存在，可用列：{}",
                                    table_columns(&table)
                                )));
                            };
                            picks.push(i);
                            cols.push(table.columns[i].clone());
                        }
                        let rows = table
                            .rows
                            .iter()
                            .map(|row| {
                                picks
                                    .iter()
                                    .map(|&i| row.get(i).cloned().unwrap_or(Value::Null))
                                    .collect()
                            })
                            .collect();
                        DataTable { columns: cols, rows }
                    }
                    "group" => {
                        if column.is_empty() {
                            return Err(CoreError::Other("分组要填按哪一列分组".into()));
                        }
                        let Some(key_idx) = table.column_index(column) else {
                            return Err(CoreError::Other(format!(
                                "分组列「{column}」不存在，可用列：{}",
                                table_columns(&table)
                            )));
                        };
                        let agg = match agg.trim().to_ascii_lowercase().as_str() {
                            "" | "count" => "count",
                            "sum" => "sum",
                            "avg" => "avg",
                            "min" => "min",
                            "max" => "max",
                            other => {
                                return Err(CoreError::Other(format!(
                                    "聚合方式「{other}」不认识（count / sum / avg / min / max）"
                                )))
                            }
                        };
                        let value_idx = if agg == "count" {
                            None
                        } else {
                            if value_column.trim().is_empty() {
                                return Err(CoreError::Other(format!(
                                    "「{agg}」要填聚合列（对哪一列求和/平均/取极值）"
                                )));
                            }
                            match table.column_index(value_column.trim()) {
                                Some(i) => Some(i),
                                None => {
                                    return Err(CoreError::Other(format!(
                                        "聚合列「{}」不存在，可用列：{}",
                                        value_column.trim(),
                                        table_columns(&table)
                                    )))
                                }
                            }
                        };
                        let num = |v: &Value| -> Option<f64> {
                            match v {
                                Value::Int(i) => Some(*i as f64),
                                Value::Float(f) => Some(*f),
                                Value::Str(s) => s.trim().parse().ok(),
                                _ => None,
                            }
                        };
                        let mut order: Vec<String> = Vec::new();
                        let mut buckets: HashMap<String, (Value, Vec<Value>)> = HashMap::new();
                        for row in &table.rows {
                            let key = row.get(key_idx).cloned().unwrap_or(Value::Null);
                            let sig = format!("{key:?}");
                            if !buckets.contains_key(&sig) {
                                order.push(sig.clone());
                                buckets.insert(sig.clone(), (key, Vec::new()));
                            }
                            if let Some(i) = value_idx {
                                if let Some(v) = row.get(i) {
                                    if let Some(b) = buckets.get_mut(&sig) {
                                        b.1.push(v.clone());
                                    }
                                }
                            }
                        }
                        let mut out = DataTable::new(vec![
                            table.columns[key_idx].clone(),
                            Column::new(agg),
                        ]);
                        for sig in order {
                            let Some((key, vals)) = buckets.remove(&sig) else {
                                continue;
                            };
                            let cell = match agg {
                                "count" => Value::Int(vals.len() as i64),
                                "sum" => {
                                    let numbers: Vec<f64> =
                                        vals.iter().filter_map(|v| num(v)).collect();
                                    let total: f64 = numbers.iter().sum();
                                    // 整数和存 Int：表格读回来的数字都是文本，
                                    // 不这样处理，写回 Excel 会变成 350.0
                                    if total.fract() == 0.0 {
                                        Value::Int(total as i64)
                                    } else {
                                        Value::Float(total)
                                    }
                                }
                                "avg" => {
                                    let numbers: Vec<f64> =
                                        vals.iter().filter_map(|v| num(v)).collect();
                                    if numbers.is_empty() {
                                        Value::Null
                                    } else {
                                        Value::Float(numbers.iter().sum::<f64>() / numbers.len() as f64)
                                    }
                                }
                                "min" | "max" => {
                                    let mut numbers: Vec<f64> =
                                        vals.iter().filter_map(|v| num(v)).collect();
                                    if agg == "min" {
                                        numbers.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                                    } else {
                                        numbers.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
                                    }
                                    numbers.first().copied().map(Value::Float).unwrap_or(Value::Null)
                                }
                                _ => Value::Null,
                            };
                            out.push_row(vec![key, cell]);
                        }
                        out
                    }
                    "join" => {
                        if column.is_empty() {
                            return Err(CoreError::Other("连接要填左表的键列".into()));
                        }
                        let Some(left_idx) = table.column_index(column) else {
                            return Err(CoreError::Other(format!(
                                "左表键列「{column}」不存在，可用列：{}",
                                table_columns(&table)
                            )));
                        };
                        let right_name = other.trim();
                        if right_name.is_empty() {
                            return Err(CoreError::Other(
                                "连接要填右表变量名（另一张已读入的表格）".into(),
                            ));
                        }
                        let right = match self.vars.get(right_name) {
                            Some(Value::Table(t)) => t.clone(),
                            Some(v) => {
                                return Err(CoreError::Other(format!(
                                    "${right_name} 不是表格，而是 {}",
                                    v.type_name()
                                )))
                            }
                            None => {
                                return Err(CoreError::Other(format!(
                                    "变量 ${right_name} 不存在：先用 excel_read 或「JSON 解析（转表格）」把它填出来"
                                )))
                            }
                        };
                        let right_key = if right_column.trim().is_empty() {
                            column
                        } else {
                            right_column.trim()
                        };
                        let Some(right_idx) = right.column_index(right_key) else {
                            return Err(CoreError::Other(format!(
                                "右表键列「{right_key}」不存在，可用列：{}",
                                table_columns(&right)
                            )));
                        };
                        // 右表要带哪些列：`columns` 留空 = 除键列以外全部
                        let wanted: Vec<&str> = columns
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect();
                        let picks: Vec<usize> = if wanted.is_empty() {
                            (0..right.columns.len())
                                .filter(|&i| i != right_idx)
                                .collect()
                        } else {
                            let mut v = Vec::new();
                            for name in wanted {
                                match right.column_index(name) {
                                    Some(i) => v.push(i),
                                    None => {
                                        return Err(CoreError::Other(format!(
                                            "右表列「{name}」不存在，可用列：{}",
                                            table_columns(&right)
                                        )))
                                    }
                                }
                            }
                            v
                        };
                        // 列名冲突时加 `_2`，否则合并后取 `$row.列名` 会取错表
                        let mut out = DataTable::new(table.columns.clone());
                        for &i in &picks {
                            let base = &right.columns[i].name;
                            let mut name = base.clone();
                            let mut n = 2;
                            while out.column_index(&name).is_some() {
                                name = format!("{base}_{n}");
                                n += 1;
                            }
                            out.columns.push(Column {
                                name,
                                kind: right.columns[i].kind.clone(),
                            });
                        }
                        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
                        for (i, row) in right.rows.iter().enumerate() {
                            let key = format!("{:?}", row.get(right_idx).unwrap_or(&Value::Null));
                            index.entry(key).or_default().push(i);
                        }
                        for row in &table.rows {
                            let key = format!("{:?}", row.get(left_idx).unwrap_or(&Value::Null));
                            let Some(hits) = index.get(&key) else {
                                continue;
                            };
                            for &r in hits {
                                let mut merged = row.clone();
                                for &c in &picks {
                                    merged
                                        .push(right.rows[r].get(c).cloned().unwrap_or(Value::Null));
                                }
                                out.push_row(merged);
                            }
                        }
                        out
                    }
                    other => {
                        return Err(CoreError::Other(format!(
                            "表格变换「{other}」不认识（filter / sort / dedupe / select / group / join）"
                        )))
                    }
                };
                let (rows, cols) = (out.len(), out.columns.len());
                self.vars.insert(into.clone(), Value::Table(out));
                Ok(NodeOutcome::ok(format!(
                    "{op} → {rows} 行 × {cols} 列 → ${into}"
                )))
            }

            NodeKind::JsonParse {
                source,
                path,
                table,
                into,
            } => {
                // 变量表里的 key 从来不带 `$`。配置里的 source 可能是人手动写成
                // `$ai_result` 的（界面补全以前会自动加 `$`），查表前统一剥掉，
                // 别让一个 `$` 把整条流程卡在「变量不存在」上。
                let src_key = var_key(source);
                let raw = self.vars.get(src_key).cloned().ok_or_else(|| {
                    CoreError::Other(format!(
                        "变量 ${source} 不存在，先用 HTTP / 免费 API / AI 节点拿到 JSON"
                    ))
                })?;
                // 字符串按 JSON 解析（AI 输出常带 ``` 围栏，parse_json_value 会剥掉）；
                // 已经是 Map/List/Table 的变量直接沿用，避免二次解析
                let value = match raw {
                    Value::Str(s) => crate::ai::parse_json_value(&s).map_err(|e| {
                        CoreError::Other(format!("${source} 不是合法 JSON：{e}"))
                    })?,
                    other => other,
                };
                let path = path
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty());
                let picked = match path {
                    Some(p) => value_get_path(&value, p).cloned().ok_or_else(|| {
                        CoreError::Other(format!(
                            "JSON 里没有路径「{p}」（数组下标用数字段，如 data.items.0.name）"
                        ))
                    })?,
                    None => value,
                };
                let result = if *table {
                    list_of_maps_to_table(&picked)?
                } else {
                    picked
                };
                let summary = match &result {
                    Value::Table(t) => format!("{} 行 × {} 列", t.len(), t.columns.len()),
                    Value::List(l) => format!("{} 项", l.len()),
                    Value::Map(m) => format!("{} 个字段", m.len()),
                    other => format!("{} 值", other.type_name()),
                };
                self.vars.insert(var_key(into).to_string(), result);
                Ok(NodeOutcome::ok(format!(
                    "JSON{}{} → {summary} → ${into}",
                    path.map(|p| format!(" 路径 {p}")).unwrap_or_default(),
                    if *table { "（转表格）" } else { "" }
                )))
            }

            NodeKind::Database {
                kind,
                conn,
                user,
                password,
                action,
                sql,
                into,
            } => {
                let action = action.trim().to_ascii_lowercase();
                if !matches!(action.as_str(), "query" | "exec") {
                    return Err(CoreError::Other(format!(
                        "数据库动作「{action}」不认识（可用 query / exec）"
                    )));
                }
                let conn_str = self.resolve_text(conn);
                let user = user.as_ref().map(|u| self.resolve_text(u));
                let password = password.as_ref().map(|p| self.resolve_text(p));
                let sql = self.resolve_text(sql);
                if sql.trim().is_empty() {
                    return Err(CoreError::Other("数据库节点没填 SQL".into()));
                }
                let dbconn = crate::database::DbConn {
                    kind: *kind,
                    conn: conn_str,
                    user,
                    password,
                };
                if self.opts.dry_run {
                    let preview = sql.trim().chars().take(32).collect::<String>();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将对 {}（{}）执行 {action}：{preview}…",
                        kind.label(),
                        dbconn.conn
                    )));
                }
                match action.as_str() {
                    "query" => {
                        let table = crate::database::run_query(&dbconn, &sql)?;
                        let n = table.len();
                        if let Some(name) = into {
                            let name = name.trim().to_string();
                            if name.is_empty() {
                                return Err(CoreError::Other(
                                    "查询节点要填「结果存入变量」".into(),
                                ));
                            }
                            self.vars.insert(name.clone(), Value::Table(table));
                        }
                        Ok(NodeOutcome::ok(format!(
                            "查询返回 {n} 行{}",
                            if into.is_some() { " → 已存变量" } else { "" }
                        )))
                    }
                    "exec" => {
                        let rows = crate::database::run_exec(&dbconn, &sql)?;
                        let msg = match rows {
                            Some(r) => format!("执行成功，影响 {r} 行"),
                            None => "执行成功".to_string(),
                        };
                        Ok(NodeOutcome::ok(msg))
                    }
                    _ => unreachable!(),
                }
            }

            NodeKind::Condition { left, op, right, expr } => {
                // 表达式模式优先：一条就能表达 `$金额 > 1000 and $状态 != "已付"`
                let ok = match expr.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(src) => self.eval_cond(src)?,
                    None => {
                        let l = self.eval_expr(left)?;
                        let r = self.eval_expr(right)?;
                        compare(&l, *op, &r)
                    }
                };
                Ok(NodeOutcome::branch(ok, format!("条件 {}", if ok { "成立" } else { "不成立" })))
            }

            NodeKind::Loop { count, over, body_entry } => {
                let source = over
                    .as_ref()
                    .map(|s| s.trim_start_matches('$').to_string());

                // 循环体显式连回循环节点时，视为"本轮结束"，走推进逻辑
                if self
                    .loops
                    .last()
                    .map(|f| f.node_id == node.id)
                    .unwrap_or(false)
                {
                    return match self.advance_loop_body() {
                        Some(next) => Ok(NodeOutcome::jump_to(next, "进入下一轮".into())),
                        None => Ok(NodeOutcome::ok("循环结束".into())),
                    };
                }

                let iterations = match (count, &source) {
                    (Some(c), _) => *c,
                    // 走 `lookup` 而不是 `vars.get`：表格现在常常来自插件调用，
                    // 变量名是 `$sheet.records` 这种带点的路径，按整名查永远查不到。
                    (None, Some(var)) => match self.lookup(var) {
                        Some(Value::List(l)) => l.len() as u32,
                        Some(Value::Table(t)) => t.len() as u32,
                        _ => 1,
                    },
                    _ => 1,
                };

                self.vars.insert(
                    "__loop_iterations".into(),
                    Value::Int(iterations as i64),
                );

                if iterations == 0 {
                    return Ok(NodeOutcome::ok("0 轮，跳过循环体".into()));
                }

                self.loops.push(LoopFrame {
                    node_id: node.id.clone(),
                    body_entry: body_entry.clone(),
                    index: 0,
                    remaining: iterations.saturating_sub(1),
                    source,
                });
                self.bind_loop_vars();
                Ok(NodeOutcome::jump_to(
                    body_entry.clone(),
                    format!("循环 {iterations} 轮，开始第 1 轮"),
                ))
            }

            NodeKind::Shell { program, args, into } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok("[演练] 跳过 Shell".into()));
                }
                let out = std::process::Command::new(program).args(args).output()?;
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if let Some(v) = into {
                    self.vars.insert(v.clone(), Value::Str(stdout.clone()));
                }
                if !out.status.success() {
                    return Err(CoreError::Other(format!(
                        "命令退出码 {}：{}",
                        out.status.code().unwrap_or(-1),
                        String::from_utf8_lossy(&out.stderr).trim()
                    )));
                }
                Ok(NodeOutcome::ok(format!("stdout {} 字节", stdout.len())))
            }

            NodeKind::AppleScript { script, into } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok("[演练] 跳过 AppleScript".into()));
                }
                let out = std::process::Command::new("osascript")
                    .arg("-e")
                    .arg(script)
                    .output()?;
                if !out.status.success() {
                    return Err(CoreError::Other(format!(
                        "osascript 失败：{}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    )));
                }
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if let Some(v) = into {
                    self.vars.insert(v.clone(), Value::Str(stdout));
                }
                Ok(NodeOutcome::ok("AppleScript 执行完成".into()))
            }

            NodeKind::FileOp { op, from, to } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 跳过文件 {op}")));
                }
                let from = self.resolve_path(from);
                let to = to.as_ref().map(|t| self.resolve_path(t));
                run_file_op(op, &from, to.as_deref())?;
                Ok(NodeOutcome::ok(format!("{op} 完成")))
            }

            NodeKind::KeepAwake {
                seconds,
                keep_display,
            } => {
                let raw = self.resolve_text(seconds);
                let secs: u64 = raw.trim().parse().map_err(|_| {
                    CoreError::Other(format!("保持唤醒需要一个秒数，得到「{raw}」"))
                })?;
                if secs == 0 {
                    return Err(CoreError::Other("保持唤醒的秒数要大于 0".into()));
                }
                // 防呆：手滑多打一个 0 就是好几天。真要长醒用定时触发更合适
                const MAX_SECS: u64 = 86_400;
                if secs > MAX_SECS {
                    return Err(CoreError::Other(format!(
                        "保持唤醒最长 24 小时（{MAX_SECS} 秒），得到 {secs}"
                    )));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将保持桌面唤醒 {secs} 秒"
                    )));
                }
                run_keep_awake(secs, *keep_display)?;
                Ok(NodeOutcome::ok(format!(
                    "桌面已保持唤醒 {secs} 秒（{}）",
                    if *keep_display { "仅屏幕" } else { "屏幕+系统" }
                )))
            }

            NodeKind::Power {
                action,
                delay_secs,
            } => {
                let act = action.trim().to_ascii_lowercase();
                let raw = self.resolve_text(delay_secs);
                let delay: u64 = if raw.trim().is_empty() {
                    0
                } else {
                    raw.trim().parse().map_err(|_| {
                        CoreError::Other(format!("延迟要填秒数（0 = 立刻），得到「{raw}」"))
                    })?
                };
                // 防呆：延迟超过一天，多半是手滑多打了个 0
                const MAX_DELAY: u64 = 86_400;
                if delay > MAX_DELAY {
                    return Err(CoreError::Other(format!(
                        "电源动作最多延迟 24 小时（{MAX_DELAY} 秒），得到 {delay}"
                    )));
                }
                if self.opts.dry_run {
                    let when = if delay == 0 {
                        "立刻".to_string()
                    } else {
                        format!("{delay} 秒后")
                    };
                    return Ok(NodeOutcome::ok(format!("[演练] 电源动作 {act}（{when}）")));
                }
                let summary = run_power(&act, delay)?;
                Ok(NodeOutcome::ok(summary))
            }

            NodeKind::Window {
                action,
                app,
                x,
                y,
                w,
                h,
                title,
                into,
            } => {
                let act = action.trim().to_ascii_lowercase();
                let app = self.resolve_text(app);
                if app.trim().is_empty() {
                    return Err(CoreError::Other("窗口节点没有指定应用".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 窗口 {act}（{app}）")));
                }
                let num = |v: &Option<String>, label: &str| -> CoreResult<Option<f64>> {
                    match v.as_ref().map(|s| self.resolve_text(s)) {
                        None => Ok(None),
                        Some(s) if s.trim().is_empty() => Ok(None),
                        Some(s) => s.trim().parse::<f64>().map(Some).map_err(|_| {
                            CoreError::Other(format!("{label} 需要一个数字，得到「{s}」"))
                        }),
                    }
                };
                let need = |v: Option<f64>, label: &str| -> CoreResult<f64> {
                    v.ok_or_else(|| CoreError::Other(format!("窗口 {act} 需要填「{label}」")))
                };
                let op = match act.as_str() {
                    "activate" | "激活" => WindowOp::Activate,
                    "raise" | "置顶" | "置前" => WindowOp::Raise,
                    "move" | "移动" => WindowOp::Move {
                        x: need(num(x, "X")?, "X")?,
                        y: need(num(y, "Y")?, "Y")?,
                    },
                    "resize" | "缩放" => WindowOp::Resize {
                        w: need(num(w, "宽度")?, "宽度")?,
                        h: need(num(h, "高度")?, "高度")?,
                    },
                    "move_resize" | "移动并缩放" => WindowOp::MoveResize {
                        x: need(num(x, "X")?, "X")?,
                        y: need(num(y, "Y")?, "Y")?,
                        w: need(num(w, "宽度")?, "宽度")?,
                        h: need(num(h, "高度")?, "高度")?,
                    },
                    "maximize" | "最大化" => WindowOp::Maximize,
                    "fullscreen" | "全屏" => WindowOp::Fullscreen(true),
                    "unfullscreen" | "退出全屏" => WindowOp::Fullscreen(false),
                    "minimize" | "最小化" => WindowOp::Minimize,
                    "close" | "关闭" => WindowOp::Close,
                    "info" | "信息" => WindowOp::Info,
                    other => {
                        return Err(CoreError::Other(format!(
                            "不认识的窗口操作「{other}」，可用：activate / raise / move / resize / \
                             move_resize / maximize / fullscreen / unfullscreen / minimize / \
                             close / info"
                        )))
                    }
                };

                let pid = self.resolve_app_pid(&app)?;
                let title = title.as_ref().map(|t| self.resolve_text(t));
                let info = self
                    .ax
                    .window(pid, title.as_deref().filter(|t| !t.trim().is_empty()), &op)?;

                if let Some(name) = into {
                    let mut map = std::collections::BTreeMap::new();
                    map.insert("title".to_string(), Value::Str(info.title.clone()));
                    map.insert("x".to_string(), Value::Float(info.x));
                    map.insert("y".to_string(), Value::Float(info.y));
                    map.insert("w".to_string(), Value::Float(info.w));
                    map.insert("h".to_string(), Value::Float(info.h));
                    map.insert("fullscreen".to_string(), Value::Bool(info.fullscreen));
                    self.vars.insert(name.clone(), Value::Map(map));
                }

                Ok(NodeOutcome::ok(format!(
                    "{}：{}「{}」{}×{} @({}, {}){}",
                    app,
                    act,
                    info.title,
                    info.w,
                    info.h,
                    info.x,
                    info.y,
                    if info.fullscreen { "（全屏）" } else { "" }
                )))
            }

            NodeKind::MacUtil {
                action,
                input,
                output,
                into,
            } => {
                let act = action.trim().to_ascii_lowercase();
                let input = input.as_ref().map(|s| self.resolve_path(s));
                let output = output.as_ref().map(|s| self.resolve_path(s));
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] Mac 原生操作 {act}")));
                }
                let summary = run_mac_util(&act, input.as_deref(), output.as_deref())?;
                if let Some(name) = into {
                    self.vars.insert(name.clone(), Value::Str(summary.clone()));
                }
                Ok(NodeOutcome::ok(summary))
            }

            NodeKind::Screenshot {
                into,
                path,
                region,
                delay_secs,
                display,
                cursor,
                target,
            } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok("[演练] 跳过截图".into()));
                }
                if target.trim().eq_ignore_ascii_case("clipboard") {
                    // 勾了「复制到剪贴板」就不落盘，也就没有路径可写进变量
                    capture_to_clipboard(*region, *delay_secs, *display, *cursor)?;
                    return Ok(NodeOutcome::ok("截图已复制到剪贴板".into()));
                }
                let path = self.shot_destination(path.as_deref())?;
                // 只有"没有任何额外参数"时才走注入的实现（platform 层的原生截屏）。
                // 延迟/显示器/指针这些参数原生实现表达不了，混用会静默丢掉用户的配置。
                let plain = *delay_secs == 0 && display.is_none() && !*cursor;
                match self.capture {
                    Some(c) if plain => c.capture(&path, *region)?,
                    _ => capture_screen(&path, *region, *delay_secs, *display, *cursor)?,
                }
                self.vars.insert(
                    into.clone(),
                    Value::Str(path.to_string_lossy().to_string()),
                );
                Ok(NodeOutcome::ok(format!(
                    "截图已保存到 {}",
                    path.display()
                )))
            }

            NodeKind::Shortcuts {
                action,
                name,
                input,
                output,
                into,
                timeout_secs,
            } => {
                let act = action.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 快捷指令 {act}")));
                }
                if act == "list" {
                    let out = run_cli_timeout("shortcuts", &["list".to_string()], *timeout_secs)?;
                    let names: Vec<String> = out
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect();
                    if let Some(v) = into {
                        self.vars.insert(
                            v.clone(),
                            Value::List(names.iter().map(|n| Value::Str(n.clone())).collect()),
                        );
                    }
                    return Ok(NodeOutcome::ok(format!("共 {} 条快捷指令", names.len())));
                }
                let name = self.resolve_text(name).trim().to_string();
                if name.is_empty() {
                    return Err(CoreError::Other(
                        "快捷指令：没填名称。可以先把动作设为「列出」，从变量里挑一个".into(),
                    ));
                }
                let mut args = vec!["run".to_string(), name.clone()];
                if let Some(i) = input {
                    let i = self.resolve_path(i);
                    if !i.trim().is_empty() {
                        args.push("-i".to_string());
                        args.push(i);
                    }
                }
                if let Some(o) = output {
                    let o = self.resolve_path(o);
                    if !o.trim().is_empty() {
                        args.push("-o".to_string());
                        args.push(o);
                    }
                }
                let stdout = run_cli_timeout("shortcuts", &args, *timeout_secs)?;
                if let Some(v) = into {
                    self.vars
                        .insert(v.clone(), Value::Str(stdout.trim().to_string()));
                }
                Ok(NodeOutcome::ok(format!("已运行快捷指令「{name}」")))
            }

            NodeKind::Spotlight {
                query,
                mode,
                scope,
                limit,
                into,
            } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok("[演练] 跳过 Spotlight 搜索".into()));
                }
                let q = self.resolve_text(query);
                if q.trim().is_empty() {
                    return Err(CoreError::Other("Spotlight：搜索内容为空".into()));
                }
                let expr = spotlight_expr(mode, q.trim())?;
                let mut args: Vec<String> = Vec::new();
                if let Some(s) = scope {
                    let s = self.resolve_path(s);
                    if !s.trim().is_empty() {
                        args.push("-onlyin".to_string());
                        args.push(s);
                    }
                }
                // -0 用 NUL 分隔：macOS 文件名允许换行，按行切会把一个路径切碎
                args.push("-0".to_string());
                args.push(expr);
                let out = run_cli_timeout("mdfind", &args, 60)?;
                let mut paths: Vec<String> = out
                    .split('\0')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                let total = paths.len();
                let max = (*limit).max(1) as usize;
                paths.truncate(max);
                self.vars.insert(
                    into.clone(),
                    Value::List(paths.into_iter().map(Value::Str).collect()),
                );
                Ok(NodeOutcome::ok(if total > max {
                    format!("找到 {total} 个文件，已取前 {max} 个")
                } else {
                    format!("找到 {total} 个文件")
                }))
            }

            NodeKind::Say { text, voice, rate } => {
                let text = self.resolve_text(text);
                if text.trim().is_empty() {
                    return Err(CoreError::Other("语音朗读：要念的内容是空的".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 朗读 {} 字",
                        text.chars().count()
                    )));
                }
                let mut args: Vec<String> = Vec::new();
                if let Some(v) = voice {
                    let v = self.resolve_text(v).trim().to_string();
                    if !v.is_empty() {
                        args.push("-v".to_string());
                        args.push(v);
                    }
                }
                if let Some(r) = rate {
                    if *r > 0 {
                        args.push("-r".to_string());
                        args.push(r.to_string());
                    }
                }
                args.push(text.clone());
                // 0 = 不限时：长文本念完本来就要几分钟，加超时会把正常朗读截断
                run_cli_timeout("say", &args, 0)?;
                Ok(NodeOutcome::ok(format!("已朗读 {} 字", text.chars().count())))
            }

            NodeKind::Clipboard {
                action,
                text,
                into,
            } => {
                let act = action.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 剪贴板 {act}")));
                }
                let sys = self.system.ok_or_else(|| {
                    CoreError::Unsupported("当前环境没有系统控制实现（剪贴板不可用）".into())
                })?;
                match act.as_str() {
                    "get" | "读取" => {
                        let content = sys.clipboard_get()?;
                        let into = into.clone().unwrap_or_else(|| "clipboard".into());
                        self.vars.insert(into.clone(), Value::Str(content.clone()));
                        let short: String = content.chars().take(30).collect();
                        Ok(NodeOutcome::ok(format!("已读剪贴板 → ${into}（{short}）")))
                    }
                    "set" | "写入" => {
                        let t = self.resolve_text(text.as_deref().unwrap_or(""));
                        if t.is_empty() {
                            return Err(CoreError::Other(
                                "剪贴板写入没有填写内容（要写空内容请用 clear）".into(),
                            ));
                        }
                        sys.clipboard_set(&t)?;
                        Ok(NodeOutcome::ok("已写入剪贴板".into()))
                    }
                    "clear" | "清空" => {
                        sys.clipboard_clear()?;
                        Ok(NodeOutcome::ok("已清空剪贴板".into()))
                    }
                    other => Err(CoreError::Other(format!(
                        "不认识的剪贴板操作「{other}」，可用：get / set / clear"
                    ))),
                }
            }

            NodeKind::SysControl {
                action,
                value,
                into,
            } => {
                let act = action.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 系统控制 {act}")));
                }
                let sys = self.system.ok_or_else(|| {
                    CoreError::Unsupported("当前环境没有系统控制实现".into())
                })?;
                let num = |label: &str| -> CoreResult<f64> {
                    value
                        .as_deref()
                        .map(|s| self.resolve_text(s))
                        .unwrap_or_default()
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| {
                            CoreError::Other(format!("{label} 需要一个数字，Got「{}」",
                                value.as_deref().unwrap_or("")))
                        })
                };
                match act.as_str() {
                    "volume_set" | "设音量" => {
                        let level = num("设音量")?;
                        if !(0.0..=100.0).contains(&level) {
                            return Err(CoreError::Other("音量要在 0–100 之间".into()));
                        }
                        sys.volume_set(level)?;
                        Ok(NodeOutcome::ok(format!("音量已设为 {}", level as i64)))
                    }
                    "volume_get" | "读音量" => {
                        let level = sys.volume_get()?;
                        let into = into.clone().unwrap_or_else(|| "volume".into());
                        self.vars.insert(into.clone(), Value::Float(level));
                        Ok(NodeOutcome::ok(format!("当前音量 {level} → ${into}")))
                    }
                    "mute_on" | "mute_off" => {
                        let on = act.ends_with("_on");
                        sys.mute_set(on)?;
                        Ok(NodeOutcome::ok(if on { "已静音" } else { "已取消静音" }.into()))
                    }
                    "brightness_up" | "brightness_down" => {
                        let steps = if value.is_some() { num("亮度步数")? as i32 } else { 1 };
                        let steps = if act == "brightness_down" { -steps } else { steps };
                        sys.brightness_step(steps)?;
                        Ok(NodeOutcome::ok(if steps > 0 {
                            format!("亮度 +{steps} 格")
                        } else {
                            format!("亮度 {} 格", steps)
                        }))
                    }
                    "lock" | "锁屏" => {
                        sys.lock_screen()?;
                        Ok(NodeOutcome::ok("已请求锁屏".into()))
                    }
                    "dark_on" | "dark_off" => {
                        let on = act.ends_with("_on");
                        sys.dark_mode(on)?;
                        Ok(NodeOutcome::ok(if on { "已切换到深色外观" } else { "已切换到浅色外观" }.into()))
                    }
                    other => Err(CoreError::Other(format!(
                        "不认识的系统控制「{other}」，可用：volume_set / volume_get / mute_on / \
                         mute_off / brightness_up / brightness_down / lock / dark_on / dark_off"
                    ))),
                }
            }

            NodeKind::SysInfo { what, into } => {
                let what = what.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 读取系统信息 {what}")));
                }
                // 前台 App 走 AX 适配器（AppKit，不需要「自动化」授权）；
                // 读不到不是错误——可能所有 App 都在后台
                let need_front = what.is_empty() || what == "all" || what == "front_app";
                let front = if need_front {
                    self.ax.running_apps().ok().and_then(|apps| {
                        apps.into_iter()
                            .find(|a| a.is_frontmost)
                            .map(|a| crate::sysinfo::FrontApp {
                                name: a.name,
                                bundle_id: a.bundle_id.unwrap_or_default(),
                                pid: a.pid,
                            })
                    })
                } else {
                    None
                };
                let env = crate::sysinfo::Env {
                    front,
                    display: self.capture.and_then(|c| c.display()),
                };
                let v = crate::sysinfo::collect(&what, env)?;
                let keys = match &v {
                    Value::Map(m) => m.keys().cloned().collect::<Vec<_>>().join(" / "),
                    _ => String::new(),
                };
                self.vars.insert(into.clone(), v);
                Ok(NodeOutcome::ok(format!("已读取 {keys} → ${into}")))
            }

            NodeKind::FileDiff {
                action,
                dir,
                baseline,
                into,
            } => {
                let dir = self.resolve_path(dir);
                if dir.trim().is_empty() {
                    return Err(CoreError::Other("目录对比节点没有指定目录".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 目录对比 {action} {dir}")));
                }
                let path = std::path::PathBuf::from(&dir);
                let act = action.trim().to_ascii_lowercase();
                match act.as_str() {
                    "snapshot" | "记录" => {
                        let snap = crate::filediff::snapshot_dir(&path)?;
                        let n = snap.len();
                        let mut m = std::collections::BTreeMap::new();
                        for (rel, (size, mtime)) in snap {
                            m.insert(rel, Value::Str(format!("{size}:{mtime}")));
                        }
                        self.vars.insert(into.clone(), Value::Map(m));
                        Ok(NodeOutcome::ok(format!("已记录 {n} 个文件 → ${into}")))
                    }
                    "compare" | "比较" => {
                        let base = baseline.clone().unwrap_or_else(|| "snapshot".into());
                        let old = self.vars.get(&base).cloned().ok_or_else(|| {
                            CoreError::Other(format!(
                                "变量 ${base} 里没有快照。先跑一次「目录对比」选「记录快照」"
                            ))
                        })?;
                        let Value::Map(old_map) = old else {
                            return Err(CoreError::Other(format!(
                                "变量 ${base} 不是快照（应为键值对）。先跑一次「记录快照」"
                            )));
                        };
                        let old_snap: crate::filediff::Snapshot = old_map
                            .into_iter()
                            .filter_map(|(k, v)| {
                                let v = v.as_str()?;
                                let (size, mtime) = v.split_once(':')?;
                                Some((k, (size.parse().ok()?, mtime.parse().ok()?)))
                            })
                            .collect();
                        let new_snap = crate::filediff::snapshot_dir(&path)?;
                        let diffs = crate::filediff::diff_snapshots(&old_snap, &new_snap);
                        let mut table = crate::value::DataTable::new(vec![
                            crate::value::Column::new("状态"),
                            crate::value::Column::new("文件"),
                            crate::value::Column::new("大小"),
                        ]);
                        for d in &diffs {
                            table.push_row(vec![
                                Value::Str(d.kind.label().into()),
                                Value::Str(d.path.clone()),
                                Value::Int(d.size as i64),
                            ]);
                        }
                        let mut by_kind = [0usize; 3];
                        for d in &diffs {
                            match d.kind {
                                crate::filediff::DiffKind::Added => by_kind[0] += 1,
                                crate::filediff::DiffKind::Modified => by_kind[1] += 1,
                                crate::filediff::DiffKind::Removed => by_kind[2] += 1,
                            }
                        }
                        self.vars.insert(into.clone(), Value::Table(table));
                        Ok(NodeOutcome::ok(format!(
                            "对比完成：新增 {}，修改 {}，删除 {} → ${into}",
                            by_kind[0], by_kind[1], by_kind[2]
                        )))
                    }
                    other => Err(CoreError::Other(format!(
                        "不认识的目录对比操作「{other}」，可用：snapshot / compare"
                    ))),
                }
            }

            NodeKind::Ocr {
                path,
                langs,
                fast,
                into,
                lines_into,
            } => {
                let file = self.resolve_path(path);
                if file.trim().is_empty() {
                    return Err(CoreError::Other("OCR 节点没有指定图片路径".into()));
                }
                let langs: Vec<String> = langs
                    .as_deref()
                    .unwrap_or("")
                    .split(|c| c == ',' || c == '，')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将识别 {file}")));
                }

                let Some(ocr) = self.ocr else {
                    return Err(CoreError::Other(
                        "当前环境不支持 OCR（缺少 Vision 实现）".into(),
                    ));
                };
                let out = ocr.recognize(std::path::Path::new(&file), &langs, *fast)?;

                if out.lines.is_empty() {
                    // 空结果当失败：多半是图里没字、或者区域截错了。
                    // 存一个空字符串进变量，后面 `$x.字段` 全取空值，更难查。
                    return Err(CoreError::Other(format!(
                        "没识别到文字（图片：{file}）——确认图片里有字、且不是纯图标"
                    )));
                }

                self.vars.insert(into.clone(), Value::Str(out.text.clone()));

                if let Some(name) = lines_into
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let mut table = crate::value::DataTable::with_headers(&["text", "confidence"]);
                    table.rows = out
                        .lines
                        .iter()
                        .map(|l| {
                            vec![
                                Value::Str(l.text.trim().to_string()),
                                // 保留两位：0.8734 → 0.87，够用且不会吓人
                                Value::Float((l.confidence as f64 * 100.0).round() / 100.0),
                            ]
                        })
                        .collect();
                    self.vars.insert(name.to_string(), Value::Table(table));
                }

                Ok(NodeOutcome::ok(format!(
                    "识别到 {} 行 / {} 字",
                    out.lines.len(),
                    out.text.chars().count()
                )))
            }

            NodeKind::Notify { title, body } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok("[演练] 跳过通知".into()));
                }
                let title = self.resolve_text(title);
                let body = self.resolve_text(body);
                // 有端口走应用自己的通知权限（归属 MacRPA，可查询可申请）；
                // 没有端口（测试 / 裸二进制）回落 osascript——通知归属
                // 「脚本编辑器」，那边权限被关时系统会静默吞掉，报错也拿不到。
                if let Some(send) = &self.opts.notify {
                    (send.0)(&title, &body).map_err(CoreError::Other)?;
                } else {
                    let script = format!(
                        "display notification {} with title {}",
                        applescript_quote(&body),
                        applescript_quote(&title)
                    );
                    let out = std::process::Command::new("osascript")
                        .arg("-e")
                        .arg(script)
                        .output()
                        .map_err(|e| CoreError::Other(format!("无法运行 osascript：{e}")))?;
                    if !out.status.success() {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        return Err(CoreError::Other(format!(
                            "osascript 通知失败：{}",
                            stderr.trim()
                        )));
                    }
                }
                Ok(NodeOutcome::ok("已发送通知".into()))
            }

            NodeKind::Bark {
                key,
                title,
                body,
                group,
                url,
                level,
                sound,
            } => {
                let body = self.resolve_text(body);
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将通过 Bark 推送「{}」",
                        body.chars().take(24).collect::<String>()
                    )));
                }
                // 设备 Key 只有一串：节点里留空就用「设置 → 通知」里的默认值，
                // 免得每条流程都抄一遍。填了仍然以节点为准（临时推到另一台设备）。
                let mut cfg = self.opts.bark.clone();
                let own_key = self.resolve_text(key).trim().to_string();
                if !own_key.is_empty() {
                    cfg.key = own_key;
                }
                // 空 = 不传；分组 / 铃声 / 级别的默认值由 bark::send 从 cfg 补
                let opt = |v: &Option<String>| -> Option<String> {
                    let s = v.as_deref().map(|x| self.resolve_text(x)).unwrap_or_default();
                    let s = s.trim();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    }
                };
                // 先落成 String 再借出去：Message 里是 &str，直接内联会让临时值提前释放
                let title_v = opt(title);
                let group_v = opt(group);
                let url_v = opt(url);
                let level_v = opt(level);
                let sound_v = opt(sound);
                let msg = crate::bark::Message {
                    title: title_v.as_deref(),
                    body: &body,
                    group: group_v.as_deref(),
                    url: url_v.as_deref(),
                    level: level_v.as_deref(),
                    sound: sound_v.as_deref(),
                };
                crate::bark::send(&cfg, &msg)?;
                Ok(NodeOutcome::ok("已通过 Bark 推送".into()))
            }

            NodeKind::Webhook {
                channel,
                title,
                body,
            } => {
                let body = self.resolve_text(body);
                let title_v = title
                    .as_deref()
                    .map(|t| self.resolve_text(t))
                    .unwrap_or_default();
                let title_v = title_v.trim().to_string();
                let title_opt = if title_v.is_empty() {
                    None
                } else {
                    Some(title_v.as_str())
                };

                // 通道按 id 挑；没填 id 时只有"恰好配了一个"才敢猜——
                // 多个通道里随便挑一个发出去，比报错更难排查。
                let want = self.resolve_text(channel).trim().to_string();
                let picked: crate::webhook::Channel = if want.is_empty() {
                    match self.opts.webhooks.as_slice() {
                        [one] => one.clone(),
                        [] => {
                            return Err(CoreError::Other(
                                "还没配 Webhook 通道：到「设置 → 通知」加一个".into(),
                            ))
                        }
                        _ => {
                            return Err(CoreError::Other(
                                "配了多个 Webhook 通道，请在这个节点里选一个".into(),
                            ))
                        }
                    }
                } else {
                    match self.opts.webhooks.iter().find(|c| c.id == want) {
                        Some(c) => c.clone(),
                        None => {
                            return Err(CoreError::Other(format!(
                                "找不到 Webhook 通道「{want}」：可能已被删除，到「设置 → 通知」检查"
                            )))
                        }
                    }
                };

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将推送到「{}」：{}",
                        picked.display_name(),
                        body.chars().take(24).collect::<String>()
                    )));
                }
                let msg = crate::webhook::Message {
                    title: title_opt,
                    body: &body,
                };
                crate::webhook::send(&picked, &msg)?;
                Ok(NodeOutcome::ok(format!("已推送到「{}」", picked.display_name())))
            }

            NodeKind::Human { message, .. } => Ok(NodeOutcome::paused(self.resolve_text(message))),

            NodeKind::Http {
                method,
                url,
                body,
                headers,
                into,
                timeout_secs,
                save_to,
                mode,
                max_events,
            } => {
                let mode = mode.trim().to_ascii_lowercase();
                if !matches!(mode.as_str(), "request" | "sse") {
                    return Err(CoreError::Other(format!(
                        "HTTP 模式「{mode}」不认识（可用 request / sse）"
                    )));
                }
                let url = self.resolve_text(url);
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(CoreError::Other(format!(
                        "URL 必须以 http:// 或 https:// 开头：{url}"
                    )));
                }
                let headers: Vec<String> = headers.iter().map(|h| self.resolve_text(h)).collect();
                let timeout = if *timeout_secs == 0 { 30 } else { *timeout_secs };

                // SSE 流式模式：GET 订阅，收满 max_events 条或到时间预算
                if mode == "sse" {
                    if self.opts.dry_run {
                        return Ok(NodeOutcome::ok(format!(
                            "[演练] 将订阅 SSE {url}（收 {max_events} 条或 {timeout}s 预算）"
                        )));
                    }
                    let events =
                        http::sse_stream(&url, &headers, *max_events as usize, timeout)?;
                    let arr: Vec<serde_json::Value> = events
                        .iter()
                        .map(|e| {
                            serde_json::json!({
                                "event": e.event,
                                "data": e.data,
                                "id": e.id,
                            })
                        })
                        .collect();
                    let json = serde_json::to_string(&arr)
                        .map_err(|e| CoreError::Other(format!("序列化事件失败：{e}")))?;
                    let n = events.len();
                    self.vars.insert(into.clone(), Value::Str(json));
                    return Ok(NodeOutcome::ok(format!(
                        "SSE {url} → 收到 {n} 条事件 → ${into}"
                    )));
                }

                let method = method.trim().to_uppercase();
                let body = body.as_ref().map(|b| self.resolve_text(b));
                let save_to = save_to.as_ref().map(|s| self.resolve_path(s)).filter(|s| !s.trim().is_empty());

                if self.opts.dry_run {
                    let extra = save_to
                        .as_ref()
                        .map(|p| format!("，响应存文件 → {p}"))
                        .unwrap_or_default();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将请求 {method} {url}（超时 {timeout}s{extra}）"
                    )));
                }

                let msg = match &save_to {
                    // 落盘模式：字节原样写文件（下载图片/视频/附件），变量里存路径
                    Some(path) => {
                        if let Some(dir) = std::path::Path::new(path).parent() {
                            std::fs::create_dir_all(dir)
                                .map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
                        }
                        let raw = http::request_raw(&method, &url, body.as_deref(), &headers, timeout)?;
                        std::fs::write(path, &raw.bytes)
                            .map_err(|e| CoreError::Other(format!("写入文件失败：{e}")))?;
                        self.vars.insert(into.clone(), Value::Str(path.clone()));
                        format!(
                            "{method} {url} → HTTP {}，已存文件 {}（{} KB）→ ${into}",
                            raw.status,
                            path,
                            (raw.bytes.len() / 1024).max(1)
                        )
                    }
                    None => {
                        let resp = http::request(&method, &url, body.as_deref(), &headers, timeout)?;
                        let len = resp.body.chars().count();
                        self.vars.insert(into.clone(), Value::Str(resp.body));
                        format!("{method} {url} → HTTP {}（{len} 字符）", resp.status)
                    }
                };
                Ok(NodeOutcome::ok(msg))
            }

            NodeKind::M3u8 {
                url,
                output,
                quality,
                concurrency,
                headers,
                remux,
                timeout_secs,
                into,
            } => {
                let url = self.resolve_text(url);
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(CoreError::Other(format!(
                        "m3u8 地址必须以 http:// 或 https:// 开头：{url}"
                    )));
                }
                let output = self.resolve_path(output);
                if output.trim().is_empty() {
                    return Err(CoreError::Other("没有指定保存路径".into()));
                }
                let headers: Vec<String> = headers.iter().map(|h| self.resolve_text(h)).collect();
                let quality = quality.trim().to_ascii_lowercase();
                let timeout = if *timeout_secs == 0 { 30 } else { *timeout_secs };

                if self.opts.dry_run {
                    let extra = if *remux { "，用 ffmpeg 转封装成 mp4" } else { "" };
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将下载 {url}（{quality} 清晰度，{concurrency} 并发）→ {output}{extra}"
                    )));
                }

                let summary = crate::m3u8::download(&crate::m3u8::DownloadOpts {
                    url: &url,
                    output: &output,
                    quality: &quality,
                    concurrency: *concurrency,
                    headers,
                    timeout_secs: timeout,
                    remux: *remux,
                    cancel: self.opts.cancel.clone(),
                })?;
                self.vars.insert(into.clone(), Value::Str(summary.path.clone()));
                let dur = if summary.duration_secs > 0.0 {
                    format!("，时长约 {:.0} 分", summary.duration_secs / 60.0)
                } else {
                    String::new()
                };
                let q = if summary.quality.is_empty() {
                    String::new()
                } else {
                    format!("（{}）", summary.quality)
                };
                Ok(NodeOutcome::ok(format!(
                    "下载 {}{q}：{} 片，{} MB{dur} → {} → ${into}",
                    url,
                    summary.segments,
                    summary.bytes / 1024 / 1024,
                    summary.path
                )))
            }

            NodeKind::Ws {
                url,
                message,
                max_messages,
                timeout_secs,
                into,
            } => {
                let url = self.resolve_text(url);
                if !(url.starts_with("ws://") || url.starts_with("wss://")) {
                    return Err(CoreError::Other(format!(
                        "WebSocket 地址必须以 ws:// 或 wss:// 开头：{url}"
                    )));
                }
                let message = message.as_ref().map(|m| self.resolve_text(m));
                if message.as_ref().map(|m| m.trim().is_empty()).unwrap_or(true) && *max_messages == 0 {
                    return Err(CoreError::Other(
                        "WebSocket 节点既不发也不收（消息为空且收 0 条），没有意义".into(),
                    ));
                }
                if self.opts.dry_run {
                    let send_info = message
                        .as_ref()
                        .map(|m| format!("，先发「{}」", m.chars().take(24).collect::<String>()))
                        .unwrap_or_default();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将连接 {url}{send_info}，收 {max_messages} 条（预算 {timeout_secs}s）"
                    )));
                }
                let msgs = crate::ws::ws_roundtrip(
                    &url,
                    message.as_deref(),
                    *max_messages as usize,
                    *timeout_secs,
                )?;
                let n = msgs.len();
                let arr: Vec<serde_json::Value> = msgs
                    .iter()
                    .map(|m| serde_json::json!({ "kind": m.kind, "text": m.text }))
                    .collect();
                let json = serde_json::to_string(&arr)
                    .map_err(|e| CoreError::Other(format!("序列化消息失败：{e}")))?;
                self.vars.insert(into.clone(), Value::Str(json));
                Ok(NodeOutcome::ok(format!(
                    "WebSocket {url} → 收到 {n} 条消息 → ${into}"
                )))
            }

            NodeKind::Ssh {
                host,
                port,
                user,
                password,
                command,
                timeout_secs,
                into,
            } => {
                let host = self.resolve_text(host);
                let user = user.as_ref().map(|u| self.resolve_text(u));
                let password = password.as_ref().map(|p| self.resolve_text(p));
                let command = self.resolve_text(command);
                if host.trim().is_empty() {
                    return Err(CoreError::Other("SSH 主机不能为空".into()));
                }
                if command.trim().is_empty() {
                    return Err(CoreError::Other("SSH 要执行的命令不能为空".into()));
                }
                let who = match user.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                    Some(u) => format!("{u}@{}", host.trim()),
                    None => host.trim().to_string(),
                };
                if self.opts.dry_run {
                    let preview: String = command.chars().take(40).collect();
                    let pw = if password.as_deref().map(|p| !p.trim().is_empty()).unwrap_or(false) {
                        "，密码认证"
                    } else {
                        "，密钥认证"
                    };
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将在 {who}:{port} 执行「{preview}」{pw}（预算 {timeout_secs}s）"
                    )));
                }
                let out = crate::ssh::ssh_exec(
                    &host,
                    *port,
                    user.as_deref(),
                    password.as_deref(),
                    &command,
                    *timeout_secs,
                )?;
                if let Some(v) = into {
                    self.vars.insert(v.clone(), Value::Str(out.stdout.clone()));
                }
                Ok(NodeOutcome::ok(format!(
                    "SSH {who} → 退出码 {}，stdout {} 字节{}",
                    out.exit_code,
                    out.stdout.len(),
                    into.as_ref().map(|v| format!(" → ${v}")).unwrap_or_default()
                )))
            }

            NodeKind::OpenApp {
                bundle_id,
                path,
                wait_ms,
                wait_window_secs,
                into,
            } => {
                let bid = self.resolve_text(bundle_id);
                if bid.trim().is_empty() {
                    return Err(CoreError::Other("没有指定要打开的 App".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将打开 {bid}")));
                }

                let pid = self.ax.open_app(&bid, path.as_deref(), *wait_ms)?;
                if let Some(name) = into.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    self.vars.insert(name.to_string(), Value::Int(pid as i64));
                }

                // 等待窗口就绪：open_app 等到的是进程出现，窗口常要再过几秒，
                // 紧接着的点击会落到还没画出来的界面上。轮询 300ms，等到就提前
                // 继续；超时不报错（无窗口应用是合法形态），在日志里说明。
                let mut window_note = String::new();
                if pid > 0 && *wait_window_secs > 0 {
                    let deadline = std::time::Instant::now() + Duration::from_secs(*wait_window_secs);
                    loop {
                        match self.ax.has_window(pid) {
                            Some(true) => {
                                window_note = "，窗口已就绪".into();
                                break;
                            }
                            Some(false) => {
                                if self.cancelled() {
                                    return Err(CoreError::Cancelled("已中止".into()));
                                }
                                if std::time::Instant::now() >= deadline {
                                    window_note = format!(
                                        "，等窗口等了 {wait_window_secs}s（可能是无窗口应用，继续往下跑）"
                                    );
                                    break;
                                }
                            }
                            // 适配器判断不了窗口（测试替身）：保持旧行为，不等待
                            None => break,
                        }
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
                Ok(NodeOutcome::ok(if pid > 0 {
                    format!("已打开 {bid}（pid {pid}{window_note}）")
                } else {
                    format!("已打开 {bid}")
                }))
            }

            NodeKind::LanShare {
                action,
                paths,
                into,
            } => {
                let act = action.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 局域网共享 {act}")));
                }
                match act.as_str() {
                    "start" | "开始" => {
                        // 逐项过一遍变量替换：`$保存路径` 是最常见的写法
                        let wanted: Vec<String> = paths
                            .iter()
                            .map(|p| self.resolve_path(p).trim().to_string())
                            .filter(|p| !p.is_empty())
                            .collect();
                        if wanted.is_empty() {
                            return Err(CoreError::Other(
                                "局域网共享没有填要共享的文件或文件夹".into(),
                            ));
                        }
                        let list: Vec<std::path::PathBuf> =
                            wanted.iter().map(std::path::PathBuf::from).collect();
                        let info = crate::share::start_global(&list)?;
                        self.vars
                            .insert(into.clone(), Value::Str(info.url.clone()));
                        Ok(NodeOutcome::ok(format!(
                            "已共享 {} 项：{}（→ ${into}）",
                            wanted.len(),
                            info.url
                        )))
                    }
                    "stop" | "停止" => {
                        crate::share::stop_global();
                        Ok(NodeOutcome::ok("已停止局域网共享，链接失效".into()))
                    }
                    other => Err(CoreError::Other(format!(
                        "不认识的共享操作「{other}」，可用：start / stop"
                    ))),
                }
            }

            NodeKind::Ai {
                system,
                prompt,
                input,
                into,
                json,
                model,
                temperature,
                max_tokens,
                extra,
            } => {
                // 提示词要支持「文字里夹变量」：`$Result 请根据以上内容回答`
                // 才是用户真正会写的句子。resolve_text 只认整串是变量名，
                // 用在这里会让提示词原样发给模型——模型自然说"你没给我内容"。
                //
                // 渲染前先记下查不到的变量名：拼错大小写（`$result` vs `$Result`）
                // 时渲染结果是**原样保留**的 `$result`，一路发到模型那里，
                // 用户只能看到"模型说没内容"，完全看不出是变量名写错了。
                let mut missing = self.missing_vars(prompt);
                if let Some(i) = input.as_ref() {
                    missing.extend(self.missing_vars(i));
                }
                missing.sort();
                missing.dedup();

                let prompt = self.render_prompt(prompt);
                if prompt.trim().is_empty() {
                    return Err(CoreError::Other("AI 节点没有填写提示词".into()));
                }

                // 上游材料可能很长，拼在提示词后面而不是塞进 prompt 里：
                // 用户在界面上改提示词时不该被几千字的数据淹掉。
                let user = match input.as_ref().map(|i| self.render_prompt(i)) {
                    Some(t) if !t.trim().is_empty() => format!("{prompt}\n\n---\n\n{t}"),
                    _ => prompt.clone(),
                };

                if self.opts.dry_run {
                    // 演练不烧 token：只报告将要发什么，不发
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将调用 AI（{} 字提示词 → ${into}）{}",
                        user.chars().count(),
                        missing_var_note(&missing)
                    )));
                }

                let cfg = self.opts.ai.clone();
                let system = system.as_ref().map(|s| self.render_prompt(s));
                let req = crate::ai::ChatRequest {
                    system: system.as_deref(),
                    user: &user,
                    history: Vec::new(),
                    json_mode: *json,
                    model: model.as_deref(),
                    temperature: *temperature,
                    max_tokens: *max_tokens,
                    images: Vec::new(),
                    extra: self.parse_extra(extra)?,
                };
                let reply = crate::ai::chat(&cfg, &req)?;

                let stored = if *json {
                    // 解析失败就是失败：把一段"不是 JSON 的 JSON"存进变量，
                    // 后面的 `$x.字段` 会全部取到空值，排查成本比直接报错高得多。
                    crate::ai::parse_json_value(&reply.text)?
                } else {
                    Value::Str(reply.text.clone())
                };
                self.vars.insert(into.clone(), stored);

                let mut msg = format!(
                    "AI 返回 {} 字",
                    reply.text.chars().count()
                );
                if reply.usage.completion_tokens > 0 {
                    msg.push_str(&format!(
                        "（{} 入 / {} 出 token）",
                        reply.usage.prompt_tokens, reply.usage.completion_tokens
                    ));
                }
                msg.push_str(&missing_var_note(&missing));
                Ok(NodeOutcome::ok(msg))
            }
            NodeKind::AiBatch {
                source,
                prompt,
                system,
                column,
                model,
                limit,
                skip_errors,
                into,
            } => {
                let src = self
                    .vars
                    .get(source)
                    .cloned()
                    .ok_or_else(|| CoreError::Other(format!("变量 ${source} 不存在")))?;
                let table = match src {
                    Value::Table(t) => t,
                    other => {
                        return Err(CoreError::Other(format!(
                            "AI 批量处理要表格，${source} 是 {}（先用 excel_read 或 JSON 解析拿到表格）",
                            other.type_name()
                        )))
                    }
                };
                let total = match limit {
                    Some(n) if *n > 0 => table.len().min(*n as usize),
                    _ => table.len(),
                };
                if total == 0 {
                    return Ok(NodeOutcome::ok("来源表格为空，没有需要处理的行".into()));
                }

                let col_name = {
                    let c = column.trim();
                    if c.is_empty() { "AI结果" } else { c }
                };
                let mut out = table.clone();
                let col_idx = match out.column_index(&col_name) {
                    Some(i) => i,
                    None => {
                        out.columns.push(Column::new(col_name));
                        let width = out.columns.len();
                        // 已有行不会自动变宽（push_row 只在写入时对齐），
                        // 不补空格后面按列下标写值会直接越界
                        for row in out.rows.iter_mut() {
                            row.resize(width, Value::Null);
                        }
                        width - 1
                    }
                };

                if self.opts.dry_run {
                    // 演练不烧 token：只报告规模
                    let changed = match table.column_index(&col_name) {
                        Some(_) => "覆盖已有列",
                        None => "新增一列",
                    };
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将对 {total} 行逐行调 AI，{changed}「{col_name}」→ ${into}"
                    )));
                }

                let cfg = self.opts.ai.clone();
                let sys = system.as_ref().map(|s| self.render_prompt(s));
                let mut done = 0usize;
                let mut failed = 0usize;
                // `$row` 可能被循环节点占用：先存原值，结束时恢复，
                // 否则这个节点会把循环的当前行悄悄改掉
                let prev_row = self.vars.get("row").cloned();
                let result: CoreResult<()> = (|| {
                    for i in 0..total {
                        if self.cancelled() {
                            return Err(CoreError::Cancelled("AI 批量处理被中止".into()));
                        }
                        // 把当前行绑成 $row（列名做 key），提示词里 `$row.标题` 才可用
                        let mut m = std::collections::BTreeMap::new();
                        if let Some(row) = out.rows.get(i) {
                            for (j, col) in out.columns.iter().enumerate() {
                                m.insert(
                                    col.name.clone(),
                                    row.get(j).cloned().unwrap_or(Value::Null),
                                );
                            }
                        }
                        self.vars.insert("row".into(), Value::Map(m));
                        let user = self.render_prompt(prompt);
                        let req = crate::ai::ChatRequest {
                            system: sys.as_deref(),
                            user: &user,
                            history: Vec::new(),
                            json_mode: false,
                            model: model.as_deref(),
                            temperature: None,
                            max_tokens: None,
                            images: Vec::new(),
                            extra: None,
                        };
                        match crate::ai::chat(&cfg, &req) {
                            Ok(reply) => {
                                if let Some(row) = out.rows.get_mut(i) {
                                    row[col_idx] = Value::Str(reply.text.trim().to_string());
                                }
                                done += 1;
                            }
                            Err(e) if *skip_errors => {
                                if let Some(row) = out.rows.get_mut(i) {
                                    row[col_idx] = Value::Str(format!("[失败] {e}"));
                                }
                                failed += 1;
                            }
                            Err(e) => {
                                return Err(CoreError::Other(format!(
                                    "第 {} 行 AI 调用失败：{e}（可勾选「跳过失败行」继续）",
                                    i + 1
                                )))
                            }
                        }
                    }
                    Ok(())
                })();
                match prev_row {
                    Some(v) => {
                        self.vars.insert("row".into(), v);
                    }
                    None => {
                        self.vars.remove("row");
                    }
                }
                result?;

                let rows = out.len();
                self.vars.insert(into.clone(), Value::Table(out));
                Ok(NodeOutcome::ok(format!(
                    "AI 批量 → {done} 行成功{}{}（{rows} 行 → ${into}）",
                    if failed > 0 {
                        format!("，{failed} 行失败")
                    } else {
                        String::new()
                    },
                    if total < rows {
                        format!("，本次只处理前 {total} 行")
                    } else {
                        String::new()
                    }
                )))
            }
            NodeKind::AiImage {
                prompt,
                model,
                size,
                into,
                extra,
            } => {
                // 画面描述同样是"文字里夹变量"的场景（"画一只$动物"），
                // 和 AI 对话节点的提示词保持一致的模板语义
                let prompt = self.render_prompt(prompt);
                if prompt.trim().is_empty() {
                    return Err(CoreError::Other("AI 生图节点没有填写画面描述".into()));
                }
                let into = self.resolve_path(into);
                if into.trim().is_empty() {
                    return Err(CoreError::Other("AI 生图节点没有指定保存路径".into()));
                }

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将生成图片 → {into}（{} 字描述）",
                        prompt.chars().count()
                    )));
                }

                let cfg = self.opts.ai_image.clone();
                let result = crate::ai::generate_image(
                    &cfg,
                    &crate::ai::ImageRequest {
                        prompt: &prompt,
                        model: model.as_deref(),
                        size: size.as_deref(),
                        extra: self.parse_extra(extra)?,
                    },
                )?;

                // 目录不存在就创建：用户写 ~/Pictures/海报/xxx.png 时
                // 不该要求他先手动建目录
                if let Some(dir) = std::path::Path::new(&into).parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
                }
                std::fs::write(&into, &result.bytes)
                    .map_err(|e| CoreError::Other(format!("写入图片失败：{e}") ) )?;

                let kb = result.bytes.len() / 1024;
                self.vars.insert(into.clone(), Value::Str(into.clone()));
                Ok(NodeOutcome::ok(format!(
                    "图片已保存（{} KB）→ {into}",
                    kb.max(1)
                )))
            }

            NodeKind::AiVideo {
                prompt,
                model,
                duration,
                size,
                poll_secs,
                into,
                extra,
            } => {
                let prompt = self.resolve_text(prompt);
                if prompt.trim().is_empty() {
                    return Err(CoreError::Other("AI 文生视频节点没有填写画面描述".into()));
                }
                let into = self.resolve_path(into);
                if into.trim().is_empty() {
                    return Err(CoreError::Other("AI 文生视频节点没有指定保存路径".into()));
                }

                let duration_txt = duration
                    .filter(|d| *d > 0)
                    .map(|d| format!("{d} 秒，"))
                    .unwrap_or_default();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将生成视频（{}{}字描述）→ {into}，最长等 {} 秒",
                        duration_txt,
                        prompt.chars().count(),
                        if *poll_secs == 0 { 600 } else { *poll_secs }
                    )));
                }

                let cfg = self.opts.ai_video.clone();
                let result = crate::ai::generate_video(
                    &cfg,
                    &crate::ai::VideoRequest {
                        prompt: &prompt,
                        model: model.as_deref(),
                        duration: *duration,
                        size: size.as_deref(),
                        poll_secs: if *poll_secs == 0 { 600 } else { *poll_secs },
                        extra: self.parse_extra(extra)?,
                    },
                )?;

                if let Some(dir) = std::path::Path::new(&into).parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
                }
                std::fs::write(&into, &result.bytes)
                    .map_err(|e| CoreError::Other(format!("写入视频失败：{e}")))?;

                let mb = (result.bytes.len() / 1024 / 1024).max(1);
                self.vars.insert(into.clone(), Value::Str(into.clone()));
                Ok(NodeOutcome::ok(format!(
                    "视频已保存（{} MB，等了 {} 秒）→ {into}",
                    mb, result.waited_secs
                )))
            }
            NodeKind::VectorStore {
                mode,
                kb,
                text,
                into,
                top_k,
            } => {
                let kb = self.resolve_text(kb);
                if kb.trim().is_empty() {
                    return Err(CoreError::Other("向量库节点没有填写知识库名".into()));
                }
                let text = self.resolve_text(text);
                if text.trim().is_empty() {
                    return Err(CoreError::Other(match mode.as_str() {
                        "query" => "向量库检索没有填写查询内容",
                        _ => "向量库写入没有填写文本内容",
                    }
                    .into()));
                }
                let dir = self
                    .opts
                    .vector_dir
                    .clone()
                    .ok_or_else(|| CoreError::Other("向量库目录未配置（vector_dir）".into()))?;

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(match mode.as_str() {
                        "query" => format!(
                            "[演练] 将在知识库「{kb}」检索「{}」前 {} 条",
                            text.chars().take(20).collect::<String>(),
                            top_k
                        ),
                        _ => format!(
                            "[演练] 将把「{}…」写入知识库「{kb}」",
                            text.chars().take(20).collect::<String>()
                        ),
                    }));
                }

                // 向量化：write 和 query 都希望把文本交给向量模型。
                // 但**不是所有服务商都有 `/embeddings`**（比如只做对话的中转），
                // 404 就让整个流程停在一个"和 AI 无关"的节点上太说不过去。
                // 拿不到向量就退回关键词检索，并在结果里说明，用户配好向量模型后自动升级。
                let cfg = self.opts.ai_embed.clone();
                let emb = match crate::ai::embed(
                    &cfg,
                    &crate::ai::EmbedRequest {
                        input: &text,
                        model: None, // 设置页的向量模型已经写死模型名；节点级覆盖等有需求再加
                    },
                ) {
                    Ok(e) => e,
                    Err(e) => {
                        return self.vector_store_keyword(
                            &dir, &kb, &text, mode, into, *top_k, e.to_string(),
                        )
                    }
                };

                match mode.as_str() {
                    "query" => {
                        let hits = crate::vector_store::query(
                            &dir,
                            &kb,
                            &emb.vector,
                            &text,
                            (*top_k).max(1) as usize,
                        )
                        .map_err(CoreError::Other)?;
                        if hits.is_empty() {
                            return Ok(NodeOutcome::ok(format!(
                                "知识库「{kb}」还是空的——先用 write 模式写入几条再检索"
                            )));
                        }
                        let rows: Vec<Value> = hits
                            .iter()
                            .map(|h| {
                                let mut m = std::collections::BTreeMap::new();
                                m.insert("text".to_string(), Value::Str(h.text.clone()));
                                m.insert(
                                    "score".to_string(),
                                    Value::Float(((h.score * 1000.0).round() / 1000.0) as f64),
                                );
                                Value::Map(m)
                            })
                            .collect();
                        // 检索结果同时给两个形态：into 变量是结构化数组
                        // （给 ai 节点的 prompt 拼 $json 用），消息里是人能读的摘要
                        let summary = hits
                            .iter()
                            .take(3)
                            .map(|h| {
                                format!(
                                    "· {}（{:.2}）",
                                    h.text.chars().take(24).collect::<String>(),
                                    h.score
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if let Some(name) = into.clone().filter(|s| !s.trim().is_empty()) {
                            self.vars.insert(name, Value::List(rows));
                        }
                        Ok(NodeOutcome::ok(format!(
                            "命中 {} 条（最高相似度 {:.2}）：\n{summary}",
                            hits.len(),
                            hits[0].score
                        )))
                    }
                    _ => {
                        let n = crate::vector_store::add(&dir, &kb, &emb.model, &text, emb.vector)
                            .map_err(CoreError::Other)?;
                        Ok(NodeOutcome::ok(format!(
                            "已写入知识库「{kb}」（共 {n} 条）"
                        )))
                    }
                }
            }
            NodeKind::FindImage {
                template,
                threshold,
                region,
                click,
                into,
            } => {
                let tpl_path = self.resolve_path(template);
                if tpl_path.trim().is_empty() {
                    return Err(CoreError::Other("找图节点没有指定模板图片".into()));
                }
                let into = self.resolve_text(into);
                let threshold = threshold.clamp(0.0, 1.0);
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 在屏幕上找 {}（阈值 {:.0}%）→ ${into}{}",
                        tpl_path,
                        threshold * 100.0,
                        if *click { "，找到就点" } else { "" }
                    )));
                }

                // 模板先读一遍：路径写错要在这里就报，别等截完图才失败
                let tpl = crate::image_match::Gray::load(std::path::Path::new(&tpl_path))?;

                // 截图（区域留空 = 主屏全屏）
                let shot = std::env::temp_dir()
                    .join(format!("macrpa-find-{}.png", uuid::Uuid::new_v4()));
                match self.capture {
                    Some(c) => c.capture(&shot, *region)?,
                    None => capture_screen(&shot, *region, 0, None, false)?,
                }
                // 缩放比要在删文件前算：它读的是 PNG 头
                let scale = screen_scale(&shot, self.capture.and_then(|c| c.display()));
                let hay = crate::image_match::Gray::load(&shot)?;
                let _ = std::fs::remove_file(&shot);

                // 像素坐标 → 屏幕点：除以缩放比，再加区域偏移
                let (ox, oy) = region
                    .map(|r| (r.origin.x, r.origin.y))
                    .unwrap_or((0.0, 0.0));
                let to_point = |x: usize, y: usize| {
                    Point::new(
                        ox + (x as f64 + tpl.w as f64 / 2.0) / scale,
                        oy + (y as f64 + tpl.h as f64 / 2.0) / scale,
                    )
                };

                let mut m = BTreeMap::new();
                match crate::image_match::find(&hay, &tpl, threshold) {
                    Some(f) => {
                        let p = to_point(f.x, f.y);
                        m.insert("found".into(), Value::Bool(true));
                        m.insert("x".into(), Value::Int(p.x.round() as i64));
                        m.insert("y".into(), Value::Int(p.y.round() as i64));
                        // 相似度保留三位小数，日志里读起来不刺眼
                        m.insert(
                            "score".into(),
                            Value::Float((f.score * 1000.0).round() / 1000.0),
                        );
                        self.vars.insert(into.clone(), Value::Map(m));

                        let mut msg = format!(
                            "找到模板 @ ({:.0}, {:.0})，相似度 {:.0}%",
                            p.x,
                            p.y,
                            f.score * 100.0
                        );
                        if *click {
                            self.ax.click_point(p)?;
                            msg.push_str("，已点击");
                        }
                        Ok(NodeOutcome::ok(msg))
                    }
                    None => {
                        // 找不到不算失败：`found=false` 已经写进变量，
                        // 由条件节点决定"找不到就走另一条路"
                        m.insert("found".into(), Value::Bool(false));
                        self.vars.insert(into.clone(), Value::Map(m));
                        Ok(NodeOutcome::ok(format!(
                            "屏幕上没找到模板（阈值 {:.0}%）",
                            threshold * 100.0
                        )))
                    }
                }
            }

            NodeKind::Vision {
                prompt,
                image,
                into,
                click,
                model,
                timeout_secs,
            } => {
                let prompt = self.resolve_text(prompt);
                if prompt.trim().is_empty() {
                    return Err(CoreError::Other("AI 看图节点没有填写要找什么".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 看图定位「{}」→ ${into}{}",
                        prompt.chars().take(20).collect::<String>(),
                        if *click { "，找到就点" } else { "" }
                    )));
                }

                // 1) 图从哪来：指定文件，或现截一张全屏
                let (path, temp) = match image.as_ref().map(|p| self.resolve_path(p)) {
                    Some(p) if !p.trim().is_empty() => (std::path::PathBuf::from(p), false),
                    _ => {
                        let p = std::env::temp_dir()
                            .join(format!("macrpa-vision-{}.png", uuid::Uuid::new_v4()));
                        match self.capture {
                            Some(c) => c.capture(&p, None)?,
                            None => capture_screen(&p, None, 0, None, false)?,
                        }
                        (p, true)
                    }
                };

                // 2) 换算出屏幕点。模型按约定给的是 0–1 的相对比例（不受各家接口
                //    内部缩放的影响）；老版本模型仍可能回像素值，这里按 >1 识别出来
                //    并以截图缩放比兜底。
                let png = png_size(&path);
                let display = self.capture.and_then(|c| c.display()).filter(|d| d.is_sane());
                let scale = screen_scale(&path, display);
                let data_url = crate::ai::image_data_url(&path, 8 * 1024 * 1024);
                if temp {
                    let _ = std::fs::remove_file(&path);
                }
                let data_url = data_url?;

                let cfg = self.opts.ai.clone();
                let reply = crate::ai::vision(
                    &cfg,
                    &prompt,
                    &data_url,
                    model.as_deref(),
                    *timeout_secs,
                )?;

                // 3) 解析：模型偶尔会包一层 ```json，这里容忍
                let parsed = crate::ai::parse_json_value(&reply.text).unwrap_or(Value::Null);
                let found = match &parsed {
                    Value::Map(m) => matches!(m.get("found"), Some(Value::Bool(true))),
                    _ => false,
                };
                let coord = |k: &str| -> f64 {
                    match &parsed {
                        Value::Map(m) => match m.get(k) {
                            Some(Value::Int(i)) => *i as f64,
                            Some(Value::Float(f)) => *f,
                            Some(Value::Str(s)) => s.trim().parse().unwrap_or(0.0),
                            _ => 0.0,
                        },
                        _ => 0.0,
                    }
                };
                let (px, py) = (coord("x"), coord("y"));

                if !found {
                    self.vars.insert(into.clone(), parsed.clone());
                    let text = match &parsed {
                        Value::Map(m) => match m.get("text") {
                            Some(Value::Str(s)) => s.clone(),
                            _ => String::new(),
                        },
                        _ => reply.text.chars().take(80).collect(),
                    };
                    // 找不到不算节点失败：流程常常要"找不到就走另一条路"，
                    // found=false 已经写进变量，由条件节点决定下一步
                    return Ok(NodeOutcome::ok(format!(
                        "没找到「{prompt}」{}",
                        if text.is_empty() {
                            String::new()
                        } else {
                            format!("（模型说：{text}）")
                        }
                    )));
                }

                // 逻辑尺寸用来把 0–1 的比例换成屏幕点；拿不到 DisplayInfo 时用
                // 截图自身尺寸 ÷ 缩放比兜底。
                let (lw, lh) = match display {
                    Some(d) => (d.width, d.height),
                    None => (
                        png.map(|(w, _)| w).unwrap_or(0) as f64 / scale,
                        png.map(|(_, h)| h).unwrap_or(0) as f64 / scale,
                    ),
                };
                let (sx, sy) = if (0.0..=1.0).contains(&px) && (0.0..=1.0).contains(&py) {
                    (px * lw, py * lh)
                } else {
                    // 老格式：像素坐标，按截图缩放比换回逻辑点
                    (px / scale, py / scale)
                };

                // 变量里也存屏幕点，和日志 / 点击保持一致；模型的原始输出留一份，
                // 方便排查模型是不是没按相对坐标答。
                let mut out = parsed.clone();
                if let Value::Map(m) = &mut out {
                    m.insert("raw_x".into(), Value::Float(px));
                    m.insert("raw_y".into(), Value::Float(py));
                    m.insert("x".into(), Value::Int(sx.round() as i64));
                    m.insert("y".into(), Value::Int(sy.round() as i64));
                }
                self.vars.insert(into.clone(), out);

                let mut msg = format!("找到「{prompt}」@ 屏幕 ({sx:.0}, {sy:.0})");
                if *click {
                    // CGEvent 在没辅助功能权限时会静默丢弃，日志却写"已点击"——
                    // 先把权限点破，免得用户以为点了、实际什么也没发生。
                    if !self.ax.permission().accessibility {
                        return Err(CoreError::Other(
                            "已定位到目标，但辅助功能权限未授予，模拟点击会被系统丢弃。\
                             到「设置 → 权限」授权并重启 App 后再运行"
                                .into(),
                        ));
                    }
                    self.ax.click_point(Point::new(sx, sy))?;
                    msg.push_str("，已点击");
                }
                Ok(NodeOutcome::ok(msg))
            }
            // ---------- 浏览器 ----------

            NodeKind::BrowserOpen {
                browser,
                headless,
                port,
                profile,
                url,
                keep_open,
                user_agent,
                viewport,
                locale,
                proxy,
            } => {
                self.exec_browser_open(
                    browser,
                    headless,
                    port,
                    profile,
                    url,
                    keep_open,
                    user_agent,
                    viewport,
                    locale,
                    proxy,
                )
            }

            NodeKind::BrowserTab { by, value } => {
                // 网址里的 $变量先替换，再判断/匹配
                let value = self.resolve_text(value);
                let pick = crate::browser::TabPick::parse(by, &value)?;

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将切到{}", pick.label())));
                }

                // 有会话才谈得上"切"。这里先查会话再查驱动：没有会话时
                // "先加打开浏览器节点"能直接指路，而"环境不支持浏览器自动化"
                // 会把人引到错误的排查方向（单测里驱动是空的，真机不会是）
                if self.browser.is_none() {
                    return Err(CoreError::Other(NEED_BROWSER.into()));
                }
                let driver = self.browser_driver;
                let session = self.browser.as_mut().expect("上面刚检查过");

                let target = match &pick {
                    crate::browser::TabPick::New(url) => {
                        session.open_tab(driver, url.as_deref())?
                    }
                    _ => session.switch_tab(driver, &pick)?,
                };

                let title = if target.title.trim().is_empty() {
                    "无标题"
                } else {
                    target.title.trim()
                };
                let url: String = target.url.chars().take(60).collect();
                if url.is_empty() {
                    Ok(NodeOutcome::ok(format!("已切到「{title}」")))
                } else {
                    Ok(NodeOutcome::ok(format!("已切到「{title}」{url}")))
                }
            }

            NodeKind::BrowserNavigate { url, timeout_ms } => {
                let url = self.resolve_text(url);
                if url.trim().is_empty() {
                    return Err(CoreError::Other("打开网页节点没有填写网址".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将打开 {url}")));
                }
                let title = self.require_browser()?.navigate(&url, *timeout_ms)?;
                Ok(NodeOutcome::ok(format!("已打开 {url}（{title}）")))
            }

            NodeKind::BrowserClick { selector } => {
                let selector = self.resolve_text(selector);
                if selector.trim().is_empty() {
                    return Err(CoreError::Other("网页点击节点没有填写 CSS 选择器".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将点击 {selector}")));
                }
                self.require_browser()?.click(&selector)?;
                Ok(NodeOutcome::ok(format!("已点击 {selector}")))
            }

            NodeKind::BrowserType {
                selector,
                text,
                captcha,
            } => {
                let selector = self.resolve_text(selector);
                if selector.trim().is_empty() {
                    return Err(CoreError::Other("网页输入节点没有填写 CSS 选择器".into()));
                }
                // 验证码模式：填了 captcha 就忽略 text，先识别再输入。
                let captcha = captcha
                    .as_ref()
                    .map(|s| self.resolve_text(s))
                    .filter(|s| !s.trim().is_empty());

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(match &captcha {
                        Some(cap) => format!("[演练] 将识别验证码 {cap} 并填入 {selector}"),
                        None => format!(
                            "[演练] 将往 {selector} 输入 {} 字",
                            self.resolve_text(text).chars().count()
                        ),
                    }));
                }

                let mut recognized = None;
                let text = match captcha {
                    Some(cap) => {
                        // 临时文件用完就删：验证码一张就够，别留下满目录的截图
                        let shot = std::env::temp_dir().join(format!(
                            "macrpa-captcha-{}-{}.png",
                            std::process::id(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_nanos())
                                .unwrap_or(0)
                        ));
                        let _cleanup = RemoveFileOnDrop(shot.clone());
                        let shot_str = shot.to_string_lossy().to_string();
                        let bytes = self.require_browser()?.screenshot_element(&cap, &shot_str)?;

                        // 优先用设置里的「验证码模型」：自带 Vision OCR 对
                        // 干扰线/扭曲字符基本没救，模型看图明显更准。
                        let raw = if let Some(cfg) = self.opts.ai_ocr.as_ref() {
                            let data_url =
                                crate::ai::image_data_url(&shot, 8 * 1024 * 1024)?;
                            crate::ai::captcha_text(cfg, &data_url, cfg.timeout_secs)?
                        } else {
                            let ocr = self.ocr.ok_or_else(|| {
                                CoreError::Other(
                                    "验证码识别需要 OCR：请到「设置 → AI → 验证码模型」配一个支持图片输入的模型，或让本机 OCR 可用"
                                        .into(),
                                )
                            })?;
                            let langs = vec!["en-US".to_string()];
                            ocr.recognize(&shot, &langs, false)?.text
                        };
                        let code = clean_captcha(&raw);
                        if code.is_empty() {
                            return Err(CoreError::Other(format!(
                                "验证码识别结果为空（截到 {bytes} 字节，模型原样返回「{}」）：确认 {cap} 指向图片/画布本身，而不是空白容器",
                                raw.trim()
                            )));
                        }
                        if code.chars().count() > 12 {
                            return Err(CoreError::Other(format!(
                                "验证码模型返回的内容不像验证码（{} 字）：{}。检查 {cap} 是否截到了整块登录面板",
                                code.chars().count(),
                                code
                            )));
                        }
                        recognized = Some(code.clone());
                        code
                    }
                    None => self.resolve_text(text),
                };

                self.require_browser()?.fill(&selector, &text)?;
                Ok(NodeOutcome::ok(match recognized {
                    Some(code) => format!("已识别验证码「{code}」并填入 {selector}"),
                    None => format!("已输入 {} 字到 {selector}", text.chars().count()),
                }))
            }

            NodeKind::BrowserRead { selector, into } => {
                let selector = selector
                    .as_ref()
                    .map(|s| self.resolve_text(s))
                    .filter(|s| !s.trim().is_empty());
                let into = self.resolve_text(into);
                if into.trim().is_empty() {
                    return Err(CoreError::Other("读取网页节点没有指定存入变量".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将读取网页文本 → ${into}")));
                }
                let text = self.require_browser()?.text(selector.as_deref())?;
                let n = text.chars().count();
                self.vars.insert(into.clone(), Value::Str(text));
                Ok(NodeOutcome::ok(format!("读到 {n} 字 → ${into}")))
            }

            NodeKind::BrowserEval { js, into } => {
                let js = self.resolve_text(js);
                if js.trim().is_empty() {
                    return Err(CoreError::Other("执行 JS 节点没有填写脚本".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将执行 JS（{} 字符）→ ${into}",
                        js.chars().count()
                    )));
                }
                let value = self.require_browser()?.eval(&js)?;
                let summary = match &value {
                    Value::Str(s) => format!("{} 字符", s.chars().count()),
                    _ => value.type_name().to_string(),
                };
                self.vars.insert(into.clone(), value);
                Ok(NodeOutcome::ok(format!("JS 执行成功（{summary}）→ ${into}")))
            }

            NodeKind::BrowserScreenshot { path } => {
                let path = self.resolve_path(path);
                if path.trim().is_empty() {
                    return Err(CoreError::Other("网页截图节点没有指定保存路径".into()));
                }
                // CDP 截图回的是 PNG 字节流。路径没带扩展名（另存为面板里删掉了
                // 后缀，或旧版默认名 untitled）会存出一张"不是图片的图片"——补上
                let path = if std::path::Path::new(&path).extension().is_none() {
                    format!("{path}.png")
                } else {
                    path
                };
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 将截图 → {path}")));
                }
                let bytes = self.require_browser()?.screenshot(&path)?;
                self.vars.insert(path.clone(), Value::Str(path.clone()));
                Ok(NodeOutcome::ok(format!(
                    "截图已保存（{} KB）→ {path}",
                    (bytes / 1024).max(1)
                )))
            }

            NodeKind::BrowserCookie {
                op,
                domain,
                source,
                into,
            } => {
                use crate::flow::CookieOp;
                let dom = domain
                    .as_deref()
                    .map(|d| self.resolve_text(d))
                    .filter(|d| !d.trim().is_empty());
                match op {
                    CookieOp::Get => {
                        let into = into
                            .as_deref()
                            .map(|s| self.resolve_text(s))
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| "cookies".to_string());
                        if self.opts.dry_run {
                            return Ok(NodeOutcome::ok(format!(
                                "[演练] 导出 Cookie{} → ${into}",
                                dom.as_deref()
                                    .map(|d| format!("（域名 {d}）"))
                                    .unwrap_or_default()
                            )));
                        }
                        let list = self.require_browser()?.cookies(dom.as_deref())?;
                        let n = list.len();
                        self.vars.insert(into.clone(), Value::List(list));
                        if n == 0 {
                            return Ok(NodeOutcome::ok(format!(
                                "没拿到 Cookie{}（可能还没登录，或域名填错了）→ ${into}",
                                dom.as_deref()
                                    .map(|d| format!("：{d}"))
                                    .unwrap_or_default()
                            )));
                        }
                        // 只报条数，不打值 —— 变量里有会话凭证
                        Ok(NodeOutcome::ok(format!(
                            "已导出 {n} 条 Cookie → ${into}（含登录凭证，勿外传）"
                        )))
                    }
                    CookieOp::Set => {
                        let name = source
                            .as_deref()
                            .map(|s| self.resolve_text(s))
                            .unwrap_or_default();
                        let key = name.trim().trim_start_matches('$').to_string();
                        if key.is_empty() {
                            return Err(CoreError::Other(
                                "Cookie 节点（写入）没有指定来源变量".into(),
                            ));
                        }
                        let value = self.vars.get(&key).cloned().ok_or_else(|| {
                            CoreError::Other(format!("变量 ${key} 不存在（Cookie 来源）"))
                        })?;
                        if self.opts.dry_run {
                            return Ok(NodeOutcome::ok(format!(
                                "[演练] 将把 ${key} 的 Cookie 写入浏览器"
                            )));
                        }
                        let n = self.require_browser()?.set_cookies(&value)?;
                        Ok(NodeOutcome::ok(format!(
                            "已写入 {n} 条 Cookie{}",
                            dom.as_deref()
                                .map(|d| format!("（域名 {d}）"))
                                .unwrap_or_default()
                        )))
                    }
                    CookieOp::Clear => {
                        if self.opts.dry_run {
                            return Ok(NodeOutcome::ok(format!(
                                "[演练] 清除 Cookie{}",
                                dom.as_deref()
                                    .map(|d| format!("（域名 {d}）"))
                                    .unwrap_or_default()
                            )));
                        }
                        let n = self.require_browser()?.clear_cookies(dom.as_deref())?;
                        Ok(NodeOutcome::ok(if n == 0 {
                            "已清空浏览器全部 Cookie".to_string()
                        } else {
                            format!("已清除 {n} 条 Cookie")
                        }))
                    }
                }
            }

            // ------------------------------------------------ 网页采集
            NodeKind::BrowserWait {
                selector,
                state,
                timeout_ms,
                idle_ms,
            } => {
                let selector = self.resolve_text(selector);
                let awaiting_net = matches!(state.as_str(), "idle" | "networkidle" | "response");
                if selector.trim().is_empty() && !matches!(state.as_str(), "idle" | "networkidle") {
                    return Err(CoreError::Other(if state == "response" {
                        "等响应节点要填响应网址的一部分（如 /api/list）".into()
                    } else {
                        "等待元素节点没有填写选择器".into()
                    }));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(if awaiting_net {
                        format!("[演练] 将等{}", if state == "response" { "指定响应" } else { "网络空闲" })
                    } else {
                        format!(
                            "[演练] 将等元素 {selector} 变为 {}",
                            match state.as_str() {
                                "gone" => "消失",
                                "hidden" => "不可见",
                                "exists" => "存在",
                                _ => "可见",
                            }
                        )
                    }));
                }
                let started = std::time::Instant::now();
                let got = self
                    .require_browser()?
                    .wait_for(&selector, state, *timeout_ms, *idle_ms)?;
                let waited = started.elapsed().as_millis();
                if awaiting_net {
                    return Ok(NodeOutcome::ok(format!("{got}（等了 {waited} ms）")));
                }
                let what = match got.as_str() {
                    "gone" => "已消失",
                    "hidden" => "已不可见",
                    _ => "已可见",
                };
                Ok(NodeOutcome::ok(format!("{what}（等了 {waited} ms）")))
            }

            NodeKind::BrowserExtract {
                row,
                columns,
                into,
                limit,
                next,
                max_pages,
                dedupe,
                append,
            } => {
                self.exec_browser_extract(row, columns, into, *limit, next, *max_pages, *dedupe, *append)
            }

            NodeKind::BrowserKey {
                combo,
                selector,
                text,
                delay_ms,
            } => {
                self.exec_browser_key(combo, selector.as_deref(), text, *delay_ms)
            }

            NodeKind::BrowserAssert {
                kind,
                selector,
                attr,
                expect,
                js,
                contains,
                screenshot,
            } => {
                self.exec_browser_assert(
                kind,
                selector,
                attr,
                expect,
                js,
                *contains,
                screenshot.as_deref(),
            )
            }

            NodeKind::BrowserRoute {
                action,
                pattern,
                status,
                body,
                content_type,
            } => {
                self.exec_browser_route(action, pattern, *status, body, content_type)
            }

            NodeKind::BrowserRecord { action, path, into } => {
                self.exec_browser_record(action, path, into)
            }

            NodeKind::BrowserVisual {
                baseline,
                path,
                threshold,
                into,
            } => {
                self.exec_browser_visual(baseline, path, *threshold, into)
            }

            NodeKind::BrowserNetwork {
                action,
                wait_ms,
                into,
                filter,
            } => {
                let filter = self.resolve_text(filter);
                let act = action.trim().to_ascii_lowercase();
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 网络抓包 {act}")));
                }
                match act.as_str() {
                    "start" | "开始" => {
                        self.require_browser()?.net_start()?;
                        Ok(NodeOutcome::ok("开始记录网络请求".into()))
                    }
                    "stop" | "停止" => {
                        self.require_browser()?.net_stop()?;
                        Ok(NodeOutcome::ok("停止记录网络请求".into()))
                    }
                    _ => {
                        let table = self.require_browser()?.net_read(*wait_ms, &filter)?;
                        let n = table.len();
                        self.vars.insert(into.clone(), Value::Table(table));
                        Ok(NodeOutcome::ok(if n == 0 {
                            format!(
                                "没抓到响应（等了 {wait_ms} ms）。抓包要先用 start 打开记录，\
                                 且只统计打开之后发生的请求 → ${into}"
                            )
                        } else {
                            format!("抓到 {n} 条响应 → ${into}")
                        }))
                    }
                }
            }

            NodeKind::BrowserDownload {
                trigger,
                dir,
                into,
                timeout_ms,
            } => {
                let dir = self.resolve_path(dir);
                let trigger = self.resolve_text(trigger);
                if dir.trim().is_empty() {
                    return Err(CoreError::Other("下载节点没有指定保存目录".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 下载到 {dir}")));
                }
                let path = std::path::Path::new(&dir);
                let before = crate::browser::snapshot_files(path);
                let session = self.require_browser()?;
                session.set_download_dir(&dir)?;

                if trigger.trim().is_empty() {
                    self.vars.insert(into.clone(), Value::Str(dir.clone()));
                    return Ok(NodeOutcome::ok(format!(
                        "下载目录已设为 {dir}（没填触发元素，不等待文件）"
                    )));
                }

                session.click(&trigger)?;
                // 用完就放开借用：wait_new_file 是纯文件系统轮询，不需要会话
                let file = crate::browser::wait_new_file(path, &before, *timeout_ms)?;
                let saved = file.to_string_lossy().to_string();
                self.vars.insert(into.clone(), Value::Str(saved.clone()));
                let kb = std::fs::metadata(&file).map(|m| m.len() / 1024).unwrap_or(0);
                Ok(NodeOutcome::ok(format!("已下载（{kb} KB）→ {saved}")))
            }

            NodeKind::BrowserForm {
                action,
                selector,
                value,
            } => {
                let selector = self.resolve_text(selector);
                let value = self.resolve_text(value);
                let act = action.trim().to_ascii_lowercase();
                if act != "main" && selector.trim().is_empty() {
                    return Err(CoreError::Other(format!(
                        "表单操作「{act}」需要填写选择器"
                    )));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!("[演练] 表单操作 {act}")));
                }
                let session = self.require_browser()?;
                match act.as_str() {
                    "select" | "选择" => {
                        let picked = session.select_option(&selector, &value)?;
                        Ok(NodeOutcome::ok(format!("已选择「{picked}」")))
                    }
                    "upload" | "上传" => {
                        session.upload_file(&selector, &value)?;
                        Ok(NodeOutcome::ok(format!("已选择文件 {value}")))
                    }
                    "hover" | "悬停" => {
                        session.hover(&selector)?;
                        Ok(NodeOutcome::ok("已悬停".into()))
                    }
                    "iframe" => {
                        let url = session.use_frame(&value)?;
                        Ok(NodeOutcome::ok(format!("已切进 iframe：{url}")))
                    }
                    "main" | "主文档" => {
                        session.use_main_frame();
                        Ok(NodeOutcome::ok("已回到主文档".into()))
                    }
                    other => Err(CoreError::Other(format!(
                        "不认识的表单操作「{other}」，可用：select / upload / hover / iframe / main"
                    ))),
                }
            }

            NodeKind::Break => {
                let Some(frame) = self.loops.pop() else {
                    return Err(CoreError::InvalidFlow(
                        "「跳出循环」只能放在循环体里".into(),
                    ));
                };
                Ok(NodeOutcome::AfterLoop(
                    frame.node_id,
                    format!("跳出循环（第 {} 轮）", frame.index + 1),
                ))
            }

            NodeKind::Continue => {
                let Some(loop_id) = self.loops.last().map(|f| f.node_id.clone()) else {
                    return Err(CoreError::InvalidFlow(
                        "「进入下一轮」只能放在循环体里".into(),
                    ));
                };
                match self.advance_loop_body() {
                    Some(entry) => Ok(NodeOutcome::jump_to(entry, "跳到下一轮".into())),
                    None => Ok(NodeOutcome::AfterLoop(
                        loop_id,
                        "已是最后一轮，退出循环".into(),
                    )),
                }
            }

            NodeKind::Custom { node, args } => {
                // id 也走模板：一份清单可以被"按变量选节点"的流程复用
                let id = self.render_template(node);
                let Some(def) = self
                    .opts
                    .custom_nodes
                    .iter()
                    .find(|c| c.id == id)
                    .cloned()
                else {
                    let known: Vec<&str> =
                        self.opts.custom_nodes.iter().map(|c| c.id.as_str()).collect();
                    return Err(CoreError::InvalidFlow(format!(
                        "自定义节点「{id}」不在清单里{}。到「设置 → 自定义节点」里补上，\
                         或者把节点改成清单里已有的。",
                        if known.is_empty() {
                            "（当前一条都没有）".to_string()
                        } else {
                            format!("（当前有：{}）", known.join(" / "))
                        }
                    )));
                };
                let given = def.merge_args(args)?;
                self.exec_custom(&def, &given)
            }

            NodeKind::Parallel { flows } => {
                if self.opts.dry_run {
                    let names: Vec<String> = flows.iter().map(|f| self.render_template(f).trim().to_string()).collect();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将并行执行 {} 条流程：{}",
                        names.len(),
                        names.join("、")
                    )));
                }
                self.exec_parallel(flows)
            }

            NodeKind::SubFlow { flow_id } => {
                let sub = self
                    .opts
                    .sub_flows
                    .iter()
                    .find(|f| &f.id == flow_id)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::InvalidFlow(format!(
                            "子流程「{flow_id}」不存在（可能已被删除，或还没保存过）"
                        ))
                    })?;

                if self.opts.depth >= MAX_SUB_DEPTH {
                    return Err(CoreError::InvalidFlow(format!(
                        "子流程嵌套超过 {MAX_SUB_DEPTH} 层，很可能是「{}」间接调用了自己",
                        sub.name
                    )));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将调用子流程「{}」（{} 个节点）",
                        sub.name,
                        sub.nodes.len()
                    )));
                }

                // 子流程跑在**同一个引擎语义**里：变量是同一份（进来先拷贝、跑完写回），
                // 于是"父流程 set_var → 子流程读 → 父流程继续用"是自然成立的。
                // 不用另一套上下文，也不搞参数传递——RPA 的复用九成就是
                // "把这几个变量带过去、把那几个结果带回来"。
                let mut sub_opts = self.opts.clone();
                sub_opts.depth = self.opts.depth + 1;
                // 起跑点 / 试跑 / 断点只作用于外层：子流程永远从头跑，
                // 否则"试跑一个子流程节点"会连子流程的内部节点也一起停，难以理解。
                sub_opts.start_from = None;
                sub_opts.stop_after = None;
                // 断点也不进子流程：节点 id 在不同流程里会重名（都是 n1/n2 这种），
                // 带着走会出现"停在一个我没设过断点的节点上"，比不调试更难理解。
                sub_opts.debug = None;
                // 进度同理：子流程里的节点 id 是另一条流程的画布坐标，
                // 写进外层进度表会让父流程的画布去高亮一个它根本没有的节点。
                // 子流程节点本身执行完会由外层 leave 一次，高亮停得住。
                sub_opts.progress = None;

                let mut sub_engine = Engine::new(self.ax, sub_opts).with_vars(self.vars.clone());
                if let Some(ocr) = self.ocr {
                    sub_engine = sub_engine.with_ocr(ocr);
                }
                if let Some(driver) = self.browser_driver {
                    sub_engine = sub_engine.with_browser(driver);
                }
                if let Some(capture) = self.capture {
                    sub_engine = sub_engine.with_capture(capture);
                }

                let report = sub_engine.run(&sub);
                // 变量先写回，再判断状态：子流程就算失败了，它跑过的 set_var
                // 也已经生效——把上下文丢掉会让错误更难查。
                self.vars = report.variables;
                self.log.extend(report.steps);

                match report.status {
                    RunStatus::Completed => Ok(NodeOutcome::ok(format!(
                        "子流程「{}」执行完成",
                        sub.name
                    ))),
                    RunStatus::Cancelled => Err(CoreError::Cancelled(format!(
                        "子流程「{}」里被中止",
                        sub.name
                    ))),
                    RunStatus::Paused => Ok(NodeOutcome::Paused {
                        message: format!("子流程「{}」里暂停了（人工接管 / 断点）", sub.name),
                    }),
                    RunStatus::Failed => Err(CoreError::NodeFailed {
                        node: format!("子流程「{}」", sub.name),
                        message: report
                            .error
                            .unwrap_or_else(|| "子流程执行失败（没有更具体的错误）".into()),
                    }),
                }
            }

            NodeKind::McpCall {
                server,
                tool,
                args,
                into,
                save_to,
            } => {
                let key = self.resolve_text(server);
                let tool = self.resolve_text(tool);
                if tool.trim().is_empty() {
                    return Err(CoreError::Other("MCP 节点没有选择工具".into()));
                }

                let Some(cfg) = crate::mcp::ServerConfig::find(&self.opts.mcp, &key) else {
                    return Err(CoreError::Other(format!(
                        "MCP 服务「{key}」没有安装或已停用 —— 到「插件市场」装上它，再回到这里选工具"
                    )));
                };

                // 参数是 JSON 字符串。**先解析成 JSON 树，再在树上替换变量**：
                // 反过来的话，变量值里带个引号就会把 JSON 撕成两半。
                // 而且 `$rows` 这种表格变量必须替换成真正的数组——按字符串
                // 替换只会得到 `[表格 12 行]`，服务端根本没法用。
                let parsed_args = if args.trim().is_empty() {
                    serde_json::json!({})
                } else {
                    let raw = self.resolve_text(args);
                    let tree = serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| {
                        CoreError::Other(format!(
                            "MCP 参数不是合法 JSON：{e}；当前内容：{}",
                            raw.chars().take(200).collect::<String>()
                        ))
                    })?;
                    self.resolve_json(&tree)
                };
                if !parsed_args.is_object() {
                    return Err(CoreError::Other(
                        "MCP 参数必须是 JSON 对象，例如 {\"path\": \"/tmp/a.txt\"}".into(),
                    ));
                }

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将调用 {}.{}（参数 {} 个字段）",
                        cfg.id,
                        tool,
                        parsed_args.as_object().map(|o| o.len()).unwrap_or(0)
                    )));
                }

                let timeout = self.opts.mcp_timeout_secs.max(1);
                let result = crate::mcp::call_tool(cfg, &tool, &parsed_args, timeout)?;

                // 服务端标了 isError 就是失败：静默存一个错误字符串进变量，
                // 后面的节点会拿着它继续跑，最后在完全无关的地方出错
                if result.is_error {
                    return Err(CoreError::Other(format!(
                        "MCP 工具 {}.{tool} 返回错误：{}",
                        cfg.id,
                        result.text.chars().take(300).collect::<String>()
                    )));
                }

                // 有结构化结果就存结构，`$x.字段` 才用得上；否则存文本
                let stored = match &result.json {
                    Some(json) => crate::ai::parse_json_value(&json.to_string())
                        .unwrap_or_else(|_| Value::Str(result.text.clone())),
                    None => Value::Str(result.text.clone()),
                };
                self.vars.insert(into.clone(), stored);

                let mut message = format!(
                    "{}.{tool} → {} 字（{}）",
                    cfg.id,
                    result.text.chars().count(),
                    cfg.transport.kind()
                );
                if let Some(path) = save_to.as_ref().map(|p| self.resolve_path(p)) {
                    if !path.trim().is_empty() {
                        let path = path.trim().to_string();
                        // 优先取结构化结果里的正文（markitdown 返回 {"result": "# md"}）；
                        // 没有就退回纯文本，再退回整段 JSON。
                        let body = result
                            .json
                            .as_ref()
                            .and_then(|j| {
                                ["result", "content", "markdown", "text"]
                                    .iter()
                                    .find_map(|k| {
                                        j.get(*k)
                                            .and_then(|v| v.as_str())
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .map(str::to_string)
                                    })
                            })
                            .or_else(|| {
                                (!result.text.trim().is_empty()).then(|| result.text.clone())
                            })
                            .or_else(|| {
                                result.json.as_ref().map(|j| {
                                    serde_json::to_string_pretty(j)
                                        .unwrap_or_else(|_| j.to_string())
                                })
                            })
                            .unwrap_or_default();
                        // 服务端有时会回一个只有空 result 的壳（{"result": ""}）
                        let empty_wrapper = serde_json::from_str::<serde_json::Value>(body.trim())
                            .ok()
                            .and_then(|v| v.as_object().cloned())
                            .map(|o| {
                                o.len() == 1
                                    && o.get("result")
                                        .and_then(|r| r.as_str())
                                        == Some("")
                            })
                            .unwrap_or(false);
                        if body.trim().is_empty() || empty_wrapper {
                            return Err(CoreError::Other(format!(
                                "MCP 工具 {}.{tool} 返回了空内容，没有写入 {path}。\
                                 检查参数里的 uri / 地址是否指向可直接读取的文档",
                                cfg.id
                            )));
                        }
                        if let Some(parent) = std::path::Path::new(&path).parent() {
                            if !parent.as_os_str().is_empty() {
                                std::fs::create_dir_all(parent).map_err(|e| {
                                    CoreError::Other(format!(
                                        "创建目录 {} 失败：{e}",
                                        parent.display()
                                    ))
                                })?;
                            }
                        }
                        std::fs::write(&path, &body).map_err(|e| {
                            CoreError::Other(format!("写入 {path} 失败：{e}"))
                        })?;
                        message.push_str(&format!("；已写入 {path}"));
                    }
                }

                Ok(NodeOutcome::ok(message))
            }

            NodeKind::Notion {
                action,
                token,
                target,
                payload,
                into,
                timeout_secs,
            } => {
                let action = action.trim().to_ascii_lowercase();
                let target = self.resolve_text(target);
                if target.trim().is_empty() {
                    return Err(CoreError::Other(
                        "Notion 节点没填 target（数据库 / 页面 / 块 ID）".into(),
                    ));
                }
                // token：节点里填的优先，留空走环境变量 NOTION_TOKEN
                let token = match token.as_ref().map(|t| self.resolve_text(t)) {
                    Some(t) if !t.trim().is_empty() => t,
                    _ => std::env::var("NOTION_TOKEN").unwrap_or_default(),
                };
                let payload = payload.as_ref().map(|p| self.resolve_text(p));
                let timeout = if *timeout_secs == 0 { 30 } else { *timeout_secs };

                if self.opts.dry_run {
                    // 校验动作与 payload 形状，让演练也能提前抓低级错误
                    crate::notion::validate_action(&action, payload.as_deref())?;
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将调 Notion {action}（target {}…，超时 {timeout}s）",
                        target.chars().take(8).collect::<String>()
                    )));
                }

                let result = crate::notion::call(
                    &token,
                    &action,
                    &target,
                    payload.as_deref(),
                    timeout,
                )?;
                let body_len = result.body.chars().count();
                self.vars.insert(into.clone(), Value::Str(result.body));
                Ok(NodeOutcome::ok(format!(
                    "Notion {action} → HTTP {}（{body_len} 字符）→ ${into}",
                    result.status
                )))
            }

            NodeKind::FreeApi {
                api,
                params,
                into,
                save_to,
                token,
                url_into,
                timeout_secs,
            } => {
                let def = crate::freeapi::api_def(api.trim()).ok_or_else(|| {
                    CoreError::Other(format!(
                        "未知免费 API「{api}」。可用：{}",
                        crate::freeapi::APIS
                            .iter()
                            .map(|d| d.key)
                            .collect::<Vec<_>>()
                            .join(" / ")
                    ))
                })?;
                let params: Vec<String> =
                    params.iter().map(|p| self.resolve_text(p)).collect();
                let save_to = save_to
                    .as_ref()
                    .map(|s| self.resolve_path(s))
                    .filter(|s| !s.trim().is_empty());
                // token：节点字段优先，其次环境变量 ALAPI_TOKEN
                let token = token
                    .as_ref()
                    .map(|t| self.resolve_text(t))
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| {
                        std::env::var("ALAPI_TOKEN")
                            .ok()
                            .filter(|t| !t.trim().is_empty())
                    });

                let call = crate::freeapi::build_call(def, &params, token.as_deref())?;
                let timeout = if *timeout_secs == 0 { 30 } else { *timeout_secs };

                if self.opts.dry_run {
                    let extra = save_to
                        .as_ref()
                        .map(|p| format!("，图片存 → {p}"))
                        .unwrap_or_default();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将调 {}（{} {}）{extra}",
                        def.label, call.method, call.masked
                    )));
                }

                match crate::freeapi::execute(def, &call, save_to.as_deref(), timeout)? {
                    crate::freeapi::FreeApiOutput::Saved(path) => {
                        self.vars.insert(into.clone(), Value::Str(path.clone()));
                        Ok(NodeOutcome::ok(format!(
                            "{} → 图片已存 {}（路径 → ${into}）",
                            def.label, path
                        )))
                    }
                    crate::freeapi::FreeApiOutput::Text(body) => {
                        let (value, extra) = crate::freeapi::extract_result(def, &body)?;
                        let n = value.chars().count();
                        self.vars.insert(into.clone(), Value::Str(value));
                        let mut msg = format!("{} → {n} 字符 → ${into}", def.label);
                        if let Some(dest) = url_into {
                            match extra {
                                Some(v) => {
                                    self.vars.insert(dest.clone(), Value::Str(v));
                                    msg.push_str(&format!("，直链 → ${dest}"));
                                }
                                None => msg.push_str(&format!("，未取到直链（${dest} 未赋值）")),
                            }
                        }
                        Ok(NodeOutcome::ok(msg))
                    }
                }
            }

            NodeKind::BaiduTranslate {
                mode,
                q,
                from,
                to,
                reference,
                into,
                timeout_secs,
            } => {
                let q = self.resolve_text(q);
                if q.trim().is_empty() {
                    return Err(CoreError::Other("翻译节点没有填要翻译的文本".into()));
                }
                let mode = crate::baidu::Mode::parse(mode);
                let from = self.resolve_text(from);
                let to = self.resolve_text(to);
                let reference = reference.as_ref().map(|r| self.resolve_text(r));

                if self.opts.dry_run {
                    let chars = q.chars().count();
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将用{}把 {chars} 字文本从 {} 译成 {}",
                        mode.label(),
                        if from.trim().is_empty() { "auto" } else { from.trim() },
                        if to.trim().is_empty() { "zh" } else { to.trim() }
                    )));
                }

                let text = crate::baidu::translate(
                    &self.opts.baidu,
                    mode,
                    &q,
                    &from,
                    &to,
                    reference.as_deref(),
                    *timeout_secs,
                )?;
                let n = text.chars().count();
                self.vars.insert(into.clone(), Value::Str(text));
                Ok(NodeOutcome::ok(format!(
                    "{} → {n} 字译文 → ${into}",
                    mode.label()
                )))
            }

            NodeKind::ImgBase64 {
                source,
                data_uri,
                into,
            } => {
                let src = self.resolve_text(source).trim().to_string();
                if src.is_empty() {
                    return Err(CoreError::Other(
                        "图片转 base64 节点没有指定图片来源（本地路径或网址）".into(),
                    ));
                }

                if self.opts.dry_run {
                    let kind = if is_http_url(&src) { "下载" } else { "读取" };
                    return Ok(NodeOutcome::ok(format!("[演练] 将{kind} {src} 并编码")));
                }

                let bytes = if is_http_url(&src) {
                    // 走网址时不能只信状态码：200 + HTML 错误页很常见，
                    // ensure_image 会把接口实际说的话带进报错里
                    let resp = crate::http::request_raw("GET", &src, None, &[], 30)?;
                    crate::imgbytes::ensure_image(&resp.bytes, &src)?;
                    resp.bytes
                } else {
                    let path = self.resolve_path(&src);
                    let bytes = std::fs::read(&path).map_err(|e| {
                        CoreError::Other(format!("读取图片 {path} 失败：{e}"))
                    })?;
                    crate::imgbytes::ensure_image(&bytes, &path)?;
                    bytes
                };

                let fmt = crate::imgbytes::sniff(&bytes);
                let raw_len = bytes.len();
                use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
                let mut b64 = B64.encode(&bytes);
                if *data_uri {
                    // 认不出格式时退成 octet-stream：至少 <img> 还能按内容猜
                    let mime = fmt.map(|f| f.mime).unwrap_or("application/octet-stream");
                    b64 = format!("data:{mime};base64,{b64}");
                }

                let out_len = b64.chars().count();
                self.vars.insert(into.clone(), Value::Str(b64));
                Ok(NodeOutcome::ok(format!(
                    "{} → {raw_len} 字节 → base64 {out_len} 字符{} → ${into}",
                    fmt.map(|f| f.ext).unwrap_or("未知格式"),
                    if *data_uri { "（含 data URI 前缀）" } else { "" }
                )))
            }

            NodeKind::EmailSend {
                account,
                to,
                cc,
                subject,
                body,
                html,
                attachments,
            } => {
                let key = self.resolve_text(account);
                let acct = crate::email::Account::find(&self.opts.email, &key)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::Other(if key.trim().is_empty() {
                            "还没有配置邮箱账号 —— 到「设置 → 邮件账号」加一个".into()
                        } else {
                            format!("没有找到邮箱账号「{key}」—— 到「设置 → 邮件账号」检查一下")
                        })
                    })?;

                let to = crate::email::parse_recipients(&self.resolve_text(to))?;
                let cc = {
                    let raw = self.resolve_text(cc);
                    if raw.trim().is_empty() {
                        Vec::new()
                    } else {
                        crate::email::parse_recipients(&raw)?
                    }
                };
                let subject = self.resolve_text(subject);
                let body = self.resolve_text(body);
                let files: Vec<String> = attachments
                    .iter()
                    .map(|a| self.resolve_text(a))
                    .filter(|a| !a.trim().is_empty())
                    .collect();

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将用 {} 发信给 {}（主题：{subject}，附件 {} 个）",
                        acct.email,
                        to.join(", "),
                        files.len()
                    )));
                }

                let msg = crate::email::Message {
                    to: to.clone(),
                    cc: cc.clone(),
                    subject: subject.clone(),
                    body,
                    html: *html,
                    attachments: files,
                };
                let resp = crate::email::send(&acct, &msg, self.opts.email_timeout_secs)?;
                Ok(NodeOutcome::ok(format!(
                    "已发给 {}（主题：{}）· {resp}",
                    to.join(", "),
                    subject.chars().take(40).collect::<String>()
                )))
            }

            NodeKind::EmailRead {
                account,
                mailbox,
                query,
                limit,
                into,
                body_into,
            } => {
                let key = self.resolve_text(account);
                let acct = crate::email::Account::find(&self.opts.email, &key)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::Other(if key.trim().is_empty() {
                            "还没有配置邮箱账号 —— 到「设置 → 邮件账号」加一个".into()
                        } else {
                            format!("没有找到邮箱账号「{key}」")
                        })
                    })?;
                if acct.imap.is_none() {
                    return Err(CoreError::Other(format!(
                        "账号 {} 只配了发信（SMTP），收信还需要填 IMAP 服务器",
                        acct.email
                    )));
                }

                let mailbox = self.resolve_text(mailbox);
                let query = self.resolve_text(query);
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将从 {} 收 {} 封（条件：{}）",
                        if mailbox.trim().is_empty() { "INBOX" } else { &mailbox },
                        limit,
                        crate::email::search_criteria(&query)
                    )));
                }

                let mails = crate::email::fetch(
                    &acct,
                    &mailbox,
                    &query,
                    *limit,
                    self.opts.email_timeout_secs,
                )?;

                let mut table =
                    crate::value::DataTable::with_headers(&["uid", "from", "subject", "date", "body"]);
                for m in &mails {
                    table.push_row(vec![
                        Value::Int(m.uid as i64),
                        Value::Str(m.from.clone()),
                        Value::Str(m.subject.clone()),
                        Value::Str(m.date.clone()),
                        Value::Str(m.body.clone()),
                    ]);
                }
                let count = table.len();
                self.vars.insert(into.clone(), Value::Table(table));

                // 最新一封的正文单独存一份：拿验证码的流程只关心这一段，
                // 不该逼用户去表格里翻（`$表格.0.body` 这种路径 v1 才支持）
                if !body_into.trim().is_empty() {
                    let latest = mails.first().map(|m| m.body.clone()).unwrap_or_default();
                    self.vars.insert(body_into.clone(), Value::Str(latest));
                }

                if count == 0 {
                    return Ok(NodeOutcome::ok(format!(
                        "没有匹配的邮件（{}）",
                        crate::email::search_criteria(&query)
                    )));
                }
                Ok(NodeOutcome::ok(format!(
                    "收到 {count} 封，最新：{}",
                    mails[0].subject.chars().take(40).collect::<String>()
                )))
            }

            // ---------------------------------------------------------- Agent
            NodeKind::Agent {
                goal,
                context,
                tools,
                max_steps,
                allow_destructive,
                model,
                temperature,
                json,
                into,
                trace_into,
            } => {
                let goal = self.render_prompt(goal);
                if goal.trim().is_empty() {
                    return Err(CoreError::Other("Agent 节点没有填写任务目标".into()));
                }
                let context = context
                    .as_ref()
                    .map(|c| self.render_prompt(c))
                    .unwrap_or_default();
                let user = if context.trim().is_empty() {
                    goal
                } else {
                    format!("{goal}\n\n---\n\n{context}")
                };

                let max_steps = (*max_steps).clamp(1, crate::agent::MAX_STEPS_LIMIT);
                // 白名单在这里就解析：服务没装、工具名写错，演练时就能发现，
                // 而不是跑到第 3 步才看到"服务不存在"
                let tool_refs = crate::agent::resolve_tools(&self.opts.mcp, tools)?;

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将让 Agent 用 {} 个工具、最多 {max_steps} 步完成任务（{} 字）→ ${into}",
                        tool_refs.len(),
                        user.chars().count()
                    )));
                }

                let specs: Vec<crate::ai::ToolSpec> =
                    tool_refs.iter().map(|t| t.spec()).collect();
                let system = crate::agent::system_prompt(&tool_refs, max_steps);
                let mut messages = vec![
                    serde_json::json!({ "role": "system", "content": system }),
                    serde_json::json!({ "role": "user", "content": user }),
                ];
                let trace_name = trace_into
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let mut trace = trace_name.as_ref().map(|_| crate::agent::trace_table());

                let cfg = self.opts.ai.clone();
                let mut used = 0u32;
                let mut final_text = String::new();

                for step in 1..=max_steps {
                    // 中止检查放在每一轮模型调用之前：一次调用最长可能要等几十秒，
                    // 至少保证"点了停止，最多再多花一轮"
                    if self.cancelled() {
                        return Err(CoreError::Cancelled("Agent 已被中止".into()));
                    }
                    let reply = crate::ai::chat_tools(
                        &cfg,
                        &messages,
                        &specs,
                        model.as_deref(),
                        *temperature,
                        None,
                    )?;
                    messages.push(reply.message.clone());
                    used = step;

                    // 没有工具调用 = 模型认为信息够了，本轮就是最终答案
                    if reply.tool_calls.is_empty() {
                        final_text = reply.content.clone();
                        break;
                    }

                    for call in &reply.tool_calls {
                        let started = Instant::now();
                        let (label, ok, observation) = self.exec_agent_tool(
                            &tool_refs,
                            &call.name,
                            &call.arguments,
                            *allow_destructive,
                        );
                        let observation =
                            crate::agent::clip(&observation, crate::agent::OBSERVATION_CHARS);
                        messages.push(serde_json::json!({
                            "role": "tool",
                            "tool_call_id": call.id,
                            "content": observation,
                        }));
                        if let Some(t) = trace.as_mut() {
                            crate::agent::push_trace(
                                t,
                                step,
                                &reply.content,
                                &label,
                                &call.arguments,
                                &observation,
                                ok,
                                started.elapsed().as_millis(),
                            );
                        }
                    }
                }

                if final_text.trim().is_empty() {
                    return Err(CoreError::Other(format!(
                        "Agent 跑完 {max_steps} 步仍在调用工具，没有给出最终答案。把步数上限调大，或把目标写得更具体"
                    )));
                }

                let stored = if *json {
                    crate::ai::parse_json_value(&final_text)?
                } else {
                    Value::Str(final_text.clone())
                };
                self.vars.insert(into.clone(), stored);

                let mut msg = format!(
                    "Agent 用了 {used} 步，返回 {} 字 → ${into}",
                    final_text.chars().count()
                );
                if let (Some(name), Some(t)) = (trace_name, trace) {
                    msg.push_str(&format!("（轨迹 {} 行 → ${name}）", t.len()));
                    self.vars.insert(name, Value::Table(t));
                }
                Ok(NodeOutcome::ok(msg))
            }

            NodeKind::AgentStart {
                goal,
                context,
                tools,
                max_steps,
                allow_destructive,
                into,
                trace_into,
            } => {
                let goal = self.render_prompt(goal);
                if goal.trim().is_empty() {
                    return Err(CoreError::Other("Agent 启动节点没有填写任务目标".into()));
                }
                let max_steps = (*max_steps).clamp(1, crate::agent::MAX_STEPS_LIMIT);
                let tool_refs = crate::agent::resolve_tools(&self.opts.mcp, tools)?;

                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将初始化 Agent：{} 个工具、最多 {max_steps} 步 → ${into}",
                        tool_refs.len()
                    )));
                }

                let trace_name = trace_into.trim().to_string();
                let mut map: BTreeMap<String, Value> = BTreeMap::new();
                map.insert("goal".into(), Value::Str(goal));
                map.insert(
                    "context".into(),
                    Value::Str(
                        context
                            .as_ref()
                            .map(|c| self.render_prompt(c))
                            .unwrap_or_default(),
                    ),
                );
                map.insert("max_steps".into(), Value::Int(max_steps as i64));
                map.insert("steps".into(), Value::Int(0));
                map.insert("allow_destructive".into(), Value::Bool(*allow_destructive));
                // 工具清单序列化成 JSON 存进变量：后面每个决策节点直接读，
                // 不用每次 probe（否则 8 步就是 8 次额外的进程往返）
                map.insert(
                    "tools".into(),
                    crate::ai::json_to_value(&crate::agent::tools_to_json(&tool_refs)),
                );
                map.insert("history".into(), Value::List(Vec::new()));
                map.insert("trace_var".into(), Value::Str(trace_name.clone()));
                self.vars.insert(into.clone(), Value::Map(map));
                if !trace_name.is_empty() {
                    self.vars.insert(trace_name.clone(), Value::Table(crate::agent::trace_table()));
                }

                Ok(NodeOutcome::ok(format!(
                    "Agent 已就绪：{} 个工具，最多 {max_steps} 步 → ${into}",
                    tool_refs.len()
                )))
            }

            NodeKind::AgentDecide {
                agent,
                model,
                temperature,
                into,
            } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(
                        "[演练] 将让模型基于草稿本决定下一步".into(),
                    ));
                }
                let decision =
                    self.agent_decide(agent, model.as_deref(), *temperature)?;
                let action = decision
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("done")
                    .to_string();
                let thought = decision
                    .get("thought")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.vars.insert(into.clone(), Value::Map(decision));
                let msg = if action == "done" {
                    format!("Agent 决定直接回答（{} 字）→ ${into}", thought.chars().count())
                } else {
                    format!("Agent 决定调用 {action} → ${into}")
                };
                Ok(NodeOutcome::ok(msg))
            }

            NodeKind::AgentRoute {
                decision,
                done_label,
            } => {
                // 演练时决策节点没有真正跑模型，这里只能给出"会怎么走"的说明；
                // 真跑时缺边会报错并列出可用标签
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将按 $${decision} 的 action 选边（完成走「{}」）",
                        done_label.trim()
                    )));
                }
                let d = self.decision_map(decision)?;
                let action = d
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let is_done = action.is_empty() || action == "done";
                let label = if is_done {
                    done_label.trim().to_string()
                } else {
                    d.get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| action.clone())
                };

                if is_done {
                    // 完成分支可以不接：没有 done 标签的边就走无条件边，
                    // 这样"只有一个出口"的简单画布不用为了路由硬加标签
                    let has_edge = !flow.outgoing(&node.id, Some(&label)).is_empty();
                    return Ok(NodeOutcome::Next {
                        label: if has_edge { Some(label.clone()) } else { None },
                        message: format!("Agent 完成，出口「{label}」"),
                        tier: None,
                    });
                }

                if flow.outgoing(&node.id, Some(&label)).is_empty() {
                    let mut available: Vec<String> = flow
                        .edges
                        .iter()
                        .filter(|e| e.from == node.id)
                        .filter_map(|e| e.label.clone())
                        .collect();
                    available.sort();
                    available.dedup();
                    return Err(CoreError::Other(format!(
                        "Agent 路由没有标签「{label}」的出边。从本节点拉一条边、把标签填成「{label}」；当前已有标签：{}",
                        if available.is_empty() {
                            "（无）".to_string()
                        } else {
                            available.join(" / ")
                        }
                    )));
                }

                Ok(NodeOutcome::Next {
                    label: Some(label.clone()),
                    message: format!("Agent 路由到「{label}」"),
                    tier: None,
                })
            }

            NodeKind::AgentObserve {
                agent,
                decision,
                observation,
                ok,
                ms,
            } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将把 $${observation} 记为 Agent 的观察结果"
                    )));
                }
                let mut map = self.agent_map(agent)?;
                let d = self.decision_map(decision)?;
                let key = observation.trim().trim_start_matches('$').to_string();
                let raw = self.vars.get(&key).cloned().ok_or_else(|| {
                    CoreError::Other(format!(
                        "变量 ${key} 不存在——「Agent 观察」要接在工具节点后面，并填工具节点写入的变量名"
                    ))
                })?;
                let text = match &raw {
                    Value::Str(s) => s.clone(),
                    Value::Table(_) | Value::List(_) | Value::Map(_) => {
                        crate::agent::value_to_json(&raw).to_string()
                    }
                    other => other.display(),
                };
                let text = crate::agent::clip(&text, crate::agent::OBSERVATION_CHARS);

                let action = d
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let label = d
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(&action)
                    .to_string();
                let thought = d
                    .get("thought")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let call_id = d
                    .get("call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let step = map
                    .get("steps")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(0) as u32;

                // 历史里补一条 tool 消息：下一轮请求必须让每个 tool_call_id
                // 都有对应的 tool 回复，否则多数兼容端点会直接 400
                if let Some(Value::List(h)) = map.get_mut("history") {
                    h.push(crate::ai::json_to_value(&serde_json::json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": text,
                    })));
                }

                let trace_name = map
                    .get("trace_var")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !trace_name.is_empty() {
                    let mut t = match self.vars.get(&trace_name) {
                        Some(Value::Table(t)) => t.clone(),
                        _ => crate::agent::trace_table(),
                    };
                    let args = d
                        .get("args")
                        .map(|v| crate::agent::value_to_json(v).to_string())
                        .unwrap_or_default();
                    crate::agent::push_trace(
                        &mut t,
                        step,
                        &thought,
                        &label,
                        &args,
                        &text,
                        *ok,
                        ms.unwrap_or(0) as u128,
                    );
                    self.vars.insert(trace_name, Value::Table(t));
                }

                self.vars.insert(agent.clone(), Value::Map(map));
                Ok(NodeOutcome::ok(format!(
                    "已记录 {label} 的观察（{} 字）",
                    text.chars().count()
                )))
            }

            NodeKind::AgentFinish {
                decision,
                agent,
                json,
                into,
            } => {
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将把 Agent 最终答案写入 ${into}"
                    )));
                }
                let d = self.decision_map(decision)?;
                let action = d
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if action != "done" {
                    return Err(CoreError::Other(format!(
                        "Agent 还没完成（当前动作：{action}）——先让「Agent 观察」接回「Agent 决策」，等它给出 done"
                    )));
                }
                let text = d
                    .get("thought")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if text.trim().is_empty() {
                    return Err(CoreError::Other(
                        "Agent 的最终答案是空的——检查模型是否只返回了工具调用".into(),
                    ));
                }
                let stored = if *json {
                    crate::ai::parse_json_value(&text)?
                } else {
                    Value::Str(text.clone())
                };
                self.vars.insert(into.clone(), stored);

                if let Some(name) = agent.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(Value::Map(mut m)) = self.vars.get(name).cloned() {
                        m.insert("final".into(), Value::Str(text.clone()));
                        self.vars.insert(name.to_string(), Value::Map(m));
                    }
                }

                Ok(NodeOutcome::ok(format!(
                    "Agent 结论 {} 字 → ${into}",
                    text.chars().count()
                )))
            }

            NodeKind::AgentHandoff {
                flow_id,
                input,
                output,
                into,
            } => {
                let key = self.resolve_text(flow_id);
                let sub = self
                    .opts
                    .sub_flows
                    .iter()
                    .find(|f| f.id == key || f.name == key)
                    .cloned()
                    .ok_or_else(|| {
                        CoreError::InvalidFlow(format!(
                            "子 Agent「{key}」不存在（可能已被删除，或还没保存过）"
                        ))
                    })?;

                if self.opts.depth >= MAX_SUB_DEPTH {
                    return Err(CoreError::InvalidFlow(format!(
                        "子 Agent 嵌套超过 {MAX_SUB_DEPTH} 层，很可能是「{}」间接调用了自己",
                        sub.name
                    )));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将把「{}」当作子 Agent 调用（{} 个节点）",
                        sub.name,
                        sub.nodes.len()
                    )));
                }

                let inputs = self.handoff_inputs(input)?;
                let mut sub_vars = self.vars.clone();
                for (k, v) in inputs {
                    sub_vars.insert(k, v);
                }

                let mut sub_opts = self.opts.clone();
                sub_opts.depth = self.opts.depth + 1;
                sub_opts.start_from = None;
                sub_opts.stop_after = None;
                sub_opts.debug = None;
                sub_opts.progress = None;

                let mut sub_engine = Engine::new(self.ax, sub_opts).with_vars(sub_vars);
                if let Some(ocr) = self.ocr {
                    sub_engine = sub_engine.with_ocr(ocr);
                }
                if let Some(driver) = self.browser_driver {
                    sub_engine = sub_engine.with_browser(driver);
                }
                if let Some(capture) = self.capture {
                    sub_engine = sub_engine.with_capture(capture);
                }

                let report = sub_engine.run(&sub);
                match report.status {
                    RunStatus::Completed => {}
                    RunStatus::Cancelled => {
                        return Err(CoreError::Cancelled(format!(
                            "子 Agent「{}」里被中止",
                            sub.name
                        )))
                    }
                    RunStatus::Paused => {
                        return Ok(NodeOutcome::Paused {
                            message: format!("子 Agent「{}」里暂停了（人工接管 / 断点）", sub.name),
                        })
                    }
                    RunStatus::Failed => {
                        return Err(CoreError::NodeFailed {
                            node: format!("子 Agent「{}」", sub.name),
                            message: report
                                .error
                                .clone()
                                .unwrap_or_else(|| "子 Agent 执行失败（没有更具体的错误）".into()),
                        })
                    }
                }
                self.log.extend(report.steps);

                let out_key = output.trim().trim_start_matches('$').to_string();
                if out_key.is_empty() {
                    return Err(CoreError::Other(
                        "「子 Agent」节点要填结果变量（子流程跑完后从哪个变量取结果）".into(),
                    ));
                }
                let value = report
                    .variables
                    .get(&out_key)
                    .cloned()
                    .ok_or_else(|| {
                        let mut names: Vec<&str> = report.variables.keys().map(String::as_str).collect();
                        names.sort();
                        CoreError::Other(format!(
                            "子 Agent 跑完了，但没有产生变量 ${out_key}。它当前有：{}",
                            if names.is_empty() {
                                "（无变量）".to_string()
                            } else {
                                names.join(" / ")
                            }
                        ))
                    })?;
                self.vars.insert(into.clone(), value);

                Ok(NodeOutcome::ok(format!(
                    "子 Agent「{}」执行完成 → ${into}",
                    sub.name
                )))
            }

            NodeKind::AgentMemory {
                action,
                path,
                key,
                value,
                into,
            } => {
                let action = action.trim().to_ascii_lowercase();
                if !matches!(action.as_str(), "get" | "set" | "append" | "delete") {
                    return Err(CoreError::Other(format!(
                        "记忆动作「{action}」不认识（可用 get / set / append / delete）"
                    )));
                }
                let path = crate::paths::expand_tilde(&self.resolve_text(path));
                let key = self.render_template(key).trim().to_string();
                if key.is_empty() {
                    return Err(CoreError::Other("Agent 记忆节点没有填写键名".into()));
                }
                if self.opts.dry_run {
                    return Ok(NodeOutcome::ok(format!(
                        "[演练] 将对记忆 {path} 执行 {action}「{key}」"
                    )));
                }

                let file = std::path::Path::new(&path);
                let mut root: serde_json::Value = if file.exists() {
                    let text = std::fs::read_to_string(file).map_err(|e| {
                        CoreError::Other(format!("读取记忆文件失败（{path}）：{e}"))
                    })?;
                    if text.trim().is_empty() {
                        serde_json::json!({})
                    } else {
                        serde_json::from_str(&text).map_err(|e| {
                            CoreError::Other(format!(
                                "记忆文件不是合法 JSON（{path}）：{e}；可以删掉它重建"
                            ))
                        })?
                    }
                } else {
                    serde_json::json!({})
                };
                if !root.is_object() {
                    return Err(CoreError::Other(format!(
                        "记忆文件顶层必须是 JSON 对象（{path}）；可以删掉它重建"
                    )));
                }

                if action == "get" {
                    let v = root.get(&key).cloned().unwrap_or(serde_json::Value::Null);
                    let name = into.clone().unwrap_or_else(|| key.clone());
                    self.vars.insert(name.clone(), crate::ai::json_to_value(&v));
                    return Ok(NodeOutcome::ok(format!("记忆 {key} → ${name}")));
                }

                let obj = root.as_object_mut().expect("刚刚检查过是对象");
                match action.as_str() {
                    "delete" => {
                        let had = obj.remove(&key).is_some();
                        if !had {
                            return Ok(NodeOutcome::ok(format!(
                                "记忆里没有「{key}」，什么都没改"
                            )));
                        }
                    }
                    "set" | "append" => {
                        let raw = value.clone().unwrap_or_default();
                        let stored = self.memory_value(&raw);
                        let json = crate::agent::value_to_json(&stored);
                        if action == "append" {
                            match obj.get_mut(&key) {
                                Some(serde_json::Value::Array(arr)) => arr.push(json),
                                Some(existing) => {
                                    let old = existing.take();
                                    *existing = serde_json::json!([old, json]);
                                }
                                None => {
                                    obj.insert(key.clone(), serde_json::json!([json]));
                                }
                            }
                        } else {
                            obj.insert(key.clone(), json);
                        }
                    }
                    _ => unreachable!("动作已校验"),
                }

                if let Some(parent) = file.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent).map_err(|e| {
                            CoreError::Other(format!(
                                "创建记忆目录失败（{}）：{e}",
                                parent.display()
                            ))
                        })?;
                    }
                }
                let text = serde_json::to_string_pretty(&root)?;
                std::fs::write(file, text)
                    .map_err(|e| CoreError::Other(format!("写入记忆文件失败（{path}）：{e}")))?;
                Ok(NodeOutcome::ok(format!("记忆 {action}「{key}」→ {path}")))
            }

            NodeKind::Placeholder { note } => {
                Ok(NodeOutcome::ok(format!("占位节点：{note}")))
            }
        }
    }

    // ---------------------------------------------------------------- 目标解析

    /// 拿到本次运行的浏览器会话；没有就给出能指导用户的报错。
    fn require_browser(&mut self) -> CoreResult<&mut crate::browser::BrowserSession> {
        self.browser.as_mut().ok_or_else(|| {
            CoreError::Other(NEED_BROWSER.into())
        })
    }

    /// 把 Target 解析成可执行句柄。
    ///
    /// v0 只支持通过 `app.pid` 限定目标；bundle_id 查找在 v1 通过 NSWorkspace 实现。
    fn resolve(&mut self, target: &Target) -> CoreResult<ElementHandle> {
        let app = target
            .app
            .as_ref()
            .ok_or_else(|| CoreError::Other("目标未指定应用".into()))?;

        // pid 优先（录制器录下来的就是 pid），没有就按 bundle id 现查。
        // 有了 bundle id 这条路，"打开 App → 操作它"才成立：
        // 应用重启后 pid 会变，bundle id 不会。
        let pid = match app.pid {
            Some(pid) => pid,
            None => match app.bundle_id.as_deref().filter(|b| !b.is_empty()) {
                Some(bid) => self.ax.pid_of_bundle(bid).ok_or_else(|| {
                    CoreError::Other(format!("应用 {bid} 当前没有运行，先加一个「打开 App」节点"))
                })?,
                None => {
                    return Err(CoreError::Unsupported(
                        "目标应用既没有 pid 也没有 bundle id".into(),
                    ))
                }
            },
        };

        let root = self.ax.snapshot_app(pid, self.opts.max_depth)?;
        let window_rect = self.ax.snapshot_window(pid).ok().and_then(|w| w.rect());

        let flat: Vec<&ElementSnapshot> = root.flatten();
        let views: Vec<ElementView> = flat.iter().map(|s| s.to_view(window_rect)).collect();

        match target.selector.match_against(&views) {
            MatchOutcome::Found { index, .. } => Ok(flat[index].handle),
            MatchOutcome::Ambiguous { candidates } => Err(CoreError::AmbiguousElement(
                describe(target),
                candidates.len(),
            )),
            MatchOutcome::NotFound => {
                // 原候选全失配 → 规则版自愈再试一次。
                // 自愈只放宽"怎么找"，不改变"找到之后干什么"，
                // 且命中必须唯一（见 heal 模块的说明）。
                match crate::heal::heal(&target.selector, &views) {
                    Some(hit) => {
                        self.heal_note = Some(format!(
                            "选择器自愈：{}（{}）",
                            hit.rule.label(),
                            hit.detail
                        ));
                        Ok(flat[hit.index].handle)
                    }
                    None => {
                        // 规则自愈救不回来 → AI 语义匹配（可选，默认关）。
                        // AI 只做选择题：从真实快照里认领一项，不发明元素。
                        if self.opts.ai_heal {
                            match crate::ai_heal::suggest(
                                &self.opts.ai,
                                &describe(target),
                                &format!(
                                    "{} 个候选因子",
                                    target.selector.candidates.len()
                                ),
                                &views,
                            ) {
                                Ok(Some(index)) => {
                                    self.heal_note =
                                        Some("选择器自愈：AI 语义匹配".into());
                                    return Ok(flat[index].handle);
                                }
                                // AI 也没认出来 / 没配模型：静默落到失败诊断
                                Ok(None) => {}
                                Err(e) => {
                                    tracing::warn!("AI 自愈调用失败（按未找到继续）：{e}");
                                }
                            }
                        }
                        // 自愈也没救回来。此时用户最需要的是"为什么"，
                        // 而不是重复一遍"找不到"——诊断只读快照，不改任何状态。
                        let mut msg = describe(target);
                        if let Some(why) = crate::diagnose::diagnose(&target.selector, &views) {
                            msg.push_str(" —— ");
                            msg.push_str(&why);
                        }
                        Err(CoreError::ElementNotFound(msg))
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- 表达式

    /// 文本求值：`$var` 取变量，其余按字面量。
    fn resolve_text(&self, s: &str) -> String {
        if let Some(name) = s.strip_prefix('$') {
            if let Some(v) = self.lookup(name) {
                return v.display();
            }
        }
        s.to_string()
    }

    /// 在 JSON 树上替换 `$变量`。
    ///
    /// 两种情形分开处理，因为它们要的结果不一样：
    /// - 整个字符串就是一个变量（`"$rows"`）→ 换成**结构化值**（表格变数组）；
    /// - 字符串里夹着变量（`"$dir/报告.txt"`）→ 按模板渲染成文本。
    fn resolve_json(&self, v: &serde_json::Value) -> serde_json::Value {
        use serde_json::Value as Json;
        match v {
            Json::String(s) => {
                if let Some(name) = s.strip_prefix('$') {
                    if let Some(val) = self.lookup(name) {
                        return val.to_json();
                    }
                }
                Json::String(self.render_template(s))
            }
            Json::Array(items) => Json::Array(items.iter().map(|x| self.resolve_json(x)).collect()),
            Json::Object(map) => Json::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), self.resolve_json(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// 文本模板渲染：把句子里的 `$变量` / `${变量}` / `$row.列名` 换成值。
    ///
    /// `resolve_text` 只认「整串就是一个变量」，提示词这种"文字里夹变量"
    /// 的场景做不到。这里只在明确需要模板语义的节点上用（AI 对话 / AI 批量处理），
    /// 不去改既有字段的行为。
    ///
    /// 两种写法都认：`$name` 和 `${name}`。后者是很多人从 shell / JS 模板字符串
    /// 带过来的直觉，只支持前者的话他们写出来的是一串**永远不被替换**的字面量，
    /// 而界面上没有任何提示——AI 会拿着 `${result}` 这四个字符去回答，看起来
    /// 就像"模型读不到变量"。
    fn render_template(&self, s: &str) -> String {
        self.render_with(s, |v| v.display())
    }

    /// 向量接口拿不到时的知识库读写：写入只存文本，检索按关键词打分。
    ///
    /// 刻意不让它失败：知识库节点常常在流程第二个位置，
    /// 因为服务商没开 `/embeddings` 就把整条流程打断，用户会以为"知识库功能是坏的"。
    /// 消息里说明当前是关键词模式，并给出配置入口。
    fn vector_store_keyword(
        &mut self,
        dir: &std::path::Path,
        kb: &str,
        text: &str,
        mode: &str,
        into: &Option<String>,
        top_k: u32,
        why: String,
    ) -> CoreResult<NodeOutcome> {
        let tip = format!(
            "（向量模型不可用，已按关键词匹配：{}）",
            why.chars().take(100).collect::<String>()
        );
        if mode == "query" {
            let hits = crate::vector_store::query_text(dir, kb, text, top_k.max(1) as usize)
                .map_err(CoreError::Other)?;
            if hits.is_empty() {
                return Ok(NodeOutcome::ok(format!(
                    "知识库「{kb}」还是空的——先用 write 模式写入几条再检索"
                )));
            }
            let rows: Vec<Value> = hits
                .iter()
                .map(|h| {
                    let mut m = std::collections::BTreeMap::new();
                    m.insert("text".to_string(), Value::Str(h.text.clone()));
                    m.insert(
                        "score".to_string(),
                        Value::Float(((h.score * 1000.0).round() / 1000.0) as f64),
                    );
                    Value::Map(m)
                })
                .collect();
            if let Some(name) = into.clone().filter(|s| !s.trim().is_empty()) {
                self.vars.insert(name, Value::List(rows));
            }
            return Ok(NodeOutcome::ok(format!(
                "命中 {} 条（关键词模式，最高 {:.2}）{tip}",
                hits.len(),
                hits[0].score
            )));
        }

        let n = crate::vector_store::add_plain(dir, kb, text).map_err(CoreError::Other)?;
        Ok(NodeOutcome::ok(format!(
            "已写入知识库「{kb}」（共 {n} 条）{tip}"
        )))
    }

    /// 和 `render_template` 唯一的区别：结构化值（知识库命中 / 表格 / 对象）
    /// 展开成模型读得懂的正文，而不是 `[对象]` / `[表格 3 行]` 这种占位符。
    ///
    /// 只给「要发给模型」的字段用（AI 对话、AI 批量、AI 生图、Agent），
    /// 通知正文、记忆写入这些仍然用 `render_template`，日志里保持简短。
    fn render_prompt(&self, s: &str) -> String {
        self.render_with(s, |v| v.to_prompt_text())
    }

    fn render_with(&self, s: &str, fmt: impl Fn(&Value) -> String) -> String {
        if !s.contains('$') {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(pos) = rest.find('$') {
            out.push_str(&rest[..pos]);
            let after = &rest[pos + 1..];

            // `${name}`：花括号里允许任意字符，取不到就整段原样保留
            if let Some(braced) = after.strip_prefix('{') {
                if let Some(end) = braced.find('}') {
                    let name = &braced[..end];
                    if !name.is_empty() {
                        if let Some(v) = self.lookup(name) {
                            out.push_str(&fmt(&v));
                            rest = &braced[end + 1..];
                            continue;
                        }
                    }
                }
            }

            let len = after
                .char_indices()
                .take_while(|(_, c)| is_var_char(*c))
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            if len == 0 {
                out.push('$');
                rest = after;
                continue;
            }
            let token = &after[..len];
            // 句末的「。」「.」不是变量名的一部分，取值后原样补回去
            let name = token.trim_end_matches('.');
            if !name.is_empty() {
                if let Some(v) = self.lookup(name) {
                    out.push_str(&fmt(&v));
                    out.push_str(&token[name.len()..]);
                    rest = &after[len..];
                    continue;
                }
            }
            // 取不到就原样保留，别把用户写的 `$abc` 吃掉
            out.push('$');
            rest = after;
        }
        out.push_str(rest);
        out
    }

    /// 解析节点里的「自定义参数」：先解析 JSON，再在值上替换 `$变量`。
    ///
    /// 必须是对象——数组或标量合并进请求体没有意义，早报错比发出去被
    /// 厂商返回一个含糊的 400 更好排查。
    fn parse_extra(&self, raw: &Option<String>) -> CoreResult<Option<serde_json::Value>> {
        let Some(raw) = raw else { return Ok(None) };
        if raw.trim().is_empty() {
            return Ok(None);
        }
        let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
            CoreError::Other(format!("自定义参数不是合法 JSON（{e}）：{raw}"))
        })?;
        let v = self.resolve_json(&parsed);
        if !v.is_object() {
            return Err(CoreError::Other(format!(
                "自定义参数必须是 JSON 对象，例如 {{\"seed\": 42}}：{raw}"
            )));
        }
        Ok(Some(v))
    }

    /// 扫模板里的 `$name` / `${name}`，列出引擎里**查不到**的变量名。
    ///
    /// 只为了把"静默失败"变成"看得见的提示"：`$result` 拼成小写而变量实际叫
    /// `Result` 时，渲染结果会把 `$result` 原样发出去，模型只会回答"你没给我
    /// 内容"——用户根本想不到是大小写的问题。
    ///
    /// 纯数字的 token 不算（`$100` 是金额，不是变量）。
    fn missing_vars(&self, s: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut rest = s;
        while let Some(pos) = rest.find('$') {
            let after = &rest[pos + 1..];
            if let Some(braced) = after.strip_prefix('{') {
                if let Some(end) = braced.find('}') {
                    let name = &braced[..end];
                    if !name.is_empty() && self.lookup(name).is_none() {
                        out.push(name.to_string());
                    }
                    rest = &braced[end + 1..];
                    continue;
                }
            }
            let len = after
                .char_indices()
                .take_while(|(_, c)| is_var_char(*c))
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            if len == 0 {
                rest = after;
                continue;
            }
            let token = &after[..len];
            let name = token.trim_end_matches('.');
            if !name.is_empty()
                && !name.chars().all(|c| c.is_ascii_digit())
                && self.lookup(name).is_none()
            {
                out.push(name.to_string());
            }
            rest = &after[len..];
        }
        out
    }

    // ---------------------------------------------------------------- Agent

    fn agent_map(&self, name: &str) -> CoreResult<BTreeMap<String, Value>> {
        match self.vars.get(name) {
            Some(Value::Map(m)) => Ok(m.clone()),
            Some(other) => Err(CoreError::Other(format!(
                "变量 ${name} 不是 Agent 草稿本（是 {}）——检查是否接错了「Agent 启动」的输出变量",
                other.type_name()
            ))),
            None => Err(CoreError::Other(format!(
                "变量 ${name} 不存在——先把「Agent 启动」节点的输出接到本节点前面"
            ))),
        }
    }

    fn decision_map(&self, name: &str) -> CoreResult<BTreeMap<String, Value>> {
        match self.vars.get(name) {
            Some(Value::Map(m)) => Ok(m.clone()),
            Some(other) => Err(CoreError::Other(format!(
                "变量 ${name} 不是 Agent 决策（是 {}）——检查是否接错了「Agent 决策」的输出变量",
                other.type_name()
            ))),
            None => Err(CoreError::Other(format!(
                "变量 ${name} 不存在——先在它前面接「Agent 决策」节点"
            ))),
        }
    }

    /// 跑一轮「模型决定下一步」，把决策写进草稿本并返回决策本身。
    fn agent_decide(
        &mut self,
        agent_name: &str,
        model: Option<&str>,
        temperature: Option<f64>,
    ) -> CoreResult<BTreeMap<String, Value>> {
        let mut map = self.agent_map(agent_name)?;
        let max_steps = map
            .get("max_steps")
            .and_then(Value::as_i64)
            .unwrap_or(crate::agent::DEFAULT_MAX_STEPS as i64)
            .clamp(1, crate::agent::MAX_STEPS_LIMIT as i64) as u32;
        let used = map.get("steps").and_then(Value::as_i64).unwrap_or(0).max(0) as u32;

        let tools_json = crate::agent::value_to_json(
            map.get("tools").unwrap_or(&Value::Null),
        );
        let tools = crate::agent::tools_from_json(&tools_json)?;

        let mut decision: BTreeMap<String, Value> = BTreeMap::new();
        decision.insert("args".into(), Value::Null);
        decision.insert("call_id".into(), Value::Str(String::new()));

        // 到上限就不再调模型：再调一次只会多烧 token，还给不出结论
        if used >= max_steps {
            decision.insert("action".into(), Value::from("done"));
            decision.insert("label".into(), Value::from("done"));
            decision.insert(
                "thought".into(),
                Value::Str(format!("（已达到 {max_steps} 步上限，没有得出最终答案）")),
            );
            self.vars.insert(agent_name.to_string(), Value::Map(map));
            return Ok(decision);
        }

        let specs: Vec<crate::ai::ToolSpec> = tools.iter().map(|t| t.spec()).collect();
        let system = crate::agent::system_prompt(&tools, max_steps);
        let goal = map.get("goal").and_then(Value::as_str).unwrap_or("").to_string();
        let context = map
            .get("context")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let user = if context.trim().is_empty() {
            goal
        } else {
            format!("{goal}\n\n---\n\n{context}")
        };

        let mut messages: Vec<serde_json::Value> = vec![
            serde_json::json!({ "role": "system", "content": system }),
            serde_json::json!({ "role": "user", "content": user }),
        ];
        if let Some(Value::List(history)) = map.get("history") {
            messages.extend(history.iter().map(crate::agent::value_to_json));
        }

        let cfg = self.opts.ai.clone();
        let reply = crate::ai::chat_tools(&cfg, &messages, &specs, model, temperature, None)?;

        // assistant 消息要原样进历史：它带着 tool_calls，下一轮必须成对出现
        let mut history = match map.remove("history") {
            Some(Value::List(h)) => h,
            _ => Vec::new(),
        };
        history.push(crate::ai::json_to_value(&reply.message));
        let step = used + 1;

        if reply.tool_calls.is_empty() {
            decision.insert("action".into(), Value::from("done"));
            decision.insert("label".into(), Value::from("done"));
            decision.insert("thought".into(), Value::Str(reply.content.clone()));
        } else {
            let first = &reply.tool_calls[0];
            let label = tools
                .iter()
                .find(|t| t.exposed == first.name)
                .map(|t| t.label.clone())
                .unwrap_or_else(|| first.name.clone());
            decision.insert("action".into(), Value::Str(first.name.clone()));
            decision.insert("label".into(), Value::Str(label));
            decision.insert("thought".into(), Value::Str(reply.content.clone()));
            decision.insert("call_id".into(), Value::Str(first.id.clone()));
            decision.insert(
                "args".into(),
                crate::ai::json_to_value(
                    &crate::agent::parse_args(&first.arguments)
                        .unwrap_or_else(|_| serde_json::json!({})),
                ),
            );

            // 同一条回复里的其余调用不执行。但历史里必须有对应的 tool 消息，
            // 否则下一轮请求会因"tool_call 没有配对回复"被端点拒绝。
            for extra in reply.tool_calls.iter().skip(1) {
                history.push(crate::ai::json_to_value(&serde_json::json!({
                    "role": "tool",
                    "tool_call_id": extra.id,
                    "content": "（本流程一次只执行一个工具，这个调用被跳过）",
                })));
            }
        }

        map.insert("history".into(), Value::List(history));
        map.insert("steps".into(), Value::Int(step as i64));
        self.vars.insert(agent_name.to_string(), Value::Map(map));
        Ok(decision)
    }

    // ---------------------------------------------------------------- Agent 的「手」

    /// 把应用名或 bundle id 解析成 pid。
    ///
    /// 只认**正在运行**的应用：Agent 的操作目标是活着的界面，没启动就让它先调
    /// `open_app`。在这里偷偷帮忙启动的话，模型会以为"查不到元素 = 应用没开"，
    /// 掩盖掉真正的原因（权限、窗口没出来）。
    fn agent_pid(&self, app: &str) -> Result<i32, String> {
        let app = app.trim();
        if app.is_empty() {
            return Err("缺少参数 app（bundle id 或应用名）".into());
        }
        if let Some(pid) = self.ax.pid_of_bundle(app) {
            return Ok(pid);
        }
        let list = self
            .ax
            .running_apps()
            .map_err(|e| format!("拿不到运行中的应用列表：{e}"))?;
        if let Some(a) = list.iter().find(|a| a.name.eq_ignore_ascii_case(app)) {
            return Ok(a.pid);
        }
        let names: Vec<&str> = list.iter().take(10).map(|a| a.name.as_str()).collect();
        Err(format!(
            "{app} 没在运行。先调 open_app 启动它；当前在运行的：{}",
            names.join(" / ")
        ))
    }

    /// 抓目标应用的界面树，把底层错误翻译成模型能行动的提示。
    fn agent_snapshot(&self, app: &str) -> Result<ElementSnapshot, String> {
        let pid = self.agent_pid(app)?;
        self.ax
            .snapshot_app(pid, crate::agent_ui::SNAPSHOT_DEPTH)
            .map_err(|e| {
                format!(
                    "读不到 {app} 的界面元素（{e}）。多半是没有辅助功能权限，\
                     到「设置 → 权限」授权后重试"
                )
            })
    }

    /// 执行一次工具调用。返回 `(给人看的名字, 是否成功, 观察文本)`。
    ///
    /// 失败不向上抛：工具报错本身就是 Agent 要读到的信息，
    /// 换成节点失败会让"模型自己换个工具重试"这条路径断掉。
    fn exec_agent_tool(
        &self,
        tools: &[crate::agent::ToolRef],
        name: &str,
        raw_args: &str,
        allow_destructive: bool,
    ) -> (String, bool, String) {
        let Some(tool) = tools.iter().find(|t| t.exposed == name) else {
            let available = tools
                .iter()
                .map(|t| t.exposed.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            return (
                name.to_string(),
                false,
                format!(
                    "没有名为 {name} 的工具。可用：{}",
                    if available.is_empty() {
                        "（无）".to_string()
                    } else {
                        available
                    }
                ),
            );
        };
        let label = tool.label.clone();

        if tool.destructive && !allow_destructive {
            return (
                label,
                false,
                format!(
                    "已拒绝：{} 被标记为可能修改外部状态。确认安全后，在 Agent 节点勾选「允许破坏性操作」，或改用普通节点并加人工审批",
                    tool.label
                ),
            );
        }

        let args = match crate::agent::parse_args(raw_args) {
            Ok(a) => a,
            Err(e) => return (label, false, e.to_string()),
        };

        match &tool.target {
            crate::agent::ToolTarget::Mcp { cfg, tool: tname } => {
                let timeout = self.opts.mcp_timeout_secs.max(1);
                match crate::mcp::call_tool(cfg, tname, &args, timeout) {
                    Ok(res) if res.is_error => {
                        (label, false, format!("工具报错：{}", res.text))
                    }
                    Ok(res) => {
                        let text = match &res.json {
                            Some(j) => j.to_string(),
                            None => res.text,
                        };
                        (label, true, text)
                    }
                    Err(e) => (label, false, e.to_string()),
                }
            }
            crate::agent::ToolTarget::Builtin { name: builtin } => match builtin.as_str() {
                "http_get" => {
                    let url = args
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if url.is_empty() {
                        return (label, false, "缺少参数 url".into());
                    }
                    match crate::http::request("GET", &url, None, &[], 30) {
                        Ok(r) => (label, true, r.body),
                        Err(e) => (label, false, e.to_string()),
                    }
                }
                "file_read" => {
                    let path = args
                        .get("path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if path.is_empty() {
                        return (label, false, "缺少参数 path".into());
                    }
                    let path = crate::paths::expand_tilde(&path);
                    match std::fs::read_to_string(&path) {
                        Ok(s) => (label, true, s),
                        Err(e) => (label, false, format!("读取失败（{path}）：{e}")),
                    }
                }

                // ---- 界面：看 ----
                //
                // 只读工具。模型操作界面前必须先调 ax_query 看有什么，
                // 这是"不猜坐标"的前提：它得先知道元素叫什么。
                "ax_query" => {
                    let Some(app) = arg_text(&args, "app") else {
                        return (label, false, "缺少参数 app（bundle id 或应用名）".into());
                    };
                    let q = match crate::agent_ui::Query::from_args(&args) {
                        Ok(q) => q,
                        Err(e) => return (label, false, e.to_string()),
                    };
                    let snap = match self.agent_snapshot(&app) {
                        Ok(s) => s,
                        Err(e) => return (label, false, e),
                    };
                    let total = snap.node_count();
                    let cands = crate::agent_ui::query(&snap, &q);
                    (label, true, crate::agent_ui::render(&app, &cands, total))
                }
                "screenshot" => {
                    let path = match arg_text(&args, "path") {
                        Some(p) => std::path::PathBuf::from(crate::paths::expand_tilde(&p)),
                        None => std::env::temp_dir()
                            .join(format!("macrpa-agent-{}.png", uuid::Uuid::new_v4())),
                    };
                    let shot = match self.capture {
                        Some(c) => c.capture(&path, None),
                        None => capture_screen(&path, None, 0, None, false),
                    };
                    match shot {
                        Ok(()) => (label, true, format!("已截图：{}", path.to_string_lossy())),
                        Err(e) => (label, false, format!("截图失败：{e}")),
                    }
                }

                // ---- 界面：动手 ----
                //
                // 这些工具在 `builtin_specs()` 里都标了 destructive，
                // 所以要么节点勾了「允许破坏性操作」，要么根本调不到这里。
                "click" => {
                    let Some(app) = arg_text(&args, "app") else {
                        return (label, false, "缺少参数 app（bundle id 或应用名）".into());
                    };
                    let q = match crate::agent_ui::Query::from_args(&args) {
                        Ok(q) => q,
                        Err(e) => return (label, false, e.to_string()),
                    };
                    let snap = match self.agent_snapshot(&app) {
                        Ok(s) => s,
                        Err(e) => return (label, false, e),
                    };
                    let hit = match crate::agent_ui::resolve(&snap, &q, &app) {
                        Ok(c) => c,
                        Err(e) => return (label, false, e),
                    };
                    let what = crate::agent_ui::describe(&hit);
                    match self.ax.perform(hit.handle, AxAction::Click) {
                        Ok(tier) => (label, true, format!("已点击 {what}（层级 {tier:?}）")),
                        Err(e) => (label, false, format!("点击 {what} 失败：{e}")),
                    }
                }
                "type_text" => {
                    let Some(app) = arg_text(&args, "app") else {
                        return (label, false, "缺少参数 app（bundle id 或应用名）".into());
                    };
                    let Some(text) = args.get("text").and_then(|v| v.as_str()) else {
                        return (label, false, "缺少参数 text".into());
                    };
                    let clear_first = args
                        .get("clear_first")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let q = match crate::agent_ui::Query::from_args(&args) {
                        Ok(q) => q,
                        Err(e) => return (label, false, e.to_string()),
                    };

                    let handle = if q.is_filtered() {
                        let snap = match self.agent_snapshot(&app) {
                            Ok(s) => s,
                            Err(e) => return (label, false, e),
                        };
                        match crate::agent_ui::resolve(&snap, &q, &app) {
                            Ok(c) => c.handle,
                            Err(e) => return (label, false, e),
                        }
                    } else {
                        // 不指定元素 = 写给当前焦点。先确认 app 在跑，
                        // 否则"写进了一个没开的应用"这种错很难看出来。
                        if let Err(e) = self.agent_pid(&app) {
                            return (label, false, e);
                        }
                        match self.ax.focused() {
                            Ok(f) => f.handle,
                            Err(e) => {
                                return (
                                    label,
                                    false,
                                    format!("拿不到焦点元素（{e}）：先用 click 点一下输入框再写"),
                                )
                            }
                        }
                    };

                    if clear_first {
                        let _ = self.ax.perform(handle, AxAction::SetValue(String::new()));
                    }
                    match self
                        .ax
                        .perform(handle, AxAction::SetValue(text.to_string()))
                    {
                        Ok(_) => (
                            label,
                            true,
                            format!("已写入 {} 字", text.chars().count()),
                        ),
                        Err(e) => (
                            label,
                            false,
                            format!(
                                "写入失败：{e}。这个输入框可能不接受 AX 赋值，\
                                 改成先 click 聚焦、再用 key 逐字敲"
                            ),
                        ),
                    }
                }
                "key" => {
                    let Some(combo) = arg_text(&args, "combo") else {
                        return (label, false, "缺少参数 combo，例如 cmd+s".into());
                    };
                    let count = args
                        .get("count")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1)
                        .clamp(1, 10) as u8;
                    let stroke = match crate::keys::parse_combo(&combo) {
                        Ok(k) => k,
                        Err(e) => return (label, false, e.to_string()),
                    };
                    match self.ax.send_keys(stroke, count) {
                        Ok(()) => (label, true, format!("已发送 {combo}")),
                        Err(e) => (label, false, format!("发送 {combo} 失败：{e}")),
                    }
                }
                "open_app" => {
                    let Some(app) = arg_text(&args, "app") else {
                        return (label, false, "缺少参数 app（bundle id 或应用名）".into());
                    };
                    let wait = args
                        .get("wait_ms")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(4000)
                        .min(30_000);
                    match self.ax.open_app(&app, None, wait) {
                        Ok(pid) if pid > 0 => (label, true, format!("已启动 {app}（pid {pid}）")),
                        Ok(_) => (
                            label,
                            true,
                            format!("已发出启动 {app} 的请求，但没等到进程出现"),
                        ),
                        Err(e) => (
                            label,
                            false,
                            format!(
                                "启动 {app} 失败：{e}。用 bundle id 比应用名可靠，\
                                 例如 com.apple.Safari"
                            ),
                        ),
                    }
                }
                other => (label, false, format!("内置工具「{other}」暂未实现")),
            },
        }
    }

    /// 子 Agent 的输入映射：`name=value` 每行一条，也接受一个 JSON 对象。
    fn handoff_inputs(&self, input: &str) -> CoreResult<Vec<(String, Value)>> {
        let mut out = Vec::new();

        // 整串就是一个 Map 变量时直接展开，避免走到 display 变成「[对象]」
        if let Some(name) = input.trim().strip_prefix('$') {
            if !name.contains('=') {
                if let Some(Value::Map(m)) = self.lookup(name) {
                    return Ok(m.into_iter().collect());
                }
            }
        }

        let raw = self.resolve_text(input);
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(out);
        }

        if raw.starts_with('{') {
            let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
                CoreError::Other(format!("子 Agent 的输入不是合法 JSON：{e}"))
            })?;
            let obj = v.as_object().ok_or_else(|| {
                CoreError::Other("子 Agent 的输入必须是 JSON 对象".into())
            })?;
            for (k, val) in obj {
                out.push((k.clone(), crate::ai::json_to_value(val)));
            }
            return Ok(out);
        }

        for (i, line) in raw.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(CoreError::Other(format!(
                    "子 Agent 输入的每行必须是 name=value（第 {} 行是「{line}」）",
                    i + 1
                )));
            };
            let k = k.trim();
            if k.is_empty() {
                return Err(CoreError::Other(format!(
                    "子 Agent 输入第 {} 行缺少变量名",
                    i + 1
                )));
            }
            let v = v.trim();
            // `$变量` 整串时保留原始类型（表格 / 列表），否则按模板渲染成文本
            let value = match v.strip_prefix('$').and_then(|n| self.lookup(n)) {
                Some(val) => val,
                None => Value::Str(self.render_template(v)),
            };
            out.push((k.to_string(), value));
        }
        Ok(out)
    }

    /// 记忆写入用的值：`$变量` 取原值；看起来像 JSON 就解析，否则存文本。
    fn memory_value(&self, raw: &str) -> Value {
        let t = raw.trim();
        if let Some(name) = t.strip_prefix('$') {
            if let Some(v) = self.lookup(name) {
                return v;
            }
        }
        let rendered = self.render_template(raw);
        let s = rendered.trim();
        if (s.starts_with('{') && s.ends_with('}')) || (s.starts_with('[') && s.ends_with(']')) {
            if let Ok(v) = crate::ai::parse_json_value(s) {
                return v;
            }
        }
        Value::Str(rendered)
    }

    /// 路径求值：先取变量，再展开 `~`。
    ///
    /// 只在**确定是路径**的字段上用（表格、文件、截图、OCR、PDF、AI 产物…）。
    /// 不要拿它替换 `resolve_text`：`notify` 的正文、`type_text` 的文本里
    /// 出现 `~` 是正常内容，展开就改坏用户数据了。
    fn resolve_path(&self, s: &str) -> String {
        crate::paths::expand_tilde(&self.resolve_text(s))
    }

    /// 截图落点。留空走临时文件，给了路径就按用户的意思来。
    ///
    /// 三条自动处理，都是「写了但没写全」的常见情形：
    /// - 指向已存在的目录（或结尾带 `/`）→ 目录里自动命名。手填一个目录比报错有用，
    ///   否则 `screencapture` 会在这条路上失败，用户还得回头猜为什么。
    /// - 没有扩展名 → 补 `.png`。`screencapture` 按扩展名决定格式，无扩展名会存出
    ///   一个没有后缀的文件，下游拿去当图片用就麻了。
    /// - 父目录不存在 → 建出来（和 `file_op` 一致，不要求用户先手动建目录）。
    fn shot_destination(&self, given: Option<&str>) -> CoreResult<std::path::PathBuf> {
        let auto = || std::env::temp_dir().join(format!("macrpa-{}.png", uuid::Uuid::new_v4()));
        let Some(raw) = given.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(auto());
        };
        let resolved = self.resolve_path(raw);
        let mut p = std::path::PathBuf::from(&resolved);
        if resolved.ends_with('/') || p.is_dir() {
            p = p.join(format!("macrpa-{}.png", uuid::Uuid::new_v4()));
        } else if p.extension().is_none() {
            p.set_extension("png");
        }
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    CoreError::Other(format!("截图：建不了目录 {}：{e}", parent.display()))
                })?;
            }
        }
        Ok(p)
    }

    /// 元素中心的屏幕坐标（points）。
    ///
    /// 没有位置信息时报错，而不是拿 (0,0) 去乱点——悬停和拖拽都是"位置就是全部"
    /// 的动作，点错地方比失败更糟。
    fn center_of(&mut self, target: &Target) -> CoreResult<Point> {
        let handle = self.resolve(target)?;
        let snap = self.ax.read(handle)?;
        snap.rect()
            .filter(|r| !r.is_empty())
            .map(|r| r.center())
            .ok_or_else(|| {
                CoreError::Other(format!(
                    "{} 没有可用的位置信息（元素可能不可见）",
                    describe(target)
                ))
            })
    }

    /// 把「应用」解析成 pid：数字当 pid、带点当 bundle id、其余按名字匹配。
    ///
    /// 名字匹配先精确后包含——用户写「Safari」而进程叫「Safari 浏览器」时
    /// 也能命中；都命不中就把正在跑的应用列出来，比只说"找不到"有用。
    fn resolve_app_pid(&self, app: &str) -> CoreResult<i32> {
        let s = app.trim();
        if let Ok(pid) = s.parse::<i32>() {
            return Ok(pid);
        }
        if s.contains('.') {
            if let Some(pid) = self.ax.pid_of_bundle(s) {
                return Ok(pid);
            }
        }
        let apps = self.ax.running_apps()?;
        let lower = s.to_lowercase();
        if let Some(a) = apps.iter().find(|a| {
            a.name.eq_ignore_ascii_case(s) || a.bundle_id.as_deref() == Some(s)
        }) {
            return Ok(a.pid);
        }
        if let Some(a) = apps
            .iter()
            .find(|a| a.name.to_lowercase().contains(&lower))
        {
            return Ok(a.pid);
        }
        let names: Vec<&str> = apps.iter().take(8).map(|a| a.name.as_str()).collect();
        Err(CoreError::Other(format!(
            "没有找到正在运行的应用「{s}」。当前在跑的：{}（先跑一个「打开 App」节点）",
            if names.is_empty() {
                "无".to_string()
            } else {
                names.join(" / ")
            }
        )))
    }

    /// 变量查找，支持 `row.姓名` 这种一级级往下的路径。
    fn lookup(&self, path: &str) -> Option<Value> {
        let mut it = path.split('.');
        let head = it.next()?;
        let root = self.vars.get(head)?;
        let rest: Vec<&str> = it.collect();
        if rest.is_empty() {
            return Some(root.clone());
        }
        root.get_path(&rest.join(".")).cloned()
    }

    // ---------------------------------------------------------------- 循环

    /// 把当前轮的数据绑到 `$row` / `$__index`。
    /// 遍历表格时 `$row` 是一个 Map，于是 `$row.姓名` 可用。
    fn bind_loop_vars(&mut self) {
        let Some((index, source)) = self.loops.last().map(|f| (f.index, f.source.clone())) else {
            return;
        };
        self.vars
            .insert("__index".into(), Value::Int(index as i64));

        let Some(src) = source else { return };
        let current = match self.lookup(&src) {
            Some(Value::Table(t)) => {
                let mut m = BTreeMap::new();
                if let Some(row) = t.rows.get(index as usize) {
                    for (i, col) in t.columns.iter().enumerate() {
                        m.insert(
                            col.name.clone(),
                            row.get(i).cloned().unwrap_or(Value::Null),
                        );
                    }
                }
                Some(Value::Map(m))
            }
            Some(Value::List(l)) => l.get(index as usize).cloned(),
            _ => None,
        };
        if let Some(v) = current {
            self.vars.insert("row".into(), v);
        }
    }

    /// 推进一轮。返回下一轮入口；`None` 表示循环已经跑完（栈顶已弹出）。
    fn advance_loop_body(&mut self) -> Option<String> {
        let entry = {
            let f = self.loops.last_mut()?;
            if f.remaining == 0 {
                None
            } else {
                f.remaining -= 1;
                f.index += 1;
                Some(f.body_entry.clone())
            }
        };
        match entry {
            Some(e) => {
                self.bind_loop_vars();
                Some(e)
            }
            None => {
                self.loops.pop();
                None
            }
        }
    }

    /// 流程走到"没有出边"时调用：还有下一轮就回到循环体，否则从循环节点的普通出边继续。
    fn advance_loop(&mut self, flow: &Flow) -> Option<String> {
        let loop_id = self.loops.last()?.node_id.clone();
        if let Some(next) = self.advance_loop_body() {
            return Some(next);
        }
        next_node(flow, &loop_id, None)
    }

    /// 表达式求值，走 `crate::expr`（函数库、比较、and/or 都在那里）。
    fn eval_expr(&self, src: &str) -> CoreResult<Value> {
        crate::expr::eval(src, &|path| self.lookup(path))
            .map_err(|e| CoreError::Other(format!("表达式「{src}」有问题：{e}")))
    }

    /// 只取真假，供 condition 的表达式模式用。
    fn eval_cond(&self, src: &str) -> CoreResult<bool> {
        crate::expr::eval_bool(src, &|path| self.lookup(path))
            .map_err(|e| CoreError::Other(format!("条件「{src}」有问题：{e}")))
    }

    // ---------------------------------------------------------------- 日志

    #[allow(clippy::too_many_arguments)]
    fn push_log(
        &mut self,
        node_id: &str,
        label: &str,
        node_type: &str,
        status: StepStatus,
        message: String,
        duration_ms: u64,
        tier: Option<String>,
    ) {
        self.log.push(LogEntry {
            at: chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
            node_id: node_id.to_string(),
            label: label.to_string(),
            node_type: node_type.to_string(),
            status,
            message,
            duration_ms,
            tier,
        });
    }

    /// 「试跑此节点」的收尾判断：跑完 `node` 之后是否该停。
    ///
    /// 只在成功路径调用——节点失败时状态已经是 `Failed`，
    /// 再改成 `Paused` 会把"这里出错了"说成"这里停了一下"。
    fn stop_after_hit(&mut self, node: &Node) -> bool {
        if self.opts.stop_after.as_deref() != Some(node.id.as_str()) {
            return false;
        }
        self.push_log(
            "-",
            "试跑结束",
            "stop_after",
            StepStatus::Skipped,
            format!("「{}」执行完毕，按「试跑此节点」在这里停下", node.label),
            0,
            None,
        );
        true
    }

    /// 构造一份"未开始就失败"的报告（校验失败、起跑节点不存在等）。
    fn fail_report(&self, flow: &Flow, started: Instant, msg: String) -> RunReport {
        RunReport {
            flow_id: flow.id.clone(),
            flow_name: flow.name.clone(),
            status: RunStatus::Failed,
            steps: self.log.clone(),
            duration_ms: started.elapsed().as_millis() as u64,
            error: Some(msg),
            variables: self.vars.clone(),
        }
    }
}

// ---------------------------------------------------------------- 辅助

enum NodeOutcome {
    Next {
        label: Option<String>,
        message: String,
        tier: Option<String>,
    },
    /// 直接跳转到指定节点（循环体入口）。
    JumpTo(NodeId, String),
    /// 从指定循环节点的出边继续（break / 最后一轮 continue 用）。
    ///
    /// 不能返回 `Next`：那会跟着 break 节点自己的出边走，而 break 节点
    /// 通常没有出边，语义就变成了"流程结束"，而不是"退出循环"。
    AfterLoop(NodeId, String),
    Paused {
        message: String,
    },
}

impl NodeOutcome {
    fn ok(message: String) -> Self {
        Self::Next {
            label: None,
            message,
            tier: None,
        }
    }
    fn ok_tier(message: String, tier: Option<String>) -> Self {
        Self::Next {
            label: None,
            message,
            tier,
        }
    }
    fn branch(cond: bool, message: String) -> Self {
        Self::Next {
            label: Some(if cond { "true".into() } else { "false".into() }),
            message,
            tier: None,
        }
    }
    fn jump_to(target: NodeId, message: String) -> Self {
        Self::JumpTo(target, message)
    }
    fn paused(message: String) -> Self {
        Self::Paused { message }
    }
}

fn next_node(flow: &Flow, from: &str, label: Option<&str>) -> Option<NodeId> {
    // 先按标签找，再退回无条件边
    let edges: Vec<&Edge> = flow.outgoing(from, label);
    if let Some(e) = edges.first() {
        return Some(e.to.clone());
    }
    if label.is_some() {
        return flow.outgoing(from, None).first().map(|e| e.to.clone());
    }
    None
}

fn describe(t: &Target) -> String {
    if t.description.is_empty() {
        format!("元素（{} 个候选选择器）", t.selector.candidates.len())
    } else {
        t.description.clone()
    }
}

/// 是不是一个 http(s) 网址。
///
/// 只看前缀，不做完整 URL 解析：这里的用途是「本地路径还是网址」二选一，
/// `https://` 开头的东西不会被误判成相对路径，够用了。
fn is_http_url(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// 日志里展示正则提取到的字段名（`{title, id}` / `[{…}, …]` 取第一个）。
fn value_field_names(v: &Value) -> String {
    let m = match v {
        Value::Map(m) => Some(m),
        Value::List(l) => l.iter().find_map(|x| match x {
            Value::Map(m) => Some(m),
            _ => None,
        }),
        _ => None,
    };
    match m {
        Some(m) if !m.is_empty() => m.keys().cloned().collect::<Vec<_>>().join(", "),
        _ => "（无字段）".to_string(),
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    }
}

fn compare(l: &Value, op: CompareOp, r: &Value) -> bool {
    match op {
        CompareOp::Eq => values_eq(l, r),
        CompareOp::Ne => !values_eq(l, r),
        CompareOp::Gt => num(l) > num(r),
        CompareOp::Ge => num(l) >= num(r),
        CompareOp::Lt => num(l) < num(r),
        CompareOp::Le => num(l) <= num(r),
        CompareOp::Contains => str_of(l).contains(&str_of(r)),
        CompareOp::StartsWith => str_of(l).starts_with(&str_of(r)),
        CompareOp::IsEmpty => str_of(l).trim().is_empty(),
        CompareOp::IsNotEmpty => !str_of(l).trim().is_empty(),
    }
}

fn values_eq(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::Int(a), Value::Float(b)) => (*a as f64) == *b,
        (Value::Float(a), Value::Int(b)) => *a == (*b as f64),
        (Value::Str(a), Value::Int(b)) => a.trim().parse::<i64>().ok() == Some(*b),
        _ => l == r,
    }
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::Str(s) => s.trim().parse().unwrap_or(0.0),
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn str_of(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => format!("{other:?}"),
    }
}

fn applescript_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// 截图的像素宽度 ÷ 屏幕逻辑宽度 = Retina 缩放倍数。
///
/// 模型给的是**图片像素**坐标，点击要的是**屏幕点**；2x 屏上直接点会偏一倍。
/// 拿不到任何一侧就按 1 处理——宁可点偏一点，也不要因为量不出屏幕而让
/// 已经花过 token 的结果白白丢掉。
///
/// 屏幕宽度优先用平台层给的 `DisplayInfo`（CoreGraphics，不需要权限）；
/// 只有它缺席时才退回 AppleScript 问 Finder——那条路要「自动化」授权，
/// 没授权就返回 0，等于把 Retina 屏按 1x 算。
fn screen_scale(path: &std::path::Path, display: Option<crate::ports::DisplayInfo>) -> f64 {
    let img_w = png_width(path).unwrap_or(0) as f64;
    if img_w <= 0.0 {
        return 1.0;
    }
    // 平台层已经知道缩放比时直接采信：它比"自己拿像素宽除以点宽"更准
    // （截到区域图时 png 宽度不是全屏宽，除出来的比例会偏）
    if let Some(d) = display.filter(|d| d.is_sane()) {
        if d.scale > 0.0 {
            return d.scale;
        }
    }
    let raw = std::process::Command::new("osascript")
        .args([
            "-e",
            "tell application \"Finder\" to get bounds of window of desktop",
        ])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let logical = match crate::sysinfo::parse_screen(&raw) {
        Value::Map(m) => match m.get("width") {
            Some(Value::Float(f)) => *f,
            _ => 0.0,
        },
        _ => 0.0,
    };
    if logical <= 0.0 {
        1.0
    } else {
        (img_w / logical).max(1.0)
    }
}

/// 读 PNG 头里的像素宽高（IHDR 固定在第 16..24 字节）。
///
/// 不引图像库：这里只要两个数字，为它拉一个解码器不值得。
fn png_size(path: &std::path::Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 24];
    f.read_exact(&mut head).ok()?;
    if &head[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    let h = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
    Some((w, h))
}

/// 只要宽度时的便捷包装。
fn png_width(path: &std::path::Path) -> Option<u32> {
    png_size(path).map(|(w, _)| w)
}

/// 跑一条系统 CLI：非零退出把 stderr 原样带回（权限类失败用户能一眼看出去哪开）。
fn run_cli(program: &str, args: &[&str]) -> CoreResult<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| CoreError::Other(format!("无法执行 {program}：{e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(CoreError::Other(format!("{program} 执行失败：{stderr}")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// `caffeinate`：在 secs 秒内阻止睡眠。
///
/// `-d` 只保屏；`-dims` 连系统睡眠与磁盘睡眠一起挡住。
/// 阻塞到 caffeinate 退出——这就是"守夜"语义，调用方（节点执行）
/// 本来就该在这一步等时长走完。
fn run_keep_awake(secs: u64, keep_display: bool) -> CoreResult<()> {
    let flags = if keep_display { "-d" } else { "-dims" };
    run_cli("caffeinate", &[flags, "-t", &secs.to_string()]).map(|_| ())
}

/// 电源动作 →（程序, 参数, 人话摘要）。
///
/// 抽成纯函数，单测能覆盖整张映射表而**不会真的关机**——这是把
/// "测试会执行什么"和"测试会跑什么命令"分开的唯一办法。
///
/// | 动作 | 命令 | 说明 |
/// |---|---|---|
/// | display_sleep | `pmset displaysleepnow` | 只关背光，系统照常跑 |
/// | sleep | `pmset sleepnow` | 整机睡眠 |
/// | shutdown / restart / logout | `osascript` + System Events | 要 root 的 `shutdown` 用不了 |
fn power_command(action: &str) -> CoreResult<(&'static str, Vec<String>, &'static str)> {
    // System Events 的动词：shut down / restart / log out
    let sys_events = |verb: &str| {
        vec![
            "-e".to_string(),
            format!("tell application \"System Events\" to {verb}"),
        ]
    };
    Ok(match action {
        "display_sleep" | "息屏" => (
            "pmset",
            vec!["displaysleepnow".to_string()],
            "屏幕已关闭（系统继续运行）",
        ),
        "sleep" | "睡眠" => ("pmset", vec!["sleepnow".to_string()], "Mac 已进入睡眠"),
        "shutdown" | "关机" => ("osascript", sys_events("shut down"), "已请求关机"),
        "restart" | "重启" => ("osascript", sys_events("restart"), "已请求重启"),
        "logout" | "注销" => ("osascript", sys_events("log out"), "已请求注销当前用户"),
        other => {
            return Err(CoreError::Other(format!(
                "不认识的电源操作「{other}」，可用：display_sleep / sleep / shutdown / \
                 restart / logout"
            )))
        }
    })
}

/// 执行电源动作。`delay > 0` 时丢给 detach 的 `sh`：节点立刻返回，
/// 流程剩下的节点照跑，到点才真的关 / 重启 / 注销。
///
/// 延迟执行的代价是拿不到退出码——失败的痕迹只留在系统日志里。
/// 需要"失败了要知道"就别填延迟。
fn run_power(action: &str, delay: u64) -> CoreResult<String> {
    let (program, args, human) = power_command(action)?;
    if delay == 0 {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_cli(program, &refs)?;
        return Ok(human.to_string());
    }
    // 参数全部来自上面那张映射表（没有用户输入），这里只做一层保险引号
    let quoted: Vec<String> = args
        .iter()
        .map(|a| format!("'{}'", a.replace('\'', r"'\''")))
        .collect();
    let line = format!("{program} {}", quoted.join(" "));
    let script = format!("( sleep {delay}; {line} ) >/dev/null 2>&1 &");
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(&script)
        .spawn()
        .map_err(|e| CoreError::Other(format!("无法安排延迟电源动作：{e}")))?;
    // 外层 sh 起完后台子 shell 就退出（POSIX 的非交互 shell 不等后台任务），
    // 这里 wait 一下把它回收掉，免得留下僵尸进程
    let _ = child.wait();
    Ok(format!("{human}（{delay} 秒后）"))
}

/// Mac 原生文件操作。每个动作对应一条系统自带 CLI：
///
/// | 动作 | 命令 | 说明 |
/// |---|---|---|
/// | empty_trash | osascript + Finder | 清倒废纸篓（走 Finder，与手动清倒行为一致） |
/// | trash | osascript + Finder | 移入废纸篓（可恢复，绝不直接 rm） |
/// | zip / unzip | ditto | 保留 Finder 元数据与资源 fork，比裸 zip 更"mac" |
/// | tar_gz / untar_gz | tar | 与 Linux 服务器交换文件的通用格式 |
/// | reveal | open -R | 在 Finder 里显示 |
fn run_mac_util(action: &str, input: Option<&str>, output: Option<&str>) -> CoreResult<String> {
    let need_input = || {
        input
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::Other(format!("{action} 需要填写输入路径")))
    };
    let expand = |p: &str| -> String {
        // 与 Shell 节点一致：支持 ~ 开头的家目录
        if let Some(rest) = p.strip_prefix("~/") {
            if let Some(home) = std::env::var_os("HOME") {
                return std::path::Path::new(&home)
                    .join(rest)
                    .to_string_lossy()
                    .to_string();
            }
        }
        p.to_string()
    };

    match action {
        "empty_trash" | "清倒废纸篓" => {
            run_cli(
                "osascript",
                &["-e", "tell application \"Finder\" to empty trash"],
            )?;
            Ok("废纸篓已清倒".into())
        }
        "trash" | "移入废纸篓" => {
            let src = expand(need_input()?);
            let script = format!(
                "tell application \"Finder\" to delete POSIX file {}",
                applescript_quote(&src)
            );
            run_cli("osascript", &["-e", &script])?;
            Ok(format!("已移入废纸篓：{src}"))
        }
        "zip" | "压缩" => {
            let src = expand(need_input()?);
            if !std::path::Path::new(&src).exists() {
                return Err(CoreError::Other(format!("要压缩的路径不存在：{src}")));
            }
            let dst = match output.map(str::trim).filter(|s| !s.is_empty()) {
                Some(p) => expand(p),
                None => format!("{}.zip", src.trim_end_matches('/')),
            };
            // ditto 会合并进已存在的 zip，先删掉保证结果可预期
            let _ = std::fs::remove_file(&dst);
            if let Some(dir) = std::path::Path::new(&dst).parent() {
                std::fs::create_dir_all(dir)?;
            }
            run_cli(
                "ditto",
                &["-c", "-k", "--sequesterRsrc", &src, &dst],
            )?;
            let size = std::fs::metadata(&dst)
                .map(|m| m.len())
                .unwrap_or(0);
            Ok(format!("已压缩到 {dst}（{} KB）", size / 1024))
        }
        "unzip" | "解压" => {
            let src = expand(need_input()?);
            if !std::path::Path::new(&src).exists() {
                return Err(CoreError::Other(format!("压缩包不存在：{src}")));
            }
            let dst = match output.map(str::trim).filter(|s| !s.is_empty()) {
                Some(p) => expand(p),
                None => {
                    let stem = std::path::Path::new(&src)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "unzipped".into());
                    std::path::Path::new(&src)
                        .parent()
                        .unwrap_or(std::path::Path::new("."))
                        .join(stem)
                        .to_string_lossy()
                        .to_string()
                }
            };
            std::fs::create_dir_all(&dst)?;
            run_cli("ditto", &["-x", "-k", &src, &dst])?;
            Ok(format!("已解压到 {dst}"))
        }
        "tar_gz" | "打tar包" => {
            let src = expand(need_input()?);
            if !std::path::Path::new(&src).exists() {
                return Err(CoreError::Other(format!("要打包的路径不存在：{src}")));
            }
            let dst = match output.map(str::trim).filter(|s| !s.is_empty()) {
                Some(p) => expand(p),
                None => format!("{}.tar.gz", src.trim_end_matches('/')),
            };
            let path = std::path::Path::new(&src);
            let parent = path.parent().unwrap_or(std::path::Path::new("."));
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .ok_or_else(|| CoreError::Other(format!("无法确定打包对象名：{src}")))?;
            if let Some(dir) = std::path::Path::new(&dst).parent() {
                std::fs::create_dir_all(dir)?;
            }
            run_cli(
                "tar",
                &["-czf", &dst, "-C", &parent.to_string_lossy(), &name],
            )?;
            Ok(format!("已打包到 {dst}"))
        }
        "untar_gz" | "解tar包" => {
            let src = expand(need_input()?);
            if !std::path::Path::new(&src).exists() {
                return Err(CoreError::Other(format!("压缩包不存在：{src}")));
            }
            let dst = match output.map(str::trim).filter(|s| !s.is_empty()) {
                Some(p) => expand(p),
                None => {
                    let stem = std::path::Path::new(&src)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "untarred".into());
                    // xxx.tar.gz 的 file_stem 是 xxx.tar，再去一层
                    let stem = stem.trim_end_matches(".tar");
                    std::path::Path::new(&src)
                        .parent()
                        .unwrap_or(std::path::Path::new("."))
                        .join(stem)
                        .to_string_lossy()
                        .to_string()
                }
            };
            std::fs::create_dir_all(&dst)?;
            run_cli("tar", &["-xzf", &src, "-C", &dst])?;
            Ok(format!("已解包到 {dst}"))
        }
        "reveal" | "finder显示" => {
            let src = expand(need_input()?);
            if !std::path::Path::new(&src).exists() {
                return Err(CoreError::Other(format!("路径不存在：{src}")));
            }
            run_cli("open", &["-R", &src])?;
            Ok(format!("已在 Finder 显示：{src}"))
        }
        other => Err(CoreError::Unsupported(format!(
            "未知的 Mac 原生操作 {other}（支持：empty_trash / trash / zip / unzip / tar_gz / untar_gz / reveal）"
        ))),
    }
}

fn run_file_op(op: &str, from: &str, to: Option<&str>) -> CoreResult<()> {
    match op {
        "copy" => {
            let to = to.ok_or_else(|| CoreError::Other("copy 需要目标路径".into()))?;
            std::fs::copy(from, to)?;
        }
        "move" | "rename" => {
            let to = to.ok_or_else(|| CoreError::Other("move 需要目标路径".into()))?;
            std::fs::rename(from, to)?;
        }
        "delete" => {
            // 安全策略：进废纸篓而不是直接删除
            trash_file(from)?;
        }
        "mkdir" => {
            std::fs::create_dir_all(from)?;
        }
        other => return Err(CoreError::Unsupported(format!("未知文件操作 {other}"))),
    }
    Ok(())
}

/// 移到废纸篓（macOS 上通过 osascript 调用 Finder，避免不可逆删除）。
fn trash_file(path: &str) -> CoreResult<()> {
    let script = format!(
        "tell application \"Finder\" to delete POSIX file {}",
        applescript_quote(path)
    );
    let out = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()?;
    if !out.status.success() {
        return Err(CoreError::Other(format!(
            "移入废纸篓失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// v0 使用 `screencapture` 命令行。
/// TODO(v1): 换成 ScreenCaptureKit（macOS 26 上 CGWindowList 系列会只截到壁纸）。
/// 从工具参数里取字符串；空串按"没给"处理。
///
/// 模型经常把可选参数填成 `""` 而不是省略，直接当有效值用会让
/// `title: ""` 命中所有带标题的元素。
fn arg_text(args: &serde_json::Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn capture_screen(
    path: &std::path::Path,
    region: Option<Rect>,
    delay_secs: u64,
    display: Option<u32>,
    cursor: bool,
) -> CoreResult<()> {
    let mut cmd = std::process::Command::new("screencapture");
    // -x 关掉快门声：批量跑流程时一直被"咔嚓"很干扰
    cmd.arg("-x");
    if delay_secs > 0 {
        cmd.arg("-T").arg(delay_secs.to_string());
    }
    if let Some(d) = display {
        cmd.arg("-D").arg(d.to_string());
    }
    if cursor {
        cmd.arg("-C");
    }
    if let Some(r) = region {
        cmd.arg("-R").arg(format!(
            "{},{},{},{}",
            r.origin.x as i64, r.origin.y as i64, r.size.width as i64, r.size.height as i64
        ));
    }
    cmd.arg(path);
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(CoreError::Other(format!(
            "截图失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// 直接截到剪贴板（`screencapture -c`），不产生临时文件。
fn capture_to_clipboard(
    region: Option<Rect>,
    delay_secs: u64,
    display: Option<u32>,
    cursor: bool,
) -> CoreResult<()> {
    let mut cmd = std::process::Command::new("screencapture");
    cmd.arg("-x").arg("-c");
    if delay_secs > 0 {
        cmd.arg("-T").arg(delay_secs.to_string());
    }
    if let Some(d) = display {
        cmd.arg("-D").arg(d.to_string());
    }
    if cursor {
        cmd.arg("-C");
    }
    if let Some(r) = region {
        cmd.arg("-R").arg(format!(
            "{},{},{},{}",
            r.origin.x as i64, r.origin.y as i64, r.size.width as i64, r.size.height as i64
        ));
    }
    let out = cmd.output()?;
    if !out.status.success() {
        return Err(CoreError::Other(format!(
            "截图到剪贴板失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// 跑一条系统命令并拿 stdout；`timeout_secs == 0` 表示不限时。
///
/// 用线程读管道而不是 `wait_with_output`：多等 5 分钟的命令（快捷指令、
/// 下载类的自动化）如果没有上限，界面看起来就像卡死了。
fn run_cli_timeout(program: &str, args: &[String], timeout_secs: u64) -> CoreResult<String> {
    use std::io::Read;

    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            CoreError::Other(format!(
                "无法执行 `{program}`：{e}（这个节点只支持 macOS）"
            ))
        })?;

    let mut stdout = child.stdout.take().expect("stdout 已设为 piped");
    let mut stderr = child.stderr.take().expect("stderr 已设为 piped");
    // 两个读取线程：不读的话管道写满会把子进程堵死
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None => {
                if timeout_secs > 0 && started.elapsed() >= Duration::from_secs(timeout_secs) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CoreError::Other(format!(
                        "`{program}` 超过 {timeout_secs} 秒还没结束，已中止"
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };

    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    if !status.success() {
        let hint = err.trim();
        return Err(CoreError::Other(if hint.is_empty() {
            format!("`{program}` 退出码 {:?}", status.code())
        } else {
            format!("`{program}` 失败：{hint}")
        }));
    }
    Ok(out)
}

/// 把 Spotlight 搜索模式翻译成 `mdfind` 的查询表达式。
fn spotlight_expr(mode: &str, query: &str) -> CoreResult<String> {
    let escaped = query.replace('\\', "\\\\").replace('"', "\\\"");
    match mode.trim().to_ascii_lowercase().as_str() {
        "" | "name" => Ok(format!("kMDItemFSName == \"*{escaped}*\"cd")),
        "content" => Ok(format!("kMDItemTextContent == \"*{escaped}*\"cd")),
        "tag" => Ok(format!("kMDItemUserTags == \"{escaped}\"")),
        // raw 是给会用 Spotlight 语法的人留的逃生口
        "raw" => Ok(query.to_string()),
        other => Err(CoreError::Other(format!(
            "Spotlight：不认识的搜索模式 `{other}`（可选 name / content / tag / raw）"
        ))),
    }
}

// ---------------------------------------------------------------- 日志与 HTTP

/// 一行表格的指纹（跨页去重用）。用分隔符拼接，避免 `["ab","c"]` 和 `["a","bc"]` 撞车。
fn row_key(row: &[Value]) -> String {
    row.iter()
        .map(|v| v.display())
        .collect::<Vec<_>>()
        .join("\u{1f}")
}

/// 第 `failed_attempt` 次失败后该等多久。
///
/// 线性 = 每轮加一个基础延迟；指数 = 从基础延迟开始翻倍。
/// 上限压到 30 秒：重试是为了等元素出现，不是为了掩盖一个真坏了的目标。
fn retry_delay_ms(policy: &RetryPolicy, failed_attempt: u32) -> u64 {
    let base = policy.delay_ms;
    let raw = match policy.backoff {
        Backoff::None => 0,
        Backoff::Linear => base.saturating_mul(failed_attempt as u64),
        Backoff::Exponential => base.saturating_mul(1u64 << (failed_attempt.saturating_sub(1)).min(6)),
    };
    raw.min(30_000)
}

/// 自愈提示拼到消息前面。放在前面是因为"这一步被改过"比结果本身更需要被看见。
fn with_heal(message: String, healed: &Option<String>) -> String {
    match healed {
        Some(note) if !message.contains(note) => format!("{note} · {message}"),
        _ => message,
    }
}

// ---------------------------------------------------------------- 从任意节点起跑

/// 从 `start` 出发沿出边走，能到达的节点集合（含 start 自己）。
fn reachable_from(flow: &Flow, start: &str) -> std::collections::HashSet<NodeId> {
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        for e in flow.edges.iter().filter(|e| e.from == id) {
            stack.push(e.to.clone());
        }
    }
    seen
}

/// 从一段文本里收集 `$变量` 的变量名：`$row.姓名` → `row`。
///
/// 只取 `$` 后面连续的数字/字母/下划线/非 ASCII 字符（中文变量名合法），
/// 遇到 `.` 就停 —— 那是字段访问，不是变量名的一部分。
fn var_refs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        if j > i + 1 {
            out.push(chars[i + 1..j].iter().collect());
        }
        i = j.max(i + 1);
    }
    out
}

/// 一个节点引用了哪些变量、又产出哪些变量。
///
/// 用 serde 序列化后遍历所有字符串，避免为 20 多个 NodeKind 变体各写一遍匹配——
/// 那种写法每加一个节点就要改一次，迟早漏。
/// "产出" 的判定：key 为 `into`（多数节点的输出变量）或 `name`（SetVar / Compute）。
fn node_vars(kind: &NodeKind) -> (Vec<String>, Vec<String>) {
    let Ok(json) = serde_json::to_value(kind) else {
        return (Vec::new(), Vec::new());
    };
    let mut refs = Vec::new();
    let mut produces = Vec::new();
    collect_vars(&json, &mut refs, &mut produces);
    (refs, produces)
}

fn collect_vars(v: &serde_json::Value, refs: &mut Vec<String>, produces: &mut Vec<String>) {
    match v {
        serde_json::Value::String(s) => refs.extend(var_refs(s)),
        serde_json::Value::Array(a) => {
            for x in a {
                collect_vars(x, refs, produces);
            }
        }
        serde_json::Value::Object(m) => {
            for (k, x) in m {
                if k == "into" || k == "name" {
                    if let Some(s) = x.as_str() {
                        let s = s.trim();
                        if !s.is_empty() && !s.starts_with('$') {
                            produces.push(s.to_string());
                        }
                    }
                }
                collect_vars(x, refs, produces);
            }
        }
        _ => {}
    }
}

/// 从中间起跑时给用户的一句交代：跳过了多少节点、哪些变量会缺。
fn start_from_note(flow: &Flow, start: &str) -> String {
    let reach = reachable_from(flow, start);
    let mut refs: Vec<String> = Vec::new();
    let mut produced: Vec<String> = Vec::new();

    for node in flow.nodes.iter().filter(|n| reach.contains(&n.id)) {
        let (r, p) = node_vars(&node.kind);
        refs.extend(r);
        produced.extend(p);
        // 循环节点会隐式绑定这三个变量，它们没有 into 字段
        if matches!(node.kind, NodeKind::Loop { .. }) {
            produced.extend(["row".to_string(), "__index".into(), "__loop_iterations".into()]);
        }
    }

    let mut missing: Vec<String> = refs
        .into_iter()
        .filter(|v| !produced.contains(v))
        .collect();
    missing.sort();
    missing.dedup();

    let skipped = flow.nodes.len().saturating_sub(reach.len());
    if missing.is_empty() {
        format!("从中间起跑：跳过上游 {skipped} 个节点")
    } else {
        let names = missing
            .iter()
            .map(|v| format!("${v}"))
            .collect::<Vec<_>>()
            .join("、");
        format!(
            "从中间起跑：跳过上游 {skipped} 个节点；{names} 由上游节点产生，本次运行取不到（会当作空值）"
        )
    }
}

/// 变量名里允许出现的字符：字母数字、下划线、点（路径）、中文列名。
fn is_var_char(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || c == '.'
        || c == '-'
        || ('\u{4e00}'..='\u{9fff}').contains(&c)
}

/// 变量表里的 key 一律不带 `$`；配置里的 `source` / `into` 可能被人手写成
/// `$name`（界面补全早期版本会自动加 `$`），查表 / 写入前统一剥掉。
fn var_key(name: &str) -> &str {
    name.trim().trim_start_matches('$')
}

/// 把「模板里查不到的变量」拼成一句提示，追加到节点日志后面。
/// 没有缺失就返回空串，调用处不用判断。
fn missing_var_note(missing: &[String]) -> String {
    if missing.is_empty() {
        return String::new();
    }
    format!(
        "；变量 {} 不存在，检查拼写与大小写（可用变量见左侧变量面板）",
        missing.join("、")
    )
}

/// 按点分路径取值：对象按 key，数组按数字下标。
/// `data.items.0.name` 和 `data.items[0].name` 都认。
fn value_get_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for raw in path.split('.') {
        let seg = raw.trim();
        if seg.is_empty() {
            return None;
        }
        let seg = seg
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(seg);
        cur = match cur {
            Value::Map(m) => m.get(seg)?,
            Value::List(l) => l.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// 对象数组 → 表格。列名取所有对象键的并集，缺字段补空。
fn list_of_maps_to_table(v: &Value) -> CoreResult<Value> {
    match v {
        Value::Table(t) => Ok(Value::Table(t.clone())),
        Value::List(items) => {
            let mut names: Vec<String> = Vec::new();
            for it in items {
                let Value::Map(m) = it else {
                    return Err(CoreError::Other(
                        "勾了「转表格」但取到的列表里不全是对象——图片数组这类请取消勾选"
                            .into(),
                    ));
                };
                for k in m.keys() {
                    if !names.iter().any(|n| n == k) {
                        names.push(k.clone());
                    }
                }
            }
            let mut t = DataTable::new(names.iter().map(|n| Column::new(n.clone())).collect());
            for it in items {
                if let Value::Map(m) = it {
                    t.push_row(
                        names
                            .iter()
                            .map(|n| m.get(n).cloned().unwrap_or(Value::Null))
                            .collect(),
                    );
                }
            }
            Ok(Value::Table(t))
        }
        other => Err(CoreError::Other(format!(
            "只有对象数组能转表格，取到的是 {}",
            other.type_name()
        ))),
    }
}

/// 把变量转成表格。表格变换节点的输入有三种来源，全都要认：
///
/// - `Value::Table`：表格变换自己的产物，直接用
/// - 对象数组 `[{列:值}, …]`：JSON 解析、插件 `records` 的形状
/// - 二维数组 `[[表头…], [值…]]`：`office-excel` 的 `rows` 就是这个形状，
///   首行是表头。不认它的话「excel_read → 过滤/分组 → excel_write」这条
///   最常用的链路会直接断在第一步。
fn table_from_value(v: &Value) -> Option<DataTable> {
    match v {
        Value::Table(t) => Some(t.clone()),
        // `$sheet`（excel_read 的整个返回值）也认：里面带 `rows` 就取它。
        // 变量面板里点一下插进来的是 `$sheet` 而不是 `$sheet.rows`，
        // 这一步能省掉「为什么选了变量还报不是表格」的困惑。
        Value::Map(m) => m.get("rows").and_then(table_from_value),
        Value::List(items) => {
            if items.is_empty() {
                return Some(DataTable::default());
            }
            if items.iter().all(|i| matches!(i, Value::Map(_))) {
                return match list_of_maps_to_table(v) {
                    Ok(Value::Table(t)) => Some(t),
                    _ => None,
                };
            }
            if items.iter().all(|i| matches!(i, Value::List(_))) {
                let mut rows = items.iter().filter_map(|r| match r {
                    Value::List(cells) => Some(cells.clone()),
                    _ => None,
                });
                // 首行当表头；列名重复时补后缀，否则按列名取值会永远命中第一列。
                let mut names: Vec<String> = Vec::new();
                for cell in rows.next()? {
                    let base = cell.to_prompt_text();
                    let base = if base.trim().is_empty() {
                        format!("列{}", names.len() + 1)
                    } else {
                        base
                    };
                    let mut name = base.clone();
                    let mut n = 2;
                    while names.contains(&name) {
                        name = format!("{base}_{n}");
                        n += 1;
                    }
                    names.push(name);
                }
                let mut t = DataTable::new(names.iter().map(|n| Column::new(n.clone())).collect());
                for r in rows {
                    t.push_row(r);
                }
                return Some(t);
            }
            None
        }
        _ => None,
    }
}

/// 报错时列出可用列，省得用户回表格里翻。
fn table_columns(t: &DataTable) -> String {
    t.columns
        .iter()
        .map(|c| c.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{MouseButton, Node};
    use crate::value::DataTable;

    #[test]
    fn retry_delay_follows_backoff_and_is_capped() {
        let linear = RetryPolicy {
            max_attempts: 3,
            delay_ms: 500,
            backoff: Backoff::Linear,
        };
        assert_eq!(retry_delay_ms(&linear, 1), 500);
        assert_eq!(retry_delay_ms(&linear, 3), 1500);
        let exp = RetryPolicy {
            max_attempts: 10,
            delay_ms: 500,
            backoff: Backoff::Exponential,
        };
        assert_eq!(retry_delay_ms(&exp, 1), 500);
        assert_eq!(retry_delay_ms(&exp, 3), 2000);
        // 指数增长必须封顶，否则第 10 次会等到天亮
        assert_eq!(retry_delay_ms(&exp, 10), 30_000);
        let none = RetryPolicy {
            max_attempts: 2,
            delay_ms: 900,
            backoff: Backoff::None,
        };
        assert_eq!(retry_delay_ms(&none, 1), 0, "Backoff::None 不等待");
    }

    use crate::ports::{
        AppInfo, AxAction, ClickTier, ElementHandle, ElementSnapshot, PermissionStatus,
        WindowInfo, WindowOp,
    };
    use std::sync::Mutex;

    /// 测试替身：不接触真实系统。
    struct MockAx {
        tree: ElementSnapshot,
        clicks: Mutex<Vec<ElementHandle>>,
        /// find_image 点击落点（记录坐标而不是句柄）
        point_clicks: Mutex<Vec<crate::geom::Point>>,
        /// 右键 / 中键合成点击：(坐标, 按键)
        button_clicks: Mutex<Vec<(crate::geom::Point, MouseButton)>>,
        /// hover 移动到的坐标
        moves: Mutex<Vec<crate::geom::Point>>,
        /// 拖拽记录：(起点, 终点, 时长)
        drags: Mutex<Vec<(crate::geom::Point, crate::geom::Point, u64)>>,
        keys: Mutex<Vec<crate::keys::KeyStroke>>,
        /// (bundle_id, wait_ms)
        opened: Mutex<Vec<(String, u64)>>,
        /// 窗口操作记录：(pid, title 过滤, 操作)
        window_ops: Mutex<Vec<(i32, Option<String>, WindowOp)>>,
        /// `SetValue` 写入的文本（type_text 用；clicks 只记句柄，看不出写了什么）
        set_values: Mutex<Vec<String>>,
    }

    impl MockAx {
        fn new() -> Self {
            let win = ElementSnapshot {
                handle: ElementHandle(1),
                role: "AXWindow".into(),
                subrole: Some("AXStandardWindow".into()),
                title: Some("主窗口".into()),
                description: None,
                identifier: None,
                value: None,
                enabled: true,
                position: Some(crate::geom::Point::new(0.0, 0.0)),
                size: Some(crate::geom::Size::new(800.0, 600.0)),
                actions: vec![],
                path: vec![],
                children: vec![ElementSnapshot {
                    handle: ElementHandle(2),
                    role: "AXButton".into(),
                    subrole: None,
                    title: Some("登录".into()),
                    description: None,
                    identifier: Some("login-btn".into()),
                    value: None,
                    enabled: true,
                    position: Some(crate::geom::Point::new(100.0, 100.0)),
                    size: Some(crate::geom::Size::new(80.0, 24.0)),
                    actions: vec!["AXPress".into()],
                    path: vec![],
                    children: vec![],
                }],
            };
            Self {
                tree: win,
                clicks: Mutex::new(vec![]),
                point_clicks: Mutex::new(vec![]),
                button_clicks: Mutex::new(vec![]),
                moves: Mutex::new(vec![]),
                drags: Mutex::new(vec![]),
                keys: Mutex::new(vec![]),
                opened: Mutex::new(vec![]),
                window_ops: Mutex::new(vec![]),
                set_values: Mutex::new(vec![]),
            }
        }
    }

    impl AxEngine for MockAx {
        fn permission(&self) -> PermissionStatus {
            PermissionStatus {
                accessibility: true,
                screen_recording: true,
                automation: true,
            }
        }
        fn request_permission(&self) -> PermissionStatus {
            self.permission()
        }
        fn running_apps(&self) -> CoreResult<Vec<AppInfo>> {
            Ok(vec![AppInfo {
                pid: 7,
                name: "Safari".into(),
                bundle_id: Some("com.apple.Safari".into()),
                is_frontmost: true,
            }])
        }
        fn snapshot_app(&self, _pid: i32, _d: usize) -> CoreResult<ElementSnapshot> {
            Ok(self.tree.clone())
        }
        fn snapshot_window(&self, _pid: i32) -> CoreResult<ElementSnapshot> {
            Ok(self.tree.clone())
        }
        fn snapshot_at(&self, _p: crate::geom::Point) -> CoreResult<ElementSnapshot> {
            Ok(self.tree.clone())
        }
        fn focused(&self) -> CoreResult<ElementSnapshot> {
            Ok(self.tree.clone())
        }
        fn read(&self, _h: ElementHandle) -> CoreResult<ElementSnapshot> {
            Ok(self.tree.children[0].clone())
        }
        fn perform(&self, h: ElementHandle, _a: AxAction) -> CoreResult<ClickTier> {
            if let AxAction::SetValue(text) = _a {
                self.set_values.lock().unwrap().push(text);
            }
            self.clicks.lock().unwrap().push(h);
            Ok(ClickTier::AxPress)
        }
        fn send_keys(&self, k: crate::keys::KeyStroke, _n: u8) -> CoreResult<()> {
            self.keys.lock().unwrap().push(k);
            Ok(())
        }
        fn click_point(&self, point: crate::geom::Point) -> CoreResult<()> {
            self.point_clicks.lock().unwrap().push(point);
            Ok(())
        }
        fn click_point_with(
            &self,
            point: crate::geom::Point,
            button: MouseButton,
        ) -> CoreResult<()> {
            self.button_clicks.lock().unwrap().push((point, button));
            Ok(())
        }
        fn move_mouse(&self, point: crate::geom::Point) -> CoreResult<()> {
            self.moves.lock().unwrap().push(point);
            Ok(())
        }
        fn drag(
            &self,
            from: crate::geom::Point,
            to: crate::geom::Point,
            duration_ms: u64,
        ) -> CoreResult<()> {
            self.drags.lock().unwrap().push((from, to, duration_ms));
            Ok(())
        }
        fn pid_of_bundle(&self, bundle_id: &str) -> Option<i32> {
            // 假装所有 bundle id 都在跑，pid 固定 7
            (!bundle_id.is_empty()).then_some(7)
        }
        fn open_app(&self, bundle_id: &str, _path: Option<&str>, wait_ms: u64) -> CoreResult<i32> {
            self.opened
                .lock()
                .unwrap()
                .push((bundle_id.to_string(), wait_ms));
            Ok(4242)
        }
        fn window(
            &self,
            pid: i32,
            title: Option<&str>,
            op: &WindowOp,
        ) -> CoreResult<WindowInfo> {
            self.window_ops
                .lock()
                .unwrap()
                .push((pid, title.map(str::to_string), op.clone()));
            Ok(WindowInfo {
                title: title.unwrap_or("主窗口").to_string(),
                x: 10.0,
                y: 20.0,
                w: 800.0,
                h: 600.0,
                fullscreen: matches!(op, WindowOp::Fullscreen(true)),
            })
        }
        fn release(&self, _h: ElementHandle) {}
    }

    fn click_flow() -> Flow {
        let mut f = Flow::new("f", "测试");
        f.add_node(Node::new(
            "click",
            "点击登录",
            NodeKind::Click {
                target: login_target(),
                point: None,
                button: MouseButton::Left,
                count: 1,
            },
        ));
        f.add_node(Node::new(
            "done",
            "完成",
            NodeKind::SetVar {
                name: "ok".into(),
                value: Value::Bool(true),
            },
        ));
        f.connect(Edge::new("click", "done"));
        f
    }

    #[test]
    fn click_flow_succeeds() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&click_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(ax.clicks.lock().unwrap().len(), 1);
    }

    #[test]
    fn flow_params_inject_override_and_enforce_required() {
        // 声明三个入参：默认值 / 数字 / 必填。compute 节点把它们用起来。
        let mut f = Flow::new("p", "入参");
        f.variables = vec![
            crate::flow::VarDef {
                name: "city".into(),
                value: Value::Str("北京".into()),
                description: "城市".into(),
                required: false,
            },
            crate::flow::VarDef {
                name: "limit".into(),
                value: Value::Int(5),
                description: "数量".into(),
                required: false,
            },
            crate::flow::VarDef {
                name: "token".into(),
                value: Value::Str(String::new()),
                description: "令牌".into(),
                required: true,
            },
        ];
        f.add_node(Node::new(
            "c",
            "算一下",
            NodeKind::Compute {
                name: "out".into(),
                expr: "$limit + 1".into(),
            },
        ));

        // 必填没填：直接不开跑，报错点名入参
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(
            report.error.unwrap().contains("必填的流程入参 $token"),
            "报错要点名入参"
        );
        assert!(ax.clicks.lock().unwrap().is_empty());

        // 覆盖补上：数字入参按声明类型生效；未声明的键被丢弃
        let mut overrides = std::collections::HashMap::new();
        overrides.insert("token".to_string(), Value::Str("t1".into()));
        overrides.insert("limit".to_string(), Value::Int(9));
        overrides.insert("ghost".to_string(), Value::Str("x".into()));
        let opts = RunOptions {
            param_overrides: overrides,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("out"), Some(&Value::Int(10)));
        assert_eq!(report.variables.get("limit"), Some(&Value::Int(9)));
        assert_eq!(report.variables.get("ghost"), None, "未声明的不能注入");
    }

    #[test]
    fn parallel_runs_branches_and_merges_vars() {
        let mut fa = Flow::new("fa", "分支A");
        fa.add_node(Node::new("a", "设A", NodeKind::SetVar { name: "a".into(), value: Value::Int(1) }));
        let mut fb = Flow::new("fb", "分支B");
        fb.add_node(Node::new("b", "设B", NodeKind::SetVar { name: "b".into(), value: Value::Int(2) }));

        let mut f = Flow::new("p", "主");
        f.add_node(Node::new(
            "par",
            "并行",
            NodeKind::Parallel { flows: vec!["fa".into(), "fb".into()] },
        ));

        let ax = MockAx::new();
        let opts = RunOptions {
            sub_flows: vec![fa, fb],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("a"), Some(&Value::Int(1)));
        assert_eq!(report.variables.get("b"), Some(&Value::Int(2)));
        // 分支日志先并回，并行节点自己的日志在最后
        assert!(
            report.steps.last().unwrap().message.contains("2 条分支全部完成"),
            "{}",
            report.steps.last().unwrap().message
        );
    }

    #[test]
    fn parallel_later_branch_wins_and_reports_conflict() {
        let mut fa = Flow::new("fa", "A");
        fa.add_node(Node::new("a", "设X", NodeKind::SetVar { name: "x".into(), value: Value::Int(1) }));
        let mut fb = Flow::new("fb", "B");
        fb.add_node(Node::new("b", "也设X", NodeKind::SetVar { name: "x".into(), value: Value::Int(2) }));

        let mut f = Flow::new("p", "主");
        f.add_node(Node::new("par", "并行", NodeKind::Parallel { flows: vec!["fa".into(), "fb".into()] }));

        let ax = MockAx::new();
        let opts = RunOptions {
            sub_flows: vec![fa, fb],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("x"), Some(&Value::Int(2)), "声明顺序后者覆盖");
        assert!(
            report.steps.last().unwrap().message.contains("被多支写过"),
            "{}",
            report.steps.last().unwrap().message
        );
    }

    #[test]
    fn parallel_unknown_branch_is_named_in_the_error() {
        let mut f = Flow::new("p", "主");
        f.add_node(Node::new("par", "并行", NodeKind::Parallel { flows: vec!["nope".into()] }));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("nope"));
    }

    #[test]
    fn parallel_dry_run_does_not_execute() {
        let mut fa = Flow::new("fa", "A");
        fa.add_node(Node::new("a", "设A", NodeKind::SetVar { name: "a".into(), value: Value::Int(1) }));
        let mut f = Flow::new("p", "主");
        f.add_node(Node::new("par", "并行", NodeKind::Parallel { flows: vec!["fa".into()] }));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            sub_flows: vec![fa],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert_eq!(report.variables.get("a"), None, "演练不该真跑分支");
    }

    #[test]
    fn right_click_synthesizes_at_element_center() {
        // 右键不走 AX 三级降级（AXPress 永远是左键语义），直接 HID 合成到中心
        let mut f = click_flow();
        if let NodeKind::Click { button, .. } = &mut f.nodes[0].kind {
            *button = MouseButton::Right;
        }
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(ax.clicks.lock().unwrap().is_empty(), "右键不该走 AX 句柄");
        let clicks = ax.button_clicks.lock().unwrap();
        assert_eq!(clicks.len(), 1);
        assert_eq!(clicks[0].1, MouseButton::Right);
        // MockAx 里按钮在 (100,100) 尺寸 80x24 → 中心 (140,112)
        assert!((clicks[0].0.x - 140.0).abs() < 0.5, "{:?}", clicks[0].0);
        assert!((clicks[0].0.y - 112.0).abs() < 0.5, "{:?}", clicks[0].0);
        assert!(
            report.steps[0].message.contains("右键点击"),
            "{}",
            report.steps[0].message
        );
    }

    #[test]
    fn dry_run_does_not_click() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&click_flow());
        assert_eq!(report.status, RunStatus::Completed);
        assert!(ax.clicks.lock().unwrap().is_empty());
    }

    fn scroll_flow() -> Flow {
        let mut f = Flow::new("f", "测试");
        f.add_node(Node::new(
            "scroll",
            "滚动列表",
            NodeKind::Scroll {
                target: login_target(),
                delta: -3.0,
            },
        ));
        f
    }

    /// 滚动是唯一一个「会改变界面状态」的只读动作——演练里真的滚了，
    /// 用户再看到的就是另一个位置，跟没演练过一样。曾经漏过这个拦截。
    #[test]
    fn dry_run_does_not_scroll() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&scroll_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        // MockAx 把所有 perform 都记在 clicks 里，滚动也是 perform
        assert!(ax.clicks.lock().unwrap().is_empty(), "演练模式下不该滚动");
    }

    #[test]
    fn scroll_reaches_the_ax_layer() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&scroll_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(ax.clicks.lock().unwrap().len(), 1);
    }

    // ---------------------------------------------------------- Agent 的「手」

    /// 直接调工具执行层：不经过模型，也就不需要假 AI 服务。
    ///
    /// 这样测的是"工具真的能操作界面"，而不是"模型会不会选工具"——
    /// 后者要靠端到端，前者是这里最该守住的部分。
    fn call_tool(ax: &MockAx, name: &str, args: &str, allow_destructive: bool) -> (bool, String) {
        let eng = Engine::new(ax, RunOptions::default());
        let tools = crate::agent::builtin_specs();
        let (_label, ok, out) = eng.exec_agent_tool(&tools, name, args, allow_destructive);
        (ok, out)
    }

    #[test]
    fn agent_ax_query_lists_actionable_elements() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(&ax, "builtin_ax_query", r#"{"app":"com.apple.Safari"}"#, false);
        assert!(ok, "{out}");
        assert!(out.contains("AXButton"), "要给出角色：{out}");
        assert!(out.contains("登录"), "要给出标题：{out}");
        // 窗口本身是容器，不该混进"能点的东西"里
        assert!(!out.contains("主窗口"), "容器不该出现在候选里：{out}");
    }

    #[test]
    fn agent_click_hits_the_ax_layer() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(
            &ax,
            "builtin_click",
            r#"{"app":"com.apple.Safari","title":"登录"}"#,
            true,
        );
        assert!(ok, "{out}");
        assert_eq!(ax.clicks.lock().unwrap().len(), 1);
    }

    #[test]
    fn agent_click_is_refused_without_destructive_permission() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(
            &ax,
            "builtin_click",
            r#"{"app":"com.apple.Safari","title":"登录"}"#,
            false,
        );
        assert!(!ok);
        assert!(out.contains("破坏性"), "{out}");
        assert!(ax.clicks.lock().unwrap().is_empty(), "拒绝了就不能动手");
    }

    #[test]
    fn agent_click_requires_a_condition() {
        // 不带条件就执行动作 = 随机点，必须拒绝
        let ax = MockAx::new();
        let (ok, out) = call_tool(&ax, "builtin_click", r#"{"app":"com.apple.Safari"}"#, true);
        assert!(!ok);
        assert!(out.contains("role"), "{out}");
        assert!(ax.clicks.lock().unwrap().is_empty());
    }

    #[test]
    fn agent_click_on_missing_element_points_at_ax_query() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(
            &ax,
            "builtin_click",
            r#"{"app":"com.apple.Safari","title":"导出"}"#,
            true,
        );
        assert!(!ok);
        assert!(out.contains("ax_query"), "要指路而不是只说没找到：{out}");
        assert!(ax.clicks.lock().unwrap().is_empty());
    }

    #[test]
    fn agent_type_text_writes_through_ax() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(
            &ax,
            "builtin_type_text",
            r#"{"app":"com.apple.Safari","text":"你好","title":"登录"}"#,
            true,
        );
        assert!(ok, "{out}");
        // clear_first 默认 true → 先清空再写，最后一条是真正的文本
        let vals = ax.set_values.lock().unwrap();
        assert_eq!(vals.last().map(String::as_str), Some("你好"));
        assert!(vals.len() >= 2, "清空也要走一次 SetValue：{vals:?}");
    }

    #[test]
    fn agent_key_reaches_the_ax_layer() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(&ax, "builtin_key", r#"{"combo":"cmd+s"}"#, true);
        assert!(ok, "{out}");
        assert_eq!(ax.keys.lock().unwrap().len(), 1);
    }

    #[test]
    fn agent_ui_tools_require_app() {
        let ax = MockAx::new();
        let (ok, out) = call_tool(&ax, "builtin_ax_query", "{}", false);
        assert!(!ok);
        assert!(out.contains("app"), "{out}");
    }

    #[test]
    fn builtin_wildcard_does_not_grant_write_tools() {
        // `builtin.*` 只展开只读工具；写工具必须逐个点名，
        // 否则"一键全开"会顺手把"能点别人界面"也打开。
        let tools = crate::agent::resolve_tools(&[], &["builtin.*".into()]).unwrap();
        assert!(tools.iter().all(|t| !t.destructive), "不能顺手把写能力打开");
        assert!(tools.iter().any(|t| t.label == "builtin.ax_query"));

        let tools = crate::agent::resolve_tools(&[], &["builtin.click".into()]).unwrap();
        assert_eq!(tools.len(), 1);
        assert!(tools[0].destructive);
    }

    /// 永远匹配不上的目标：用来验证"等元素"真的会等。
    fn missing_target() -> Target {
        let mut sel = crate::selector::Selector::generate(&crate::selector::ElementView {
            role: "AXTextField".into(),
            identifier: Some("nope".into()),
            title: Some("不存在的输入框".into()),
            rect: Some(Rect::new(400.0, 400.0, 80.0, 24.0)),
            window_rect: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            ..Default::default()
        });
        sel.min_score = 0.95;
        Target {
            description: "不存在的输入框".into(),
            app: Some(crate::flow::AppRef {
                pid: Some(1),
                ..Default::default()
            }),
            selector: sel,
        }
    }

    #[test]
    fn cancel_before_start_never_touches_the_flow() {
        let ax = MockAx::new();
        let flag = Arc::new(AtomicBool::new(true));
        let opts = RunOptions {
            cancel: Some(flag),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&click_flow());

        assert_eq!(report.status, RunStatus::Cancelled, "{:?}", report.error);
        // 只有「已中止」这一行，一个节点都没执行
        assert_eq!(report.steps.len(), 1);
        assert_eq!(report.steps[0].node_type, "cancel");
        assert!(ax.clicks.lock().unwrap().is_empty());
    }

    #[test]
    fn cancel_interrupts_a_long_wait() {
        let mut f = Flow::new("w", "等待");
        f.add_node(Node::new(
            "wait",
            "等一个不会出现的元素",
            NodeKind::WaitFor {
                target: missing_target(),
                state: WaitState::Exists,
                timeout_ms: 10_000,
            },
        ));

        let flag = Arc::new(AtomicBool::new(false));
        let opts = RunOptions {
            cancel: Some(flag.clone()),
            poll_interval_ms: 20,
            ..Default::default()
        };
        let ax = MockAx::new();

        // 200ms 后按停止。超时是 10 秒，所以「3 秒内返回」只可能是中止生效。
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            flag.store(true, Ordering::Relaxed);
        });
        let begin = Instant::now();
        let report = Engine::new(&ax, opts).run(&f);
        let took = begin.elapsed();
        t.join().unwrap();

        assert_eq!(report.status, RunStatus::Cancelled, "{:?}", report.error);
        assert!(took < Duration::from_secs(3), "中止没生效，耗时 {took:?}");
        assert_eq!(report.steps.last().unwrap().node_type, "wait_for");
        // 中止那一步是"跳过"，不是"失败"——它没坏，是被人叫停的
        assert_eq!(report.steps.last().unwrap().status, StepStatus::Skipped);
    }

    /// 中止绝不能走 `on_error`：节点设了「出错继续」时按停止，
    /// 流程必须真的停，否则用户会以为按钮没生效。
    #[test]
    fn cancel_wins_over_continue_on_error() {
        let mut f = click_flow();
        if let Some(n) = f.nodes.iter_mut().find(|n| n.id == "click") {
            n.on_error = ErrorPolicy::Continue;
        }

        let ax = MockAx::new();
        let flag = Arc::new(AtomicBool::new(true));
        let opts = RunOptions {
            cancel: Some(flag),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);

        assert_eq!(report.status, RunStatus::Cancelled);
        assert_eq!(report.variables.get("ok"), None, "中止后不该再跑下游节点");
    }

    /// 三个 set_var 串起来的小流程：够用来观察"跑了几个节点、留下了哪些变量"。
    fn seq_vars_flow() -> Flow {
        let mut f = Flow::new("seq", "三步");
        for (id, name) in [("a", "x"), ("b", "y"), ("c", "z")] {
            f.add_node(Node::new(
                id,
                name,
                NodeKind::SetVar {
                    name: name.into(),
                    value: Value::Str(format!("{name}-value")),
                },
            ));
        }
        f.connect(Edge::new("a", "b"));
        f.connect(Edge::new("b", "c"));
        f
    }

    #[test]
    fn stop_after_runs_only_the_requested_node() {
        let ax = MockAx::new();
        let opts = RunOptions {
            start_from: Some("b".into()),
            stop_after: Some("b".into()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&seq_vars_flow());

        assert_eq!(report.status, RunStatus::Paused, "{:?}", report.error);
        assert_eq!(report.variables.get("y"), Some(&Value::Str("y-value".into())));
        // 上游 a 没跑、下游 c 也没跑——这才是"只试这一个节点"
        assert_eq!(report.variables.get("x"), None);
        assert_eq!(report.variables.get("z"), None);
        let ran: Vec<&str> = report
            .steps
            .iter()
            .filter(|s| s.status == StepStatus::Ok)
            .map(|s| s.node_id.as_str())
            .collect();
        assert_eq!(ran, vec!["b"]);
        assert_eq!(report.steps.last().unwrap().node_type, "stop_after");
    }

    #[test]
    fn stop_after_without_start_from_runs_from_the_top() {
        let ax = MockAx::new();
        let opts = RunOptions {
            stop_after: Some("b".into()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&seq_vars_flow());

        assert_eq!(report.status, RunStatus::Paused);
        assert_eq!(report.variables.get("x"), Some(&Value::Str("x-value".into())));
        assert_eq!(report.variables.get("y"), Some(&Value::Str("y-value".into())));
        assert_eq!(report.variables.get("z"), None);
    }

    /// 断点必须**真的停住**（不是"跑完再报告"）：另一个线程里跑引擎，
    /// 主线程等到暂停后读变量，再放行。
    #[test]
    fn breakpoint_pauses_then_continues_from_the_same_run() {
        let ax = MockAx::new();
        let dbg = Arc::new(crate::debug::Debugger::new(vec![crate::debug::Breakpoint::plain("b")], false));
        let flow = seq_vars_flow();
        let opts = RunOptions {
            debug: Some(dbg.clone()),
            ..Default::default()
        };

        std::thread::scope(|s| {
            let handle = s.spawn(|| Engine::new(&ax, opts).run(&flow));

            let deadline = Instant::now() + Duration::from_secs(2);
            while dbg.paused_at().as_deref() != Some("b") && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(dbg.paused_at().as_deref(), Some("b"), "没停在断点上");
            // 停下来时 b 还没执行，所以只有 a 的变量
            assert_eq!(dbg.variables().get("x"), Some(&Value::Str("x-value".into())));
            assert_eq!(dbg.variables().get("y"), None);

            assert!(dbg.resume(false));
            let report = handle.join().unwrap();
            // 同一次运行继续走完，不是重新起跑
            assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
            assert_eq!(report.variables.get("z"), Some(&Value::Str("z-value".into())));
            assert_eq!(
                report.steps.iter().filter(|s| s.status == StepStatus::Ok).count(),
                3
            );
        });
    }

    /// 进度板必须按执行顺序记下每个节点，并在结束时收尾。
    #[test]
    fn progress_records_each_node_in_order() {
        let ax = MockAx::new();
        let prog = Arc::new(crate::progress::Progress::new());
        let opts = RunOptions {
            progress: Some(prog.clone()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&seq_vars_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        let view = prog.view();
        assert_eq!(view.done, vec!["a".to_string(), "b".into(), "c".into()]);
        assert_eq!(view.current, None, "跑完不该留着当前节点");
        assert_eq!(view.failed, None);
        assert!(view.finished, "Drop 必须把进度标成已结束");
    }

    /// 失败时进度板要指出是哪个节点挂的——画布把它标红。
    #[test]
    fn progress_marks_the_failing_node() {
        let ax = MockAx::new();
        let mut f = seq_vars_flow();
        // 引用一条不存在的子流程：必然失败，且不依赖任何外部环境
        let b = f.nodes.iter_mut().find(|n| n.id == "b").expect("b");
        b.kind = NodeKind::SubFlow {
            flow_id: "no-such-flow".into(),
        };
        let prog = Arc::new(crate::progress::Progress::new());
        let opts = RunOptions {
            progress: Some(prog.clone()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Failed, "{:?}", report.error);

        let view = prog.view();
        assert_eq!(view.failed.as_deref(), Some("b"));
        assert_eq!(view.done, vec!["a".to_string()]);
        assert!(view.finished);
    }

    #[test]
    fn cancel_while_paused_marks_the_run_cancelled() {
        let ax = MockAx::new();
        let dbg = Arc::new(crate::debug::Debugger::new(vec![crate::debug::Breakpoint::plain("b")], false));
        let flow = seq_vars_flow();
        let opts = RunOptions {
            debug: Some(dbg.clone()),
            ..Default::default()
        };

        std::thread::scope(|s| {
            let handle = s.spawn(|| Engine::new(&ax, opts).run(&flow));
            let deadline = Instant::now() + Duration::from_secs(2);
            while !dbg.is_paused() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(dbg.cancel());
            let report = handle.join().unwrap();
            assert_eq!(report.status, RunStatus::Cancelled, "{:?}", report.error);
            // b 被跳过了，c 更没跑
            assert_eq!(report.variables.get("y"), None);
            assert_eq!(report.variables.get("z"), None);
            assert_eq!(report.steps.last().unwrap().status, StepStatus::Skipped);
        });
    }

    #[test]
    fn sub_flow_reads_and_writes_the_callers_variables() {
        // 子流程：读父流程的 $y，拼一个 $seen
        let mut sub = Flow::new("sub", "子流程");
        sub.add_node(Node::new(
            "s1",
            "拼字符串",
            NodeKind::Compute {
                name: "seen".into(),
                expr: "$y + \"-sub\"".into(),
            },
        ));

        let mut parent = Flow::new("parent", "父流程");
        parent.add_node(Node::new(
            "p1",
            "写 y",
            NodeKind::SetVar {
                name: "y".into(),
                value: Value::Str("parent".into()),
            },
        ));
        parent.add_node(Node::new(
            "call",
            "调子流程",
            NodeKind::SubFlow {
                flow_id: "sub".into(),
            },
        ));
        parent.connect(Edge::new("p1", "call"));

        let ax = MockAx::new();
        let opts = RunOptions {
            sub_flows: vec![sub],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&parent);

        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        // 子流程读到了父流程的变量
        assert_eq!(
            report.variables.get("seen"),
            Some(&Value::Str("parent-sub".into()))
        );
        // 子流程的日志也进了同一份报告（否则用户看到"调子流程"成功，却不知道里面做了什么）
        assert!(report.steps.iter().any(|s| s.node_id == "s1"));
    }

    #[test]
    fn missing_sub_flow_is_explained_not_silently_skipped() {
        let mut parent = Flow::new("parent", "父流程");
        parent.add_node(Node::new(
            "call",
            "调子流程",
            NodeKind::SubFlow {
                flow_id: "nope".into(),
            },
        ));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&parent);

        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("不存在"), "{err}");
    }

    #[test]
    fn self_calling_sub_flow_stops_at_the_depth_limit() {
        // 自己调自己：没有深度上限就是栈溢出
        let mut sub = Flow::new("loop", "自我调用");
        sub.add_node(Node::new(
            "again",
            "再调一次",
            NodeKind::SubFlow {
                flow_id: "loop".into(),
            },
        ));

        let ax = MockAx::new();
        let opts = RunOptions {
            sub_flows: vec![sub.clone()],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&sub);

        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("嵌套"), "{err}");
        assert!(err.contains(&MAX_SUB_DEPTH.to_string()), "{err}");
    }

    #[test]
    fn sub_flow_dry_run_does_not_execute_anything() {
        let mut sub = Flow::new("sub", "子流程");
        sub.add_node(Node::new(
            "s1",
            "写 x",
            NodeKind::SetVar {
                name: "x".into(),
                value: Value::Str("1".into()),
            },
        ));
        let mut parent = Flow::new("parent", "父流程");
        parent.add_node(Node::new(
            "call",
            "调子流程",
            NodeKind::SubFlow {
                flow_id: "sub".into(),
            },
        ));

        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            sub_flows: vec![sub],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&parent);

        assert_eq!(report.status, RunStatus::Completed);
        assert_eq!(report.variables.get("x"), None);
        assert!(report
            .steps
            .last()
            .unwrap()
            .message
            .contains("将调用子流程"));
    }

    /// 循环 5 轮，第一轮就 break：循环体只该跑一次，流程继续走循环节点的出边。
    #[test]
    fn break_leaves_the_innermost_loop() {
        let mut f = Flow::new("b", "跳出");
        f.add_node(Node::new(
            "lp",
            "循环 5 轮",
            NodeKind::Loop {
                count: Some(5),
                over: None,
                body_entry: "brk".into(),
            },
        ));
        f.add_node(Node::new("brk", "跳出", NodeKind::Break));
        f.add_node(Node::new(
            "after",
            "收尾",
            NodeKind::SetVar {
                name: "done".into(),
                value: Value::Bool(true),
            },
        ));
        f.connect(Edge::new("lp", "after"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);

        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.steps.iter().filter(|s| s.node_id == "brk").count(),
            1,
            "跳出后不该再跑第二轮"
        );
        // 跳出之后照常走循环节点的出边
        assert_eq!(report.variables.get("done"), Some(&Value::Bool(true)));
    }

    /// continue 跳过本轮剩下的节点：3 轮里 tail 一次都不该跑。
    #[test]
    fn continue_skips_to_the_next_round() {
        let mut f = Flow::new("c", "下一轮");
        f.add_node(Node::new(
            "lp",
            "循环 3 轮",
            NodeKind::Loop {
                count: Some(3),
                over: None,
                body_entry: "head".into(),
            },
        ));
        f.add_node(Node::new(
            "head",
            "开头",
            NodeKind::SetVar {
                name: "h".into(),
                value: Value::Int(1),
            },
        ));
        f.add_node(Node::new("cont", "下一轮", NodeKind::Continue));
        f.add_node(Node::new(
            "tail",
            "这行不该被执行",
            NodeKind::SetVar {
                name: "tail".into(),
                value: Value::Int(1),
            },
        ));
        f.connect(Edge::new("head", "cont"));
        f.connect(Edge::new("cont", "tail"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);

        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.steps.iter().filter(|s| s.node_id == "head").count(),
            3
        );
        assert_eq!(
            report.steps.iter().filter(|s| s.node_id == "tail").count(),
            0
        );
        assert_eq!(report.variables.get("tail"), None);
    }

    #[test]
    fn break_outside_a_loop_is_rejected_with_a_clear_message() {
        let mut f = Flow::new("x", "没有循环");
        f.add_node(Node::new("brk", "跳出", NodeKind::Break));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);

        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("循环体"), "{err}");
    }

    #[test]
    fn key_node_sends_strokes_to_mock() {
        let mut f = Flow::new("k", "按键");
        f.add_node(Node::new("k1", "回车", NodeKind::Key {
            combo: "return".into(),
            count: 1,
        }));
        f.add_node(Node::new("k2", "保存", NodeKind::Key {
            combo: "cmd+s".into(),
            count: 1,
        }));
        f.add_node(Node::new("k3", "下移三项", NodeKind::Key {
            combo: "down".into(),
            count: 3,
        }));
        f.connect(Edge::new("k1", "k2"));
        f.connect(Edge::new("k2", "k3"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        let keys = ax.keys.lock().unwrap();
        assert_eq!(keys.len(), 3, "count=3 应该发 3 次而不是 1 次");
        assert_eq!(keys[0], crate::keys::KeyStroke { keycode: 36, flags: 0 });
        assert_eq!(keys[1].flags, crate::keys::FLAG_CMD);
        assert_eq!(keys[2].keycode, 125); // down
    }

    #[test]
    fn key_node_rejects_bad_combo_with_clear_error() {
        let mut f = Flow::new("k", "按键");
        f.add_node(Node::new("k1", "坏按键", NodeKind::Key {
            combo: "super+meta+x".into(),
            count: 1,
        }));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(
            report.error.as_deref().unwrap_or_default().contains("无法识别"),
            "错误要能看懂：{:?}",
            report.error
        );
        assert!(ax.keys.lock().unwrap().is_empty());
    }

    #[test]
    fn condition_routes_to_true_branch() {
        let mut f = Flow::new("c", "条件");
        f.add_node(Node::new("s", "设置", NodeKind::SetVar {
            name: "n".into(),
            value: Value::Int(5),
        }));
        f.add_node(Node::new("cond", "判断", NodeKind::Condition {
            left: "$n".into(),
            op: CompareOp::Gt,
            right: "3".into(),
            expr: None,
        }));
        f.add_node(Node::new("yes", "是", NodeKind::SetVar {
            name: "path".into(),
            value: Value::from("yes"),
        }));
        f.add_node(Node::new("no", "否", NodeKind::SetVar {
            name: "path".into(),
            value: Value::from("no"),
        }));
        f.connect(Edge::new("s", "cond"));
        f.connect(Edge::labeled("cond", "yes", "true"));
        f.connect(Edge::labeled("cond", "no", "false"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert_eq!(report.variables.get("path"), Some(&Value::from("yes")));
    }

    #[test]
    fn loop_over_table_runs_body_once_per_row() {
        let mut t = DataTable::with_headers(&["name"]);
        t.push_row(vec![Value::from("甲")]);
        t.push_row(vec![Value::from("乙")]);
        t.push_row(vec![Value::from("丙")]);

        let mut f = Flow::new("l", "循环");
        f.add_node(Node::new(
            "init",
            "表格",
            NodeKind::SetVar {
                name: "rows".into(),
                value: Value::Table(t),
            },
        ));
        f.add_node(Node::new(
            "loop",
            "遍历",
            NodeKind::Loop {
                count: None,
                over: Some("$rows".into()),
                body_entry: "body".into(),
            },
        ));
        f.add_node(Node::new(
            "body",
            "记录当前行",
            NodeKind::Compute {
                name: "last".into(),
                expr: "$row.name".into(),
            },
        ));
        f.add_node(Node::new(
            "done",
            "结束",
            NodeKind::SetVar {
                name: "finished".into(),
                value: Value::Bool(true),
            },
        ));
        f.connect(Edge::new("init", "loop"));
        f.connect(Edge::labeled("loop", "body", "body"));
        f.connect(Edge::new("loop", "done"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        // 循环体跑了 3 次，$row 指向最后一行
        assert_eq!(report.variables.get("last"), Some(&Value::from("丙")));
        assert_eq!(report.variables.get("finished"), Some(&Value::Bool(true)));
        let body_steps = report.steps.iter().filter(|s| s.node_id == "body").count();
        assert_eq!(body_steps, 3);
    }

    #[test]
    fn loop_with_count_exits_to_next_edge() {
        let mut f = Flow::new("l2", "循环");
        f.add_node(Node::new(
            "loop",
            "重复",
            NodeKind::Loop {
                count: Some(2),
                over: None,
                body_entry: "body".into(),
            },
        ));
        f.add_node(Node::new(
            "body",
            "累加",
            NodeKind::Compute {
                name: "n".into(),
                expr: "$n + 1".into(),
            },
        ));
        f.connect(Edge::labeled("loop", "body", "body"));

        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("n".to_string(), Value::Int(0));
        let report = Engine::new(&ax, RunOptions::default())
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("n"), Some(&Value::Int(2)));
    }

    #[test]
    fn human_node_pauses() {
        let mut f = Flow::new("h", "人工");
        f.add_node(Node::new("h1", "等验证码", NodeKind::Human {
            message: "请输入验证码".into(),
            timeout_ms: None,
        }));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Paused);
    }

    #[test]
    fn expression_concat_and_sum() {
        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("a".to_string(), Value::Int(2));
        vars.insert("b".to_string(), Value::from("x"));
        let e = Engine::new(&ax, RunOptions::default()).with_vars(vars);
        assert_eq!(e.eval_expr("$a + 3").unwrap(), Value::Int(5));
        assert_eq!(e.eval_expr("$b + \"y\"").unwrap(), Value::from("xy"));
    }

    #[test]
    fn render_template_accepts_both_syntaxes_and_keeps_unknown() {
        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("Result".to_string(), Value::from("搜索到的内容"));
        vars.insert("count".to_string(), Value::Int(3));
        let e = Engine::new(&ax, RunOptions::default()).with_vars(vars);

        // 用户真会这么写：变量夹在句子里。以前 `resolve_text` 只认整串是变量名，
        // 于是这行原样发给模型——模型自然回答"你没给我内容"。
        assert_eq!(
            e.render_template("${Result} 请你根据以上内容回答"),
            "搜索到的内容 请你根据以上内容回答"
        );
        // 裸写法同样认
        assert_eq!(
            e.render_template("$Result 总结一下"),
            "搜索到的内容 总结一下"
        );
        assert_eq!(e.render_template("共 $count 条"), "共 3 条");
        // 取不到的原样保留：不能把用户写的 `$abc` 或金额 `$100` 吃掉
        assert_eq!(
            e.render_template("${nope} 和 $missing"),
            "${nope} 和 $missing"
        );
        assert_eq!(e.render_template("价格 $100"), "价格 $100");
        // 变量名大小写敏感：`$result` 查不到 `Result`，保持原样
        assert_eq!(e.render_template("$result 你好"), "$result 你好");
    }

    #[test]
    fn prompt_render_expands_knowledge_base_hits() {
        let ax = MockAx::new();
        // 与 vector_store 检索写进 into 变量的形状一致：[{text, score}, ...]
        let mut hit1 = BTreeMap::new();
        hit1.insert("text".to_string(), Value::from("退款政策：7 天内可退"));
        hit1.insert("score".to_string(), Value::Float(0.93));
        let mut hit2 = BTreeMap::new();
        hit2.insert("text".to_string(), Value::from("发票：下单后自动开具"));
        hit2.insert("score".to_string(), Value::Float(0.81));

        let mut vars = HashMap::new();
        vars.insert("kb_hits".to_string(), Value::List(vec![Value::Map(hit1), Value::Map(hit2)]));
        let e = Engine::new(&ax, RunOptions::default()).with_vars(vars);

        // 以前 display() 给的是 "[对象],[对象]"，模型等于没拿到知识库内容
        assert_eq!(
            e.render_prompt("根据以下资料回答：\n$kb_hits"),
            "根据以下资料回答：\n退款政策：7 天内可退\n发票：下单后自动开具"
        );
        // 取第一条的正文：知识库结果是数组，下标要能用
        assert_eq!(
            e.render_prompt("$kb_hits.0.text"),
            "退款政策：7 天内可退"
        );
        // 日志侧仍然简短，不受影响
        assert_eq!(e.render_template("$kb_hits"), "[对象],[对象]");
    }

    #[test]
    fn prompt_render_expands_tables() {
        let ax = MockAx::new();
        let mut t = crate::value::DataTable::with_headers(&["姓名", "金额"]);
        t.push_row(vec![Value::from("张三"), Value::Int(120)]);
        t.push_row(vec![Value::from("李四"), Value::Int(80)]);
        let mut vars = HashMap::new();
        vars.insert("rows".to_string(), Value::Table(t));
        let e = Engine::new(&ax, RunOptions::default()).with_vars(vars);

        // 表格要给模型看每一行，而不是 "[表格 2 行]"
        assert_eq!(
            e.render_prompt("报表：\n$rows"),
            "报表：\n姓名 | 金额\n张三 | 120\n李四 | 80"
        );
    }

    #[test]
    fn knowledge_base_without_embedding_model_falls_back_to_keywords() {
        // 没配 API Key = 向量接口必然不可用（和"服务商不提供 /embeddings"同一条路）。
        // 这里验证模板那种「入库 → 检索」的跑法不会在第二个节点就断。
        let dir = std::env::temp_dir().join(format!(
            "macrpa-kb-engine-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut f = Flow::new("kb", "知识库问答");
        f.add_node(Node::new(
            "seed",
            "资料入库",
            NodeKind::VectorStore {
                mode: "write".into(),
                kb: "手册".into(),
                text: "退款政策：7 天内无理由退款\n配送：工作日 48 小时内发出".into(),
                into: None,
                top_k: 4,
            },
        ));
        f.add_node(Node::new(
            "find",
            "按问题检索",
            NodeKind::VectorStore {
                mode: "query".into(),
                kb: "手册".into(),
                text: "退款".into(),
                into: Some("kb_hits".into()),
                top_k: 2,
            },
        ));
        f.connect(Edge::new("seed", "find"));

        let opts = RunOptions {
            vector_dir: Some(dir.clone()),
            // ai_embed 的 Key 留空 → embed() 直接报错 → 走关键词兜底
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        // 检索结果仍然写进 $kb_hits，AI 节点照样能 $kb_hits 取正文
        let hits = report.variables.get("kb_hits").expect("没写入 kb_hits");
        let Value::List(rows) = hits else {
            panic!("kb_hits 应该是数组，实际 {hits:?}");
        };
        assert!(!rows.is_empty());
        let first = rows[0].get_path("text").unwrap().display();
        assert!(first.contains("退款"), "首选命中应包含「退款」：{first}");

        let seed_step = report.steps.iter().find(|s| s.node_id == "seed").unwrap();
        assert!(seed_step.message.contains("关键词"), "{}", seed_step.message);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn expression_engine_reaches_functions_and_condition() {
        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("金额".to_string(), Value::Int(1200));
        vars.insert("状态".to_string(), Value::from("待付"));
        let e = Engine::new(&ax, RunOptions::default()).with_vars(vars);

        // 函数库在引擎里可用（这条同时也是 compute 节点的行为）
        assert_eq!(
            e.eval_expr("upper(substr($状态, 0, 1))").unwrap(),
            Value::from("待")
        );
        // 条件表达式：AND 组合，一条顶两条老式 condition
        assert!(e.eval_cond("$金额 > 1000 and $状态 != \"已付\"").unwrap());
        assert!(!e.eval_cond("$金额 > 1000 and $状态 == \"已付\"").unwrap());
        // 报错要带上出处，用户才知道是哪个节点写错了
        let err = e.eval_expr("unknown_fn(1)").unwrap_err();
        assert!(err.to_string().contains("unknown_fn"), "{err}");
    }

    #[test]
    fn max_steps_guard() {
        let mut f = Flow::new("loop", "自环");
        f.add_node(Node::new("a", "a", NodeKind::SetVar {
            name: "x".into(),
            value: Value::Int(1),
        }));
        f.connect(Edge::new("a", "a"));
        let ax = MockAx::new();
        let opts = RunOptions {
            max_steps: 5,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("最大步数"));
    }

    // ------------------------------------------------------------ 打开 App

    #[test]
    fn open_app_records_pid_into_variable() {
        let mut f = Flow::new("o", "打开");
        f.add_node(Node::new(
            "open",
            "打开访达",
            NodeKind::OpenApp {
                bundle_id: "com.apple.finder".into(),
                path: None,
                wait_ms: 3000,
                wait_window_secs: 0,
                into: Some("app_pid".into()),
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("app_pid"), Some(&Value::Int(4242)));
        assert_eq!(
            ax.opened.lock().unwrap().as_slice(),
            &[("com.apple.finder".to_string(), 3000u64)]
        );
    }

    #[test]
    fn open_app_dry_run_does_not_launch() {
        let mut f = Flow::new("o", "打开");
        f.add_node(Node::new(
            "open",
            "打开访达",
            NodeKind::OpenApp {
                bundle_id: "com.apple.finder".into(),
                path: None,
                wait_ms: 3000,
                wait_window_secs: 0,
                into: None,
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert!(ax.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn open_app_rejects_empty_bundle_id() {
        let mut f = Flow::new("o", "打开");
        f.add_node(Node::new(
            "open",
            "打开",
            NodeKind::OpenApp {
                bundle_id: "   ".into(),
                path: None,
                wait_ms: 0,
                wait_window_secs: 0,
                into: None,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("没有指定"));
    }

    #[test]
    fn target_resolves_by_bundle_id_when_pid_is_missing() {
        let mut f = click_flow();
        // 把 pid 换成 bundle id：模拟"录好的流程换台机器/应用重启"
        if let NodeKind::Click { target, .. } = &mut f.nodes[0].kind {
            target.app = Some(crate::flow::AppRef {
                pid: None,
                bundle_id: Some("com.apple.Safari".into()),
                name: Some("Safari".into()),
            });
        }
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(ax.clicks.lock().unwrap().len(), 1);
    }

    #[test]
    fn target_without_pid_or_bundle_is_rejected() {
        let mut f = click_flow();
        if let NodeKind::Click { target, .. } = &mut f.nodes[0].kind {
            target.app = Some(crate::flow::AppRef::default());
        }
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
    }

    // ------------------------------------------------------------ 选择器自愈

    /// 候选标题带了个多余空格（界面改版常见），原匹配必然失配
    fn drifted_flow() -> Flow {
        let mut f = Flow::new("d", "自愈");
        let sel = crate::selector::Selector {
            candidates: vec![crate::selector::SelectorCandidate {
                kind: crate::selector::CandidateKind::RoleAndTitle,
                role: Some("AXButton".into()),
                subrole: None,
                title: Some("登录 ".into()),
                description: None,
                identifier: None,
                path: vec![],
                geometry: None,
                weight: 1.0,
            }],
            min_score: 0.75,
            min_margin: 0.15,
        };
        f.add_node(Node::new(
            "click",
            "点击登录",
            NodeKind::Click {
                target: Target {
                    description: "登录按钮".into(),
                    app: Some(crate::flow::AppRef {
                        pid: Some(1),
                        ..Default::default()
                    }),
                    selector: sel,
                },
                point: None,
                button: MouseButton::Left,
                count: 1,
            },
        ));
        f
    }

    #[test]
    fn missing_selector_is_healed_and_logged() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&drifted_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(ax.clicks.lock().unwrap().len(), 1);
        assert!(
            report.steps[0].message.contains("选择器自愈"),
            "日志里要能看见自愈：{}",
            report.steps[0].message
        );
    }

    // ------------------------------------------------------------ 找不到时的诊断

    /// 造一条"点某个角色+标题"的流程，用来验证找不到时的报错文案。
    fn flow_targeting(role: &str, title: &str) -> Flow {
        let mut f = Flow::new("d", "诊断");
        let sel = crate::selector::Selector {
            candidates: vec![crate::selector::SelectorCandidate {
                kind: crate::selector::CandidateKind::RoleAndTitle,
                role: Some(role.into()),
                subrole: None,
                title: Some(title.into()),
                description: None,
                identifier: None,
                path: vec![],
                geometry: None,
                weight: 1.0,
            }],
            min_score: 0.75,
            min_margin: 0.15,
        };
        f.add_node(Node::new(
            "click",
            "点它",
            NodeKind::Click {
                target: Target {
                    description: "搜索框".into(),
                    app: Some(crate::flow::AppRef {
                        pid: Some(1),
                        ..Default::default()
                    }),
                    selector: sel,
                },
                point: None,
                button: MouseButton::Left,
                count: 1,
            },
        ));
        f
    }

    #[test]
    fn not_found_error_explains_missing_role() {
        // 树里只有 AXWindow + AXButton，找 AXTextField 必然失败，
        // 且自愈的四条规则都救不了（没有同 role 元素）。
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&flow_targeting("AXTextField", "搜索"));
        assert_eq!(report.status, RunStatus::Failed);
        let msg = report.error.unwrap_or_default();
        assert!(msg.contains("搜索框"), "要保留用户可读的元素名：{msg}");
        assert!(msg.contains("没有 role=AXTextField"), "要说明是哪个 role 缺失：{msg}");
        assert!(msg.contains("共 1 个"), "要报出窗口里实际有多少元素：{msg}");
    }

    #[test]
    fn not_found_error_explains_empty_window() {
        // 空树 = 窗口还没画出来，这是最常见的一种"找不到"。
        let ax = MockAx {
            tree: ElementSnapshot {
                handle: ElementHandle(1),
                role: "AXWindow".into(),
                subrole: None,
                title: Some("主窗口".into()),
                description: None,
                identifier: None,
                value: None,
                enabled: true,
                position: None,
                size: None,
                actions: vec![],
                path: vec![],
                children: vec![],
            },
            clicks: Mutex::new(vec![]),
            point_clicks: Mutex::new(vec![]),
            button_clicks: Mutex::new(vec![]),
            moves: Mutex::new(vec![]),
            drags: Mutex::new(vec![]),
            keys: Mutex::new(vec![]),
            opened: Mutex::new(vec![]),
            window_ops: Mutex::new(vec![]),
            set_values: Mutex::new(vec![]),
        };
        let report = Engine::new(&ax, RunOptions::default()).run(&flow_targeting("AXButton", "登录"));
        assert_eq!(report.status, RunStatus::Failed);
        let msg = report.error.unwrap_or_default();
        assert!(msg.contains("没有任何可访问元素"), "{msg}");
        assert!(msg.contains("等待元素"), "要给出下一步动作：{msg}");
    }

    // ------------------------------------------------------------ 从任意节点起跑

    /// a → b → c 三个赋值节点：a 产 x，b 用 x 产 y，c 用 y 产 z。
    fn chain_flow() -> Flow {
        let mut f = Flow::new("s", "起跑");
        f.add_node(Node::new(
            "a",
            "第一步",
            NodeKind::SetVar {
                name: "x".into(),
                value: Value::Str("1".into()),
            },
        ));
        f.add_node(Node::new(
            "b",
            "第二步",
            NodeKind::SetVar {
                name: "y".into(),
                value: Value::Str("$x".into()),
            },
        ));
        f.add_node(Node::new(
            "c",
            "第三步",
            NodeKind::SetVar {
                name: "z".into(),
                value: Value::Str("$y".into()),
            },
        ));
        f.edges.push(crate::flow::Edge::new("a", "b"));
        f.edges.push(crate::flow::Edge::new("b", "c"));
        f
    }

    #[test]
    fn start_from_skips_upstream_nodes() {
        let ax = MockAx::new();
        let opts = RunOptions {
            start_from: Some("b".into()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&chain_flow());
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        // 第一步（a）不该出现；日志里只有 preflight + b + c
        let labels: Vec<&str> = report.steps.iter().map(|s| s.label.as_str()).collect();
        assert!(!labels.contains(&"第一步"), "上游节点不该执行：{labels:?}");
        assert!(labels.contains(&"第二步") && labels.contains(&"第三步"), "{labels:?}");

        // 跳过的代价要说清楚：$x 由 a 产生，本次拿不到
        assert_eq!(report.steps[0].status, StepStatus::Skipped);
        assert!(
            report.steps[0].message.contains("跳过上游 1 个节点"),
            "{}",
            report.steps[0].message
        );
        assert!(
            report.steps[0].message.contains("$x"),
            "要指明缺哪个变量：{}",
            report.steps[0].message
        );
    }

    #[test]
    fn start_from_entry_behaves_like_full_run() {
        let ax = MockAx::new();
        let opts = RunOptions {
            start_from: Some("a".into()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&chain_flow());
        assert_eq!(report.status, RunStatus::Completed);
        assert!(!report.steps[0].message.contains("取不到"), "从入口起跑不该缺变量");
        // 三个节点都该跑到（SetVar 原样存值，不做插值——插值是 Compute 的事）
        for name in ["x", "y", "z"] {
            assert!(report.variables.contains_key(name), "缺少变量 {name}");
        }
    }

    #[test]
    fn start_from_unknown_node_fails_before_running_anything() {
        let ax = MockAx::new();
        let opts = RunOptions {
            start_from: Some("nope".into()),
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&chain_flow());
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("起跑节点"), "{err}");
        assert!(err.contains("nope"), "{err}");
        // 只该有那条失败日志，没有任何节点被执行
        assert_eq!(report.steps.len(), 1);
    }

    #[test]
    fn var_refs_handles_dots_and_chinese() {
        assert_eq!(var_refs("$row.姓名"), vec!["row".to_string()]);
        assert_eq!(var_refs("$rows"), vec!["rows".to_string()]);
        assert_eq!(var_refs("前缀 $a 和 $b_x"), vec!["a".to_string(), "b_x".to_string()]);
        assert_eq!(var_refs("$金额"), vec!["金额".to_string()]);
        assert!(var_refs("没有变量").is_empty());
        assert!(var_refs("单独的 $ 不算").is_empty());
    }

    // ------------------------------------------------------------ AI

    fn ai_flow(json: bool) -> Flow {
        let mut f = Flow::new("ai", "AI 流程");
        f.add_node(Node::new(
            "sum",
            "总结",
            NodeKind::Ai {
                system: Some("你是一个摘要助手".into()),
                prompt: "总结下面这段话".into(),
                input: Some("$text".into()),
                into: "out".into(),
                json,
                model: None,
                temperature: None,
                max_tokens: None,
                extra: None,
            },
        ));
        f
    }

    #[test]
    fn ai_dry_run_reports_without_spending_tokens() {
        // 演练如果真发请求，用户每点一次"演练"就烧一次钱——必须挡住
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&ai_flow(false));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps[0]);
        assert!(report.steps[0].message.contains("$out"));
    }

    #[test]
    fn ai_prompt_renders_inline_variables_and_warns_on_typos() {
        // 用户真实写法：变量夹在句子里。走 resolve_text 的话这行会原样发给模型，
        // 模型只会回答"你没给我内容"——所以这里用演练模式核对字数：
        // 替换成功是 4 字（"ABC!"），原样保留会是 9 字（"${Result}!"）。
        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("Result".to_string(), Value::from("ABC"));

        let mk = |prompt: &str| {
            let mut f = Flow::new("ai", "AI 流程");
            f.add_node(Node::new(
                "a",
                "AI",
                NodeKind::Ai {
                    system: None,
                    prompt: prompt.into(),
                    input: None,
                    into: "out".into(),
                    json: false,
                    model: None,
                    temperature: None,
                    max_tokens: None,
                    extra: None,
                },
            ));
            f
        };

        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let e = Engine::new(&ax, opts).with_vars(vars);
        let report = e.run(&mk("${Result}!"));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(
            report.steps[0].message.contains("4 字"),
            "花括号变量没被替换：{:?}",
            report.steps[0]
        );

        // 大小写写错不该静默：变量名原样保留，但日志要点名
        let ax = MockAx::new();
        let mut vars = HashMap::new();
        vars.insert("Result".to_string(), Value::from("ABC"));
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let e = Engine::new(&ax, opts).with_vars(vars);
        let report = e.run(&mk("$result 你好"));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(
            report.steps[0].message.contains("result") && report.steps[0].message.contains("不存在"),
            "拼错的变量名没有提示：{:?}",
            report.steps[0]
        );
    }

    fn image_flow(prompt: &str, into: &str) -> Flow {
        let mut f = Flow::new("img", "生图流程");
        f.add_node(Node::new(
            "draw",
            "生成",
            NodeKind::AiImage {
                prompt: prompt.into(),
                model: None,
                size: None,
                into: into.into(),
                extra: None,
            },
        ));
        f
    }

    #[test]
    fn ai_image_dry_run_does_not_call_api_or_write_files() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&image_flow("一只猫", "/tmp/macrpa-e2e-绝不存在/cat.png"));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps[0]);
        assert!(
            !std::path::Path::new("/tmp/macrpa-e2e-绝不存在").exists(),
            "演练不该创建目录"
        );
    }

    #[test]
    fn ai_image_requires_prompt_and_path() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&image_flow("  ", "/tmp/x.png"));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("画面描述"));

        let report = Engine::new(&ax, RunOptions::default()).run(&image_flow("一只猫", "  "));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("保存路径"));
    }

    fn video_flow(prompt: &str, into: &str) -> Flow {
        let mut f = Flow::new("v", "文生视频");
        f.add_node(Node::new(
            "v1",
            "生成",
            NodeKind::AiVideo {
                prompt: prompt.into(),
                model: None,
                duration: Some(5),
                size: None,
                poll_secs: 0,
                into: into.into(),
                extra: None,
            },
        ));
        f
    }

    #[test]
    fn ai_video_dry_run_does_not_call_api_or_write_files() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&video_flow(
            "海浪拍岸",
            "/tmp/macrpa-e2e-绝不存在/clip.mp4",
        ));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps[0]);
        assert!(report.steps[0].message.contains("5 秒"), "演练要报时长：{:?}", report.steps[0]);
        assert!(
            !std::path::Path::new("/tmp/macrpa-e2e-绝不存在").exists(),
            "演练不该创建目录"
        );
    }

    #[test]
    fn ai_video_requires_prompt_and_path() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&video_flow("  ", "/tmp/v.mp4"));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("画面描述"));

        let report = Engine::new(&ax, RunOptions::default()).run(&video_flow("海浪", "  "));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("保存路径"));
    }

    #[test]
    fn http_save_to_writes_bytes_to_file() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let payload = vec![0x89u8, b'M', b'R', b'P', 0xFF, 0x01];
        let expected = payload.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(&payload).unwrap();
        });

        let dir = std::env::temp_dir().join(format!("macrpa-http-save-{}", std::process::id()));
        let path = dir.join("sub/.bin");
        let mut f = Flow::new("hs", "HTTP 下载");
        f.add_node(Node::new(
            "dl",
            "下载",
            NodeKind::Http {
                method: "GET".into(),
                url: format!("http://127.0.0.1:{port}/file"),
                body: None,
                headers: vec![],
                into: "file".into(),
                timeout_secs: 5,
                save_to: Some(path.to_string_lossy().to_string()),
                mode: "request".into(),
                max_events: 20,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(std::fs::read(&path).unwrap(), expected, "字节必须原样落盘");
        assert_eq!(
            report.variables.get("file").and_then(|v| v.as_str()),
            path.to_str(),
            "变量里存的是路径"
        );
        server.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------ 浏览器

    /// 假 CDP 传输层：按顺序回放响应。
    ///
    /// 回放的是**完整响应 JSON**（带 result 包装），和真实传输层返回的形状一致，
    /// 所以引擎侧的解析逻辑（含异常、缺字段）都能被测到。
    struct FakeCdp {
        replies: std::sync::Mutex<std::collections::VecDeque<String>>,
        events: std::sync::Mutex<Vec<String>>,
    }

    impl FakeCdp {
        fn new(replies: &[&str]) -> Self {
            Self {
                replies: std::sync::Mutex::new(
                    replies.iter().map(|s| s.to_string()).collect(),
                ),
                events: std::sync::Mutex::new(Vec::new()),
            }
        }

        /// 预置 CDP 事件（网络抓包测试用）
        fn with_events(replies: &[&str], events: &[&str]) -> Self {
            let me = Self::new(replies);
            *me.events.lock().unwrap() = events.iter().map(|s| s.to_string()).collect();
            me
        }
    }

    impl crate::ports::CdpTransport for FakeCdp {
        fn call(&mut self, _method: &str, _params: &str) -> CoreResult<String> {
            let mut q = self.replies.lock().unwrap();
            Ok(q.pop_front().unwrap_or_else(|| r#"{"result":{}}"#.into()))
        }

        fn take_events(&mut self) -> Vec<String> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    fn browser_flow(kind: NodeKind) -> Flow {
        let mut f = Flow::new("web", "网页流程");
        f.add_node(Node::new("b1", "浏览器节点", kind));
        f
    }

    fn engine_with_cdp<'a>(ax: &'a MockAx, replies: &'a [&'a str]) -> Engine<'a> {
        let mut eng = Engine::new(ax, RunOptions::default());
        eng.browser = Some(crate::browser::BrowserSession::with_transport(Box::new(
            FakeCdp::new(replies),
        )));
        eng
    }

    // ------------------------------------------------------------ 采集

    #[test]
    fn browser_key_focuses_types_and_presses() {
        let ax = MockAx::new();
        // 聚焦是一次 eval；之后的按键走 Input.dispatchKeyEvent，用默认空结果即可
        let eng = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"undefined"}}}"#],
        );
        let f = browser_flow(NodeKind::BrowserKey {
            combo: "Enter".into(),
            selector: Some("#q".into()),
            text: "ab".into(),
            delay_ms: 0,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let msg = &report.steps[0].message;
        assert!(msg.contains("逐字输入 2 字"), "{msg}");
        assert!(msg.contains("已按 Enter"), "{msg}");
    }

    #[test]
    fn browser_key_requires_a_key_or_text() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[]);
        let f = browser_flow(NodeKind::BrowserKey {
            combo: String::new(),
            selector: None,
            text: String::new(),
            delay_ms: 0,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("至少要填"), "{:?}", report.steps);
    }

    #[test]
    fn browser_assert_passes_when_text_matches() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"string","value":"欢迎回来"}}}"#],
        );
        let f = browser_flow(NodeKind::BrowserAssert {
            kind: "text".into(),
            selector: "#hi".into(),
            attr: String::new(),
            expect: "欢迎回来".into(),
            js: String::new(),
            contains: false,
            screenshot: None,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("断言通过"), "{:?}", report.steps);
    }

    #[test]
    fn browser_assert_failure_names_expect_and_actual() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"string","value":"访客"}}}"#],
        );
        let f = browser_flow(NodeKind::BrowserAssert {
            kind: "text".into(),
            selector: "#hi".into(),
            attr: String::new(),
            expect: "欢迎回来".into(),
            js: String::new(),
            contains: false,
            screenshot: None,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        // 两个值都要出现，否则用户不知道该改页面还是改期望
        assert!(err.contains("欢迎回来"), "{err}");
        assert!(err.contains("访客"), "{err}");
        assert!(err.contains("#hi"), "{err}");
    }

    #[test]
    fn browser_assert_count_compares_numbers_as_text() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"number","value":3}}}"#],
        );
        let f = browser_flow(NodeKind::BrowserAssert {
            kind: "count".into(),
            selector: "li".into(),
            attr: String::new(),
            expect: "3".into(),
            js: String::new(),
            contains: false,
            screenshot: None,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("= 3"), "{:?}", report.steps);
    }

    #[test]
    fn browser_extract_pages_dedupes_and_reports_stop() {
        let ax = MockAx::new();
        // 第 1 页 → 取变化前基准 → 点击下一页 → 取变化后基准 → 第 2 页
        let replies = [
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题"],"rows":[["A"],["B"]]}}}}"#,
            r#"{"result":{"result":{"type":"string","value":"A"}}}"#,
            // 点击本身也是一次 eval，`click()` 没有返回值
            r#"{"result":{"result":{"type":"undefined"}}}"#,
            r#"{"result":{"result":{"type":"string","value":"C"}}}"#,
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题"],"rows":[["B"],["C"]]}}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserExtract {
            row: ".item".into(),
            columns: "标题".into(),
            into: "rows".into(),
            limit: 0,
            next: ".next".into(),
            max_pages: 2,
            dedupe: true,
            append: false,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        match report.variables.get("rows") {
            Some(Value::Table(t)) => {
                // A、B 来自第 1 页；第 2 页的 B 被去重，只加 C
                assert_eq!(t.len(), 3, "{t:?}");
                assert_eq!(t.get_by_name(2, "标题"), Some(&Value::from("C")));
            }
            other => panic!("期望表格，拿到 {other:?}"),
        }
        let msg = &report.steps[0].message;
        assert!(msg.contains("2 页"), "{msg}");
        assert!(msg.contains("去重 1 行"), "{msg}");
    }

    #[test]
    fn browser_extract_stops_when_next_page_does_not_change() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题"],"rows":[["A"]]}}}}"#,
            r#"{"result":{"result":{"type":"string","value":"A"}}}"#,
            r#"{"result":{"result":{"type":"undefined"}}}"#,
            // 点完还是 A：判定没翻页，不再抽第 2 页
            r#"{"result":{"result":{"type":"string","value":"A"}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserExtract {
            row: ".item".into(),
            columns: "标题".into(),
            into: "rows".into(),
            limit: 0,
            next: ".next".into(),
            max_pages: 5,
            dedupe: false,
            append: false,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        match report.variables.get("rows") {
            Some(Value::Table(t)) => assert_eq!(t.len(), 1),
            other => panic!("期望表格，拿到 {other:?}"),
        }
        // 提前停下要说清楚为什么，而不是悄悄少抽几页
        assert!(report.steps[0].message.contains("最后一页"), "{:?}", report.steps);
    }

    #[test]
    fn browser_extract_appends_to_existing_table() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题"],"rows":[["旧"],["新"]]}}}}"#,
        ];
        let mut eng = engine_with_cdp(&ax, &replies);
        let mut old = DataTable::new(Vec::new());
        old.columns.push(Column {
            name: "标题".into(),
            kind: crate::value::ColumnKind::Text,
        });
        old.push_row(vec![Value::from("旧")]);
        eng.vars.insert("rows".into(), Value::Table(old));

        let f = browser_flow(NodeKind::BrowserExtract {
            row: ".item".into(),
            columns: "标题".into(),
            into: "rows".into(),
            limit: 0,
            next: String::new(),
            max_pages: 1,
            dedupe: true,
            append: true,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        match report.variables.get("rows") {
            Some(Value::Table(t)) => {
                // 追加 + 去重：老的"旧"保留，新的"旧"不再加，只多一行"新"
                assert_eq!(t.len(), 2, "{t:?}");
            }
            other => panic!("期望表格，拿到 {other:?}"),
        }
    }

    #[test]
    fn browser_assert_failure_takes_screenshot_when_asked() {
        let ax = MockAx::new();
        let dir = std::env::temp_dir().join(format!("macrpa-assert-{}", std::process::id()));
        let shot = dir.join("fail.png");
        let replies = [
            r#"{"result":{"result":{"type":"string","value":"访客"}}}"#,
            r#"{"result":{"data":"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAADklEQVR4nGP4DwUMMAYAj4IP8TylVlEAAAAASUVORK5CYII="}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserAssert {
            kind: "text".into(),
            selector: "#hi".into(),
            attr: String::new(),
            expect: "登录".into(),
            js: String::new(),
            contains: false,
            screenshot: Some(shot.to_string_lossy().into_owned()),
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(shot.exists(), "失败截图应写盘：{}", shot.display());
        assert!(
            report.error.unwrap().contains("现场已截图"),
            "{:?}",
            report.steps
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn browser_visual_writes_baseline_on_first_run() {
        let ax = MockAx::new();
        let dir = std::env::temp_dir().join(format!("macrpa-visual-{}", std::process::id()));
        let baseline = dir.join("home.png");
        let replies = [
            r#"{"result":{"data":"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAADklEQVR4nGP4DwUMMAYAj4IP8TylVlEAAAAASUVORK5CYII="}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserVisual {
            baseline: baseline.to_string_lossy().into_owned(),
            path: String::new(),
            threshold: 0.5,
            into: "diff".into(),
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(baseline.exists());
        assert!(report.steps[0].message.contains("存为基线"), "{:?}", report.steps);
        assert_eq!(report.variables.get("diff"), Some(&Value::Float(0.0)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn browser_visual_fails_over_threshold_and_reports_ratio() {
        let ax = MockAx::new();
        let dir = std::env::temp_dir().join(format!("macrpa-visual2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let baseline = dir.join("home.png");
        // 基线是 4×4 白图，当前截图同尺寸全黑 → 100% 像素变化
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]))
            .save(&baseline)
            .unwrap();
        let black = {
            let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]));
            let mut buf = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                .unwrap();
            use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
            B64.encode(buf)
        };
        let replies = [format!(r#"{{"result":{{"data":"{black}"}}}}"#)];
        let refs: Vec<&str> = replies.iter().map(String::as_str).collect();
        let eng = engine_with_cdp(&ax, &refs);
        let f = browser_flow(NodeKind::BrowserVisual {
            baseline: baseline.to_string_lossy().into_owned(),
            path: dir.join("now.png").to_string_lossy().into_owned(),
            threshold: 0.5,
            into: "diff".into(),
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert_eq!(report.variables.get("diff"), Some(&Value::Float(100.0)));
        assert!(report.error.unwrap().contains("视觉回归失败"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn browser_route_installs_and_clears() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[]);
        let f = browser_flow(NodeKind::BrowserRoute {
            action: "mock".into(),
            pattern: "*/api/user*".into(),
            status: 200,
            body: "{\"code\":0}".into(),
            content_type: "application/json".into(),
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("打桩"), "{:?}", report.steps);

        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[]);
        let f = browser_flow(NodeKind::BrowserRoute {
            action: "clear".into(),
            pattern: String::new(),
            status: 200,
            body: String::new(),
            content_type: String::new(),
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("撤掉"), "{:?}", report.steps);
    }

    fn engine_with_events<'a>(
        ax: &'a MockAx,
        replies: &'a [&'a str],
        events: &'a [&'a str],
    ) -> Engine<'a> {
        let mut eng = Engine::new(ax, RunOptions::default());
        eng.browser = Some(crate::browser::BrowserSession::with_transport(Box::new(
            FakeCdp::with_events(replies, events),
        )));
        eng
    }

    #[test]
    fn browser_extract_turns_dom_into_table() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题","链接"],"rows":[["A","/a"],["B","/b"]]}}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserExtract {
            row: ".item".into(),
            columns: "标题: .t\n链接: a @href".into(),
            into: "rows".into(),
            limit: 0,
            next: String::new(),
            max_pages: 1,
            dedupe: false,
            append: false,
        });
        let report = eng.run(&f);
        assert!(report.status == RunStatus::Completed, "{:?}", report.steps);
        match report.variables.get("rows") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 2);
                assert_eq!(t.columns.len(), 2);
                // 列名来自规则而不是页面，用户改了规则表头就跟着变
                assert_eq!(t.columns[1].name, "链接");
                assert_eq!(t.get_by_name(1, "标题"), Some(&Value::from("B")));
            }
            other => panic!("期望表格，拿到 {other:?}"),
        }
    }

    #[test]
    fn browser_extract_reports_zero_rows_instead_of_failing() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"object","value":{"headers":["标题"],"rows":[]}}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserExtract {
            row: ".nope".into(),
            columns: "标题: .t".into(),
            into: "rows".into(),
            limit: 0,
            next: String::new(),
            max_pages: 1,
            dedupe: false,
            append: false,
        });
        let report = eng.run(&f);
        // 空结果不算失败（有些页面本来就合法为空），但日志要说清楚
        assert!(report.status == RunStatus::Completed);
        let last = report.steps.last().map(|s| s.message.clone()).unwrap_or_default();
        assert!(last.contains("一行都没抽到"), "{last}");
    }

    #[test]
    fn browser_network_collects_response_and_body() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"number","value":1}}}"#,
            r#"{"result":{"body":"{\"id\":7}","base64Encoded":false}}"#,
        ];
        let events = [
            r#"{"method":"Network.requestWillBeSent","params":{"requestId":"1","request":{"method":"POST"}}}"#,
            r#"{"method":"Network.responseReceived","params":{"requestId":"1","response":{"url":"https://api.test/order","status":200,"mimeType":"application/json"}}}"#,
        ];
        let eng = engine_with_events(&ax, &replies, &events);
        let f = browser_flow(NodeKind::BrowserNetwork {
            action: "read".into(),
            wait_ms: 200,
            into: "net".into(),
            filter: "".into(),
        });
        let report = eng.run(&f);
        assert!(report.status == RunStatus::Completed, "{:?}", report.steps);
        match report.variables.get("net") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 1);
                assert_eq!(t.get_by_name(0, "方法"), Some(&Value::from("POST")));
                assert_eq!(t.get_by_name(0, "状态"), Some(&Value::Int(200)));
                assert!(t
                    .get_by_name(0, "响应")
                    .map(|v| v.display().contains("id"))
                    .unwrap_or(false));
            }
            other => panic!("期望表格，拿到 {other:?}"),
        }
    }

    #[test]
    fn browser_wait_can_time_out_with_actionable_message() {
        let ax = MockAx::new();
        let replies = [
            r#"{"result":{"result":{"type":"string","value":"gone"}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserWait {
            selector: "#panel".into(),
            state: "visible".into(),
            timeout_ms: 100,
            idle_ms: 500,
        });
        let report = eng.run(&f);
        assert!(report.status != RunStatus::Completed);
        let msg = report.steps.last().map(|s| s.message.clone()).unwrap_or_default();
        assert!(msg.contains("#panel") && msg.contains("100 毫秒"), "{msg}");
    }

    #[test]
    fn browser_form_select_reports_why_it_failed() {
        let ax = MockAx::new();
        // 不是 <select>：报错里要带上真实标签名，用户才知道该改用点击节点
        let replies = [
            r#"{"result":{"result":{"type":"string","value":"not-select:INPUT"}}}"#,
        ];
        let eng = engine_with_cdp(&ax, &replies);
        let f = browser_flow(NodeKind::BrowserForm {
            action: "select".into(),
            selector: "#city".into(),
            value: "上海".into(),
        });
        let report = eng.run(&f);
        assert!(report.status != RunStatus::Completed);
        let msg = report.steps.last().map(|s| s.message.clone()).unwrap_or_default();
        assert!(msg.contains("INPUT"), "{msg}");
    }

    #[test]
    fn browser_nodes_without_open_fail_with_hint() {
        // 报错要告诉用户先加什么节点，而不是甩一句"无会话"
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserNavigate {
            url: "https://example.com".into(),
            timeout_ms: 15_000,
        });
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("打开浏览器"));
    }

    #[test]
    fn browser_open_dry_run_does_not_spawn() {
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserOpen {
            browser: Some("chrome".into()),
            headless: true,
            port: 59999,
            profile: None,
            url: None,
            keep_open: false,
            user_agent: None,
            viewport: None,
            locale: None,
            proxy: None,
        });
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps[0]);
        assert!(report.steps[0].message.contains("59999"), "{:?}", report.steps[0]);
    }

    #[test]
    fn browser_open_dry_run_names_safari_instead_of_a_debug_port() {
        // Safari 走的是 safaridriver，没有"调试端口"这回事。
        // 演练消息必须说清楚，否则用户会照着去连一个不存在的 CDP 端口。
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserOpen {
            browser: Some("Safari".into()),
            headless: true,
            port: 59998,
            profile: None,
            url: None,
            keep_open: false,
            user_agent: None,
            viewport: None,
            locale: None,
            proxy: None,
        });
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        let msg = &report.steps[0].message;
        assert!(msg.contains("Safari"), "{msg}");
        assert!(msg.contains("safaridriver"), "{msg}");
        assert!(!msg.contains("无头模式"), "Safari 没有无头模式，不该出现在消息里：{msg}");
    }

    #[test]
    fn browser_tab_dry_run_names_the_target() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        // 按标题匹配：演练里也要说清"要切到哪一个"
        let f = browser_flow(NodeKind::BrowserTab {
            by: "title".into(),
            value: "订单".into(),
        });
        let report = Engine::new(&ax, opts.clone()).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("标题含「订单」"), "{:?}", report.steps[0]);

        // 新建标签页：带上网址
        let f = browser_flow(NodeKind::BrowserTab {
            by: "new".into(),
            value: "https://example.com".into(),
        });
        let report = Engine::new(&ax, opts).run(&f);
        assert!(report.steps[0].message.contains("新建的标签页"), "{:?}", report.steps[0]);
        assert!(report.steps[0].message.contains("example.com"), "{:?}", report.steps[0]);
    }

    #[test]
    fn browser_tab_without_open_fails_with_hint() {
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserTab {
            by: "last".into(),
            value: String::new(),
        });
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("打开浏览器"));
    }

    #[test]
    fn browser_navigate_waits_until_ready_state_complete() {
        let ax = MockAx::new();
        let mut eng = Engine::new(&ax, RunOptions::default());
        eng.browser = Some(crate::browser::BrowserSession::with_transport(Box::new(
            FakeCdp::new(&[
                r#"{"result":{}}"#,
                r#"{"result":{"result":{"type":"string","value":"loading"}}}"#,
                r#"{"result":{"result":{"type":"string","value":"complete"}}}"#,
                r#"{"result":{"result":{"type":"string","value":"示例页面"}}}"#,
            ]),
        )));
        let f = browser_flow(NodeKind::BrowserNavigate {
            url: "https://example.com".into(),
            timeout_ms: 5_000,
        });
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert!(
            report.steps[0].message.contains("示例页面"),
            "{:?}",
            report.steps[0]
        );
    }

    #[test]
    fn browser_eval_stores_structured_value() {
        // returnByValue 的对象要原样进变量，$x.字段 才能取到
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserEval {
            js: "({price: 42, name: 'iPhone'})".into(),
            into: "data".into(),
        });
        let report = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"object","value":{"price":42,"name":"iPhone"}}}}"#],
        )
        .run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        match report.variables.get("data") {
            Some(Value::Map(m)) => {
                assert_eq!(m.get("price"), Some(&Value::Int(42)));
                assert_eq!(m.get("name"), Some(&Value::Str("iPhone".into())));
            }
            other => panic!("data 应该是结构化对象，实际 {other:?}"),
        }
    }

    #[test]
    fn browser_eval_surfaces_js_exception() {
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserEval {
            js: "document.querySelector('#nope').click()".into(),
            into: "x".into(),
        });
        let report = engine_with_cdp(
            &ax,
            &[r#"{"result":{"exceptionDetails":{"exception":{"type":"object","subtype":"error","description":"TypeError: Cannot read properties of null"}}}}"#],
        )
        .run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("TypeError"), "{err}");
        assert!(err.contains("执行 JS"), "{err}");
    }

    #[test]
    fn browser_read_stores_text_into_var() {
        let ax = MockAx::new();
        let f = browser_flow(NodeKind::BrowserRead {
            selector: Some("#main".into()),
            into: "txt".into(),
        });
        let report = engine_with_cdp(
            &ax,
            &[r#"{"result":{"result":{"type":"string","value":"Hello 世界"}}}"#],
        )
        .run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert_eq!(
            report.variables.get("txt"),
            Some(&Value::Str("Hello 世界".into()))
        );
    }

    #[test]
    fn browser_screenshot_writes_png_file() {
        // "png-bytes" 的 base64
        let ax = MockAx::new();
        let dir = std::env::temp_dir().join("macrpa-test-browser-shot");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("shot.png");
        let f = browser_flow(NodeKind::BrowserScreenshot {
            path: path.to_string_lossy().into_owned(),
        });
        let report = engine_with_cdp(&ax, &[r#"{"result":{"data":"cG5nLWJ5dGVz"}}"#]).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        let bytes = std::fs::read(&path).expect("截图文件应已写入");
        assert_eq!(bytes, b"png-bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------ 截图

    /// 假截屏器：记录 region 并落一个假 PNG。
    struct FakeCapturer {
        regions: std::sync::Mutex<Vec<Option<Rect>>>,
    }

    impl crate::ports::ScreenCapturer for FakeCapturer {
        fn capture(&self, path: &std::path::Path, region: Option<Rect>) -> CoreResult<()> {
            self.regions.lock().unwrap().push(region);
            std::fs::write(path, b"fake-png")
                .map_err(|e| CoreError::Other(format!("写文件失败：{e}")))?;
            Ok(())
        }
    }

    #[test]
    fn screenshot_uses_injected_capturer() {
        let ax = MockAx::new();
        let fake = FakeCapturer {
            regions: std::sync::Mutex::new(Vec::new()),
        };
        let mut f = Flow::new("s", "截图流程");
        f.add_node(Node::new(
            "cap",
            "截图",
            NodeKind::Screenshot {
                into: "shot".into(),
                path: None,
                region: Some(Rect::new(0.0, 0.0, 100.0, 50.0)),
                delay_secs: 0,
                display: None,
                cursor: false,
                target: "file".into(),
            },
        ));
        let report = Engine::new(&ax, RunOptions::default())
            .with_capture(&fake)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed);

        let regions = fake.regions.lock().unwrap();
        assert_eq!(regions.len(), 1, "截屏应走注入的实现");
        assert!(regions[0].is_some(), "region 应原样传给截屏实现");

        let path = report.variables.get("shot").and_then(|v| v.as_str()).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"fake-png");
        let _ = std::fs::remove_file(path);
    }

    /// 临时目录 + 自增序号：并行测试用时间戳建目录会撞名。
    fn shot_tmp(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("macrpa-shot-{}-{tag}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// 用户填了路径就存到那儿，父目录顺手建出来（不该要求先手动建）。
    #[test]
    fn screenshot_saves_to_user_chosen_path() {
        let ax = MockAx::new();
        let fake = FakeCapturer {
            regions: std::sync::Mutex::new(Vec::new()),
        };
        let dir = shot_tmp("chosen");
        let want = dir.join("sub").join("报告.png");
        let mut f = Flow::new("s", "截图流程");
        f.add_node(Node::new(
            "cap",
            "截图",
            NodeKind::Screenshot {
                into: "shot".into(),
                path: Some(want.to_string_lossy().to_string()),
                region: None,
                delay_secs: 0,
                display: None,
                cursor: false,
                target: "file".into(),
            },
        ));
        let report = Engine::new(&ax, RunOptions::default())
            .with_capture(&fake)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert_eq!(std::fs::read(&want).unwrap(), b"fake-png", "应存到用户指定的位置");
        let path = report.variables.get("shot").and_then(|v| v.as_str()).unwrap();
        assert_eq!(path, want.to_string_lossy(), "$shot 应就是那个路径");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 没写扩展名时补 `.png`：`screencapture` 靠扩展名决定格式，
    /// 不补会存出一个没有后缀的文件，下游当图片用就麻了。
    #[test]
    fn screenshot_adds_png_extension_when_missing() {
        let ax = MockAx::new();
        let fake = FakeCapturer {
            regions: std::sync::Mutex::new(Vec::new()),
        };
        let dir = shot_tmp("noext");
        let mut f = Flow::new("s", "截图流程");
        f.add_node(Node::new(
            "cap",
            "截图",
            NodeKind::Screenshot {
                into: "shot".into(),
                path: Some(dir.join("无后缀").to_string_lossy().to_string()),
                region: None,
                delay_secs: 0,
                display: None,
                cursor: false,
                target: "file".into(),
            },
        ));
        let report = Engine::new(&ax, RunOptions::default())
            .with_capture(&fake)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let path = report.variables.get("shot").and_then(|v| v.as_str()).unwrap();
        assert!(path.ends_with(".png"), "应补上 .png：{path}");
        assert!(std::path::Path::new(path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 填了一个已存在的目录（手填目录比报错有用）：目录里自动命名。
    #[test]
    fn screenshot_into_existing_dir_gets_generated_name() {
        let ax = MockAx::new();
        let fake = FakeCapturer {
            regions: std::sync::Mutex::new(Vec::new()),
        };
        let dir = shot_tmp("isdir");
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = Flow::new("s", "截图流程");
        f.add_node(Node::new(
            "cap",
            "截图",
            NodeKind::Screenshot {
                into: "shot".into(),
                path: Some(dir.to_string_lossy().to_string()),
                region: None,
                delay_secs: 0,
                display: None,
                cursor: false,
                target: "file".into(),
            },
        ));
        let report = Engine::new(&ax, RunOptions::default())
            .with_capture(&fake)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let path = report.variables.get("shot").and_then(|v| v.as_str()).unwrap();
        let p = std::path::Path::new(path);
        assert_eq!(p.parent().unwrap(), dir.as_path(), "应落在那个目录里：{path}");
        assert!(p.file_name().unwrap().to_string_lossy().starts_with("macrpa-"));
        assert!(p.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn screenshot_dry_run_skips_capture() {        let ax = MockAx::new();
        let fake = FakeCapturer {
            regions: std::sync::Mutex::new(Vec::new()),
        };
        let mut f = Flow::new("s", "截图流程");
        f.add_node(Node::new(
            "cap",
            "截图",
            NodeKind::Screenshot {
                into: "shot".into(),
                path: None,
                region: None,
                delay_secs: 0,
                display: None,
                cursor: false,
                target: "file".into(),
            },
        ));
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() })
            .with_capture(&fake)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps[0]);
        assert!(fake.regions.lock().unwrap().is_empty(), "演练不该真的截屏");
    }

    // ---------------- macOS 原生：快捷指令 / Spotlight / 朗读 ----------------

    #[test]
    fn spotlight_modes_build_expected_expressions() {
        assert_eq!(
            spotlight_expr("name", "报表").unwrap(),
            "kMDItemFSName == \"*报表*\"cd"
        );
        assert_eq!(
            spotlight_expr("content", "季度总结").unwrap(),
            "kMDItemTextContent == \"*季度总结*\"cd"
        );
        assert_eq!(spotlight_expr("tag", "待办").unwrap(), "kMDItemUserTags == \"待办\"");
        // raw 原样透传，方便老用户直接写 Spotlight 语法
        assert_eq!(
            spotlight_expr("raw", "kMDItemKind == \"PDF\"").unwrap(),
            "kMDItemKind == \"PDF\""
        );
        // 引号必须转义，否则用户搜 `"` 会把查询拼断
        assert_eq!(
            spotlight_expr("name", "a\"b").unwrap(),
            "kMDItemFSName == \"*a\\\"b*\"cd"
        );
        assert!(spotlight_expr("folder", "x").is_err(), "未知模式应明确报错");
    }

    #[test]
    fn shortcuts_without_name_fails_fast() {
        let ax = MockAx::new();
        let mut f = Flow::new("s", "快捷指令");
        f.add_node(Node::new(
            "sc",
            "快捷指令",
            NodeKind::Shortcuts {
                action: "run".into(),
                name: "  ".into(),
                input: None,
                output: None,
                into: None,
                timeout_secs: 10,
            },
        ));
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        // 报错要告诉用户"先把动作改成列出"，而不是干巴巴一句"名称为空"
        assert!(
            report.steps[0].message.contains("列出"),
            "{:?}",
            report.steps[0]
        );
    }

    #[test]
    fn say_and_spotlight_skip_in_dry_run() {
        let ax = MockAx::new();
        let mut f = Flow::new("s", "演练");
        f.add_node(Node::new(
            "say",
            "朗读",
            NodeKind::Say {
                text: "开始执行".into(),
                voice: Some("Samantha".into()),
                rate: Some(200),
            },
        ));
        f.add_node(Node::new(
            "find",
            "搜索",
            NodeKind::Spotlight {
                query: "报表".into(),
                mode: "name".into(),
                scope: None,
                limit: 10,
                into: "files".into(),
            },
        ));
        let report = Engine::new(
            &ax,
            RunOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .run(&f);
        assert_eq!(report.status, RunStatus::Completed);
        // 演练不能真的出声，也不能真的去搜磁盘
        assert!(report.steps.iter().all(|s| s.message.contains("[演练]")));
        assert!(report.variables.get("files").is_none());
    }

    // ---------------- 桌面深度集成：剪贴板 / 系统控制 / 找图 / 目录对比 ----------------

    /// 系统控制替身：只记调用，不动真剪贴板。
    struct FakeSystem {
        calls: Mutex<Vec<String>>,
        clipboard: Mutex<String>,
        volume: f64,
    }

    impl FakeSystem {
        fn new() -> Self {
            Self {
                calls: Mutex::new(vec![]),
                clipboard: Mutex::new(String::new()),
                volume: 42.0,
            }
        }
    }

    impl FakeSystem {
        fn record(&self, what: &str) {
            self.calls.lock().unwrap().push(what.into());
        }
    }

    impl crate::ports::SystemControl for FakeSystem {
        fn clipboard_get(&self) -> CoreResult<String> {
            self.record("get");
            Ok(self.clipboard.lock().unwrap().clone())
        }
        fn clipboard_set(&self, text: &str) -> CoreResult<()> {
            self.record("set");
            *self.clipboard.lock().unwrap() = text.into();
            Ok(())
        }
        fn clipboard_clear(&self) -> CoreResult<()> {
            self.record("clear");
            self.clipboard.lock().unwrap().clear();
            Ok(())
        }
        fn volume_set(&self, level: f64) -> CoreResult<()> {
            self.record(&format!("volume_set {level}"));
            Ok(())
        }
        fn volume_get(&self) -> CoreResult<f64> {
            self.record("volume_get");
            Ok(self.volume)
        }
        fn mute_set(&self, on: bool) -> CoreResult<()> {
            self.record(&format!("mute {on}"));
            Ok(())
        }
        fn brightness_step(&self, steps: i32) -> CoreResult<()> {
            self.record(&format!("brightness {steps}"));
            Ok(())
        }
        fn lock_screen(&self) -> CoreResult<()> {
            self.record("lock");
            Ok(())
        }
        fn dark_mode(&self, on: bool) -> CoreResult<()> {
            self.record(&format!("dark {on}"));
            Ok(())
        }
    }

    fn desktop_flow(kind: NodeKind) -> Flow {
        let mut f = Flow::new("s", "桌面");
        f.add_node(Node::new("n1", "桌面节点", kind));
        f
    }

    fn run_desktop(kind: NodeKind, dry_run: bool) -> RunReport {
        let ax = MockAx::new();
        Engine::new(&ax, RunOptions {
            dry_run,
            ..Default::default()
        })
        .run(&desktop_flow(kind))
    }

    #[test]
    fn keep_awake_dry_run_does_not_block() {
        let report = run_desktop(
            NodeKind::KeepAwake {
                seconds: "3600".into(),
                keep_display: true,
            },
            true,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("演练"), "{:?}", report.steps[0]);
    }

    #[test]
    fn keep_awake_validates_seconds() {
        for (bad, expect) in [("abc", "秒数"), ("0", "大于 0"), ("999999", "24 小时")] {
            let report = run_desktop(
                NodeKind::KeepAwake {
                    seconds: bad.into(),
                    keep_display: false,
                },
                false,
            );
            assert_eq!(report.status, RunStatus::Failed, "{bad}");
            assert!(
                report.steps[0].message.contains(expect),
                "{bad} 应报「{expect}」：{:?}",
                report.steps[0]
            );
        }
    }

    /// 真跑一次最短的 caffeinate（1 秒）：验证程序真的存在、退出码为 0。
    #[test]
    fn keep_awake_runs_caffeinate_for_one_second() {
        let report = run_desktop(
            NodeKind::KeepAwake {
                seconds: "1".into(),
                keep_display: true,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("1 秒"), "{:?}", report.steps[0]);
    }

    // ---- 窗口 ----

    /// 跑单个节点，同时把测试替身交回来（窗口操作要检查"到底发了什么"）。
    fn run_desktop_ax(kind: NodeKind, dry_run: bool) -> (RunReport, std::sync::Arc<MockAx>) {
        let ax = std::sync::Arc::new(MockAx::new());
        let report = Engine::new(
            &*ax,
            RunOptions {
                dry_run,
                ..Default::default()
            },
        )
        .run(&desktop_flow(kind));
        (report, ax)
    }

    #[test]
    fn window_forwards_numbers_to_the_ax_layer() {
        let (report, ax) = run_desktop_ax(
            NodeKind::Window {
                action: "move_resize".into(),
                app: "com.apple.Safari".into(),
                x: Some("0".into()),
                y: Some("25".into()),
                w: Some("1440".into()),
                h: Some("800".into()),
                title: Some("主窗口".into()),
                into: Some("win".into()),
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let ops = ax.window_ops.lock().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].0, 7, "bundle id 应解析成 mock 的 pid");
        assert_eq!(ops[0].1.as_deref(), Some("主窗口"));
        assert_eq!(
            ops[0].2,
            WindowOp::MoveResize {
                x: 0.0,
                y: 25.0,
                w: 1440.0,
                h: 800.0
            }
        );
        // info 也要落进变量
        let vars = &report.variables;
        assert!(vars.contains_key("win"), "{vars:?}");
    }

    #[test]
    fn window_rejects_bad_coordinates_before_touching_anything() {
        let (report, ax) = run_desktop_ax(
            NodeKind::Window {
                action: "move".into(),
                app: "Safari".into(),
                x: Some("左边一点".into()),
                y: Some("10".into()),
                w: None,
                h: None,
                title: None,
                into: None,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.steps[0].message.contains("X 需要一个数字"), "{:?}", report.steps[0]);
        assert!(ax.window_ops.lock().unwrap().is_empty(), "校验失败不该发出去");
    }

    #[test]
    fn window_unknown_action_lists_options() {
        let (report, _) = run_desktop_ax(
            NodeKind::Window {
                action: "旋转".into(),
                app: "Safari".into(),
                x: None,
                y: None,
                w: None,
                h: None,
                title: None,
                into: None,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(
            report.steps[0].message.contains("maximize"),
            "{:?}",
            report.steps[0]
        );
    }

    #[test]
    fn window_dry_run_does_not_touch_the_app() {
        let (report, ax) = run_desktop_ax(
            NodeKind::Window {
                action: "close".into(),
                app: "Safari".into(),
                x: None,
                y: None,
                w: None,
                h: None,
                title: None,
                into: None,
            },
            true,
        );
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("演练"));
        assert!(ax.window_ops.lock().unwrap().is_empty());
    }

    // ---- 通用等待 ----

    #[test]
    fn wait_until_returns_as_soon_as_the_condition_holds() {
        let (report, _) = run_desktop_ax(
            NodeKind::WaitUntil {
                expr: "file_exists(\"/tmp\")".into(),
                timeout_ms: 5_000,
                interval_ms: 50,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("条件已满足"), "{:?}", report.steps[0]);
    }

    #[test]
    fn wait_until_times_out_with_the_expression_in_the_message() {
        let (report, _) = run_desktop_ax(
            NodeKind::WaitUntil {
                expr: "1 == 2".into(),
                timeout_ms: 120,
                interval_ms: 20,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        let msg = &report.steps[0].message;
        assert!(msg.contains("超时"), "{msg}");
        // 把条件原文带回去，否则用户不知道自己在等什么
        assert!(msg.contains("1 == 2"), "{msg}");
    }

    #[test]
    fn wait_until_rejects_empty_expression() {
        let (report, _) = run_desktop_ax(
            NodeKind::WaitUntil {
                expr: "   ".into(),
                timeout_ms: 100,
                interval_ms: 20,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.steps[0].message.contains("没有填表达式"), "{:?}", report.steps[0]);
    }

    // ---- 系统信息 ----

    #[test]
    fn sys_info_reads_disk_and_front_app_into_one_variable() {
        // 真跑：df 一定存在，顺带验证"前台 App 从 AX 适配器拿"这条线
        let (report, _) = run_desktop_ax(
            NodeKind::SysInfo {
                what: "all".into(),
                into: "sys".into(),
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let v = report.variables.get("sys").expect("应写入 $sys");
        let crate::value::Value::Map(map) = v else {
            panic!("应为键值对：{v:?}");
        };
        assert!(map.contains_key("disk"), "{map:?}");
        assert!(map.contains_key("battery"), "{map:?}");
        // mock 的 running_apps 固定返回 Safari 且 is_frontmost
        match map.get("front_app") {
            Some(crate::value::Value::Map(f)) => {
                assert_eq!(f.get("name"), Some(&crate::value::Value::Str("Safari".into())))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn sys_info_unknown_kind_fails_with_options() {
        let (report, _) = run_desktop_ax(
            NodeKind::SysInfo {
                what: "cpu".into(),
                into: "sys".into(),
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.steps[0].message.contains("front_app"), "{:?}", report.steps[0]);
    }

    // ---- AI 看图 ----

    #[test]
    fn vision_dry_run_never_calls_the_model() {
        let (report, _) = run_desktop_ax(
            NodeKind::Vision {
                prompt: "找到「提交」按钮".into(),
                image: Some("/tmp/whatever.png".into()),
                into: "v".into(),
                click: false,
                model: None,
                timeout_secs: 30,
            },
            true,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("演练"), "{:?}", report.steps[0]);
    }

    #[test]
    fn vision_without_prompt_fails_before_capture() {
        let (report, _) = run_desktop_ax(
            NodeKind::Vision {
                prompt: "  ".into(),
                image: None,
                into: "v".into(),
                click: false,
                model: None,
                timeout_secs: 30,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.steps[0].message.contains("没有填写要找什么"), "{:?}", report.steps[0]);
    }

    // ---- 电源动作 ----    //
    // 这组测试**故意不真跑**：caffeinate 跑一秒只是让机器晚睡一秒，
    // 而这里每一个动作都会关屏、关机或注销，跑一次就把开发机弄没了。
    // 所以测的是"映射表"和"前置校验"，执行本身交给系统命令。

    #[test]
    fn power_command_maps_every_action_to_a_system_tool() {
        for (action, program, needle) in [
            ("display_sleep", "pmset", "displaysleepnow"),
            ("sleep", "pmset", "sleepnow"),
            ("shutdown", "osascript", "shut down"),
            ("restart", "osascript", "restart"),
            ("logout", "osascript", "log out"),
        ] {
            let (p, args, human) = power_command(action).expect(action);
            assert_eq!(p, program, "{action} 应该走 {program}");
            assert!(
                args.iter().any(|a| a.contains(needle)),
                "{action} 的参数里应有「{needle}」：{args:?}"
            );
            assert!(!human.is_empty(), "{action} 应有摘要文案");
        }
        // 中文别名（手改过的流程文件）也要认
        assert_eq!(power_command("息屏").unwrap().0, "pmset");
        assert_eq!(power_command("关机").unwrap().0, "osascript");
    }

    #[test]
    fn power_rejects_unknown_action_with_hint() {
        let err = power_command("hibernate").unwrap_err().to_string();
        assert!(err.contains("display_sleep"), "错误里应列出可用动作：{err}");
    }

    #[test]
    fn power_dry_run_reports_delay_without_touching_the_machine() {
        for (delay, expect) in [("", "立刻"), ("0", "立刻"), ("60", "60 秒后")] {
            let report = run_desktop(
                NodeKind::Power {
                    action: "shutdown".into(),
                    delay_secs: delay.into(),
                },
                true,
            );
            assert_eq!(report.status, RunStatus::Completed, "{delay:?}");
            let msg = &report.steps[0].message;
            assert!(msg.contains("演练"), "{msg}");
            assert!(msg.contains(expect), "{delay:?} 应报「{expect}」：{msg}");
        }
    }

    #[test]
    fn power_validates_delay_before_doing_anything() {
        for (bad, expect) in [("abc", "秒数"), ("999999", "24 小时")] {
            let report = run_desktop(
                NodeKind::Power {
                    action: "shutdown".into(),
                    delay_secs: bad.into(),
                },
                // dry_run = false：校验必须发生在"真去关机"之前
                false,
            );
            assert_eq!(report.status, RunStatus::Failed, "{bad}");
            assert!(
                report.steps[0].message.contains(expect),
                "{bad} 应报「{expect}」：{:?}",
                report.steps[0]
            );
        }
    }

    #[test]
    fn mac_util_zip_unzip_roundtrip() {
        let dir = std::env::temp_dir().join(format!("macrpa-macutil-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src/inner")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "hello").unwrap();
        std::fs::write(dir.join("src/inner/b.txt"), "world").unwrap();

        let src = dir.join("src").to_string_lossy().to_string();
        let zip = dir.join("out.zip").to_string_lossy().to_string();
        let dst = dir.join("restored").to_string_lossy().to_string();

        // 变量通过 SetVar + $var 传入，顺便验证路径支持变量替换
        let mut f = Flow::new("s", "压缩解压");
        f.add_node(Node::new("v1", "源", NodeKind::SetVar {
            name: "src".into(),
            value: Value::Str(src.clone()),
        }));
        f.add_node(Node::new("v2", "包", NodeKind::SetVar {
            name: "zip".into(),
            value: Value::Str(zip.clone()),
        }));
        f.add_node(Node::new("v3", "目录", NodeKind::SetVar {
            name: "dst".into(),
            value: Value::Str(dst.clone()),
        }));
        f.add_node(Node::new("z", "压缩", NodeKind::MacUtil {
            action: "zip".into(),
            input: Some("$src".into()),
            output: Some("$zip".into()),
            into: Some("zipped".into()),
        }));
        f.add_node(Node::new("u", "解压", NodeKind::MacUtil {
            action: "unzip".into(),
            input: Some("$zip".into()),
            output: Some("$dst".into()),
            into: None,
        }));
        f.connect(Edge::new("v1", "v2"));
        f.connect(Edge::new("v2", "v3"));
        f.connect(Edge::new("v3", "z"));
        f.connect(Edge::new("z", "u"));

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(std::path::Path::new(&zip).exists(), "zip 应落盘");
        assert_eq!(
            std::fs::read_to_string(dir.join("restored/a.txt")).unwrap(),
            "hello"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("restored/inner/b.txt")).unwrap(),
            "world"
        );
        assert!(report.variables.get("zipped").is_some(), "into 变量应存摘要");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mac_util_tar_roundtrip_and_missing_input_error() {
        let dir = std::env::temp_dir().join(format!("macrpa-tar-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.txt"), "tar-content").unwrap();

        let src = dir.join("x.txt").to_string_lossy().to_string();
        // 不填 output：默认与输入同目录的 x.txt.tar.gz
        let report = run_desktop(
            NodeKind::MacUtil {
                action: "tar_gz".into(),
                input: Some(src.clone()),
                output: None,
                into: Some("tgz".into()),
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let default_tgz = format!("{src}.tar.gz");
        assert!(std::path::Path::new(&default_tgz).exists());

        // 再解开
        let out_dir = dir.join("untarred").to_string_lossy().to_string();
        let report = run_desktop(
            NodeKind::MacUtil {
                action: "untar_gz".into(),
                input: Some(default_tgz.clone()),
                output: Some(out_dir.clone()),
                into: None,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert_eq!(std::fs::read_to_string(dir.join("untarred/x.txt")).unwrap(), "tar-content");

        // 输入路径不存在要报错，而不是悄悄产出空包
        let report = run_desktop(
            NodeKind::MacUtil {
                action: "zip".into(),
                input: Some(dir.join("nope.txt").to_string_lossy().to_string()),
                output: None,
                into: None,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.steps[0].message.contains("不存在"), "{:?}", report.steps[0]);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mac_util_unknown_action_lists_supported_ops() {
        let report = run_desktop(
            NodeKind::MacUtil {
                action: "teleport".into(),
                input: None,
                output: None,
                into: None,
            },
            false,
        );
        assert_eq!(report.status, RunStatus::Failed);
        let msg = &report.steps[0].message;
        assert!(msg.contains("empty_trash"), "{msg}");
        assert!(msg.contains("unzip"), "{msg}");
    }

    #[test]
    fn mac_util_dry_run_reports_action() {
        let report = run_desktop(
            NodeKind::MacUtil {
                action: "empty_trash".into(),
                input: None,
                output: None,
                into: None,
            },
            true,
        );
        assert_eq!(report.status, RunStatus::Completed);
        assert!(
            report.steps[0].message.contains("empty_trash"),
            "{:?}",
            report.steps[0]
        );
    }

    #[test]
    fn clipboard_set_then_get_roundtrips_through_port() {
        let ax = MockAx::new();
        let sys = FakeSystem::new();
        let mut f = Flow::new("s", "剪贴板");
        f.add_node(Node::new(
            "w",
            "写",
            NodeKind::Clipboard {
                action: "set".into(),
                // resolve_text 只替换整串变量（与引擎其他文本字段一致）
                text: Some("$note".into()),
                into: None,
            },
        ));
        f.add_node(Node::new(
            "r",
            "读",
            NodeKind::Clipboard {
                action: "get".into(),
                text: None,
                into: Some("clip".into()),
            },
        ));
        f.connect(Edge::new("w", "r"));
        let mut vars = std::collections::HashMap::new();
        vars.insert("note".to_string(), Value::Str("能跑".into()));
        let report = Engine::new(&ax, RunOptions::default())
            .with_system(&sys)
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        // 变量替换发生在写入之前：剪贴板里是替换后的文本
        assert_eq!(sys.clipboard.lock().unwrap().as_str(), "能跑");
        assert_eq!(
            report.variables.get("clip").and_then(|v| v.as_str()),
            Some("能跑")
        );
        assert_eq!(sys.calls.lock().unwrap().as_slice(), ["set", "get"]);
    }

    #[test]
    fn lan_share_starts_a_server_and_stop_closes_it() {
        let dir = std::env::temp_dir().join(format!("macrpa-lanshare-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("报告.txt");
        std::fs::write(&file, "hello").unwrap();

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&desktop_flow(NodeKind::LanShare {
            action: "start".into(),
            paths: vec![file.to_string_lossy().to_string()],
            into: "share_url".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let url = report
            .variables
            .get("share_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        assert!(url.starts_with("http://"), "{url}");
        assert!(url.contains("/s/"), "{url}");
        // 流程跑完之后会话还得活着——「跑完流程掏出手机扫码」才成立
        assert_eq!(
            crate::share::global_info().map(|i| i.url),
            Some(url),
            "共享会话没有留下来"
        );

        let report = Engine::new(&ax, RunOptions::default()).run(&desktop_flow(NodeKind::LanShare {
            action: "stop".into(),
            paths: Vec::new(),
            into: "share_url".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(crate::share::global_info().is_none(), "stop 之后会话还在");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lan_share_dry_run_opens_no_port() {
        let report = Engine::new(
            &MockAx::new(),
            RunOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .run(&desktop_flow(NodeKind::LanShare {
            action: "start".into(),
            paths: vec!["/tmp/不存在".into()],
            into: "share_url".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert!(report.steps[0].message.contains("[演练]"), "{:?}", report.steps);
    }

    #[test]
    fn lan_share_without_paths_fails_with_hint() {
        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&desktop_flow(
            NodeKind::LanShare {
                action: "start".into(),
                paths: vec!["  ".into()],
                into: "share_url".into(),
            },
        ));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(
            report.error.unwrap().contains("没有填"),
            "错误文案应该告诉用户缺什么"
        );
    }

    #[test]
    fn clipboard_set_without_text_fails_with_hint() {
        let ax = MockAx::new();
        let sys = FakeSystem::new();
        let report = Engine::new(&ax, RunOptions::default())
            .with_system(&sys)
            .run(&desktop_flow(NodeKind::Clipboard {
                action: "set".into(),
                text: None,
                into: None,
            }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("clear"), "{:?}", report.steps);
    }

    #[test]
    fn sys_control_volume_get_writes_variable_and_set_validates_range() {
        let ax = MockAx::new();
        let sys = FakeSystem::new();
        let mut f = desktop_flow(NodeKind::SysControl {
            action: "volume_get".into(),
            value: None,
            into: Some("vol".into()),
        });
        f.add_node(Node::new(
            "n2",
            "设",
            NodeKind::SysControl {
                action: "volume_set".into(),
                value: Some("30".into()),
                into: None,
            },
        ));
        f.connect(Edge::new("n1", "n2"));
        let report = Engine::new(&ax, RunOptions::default())
            .with_system(&sys)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        assert_eq!(
            report.variables.get("vol").and_then(|v| v.as_i64()),
            Some(42)
        );
        assert_eq!(
            sys.calls.lock().unwrap().as_slice(),
            ["volume_get", "volume_set 30"]
        );

        // 越界音量要报错，而不是发出去让 osascript 悄悄夹到 100
        let bad = desktop_flow(NodeKind::SysControl {
            action: "volume_set".into(),
            value: Some("120".into()),
            into: None,
        });
        let report = Engine::new(&ax, RunOptions::default())
            .with_system(&sys)
            .run(&bad);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("0–100"));
    }

    #[test]
    fn sys_control_brightness_defaults_to_one_step() {
        let ax = MockAx::new();
        let sys = FakeSystem::new();
        let report = Engine::new(&ax, RunOptions::default())
            .with_system(&sys)
            .run(&desktop_flow(NodeKind::SysControl {
                action: "brightness_down".into(),
                value: None,
                into: None,
            }));
        assert_eq!(report.status, RunStatus::Completed);
        assert_eq!(sys.calls.lock().unwrap().as_slice(), ["brightness -1"]);
    }

    #[test]
    fn sys_control_without_port_fails_clearly() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&desktop_flow(
            NodeKind::SysControl {
                action: "lock".into(),
                value: None,
                into: None,
            },
        ));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("系统控制"));
    }

    #[test]
    fn file_diff_snapshot_then_compare_reports_changes() {
        let dir = std::env::temp_dir().join(format!("macrpa-eng-filediff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("keep.txt"), "same").unwrap();
        std::fs::write(dir.join("mod.txt"), "v1").unwrap();
        std::fs::write(dir.join("gone.txt"), "bye").unwrap();

        let ax = MockAx::new();
        // 第一跑：记录快照
        let f1 = desktop_flow(NodeKind::FileDiff {
            action: "snapshot".into(),
            dir: dir.to_string_lossy().to_string(),
            baseline: None,
            into: "snap".into(),
        });
        let report1 = Engine::new(&ax, RunOptions::default()).run(&f1);
        assert_eq!(report1.status, RunStatus::Completed, "{:?}", report1.steps);

        // 快照之后才动文件：这三次变化都要被第二次 compare 抓到
        std::fs::write(dir.join("mod.txt"), "v2-longer").unwrap();
        std::fs::write(dir.join("new.txt"), "fresh").unwrap();
        std::fs::remove_file(dir.join("gone.txt")).unwrap();

        let f2 = desktop_flow(NodeKind::FileDiff {
            action: "compare".into(),
            dir: dir.to_string_lossy().to_string(),
            baseline: Some("snap".into()),
            into: "diff".into(),
        });
        let report = Engine::new(&ax, RunOptions::default())
            .with_vars(report1.variables.clone())
            .run(&f2);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.steps);
        let msg = &report.steps[0].message;
        assert!(msg.contains("新增 1") && msg.contains("修改 1") && msg.contains("删除 1"), "{msg}");

        let table = report.variables.get("diff").cloned().unwrap_or(Value::Null);
        let paths: Vec<String> = match table {
            Value::Table(t) => t
                .rows
                .iter()
                .map(|r| r[1].display())
                .collect::<Vec<_>>(),
            other => panic!("diff 应该是表格：{:?}", other.type_name()),
        };
        assert_eq!(paths, ["new.txt", "mod.txt", "gone.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_diff_compare_without_snapshot_fails_with_hint() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&desktop_flow(
            NodeKind::FileDiff {
                action: "compare".into(),
                dir: "/tmp".into(),
                baseline: Some("nope".into()),
                into: "diff".into(),
            },
        ));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("记录快照"));
    }

    #[test]
    fn ai_without_key_fails_with_next_step() {
        let ax = MockAx::new();
        let opts = RunOptions {
            ai: crate::ai::AiConfig {
                api_key: None,
                ..Default::default()
            },
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&ai_flow(false));
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        // 报错必须告诉用户去哪儿配，而不是"缺少配置"
        assert!(err.contains("设置"), "{err}");
    }

    #[test]
    fn ai_empty_prompt_fails_before_calling() {
        let mut f = ai_flow(false);
        if let NodeKind::Ai { prompt, .. } = &mut f.nodes[0].kind {
            *prompt = "   ".into();
        }
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("提示词"));
    }

    // ------------------------------------------------------------ OCR

    /// 假 OCR：不碰图像，只验证引擎的分支逻辑。
    struct FakeOcr {
        lines: Vec<crate::ports::OcrLine>,
        /// 记录最后一次收到的参数，验证语言/快速模式有没有传下去
        seen: std::sync::Mutex<(Vec<String>, bool)>,
    }

    impl FakeOcr {
        fn with_texts(texts: &[&str]) -> Self {
            Self {
                lines: texts
                    .iter()
                    .enumerate()
                    .map(|(i, t)| crate::ports::OcrLine {
                        text: (*t).to_string(),
                        confidence: 0.9,
                        x: 0.1,
                        y: 0.9 - i as f64 * 0.1,
                        width: 0.3,
                        height: 0.05,
                    })
                    .collect(),
                seen: std::sync::Mutex::new((Vec::new(), false)),
            }
        }
    }

    impl crate::ports::OcrEngine for FakeOcr {
        fn recognize(
            &self,
            _path: &std::path::Path,
            langs: &[String],
            fast: bool,
        ) -> CoreResult<crate::ports::OcrOutput> {
            *self.seen.lock().unwrap() = (langs.to_vec(), fast);
            Ok(crate::ports::OcrOutput {
                text: self
                    .lines
                    .iter()
                    .map(|l| l.text.clone())
                    .collect::<Vec<_>>()
                    .join("\n"),
                lines: self.lines.clone(),
            })
        }
    }

    fn ocr_flow(langs: Option<&str>, lines_into: Option<&str>) -> Flow {
        let mut f = Flow::new("ocr", "OCR 流程");
        f.add_node(Node::new(
            "read",
            "识别",
            NodeKind::Ocr {
                path: "/tmp/x.png".into(),
                langs: langs.map(str::to_string),
                fast: true,
                into: "text".into(),
                lines_into: lines_into.map(str::to_string),
            },
        ));
        f
    }

    #[test]
    fn ocr_stores_text_and_optional_lines_table() {
        let ax = MockAx::new();
        let ocr = FakeOcr::with_texts(&["合计 128.00", "2026-01-02"]);
        let report = Engine::new(&ax, RunOptions::default())
            .with_ocr(&ocr)
            .run(&ocr_flow(Some("zh-Hans,en-US"), Some("lines")));

        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.variables.get("text"),
            Some(&Value::Str("合计 128.00\n2026-01-02".into()))
        );
        match report.variables.get("lines") {
            Some(Value::Table(t)) => {
                assert_eq!(t.rows.len(), 2);
                assert_eq!(t.columns.len(), 2);
                assert_eq!(t.rows[0][0], Value::Str("合计 128.00".into()));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }

        let (langs, fast) = ocr.seen.lock().unwrap().clone();
        assert_eq!(langs, vec!["zh-Hans".to_string(), "en-US".to_string()]);
        assert!(fast, "快速模式没传给识别器");
    }

    #[test]
    fn ocr_langs_accepts_chinese_comma() {
        // 中文输入法打出来的顿号/全角逗号很常见，不该因此识别失败
        let ax = MockAx::new();
        let ocr = FakeOcr::with_texts(&["a"]);
        Engine::new(&ax, RunOptions::default())
            .with_ocr(&ocr)
            .run(&ocr_flow(Some("zh-Hans，en-US"), None));
        let (langs, _) = ocr.seen.lock().unwrap().clone();
        assert_eq!(langs.len(), 2, "全角逗号也要能切：{langs:?}");
    }

    #[test]
    fn ocr_without_engine_says_so() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&ocr_flow(None, None));
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("不支持 OCR"), "{err}");
    }

    #[test]
    fn ocr_with_no_text_is_an_error_not_an_empty_variable() {
        // 存空字符串进变量，后面 `$text` 取到空值却一路跑完，比直接报错难查得多
        let ax = MockAx::new();
        let ocr = FakeOcr::with_texts(&[]);
        let report = Engine::new(&ax, RunOptions::default())
            .with_ocr(&ocr)
            .run(&ocr_flow(None, None));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("没识别到文字"));
    }

    #[test]
    fn ocr_dry_run_does_not_touch_the_image() {
        let ax = MockAx::new();
        let ocr = FakeOcr::with_texts(&["a"]);
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).with_ocr(&ocr).run(&ocr_flow(None, None));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(report.steps[0].message.contains("[演练]"));
        // 演练不该真的去识别（这里路径根本不存在）
        assert!(ocr.seen.lock().unwrap().0.is_empty());
    }

    // ------------------------------------------------------------ HTTP

    #[test]
    fn http_dry_run_does_not_hit_network() {
        let mut f = Flow::new("h", "HTTP");
        f.add_node(Node::new(
            "req",
            "取数据",
            NodeKind::Http {
                method: "POST".into(),
                url: "https://example.com/api".into(),
                body: Some(r#"{"a":1}"#.into()),
                headers: vec![],
                into: "resp".into(),
                timeout_secs: 0,
                save_to: None,
                mode: "request".into(),
                max_events: 20,
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("演练"));
        assert!(!report.variables.contains_key("resp"));
    }

    #[test]
    fn http_rejects_non_http_url() {
        let mut f = Flow::new("h", "HTTP");
        f.add_node(Node::new(
            "req",
            "取数据",
            NodeKind::Http {
                method: "GET".into(),
                url: "file:///etc/passwd".into(),
                body: None,
                headers: vec![],
                into: "resp".into(),
                timeout_secs: 0,
                save_to: None,
                mode: "request".into(),
                max_events: 20,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("http://"));
    }

    #[test]
    fn http_sse_mode_stores_events_into_var() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .unwrap();
            stream
                .write_all(b"event: add\ndata: {\"n\":1}\n\ndata: second\n\n")
                .unwrap();
        });

        let mut f = Flow::new("sse", "SSE");
        f.add_node(Node::new(
            "sub",
            "订阅",
            NodeKind::Http {
                method: "GET".into(),
                url: format!("http://127.0.0.1:{port}/events"),
                body: None,
                headers: vec![],
                into: "events".into(),
                timeout_secs: 5,
                save_to: None,
                mode: "sse".into(),
                max_events: 10,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let var = report.variables.get("events").and_then(|v| v.as_str()).unwrap();
        assert!(var.contains(r#""event":"add""#), "{var}");
        // data 里的 JSON 会被再转义一层（\"n\":1）
        assert!(var.contains(r#"n\":1"#), "{var}");
        assert!(var.contains("second"), "{var}");
        assert!(report.steps[0].message.contains("2 条事件"));
        server.join().unwrap();
    }

    #[test]
    fn http_rejects_unknown_mode() {
        let mut f = Flow::new("hm", "模式");
        f.add_node(Node::new(
            "h",
            "请求",
            NodeKind::Http {
                method: "GET".into(),
                url: "https://example.com".into(),
                body: None,
                headers: vec![],
                into: "r".into(),
                timeout_secs: 0,
                save_to: None,
                mode: "graphql".into(),
                max_events: 20,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("request / sse"));
    }

    #[test]
    fn ws_dry_run_does_not_connect() {
        let mut f = Flow::new("wsd", "WS 演练");
        f.add_node(Node::new(
            "w",
            "会话",
            NodeKind::Ws {
                url: "ws://127.0.0.1:1/ws".into(),
                message: Some("ping".into()),
                max_messages: 2,
                timeout_secs: 1,
                into: "msgs".into(),
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions { dry_run: true, ..Default::default() };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("[演练]"));
        assert!(report.steps[0].message.contains("收 2 条"));
    }

    #[test]
    fn ws_rejects_non_ws_url() {
        let mut f = Flow::new("wsb", "WS 地址");
        f.add_node(Node::new(
            "w",
            "会话",
            NodeKind::Ws {
                url: "https://example.com".into(),
                message: None,
                max_messages: 1,
                timeout_secs: 1,
                into: "msgs".into(),
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("ws://"));
    }

    #[test]
    fn notion_dry_run_and_action_validation() {
        let mut f = Flow::new("nd", "Notion");
        f.add_node(Node::new(
            "n",
            "查库",
            NodeKind::Notion {
                action: "query_db".into(),
                token: None,
                target: "abc123".into(),
                payload: Some(r#"{"page_size":5}"#.into()),
                into: "rows".into(),
                timeout_secs: 5,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("[演练]"));

        // 未知动作：演练也该拦下
        f.nodes[0].kind = NodeKind::Notion {
            action: "delete_all".into(),
            token: None,
            target: "abc123".into(),
            payload: None,
            into: "rows".into(),
            timeout_secs: 5,
        };
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("query_db"));

        // payload 不是 JSON：演练也该拦下
        f.nodes[0].kind = NodeKind::Notion {
            action: "create_page".into(),
            token: None,
            target: "abc123".into(),
            payload: Some("not json".into()),
            into: "rows".into(),
            timeout_secs: 5,
        };
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("JSON"));
    }

    // ------------------------------------------------------------ 免费 API

    #[test]
    fn free_api_dry_run_shows_resolved_url() {
        let mut f = Flow::new("fa", "免费API");
        f.add_node(Node::new(
            "h",
            "加密",
            NodeKind::FreeApi {
                api: "hash".into(),
                params: vec!["type=sha256".into(), "text=abc".into()],
                into: "sig".into(),
                save_to: None,
                token: None,
                url_into: None,
                timeout_secs: 5,
            },
        ));
        f.add_node(Node::new(
            "q",
            "二维码",
            NodeKind::FreeApi {
                api: "qrcode".into(),
                params: vec!["text=hi".into(), "size=200".into()],
                into: "qr".into(),
                save_to: Some("/tmp/qr.png".into()),
                token: None,
                url_into: None,
                timeout_secs: 5,
            },
        ));
        f.connect(Edge::new("h", "q"));
        let ax = MockAx::new();
        let report =
            Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("type=sha256"));
        assert!(report.steps[0].message.contains("text=abc"));
        assert!(
            report.steps[1].message.contains("size=200")
                && report.steps[1].message.contains("/tmp/qr.png")
        );
    }

    #[test]
    fn free_api_token_dry_run_masks_token() {
        let mut f = Flow::new("fa", "短视频解析");
        f.add_node(Node::new(
            "t",
            "短视频解析",
            NodeKind::FreeApi {
                api: "video_parse".into(),
                params: vec!["url=https://v.douyin.com/x".into()],
                into: "video".into(),
                save_to: None,
                token: Some("secret-token-123".into()),
                url_into: None,
                timeout_secs: 5,
            },
        ));
        let ax = MockAx::new();
        let report =
            Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let msg = &report.steps[0].message;
        assert!(msg.contains("POST") && msg.contains("***"), "{msg}");
        assert!(!msg.contains("secret-token-123"), "演练日志泄露了 token：{msg}");
    }

    #[test]
    fn baidu_translate_dry_run_shows_langs() {
        // 演练不校验凭证：还没在设置里填 APPID 的用户也应该能先看流程通不通
        let mut f = Flow::new("bt", "翻译");
        f.add_node(Node::new(
            "t",
            "翻译",
            NodeKind::BaiduTranslate {
                mode: "llm".into(),
                q: "你好".into(),
                from: "auto".into(),
                to: "en".into(),
                reference: Some("采用意译".into()),
                into: "en".into(),
                timeout_secs: 5,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let msg = &report.steps[0].message;
        assert!(
            msg.contains("大模型") && msg.contains("auto") && msg.contains("en"),
            "{msg}"
        );
    }

    #[test]
    fn baidu_translate_rejects_empty_text() {
        let mut f = Flow::new("bt", "翻译");
        f.add_node(Node::new(
            "t",
            "翻译",
            NodeKind::BaiduTranslate {
                mode: "nmt".into(),
                q: "   ".into(),
                from: "auto".into(),
                to: "zh".into(),
                reference: None,
                into: "out".into(),
                timeout_secs: 5,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("文本"), "应提示文本为空");
    }

    #[test]
    fn free_api_rejects_unknown_and_diskless() {        let mut f = Flow::new("fa", "免费API");
        f.add_node(Node::new(
            "n",
            "坏接口",
            NodeKind::FreeApi {
                api: "no_such".into(),
                params: vec![],
                into: "x".into(),
                save_to: None,
                token: None,
                url_into: None,
                timeout_secs: 5,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("no_such"));

        // 图片接口没给 save_to：真跑才报错（演练放行 URL 检查）
        f.nodes[0].kind = NodeKind::FreeApi {
            api: "qrcode".into(),
            params: vec!["text=hi".into()],
            into: "x".into(),
            save_to: None,
            token: None,
            url_into: None,
            timeout_secs: 5,
        };
        let report = Engine::new(&ax, RunOptions { dry_run: true, ..Default::default() }).run(&f);
        assert_eq!(report.status, RunStatus::Completed);
    }

    // ------------------------------------------------------------ Bark / 数据库

    #[test]
    fn bark_dry_run_does_not_send() {
        let mut f = Flow::new("b", "Bark");
        f.add_node(Node::new(
            "push",
            "推送",
            NodeKind::Bark {
                key: "mykey".into(),
                title: Some("标题".into()),
                body: "跑完了 $n".into(),
                group: None,
                url: None,
                level: None,
                sound: None,
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("演练"));
    }

    #[test]
    fn bark_rejects_empty_key() {
        let mut f = Flow::new("b2", "Bark");
        f.add_node(Node::new(
            "push",
            "推送",
            NodeKind::Bark {
                key: "".into(),
                title: None,
                body: "hi".into(),
                group: None,
                url: None,
                level: None,
                sound: None,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        // 报错要指路：Key 既可能在节点里，也可能在设置页里
        assert!(err.contains("Key"), "{err}");
        assert!(err.contains("设置"), "报错要告诉用户去哪儿配：{err}");
    }

    // ---------- Webhook ----------

    fn wh_node(channel: &str, body: &str) -> Node {
        Node::new(
            "push",
            "推送",
            NodeKind::Webhook {
                channel: channel.into(),
                title: Some("跑完了".into()),
                body: body.into(),
            },
        )
    }

    fn wh_channel(id: &str, name: &str) -> crate::webhook::Channel {
        crate::webhook::Channel {
            id: id.into(),
            kind: crate::webhook::Kind::Wecom,
            name: name.into(),
            url: "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k".into(),
        }
    }

    /// 演练模式不联网，但要说清发到哪个群
    #[test]
    fn webhook_dry_run_names_the_channel() {
        let mut f = Flow::new("w1", "Webhook");
        f.add_node(wh_node("ops", "共 $n 行"));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            webhooks: vec![wh_channel("ops", "运维群")],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let msg = &report.steps[0].message;
        assert!(msg.contains("演练"), "{msg}");
        assert!(msg.contains("运维群"), "演练也要说清发到哪儿：{msg}");
    }

    /// 一个通道都没配：报错要指路到设置页
    #[test]
    fn webhook_without_channels_points_at_settings() {
        let mut f = Flow::new("w2", "Webhook");
        f.add_node(wh_node("", "hi"));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("设置"), "报错要指路：{err}");
    }

    /// 节点里填的 id 找不到（通道被删了）：不能悄悄发到别的群
    #[test]
    fn webhook_unknown_channel_fails_loudly() {
        let mut f = Flow::new("w3", "Webhook");
        f.add_node(wh_node("gone", "hi"));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            webhooks: vec![wh_channel("ops", "运维群")],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("gone"), "{err}");
    }

    /// 配了多个通道、节点没选：不许猜
    #[test]
    fn webhook_ambiguous_channel_refuses_to_guess() {
        let mut f = Flow::new("w4", "Webhook");
        f.add_node(wh_node("", "hi"));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            webhooks: vec![wh_channel("ops", "运维群"), wh_channel("rel", "发布群")],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("选一个"), "{err}");
    }

    /// 只配了一个通道、节点留空：用它（最常见的情况，省一次选择）
    #[test]
    fn webhook_single_channel_needs_no_selection() {
        let mut f = Flow::new("w5", "Webhook");
        f.add_node(wh_node("", "hi"));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            webhooks: vec![wh_channel("ops", "运维群")],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("运维群"));
    }

    /// 节点留空 Key、设置里配了 → 用设置里的（这里只验"不会因为没填就报错"，
    /// 真发网络请求的部分在 `bark::send` 的单测里）
    #[test]
    fn bark_falls_back_to_global_key() {
        let mut f = Flow::new("b3", "Bark");
        f.add_node(Node::new(
            "push",
            "推送",
            NodeKind::Bark {
                key: "".into(),
                title: None,
                body: "hi".into(),
                group: None,
                url: None,
                level: None,
                sound: None,
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            bark: crate::bark::BarkConfig {
                key: "global-key".into(),
                group: "MacRPA".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    }

    #[test]
    fn database_dry_run_lists_kind_and_sql() {
        let mut f = Flow::new("d", "数据库");
        f.add_node(Node::new(
            "q",
            "查询",
            NodeKind::Database {
                kind: crate::database::DbKind::Sqlite,
                conn: "/tmp/a.db".into(),
                user: None,
                password: None,
                action: "query".into(),
                sql: "select * from t".into(),
                into: Some("rows".into()),
            },
        ));
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("演练"));
        assert!(report.steps[0].message.contains("select"));
    }

    #[test]
    fn database_rejects_unknown_action() {
        let mut f = Flow::new("d2", "数据库");
        f.add_node(Node::new(
            "q",
            "查询",
            NodeKind::Database {
                kind: crate::database::DbKind::Sqlite,
                conn: "/tmp/a.db".into(),
                user: None,
                password: None,
                action: "drop_all".into(),
                sql: "select 1".into(),
                into: None,
            },
        ));
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("query"));
    }

    // ------------------------------------------------------------ 插件（MCP）

    fn mcp_flow(server: &str, tool: &str, args: &str) -> Flow {
        let mut f = Flow::new("mcp", "插件流程");
        f.add_node(Node::new(
            "call",
            "调插件",
            NodeKind::McpCall {
                server: server.into(),
                tool: tool.into(),
                args: args.into(),
                into: "out".into(),
                save_to: None,
            },
        ));
        f
    }

    fn fs_server() -> crate::mcp::ServerConfig {
        crate::mcp::ServerConfig::new(
            "filesystem",
            "文件系统",
            crate::mcp::Transport::Stdio {
                command: "npx".into(),
                args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
                env: Default::default(),
            },
        )
    }

    #[test]
    fn mcp_uninstalled_server_points_to_market() {
        // 报错里必须出现"插件市场"：只说"服务不存在"，用户不知道该去哪装
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&mcp_flow("nope", "x", "{}"));
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("插件市场"), "{err}");
    }

    #[test]
    fn mcp_missing_tool_fails_before_spawning() {
        let ax = MockAx::new();
        let opts = RunOptions {
            mcp: vec![fs_server()],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mcp_flow("filesystem", "  ", "{}"));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("没有选择工具"));
    }

    #[test]
    fn mcp_bad_args_json_is_explained() {
        // 参数写错是最常见的失误，报错要带上当前内容
        let ax = MockAx::new();
        let opts = RunOptions {
            mcp: vec![fs_server()],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mcp_flow("filesystem", "read_file", "path=/tmp"));
        assert_eq!(report.status == RunStatus::Failed, true);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("JSON"), "{err}");
        assert!(err.contains("path=/tmp"), "{err}");
    }

    #[test]
    fn mcp_args_must_be_object() {
        let ax = MockAx::new();
        let opts = RunOptions {
            mcp: vec![fs_server()],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mcp_flow("filesystem", "list_directory", "[1,2]"));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("JSON 对象"));
    }

    #[test]
    fn mcp_dry_run_does_not_spawn_process() {
        // 演练必须完全不碰外部进程：命令是假的，真跑会立刻失败
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            mcp: vec![fs_server()],
            ..Default::default()
        };
        let report =
            Engine::new(&ax, opts).run(&mcp_flow("filesystem", "read_file", r#"{"path":"/tmp/a"}"#));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let step = report.steps.last().unwrap();
        assert!(step.message.contains("演练"), "{}", step.message);
    }

    #[test]
    fn mcp_find_matches_name_too() {
        // 流程里写中文名也要能跑，否则用户改个名字流程就废了
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            mcp: vec![fs_server()],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mcp_flow("文件系统", "read_file", "{}"));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    }

    // ---------------------------------------------------------------- 邮件

    fn mail_account(imap: bool) -> crate::email::Account {
        let mut a = crate::email::Account::new("work", "me@example.com");
        a.name = "工作邮箱".into();
        a.smtp = crate::email::ServerConfig {
            host: "smtp.example.com".into(),
            port: 465,
            security: crate::email::Security::Ssl,
            username: "me@example.com".into(),
            password: "secret".into(),
        };
        if imap {
            a.imap = Some(crate::email::ServerConfig {
                host: "imap.example.com".into(),
                port: 993,
                security: crate::email::Security::Ssl,
                username: "me@example.com".into(),
                password: "secret".into(),
            });
        }
        a
    }

    fn mail_flow(kind: NodeKind) -> Flow {
        let mut f = Flow::new("mail", "发邮件");
        f.add_node(Node::new("send", "发信", kind));
        f
    }

    #[test]
    fn email_send_without_account_explains_where_to_add_one() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&mail_flow(
            NodeKind::EmailSend {
                account: String::new(),
                to: "a@b.com".into(),
                cc: String::new(),
                subject: "hi".into(),
                body: "hello".into(),
                html: false,
                attachments: vec![],
            },
        ));
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap();
        assert!(err.contains("设置 → 邮件账号"), "{err}");
    }

    #[test]
    fn email_send_rejects_bad_recipient_before_connecting() {
        let ax = MockAx::new();
        let opts = RunOptions {
            email: vec![mail_account(false)],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mail_flow(NodeKind::EmailSend {
            account: "work".into(),
            to: "不是邮箱".into(),
            cc: String::new(),
            subject: "hi".into(),
            body: "hello".into(),
            html: false,
            attachments: vec![],
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("不是邮箱"));
    }

    #[test]
    fn email_send_dry_run_never_touches_network() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            email: vec![mail_account(false)],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mail_flow(NodeKind::EmailSend {
            account: "工作邮箱".into(),
            to: "a@b.com".into(),
            cc: String::new(),
            subject: "月度报表".into(),
            body: "见附件".into(),
            html: false,
            attachments: vec![],
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let step = report.steps.last().unwrap();
        assert!(step.message.contains("演练"), "{}", step.message);
        assert!(step.message.contains("a@b.com"));
    }

    #[test]
    fn email_read_needs_imap_configured() {
        let ax = MockAx::new();
        let opts = RunOptions {
            email: vec![mail_account(false)],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mail_flow(NodeKind::EmailRead {
            account: "work".into(),
            mailbox: String::new(),
            query: String::new(),
            limit: 5,
            into: "mails".into(),
            body_into: String::new(),
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("IMAP"));
    }

    #[test]
    fn email_read_dry_run_reports_criteria() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            email: vec![mail_account(true)],
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&mail_flow(NodeKind::EmailRead {
            account: "work".into(),
            mailbox: String::new(),
            query: "subject: 验证码".into(),
            limit: 3,
            into: "mails".into(),
            body_into: "code".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps.last().unwrap().message.contains("SUBJECT"));
    }

    // ------------------------------------------------------------ 5 个新节点

    /// 单节点流程。
    fn one_node(kind: NodeKind) -> Flow {
        let mut f = Flow::new("n", "单节点");
        f.add_node(Node::new("n1", "节点", kind));
        f
    }

    /// MockAx 里那个「登录」按钮的 Target（100,100 / 80×24 → 中心 140,112）。
    fn login_target() -> Target {
        let mut sel = crate::selector::Selector::generate(&crate::selector::ElementView {
            role: "AXButton".into(),
            identifier: Some("login-btn".into()),
            title: Some("登录".into()),
            rect: Some(Rect::new(100.0, 100.0, 80.0, 24.0)),
            window_rect: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            ..Default::default()
        });
        sel.min_score = 0.5;
        Target {
            description: "登录按钮".into(),
            app: Some(crate::flow::AppRef {
                pid: Some(1),
                ..Default::default()
            }),
            selector: sel,
        }
    }

    #[test]
    fn hover_moves_cursor_to_element_center() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::Hover {
            target: login_target(),
            dwell_ms: 60,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let moves = ax.moves.lock().unwrap();
        assert_eq!(moves.len(), 1, "悬停只该移动一次光标");
        assert_eq!(moves[0].x, 140.0);
        assert_eq!(moves[0].y, 112.0);
        // 日志里要能看到落点，调不通时才知道是定位偏了还是悬停时间不够
        assert!(report.steps[0].message.contains("140"));
    }

    #[test]
    fn hover_dry_run_does_not_touch_the_mouse() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&one_node(NodeKind::Hover {
            target: login_target(),
            dwell_ms: 400,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(ax.moves.lock().unwrap().is_empty(), "演练不该真的动鼠标");
    }

    #[test]
    fn drag_without_any_endpoint_fails_with_actionable_message() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::Drag {
            from: login_target(),
            to: None,
            to_point: None,
            duration_ms: 600,
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("终点"));
        assert!(ax.drags.lock().unwrap().is_empty());
    }

    #[test]
    fn drag_prefers_element_center_over_raw_point() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::Drag {
            from: login_target(),
            // 两个都给时元素优先：坐标是"不知道元素在哪"时的退路
            to: Some(login_target()),
            to_point: Some(crate::geom::Point::new(999.0, 999.0)),
            duration_ms: 600,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let drags = ax.drags.lock().unwrap();
        assert_eq!(drags.len(), 1);
        let (from, to, ms) = drags[0];
        assert_eq!((from.x, from.y), (140.0, 112.0));
        assert_eq!((to.x, to.y), (140.0, 112.0));
        assert_eq!(ms, 600);
    }

    #[test]
    fn drag_to_raw_point_works_without_target() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::Drag {
            from: login_target(),
            to: None,
            to_point: Some(crate::geom::Point::new(400.0, 300.0)),
            duration_ms: 900,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let drags = ax.drags.lock().unwrap();
        assert_eq!((drags[0].1.x, drags[0].1.y), (400.0, 300.0));
    }

    #[test]
    fn drag_duration_is_clamped_to_a_sane_range() {
        let ax = MockAx::new();
        // 填 1ms：太短的拖拽在真实系统里连拖动事件都凑不齐，下限抬到 80ms
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::Drag {
            from: login_target(),
            to: None,
            to_point: Some(crate::geom::Point::new(400.0, 300.0)),
            duration_ms: 1,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(ax.drags.lock().unwrap()[0].2, 80);
    }

    /// 假截屏：直接给一张内存里的图，按 region 裁一刀，缩放比可控。
    struct FakeScreen {
        img: image::RgbImage,
        scale: f64,
    }

    impl FakeScreen {
        fn new(w: u32, h: u32) -> Self {
            Self {
                img: image::RgbImage::from_pixel(w, h, image::Rgb([235, 235, 235])),
                scale: 1.0,
            }
        }

        /// 画一块实心色块，模拟"屏幕上的按钮"
        fn block(&mut self, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 3]) {
            for yy in y..(y + h).min(self.img.height()) {
                for xx in x..(x + w).min(self.img.width()) {
                    self.img.put_pixel(xx, yy, image::Rgb(rgb));
                }
            }
        }
    }

    impl crate::ports::ScreenCapturer for FakeScreen {
        fn capture(&self, path: &std::path::Path, region: Option<Rect>) -> CoreResult<()> {
            let out = match region {
                Some(r) => {
                    // 真实截屏器的 region 是**屏幕点**，内部自己乘缩放比；
                    // 假实现必须照做，否则 Retina 用例测不出换算
                    let x = (r.origin.x * self.scale).max(0.0) as u32;
                    let y = (r.origin.y * self.scale).max(0.0) as u32;
                    let w = ((r.size.width * self.scale).max(0.0) as u32)
                        .min(self.img.width() - x);
                    let h = ((r.size.height * self.scale).max(0.0) as u32)
                        .min(self.img.height() - y);
                    image::imageops::crop_imm(&self.img, x, y, w, h).to_image()
                }
                None => self.img.clone(),
            };
            out.save(path)
                .map_err(|e| CoreError::Other(format!("写测试截图失败：{e}")))
        }

        fn display(&self) -> Option<crate::ports::DisplayInfo> {
            Some(crate::ports::DisplayInfo {
                width: self.img.width() as f64 / self.scale,
                height: self.img.height() as f64 / self.scale,
                scale: self.scale,
            })
        }
    }

    /// 把一块纯色写成模板 PNG（内容与 `block` 画出来的完全一致）。
    fn write_template(path: &std::path::Path, w: u32, h: u32, rgb: [u8; 3]) {
        image::RgbImage::from_pixel(w, h, image::Rgb(rgb))
            .save(path)
            .expect("写模板图");
    }

    #[test]
    fn find_image_locates_template_and_clicks_its_center() {
        let dir = std::env::temp_dir().join(format!("macrpa-find-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let tpl = dir.join("btn.png");
        write_template(&tpl, 40, 20, [30, 120, 220]);

        let mut screen = FakeScreen::new(600, 400);
        screen.block(200, 150, 40, 20, [30, 120, 220]);

        let ax = MockAx::new();
        let eng = Engine::new(&ax, RunOptions::default()).with_capture(&screen);
        let report = eng.run(&one_node(NodeKind::FindImage {
            template: tpl.to_string_lossy().to_string(),
            threshold: 0.9,
            region: None,
            click: true,
            into: "hit".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("hit") {
            Some(Value::Map(m)) => {
                assert_eq!(m.get("found"), Some(&Value::Bool(true)));
                // 左上角 (200,150) + 模板中心 (20,10)
                assert_eq!(m.get("x"), Some(&Value::Int(220)));
                assert_eq!(m.get("y"), Some(&Value::Int(160)));
            }
            other => panic!("期望 {{found,x,y,score}}，拿到 {other:?}"),
        }
        let clicks = ax.point_clicks.lock().unwrap();
        assert_eq!(clicks.len(), 1);
        assert_eq!((clicks[0].x, clicks[0].y), (220.0, 160.0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_image_offsets_region_and_divides_by_scale() {
        let dir = std::env::temp_dir().join(format!("macrpa-find-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let tpl = dir.join("btn.png");
        write_template(&tpl, 20, 10, [10, 200, 90]);

        // 2x 屏：截图 1200×800，逻辑尺寸 600×400
        let mut screen = FakeScreen::new(1200, 800);
        screen.scale = 2.0;
        screen.block(500, 400, 20, 10, [10, 200, 90]);

        let ax = MockAx::new();
        let eng = Engine::new(&ax, RunOptions::default()).with_capture(&screen);
        let report = eng.run(&one_node(NodeKind::FindImage {
            template: tpl.to_string_lossy().to_string(),
            threshold: 0.9,
            // 区域也是屏幕点坐标：x=200 y=150 起，宽 200 高 100
            region: Some(Rect::new(200.0, 150.0, 200.0, 100.0)),
            click: false,
            into: "hit".into(),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("hit") {
            Some(Value::Map(m)) => {
                assert_eq!(m.get("found"), Some(&Value::Bool(true)));
                // 区域内的像素 (500-400, 400-300) = (100,100)；
                // 加模板半宽 (10,5) 得 (110,105)；除以 scale 2 → (55,52.5)；
                // 再加区域原点 (200,150) → (255, 202.5) → 取整 (255, 203)
                assert_eq!(m.get("x"), Some(&Value::Int(255)));
                assert_eq!(m.get("y"), Some(&Value::Int(203)));
            }
            other => panic!("期望 {{found,x,y,score}}，拿到 {other:?}"),
        }
        assert!(ax.point_clicks.lock().unwrap().is_empty(), "click=false 不该点");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_image_miss_is_not_a_failure() {
        let dir = std::env::temp_dir().join(format!("macrpa-find-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let tpl = dir.join("ghost.png");
        write_template(&tpl, 20, 20, [255, 0, 255]);

        let screen = FakeScreen::new(400, 300); // 全灰，没有品红
        let ax = MockAx::new();
        let eng = Engine::new(&ax, RunOptions::default()).with_capture(&screen);
        let report = eng.run(&one_node(NodeKind::FindImage {
            template: tpl.to_string_lossy().to_string(),
            threshold: 0.88,
            region: None,
            click: true,
            into: "hit".into(),
        }));
        // 找不到是正常结果：由条件节点决定分支，不该让整条流程失败
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("hit") {
            Some(Value::Map(m)) => assert_eq!(m.get("found"), Some(&Value::Bool(false))),
            other => panic!("期望 found=false，拿到 {other:?}"),
        }
        assert!(ax.point_clicks.lock().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_image_reports_bad_template_path_with_the_path() {
        let ax = MockAx::new();
        let screen = FakeScreen::new(100, 100);
        let eng = Engine::new(&ax, RunOptions::default()).with_capture(&screen);
        let report = eng.run(&one_node(NodeKind::FindImage {
            template: "/tmp/macrpa-不存在-模板.png".into(),
            threshold: 0.88,
            region: None,
            click: false,
            into: "hit".into(),
        }));
        assert_eq!(report.status, RunStatus::Failed);
        // 路径写错要在读模板时就报，而不是截完图才说"没找到"
        assert!(report.error.unwrap().contains("不存在-模板"));
    }

    #[test]
    fn find_image_requires_a_template() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(NodeKind::FindImage {
            template: "  ".into(),
            threshold: 0.88,
            region: None,
            click: false,
            into: "hit".into(),
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("模板"));
    }

    fn regex_node(text: &str, pattern: &str, all: bool, into: &str) -> NodeKind {
        NodeKind::RegexExtract {
            text: text.into(),
            pattern: pattern.into(),
            all,
            ignore_case: false,
            into: into.into(),
        }
    }

    #[test]
    fn regex_extract_named_groups_become_an_object() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(regex_node(
            "订单 A123 金额 88.00 元",
            r"订单\s*(?P<no>[A-Z]\d+)\s*金额\s*(?P<amount>[\d.]+)",
            false,
            "order",
        )));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("order") {
            Some(Value::Map(m)) => {
                assert_eq!(m.get("no"), Some(&Value::Str("A123".into())));
                assert_eq!(m.get("amount"), Some(&Value::Str("88.00".into())));
            }
            other => panic!("期望对象，拿到 {other:?}"),
        }
    }

    #[test]
    fn regex_extract_unnamed_group_takes_first_capture() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(regex_node(
            "验证码：4821，5 分钟内有效",
            r"验证码：(\d{4})",
            false,
            "code",
        )));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        // 无命名组 → 字符串，有捕获组就取第 1 组（不要"验证码：4821"整段）
        assert_eq!(report.variables.get("code"), Some(&Value::Str("4821".into())));
    }

    #[test]
    fn regex_extract_all_collects_every_match() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(regex_node(
            "a@x.com b@y.com c@z.com",
            r"(?P<mail>[\w.]+@[\w.]+)",
            true,
            "mails",
        )));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("mails") {
            Some(Value::List(l)) => {
                assert_eq!(l.len(), 3);
                match &l[1] {
                    Value::Map(m) => assert_eq!(m.get("mail"), Some(&Value::Str("b@y.com".into()))),
                    other => panic!("期望对象，拿到 {other:?}"),
                }
            }
            other => panic!("期望数组，拿到 {other:?}"),
        }
    }

    #[test]
    fn regex_extract_no_match_is_not_a_failure() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(regex_node(
            "什么都没有",
            r"(?P<no>\d+)",
            false,
            "n",
        )));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("n"), Some(&Value::Null));
        assert!(report.steps[0].message.contains("没有匹配"));
    }

    #[test]
    fn regex_extract_bad_pattern_fails_before_running() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&one_node(regex_node(
            "x",
            "(未闭合",
            false,
            "n",
        )));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("正则写错了"));
    }

    #[test]
    fn regex_extract_reads_text_from_a_variable() {
        let ax = MockAx::new();
        let mut f = Flow::new("n", "单节点");
        f.add_node(Node::new(
            "set",
            "写变量",
            NodeKind::SetVar {
                name: "body".into(),
                value: Value::Str("价格 ¥128.50".into()),
            },
        ));
        f.add_node(Node::new(
            "re",
            "正则",
            regex_node("$body", r"¥(\d+\.\d+)", false, "price"),
        ));
        f.connect(Edge::new("set", "re"));
        let report = Engine::new(&ax, RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.variables.get("price"),
            Some(&Value::Str("128.50".into()))
        );
    }

    const COOKIE_REPLY: &str = r#"{"result":{"cookies":[
        {"name":"sid","value":"s3cr3t","domain":".example.com","path":"/","secure":true,"httpOnly":true,"sameSite":"Lax","size":12},
        {"name":"theme","value":"dark","domain":"shop.example.com","path":"/","secure":false,"httpOnly":false,"sameSite":"Strict","size":11},
        {"name":"other","value":"x","domain":"another.org","path":"/","secure":false,"httpOnly":false,"sameSite":"Lax","size":7}
    ]}}"#;

    #[test]
    fn cookie_get_exports_matching_domain_only() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[COOKIE_REPLY]);
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Get,
            domain: Some("example.com".into()),
            source: None,
            into: Some("jar".into()),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("jar") {
            Some(Value::List(l)) => {
                // example.com 自己 + 子域 shop.example.com，another.org 不算
                assert_eq!(l.len(), 2);
                match &l[0] {
                    Value::Map(m) => {
                        assert_eq!(m.get("name"), Some(&Value::Str("sid".into())));
                        assert_eq!(m.get("value"), Some(&Value::Str("s3cr3t".into())));
                    }
                    other => panic!("期望对象，拿到 {other:?}"),
                }
            }
            other => panic!("期望数组，拿到 {other:?}"),
        }
        // 日志绝不能出现 Cookie 的值
        assert!(!report.steps[0].message.contains("s3cr3t"));
    }

    #[test]
    fn cookie_get_without_domain_takes_everything() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[COOKIE_REPLY]);
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Get,
            domain: None,
            source: None,
            into: Some("jar".into()),
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("jar") {
            Some(Value::List(l)) => assert_eq!(l.len(), 3),
            other => panic!("期望数组，拿到 {other:?}"),
        }
    }

    #[test]
    fn cookie_set_pushes_variable_back_into_the_browser() {
        let ax = MockAx::new();
        // setCookies 成功返回 {"result":{}}
        let eng = engine_with_cdp(&ax, &[r#"{"result":{}}"#]);
        let mut f = Flow::new("web", "网页流程");
        f.add_node(Node::new(
            "set",
            "准备 Cookie",
            NodeKind::SetVar {
                name: "jar".into(),
                value: Value::Str(
                    r#"[{"name":"sid","value":"s3cr3t","domain":".example.com","size":12,"session":false}]"#
                        .into(),
                ),
            },
        ));
        f.add_node(Node::new(
            "cookie",
            "写入 Cookie",
            NodeKind::BrowserCookie {
                op: crate::flow::CookieOp::Set,
                domain: None,
                source: Some("jar".into()),
                into: None,
            },
        ));
        f.connect(Edge::new("set", "cookie"));
        let report = eng.run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[1].message.contains("1 条"));
    }

    #[test]
    fn cookie_set_without_source_variable_fails() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[]);
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Set,
            domain: None,
            source: None,
            into: None,
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("来源变量"));
    }

    #[test]
    fn cookie_set_reports_missing_variable() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[]);
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Set,
            domain: None,
            source: Some("nope".into()),
            into: None,
        }));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("nope"));
    }

    #[test]
    fn cookie_clear_without_domain_clears_the_whole_browser() {
        let ax = MockAx::new();
        let eng = engine_with_cdp(&ax, &[r#"{"result":{}}"#]);
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Clear,
            domain: None,
            source: None,
            into: None,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("全部"));
    }

    #[test]
    fn cookie_clear_with_domain_deletes_each_match() {
        let ax = MockAx::new();
        // 1) getAllCookies  2) 删 sid  3) 删 theme
        let eng = engine_with_cdp(
            &ax,
            &[COOKIE_REPLY, r#"{"result":{}}"#, r#"{"result":{}}"#],
        );
        let report = eng.run(&browser_flow(NodeKind::BrowserCookie {
            op: crate::flow::CookieOp::Clear,
            domain: Some("example.com".into()),
            source: None,
            into: None,
        }));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("2 条"));
    }

    // ---- img_base64（图片转 base64，本地算）----

    /// 1×1 真 PNG。用真图而不是只凑魔数：节点虽然只嗅文件头，
    /// 但测试里放真字节，以后要是加了「解码校验」也不会莫名其妙挂掉。
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn img_b64_flow(source: &str, data_uri: bool) -> Flow {
        one_node(NodeKind::ImgBase64 {
            source: source.into(),
            data_uri,
            into: "b64".into(),
        })
    }

    #[test]
    fn img_base64_encodes_local_file() {
        let dir = std::env::temp_dir().join(format!("macrpa-b64-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        std::fs::write(&p, TINY_PNG).unwrap();

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&img_b64_flow(&p.to_string_lossy(), false));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
        let want = B64.encode(TINY_PNG);
        assert_eq!(report.variables.get("b64"), Some(&Value::Str(want)));
        assert!(report.steps[0].message.contains("png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn img_base64_data_uri_uses_sniffed_mime() {
        let dir = std::env::temp_dir().join(format!("macrpa-b64-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        std::fs::write(&p, TINY_PNG).unwrap();

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&img_b64_flow(&p.to_string_lossy(), true));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("b64") {
            Some(Value::Str(s)) => {
                assert!(s.starts_with("data:image/png;base64,"), "{}", &s[..40.min(s.len())]);
            }
            other => panic!("应为字符串，实际 {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 后缀叫 .png 不代表内容是图片。存了一页 HTML 进去（比如用 curl 存错了），
    /// 必须在编码前就报错——否则下游拿到的是一段网页的 base64。
    #[test]
    fn img_base64_rejects_non_image_file() {
        let dir = std::env::temp_dir().join(format!("macrpa-b64-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fake.png");
        std::fs::write(&p, "<!DOCTYPE html><html><body>维护中</body></html>").unwrap();

        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&img_b64_flow(&p.to_string_lossy(), false));
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("HTML"), "{err}");
        assert!(err.contains("维护中"), "报错里要能看见文件内容：{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn img_base64_empty_source_is_an_error() {
        let ax = MockAx::new();
        let report = Engine::new(&ax, RunOptions::default()).run(&img_b64_flow("  ", false));
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap_or_default().contains("图片来源"));
    }

    /// 演练不读文件：路径写错也不该在演练阶段报错（演练的意义就是先看计划）
    #[test]
    fn img_base64_dry_run_does_not_touch_disk() {
        let ax = MockAx::new();
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&img_b64_flow("/nope/missing.png", false));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[0].message.contains("[演练]"));
    }

    // ---------------------------------------------------------------- 延时 / 表格变换

    #[test]
    fn sleep_waits_the_requested_time() {
        let mut f = Flow::new("s", "延时");
        f.add_node(Node::new(
            "sleep",
            "延时",
            NodeKind::Sleep {
                seconds: "0.15".into(),
            },
        ));
        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let ms = report.steps[0].duration_ms;
        assert!(ms >= 150, "应至少等待 150ms，实际 {ms}ms");
    }

    #[test]
    fn sleep_rejects_bad_seconds() {
        for bad in ["abc", "-1", "86401"] {
            let mut f = Flow::new("s", "延时");
            f.add_node(Node::new(
                "sleep",
                "延时",
                NodeKind::Sleep {
                    seconds: bad.into(),
                },
            ));
            let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
            assert_eq!(report.status, RunStatus::Failed, "「{bad}」应该被拒绝");
        }
    }

    /// 表格变换：过滤 → 分组求和 → 与另一张表内连接，一次串起来验证。
    #[test]
    fn table_transform_filter_group_join() {
        // 表格不再由「读取表格」节点产生（文件读写已移到 office 插件），
        // 这里直接把表格作为初始变量喂进引擎
        let mut sales = DataTable::with_headers(&["姓名", "金额", "部门"]);
        for (name, amount, dept) in [
            ("张三", 100, "销售"),
            ("李四", 250, "销售"),
            ("王五", 80, "技术"),
            ("赵六", 320, "技术"),
            ("钱七", 50, "销售"),
        ] {
            sales.push_row(vec![Value::from(name), Value::Int(amount), Value::from(dept)]);
        }
        let mut depts = DataTable::with_headers(&["部门", "负责人"]);
        depts.push_row(vec![Value::from("销售"), Value::from("大区A")]);
        depts.push_row(vec![Value::from("技术"), Value::from("大区B")]);

        let mut seed = HashMap::new();
        seed.insert("rows".to_string(), Value::Table(sales));
        seed.insert("depts".to_string(), Value::Table(depts));

        let mut f = Flow::new("t", "表格变换");
        f.add_node(Node::new(
            "filter",
            "筛金额",
            NodeKind::TableTransform {
                source: "rows".into(),
                op: "filter".into(),
                condition: "$row.金额 > 90".into(),
                column: String::new(),
                columns: String::new(),
                ascending: true,
                agg: String::new(),
                value_column: String::new(),
                other: String::new(),
                right_column: String::new(),
                into: "big".into(),
            },
        ));
        f.add_node(Node::new(
            "group",
            "按部门求和",
            NodeKind::TableTransform {
                source: "big".into(),
                op: "group".into(),
                condition: String::new(),
                column: "部门".into(),
                columns: String::new(),
                ascending: true,
                agg: "sum".into(),
                value_column: "金额".into(),
                other: String::new(),
                right_column: String::new(),
                into: "by_dept".into(),
            },
        ));
        f.add_node(Node::new(
            "join",
            "连负责人",
            NodeKind::TableTransform {
                source: "by_dept".into(),
                op: "join".into(),
                condition: String::new(),
                column: "部门".into(),
                columns: String::new(),
                ascending: true,
                agg: String::new(),
                value_column: String::new(),
                other: "depts".into(),
                right_column: String::new(),
                into: "out".into(),
            },
        ));
        f.connect(Edge::new("filter", "group"));
        f.connect(Edge::new("group", "join"));

        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(seed)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        // 过滤后剩 3 行（100 被留下是 >90，50/80 被剔除）
        match report.variables.get("big") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 3);
                assert_eq!(t.get_by_name(0, "姓名"), Some(&Value::from("张三")));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }

        // 分组：销售 350、技术 320
        match report.variables.get("by_dept") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 2);
                assert_eq!(t.get_by_name(0, "部门"), Some(&Value::from("销售")));
                assert_eq!(t.get_by_name(0, "sum"), Some(&Value::Int(350)));
                assert_eq!(t.get_by_name(1, "sum"), Some(&Value::Int(320)));
            }
            other => panic!("期望分组表格，得到 {other:?}"),
        }

        // 内连接后带上右表的负责人；键列不重复带过来
        match report.variables.get("out") {
            Some(Value::Table(t)) => {
                assert_eq!(t.columns.len(), 3);
                assert_eq!(t.len(), 2);
                assert_eq!(t.get_by_name(0, "负责人"), Some(&Value::from("大区A")));
                assert_eq!(t.get_by_name(1, "负责人"), Some(&Value::from("大区B")));
            }
            other => panic!("期望连接表格，得到 {other:?}"),
        }
    }

    /// JSON 解析：按路径取数组，再转成表格；缺路径要报错而不是静默给空。
    #[test]
    fn json_parse_extracts_path_and_converts_table() {
        let raw = r#"{"code":200,"data":{"items":[{"标题":"a","热度":1},{"标题":"b","热度":2}]}}"#;
        let mut f = Flow::new("j", "JSON 解析");
        f.add_node(Node::new(
            "set",
            "放 JSON",
            NodeKind::SetVar {
                name: "resp".into(),
                value: Value::from(raw),
            },
        ));
        f.add_node(Node::new(
            "pick",
            "取数组",
            NodeKind::JsonParse {
                source: "resp".into(),
                path: Some("data.items".into()),
                table: false,
                into: "items".into(),
            },
        ));
        f.add_node(Node::new(
            "tbl",
            "转表格",
            NodeKind::JsonParse {
                source: "resp".into(),
                path: Some("data.items".into()),
                table: true,
                into: "rows".into(),
            },
        ));
        f.add_node(Node::new(
            "one",
            "取第一项标题",
            NodeKind::JsonParse {
                source: "resp".into(),
                path: Some("data.items.0.标题".into()),
                table: false,
                into: "first".into(),
            },
        ));
        f.connect(Edge::new("set", "pick"));
        f.connect(Edge::new("pick", "tbl"));
        f.connect(Edge::new("tbl", "one"));

        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("items") {
            Some(Value::List(l)) => assert_eq!(l.len(), 2),
            other => panic!("期望列表，得到 {other:?}"),
        }
        match report.variables.get("rows") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 2);
                assert_eq!(t.get_by_name(0, "标题"), Some(&Value::from("a")));
                assert_eq!(t.get_by_name(1, "热度"), Some(&Value::Int(2)));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }
        assert_eq!(
            report.variables.get("first").and_then(|v| v.as_str()),
            Some("a")
        );
    }

    #[test]
    fn json_parse_tolerates_dollar_prefixed_source() {
        // 界面补全的早期版本会给「JSON 变量」插入 `$ai_result`，而变量表里的
        // key 是 `ai_result`。这种配置不该让流程挂在「变量不存在」上。
        let mut f = Flow::new("j", "JSON 解析");
        f.add_node(Node::new(
            "set",
            "放 JSON",
            NodeKind::SetVar {
                name: "resp".into(),
                value: Value::from(r#"{"data":{"value":"hi"}}"#),
            },
        ));
        f.add_node(Node::new(
            "pick",
            "取值",
            NodeKind::JsonParse {
                source: "$resp".into(),
                path: Some("data.value".into()),
                table: false,
                into: "$out".into(),
            },
        ));
        f.connect(Edge::new("set", "pick"));
        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.variables.get("out").and_then(|v| v.as_str()),
            Some("hi")
        );
    }

    #[test]
    fn json_parse_missing_path_reports_it() {
        let mut f = Flow::new("j", "JSON 解析");
        f.add_node(Node::new(
            "set",
            "放 JSON",
            NodeKind::SetVar {
                name: "resp".into(),
                value: Value::from(r#"{"data":{"a":1}}"#),
            },
        ));
        f.add_node(Node::new(
            "pick",
            "取错路径",
            NodeKind::JsonParse {
                source: "resp".into(),
                path: Some("data.nope".into()),
                table: false,
                into: "x".into(),
            },
        ));
        f.connect(Edge::new("set", "pick"));
        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap_or_default().contains("data.nope"));
    }

    /// AI 批量：每行渲染 `$row.列名`，结果写回新列。
    #[test]
    fn ai_batch_processes_each_row() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for i in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_len = 0usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let l = line.trim_end();
                    if l.is_empty() {
                        break;
                    }
                    if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                reader.read_exact(&mut body).unwrap();
                seen.push(String::from_utf8_lossy(&body).to_string());
                let answer = format!("摘要{i}");
                let resp_body = format!(
                    r#"{{"model":"fake","choices":[{{"message":{{"content":"{answer}"}}}}],"usage":{{"prompt_tokens":1,"completion_tokens":1}}}}"#
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });

        let mut table = DataTable::new(vec![Column::new("标题")]);
        table.push_row(vec![Value::from("第一条")]);
        table.push_row(vec![Value::from("第二条")]);

        let mut f = Flow::new("b", "AI 批量");
        f.add_node(Node::new(
            "set",
            "放表格",
            NodeKind::SetVar {
                name: "rows".into(),
                value: Value::Table(table),
            },
        ));
        f.add_node(Node::new(
            "batch",
            "批量摘要",
            NodeKind::AiBatch {
                source: "rows".into(),
                prompt: "请摘要：$row.标题".into(),
                system: None,
                column: "摘要".into(),
                model: None,
                limit: None,
                skip_errors: false,
                into: "out".into(),
            },
        ));
        f.connect(Edge::new("set", "batch"));

        let mut opts = RunOptions::default();
        opts.ai = crate::ai::AiConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            model: "fake".into(),
            api_key: Some("k".into()),
            timeout_secs: 5,
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("out") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 2);
                assert_eq!(t.get_by_name(0, "摘要"), Some(&Value::from("摘要0")));
                assert_eq!(t.get_by_name(1, "摘要"), Some(&Value::from("摘要1")));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }
        // 变量要真的渲染进提示词，而不是把 "$row.标题" 原样发出去
        let seen = server.join().unwrap();
        assert!(seen[0].contains("第一条"), "{}", seen[0]);
        assert!(seen[1].contains("第二条"), "{}", seen[1]);
        assert!(seen.iter().all(|b| !b.contains("$row")), "{seen:?}");
    }

    #[test]
    fn ai_batch_dry_run_does_not_call() {
        let mut table = DataTable::new(vec![Column::new("标题")]);
        table.push_row(vec![Value::from("第一条")]);
        let mut f = Flow::new("b", "AI 批量");
        f.add_node(Node::new(
            "set",
            "放表格",
            NodeKind::SetVar {
                name: "rows".into(),
                value: Value::Table(table),
            },
        ));
        f.add_node(Node::new(
            "batch",
            "批量摘要",
            NodeKind::AiBatch {
                source: "rows".into(),
                prompt: "摘要 $row.标题".into(),
                system: None,
                column: "摘要".into(),
                model: None,
                limit: Some(10),
                skip_errors: false,
                into: "out".into(),
            },
        ));
        f.connect(Edge::new("set", "batch"));
        // 演练不该发任何请求：默认 AiConfig 没有 key，真发会失败
        let opts = RunOptions {
            dry_run: true,
            ai: crate::ai::AiConfig {
                api_key: None,
                ..Default::default()
            },
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps[1].message.contains("演练"), "{:?}", report.steps[1]);
    }

    #[test]
    fn table_transform_sort_dedupe_select() {
        // 同 table_transform_filter_group_join：表格直接作为初始变量喂进来
        let mut rows = DataTable::with_headers(&["姓名", "金额", "部门"]);
        for (name, amount, dept) in [
            ("张三", 100, "销售"),
            ("李四", 250, "销售"),
            ("王五", 80, "技术"),
            ("赵六", 320, "技术"),
            ("钱七", 50, "销售"),
        ] {
            rows.push_row(vec![Value::from(name), Value::Int(amount), Value::from(dept)]);
        }
        let mut seed = HashMap::new();
        seed.insert("rows".to_string(), Value::Table(rows));

        let mut f = Flow::new("t", "表格变换");
        let step = |id: &str, source: &str, op: &str, column: &str, columns: &str, into: &str| {
            Node::new(
                id,
                id,
                NodeKind::TableTransform {
                    source: source.into(),
                    op: op.into(),
                    condition: String::new(),
                    column: column.into(),
                    columns: columns.into(),
                    ascending: false,
                    agg: String::new(),
                    value_column: String::new(),
                    other: String::new(),
                    right_column: String::new(),
                    into: into.into(),
                },
            )
        };
        f.add_node(step("sort", "rows", "sort", "金额", "", "sorted"));
        f.add_node(step("dedupe", "sorted", "dedupe", "部门", "", "unique"));
        f.add_node(step("select", "unique", "select", "", "姓名,金额", "out"));
        f.connect(Edge::new("sort", "dedupe"));
        f.connect(Edge::new("dedupe", "select"));

        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(seed)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("out") {
            Some(Value::Table(t)) => {
                assert_eq!(t.columns.len(), 2);
                assert_eq!(t.len(), 2);
                // 金额降序后去重（保留首次出现）：赵六 320（技术）在前，李四 250（销售）在后
                assert_eq!(t.get_by_name(0, "姓名"), Some(&Value::from("赵六")));
                assert_eq!(t.get_by_name(1, "姓名"), Some(&Value::from("李四")));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }
    }

    /// `office-excel` 的 `excel_read` 存下来的是 `{rows, records, row_count}`，
    /// 其中 `rows` 是「首行表头 + 数据行」的二维数组。表格变换必须能吃下它，
    /// 否则「读 Excel → 过滤 → 写回 Excel」这条最常见的链路会在第一步断掉。
    #[test]
    fn table_transform_accepts_excel_rows_and_dotted_path() {
        // 模拟 excel_read 的输出：Map{rows: List[List[..]], records: ..., row_count}
        let rows = Value::List(vec![
            Value::List(vec![Value::from("姓名"), Value::from("金额")]),
            Value::List(vec![Value::from("张三"), Value::Int(120)]),
            Value::List(vec![Value::from("李四"), Value::Int(30)]),
        ]);
        let mut sheet = BTreeMap::new();
        sheet.insert("rows".to_string(), rows);
        sheet.insert("row_count".to_string(), Value::Int(2));
        let mut seed = HashMap::new();
        seed.insert("sheet".to_string(), Value::Map(sheet.clone()));

        let mut f = Flow::new("x", "读 Excel 再过滤");
        f.add_node(Node::new(
            "filter",
            "过滤",
            NodeKind::TableTransform {
                source: "sheet.rows".into(),
                op: "filter".into(),
                condition: "$row.金额 > 100".into(),
                column: String::new(),
                columns: String::new(),
                ascending: true,
                agg: String::new(),
                value_column: String::new(),
                other: String::new(),
                right_column: String::new(),
                into: "big".into(),
            },
        ));

        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(seed.clone())
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("big") {
            Some(Value::Table(t)) => {
                // 首行被当成表头，剩下 2 条数据行；过滤掉 30 那条后只剩张三
                assert_eq!(t.len(), 1);
                assert_eq!(t.columns[0].name, "姓名");
                assert_eq!(t.get_by_name(0, "姓名"), Some(&Value::from("张三")));
            }
            other => panic!("期望表格，得到 {other:?}"),
        }

        // 变量面板里点选插入的是 `$sheet`（整个返回对象），不是 `$sheet.rows`。
        // 这种写法也得能跑，否则用户会觉得"我明明选了变量"。
        let mut f2 = Flow::new("x2", "整对象喂进去");
        f2.add_node(Node::new(
            "filter",
            "过滤",
            NodeKind::TableTransform {
                source: "sheet".into(),
                op: "filter".into(),
                condition: "$row.金额 > 100".into(),
                column: String::new(),
                columns: String::new(),
                ascending: true,
                agg: String::new(),
                value_column: String::new(),
                other: String::new(),
                right_column: String::new(),
                into: "big".into(),
            },
        ));
        let report2 = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(seed)
            .run(&f2);
        assert_eq!(report2.status, RunStatus::Completed, "{:?}", report2.error);
        match report2.variables.get("big") {
            Some(Value::Table(t)) => assert_eq!(t.len(), 1),
            other => panic!("期望表格，得到 {other:?}"),
        }
    }

    // ------------------------------------------------------------ Agent

    #[test]
    fn agent_dry_run_resolves_tools_without_calling_model() {
        let ax = MockAx::new();
        let mut f = Flow::new("ag", "Agent 演练");
        f.add_node(Node::new(
            "a",
            "Agent",
            NodeKind::Agent {
                goal: "总结 $doc".into(),
                context: None,
                tools: vec!["builtin.file_read".into()],
                max_steps: 4,
                allow_destructive: false,
                model: None,
                temperature: None,
                json: false,
                into: "out".into(),
                trace_into: None,
            },
        ));
        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&ax, opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        let msg = &report.steps[0].message;
        assert!(msg.contains("[演练]"), "{msg}");
        assert!(msg.contains("1 个工具"), "{msg}");
        assert!(msg.contains("$out"), "{msg}");
    }

    /// 起一个最小的 OpenAI 兼容端点：按顺序回放 `replies`，并记录收到的请求体。
    fn serve_chat(replies: Vec<String>) -> (u16, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let captured = bodies.clone();
        std::thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let mut len = 0usize;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim_end().is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                captured
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&body).into_owned());

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.len(),
                    reply
                );
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        (port, bodies)
    }

    #[test]
    fn agent_calls_builtin_tool_then_answers() {
        let dir = std::env::temp_dir().join(format!("macrpa-agent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("data.txt");
        std::fs::write(&file, "数字是 42").unwrap();

        let call_args = serde_json::json!({ "path": file.to_string_lossy() }).to_string();
        let tool_round = serde_json::json!({
            "model": "fake",
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": { "name": "builtin_file_read", "arguments": call_args }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
        .to_string();
        let answer_round = serde_json::json!({
            "model": "fake",
            "choices": [{
                "message": { "role": "assistant", "content": "文件里写着 42" },
                "finish_reason": "stop"
            }]
        })
        .to_string();
        let (port, bodies) = serve_chat(vec![tool_round, answer_round]);

        let mut f = Flow::new("ag", "Agent 工具");
        f.add_node(Node::new(
            "a",
            "Agent",
            NodeKind::Agent {
                goal: "读文件并告诉我数字".into(),
                context: None,
                tools: vec!["builtin.file_read".into()],
                max_steps: 4,
                allow_destructive: false,
                model: None,
                temperature: None,
                json: false,
                into: "out".into(),
                trace_into: Some("trace".into()),
            },
        ));

        let opts = RunOptions {
            ai: crate::ai::AiConfig {
                base_url: format!("http://127.0.0.1:{port}/v1"),
                model: "fake".into(),
                api_key: Some("test-key".into()),
                timeout_secs: 5,
            },
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.variables.get("out").and_then(|v| v.as_str()),
            Some("文件里写着 42")
        );

        match report.variables.get("trace") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 1, "一次工具调用应该正好一行轨迹");
                assert_eq!(t.get_by_name(0, "action"), Some(&Value::from("builtin.file_read")));
                assert_eq!(t.get_by_name(0, "ok"), Some(&Value::Bool(true)));
            }
            other => panic!("期望轨迹表格，得到 {other:?}"),
        }

        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        assert!(bodies[0].contains("builtin_file_read"), "{}", bodies[0]);
        // 第二轮必须带上配对的 tool 消息，否则真实端点会 400
        assert!(bodies[1].contains("\"role\":\"tool\""), "{}", bodies[1]);
        assert!(bodies[1].contains("call_1"), "{}", bodies[1]);
        assert!(bodies[1].contains("42"), "{}", bodies[1]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_visual_loop_runs_decision_observation_cycle() {
        let tool_round = serde_json::json!({
            "model": "fake",
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "先读文件",
                    "tool_calls": [{
                        "id": "call_9",
                        "type": "function",
                        "function": { "name": "builtin_file_read", "arguments": "{\"path\":\"/tmp/x\"}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
        .to_string();
        let answer_round = serde_json::json!({
            "model": "fake",
            "choices": [{
                "message": { "role": "assistant", "content": "答案是 7" },
                "finish_reason": "stop"
            }]
        })
        .to_string();
        let (port, bodies) = serve_chat(vec![tool_round, answer_round]);

        let mut f = Flow::new("loop", "可视化 Agent");
        f.add_node(Node::new(
            "start",
            "启动",
            NodeKind::AgentStart {
                goal: "算出答案".into(),
                context: None,
                tools: vec!["builtin.file_read".into()],
                max_steps: 4,
                allow_destructive: false,
                into: "agent".into(),
                trace_into: "trace".into(),
            },
        ));
        f.add_node(Node::new(
            "decide",
            "决策",
            NodeKind::AgentDecide {
                agent: "agent".into(),
                model: None,
                temperature: None,
                into: "dec".into(),
            },
        ));
        f.add_node(Node::new(
            "route",
            "路由",
            NodeKind::AgentRoute {
                decision: "dec".into(),
                done_label: "done".into(),
            },
        ));
        f.add_node(Node::new(
            "tool",
            "工具",
            // 用 SetVar 模拟"工具分支跑完了，把结果写进变量"
            NodeKind::SetVar {
                name: "tool_out".into(),
                value: Value::Str("读到 7".into()),
            },
        ));
        f.add_node(Node::new(
            "observe",
            "观察",
            NodeKind::AgentObserve {
                agent: "agent".into(),
                decision: "dec".into(),
                observation: "tool_out".into(),
                ok: true,
                ms: Some(12),
            },
        ));
        f.add_node(Node::new(
            "finish",
            "交付",
            NodeKind::AgentFinish {
                decision: "dec".into(),
                agent: Some("agent".into()),
                json: false,
                into: "out".into(),
            },
        ));
        f.connect(Edge::new("start", "decide"));
        f.connect(Edge::new("decide", "route"));
        f.connect(Edge::labeled("route", "tool", "builtin.file_read"));
        f.connect(Edge::new("tool", "observe"));
        // 观察完回到决策：这条回边就是可视化 Agent 的循环本体
        f.connect(Edge::new("observe", "decide"));
        f.connect(Edge::labeled("route", "finish", "done"));

        let opts = RunOptions {
            ai: crate::ai::AiConfig {
                base_url: format!("http://127.0.0.1:{port}/v1"),
                model: "fake".into(),
                api_key: Some("test-key".into()),
                timeout_secs: 5,
            },
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("out").and_then(|v| v.as_str()), Some("答案是 7"));

        match report.variables.get("trace") {
            Some(Value::Table(t)) => {
                assert_eq!(t.len(), 1);
                assert_eq!(t.get_by_name(0, "action"), Some(&Value::from("builtin.file_read")));
                assert_eq!(t.get_by_name(0, "observation"), Some(&Value::from("读到 7")));
                assert_eq!(t.get_by_name(0, "ms"), Some(&Value::Int(12)));
            }
            other => panic!("期望轨迹表格，得到 {other:?}"),
        }
        match report.variables.get("agent") {
            Some(Value::Map(m)) => {
                assert_eq!(m.get("steps").and_then(Value::as_i64), Some(2));
                assert_eq!(m.get("final").and_then(Value::as_str), Some("答案是 7"));
            }
            other => panic!("期望草稿本，得到 {other:?}"),
        }

        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        // 第二轮请求必须包含：assistant 的 tool_calls + 配对的 tool 结果
        assert!(bodies[1].contains("call_9"), "{}", bodies[1]);
        assert!(bodies[1].contains("读到 7"), "{}", bodies[1]);
    }

    #[test]
    fn agent_visual_loop_survives_dry_run() {
        let mut f = Flow::new("loop-dry", "可视化 Agent 演练");
        f.add_node(Node::new(
            "start",
            "启动",
            NodeKind::AgentStart {
                goal: "整理表格".into(),
                context: None,
                tools: vec!["builtin.file_read".into()],
                max_steps: 4,
                allow_destructive: false,
                into: "agent".into(),
                trace_into: "trace".into(),
            },
        ));
        f.add_node(Node::new(
            "decide",
            "决策",
            NodeKind::AgentDecide {
                agent: "agent".into(),
                model: None,
                temperature: None,
                into: "dec".into(),
            },
        ));
        f.add_node(Node::new(
            "route",
            "路由",
            NodeKind::AgentRoute {
                decision: "dec".into(),
                done_label: "done".into(),
            },
        ));
        f.add_node(Node::new("tool", "工具", NodeKind::Placeholder { note: "tool".into() }));
        f.add_node(Node::new(
            "observe",
            "观察",
            NodeKind::AgentObserve {
                agent: "agent".into(),
                decision: "dec".into(),
                observation: "tool_out".into(),
                ok: true,
                ms: None,
            },
        ));
        f.add_node(Node::new(
            "finish",
            "交付",
            NodeKind::AgentFinish {
                decision: "dec".into(),
                agent: None,
                json: false,
                into: "out".into(),
            },
        ));
        f.connect(Edge::new("start", "decide"));
        f.connect(Edge::new("decide", "route"));
        f.connect(Edge::labeled("route", "tool", "builtin.file_read"));
        f.connect(Edge::new("tool", "observe"));
        f.connect(Edge::new("observe", "decide"));
        f.connect(Edge::labeled("route", "finish", "done"));

        let opts = RunOptions {
            dry_run: true,
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts).run(&f);
        // 演练不碰模型、也不要求决策变量存在：整条链路应当走完
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert!(report.steps.iter().all(|s| s.message.contains("[演练]") || s.message.contains("占位")));
    }

    fn decision_var(action: &str, label: &str) -> Value {
        let mut m = BTreeMap::new();
        m.insert("action".into(), Value::from(action));
        m.insert("label".into(), Value::from(label));
        m.insert("thought".into(), Value::from(""));
        m.insert("call_id".into(), Value::from(""));
        m.insert("args".into(), Value::Null);
        Value::Map(m)
    }

    #[test]
    fn agent_route_follows_tool_label() {
        let mut f = Flow::new("r", "路由");
        f.add_node(Node::new(
            "route",
            "路由",
            NodeKind::AgentRoute {
                decision: "agent_decision".into(),
                done_label: "done".into(),
            },
        ));
        f.add_node(Node::new("tool", "工具分支", NodeKind::Placeholder { note: "tool".into() }));
        f.add_node(Node::new("finish", "完成", NodeKind::Placeholder { note: "done".into() }));
        f.connect(Edge::labeled("route", "tool", "builtin.http_get"));
        f.connect(Edge::labeled("route", "finish", "done"));

        let mut vars = HashMap::new();
        vars.insert(
            "agent_decision".to_string(),
            decision_var("builtin_http_get", "builtin.http_get"),
        );
        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.steps.len(), 2);
        assert!(report.steps[0].message.contains("builtin.http_get"), "{:?}", report.steps[0]);
        assert_eq!(report.steps[1].label, "工具分支");
    }

    #[test]
    fn agent_route_reports_missing_label() {
        let mut f = Flow::new("r", "路由");
        f.add_node(Node::new(
            "route",
            "路由",
            NodeKind::AgentRoute {
                decision: "agent_decision".into(),
                done_label: "done".into(),
            },
        ));
        f.add_node(Node::new("finish", "完成", NodeKind::Placeholder { note: "done".into() }));
        f.connect(Edge::labeled("route", "finish", "done"));

        let mut vars = HashMap::new();
        vars.insert(
            "agent_decision".to_string(),
            decision_var("builtin_http_get", "builtin.http_get"),
        );
        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        let err = report.error.unwrap_or_default();
        assert!(err.contains("builtin.http_get"), "{err}");
        assert!(err.contains("done"), "错误里要列出可用标签：{err}");
    }

    #[test]
    fn agent_finish_rejects_pending_decision() {
        let mut f = Flow::new("f", "交付");
        f.add_node(Node::new(
            "finish",
            "交付",
            NodeKind::AgentFinish {
                decision: "agent_decision".into(),
                agent: None,
                json: false,
                into: "out".into(),
            },
        ));
        let mut vars = HashMap::new();
        vars.insert(
            "agent_decision".to_string(),
            decision_var("builtin_http_get", "builtin.http_get"),
        );
        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Failed);
        assert!(report.error.unwrap().contains("Agent 还没完成"));
    }

    #[test]
    fn agent_finish_stores_final_answer() {
        let mut f = Flow::new("f", "交付");
        f.add_node(Node::new(
            "finish",
            "交付",
            NodeKind::AgentFinish {
                decision: "agent_decision".into(),
                agent: None,
                json: false,
                into: "out".into(),
            },
        ));
        let mut m = BTreeMap::new();
        m.insert("action".into(), Value::from("done"));
        m.insert("label".into(), Value::from("done"));
        m.insert("thought".into(), Value::from("最终结论"));
        let mut vars = HashMap::new();
        vars.insert("agent_decision".to_string(), Value::Map(m));

        let report = Engine::new(&MockAx::new(), RunOptions::default())
            .with_vars(vars)
            .run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(report.variables.get("out").and_then(|v| v.as_str()), Some("最终结论"));
    }

    #[test]
    fn agent_memory_set_append_get_round_trip() {
        let dir = std::env::temp_dir().join(format!("macrpa-mem-{}", uuid::Uuid::new_v4()));
        let path = dir.join("memory.json").to_string_lossy().to_string();

        let mut f = Flow::new("m", "记忆");
        f.add_node(Node::new(
            "set",
            "写",
            NodeKind::AgentMemory {
                action: "set".into(),
                path: path.clone(),
                key: "偏好".into(),
                value: Some("简洁".into()),
                into: None,
            },
        ));
        f.add_node(Node::new(
            "append",
            "追加",
            NodeKind::AgentMemory {
                action: "append".into(),
                path: path.clone(),
                key: "偏好".into(),
                value: Some("中文".into()),
                into: None,
            },
        ));
        f.add_node(Node::new(
            "get",
            "读",
            NodeKind::AgentMemory {
                action: "get".into(),
                path: path.clone(),
                key: "偏好".into(),
                value: None,
                into: Some("got".into()),
            },
        ));
        f.connect(Edge::new("set", "append"));
        f.connect(Edge::new("append", "get"));

        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&f);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        match report.variables.get("got") {
            Some(Value::List(l)) => {
                assert_eq!(l, &vec![Value::from("简洁"), Value::from("中文")]);
            }
            other => panic!("期望列表，得到 {other:?}"),
        }

        // 跨运行：新引擎 + 新流程，仍能读到同一个键
        let mut g = Flow::new("m2", "记忆读取");
        g.add_node(Node::new(
            "get",
            "读",
            NodeKind::AgentMemory {
                action: "get".into(),
                path,
                key: "偏好".into(),
                value: None,
                into: Some("got2".into()),
            },
        ));
        let report = Engine::new(&MockAx::new(), RunOptions::default()).run(&g);
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        match report.variables.get("got2") {
            Some(Value::List(l)) => assert_eq!(l.len(), 2),
            other => panic!("期望列表，得到 {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
    // ---------------------------------------------------------------- 自定义节点

    /// 一条"跑命令"的自定义节点清单，字段 `text` 是必填的。
    fn echo_def() -> crate::custom_node::CustomNode {
        crate::custom_node::parse(
            r#"[{"id":"echo_it","label":"回声",
                 "fields":[{"key":"text","label":"文本","required":true}],
                 "exec":{"kind":"shell","program":"/bin/echo","args":["$text"],"into":"out"}}]"#,
        )
        .unwrap()
        .remove(0)
    }

    fn custom_flow(id: &str, args: serde_json::Value) -> Flow {
        let mut f = Flow::new("f", "测试");
        f.add_node(Node::new(
            "c",
            "自定义",
            NodeKind::Custom {
                node: id.into(),
                args: args.as_object().cloned().unwrap_or_default(),
            },
        ));
        f
    }

    #[test]
    fn custom_node_runs_the_command_and_stores_stdout() {
        let opts = RunOptions {
            custom_nodes: vec![echo_def()],
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts)
            .run(&custom_flow("echo_it", serde_json::json!({"text": "你好"})));
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        assert_eq!(
            report.variables.get("out"),
            Some(&Value::Str("你好".into())),
            "stdout 要去掉换行后存进 into"
        );
    }

    #[test]
    fn custom_node_unknown_id_lists_what_is_installed() {
        let opts = RunOptions {
            custom_nodes: vec![echo_def()],
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts)
            .run(&custom_flow("nope", serde_json::json!({})));
        let err = report.error.unwrap_or_default();
        // 报错要能自解释：既说清楚缺什么，也告诉用户现在有哪些
        assert!(err.contains("nope"), "{err}");
        assert!(err.contains("echo_it"), "{err}");
        assert!(err.contains("设置"), "{err}");
    }

    #[test]
    fn custom_node_missing_required_field_names_the_label() {
        let opts = RunOptions {
            custom_nodes: vec![echo_def()],
            ..Default::default()
        };
        let report =
            Engine::new(&MockAx::new(), opts).run(&custom_flow("echo_it", serde_json::json!({})));
        let err = report.error.unwrap_or_default();
        assert!(err.contains("文本"), "要报字段的中文名，不是 key：{err}");
    }

    #[test]
    fn custom_node_dry_run_does_not_execute() {
        let opts = RunOptions {
            dry_run: true,
            custom_nodes: vec![echo_def()],
            ..Default::default()
        };
        let report = Engine::new(&MockAx::new(), opts)
            .run(&custom_flow("echo_it", serde_json::json!({"text": "你好"})));
        assert_eq!(report.status, RunStatus::Completed);
        assert!(
            !report.variables.contains_key("out"),
            "演练不该真的跑命令，也不该产出变量"
        );
    }

    #[test]
    fn custom_node_failure_carries_stderr() {
        let def = crate::custom_node::parse(
            r#"[{"id":"boom","label":"炸","exec":{"kind":"shell",
                 "program":"/bin/sh","args":["-c","echo 出错了 >&2; exit 3"]}}]"#,
        )
        .unwrap()
        .remove(0);
        let opts = RunOptions {
            custom_nodes: vec![def],
            ..Default::default()
        };
        let report =
            Engine::new(&MockAx::new(), opts).run(&custom_flow("boom", serde_json::json!({})));
        let err = report.error.unwrap_or_default();
        assert!(err.contains("退出码 3"), "{err}");
        assert!(err.contains("出错了"), "stderr 要带出来，否则用户只能猜：{err}");
    }
}
