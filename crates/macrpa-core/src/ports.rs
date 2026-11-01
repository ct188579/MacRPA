//! 端口层：定义引擎需要的外部能力接口。
//!
//! 具体实现放在 `macrpa-ax`（真实 macOS AX）与测试替身（`MockAxEngine`）中。
//! 这样 AX 底层库（axuielement / accessibility / 自建 FFI）可以随时替换，
//! 而不影响流程引擎。

use serde::{Deserialize, Serialize};

use crate::error::CoreResult;
use crate::geom::{Point, Rect, Size};
use crate::selector::ElementView;

/// 元素句柄。由具体实现分配，用于后续执行动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ElementHandle(pub u64);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PermissionStatus {
    /// 辅助功能权限（AX 读写、CGEventTap 监听）
    pub accessibility: bool,
    /// 屏幕录制权限（截图）
    pub screen_recording: bool,
    /// 自动化权限（Apple Events）
    pub automation: bool,
}

impl PermissionStatus {
    pub fn all_granted(&self) -> bool {
        self.accessibility && self.screen_recording
    }

    /// 缺失的权限项，用于 UI 提示。
    pub fn missing(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if !self.accessibility {
            v.push("辅助功能");
        }
        if !self.screen_recording {
            v.push("屏幕录制");
        }
        v
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppInfo {
    pub pid: i32,
    pub name: String,
    pub bundle_id: Option<String>,
    pub is_frontmost: bool,
}

/// 本机已安装的 App（扫 `.app` bundle 得到，与"正在运行"无关）。
///
/// 放在 core 而不是 platform，是因为它和 [`AppInfo`] 一样要跨层传递
/// （平台层产出 → Tauri 命令 → 前端下拉框），形状必须只有一份定义。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
    pub bundle_id: String,
    /// `.app` 的绝对路径，`open -b` 失败时兜底
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// OCR 的一行识别结果。
///
/// 坐标是**归一化的**（0–1），原点在左下角，和 Vision 保持一致。
/// 保留坐标是为了将来能做"点这段文字"—— 但 v1 只用来排序。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    /// 0–1，识别置信度
    pub confidence: f32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrOutput {
    /// 按阅读顺序（上→下、左→右）拼好的全文，行间用 `\n`
    pub text: String,
    pub lines: Vec<OcrLine>,
}

/// OCR 端口。
///
/// 引擎不直接依赖 Vision：一来 core 要保持纯逻辑，二来测试里可以用假实现
/// 验证"识别失败要报什么错"这类分支，不用真跑图像识别。
pub trait OcrEngine: Send + Sync {
    fn recognize(
        &self,
        path: &std::path::Path,
        langs: &[String],
        fast: bool,
    ) -> CoreResult<OcrOutput>;
}

/// CDP 传输端口：向浏览器发一条 method 调用，拿回 result 的 JSON。
///
/// 引擎只认这个接口——WebSocket 细节（tungstenite、id 配对、事件流忽略）
/// 全部留在 platform 层，测试里用假传输层就能验证节点逻辑。
pub trait CdpTransport: Send {
    /// `params` 是已经序列化好的 JSON 对象字符串（`"{}"` 至少要有）。
    /// 返回 CDP 响应里的 `result` 字段 JSON；CDP `error` 由实现方转成 Err。
    fn call(&mut self, method: &str, params: &str) -> CoreResult<String>;

    /// 取出自上次调用以来攒下的 CDP **事件**（带 `method` 字段、没有 `id`）。
    ///
    /// 网络抓包靠它：CDP 的读循环只在发命令时跑，事件是搭便车收下来的。
    /// 默认返回空——测试里的假传输层不产事件，抓包结果自然是空表。
    fn take_events(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// 如果这个传输层背后是 Safari（W3C WebDriver），返回它的会话对象。
    ///
    /// 只有窗口/标签页这类 WebDriver 独有能力需要它——CDP 的方法集里没有
    /// "列出窗口句柄"的对应物。其余动作一律走 [`Self::call`]，上层不需要知道
    /// 自己连的是哪个浏览器。
    fn webdriver(&mut self) -> Option<&mut crate::webdriver::WebDriverSession> {
        None
    }
}

/// 建立 CDP 连接的工厂。真实实现是 tungstenite WebSocket（platform 层），
/// 引擎通过它拿到会话，core 不依赖任何网络库。
pub trait BrowserDriver: Send + Sync {
    /// 连接到一个页面标签的 WebSocket 调试地址（来自 `/json/list`）。
    fn connect_ws(&self, ws_url: &str) -> CoreResult<Box<dyn CdpTransport>>;
}

/// 截屏端口。
///
/// 引擎不直接依赖 ScreenCaptureKit / `screencapture`：实现方决定走原生
/// 还是命令行，core 只关心"这个路径下有没有一张 PNG"。
/// `region` 用全局屏幕坐标（points），与 AX 坐标一致。
/// 主显示器信息。
///
/// 由平台层用 CoreGraphics 直读（**不需要任何权限**，微秒级）。
/// 之前这两项靠 AppleScript 问 Finder，在没给「自动化」权限的机器上
/// 静默返回 0，而 Retina 坐标换算全指望它。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    /// 逻辑宽度（点）
    pub width: f64,
    /// 逻辑高度（点）
    pub height: f64,
    /// 像素 / 点。1.0 = 非 Retina，2.0 = 常见 Retina
    pub scale: f64,
}

impl DisplayInfo {
    pub fn is_sane(&self) -> bool {
        self.width > 0.0 && self.height > 0.0 && self.scale > 0.0
    }
}

pub trait ScreenCapturer: Send + Sync {
    fn capture(&self, path: &std::path::Path, region: Option<Rect>) -> CoreResult<()>;

    /// 主显示器尺寸与缩放比。默认 `None` = 本实现拿不到，调用方自己兜底。
    fn display(&self) -> Option<DisplayInfo> {
        None
    }
}

/// 系统控制端口：剪贴板、音量、亮度、锁屏、深色模式。
///
/// 全部是"发一条命令"级别的能力，但收在端口后面是为了测试替身
/// 能验证节点逻辑（比如"set 之前不该真的写剪贴板"）。
pub trait SystemControl: Send + Sync {
    fn clipboard_get(&self) -> CoreResult<String>;
    fn clipboard_set(&self, text: &str) -> CoreResult<()>;
    fn clipboard_clear(&self) -> CoreResult<()>;
    /// `level` 0–100
    fn volume_set(&self, level: f64) -> CoreResult<()>;
    fn volume_get(&self) -> CoreResult<f64>;
    fn mute_set(&self, on: bool) -> CoreResult<()>;
    /// 正数调亮、负数调暗，单位是"格"（媒体键的一下）
    fn brightness_step(&self, steps: i32) -> CoreResult<()>;
    fn lock_screen(&self) -> CoreResult<()>;
    fn dark_mode(&self, on: bool) -> CoreResult<()>;
}

/// 窗口操作。
///
/// 全部对应 AX 的标准属性 / 标准按钮，不依赖私有 API，也不需要额外权限
/// （辅助功能授权是本来就有的）。`Maximize` 走 `AXZoomButton` 的 press——
/// 这正是 macOS 自己的"缩放/最大化"语义，比自己算屏幕尺寸可靠：
/// 不用管菜单栏多高、Dock 在哪一侧、外接屏什么分辨率。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WindowOp {
    /// 激活应用（切到前台）
    Activate,
    /// 把这个窗口提到最前（同一应用多窗口时用）
    Raise,
    Move { x: f64, y: f64 },
    Resize { w: f64, h: f64 },
    MoveResize { x: f64, y: f64, w: f64, h: f64 },
    /// 系统语义的最大化（等价于点绿色按钮，不进全屏）
    Maximize,
    /// 进 / 出全屏
    Fullscreen(bool),
    Minimize,
    Close,
    /// 只读状态，不改任何东西
    Info,
}

/// 窗口状态快照。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub fullscreen: bool,
}

