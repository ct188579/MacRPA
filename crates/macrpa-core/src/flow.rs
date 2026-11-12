//! 流程模型。
//!
//! 采用 **节点 + 带标签的边** 结构：主结构是 DAG，条件节点通过边标签
//! （`true` / `false` / `error` / `body` / `done`）分流。循环不建模为边，
//! 而是节点内部的子图引用，避免 DAG 上出现回边导致的拓扑排序问题。

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::selector::Selector;
use crate::value::Value;

pub type NodeId = String;

/// 目标应用引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AppRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<i32>,
}

/// 操作目标：一个选择器 + 可选的应用限定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Target {
    /// 人类可读描述，用于日志与错误提示。
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppRef>,
    #[serde(default)]
    pub selector: Selector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Cookie 操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CookieOp {
    /// 导出当前站点的 Cookie 到变量
    Get,
    /// 把变量里的 Cookie 灌进浏览器
    Set,
    /// 清掉当前站点的 Cookie（调试登录流程用）
    Clear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitState {
    Exists,
    NotExists,
    Enabled,
    ValueChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
    Contains,
    StartsWith,
    IsEmpty,
    IsNotEmpty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backoff {
    None,
    Linear,
    Exponential,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetryPolicy {
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_retry_delay")]
    pub delay_ms: u64,
    #[serde(default = "default_backoff")]
    pub backoff: Backoff,
}

fn default_max_attempts() -> u32 {
    1
}
fn default_retry_delay() -> u64 {
    500
}
fn default_backoff() -> Backoff {
    Backoff::Linear
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 1,
            delay_ms: 500,
            backoff: Backoff::Linear,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorPolicy {
    /// 中止整个流程
    Abort,
    /// 记录错误后继续走 error 边
    Continue,
    /// 跳到指定节点
    Goto(NodeId),
}

impl Default for ErrorPolicy {
    fn default() -> Self {
        ErrorPolicy::Abort
    }
}

/// 节点类型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    // ---------- UI 动作 ----------
    Click {
        target: Target,
        /// 屏幕坐标：填了就跳过元素定位，直接"移动光标 → 合成点击"。
        /// 用于选择器命中多个元素、或目标根本没有稳定标识的界面。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        point: Option<crate::geom::Point>,
        #[serde(default = "default_button")]
        button: MouseButton,
        #[serde(default = "default_count")]
        count: u8,
    },
    TypeText {
        target: Target,
        text: String,
        #[serde(default)]
        clear_first: bool,
    },
    ReadText {
        target: Target,
        into: String,
    },
    Press {
        target: Target,
    },
    Scroll {
        target: Target,
        #[serde(default = "default_scroll")]
        delta: f64,
    },
    /// 悬停：把鼠标移到元素中心并停留一会儿。
    ///
    /// 为什么不能只用 `click`：大量菜单是**悬停才展开**的（菜单栏、Office 的
    /// 功能区、网页里的下拉）。AX 的 `AXShowMenu` 只对部分控件有效，
    /// 而"鼠标真的停在那儿"是唯一通吃的做法。
    Hover {
        target: Target,
        /// 停留毫秒。太短有些应用来不及弹出菜单，默认 400ms
        #[serde(default = "default_hover_ms")]
        dwell_ms: u64,
    },
    /// 拖拽：从起点元素拖到另一个元素，或拖到屏幕坐标。
    ///
    /// 中间必须**分步移动**：一步跳到终点会被多数应用当成"点击后光标移开"，
    /// 拖拽根本不触发。步数与间隔按 `duration_ms` 均分。
    Drag {
        from: Target,
        /// 终点元素（与 `to_point` 二选一，两个都给时以元素为准）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Target>,
        /// 终点屏幕坐标（元素留空时用）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_point: Option<crate::geom::Point>,
        /// 整个拖动过程的时长，默认 600ms
        #[serde(default = "default_drag_ms")]
        duration_ms: u64,
    },
    /// 发送按键。发给**当前焦点应用**，不指定目标元素 ——
    /// 真实操作顺序就是"先点击输入框，再按回车"，照抄这个顺序即可。
    ///
    /// `combo` 语法：`修饰键+键名`，如 `return`、`tab`、`cmd+s`、`ctrl+a`、`down`。
    /// 语法与键码映射见 [`crate::keys`]。
    Key {
        combo: String,
        #[serde(default = "default_count")]
        count: u8,
    },
    WaitFor {
        target: Target,
        #[serde(default = "default_wait_state")]
        state: WaitState,
        #[serde(default = "default_timeout")]
        timeout_ms: u64,
    },
    /// 通用等待：表达式为真就往下走，超时按错误策略处理。
    ///
    /// 与 [`NodeKind::WaitFor`] 的分工：那个等的是 **AX 元素**（界面自动化），
    /// 这个等的是**任意条件**——文件出现、变量到阈值、端口能连、时间过了几点。
    /// 没有它，用户得摆 `loop` + `condition` + `compute` 三个节点围一个圈。
    WaitUntil {
        /// 表达式，如 `file_exists("$out")`、`$retry > 3`、`file_size("$p") > 0`
        expr: String,
        #[serde(default = "default_wait_until_timeout")]
        timeout_ms: u64,
        /// 轮询间隔；太密会空转 CPU，太疏会拖慢整个流程
        #[serde(default = "default_wait_interval")]
        interval_ms: u64,
    },
    /// 固定延时：只等一段时间，不看界面也不看条件。
    ///
    /// 与 [`NodeKind::WaitFor`] / [`NodeKind::WaitUntil`] 的分工：那两个等的是
    /// "某个东西变成某个样子"，这里是纯节拍——点完之后给应用留出渲染时间。
    /// `seconds` 用字符串是为了支持 `$变量` 与小数（如 `0.5`）。
    Sleep {
        seconds: String,
    },
    /// 前置断言：执行前确认前置条件，失败则给出明确原因。
    Assert {
        target: Target,
        #[serde(default = "default_wait_state")]
        state: WaitState,
    },

    /// Android 手机操作。具体节点由 `action` 字段区分，设备通过 ADB serial 选择。
    Android {
        action: String,
        #[serde(default)]
        device: String,
        #[serde(default)]
        package: String,
        #[serde(default)]
        by: String,
        #[serde(default)]
        selector: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        x: i32,
        #[serde(default)]
        y: i32,
        #[serde(default)]
        x2: i32,
        #[serde(default)]
        y2: i32,
        #[serde(default = "default_android_swipe_ms")]
        duration_ms: u64,
        #[serde(default)]
        keycode: String,
        #[serde(default)]
        path: String,
        #[serde(default)]
        into: String,
        #[serde(default = "default_android_timeout_ms")]
        timeout_ms: u64,
    },

    // ---------- 数据 ----------
    SetVar {
        name: String,
        value: Value,
    },
    Compute {
        name: String,
        expr: String,
    },
    /// 正则提取：从一段文本里按正则取出字段。
    ///
    /// 数据采集绕不开这一步——网页正文、接口返回、日志里扒字段，用表达式
    /// 拼 `split`/`index_of` 既难写又难读。这里直接给正则，命名组自动变成字段。
    ///
    /// 结果形状（按"有没有命名组"决定，不做两套开关）：
    /// - 有命名组 + `all=false` → 一个对象 `{title: "…", id: "…"}`
    /// - 有命名组 + `all=true`  → 对象数组 `[{…}, {…}]`
    /// - 无命名组 + `all=false` → 字符串（有捕获组取第 1 组，否则取整个匹配）
    /// - 无命名组 + `all=true`  → 字符串数组
    RegexExtract {
        /// 待匹配的文本，支持 `$变量`
        text: String,
        /// 正则。Rust 语法（不支持反向引用与环视）
        pattern: String,
        /// 取全部匹配（默认只取第一处）
        #[serde(default)]
        all: bool,
        #[serde(default)]
        ignore_case: bool,
        into: String,
    },
    /// 表格变换：过滤 / 排序 / 去重 / 选列 / 分组 / 内连接。
    ///
    /// 读表格之后、写表格之前的那一步。没有它，"筛出金额大于 1000 的行"
    /// 只能用 `loop` + `condition` 手搓，或者在 AI 节点里让模型改数据——
    /// 同一个变换每次跑出来可能不一样。
    TableTransform {
        /// 输入表格变量名
        source: String,
        /// filter / sort / dedupe / select / group / join
        op: String,
        /// 过滤条件（filter），`$row.列名` 引用当前行
        #[serde(default)]
        condition: String,
        /// 主列：sort / dedupe / group 的列名，join 的左键
        #[serde(default)]
        column: String,
        /// select 要保留的列（逗号分隔）；join 时是右表要带的列（留空 = 全部）
        #[serde(default)]
        columns: String,
        /// sort 是否升序
        #[serde(default = "default_true")]
        ascending: bool,
        /// group 的聚合方式：count / sum / avg / min / max
        #[serde(default)]
        agg: String,
        /// group 的聚合列（count 可留空）
        #[serde(default)]
        value_column: String,
        /// join 的右表变量名
        #[serde(default)]
        other: String,
        /// join 的右表键（留空 = 与 `column` 同名）
        #[serde(default)]
        right_column: String,
        into: String,
    },

    // ---------- 控制流 ----------
    Condition {
        left: String,
        op: CompareOp,
        right: String,
        /// 表达式模式：填了就优先用它，`left/op/right` 忽略。
        /// 留着老字段是为了不破坏已有流程文件（旧 JSON 反序列化仍然成立）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expr: Option<String>,
    },
    Loop {
        #[serde(default)]
        count: Option<u32>,
        #[serde(default)]
        over: Option<String>,
        body_entry: NodeId,
    },
    /// 跳出**最内层**循环，从循环节点的普通出边继续。
    ///
    /// 之前只能靠 `condition` 绕开剩余轮次，嵌套循环里想提前收工做不到。
    Break,
    /// 直接进入下一轮（跳过循环体剩下的节点）。
    Continue,

    // ---------- 系统 ----------
    Shell {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        into: Option<String>,
    },
    AppleScript {
        script: String,
        #[serde(default)]
        into: Option<String>,
    },
    Http {
        #[serde(default = "default_method")]
        method: String,
        url: String,
        #[serde(default)]
        body: Option<String>,
        /// 每行一个 `Name: Value`
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<String>,
        into: String,
        /// 超时上限（秒）。下载大文件 / 慢接口时加大；SSE 模式下是**总预算**
        #[serde(default = "default_http_timeout", skip_serializing_if = "is_default_http_timeout")]
        timeout_secs: u64,
        /// 响应字节存成文件（下载图片/视频/附件用）。填了就不把 body 进变量，
        /// 变量里存的是落盘路径
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_to: Option<String>,
        /// request（普通请求）/ sse（流式订阅，收到 max_events 条或到预算为止）
        #[serde(default = "default_http_mode", skip_serializing_if = "is_default_http_mode")]
        mode: String,
        /// SSE 模式：最多收多少条事件就提前收手
        #[serde(default = "default_max_events", skip_serializing_if = "is_default_max_events")]
        max_events: u32,
    },
    /// m3u8（HLS）下载：解析播放列表、并发拉分片、AES-128 解密，拼成单个文件。
    ///
    /// 纯本地实现，不经过任何第三方解析服务：m3u8 就是一份文本清单，
    /// 分片也是普通 HTTP GET。DRM 流（SAMPLE-AES / FairPlay）会直接报错。
    M3u8 {
        /// master 或媒体播放列表地址，支持 `$变量`
        url: String,
        /// 保存路径（支持 `~` / `$变量`）；给成目录则按时间自动命名
        output: String,
        /// best / smallest / 720p；地址直接是媒体列表时无意义
        #[serde(default = "default_m3u8_quality", skip_serializing_if = "is_default_m3u8_quality")]
        quality: String,
        /// 同时下载的分片数
        #[serde(default = "default_m3u8_concurrency", skip_serializing_if = "is_default_m3u8_concurrency")]
        concurrency: u32,
        /// 每行一个 `Name: Value`，用于 Referer / User-Agent / Cookie 防盗链
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<String>,
        /// 下完用本机 ffmpeg 无损转封装成 mp4（需要装 ffmpeg）
        #[serde(default)]
        remux: bool,
        /// 单片请求超时（秒）
        #[serde(default = "default_m3u8_timeout", skip_serializing_if = "is_default_m3u8_timeout")]
        timeout_secs: u64,
        /// 输出文件路径存进这个变量
        into: String,
    },
    /// WebSocket 一次会话：连接 →（可选）发一条 → 收 N 条 → 断开。
    ///
    /// 设计成一次会话而不是长驻订阅：流程要"能跑完"，持续监听交给
    /// 定时触发反复跑。收到的消息以 JSON 数组存进 `into`
    /// （`[{"kind":"text","text":"..."}]`）。
    Ws {
        url: String,
        /// 连接后先发的一条文本（可空 = 只收不发）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// 最多收几条
        #[serde(default = "default_ws_max", skip_serializing_if = "is_default_ws_max")]
        max_messages: u32,
        /// 总预算（秒）：连接 + 收消息都在这个时间内
        #[serde(default = "default_ws_timeout", skip_serializing_if = "is_default_ws_timeout")]
        timeout_secs: u64,
        into: String,
    },
    /// SSH 远程执行：用系统 ssh 客户端在远端机器跑一条命令，stdout 存进 `into`。
    ///
    /// 走 CLI 而不是内嵌 SSH 库：密钥 / agent / `~/.ssh/config` / ProxyJump
    /// 全部直接继承用户现有配置。密码留空 = 走密钥认证；填了密码则通过
    /// SSH_ASKPASS 注入（0600 临时脚本，不进 argv，用完即删）。
    Ssh {
        host: String,
        #[serde(default = "default_ssh_port")]
        port: u16,
        /// 留空 = 当前用户名
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        /// 密码认证（SSH_ASKPASS 注入）；留空 = 走密钥 / agent
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
        /// 要执行的命令，支持 $变量
        command: String,
        /// 总预算（秒）：连接 + 远端执行
        #[serde(default = "default_ssh_timeout", skip_serializing_if = "is_default_ssh_timeout")]
        timeout_secs: u64,
        /// stdout 存入的变量（stderr 只在失败时出现在错误信息里）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 启动指定 App。
    ///
    /// 它不是 UI 动作（没有目标元素），但决定了后续 UI 动作能操作谁 ——
    /// 配合 `AppRef.bundle_id`，就能写"打开微信 → 点通讯录"这种不依赖 pid 的流程。
    OpenApp {
        bundle_id: String,
        /// `.app` 路径，`open -b` 找不到时兜底
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// 等 App 出现在进程列表里的上限。0 = 只发启动命令不等
        #[serde(default = "default_app_wait")]
        wait_ms: u64,
        /// 等"窗口真的画出来"的上限（秒）。
        ///
        /// `wait_ms` 等到的是**进程出现**，窗口常要再过几秒——旧版这里只能
        /// 让用户在后面手动补一个 `wait_for`。默认 10 秒，轮询 300ms，等到
        /// 就提前继续；0 = 关掉（旧行为）。超时**不算失败**：有的 App 就是
        /// 无窗口的（菜单栏工具、后台服务），等满然后照跑。
        #[serde(default = "default_window_wait")]
        wait_window_secs: u64,
        /// 把 pid 存到这个变量里，后续节点可用 `$名字`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    FileOp {
        op: String,
        from: String,
        #[serde(default)]
        to: Option<String>,
    },
    /// 局域网共享：把文件 / 文件夹共享给同一 Wi-Fi 下的手机、平板、另一台电脑。
    ///
    /// 共享服务跑在应用进程里（core 的 `share` 模块持有全局会话），流程结束后
    /// 链接仍然有效——「跑完流程，掏出手机扫码拿文件」才成立。要收回链接就再跑
    /// 一个 `stop` 动作，或退出应用。
    ///
    /// `paths` 每项支持 `$变量`：先 `http` 下载到 `$保存路径`，再共享它，
    /// 是最常见的用法。
    LanShare {
        /// start / stop
        #[serde(default = "default_share_action")]
        action: String,
        /// 要共享的文件或文件夹（每行一个）
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        /// start 时把访问地址存进这个变量
        #[serde(default = "default_share_into")]
        into: String,
    },
    /// 系统剪贴板：读 / 写 / 清空（pbpaste / pbcopy，文本）。
    Clipboard {
        #[serde(default = "default_clip_action")]
        action: String,
        /// set 时的文本；get/clear 留空
        #[serde(default)]
        text: Option<String>,
        /// get 时存入的变量
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 系统控制：音量 / 静音 / 亮度 / 锁屏 / 深色模式。
    ///
    /// 每个动作都是一条独立的 osascript / 命令，失败原因原样上报——
    /// 权限类失败（辅助功能、自动化）在错误文案里给出路。
    SysControl {
        #[serde(default = "default_sys_action")]
        action: String,
        /// volume_set 的音量（0–100）、brightness 步数；其他动作留空
        #[serde(default)]
        value: Option<String>,
        /// volume_get 时存入的变量
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 系统信息（只读）：前台 App / 电池 / 磁盘 / 内存 / Wi-Fi / 屏幕。
    ///
    /// 与 [`NodeKind::SysControl`] 互补——那个只能写。有了这个，流程才能
    /// 「看情况办事」：电量低于 20% 跳过重活、磁盘不足先清缓存、
    /// 前台不是目标 App 就先切过去。
    SysInfo {
        /// all / front_app / battery / disk / memory / wifi / screen
        #[serde(default = "default_sysinfo_what")]
        what: String,
        /// 结果（键值对）存进这个变量
        #[serde(default = "default_sysinfo_into")]
        into: String,
    },
    /// 目录对比：先 snapshot 记住一份清单，之后 compare 找出新增/修改/删除。
    ///
    /// 两段式而不是"自动记住上次"：快照存进变量，由流程作者决定
    /// 隔多久、隔哪些节点再比，比隐式状态可预期得多。
    FileDiff {
        #[serde(default = "default_diff_action")]
        action: String,
        dir: String,
        /// compare 时从哪个变量读快照（snapshot 时忽略）
        #[serde(default)]
        baseline: Option<String>,
        /// snapshot 存快照 / compare 存差异表格的变量名
        into: String,
    },
    /// 桌面唤醒（`caffeinate`）：在指定时长内阻止 Mac 睡眠 / 熄屏。
    ///
    /// 语义是**阻塞**到时长结束——这正是"保持唤醒"的本意：流程后面的节点
    /// 需要机器一直醒着，节点本身就是那段时间的"守夜人"。
    /// 走系统自带的 `caffeinate`，无需额外权限。
    KeepAwake {
        /// 保持唤醒的秒数，支持 `$变量`。上限 24 小时（86400）
        #[serde(default = "default_keep_awake")]
        seconds: String,
        /// true = 只保持屏幕亮（`-d`）；false = 同时阻止系统睡眠（`-dims`）
        #[serde(default = "default_true")]
        keep_display: bool,
    },
    /// 电源动作：息屏 / 睡眠 / 关机 / 重启 / 注销。
    ///
    /// 全部走系统自带命令，零依赖、零 sudo：`shutdown -h now` 要 root，
    /// 所以关机 / 重启 / 注销都走 Apple 事件（System Events），
    /// 首次运行会弹一次「自动化」授权。
    ///
    /// `delay_secs` 让「跑完剩下的节点，N 秒后关机」写得出来——延迟执行交给
    /// detach 的 `sh`（节点立刻返回），代价是拿不到退出码。
    Power {
        /// display_sleep / sleep / shutdown / restart / logout
        #[serde(default = "default_power_action")]
        action: String,
        /// 延迟秒数，支持 `$变量`；空 / 0 = 立刻。上限 24 小时
        #[serde(default)]
        delay_secs: String,
    },
    /// 窗口管理：激活 / 移动 / 缩放 / 最大化 / 全屏 / 最小化 / 关闭 / 置于最前 / 读信息。
    ///
    /// 为什么需要它：相对坐标点击一旦窗口被挪动就全废，而"把窗口摆到固定位置
    /// 再截图/点击"是桌面自动化最常见的前置动作。全部走 AX 的窗口属性与
    /// 标准按钮（`AXPosition` / `AXSize` / `AXFullScreen` / `AXZoomButton`），
    /// 不需要额外的系统权限。
    Window {
        #[serde(default = "default_window_action")]
        action: String,
        /// bundle id / 应用名 / pid，支持 `$变量`
        app: String,
        #[serde(default)]
        x: Option<String>,
        #[serde(default)]
        y: Option<String>,
        #[serde(default)]
        w: Option<String>,
        #[serde(default)]
        h: Option<String>,
        /// 只操作标题包含该文本的窗口；留空 = 该应用的聚焦窗口
        #[serde(default)]
        title: Option<String>,
        /// info 动作把窗口信息（title/x/y/w/h/fullscreen）存进这个变量
        #[serde(default)]
        into: Option<String>,
    },
    /// Mac 原生文件操作：清倒废纸篓 / 压缩 / 解压 / 移入废纸篓 / Finder 显示。
    ///
    /// 与「文件操作」（`file_op`，纯 Rust fs）的分工：这里的每个动作都是
    /// 一条**系统自带命令行工具**（ditto / tar / open / osascript），
    /// 能处理 Finder 语义（废纸篓、资源 fork、元数据），错误原样上报。
    MacUtil {
        #[serde(default = "default_mac_action")]
        action: String,
        /// 输入路径（zip / unzip / tar_gz / untar_gz / trash / reveal 的源）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<String>,
        /// 输出路径（zip 的 .zip、unzip / untar_gz 的目标目录、tar_gz 的 .tar.gz）。
        /// 留空 = 与输入同目录按规则推断
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        /// 结果摘要（输出路径等）存进这个变量
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 截屏。
    ///
    /// ⚠️ 已知问题（macOS 26 / Tahoe）：系统截图接口有变更，截出来的图可能
    /// 只有桌面壁纸与菜单栏、看不到应用窗口——文件正常生成、尺寸也正常，
    /// 只是内容是空的。底层 `screencapture` 走的是 `CGWindowListCreateImage`
    /// 系列，正是 Apple 在 26 上改掉的那批 API；官方替代是 ScreenCaptureKit
    /// （见 `macrpa-platform::sck`），但那条路径目前尚未验证通过。
    /// 用户侧的绕法写在节点属性面板的 note 里（`nodeCatalog.ts` 的 screenshot）。
    Screenshot {
        into: String,
        /// 存到哪个文件。留空 = 自动落到临时目录（`macrpa-<uuid>.png`）。
        ///
        /// 只在 `target = file` 时生效。支持 `~` 与 `$变量`，父目录不存在会自动建。
        /// 指向一个**已存在的目录**时，按该目录 + 自动文件名存（手填目录比报错有用）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default)]
        region: Option<crate::geom::Rect>,
        /// 截图前等待的秒数（`screencapture -T`）。等菜单展开、动画结束都用它
        #[serde(default)]
        delay_secs: u64,
        /// 指定显示器序号（`screencapture -D`，1 = 主屏）。留空 = 全部显示器
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display: Option<u32>,
        /// 截图里包含鼠标指针（`screencapture -C`）
        #[serde(default)]
        cursor: bool,
        /// `file`（默认，存文件并写变量）或 `clipboard`（直接进剪贴板，不产生文件）
        #[serde(default = "default_shot_target")]
        target: String,
    },
    /// 运行 Shortcuts.app 里的快捷指令（`shortcuts` 命令，macOS 12+）。
    ///
    /// 与「AppleScript」的分工：快捷指令是用户在系统里已经攒好的自动化资产，
    /// 这个节点只负责点名调用，不用把逻辑重写一遍脚本。
    Shortcuts {
        /// `run` / `list`
        #[serde(default = "default_shortcuts_action")]
        action: String,
        /// 快捷指令名称（与 Shortcuts.app 里显示的完全一致），支持 `$变量`
        #[serde(default)]
        name: String,
        /// 传给快捷指令的输入：文件路径或纯文本（`shortcuts run -i`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<String>,
        /// 把快捷指令的输出写进这个文件（`shortcuts run -o`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        /// 标准输出内容 / 指令名列表存进这个变量
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
        /// 超时秒数；0 = 一直等（快捷指令里可能有下载、等待）
        #[serde(default = "default_shortcut_timeout")]
        timeout_secs: u64,
    },
    /// Spotlight 搜索（`mdfind`）：走系统索引，比遍历目录快几个数量级，还能搜正文。
    Spotlight {
        query: String,
        /// `name` / `content` / `tag` / `raw`（raw = 原样当 mdfind 查询表达式用）
        #[serde(default = "default_spotlight_mode")]
        mode: String,
        /// 限定目录（`mdfind -onlyin`）。留空 = 整台机器
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        #[serde(default = "default_spotlight_limit")]
        limit: u32,
        /// 结果文件路径列表
        into: String,
    },
    /// 本地语音朗读（`say`），不消耗任何 API 额度。
    Say {
        text: String,
        /// 音色名（`say -v '?'` 可查）。留空 = 系统默认音色
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
        /// 语速（词/分钟）。留空或 0 = 系统默认
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rate: Option<u32>,
    },
    /// 识别图片里的文字（macOS Vision，离线）。
    ///
    /// 输入是**文件路径**而不是内存图像：上游通常是「截图」节点，
    /// 而且失败时用户能直接打开那张图看，比"识别结果不对"好排查得多。
    Ocr {
        path: String,
        /// 识别语言，逗号分隔（`zh-Hans,en-US`）。留空 = 交给系统判断。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        langs: Option<String>,
        /// 快速模式：快 2–3 倍，小字更容易错
        #[serde(default)]
        fast: bool,
        into: String,
        /// 把每行的置信度也存成一个表格（text / confidence）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines_into: Option<String>,
    },

    // ---------- 人机协作 ----------
    Notify {
        title: String,
        body: String,
    },
    /// 通过 Bark 把通知推送到 iPhone（`https://api.day.app/{key}/`）。
    ///
    /// 与「通知」节点（本地 osascript）互补：Bark 走公网，能把"跑完了/报错了"
    /// 推到手机上，适合无人值守的定时流程。key 是 Bark App 里给的设备 key。
    Bark {
        key: String,
        /// 标题（Bark 支持 title，可为空）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        body: String,
        /// 分组名：同组消息在通知中心折叠
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        /// 点击通知跳转的 URL
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// active / timeSensitive / passive
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<String>,
        /// 声音名（如 alarm / bell），留空用默认
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sound: Option<String>,
    },
    /// 推送到群机器人（企业微信 / 飞书 / 钉钉 / Slack）。
    ///
    /// 地址存在设置里，节点只存通道 id —— webhook 地址本身就是凭证
    /// （企业微信的 `key=`、Slack 的 `/services/T…`），写进流程文件等于
    /// 跟着导出分享一起泄露。`channel` 留空且只配了一个通道时用它。
    Webhook {
        #[serde(default)]
        channel: String,
        /// 标题；四家的 text 类型都没有富文本标题，会并成正文第一行
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        body: String,
    },
    /// 人工接管：暂停流程，等用户手动完成（验证码/扫码/支付确认）。
    Human {
        message: String,
        #[serde(default)]
        timeout_ms: Option<u64>,
    },

    // ---------- 数据 ----------
    /// 访问数据库（SQLite / MySQL / PostgreSQL，走系统 CLI）。
    ///
    /// `query` 返回表格存进变量，`exec` 执行写操作返回影响行数。
    /// 密码不进 argv（MySQL 走 `--defaults-extra-file`、psql 走环境变量）。
    Database {
        #[serde(default = "default_db_kind")]
        kind: crate::database::DbKind,
        /// sqlite：.db 路径；mysql/psql：`host[:port]/database`
        conn: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
        /// query / exec
        #[serde(default = "default_db_action")]
        action: String,
        sql: String,
        /// query 的结果存进这个变量（exec 时忽略）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },

    // ---------- 扩展 ----------
    SubFlow {
        flow_id: String,
    },
    /// Notion 集成（官方 REST API）：查数据库 / 建页面 / 追加内容块 / 读页面。
    ///
    /// token 用集成 token（Integrations 页面生成），节点里填或走环境变量
    /// `NOTION_TOKEN`。结果 JSON 原样存进 `into`，下游 AI / 表格节点继续加工。
    Notion {
        /// query_db / create_page / append_blocks / retrieve
        #[serde(default = "default_notion_action", skip_serializing_if = "is_default_notion_action")]
        action: String,
        /// 集成 token；留空则读环境变量 NOTION_TOKEN
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        /// 数据库 / 页面 / 块 ID（从链接里拷的那串 32 位 ID）
        target: String,
        /// 请求体 JSON（query 的筛选排序 / page 的 parent+properties / blocks 的 children）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<String>,
        into: String,
        #[serde(default = "default_http_timeout", skip_serializing_if = "is_default_http_timeout")]
        timeout_secs: u64,
    },
    /// 调一个聚合 API（10 个免鉴权接口 + ALAPI 的短视频解析），
    /// JSON 响应存变量，图片响应（二维码 / Picsum）落盘。
    /// 详见 `freeapi::APIS`。
    FreeApi {
        /// 接口短标识，见 `freeapi::APIS`
        api: String,
        /// 每行一个 `name=value`；`{路径}` 参数写同名条目即可
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        params: Vec<String>,
        into: String,
        /// 图片类接口（qrcode / picsum）的落盘路径，必填
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_to: Option<String>,
        /// ALAPI token；留空则读环境变量 `ALAPI_TOKEN`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        /// 额外字段存进的变量（如短视频直链 data.video_url）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url_into: Option<String>,
        #[serde(default = "default_http_timeout", skip_serializing_if = "is_default_http_timeout")]
        timeout_secs: u64,
    },
    /// 百度翻译（通用文本翻译 / 大模型翻译），译文存进变量。
    ///
    /// 和 `free_api` 的区别不只是接口：这里**不在节点里存凭证**。
    /// APPID / 密钥统一从设置读（[`crate::baidu::BaiduConfig`]），
    /// 因为翻译节点是最常被导出分享的一类——凭证写进流程文件等于泄露。
    BaiduTranslate {
        /// `nmt` = 通用文本翻译，`llm` = 大模型翻译（默认 nmt，认不出来按 nmt）
        #[serde(default = "default_baidu_mode")]
        mode: String,
        /// 要翻译的文本，支持 `$变量`
        q: String,
        /// 源语言代码（`auto` = 自动检测）
        #[serde(default = "default_lang_auto")]
        from: String,
        /// 目标语言代码（不能是 auto）
        #[serde(default = "default_lang_zh")]
        to: String,
        /// 翻译指令（仅大模型翻译），如「采用学术风格翻译」
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        into: String,
        #[serde(default = "default_http_timeout", skip_serializing_if = "is_default_http_timeout")]
        timeout_secs: u64,
    },
    /// 图片转 base64（**本地做**，不经过任何第三方）。
    ///
    /// 原来这是个免费 API 接口（test.harumoe.cn），2026-10 实测整站不通。
    /// 换成自己算之后反而更好：不用把用户的图片上传给别人、不受接口寿命影响、
    /// 大图也不会卡在别人家的限速上。
    ///
    /// 典型用途：把图片塞进 HTML / Markdown、给需要 base64 的接口传参、
    /// 存进表格里做比对。
    ImgBase64 {
        /// 本地路径或 http(s) 网址，支持 `$变量` 与 `~`
        source: String,
        /// 加 `data:image/png;base64,` 前缀（直接能放进 `<img src>`）
        #[serde(default)]
        data_uri: bool,
        #[serde(default = "default_b64_into")]
        into: String,
    },
    /// 调一次大模型（OpenAI 兼容端点），把结果存进变量。
    ///
    /// 只做"一段文本进、一段文本出"，不做工具调用、不做多轮对话——
    /// RPA 里的 AI 用途九成是"从这坨文本里抽字段 / 分类 / 改写"，
    /// 而多轮对话状态一多，流程就没法复现了。
    Ai {
        /// 系统提示词：定角色和输出格式
        #[serde(default, skip_serializing_if = "Option::is_none")]
        system: Option<String>,
        prompt: String,
        /// 附加材料（通常是上游节点读到的文本），接在提示词后面一起发
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<String>,
        into: String,
        /// 要求模型只输出 JSON 对象，并把结果按结构存进变量（`$x.字段` 可用）
        #[serde(default)]
        json: bool,
        /// 覆盖设置里的默认模型（便宜模型跑分类、强模型跑抽取）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temperature: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_tokens: Option<u32>,
        /// 自定义请求参数（JSON 对象字符串），深合并进请求体。
        /// 厂商的可选字段（seed / top_p / thinking / watermark…）都靠它透传。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra: Option<String>,
    },
    /// AI 生图（OpenAI 兼容 `/images/generations`），图片存成本地文件。
    ///
    /// 存文件而不是存 base64 进变量：变量是给后续节点"读"的，
    /// 一张 1 MB 的图塞进内存变量毫无用处，还会把运行日志撑爆。
    /// 路径存进 `into`，下游截图展示 / 文件操作 / 通知都能直接用。
    AiImage {
        prompt: String,
        /// 留空 = 用设置里的默认生图模型
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// 如 `1024x1024`；留空 = 端点默认
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// 图片保存路径（目录不存在会创建）
        into: String,
        /// 自定义请求参数（JSON 对象字符串），深合并进请求体
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra: Option<String>,
    },
    /// AI 文生视频（OpenAI `/videos` 协议，Sora 兼容端点），MP4 存成本地文件。
    ///
    /// 视频是"提交任务 → 轮询 → 下载"三段式，普遍要等 1–5 分钟，
    /// 所以 `poll_secs` 默认给到 10 分钟；任务在端点侧不会白跑，
    /// 超时后重跑同一节点多数情况能接上。
    AiVideo {
        prompt: String,
        /// 留空 = 用默认视频模型（或环境变量 MACRPA_AI_VIDEO_MODEL）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// 秒；留空 = 端点默认
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration: Option<u64>,
        /// 如 `1080x1080` / `720x1280`；留空 = 端点默认
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// 轮询上限秒
        #[serde(default = "default_video_poll", skip_serializing_if = "is_default_video_poll")]
        poll_secs: u64,
        /// MP4 保存路径（目录不存在会创建）
        into: String,
        /// 自定义请求参数（JSON 对象字符串），深合并进请求体；
        /// 百炼这类把可选项放在 parameters 里的，写 {"parameters":{...}} 即可
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra: Option<String>,
    },
    /// AI 批量处理表格：逐行调一次模型，把结果写回一列。
    ///
    /// 解决"100 行数据要调 100 次 AI"这个最高频场景：循环节点虽然能做，
    /// 但每轮手写绑定变量、写回表格、失败中断都很啰嗦。这里一次配置完成，
    /// 行数据自动绑定成 `$row`，提示词里写 `$row.标题` 即可。
    ///
    /// 串行调用（RPA 的节奏，也避免把端点打到限流）；每行之间检查「停止」。
    AiBatch {
        /// 来源表格变量
        source: String,
        /// 提示词模板，每行渲染一次（`$row.列名`、其他 `$变量` 都可插值）
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        system: Option<String>,
        /// 结果列名；表里已有同名列就覆盖，否则追加到末尾
        #[serde(default = "default_ai_batch_column", skip_serializing_if = "is_default_ai_batch_column")]
        column: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// 只处理前 N 行（空/0 = 全部）——先小批量试跑再放开
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// 单行失败时记成「[失败] 原因」并继续，而不是整批中断
        #[serde(default)]
        skip_errors: bool,
        /// 处理后的完整表格存进这个变量
        into: String,
    },
    /// JSON 解析 / 取值：把 JSON 文本（或已是对象/列表的变量）按路径取出一个值。
    ///
    /// 以前这类需求只能塞进 JS 节点，但 JS 节点门槛高、不利于分享。
    /// 路径用点分：`data.items.0.name`，数字段表示数组下标；留空 = 整个 JSON。
    /// `table=true` 时把「对象数组」转成表格，直接接表格变换 / 循环节点。
    JsonParse {
        /// JSON 所在变量（字符串会被解析；Map/List/Table 直接使用）
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// 取到的值若是对象数组，转成表格
        #[serde(default)]
        table: bool,
        into: String,
    },
    // ---------- Agent ----------
    /// 一体化 Agent：一个节点内跑完「模型 → 调工具 → 观察 → 再模型」。
    ///
    /// 与「AI 对话」的分工：那个只做一段文本进、一段文本出；
    /// 这个会真的调工具（MCP / 内置），所以**必须有白名单和步数上限**——
    /// 否则既不可复现，也不安全。
    Agent {
        /// 任务目标，支持 `$变量`
        goal: String,
        /// 初始资料（网页正文、表格摘要、上一步结果），支持 `$变量`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<String>,
        /// 工具白名单，每行 `服务.工具` / `服务.*` / `builtin.http_get`。
        /// **留空 = 不开放任何工具**（纯推理）
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tools: Vec<String>,
        /// 最多几轮，默认 8，上限 30
        #[serde(default = "default_agent_steps", skip_serializing_if = "is_default_agent_steps")]
        max_steps: u32,
        /// 允许调用被标记为"可能修改外部状态"的工具。
        /// 默认关：Agent 只能读，写操作交给人工审批后的普通节点
        #[serde(default)]
        allow_destructive: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temperature: Option<f64>,
        /// 要求最终答案是 JSON 对象（按结构存进变量）
        #[serde(default)]
        json: bool,
        into: String,
        /// 轨迹表（step/thought/action/args/observation/ok/ms）；留空不记录
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trace_into: Option<String>,
    },
    /// 可视化 Agent 第 1 步：初始化目标、工具白名单、草稿本与轨迹表。
    AgentStart {
        goal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tools: Vec<String>,
        #[serde(default = "default_agent_steps", skip_serializing_if = "is_default_agent_steps")]
        max_steps: u32,
        #[serde(default)]
        allow_destructive: bool,
        #[serde(default = "default_agent_var", skip_serializing_if = "is_default_agent_var")]
        into: String,
        #[serde(default = "default_agent_trace", skip_serializing_if = "is_default_agent_trace")]
        trace_into: String,
    },
    /// 可视化 Agent 第 2 步：让模型基于草稿本决定下一步（调哪个工具 / 直接回答）。
    AgentDecide {
        #[serde(default = "default_agent_var", skip_serializing_if = "is_default_agent_var")]
        agent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temperature: Option<f64>,
        #[serde(default = "default_agent_decision", skip_serializing_if = "is_default_agent_decision")]
        into: String,
    },
    /// 可视化 Agent 第 3 步：按决策里的 `action` 把流程路由到对应工具分支。
    /// 完成时走标签 `done_label`（默认 `done`），没接就落到无条件边。
    AgentRoute {
        #[serde(default = "default_agent_decision", skip_serializing_if = "is_default_agent_decision")]
        decision: String,
        #[serde(default = "default_done_label", skip_serializing_if = "is_default_done_label")]
        done_label: String,
    },
    /// 可视化 Agent 第 4 步：把工具结果写回草稿本与轨迹表，然后连回 Agent 决策。
    AgentObserve {
        #[serde(default = "default_agent_var", skip_serializing_if = "is_default_agent_var")]
        agent: String,
        #[serde(default = "default_agent_decision", skip_serializing_if = "is_default_agent_decision")]
        decision: String,
        /// 工具结果所在变量（MCP 节点的 into）
        observation: String,
        /// 工具是否成功；失败时写进草稿本的是「[失败] …」
        #[serde(default = "default_true")]
        ok: bool,
        /// 本次工具耗时（毫秒），只用于轨迹表
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ms: Option<u64>,
    },
    /// 可视化 Agent 第 5 步：交付最终答案，可选 JSON 结构校验。
    AgentFinish {
        #[serde(default = "default_agent_decision", skip_serializing_if = "is_default_agent_decision")]
        decision: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default)]
        json: bool,
        into: String,
    },
    /// 子 Agent：把一条已保存的流程当"专家"调用，输入输出都走变量。
    AgentHandoff {
        flow_id: String,
        /// 传给子流程的输入，每行 `name=value`（也接受一个 JSON 对象）
        #[serde(default)]
        input: String,
        /// 子流程跑完后从哪个变量取结果
        output: String,
        into: String,
    },
    /// Agent 长期记忆：跨运行读写一个本地 JSON 键值文件。
    AgentMemory {
        #[serde(default = "default_memory_action", skip_serializing_if = "is_default_memory_action")]
        action: String,
        #[serde(default = "default_memory_path", skip_serializing_if = "is_default_memory_path")]
        path: String,
        key: String,
        /// set / append 的值；支持 `$变量`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 向量知识库：把文本变向量存进本地库（write），或用余弦相似度检索（query）。
    ///
    /// 给 AI 对话节点喂知识用的：先把产品手册 / FAQ 分段写进库，
    /// 运行时用用户的问题检索出最相关的几条，拼进 ai 节点的 prompt。
    /// 向量化用「设置 → AI → 向量模型」的端点；库文件存本机
    /// `vector_store/<名字>.json`，不进流程文件，可以随流程分享拷贝。
    VectorStore {
        /// `write`（文本入库）或 `query`（检索 top-k）
        mode: String,
        /// 知识库名；不同流程用同一个名字就是共用一个库
        kb: String,
        /// write = 要入库的文本（可用 $变量）；query = 查询语句
        text: String,
        /// query 模式：结果存进哪个变量（[{text, score}, …] 数组）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
        /// query 模式：返回几条，默认 4
        #[serde(default = "default_top_k", skip_serializing_if = "is_default_top_k")]
        top_k: u32,
    },
    /// 找图：在屏幕截图里找一张模板小图，可选直接点过去。
    ///
    /// 与 [`NodeKind::Vision`] 的分工：这个**本地匹配、毫秒级、零成本、结果确定**，
    /// 但要求模板和屏幕上的样子**逐像素接近**（同主题、同缩放、同分辨率）。
    /// 换台机器、换深色模式、换语言就得重新截图做模板。要"换个皮肤也能认出来"
    /// 就上 `vision`——那是有代价的兜底，这个才是日常主力。
    ///
    /// 适用场景正是 AX 拿不到的地方：游戏、Canvas、远程桌面、自绘 UI。
    FindImage {
        /// 模板图路径（PNG / JPEG，支持 `~` 与 `$变量`）
        template: String,
        /// 分数下限 0–1。默认 0.88：截图与模板同源时通常是 0.99+，
        /// 压到 0.7 会开始乱匹配。
        #[serde(default = "default_threshold")]
        threshold: f64,
        /// 只在这一块屏幕区域里找（屏幕点坐标），留空 = 主屏全屏。
        /// 给了区域会快很多，也避免在别的窗口里找到"长得一样"的东西。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<crate::geom::Rect>,
        /// 找到就点它的中心
        #[serde(default)]
        click: bool,
        /// 结果存进这个变量：`{found, x, y, score}`，x/y 是屏幕点坐标
        #[serde(default = "default_find_into")]
        into: String,
    },
    /// AI 看图（多模态）：把截图或指定图片交给模型，拿回结构化结果。
    ///
    /// 这是 AX 失效时唯一的兜底：游戏、Electron 自绘画布、远程桌面、
    /// Canvas 渲染的界面在 AX 树里要么是空的、要么全是同一层 role。
    /// 也是"找图点击"的正确替代——模型能容忍主题、字号、语言变化，
    /// 不要求像素级模板匹配。
    ///
    /// 返回的坐标是模型给的**相对比例**（0–1），节点内部乘逻辑屏幕尺寸换成
    /// 屏幕点，因此不受各家接口内部缩放、也不受 Retina 影响。
    Vision {
        /// 要模型回答什么，如「找到「提交」按钮」
        prompt: String,
        /// 图片路径；留空 = 现截一张全屏
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        /// 结构化结果（found / x / y / text，x/y 为屏幕点）存进这个变量
        #[serde(default = "default_vision_into")]
        into: String,
        /// 找到坐标后直接点过去（省一个点击节点）
        #[serde(default)]
        click: bool,
        /// 留空 = 用设置里的默认模型（需支持图片输入）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default = "default_vision_timeout")]
        timeout_secs: u64,
    },
    // ---------- 浏览器（CDP） ----------
    /// 打开或连接一个 Chromium 内核浏览器（Chrome / Edge / Chromium，CDP 调试端口）。
    ///
    /// 后续的网页节点（导航 / 点击 / 输入 / 读文本）都作用在这个会话上，
    /// 所以它必须出现在浏览器节点组的最前面。
    ///
    /// 端口上已有浏览器在监听就直接附加，不重复启动——
    /// 用户自己用 `--remote-debugging-port` 开的浏览器也能被接管。
    BrowserOpen {
        /// 留空 = 按顺序找 Chrome / Edge / Chromium；也可以填可执行文件的完整路径
        #[serde(default, skip_serializing_if = "Option::is_none")]
        browser: Option<String>,
        #[serde(default)]
        headless: bool,
        #[serde(default = "default_debug_port")]
        port: u16,
        /// 浏览器用户数据目录；留空 = 独立的临时目录（不影响你日常用的浏览器，也不需要关掉它）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        /// 打开后立刻导航到这个地址；留空只启动浏览器
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// 流程结束后保留浏览器。只有 MacRPA 自己启动的才会被关掉，
        /// 附加到已有浏览器的模式下这个开关没有意义。
        #[serde(default)]
        keep_open: bool,
        /// 自定义 User-Agent（附加模式下走 `Network.setUserAgentOverride`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_agent: Option<String>,
        /// 视口大小，如 `1280x800`；留空 = 1366x900
        #[serde(default, skip_serializing_if = "Option::is_none")]
        viewport: Option<String>,
        /// 语言，如 `zh-CN` / `en-US`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locale: Option<String>,
        /// 代理，如 `http://127.0.0.1:7890`（只在启动新实例时生效）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proxy: Option<String>,
    },
    /// 让浏览器打开一个网址，等页面加载完（document.readyState == complete）。
    BrowserNavigate {
        url: String,
        /// 等待加载的上限。慢站点调大它，而不是靠运气
        #[serde(default = "default_nav_timeout")]
        timeout_ms: u64,
    },
    /// 点击页面元素（CSS 选择器）。先滚动到可见再触发 `.click()`，
    /// 对 React 受控组件同样有效。
    BrowserClick {
        selector: String,
    },
    /// 往输入框写文本（CSS 选择器）。
    ///
    /// 用原生 value setter + input/change 事件——直接改 `.value` 不触发
    /// 框架的变更监听，表单校验会认为你什么都没填。
    BrowserType {
        selector: String,
        text: String,
        /// 可选：验证码元素选择器。填了就忽略 `text`——先截这个元素做 OCR，
        /// 再把识别结果填进 `selector`，省掉「截图 → 识别 → 输入」三步。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        captcha: Option<String>,
    },
    /// 发送按键：`Enter` / `Tab` / `Escape` / `Meta+A` / 方向键等。
    ///
    /// 也可以填 `text` 逐字输入——走真实键盘事件，适合需要触发
    /// keydown/keypress 监听的搜索框（`fill` 只发 input/change）。
    BrowserKey {
        /// 组合键；`text` 为空时必填
        #[serde(default)]
        combo: String,
        /// 先聚焦这个元素；留空 = 当前焦点
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        /// 要逐字输入的文本（留空 = 只发组合键）
        #[serde(default)]
        text: String,
        /// 每个字符之间等待的毫秒数（0 = 不限速）
        #[serde(default = "default_type_delay")]
        delay_ms: u64,
    },
    /// 切换到另一个标签页（或新建一个）。
    ///
    /// 定位不到就**报错**而不是"继续在旧标签页上操作"：点错标签的后果是
    /// 表单填到了错误的网站，比停下来难查得多。
    /// 等元素出现 / 可见 / 消失，或等网络空闲 / 某个响应。
    BrowserWait {
        /// 元素选择器；state=response 时填响应网址片段；state=idle 时可留空
        #[serde(default)]
        selector: String,
        /// visible（默认）/ exists / hidden / gone / idle / response
        #[serde(default = "default_wait_target")]
        state: String,
        #[serde(default = "default_nav_timeout")]
        timeout_ms: u64,
        /// state=idle 时，网络需要安静多久才算空闲
        #[serde(default = "default_idle_ms")]
        idle_ms: u64,
    },
    /// 按选择器批量抽取成表格（列表页采集的主力）。
    BrowserExtract {
        /// 每一行（一条记录）的选择器
        row: String,
        /// 多行「列名: css @属性」；css 留空 = 整行文本
        #[serde(default)]
        columns: String,
        into: String,
        /// 最多抽多少行，0 = 5000
        #[serde(default)]
        limit: u32,
        /// 「下一页」选择器；填了就自动翻页
        #[serde(default)]
        next: String,
        /// 最多翻几页（0 = 1，只抽当前页）
        #[serde(default)]
        max_pages: u32,
        /// 跨页去重（按整行内容判重）
        #[serde(default)]
        dedupe: bool,
        /// 追加到同名变量已有的表格，而不是覆盖
        #[serde(default)]
        append: bool,
    },
    /// 网络抓包：start 开始记录、read 取回、stop 停止。
    BrowserNetwork {
        #[serde(default = "default_net_action")]
        action: String,
        /// read 时最多等多久（毫秒），边等边收
        #[serde(default = "default_net_wait")]
        wait_ms: u64,
        into: String,
        /// 只看网址含这段文字的请求（留空 = 全部）
        #[serde(default)]
        filter: String,
    },
    /// 点一个元素触发下载，等文件落盘拿路径。
    BrowserDownload {
        /// 触发下载的元素选择器；留空 = 只设置下载目录不等待
        #[serde(default)]
        trigger: String,
        dir: String,
        into: String,
        #[serde(default = "default_download_timeout")]
        timeout_ms: u64,
    },
    /// 表单细节：select / upload / hover / iframe / main。
    BrowserForm {
        #[serde(default = "default_form_action")]
        action: String,
        #[serde(default)]
        selector: String,
        /// select 的选项值、upload 的文件路径、iframe 的网址片段或序号
        #[serde(default)]
        value: String,
    },
    BrowserTab {
        /// 定位方式：first / last / index / title / url / new
        #[serde(default = "default_tab_by")]
        by: String,
        /// 序号（从 1 开始）/ 标题或网址里的一段文字 / 新建时的初始网址
        #[serde(default)]
        value: String,
    },
    /// 读取页面文本。选择器留空 = 整页正文。
    BrowserRead {
        /// CSS 选择器，留空读整个页面
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        into: String,
    },
    /// 在页面里执行任意 JS，返回值按结构存进变量（`$x.字段` 可用）。
    ///
    /// 这是网页自动化的逃生舱：没有专门节点的操作（下拉框、iframe、
    /// localStorage……）都能用一段 JS 解决。
    BrowserEval {
        js: String,
        into: String,
    },
    /// 截取当前视口，PNG 存到本地文件。
    BrowserScreenshot {
        /// 保存路径（目录不存在会自动创建）
        path: String,
    },
    /// Cookie 读写：导出登录态、灌回去、或者清干净。
    ///
    /// 「每次跑都要重新登录」是网页自动化最常见的抱怨。Cookie 导出来存一次，
    /// 之后每条流程开头 `set` 一下就是登录态，省掉扫码 / 验证码那一整段。
    ///
    /// **Cookie 里有会话凭证**，等价于密码：变量会被写进运行历史，
    /// 别把它 `notify` 出来，也别把导出的 JSON 传到不该传的地方。
    BrowserCookie {
        #[serde(default = "default_cookie_op")]
        op: CookieOp,
        /// 只处理这个域名的 Cookie（`example.com`）。留空 = 当前页面全部域名
        #[serde(default, skip_serializing_if = "Option::is_none")]
        domain: Option<String>,
        /// `set` 时：从哪个变量读 Cookie 数组（`get` 存下来的原样传回即可）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// `get` 时：存进哪个变量
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },

    /// 断言页面状态，失败即流程失败（并可自动截图取证）。
    BrowserAssert {
        /// text / count / attr / value / url / title / js
        #[serde(default = "default_assert_kind")]
        kind: String,
        #[serde(default)]
        selector: String,
        /// kind=attr 时要读的属性名
        #[serde(default)]
        attr: String,
        /// 期望值；留空或 `*` = 只要求存在 / 非空
        #[serde(default)]
        expect: String,
        /// kind=js 时的表达式（返回值与期望值比较）
        #[serde(default)]
        js: String,
        /// 按"包含"比较，而不是完全相等
        #[serde(default)]
        contains: bool,
        /// 失败时截图保存到哪；留空 = 不截图
        #[serde(default, skip_serializing_if = "Option::is_none")]
        screenshot: Option<String>,
    },
    /// 请求拦截：把某个接口打桩（mock）或直接掐断（block）。
    BrowserRoute {
        /// mock / block / clear
        #[serde(default = "default_route_action")]
        action: String,
        /// 网址通配，如 `*\/api\/user*`
        #[serde(default)]
        pattern: String,
        #[serde(default = "default_route_status")]
        status: u16,
        /// mock 时返回的响应体
        #[serde(default)]
        body: String,
        #[serde(default = "default_route_type")]
        content_type: String,
    },
    /// 页面操作录制：start 开始、stop 生成流程文件。
    BrowserRecord {
        /// start / stop
        #[serde(default = "default_record_action")]
        action: String,
        /// stop 时生成的流程保存路径
        #[serde(default)]
        path: String,
        /// 流程文件路径存入这个变量（stop 时用）
        #[serde(default)]
        into: String,
    },
    /// 视觉回归：截图与基线比对，超过阈值即失败。
    BrowserVisual {
        /// 基线截图路径；不存在时自动把当前截图存成基线
        baseline: String,
        /// 当前截图保存路径；留空 = 临时文件
        #[serde(default)]
        path: String,
        /// 允许的变化像素百分比（0.5 = 0.5%）
        #[serde(default = "default_visual_threshold")]
        threshold: f64,
        /// 差异比例存入变量
        #[serde(default)]
        into: String,
    },

    /// 调用一个 MCP 插件（插件市场里装的服务的某个工具）。
    ///
    /// 只存 `server` / `tool` / `args` 这些调用信息，**不存命令与密钥**：
    /// 配置在 `mcp-servers.json` 里，流程文件可以随便分享。
    /// 同一个服务换个装法（npx 换 uvx、本地换远端），流程不用改。
    McpCall {
        /// 服务 id（或名称），来自插件市场
        server: String,
        /// 工具名，如 `read_file`
        tool: String,
        /// JSON 对象字符串，支持 `$变量`：`{"path": "$dir/报告.txt"}`
        #[serde(default)]
        args: String,
        into: String,
        /// 可选：把工具返回的文本写到这个文件。
        /// 文档转换类工具（markitdown）只返回 Markdown 文本，不落盘就没法用。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_to: Option<String>,
    },

    /// 发一封邮件。
    ///
    /// **账号、密码、服务器地址都不在流程文件里**，只存一个指向本机设置的 key。
    /// 流程被导出、分享、丢进版本库时，漏出去的只是"用哪个账号发的"。
    EmailSend {
        /// 账号 id / 邮箱地址 / 备注名；留空 = 默认账号
        #[serde(default)]
        account: String,
        /// 收件人，逗号或分号分隔，支持 `$变量`
        to: String,
        #[serde(default)]
        cc: String,
        subject: String,
        body: String,
        /// 按 HTML 发（默认纯文本：纯文本更不容易被判垃圾邮件）
        #[serde(default)]
        html: bool,
        /// 附件路径，每项支持 `$变量`
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<String>,
    },
    /// 收邮件：搜索 → 取最新几封 → 解析成表格。
    ///
    /// 典型用法是"等验证码"：默认只搜未读，拿最新一封的正文。
    EmailRead {
        #[serde(default)]
        account: String,
        /// 邮件夹，留空 = INBOX
        #[serde(default)]
        mailbox: String,
        /// `unseen`（默认）/ `all` / `subject:xxx` / `from:xxx` / 正文关键词
        #[serde(default)]
        query: String,
        #[serde(default = "default_mail_limit")]
        limit: usize,
        /// 邮件列表表格（uid / from / subject / date / body）
        into: String,
        /// 最新一封的正文单独存一份（拿验证码的流程直接用 `$变量`）
        #[serde(default, skip_serializing_if = "String::is_empty")]
        body_into: String,
    },

    /// 受限并行：同时跑多条**已保存的流程**，全部结束后继续往下走。
    ///
    /// 为什么是"引用流程"而不是"画布上拉分支"：子流程那套执行语义
    /// （变量拷入拷出、日志并回、深度上限）已经存在，线程边界天然清晰；
    /// 画布分支要解决"分支体到哪算完"的作用域问题，画布还得画得出合流，
    /// 得不偿失。上限 8 条防呆（同 `sub_flow` 的嵌套上限一个量级）。
    Parallel {
        /// 分支流程 id（流程库里的 id），每行一个
        #[serde(default)]
        flows: Vec<String>,
    },

    /// 用户自定义节点：清单在 `custom-nodes.json`，这里只留 id 与用户填的字段。
    ///
    /// **为什么不是一种"动态类型"**：`NodeKind` 是编译期枚举，未知的 `type`
    /// 会让整条流程反序列化失败。所以自定义节点共用这一个变体，差异全在
    /// [`crate::custom_node::CustomNode`] 清单里——面板长什么样、跑什么命令，
    /// 都由清单决定，引擎只管按清单执行。
    Custom {
        /// 清单里的 id。改了 id 等于让旧流程找不到节点，所以保存时会拦住改名。
        node: String,
        /// 用户填的字段值（键 = 清单里的 `fields[].key`）。
        ///
        /// **平铺在节点上**（`{"type":"custom","node":"erp","sku":"A1"}`），
        /// 不套一层 `args`：属性面板读写的都是 `node[key]`，套一层就得给
        /// 整个表单加"路径前缀"的概念，而收益只是好看一点。
        ///
        /// 用 `serde_json::Value` 而不是 [`Value`]：这是**原始 JSON**，
        /// 不是带类型的流程变量——`{"count": 3}` 就该是数字 3。
        #[serde(default, flatten)]
        args: serde_json::Map<String, serde_json::Value>,
    },

    /// 占位：尚未实现的节点类型，保证旧流程文件可加载。
    Placeholder {
        #[serde(default)]
        note: String,
    },
}

fn default_button() -> MouseButton {
    MouseButton::Left
}
fn default_count() -> u8 {
    1
}
fn default_scroll() -> f64 {
    -3.0
}
fn default_hover_ms() -> u64 {
    400
}
fn default_drag_ms() -> u64 {
    600
}

fn default_android_swipe_ms() -> u64 {
    350
}

fn default_android_timeout_ms() -> u64 {
    10_000
}
fn default_threshold() -> f64 {
    0.88
}
fn default_find_into() -> String {
    "hit".into()
}
fn default_cookie_op() -> CookieOp {
    CookieOp::Get}
fn default_wait_state() -> WaitState {
    WaitState::Exists
}
fn default_timeout() -> u64 {
    10_000
}
fn default_method() -> String {
    "GET".into()
}

fn default_http_timeout() -> u64 {
    30
}

fn is_default_http_timeout(v: &u64) -> bool {
    *v == 30
}

/// 百度翻译默认走通用接口（快、便宜）；大模型档由前端预设写 `llm`。
fn default_baidu_mode() -> String {
    "nmt".into()
}

/// 源语言默认自动检测：绝大多数场景用户并不知道（也不关心）原文语种。
fn default_lang_auto() -> String {
    "auto".into()
}

fn default_lang_zh() -> String {
    "zh".into()
}

fn default_video_poll() -> u64 {
    600
}

fn is_default_video_poll(v: &u64) -> bool {
    *v == 600
}

fn default_b64_into() -> String {
    "b64".into()
}

fn default_top_k() -> u32 {
    4
}
fn is_default_top_k(v: &u32) -> bool {
    *v == 4
}

fn default_ai_batch_column() -> String {
    "AI结果".into()
}
fn is_default_ai_batch_column(v: &str) -> bool {
    v == "AI结果"
}

fn default_http_mode() -> String {
    "request".into()
}

fn is_default_http_mode(v: &str) -> bool {
    v == "request"
}

fn default_max_events() -> u32 {
    20
}
fn is_default_max_events(v: &u32) -> bool {
    *v == 20
}

fn default_m3u8_quality() -> String {
    "best".into()
}
fn is_default_m3u8_quality(v: &str) -> bool {
    v == "best"
}

fn default_m3u8_concurrency() -> u32 {
    4
}
fn is_default_m3u8_concurrency(v: &u32) -> bool {
    *v == 4
}

fn default_m3u8_timeout() -> u64 {
    30
}
fn is_default_m3u8_timeout(v: &u64) -> bool {
    *v == 30
}

fn default_ws_max() -> u32 {
    1
}

fn is_default_ws_max(v: &u32) -> bool {
    *v == 1
}

fn default_ws_timeout() -> u64 {
    10
}

fn is_default_ws_timeout(v: &u64) -> bool {
    *v == 10
}

fn default_ssh_port() -> u16 {
    22
}

fn default_ssh_timeout() -> u64 {
    30
}

fn is_default_ssh_timeout(v: &u64) -> bool {
    *v == 30
}

fn default_notion_action() -> String {
    "query_db".into()
}

fn is_default_notion_action(v: &str) -> bool {
    v == "query_db"
}

fn default_app_wait() -> u64 {
    8_000
}
fn default_window_wait() -> u64 {
    10
}
fn default_true() -> bool {
    true
}
fn default_debug_port() -> u16 {
    9222
}
fn default_nav_timeout() -> u64 {
    15_000
}
fn default_idle_ms() -> u64 {
    500
}
fn default_type_delay() -> u64 {
    0
}
fn default_assert_kind() -> String {
    "text".to_string()
}
fn default_route_action() -> String {
    "mock".to_string()
}
fn default_route_status() -> u16 {
    200
}
fn default_route_type() -> String {
    "application/json; charset=utf-8".to_string()
}
fn default_record_action() -> String {
    "start".to_string()
}
fn default_visual_threshold() -> f64 {
    0.5
}

// ---------- Agent 默认值 ----------
// 默认值写在这里而不是结构体上，是为了让「旧文件里没这个字段」也能跑：
// 用户保存过的流程不会因为这次升级就报错。

fn default_agent_steps() -> u32 {
    crate::agent::DEFAULT_MAX_STEPS
}

fn is_default_agent_steps(v: &u32) -> bool {
    *v == crate::agent::DEFAULT_MAX_STEPS
}

fn default_agent_var() -> String {
    "agent".to_string()
}

fn is_default_agent_var(v: &str) -> bool {
    v == "agent"
}

fn default_agent_trace() -> String {
    "agent_trace".to_string()
}

fn is_default_agent_trace(v: &str) -> bool {
    v == "agent_trace"
}

fn default_agent_decision() -> String {
    "agent_decision".to_string()
}

fn is_default_agent_decision(v: &str) -> bool {
    v == "agent_decision"
}

fn default_done_label() -> String {
    "done".to_string()
}

fn is_default_done_label(v: &str) -> bool {
    v == "done"
}

fn default_memory_action() -> String {
    "get".to_string()
}

fn is_default_memory_action(v: &str) -> bool {
    v == "get"
}

fn default_memory_path() -> String {
    "~/.macrpa/agent-memory.json".to_string()
}

fn is_default_memory_path(v: &str) -> bool {
    v == "~/.macrpa/agent-memory.json"
}

/// 切换标签页的默认定位方式：调试列表第一个。
///
/// 实测 Chrome 的 `/json/list` 按创建时间倒序返回，所以"第一个"就是
/// 最近弹出的那个——"点链接弹新窗口再继续操作"是网页自动化里最常见的跳转，
/// 默认落到它身上最省事。
fn default_tab_by() -> String {
    "first".to_string()
}

fn default_wait_target() -> String {
    "visible".to_string()
}

fn default_clip_action() -> String {
    "get".into()
}
fn default_share_action() -> String {
    "start".into()
}
fn default_share_into() -> String {
    "share_url".into()
}
fn default_sys_action() -> String {
    "volume_get".into()
}
fn default_diff_action() -> String {
    "snapshot".into()
}

fn default_net_action() -> String {
    "read".to_string()
}

fn default_net_wait() -> u64 {
    1500
}

fn default_download_timeout() -> u64 {
    60_000
}

fn default_form_action() -> String {
    "select".to_string()
}
fn default_mail_limit() -> usize {
    5
}

fn default_db_kind() -> crate::database::DbKind {
    crate::database::DbKind::Sqlite
}

fn default_db_action() -> String {
    "query".to_string()
}

fn default_keep_awake() -> String {
    "1800".to_string()
}

fn default_mac_action() -> String {
    "empty_trash".to_string()
}

fn default_shot_target() -> String {
    "file".to_string()
}

fn default_shortcuts_action() -> String {
    "run".to_string()
}

/// 默认 5 分钟。快捷指令里可能带下载/等待，但无限期等会让人以为程序卡死。
fn default_shortcut_timeout() -> u64 {
    300
}

fn default_spotlight_mode() -> String {
    "name".to_string()
}

fn default_spotlight_limit() -> u32 {
    50
}

fn default_power_action() -> String {
    "display_sleep".to_string()
}

fn default_window_action() -> String {
    "activate".to_string()
}

fn default_vision_into() -> String {
    "vision".to_string()
}

fn default_vision_timeout() -> u64 {
    60
}

fn default_wait_until_timeout() -> u64 {
    30_000
}

fn default_wait_interval() -> u64 {
    200
}

fn default_sysinfo_what() -> String {
    "all".to_string()
}

fn default_sysinfo_into() -> String {
    "sys".to_string()
}

/// 电源动作里哪些会把用户的会话带走。
///
/// 息屏 / 睡眠只是"合上眼睛"，随时能唤醒，按可恢复处理——否则 Agent 模式下
/// 一个息屏也要人工点确认，反而会让人养成无脑放行的习惯。
fn power_action_is_destructive(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "shutdown" | "restart" | "logout" | "关机" | "重启" | "注销"
    )
}

/// 窗口动作里只有「关闭」会丢东西（未保存的文档）。
fn window_action_is_destructive(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "close" | "关闭"
    )
}

impl NodeKind {
    /// 全部内置节点的 type 名（与 [`Self::type_name`] 一一对应）。
    ///
    /// 自定义节点的 id **不许**用这些名字（[`crate::custom_node`] 保存时拦截）：
    /// 前端目录按 type 找面板条目，撞名的自定义节点会被静默跳过——清单显示
    /// 「已生效」、面板里却找不到，而引擎又能跑它，三层行为各说各话。
    /// 边界：这只覆盖写进流程文件的 type 名；前端面板还有 free_api_hash 这类
    /// 预设条目 key，撞了它们仍是前端跳过、Rust 放行（预设名生僻，留给前端兜底）。
    /// 有契约测试钉住这份清单与 `type_name()` 一致，加节点忘改会直接测试失败。
    pub const BUILTIN_TYPE_NAMES: &'static [&'static str] = &[
        "click",
        "type_text",
        "read_text",
        "press",
        "scroll",
        "hover",
        "drag",
        "key",
        "wait_for",
        "wait_until",
        "sleep",
        "assert",
        "android",
        "set_var",
        "compute",
        "regex_extract",
        "table_transform",
        "database",
        "condition",
        "loop",
        "break",
        "continue",
        "shell",
        "apple_script",
        "http",
        "m3u8",
        "websocket",
        "ssh",
        "open_app",
        "file_op",
        "lan_share",
        "clipboard",
        "sys_control",
        "file_diff",
        "keep_awake",
        "power",
        "window",
        "sys_info",
        "mac_util",
        "screenshot",
        "shortcuts",
        "spotlight",
        "say",
        "ocr",
        "notify",
        "bark",
        "webhook",
        "human",
        "sub_flow",
        "ai",
        "ai_image",
        "ai_video",
        "ai_batch",
        "json_parse",
        "agent",
        "agent_start",
        "agent_decide",
        "agent_route",
        "agent_observe",
        "agent_finish",
        "agent_handoff",
        "agent_memory",
        "vector_store",
        "vision",
        "find_image",
        "browser_open",
        "browser_navigate",
        "browser_tab",
        "browser_wait",
        "browser_extract",
        "browser_network",
        "browser_download",
        "browser_form",
        "browser_click",
        "browser_type",
        "browser_key",
        "browser_assert",
        "browser_route",
        "browser_record",
        "browser_visual",
        "browser_read",
        "browser_eval",
        "browser_screenshot",
        "browser_cookie",
        "mcp_call",
        "notion",
        "free_api",
        "baidu_translate",
        "img_base64",
        "email_send",
        "email_read",
        "parallel",
        "custom",
        "placeholder",
    ];

    pub fn type_name(&self) -> &'static str {
        match self {
            NodeKind::Click { .. } => "click",
            NodeKind::TypeText { .. } => "type_text",
            NodeKind::ReadText { .. } => "read_text",
            NodeKind::Press { .. } => "press",
            NodeKind::Scroll { .. } => "scroll",
            NodeKind::Hover { .. } => "hover",
            NodeKind::Drag { .. } => "drag",
            NodeKind::Key { .. } => "key",
            NodeKind::WaitFor { .. } => "wait_for",
            NodeKind::WaitUntil { .. } => "wait_until",
            NodeKind::Sleep { .. } => "sleep",
            NodeKind::Assert { .. } => "assert",
            NodeKind::Android { .. } => "android",
            NodeKind::SetVar { .. } => "set_var",
            NodeKind::Compute { .. } => "compute",
            NodeKind::RegexExtract { .. } => "regex_extract",
            NodeKind::TableTransform { .. } => "table_transform",
            NodeKind::Database { .. } => "database",
            NodeKind::Condition { .. } => "condition",
            NodeKind::Loop { .. } => "loop",
            NodeKind::Break => "break",
            NodeKind::Continue => "continue",
            NodeKind::Shell { .. } => "shell",
            NodeKind::AppleScript { .. } => "apple_script",
            NodeKind::Http { .. } => "http",
            NodeKind::M3u8 { .. } => "m3u8",
            NodeKind::Ws { .. } => "websocket",
            NodeKind::Ssh { .. } => "ssh",
            NodeKind::OpenApp { .. } => "open_app",
            NodeKind::FileOp { .. } => "file_op",
            NodeKind::LanShare { .. } => "lan_share",
            NodeKind::Clipboard { .. } => "clipboard",
            NodeKind::SysControl { .. } => "sys_control",
            NodeKind::FileDiff { .. } => "file_diff",
            NodeKind::KeepAwake { .. } => "keep_awake",
            NodeKind::Power { .. } => "power",
            NodeKind::Window { .. } => "window",
            NodeKind::SysInfo { .. } => "sys_info",
            NodeKind::MacUtil { .. } => "mac_util",
            NodeKind::Screenshot { .. } => "screenshot",
            NodeKind::Shortcuts { .. } => "shortcuts",
            NodeKind::Spotlight { .. } => "spotlight",
            NodeKind::Say { .. } => "say",
            NodeKind::Ocr { .. } => "ocr",
            NodeKind::Notify { .. } => "notify",
            NodeKind::Bark { .. } => "bark",
            NodeKind::Webhook { .. } => "webhook",
            NodeKind::Human { .. } => "human",
            NodeKind::SubFlow { .. } => "sub_flow",
            NodeKind::Ai { .. } => "ai",
            NodeKind::AiImage { .. } => "ai_image",
            NodeKind::AiVideo { .. } => "ai_video",
            NodeKind::AiBatch { .. } => "ai_batch",
            NodeKind::JsonParse { .. } => "json_parse",
            NodeKind::Agent { .. } => "agent",
            NodeKind::AgentStart { .. } => "agent_start",
            NodeKind::AgentDecide { .. } => "agent_decide",
            NodeKind::AgentRoute { .. } => "agent_route",
            NodeKind::AgentObserve { .. } => "agent_observe",
            NodeKind::AgentFinish { .. } => "agent_finish",
            NodeKind::AgentHandoff { .. } => "agent_handoff",
            NodeKind::AgentMemory { .. } => "agent_memory",
            NodeKind::VectorStore { .. } => "vector_store",
            NodeKind::Vision { .. } => "vision",
            NodeKind::FindImage { .. } => "find_image",
            NodeKind::BrowserOpen { .. } => "browser_open",
            NodeKind::BrowserNavigate { .. } => "browser_navigate",
            NodeKind::BrowserTab { .. } => "browser_tab",
            NodeKind::BrowserWait { .. } => "browser_wait",
            NodeKind::BrowserExtract { .. } => "browser_extract",
            NodeKind::BrowserNetwork { .. } => "browser_network",
            NodeKind::BrowserDownload { .. } => "browser_download",
            NodeKind::BrowserForm { .. } => "browser_form",
            NodeKind::BrowserClick { .. } => "browser_click",
            NodeKind::BrowserType { .. } => "browser_type",
            NodeKind::BrowserKey { .. } => "browser_key",
            NodeKind::BrowserAssert { .. } => "browser_assert",
            NodeKind::BrowserRoute { .. } => "browser_route",
            NodeKind::BrowserRecord { .. } => "browser_record",
            NodeKind::BrowserVisual { .. } => "browser_visual",
            NodeKind::BrowserRead { .. } => "browser_read",
            NodeKind::BrowserEval { .. } => "browser_eval",
            NodeKind::BrowserScreenshot { .. } => "browser_screenshot",
            NodeKind::BrowserCookie { .. } => "browser_cookie",
            NodeKind::McpCall { .. } => "mcp_call",
            NodeKind::Notion { .. } => "notion",
            NodeKind::FreeApi { .. } => "free_api",
            NodeKind::BaiduTranslate { .. } => "baidu_translate",
            NodeKind::ImgBase64 { .. } => "img_base64",
            NodeKind::EmailSend { .. } => "email_send",
            NodeKind::EmailRead { .. } => "email_read",
            NodeKind::Custom { .. } => "custom",
            NodeKind::Parallel { .. } => "parallel",
            NodeKind::Placeholder { .. } => "placeholder",
        }
    }

    /// 是否为"写操作"——Agent 模式下需要人工审批的动作。
    pub fn is_destructive(&self) -> bool {
        matches!(
            self,
            NodeKind::Click { .. }
                | NodeKind::TypeText { .. }
                | NodeKind::Press { .. }
                // 拖拽会真的搬动东西（文件、列表项），和点击同档
                | NodeKind::Drag { .. }
                | NodeKind::FileOp { .. }
                | NodeKind::Shell { .. }
                | NodeKind::AppleScript { .. }
                // 快捷指令是别人（或过去的自己）写的自动化，里面可能删文件、发消息，
                // 从调用方看不出会做什么，按 Shell 同档审批
                | NodeKind::Shortcuts { .. }
                // SSH 在远端跑任意命令，和本机 Shell 同级审批
                | NodeKind::Ssh { .. }
                // Mac 原生操作里有清倒废纸篓 / 压缩覆盖这类不可逆动作
                | NodeKind::MacUtil { .. }
                // 网页点击 / 输入一样会改动页面状态（下单、提交表单），
                // Agent 模式下需要与界面点击同等的人工审批
                | NodeKind::BrowserClick { .. }
                | NodeKind::BrowserType { .. }
                // MCP 工具面向真实系统（建 issue、删文件、发消息），
                // 一律按写操作处理：宁可多问一句
                | NodeKind::McpCall { .. }
                // 邮件发出去就收不回来了：和 MCP 同一个级别
                | NodeKind::EmailSend { .. }
                // Agent 会用工具改外部状态；子 Agent 跑的是整条流程，
                // 两者都不能在"审批"这件事上漏掉
                | NodeKind::Agent { .. }
                | NodeKind::AgentHandoff { .. }
                // 自定义节点跑的是用户自己写的命令 / 接口，从调用方看不出会做什么，
                // 按 Shell 同档审批。清单里的 `destructive` 只能往上加，不能减。
                | NodeKind::Custom { .. }
        ) || matches!(
            self,
            NodeKind::Android { action, .. }
                if matches!(action.as_str(), "tap" | "type" | "swipe" | "key")
        ) || matches!(
            self,
            // Notion 的建页面 / 追加内容块是写远端状态；查询/读取不算
            NodeKind::Notion { action, .. }
                if matches!(action.trim(), "create_page" | "append_blocks")
        ) || matches!(
            self,
            // 息屏 / 睡眠可以立刻恢复，不拦；关机 / 重启 / 注销会把当前会话
            // 带走（未保存的文档只能靠应用自己的对话框），按写操作审批
            NodeKind::Power { action, .. } if power_action_is_destructive(action)
        ) || matches!(
            self,
            // 关窗口可能丢未保存的内容；移动 / 缩放 / 激活都是可恢复的
            NodeKind::Window { action, .. } if window_action_is_destructive(action)
        ) || matches!(
            self,
            // 「看图顺便点一下」本质就是一次点击，按点击同一档审批
            NodeKind::Vision { click, .. } if *click
        ) || matches!(
            self,
            // 找图点击同理；只找不点的话它什么都没改
            NodeKind::FindImage { click, .. } if *click
        ) || matches!(
            self,
            // Cookie 的 set / clear 会改浏览器登录态：清掉之后别的流程就跑不通了
            NodeKind::BrowserCookie { op, .. } if !matches!(op, CookieOp::Get)
        ) || matches!(
            self,
            // Agent 记忆：读一份 JSON 不算写；写入 / 追加 / 删除都会动本机文件
            NodeKind::AgentMemory { action, .. }
                if !action.trim().eq_ignore_ascii_case("get")
        )
    }

    /// 该节点依赖的目标（用于 UI 显示与选择器校验）。
    pub fn target(&self) -> Option<&Target> {
        match self {
            NodeKind::Click { target, .. }
            | NodeKind::TypeText { target, .. }
            | NodeKind::ReadText { target, .. }
            | NodeKind::Press { target }
            | NodeKind::Scroll { target, .. }
            | NodeKind::Hover { target, .. }
            | NodeKind::Drag { from: target, .. }
            | NodeKind::WaitFor { target, .. }
            | NodeKind::Assert { target, .. } => Some(target),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub label: String,
    #[serde(flatten)]
    pub kind: NodeKind,
    #[serde(default)]
    pub retry: RetryPolicy,
    #[serde(default)]
    pub on_error: ErrorPolicy,
    /// 画布坐标（前端使用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<(f32, f32)>,
}

impl Node {
    pub fn new(id: impl Into<NodeId>, label: impl Into<String>, kind: NodeKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            retry: RetryPolicy::default(),
            on_error: ErrorPolicy::default(),
            position: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    /// `None` 表示无条件；`true`/`false` 用于条件分支；`error` 用于错误处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Edge {
    pub fn new(from: impl Into<NodeId>, to: impl Into<NodeId>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            label: None,
        }
    }

    pub fn labeled(from: impl Into<NodeId>, to: impl Into<NodeId>, label: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            label: Some(label.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    /// 定时：5 段 cron 表达式（分 时 日 月 周）
    Schedule { cron: String },
    /// 文件变化
    FileWatch { path: String },
    /// 全局热键，如 "cmd+shift+r"
    Hotkey { combo: String },
    /// Webhook：应用常驻的本地 HTTP 端点收到请求就跑。
    ///
    /// token 是 URL 里唯一的秘密（uuid）：`http://127.0.0.1:<port>/run/<token>`
    /// 加 `?名字=值` 或 POST JSON 体传流程入参。**token 就是授权**——
    /// 泄露等于任何人都能在这台机器上跑这条流程，所以只在设置里显示、
    /// 复制时提醒；日志里只打前 8 位。
    Webhook { token: String },
    /// 邮件触发：应用常驻轮询指定邮箱，命中查询条件的新邮件就跑流程。
    ///
    /// 跑的时候把 `$email_from` / `$email_subject` / `$email_body` / `$email_date`
    /// 注入成变量（不走流程入参声明——它们是触发事件的属性，不是用户配置）。
    /// `query` 语义与 `email_read` 一致：留空 = 未读，`subject:xx` / `from:xx`
    /// / 关键词。已处理过的邮件记在本地状态里，不会重复触发。
    Email { account: String, query: String },
    /// 登录时
    Login,
}

/// 流程入参：像函数签名一样声明"这条流程需要什么"。
///
/// 三条触发路径共用一份声明：
/// - **手动运行**：画布点「运行」弹窗填（默认值已带）；
/// - **定时任务**：用这里声明的默认值跑（没人值守可填）；
/// - **Webhook / `macrpa://run` 链接**：query 里的同名参数覆盖。
///
/// 值在引擎开跑前作为初始 `$变量` 注入，**优先级高于全局变量**——
/// 流程自己的入参比"全局共享的那份"更具体。流程内 `set_var` 仍可覆盖。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VarDef {
    /// 变量名（`$名字`）。写进流程文件，规则与节点 id 相同：`[a-z_][a-z0-9_]*`
    pub name: String,
    /// 默认值。触发方没提供时的兜底
    #[serde(default)]
    pub value: Value,
    /// 给填参数的人看的一句话说明（界面上当标签）
    #[serde(default)]
    pub description: String,
    /// 必填：手动运行时留空就拦下；Webhook 缺了直接报错回 400
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    /// id / name / entry 允许缺省：AI 生成的流程 JSON 经常漏这几个字段，
    /// 反序列化在这里放行、由上层（校验 / 导入）补齐，比整体失败好救。
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_flow_version")]
    pub version: u32,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub variables: Vec<VarDef>,
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub entry: NodeId,
    #[serde(default)]
    pub triggers: Vec<Trigger>,
}

fn default_flow_version() -> u32 {
    1
}

impl Flow {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: 1,
            description: String::new(),
            variables: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            entry: String::new(),
            triggers: vec![Trigger::Manual],
        }
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn add_node(&mut self, node: Node) -> &mut Self {
        if self.entry.is_empty() {
            self.entry = node.id.clone();
        }
        self.nodes.push(node);
        self
    }

    /// 只改一个节点的画布坐标，返回命中与否。
    ///
    /// 「拖完就落盘」用得上：坐标是纯视觉信息，改它不该触发结构校验，
    /// 也不该留下一条快照。节点已被删掉时返回 `false` 而不是报错——
    /// 前端带着一份旧画布快照来写坐标是常事（切流程的瞬间）。
    pub fn set_node_position(&mut self, id: &str, x: f32, y: f32) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.position = Some((x, y));
                true
            }
            None => false,
        }
    }

    /// 批量应用坐标（画布一次发全量），返回实际改动的节点数。
    pub fn apply_layout(&mut self, layout: &[(String, f32, f32)]) -> usize {
        let mut hit = 0;
        for (id, x, y) in layout {
            if self.set_node_position(id, *x, *y) {
                hit += 1;
            }
        }
        hit
    }

    pub fn connect(&mut self, edge: Edge) -> &mut Self {
        self.edges.push(edge);
        self
    }

    /// 取某节点的出边（按标签过滤）。
    pub fn outgoing(&self, from: &str, label: Option<&str>) -> Vec<&Edge> {
        self.edges
            .iter()
            .filter(|e| e.from == from && e.label.as_deref() == label)
            .collect()
    }

    /// 结构校验。加载流程文件时必须调用，避免运行期才炸。
    pub fn validate(&self) -> CoreResult<()> {
        if self.nodes.is_empty() {
            return Err(CoreError::InvalidFlow("流程没有任何节点".into()));
        }
        if self.entry.is_empty() {
            return Err(CoreError::InvalidFlow("流程缺少入口节点".into()));
        }
        if self.node(&self.entry).is_none() {
            return Err(CoreError::InvalidFlow(format!(
                "入口节点 {} 不存在",
                self.entry
            )));
        }

        let ids: std::collections::HashSet<&str> =
            self.nodes.iter().map(|n| n.id.as_str()).collect();
        if ids.len() != self.nodes.len() {
            return Err(CoreError::InvalidFlow("存在重复的节点 ID".into()));
        }

        // 入参名会变成 $变量：不合规则的名字后面没法引用，重复的会被后者覆盖
        let mut seen_params = std::collections::HashSet::new();
        for v in &self.variables {
            let bad = |why: &str| {
                CoreError::InvalidFlow(format!("入参「{}」{}：{}", v.name, why, v.description))
            };
            let mut chars = v.name.chars();
            let ok = match chars.next() {
                Some(c) if c.is_ascii_lowercase() || c == '_' => {
                    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                }
                _ => false,
            };
            if v.name.trim().is_empty() {
                return Err(bad("名字为空"));
            }
            if !ok {
                return Err(bad("只能用小写字母、数字、下划线，且不能以数字开头"));
            }
            if !seen_params.insert(v.name.as_str()) {
                return Err(CoreError::InvalidFlow(format!(
                    "入参「{}」重复声明",
                    v.name
                )));
            }
        }

        for e in &self.edges {
            if !ids.contains(e.from.as_str()) {
                return Err(CoreError::InvalidFlow(format!("边引用了不存在的节点 {}", e.from)));
            }
            if !ids.contains(e.to.as_str()) {
                return Err(CoreError::InvalidFlow(format!("边引用了不存在的节点 {}", e.to)));
            }
        }

        for n in &self.nodes {
            if let ErrorPolicy::Goto(t) = &n.on_error {
                if !ids.contains(t.as_str()) {
                    return Err(CoreError::InvalidFlow(format!(
                        "节点 {} 的错误跳转目标 {} 不存在",
                        n.id, t
                    )));
                }
            }
            if let NodeKind::Loop { body_entry, .. } = &n.kind {
                if !ids.contains(body_entry.as_str()) {
                    return Err(CoreError::InvalidFlow(format!(
                        "循环节点 {} 的循环体入口 {} 不存在",
                        n.id, body_entry
                    )));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_flow() -> Flow {
        let mut f = Flow::new("f1", "示例");
        f.add_node(Node::new("start", "开始", NodeKind::SetVar {
            name: "x".into(),
            value: Value::Int(1),
        }));
        f.add_node(Node::new("end", "结束", NodeKind::Notify {
            title: "done".into(),
            body: "ok".into(),
        }));
        f.connect(Edge::new("start", "end"));
        f
    }

    #[test]
    fn valid_flow_passes() {
        assert!(sample_flow().validate().is_ok());
    }

    /// 坐标落盘走的是这条路径：只写 position，不碰别的字段。
    #[test]
    fn apply_layout_only_touches_positions() {
        let mut f = sample_flow();
        let before = serde_json::to_string(&f).unwrap();
        let hit = f.apply_layout(&[
            ("start".into(), 120.0, 80.0),
            ("end".into(), 480.0, 240.0),
            ("ghost".into(), 0.0, 0.0), // 已删掉的节点：跳过，不报错
        ]);
        assert_eq!(hit, 2);
        assert_eq!(f.node("start").unwrap().position, Some((120.0, 80.0)));
        assert_eq!(f.node("end").unwrap().position, Some((480.0, 240.0)));

        // 除了 position，其余序列化结果必须一模一样
        let mut stripped = f.clone();
        for n in &mut stripped.nodes {
            n.position = None;
        }
        assert_eq!(serde_json::to_string(&stripped).unwrap(), before);
    }

    /// 坐标是可选字段：老流程文件里没有它，读出来也不能炸。
    #[test]
    fn layout_survives_json_roundtrip() {
        let mut f = sample_flow();
        f.apply_layout(&[("start".into(), 12.5, 34.5)]);
        let json = serde_json::to_string(&f).unwrap();
        let back: Flow = serde_json::from_str(&json).unwrap();
        assert_eq!(back.node("start").unwrap().position, Some((12.5, 34.5)));

        // 去掉 position 再读一次（等价于手写 JSON / 外部导入）
        let mut raw: serde_json::Value = serde_json::from_str(&json).unwrap();
        for n in raw["nodes"].as_array_mut().unwrap() {
            n.as_object_mut().unwrap().remove("position");
        }
        let back: Flow = serde_json::from_str(&raw.to_string()).unwrap();
        assert_eq!(back.node("start").unwrap().position, None);
    }

    #[test]
    fn dangling_edge_is_rejected() {
        let mut f = sample_flow();
        f.connect(Edge::new("start", "ghost"));
        assert!(f.validate().is_err());
    }

    #[test]
    fn missing_entry_is_rejected() {
        let mut f = sample_flow();
        f.entry = "nope".into();
        assert!(f.validate().is_err());
    }

    #[test]
    fn serde_roundtrip() {
        let f = sample_flow();
        let json = serde_json::to_string_pretty(&f).unwrap();
        let back: Flow = serde_json::from_str(&json).unwrap();
        assert_eq!(f, back);
    }

    /// BUILTIN_TYPE_NAMES 与 type_name() 必须一一对应——它是自定义节点 id 的
    /// 禁用名单，漏一个名字就会出现"清单保存成功、面板却找不到"的撞名节点。
    /// 这里直接解析本文件里 type_name() 的 match 分支（与 scripts/check-inventory.mjs
    /// 同一套规则），加节点时忘了同步清单会在这里失败，而不是到用户面板上才暴露。
    #[test]
    fn builtin_type_names_covers_every_type_name_arm() {
        let source = include_str!("flow.rs");
        let mut in_block = false;
        let mut arms: Vec<&str> = Vec::new();
        for line in source.lines() {
            if !in_block {
                in_block = line.contains("fn type_name(&self)");
                continue;
            }
            // match 分支长这样：`NodeKind::Click { .. } => "click",`——取 => "..." 里的名字
            if let Some(idx) = line.find("=> \"") {
                let rest = &line[idx + 4..];
                let name = rest.split('"').next().unwrap_or_default();
                if !name.is_empty() {
                    arms.push(name);
                }
                continue;
            }
            if line.trim() == "}" {
                break; // 先撞到的是 match 的收尾，函数体随之结束
            }
        }
        assert!(!arms.is_empty(), "没解析到 type_name() 的分支，解析规则要更新了");
        for name in &arms {
            assert!(
                NodeKind::BUILTIN_TYPE_NAMES.contains(&name),
                "type_name() 有分支「{name}」不在 BUILTIN_TYPE_NAMES 里，补上它",
            );
        }
        assert_eq!(
            NodeKind::BUILTIN_TYPE_NAMES.len(),
            arms.len(),
            "BUILTIN_TYPE_NAMES 比 type_name() 的分支多，删掉已不存在的名字",
        );
    }

    /// Agent 节点的字段大多有默认值：老流程 / 手写 JSON 少写几个也得能加载。
    #[test]
    fn agent_node_loads_with_minimal_fields() {
        let json = r#"{
            "id": "a", "label": "Agent", "type": "agent",
            "goal": "总结一下", "into": "out"
        }"#;
        let node: Node = serde_json::from_str(json).unwrap();
        match node.kind {
            NodeKind::Agent { max_steps, tools, json, trace_into, .. } => {
                assert_eq!(max_steps, crate::agent::DEFAULT_MAX_STEPS);
                assert!(tools.is_empty());
                assert!(!json);
                assert!(trace_into.is_none());
            }
            other => panic!("解析成了 {other:?}"),
        }

        let json = r#"{
            "id": "m", "label": "记忆", "type": "agent_memory", "key": "k"
        }"#;
        let node: Node = serde_json::from_str(json).unwrap();
        match node.kind {
            NodeKind::AgentMemory { action, path, value, .. } => {
                assert_eq!(action, "get");
                assert!(path.contains("agent-memory.json"));
                assert!(value.is_none());
            }
            other => panic!("解析成了 {other:?}"),
        }
    }

    #[test]
    fn destructive_nodes_flagged() {
        let n = Node::new("c", "点击", NodeKind::Click {
            target: Target::default(),
            point: None,
            button: MouseButton::Left,
            count: 1,
        });
        assert!(n.kind.is_destructive());
        let r = Node::new("r", "读", NodeKind::ReadText {
            target: Target::default(),
            into: "v".into(),
        });
        assert!(!r.kind.is_destructive());
    }

    /// 5 个新节点必须能吃下**前端 makeNode() 写出来的那个形状**。
    ///
    /// 前端把坐标写成 `{x, y}`、区域写成 `{origin:{x,y}, size:{width,height}}`，
    /// 这些结构只在前端出现一次、在 Rust 里只被 serde 读一次，
    /// 名字对不上不会有任何编译错误——只会让用户拖进画布的节点跑不起来。
    #[test]
    fn new_nodes_parse_frontend_json() {
        let cases = [
            (
                "hover",
                r#"{"id":"n1","label":"悬停","type":"hover",
                    "target":{"description":"菜单","selector":{"candidates":[]}}}"#,
            ),
            (
                "drag",
                r#"{"id":"n2","label":"拖拽","type":"drag",
                    "from":{"description":"滑块","selector":{"candidates":[]}},
                    "to":null,"to_point":{"x":400,"y":300},"duration_ms":800}"#,
            ),
            (
                "find_image",
                r#"{"id":"n3","label":"找图点击","type":"find_image",
                    "template":"~/a.png","threshold":0.9,
                    "region":{"origin":{"x":100,"y":50},"size":{"width":300,"height":200}},
                    "click":true,"into":"hit"}"#,
            ),
            (
                "regex_extract",
                r#"{"id":"n4","label":"正则提取","type":"regex_extract",
                    "text":"$body","pattern":"(?P<no>\\d+)","all":true,
                    "ignore_case":false,"into":"m"}"#,
            ),
            (
                "browser_cookie",
                r#"{"id":"n5","label":"Cookie","type":"browser_cookie",
                    "op":"get","domain":null,"source":null,"into":"jar"}"#,
            ),
        ];

        for (want, json) in cases {
            let n: Node = serde_json::from_str(json).unwrap_or_else(|e| {
                panic!("{want} 的节点 JSON 解析失败（前端形状变了？）：{e}")
            });
            assert_eq!(n.kind.type_name(), want);
        }

        // 默认值要落在"能用"的那一档上：不填 dwell/threshold 也不该是 0
        let h: Node = serde_json::from_str(
            r#"{"id":"h","label":"悬停","type":"hover",
                "target":{"selector":{"candidates":[]}}}"#,
        )
        .unwrap();
        match h.kind {
            NodeKind::Hover { dwell_ms, .. } => assert_eq!(dwell_ms, 400),
            other => panic!("期望 hover，拿到 {other:?}"),
        }

        // 写操作标记必须与前端 isDestructive() 的四处细化一致
        let cookie_get: Node = serde_json::from_str(cases[4].1).unwrap();
        assert!(!cookie_get.kind.is_destructive(), "导出 Cookie 只是读");
        let cookie_set: Node = serde_json::from_str(
            r#"{"id":"c","label":"Cookie","type":"browser_cookie","op":"set","source":"jar"}"#,
        )
        .unwrap();
        assert!(cookie_set.kind.is_destructive());

        let find_no_click: Node = serde_json::from_str(
            r#"{"id":"f","label":"找图","type":"find_image","template":"a.png"}"#,
        )
        .unwrap();
        assert!(!find_no_click.kind.is_destructive(), "只定位不点没有副作用");
    }
}