/// 元素快照。既用于 UI 展示（树），也用于选择器匹配。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementSnapshot {
    pub handle: ElementHandle,
    pub role: String,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub identifier: Option<String>,
    pub value: Option<String>,
    pub enabled: bool,
    pub position: Option<Point>,
    pub size: Option<Size>,
    /// 该元素可执行的动作名（AXActionNames），用于判断 AXPress 是否可用。
    pub actions: Vec<String>,
    /// 从根到自身的路径。
    pub path: Vec<crate::selector::PathSegment>,
    pub children: Vec<ElementSnapshot>,
}

impl ElementSnapshot {
    pub fn rect(&self) -> Option<Rect> {
        match (self.position, self.size) {
            (Some(p), Some(s)) => Some(Rect {
                origin: p,
                size: s,
            }),
            _ => None,
        }
    }

    /// 转成选择器匹配用的视图。
    pub fn to_view(&self, window_rect: Option<Rect>) -> ElementView {
        ElementView {
            role: self.role.clone(),
            subrole: self.subrole.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            identifier: self.identifier.clone(),
            value: self.value.clone(),
            rect: self.rect(),
            window_rect,
            path: self.path.clone(),
        }
    }

    /// 深度优先展平（用于 UI 列表与批量匹配）。
    pub fn flatten(&self) -> Vec<&ElementSnapshot> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a ElementSnapshot>) {
        out.push(self);
        for c in &self.children {
            c.collect(out);
        }
    }

    pub fn node_count(&self) -> usize {
        self.flatten().len()
    }
}

/// 对元素执行的动作。
#[derive(Debug, Clone, PartialEq)]
pub enum AxAction {
    /// AXPress
    Press,
    /// 三级降级点击（Press → Click → CGEvent）
    Click,
    SetValue(String),
    Focus,
    ScrollDown(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickTier {
    /// AXPress —— 原生 AppKit 控件
    AxPress,
    /// AXClick —— 旧版 Cocoa 视图
    AxClick,
    /// CGEvent 合成 —— 兜底，会真实移动光标
    Synthetic,
}

/// AX 引擎端口。
///
/// 实现者需要保证：
/// - `snapshot_at` 使用全局屏幕坐标（points）
/// - `perform` 的 Click 实现必须包含三级降级
pub trait AxEngine: Send + Sync {
    fn permission(&self) -> PermissionStatus;
    /// 触发系统权限申请（打开系统设置深链），返回当前状态。
    fn request_permission(&self) -> PermissionStatus;

    fn running_apps(&self) -> CoreResult<Vec<AppInfo>>;

    /// 抓取某个 App 的 UI 树。
    fn snapshot_app(&self, pid: i32, max_depth: usize) -> CoreResult<ElementSnapshot>;

    /// 抓取某个 App 的聚焦窗口。
    fn snapshot_window(&self, pid: i32) -> CoreResult<ElementSnapshot>;

    /// 全局坐标 hit-test，返回该点下的元素（拾取器核心）。
    fn snapshot_at(&self, point: Point) -> CoreResult<ElementSnapshot>;

    /// 当前键盘焦点元素。
    ///
    /// 录制器用它读取输入框的"输入后终态"——中文输入法在 HID 层只暴露拼音字母，
    /// 只有回读元素值才能拿到真正提交的文本。
    fn focused(&self) -> CoreResult<ElementSnapshot>;

    /// 读取单个元素的最新状态。
    fn read(&self, handle: ElementHandle) -> CoreResult<ElementSnapshot>;

    /// 执行动作，返回实际使用的降级层级（用于日志与自愈分析）。
    fn perform(&self, handle: ElementHandle, action: AxAction) -> CoreResult<ClickTier>;

    /// 发送按键。发给**当前焦点应用**（与用户手敲键盘同一路径），不指定目标元素。
    ///
    /// 与 `perform` 分开是因为按键不需要元素句柄 —— 目标由用户的焦点决定，
    /// 流程里靠前一个节点（通常是点击）保证焦点落在正确的地方。
    fn send_keys(&self, keys: crate::keys::KeyStroke, count: u8) -> CoreResult<()>;

    /// 按 bundle id 查运行中的进程；App 没开时返回 `None`。
    ///
    /// 有了它，[`crate::flow::AppRef`] 才能按 bundle id 绑定目标 ——
    /// 否则 App 一重启 pid 就变，流程全废。
    fn pid_of_bundle(&self, _bundle_id: &str) -> Option<i32> {
        None
    }

    /// 启动 App 并（可选）等它出现在进程列表里，返回 pid（拿不到给 0）。
    ///
    /// 默认实现返回 `Unsupported`：测试替身不实现也能编译，
    /// 但真跑 `open_app` 节点时会明确报错，不会假装成功。
    fn open_app(
        &self,
        _bundle_id: &str,
        _path: Option<&str>,
        _wait_ms: u64,
    ) -> CoreResult<i32> {
        Err(crate::error::CoreError::Unsupported(
            "当前 AX 适配器不支持启动应用".into(),
        ))
    }

    /// 这个应用现在有没有可见窗口（「打开 App」等窗口就绪用）。
    ///
    /// `None` = 该适配器判断不了（测试替身没实现），调用方应跳过等待，
    /// 保持与旧版一致的行为。判断标准是实现方的事：真实实现读 `AXWindows`。
    fn has_window(&self, _pid: i32) -> Option<bool> {
        None
    }

    /// 对某个应用的窗口做一次操作，返回操作后的窗口状态。
    ///
    /// `title` 非空时只操作标题包含该文本的窗口（同一应用开了多个窗口时用）；
    /// 留空 = 该应用的聚焦窗口 / 主窗口。
    ///
    /// 默认实现返回 `Unsupported`：窗口能力依赖具体适配器（macOS 走 AX
    /// 的 `AXPosition` / `AXSize` / `AXFullScreen`），测试替身按需覆盖。
    fn window(&self, _pid: i32, _title: Option<&str>, _op: &WindowOp) -> CoreResult<WindowInfo> {
        Err(crate::error::CoreError::Unsupported(
            "当前 AX 适配器不支持窗口操作".into(),
        ))
    }

    /// 在屏幕坐标上直接合成一次左键点击（不经过元素）。
    ///
    /// 走 CGEvent 合成。默认 Unsupported——测试替身不实现也能编译。
    fn click_point(&self, _point: Point) -> CoreResult<()> {
        Err(crate::error::CoreError::Unsupported(
            "当前 AX 适配器不支持按坐标点击".into(),
        ))
    }

    /// 按指定键（右键 / 中键）在屏幕坐标上合成一次点击。
    ///
    /// 右键在 AX 里没有"按下"动作（AXPress 永远是左键语义），所以右键菜单
    /// 只能走 HID 合成。默认实现：左键回落到 [`Self::click_point`]，
    /// 其余 Unsupported——旧适配器没实现也不会编译失败。
    fn click_point_with(&self, point: Point, button: crate::flow::MouseButton) -> CoreResult<()> {
        match button {
            crate::flow::MouseButton::Left => self.click_point(point),
            _ => Err(crate::error::CoreError::Unsupported(
                "当前 AX 适配器不支持右键 / 中键点击".into(),
            )),
        }
    }

    /// 把鼠标移动到屏幕坐标，**不按键**。
    ///
    /// 悬停类交互（菜单栏、Office 功能区、网页 hover 展开的下拉）只有
    /// "光标真的停在上面"才会触发，AX 的 `AXShowMenu` 只对部分控件有效，
    /// 所以这里必须走 HID 合成。
    fn move_mouse(&self, _point: Point) -> CoreResult<()> {
        Err(crate::error::CoreError::Unsupported(
            "当前 AX 适配器不支持移动鼠标".into(),
        ))
    }

    /// 按住左键从 `from` 拖到 `to`，整个过程摊在 `duration_ms` 里。
    ///
    /// 实现必须**分步**移动（见 macOS 实现）：一步跳到终点会被多数应用
    /// 判定成"点击后光标移开"，拖拽根本不触发。
    fn drag(&self, _from: Point, _to: Point, _duration_ms: u64) -> CoreResult<()> {
        Err(crate::error::CoreError::Unsupported(
            "当前 AX 适配器不支持拖拽".into(),
        ))
    }

    /// 释放句柄（清理注册表）。
    fn release(&self, handle: ElementHandle);
}
