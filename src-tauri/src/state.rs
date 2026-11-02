//! 应用运行时状态：AX 引擎、流程库、运行历史。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use macrpa_ax::NativeAxEngine;
use macrpa_core::engine::RunReport;
use macrpa_core::flow::{Edge, Flow, Node, NodeKind};
use macrpa_core::ports::InstalledApp;
use macrpa_core::value::Value;

use crate::hotkeys::HotkeyService;
use crate::recorder::RecorderService;
use crate::workspace::Workspace;

/// 后台执行流程需要的最小状态集。
///
/// 热键回调跑在自己的线程上，拿不到 `tauri::State<AppState>`（生命周期不是 `'static`）。
/// 与其为它把整棵树改成 `Arc<AppState>`（那要动所有命令签名），
/// 不如把"跑流程真正用得到的东西"单独拎出来，全部是 `Arc` / `Clone`，
/// 结构体本身可以直接 `clone()` 进线程。
///
/// 重要：`flows` 与 `runs` 是 `Arc<Mutex<_>>` 而不是各自一份拷贝 ——
/// 后台线程改了流程、写了运行历史，界面刷新时看到的是同一份数据。
#[derive(Clone)]
pub struct RunCtx {
    pub ax: Arc<NativeAxEngine>,
    pub ocr: Arc<macrpa_platform::NativeOcr>,
    pub flows: Arc<Mutex<Vec<Flow>>>,
    pub runs: Arc<Mutex<Vec<RunReport>>>,
    pub data_dir: PathBuf,
    /// 中止登记表。热键触发的运行也要占一个位置：手动跑着的流程，
    /// 再来一次热键触发必须被拒绝，否则两次运行会抢同一批窗口。
    pub cancel: Arc<crate::cancel::CancelRegistry>,
    /// 调试登记表。热键 / 定时触发的运行不挂断点，所以那边永远是空的；
    /// 但共享同一份表，界面轮询时不必区分"这次是谁触发的"。
    pub debug: Arc<crate::debug::DebugRegistry>,
    /// 系统通知发送端口。`None` = 引擎回落 osascript（裸二进制 / 测试）。
    pub notify: Option<macrpa_core::engine::Notifier>,
}

impl RunCtx {
    /// 按 id 取一份流程快照（克隆，执行期间不受编辑影响）。
    pub fn flow(&self, id: &str) -> Option<Flow> {
        self.flows.lock().unwrap().iter().find(|f| f.id == id).cloned()
    }

    pub fn record_run(&self, report: RunReport) {
        // 先落盘：无人值守跑完，用户下次打开要能看到结果
        append_run_line(&self.data_dir.join("runs.jsonl"), &report);
        let mut runs = self.runs.lock().unwrap();
        runs.insert(0, report);
        runs.truncate(100);
    }
}

pub struct AppState {
    pub ax: Arc<NativeAxEngine>,
    /// OCR 引擎（macOS Vision）。无状态，进程内共享一份。
    pub ocr: Arc<macrpa_platform::NativeOcr>,
    pub flows: Arc<Mutex<Vec<Flow>>>,
    pub runs: Arc<Mutex<Vec<RunReport>>>,
    pub recorder: RecorderService,
    /// 热键服务。应用常驻时监听按键，命中就跑对应流程。
    pub hotkeys: Arc<HotkeyService>,
    /// 系统通知发送端口。setup 时装上（打包环境）；裸二进制没有，
    /// notify 节点回落 osascript。OnceLock：装一次，后续 ctx() 都读它。
    pub notify: std::sync::OnceLock<macrpa_core::engine::Notifier>,
    pub data_dir: PathBuf,
    /// MCP 插件的探测结果（工具列表 / 上次错误）。
    ///
    /// 只放内存：工具列表是"服务端当前能力"的快照，进程重启后重新握手即可，
    /// 落盘反而会出现"配置改了、工具列表还是旧的"。
    pub mcp_probes: crate::commands::mcp::ProbeMap,
    /// 已安装 App 列表。扫描一次约 20–60ms，不值得每次开属性面板都扫一遍，
    /// 缓存到进程结束；用户装了新 App 可以传 refresh 重扫。
    installed: Mutex<Option<Vec<InstalledApp>>>,
    /// 正在运行的流程 → 中止标志。界面上的「停止」按钮改的就是这里的标志。
    pub cancel: Arc<crate::cancel::CancelRegistry>,
    /// 正在调试的流程 → 断点/单步状态机。界面轮询这里的暂停位置。
    pub debug: Arc<crate::debug::DebugRegistry>,
    /// 正在运行的流程 → 进度板。界面轮询它高亮"当前节点"。
    ///
    /// 和 `debug` 分开：进度是**永远开启**的（不调试也想看跑到哪），
    /// 而调试器只有真的用断点/单步才登记。
    pub progress: ProgressMap,
    /// 流程工作目录。用户可以在界面上换到任意目录，流程按文件夹组织。
    ///
    /// 文件系统是唯一真相：这里只缓存 id → 路径的映射，不存目录结构。
    pub ws: Workspace,
    /// `macrpa://` 深链的待办队列（见 `deeplink`）。前端取走即清空。
    pub pending_url: Arc<Mutex<Vec<crate::deeplink::UrlAction>>>,
    /// 流程文件写入串行锁。
    ///
    /// 现在有两条写路径：整体保存（⌘S，带配置改动）和只写坐标（拖完自动落盘）。
    /// 两条都走「读内存 → 改 JSON → 落盘 → 改内存」，一旦交叉执行，
    /// 后写的那次会把前一次的结果盖掉——表现就是"刚改的配置自己变回去了"。
    /// 锁粒度是整个写入过程，不只是一次 `fs::write`。
    pub flow_io: Arc<Mutex<()>>,
    /// Webhook 触发服务。有声明触发器的流程才启动；None = 没在跑。
    pub webhook: Arc<Mutex<Option<crate::webhook_server::WebhookServer>>>,
    /// 启动失败的原因（端口被占等）。启动成功就清掉。
    pub webhook_error: Arc<Mutex<Option<String>>>,
    /// 邮件触发守护。同样只在有声明触发器的流程时启动。
    pub email_trigger: Arc<Mutex<Option<crate::email_trigger::EmailTriggerService>>>,
}

/// `flow_id → 进度板`。命令层只做插入 / 读取 / 移除，没有别的语义。
pub type ProgressMap =
    Arc<Mutex<std::collections::HashMap<String, Arc<macrpa_core::progress::Progress>>>>;

impl AppState {
    pub fn new() -> Self {
        let data_dir = data_dir();
        let _ = std::fs::create_dir_all(data_dir.join("flows"));
        // 出网路由必须在第一条 HTTP 请求之前定下来：热键触发、launchd 定时任务、
        // 甚至首次启动写示例流程都可能立刻发请求，不能等用户打开设置页才应用。
        // GUI 与 `--run-flow` 两条路径都经过这里，所以放构造函数最省心。
        crate::commands::network::apply(&data_dir);
        // 工作目录从配置里读；配置指向的目录没了会自动退回默认位置
        let ws = Workspace::new(&data_dir);

        let mut state = Self {
            ax: Arc::new(NativeAxEngine::new()),
            ocr: Arc::new(macrpa_platform::NativeOcr),
            flows: Arc::new(Mutex::new(Vec::new())),
            runs: Arc::new(Mutex::new(Vec::new())),
            recorder: RecorderService::new(),
            hotkeys: Arc::new(HotkeyService::new()),
            notify: Default::default(),
            data_dir,
            mcp_probes: Default::default(),
            installed: Mutex::new(None),
            cancel: Arc::new(crate::cancel::CancelRegistry::default()),
            debug: Arc::new(crate::debug::DebugRegistry::default()),
            progress: Arc::new(Mutex::new(std::collections::HashMap::new())),
            ws,
            pending_url: Arc::new(Mutex::new(Vec::new())),
            flow_io: Arc::new(Mutex::new(())),
            webhook: Arc::new(Mutex::new(None)),
            webhook_error: Arc::new(Mutex::new(None)),
            email_trigger: Arc::new(Mutex::new(None)),
        };
        state.load_flows();
        state.load_runs();
        let _ = std::fs::create_dir_all(state.logs_dir());

        // 首次启动：写入示例流程，让用户能立刻跑通一条链路
        if state.flows.lock().unwrap().is_empty() {
            for f in seed_flows() {
                let _ = state.save_flow(&f);
                state.flows.lock().unwrap().push(f);
            }
        }
        state
    }

    /// 给后台线程用的执行上下文（见 [`RunCtx`]）。
    pub fn ctx(&self) -> RunCtx {
        RunCtx {
            ax: self.ax.clone(),
            ocr: self.ocr.clone(),
            flows: self.flows.clone(),
            runs: self.runs.clone(),
            data_dir: self.data_dir.clone(),
            cancel: self.cancel.clone(),
            debug: self.debug.clone(),
            notify: self.notify.get().cloned(),
        }
    }

    /// setup 时装上系统通知端口。OnceLock 语义：重复调用以第一次为准。
    pub fn install_notifier(&self, handle: tauri::AppHandle) {
        let _ = self.notify.set(crate::notification::make_notifier(handle));
    }

    /// 当前流程工作目录（界面上「文件」页签的根）。
    pub fn flows_dir(&self) -> PathBuf {
        self.ws.root()
    }

    /// 已安装 App 列表（带进程内缓存）。
    pub fn installed_apps(&self, refresh: bool) -> Vec<InstalledApp> {
        let mut guard = self.installed.lock().unwrap();
        if refresh || guard.is_none() {
            *guard = Some(macrpa_platform::installed_apps());
        }
        guard.clone().unwrap_or_default()
    }

    fn load_flows(&mut self) {
        *self.flows.lock().unwrap() = self.ws.load();
    }

    /// 换工作目录 / 外部改了目录之后重新加载整个流程库。
    pub fn reload_flows(&self) {
        *self.flows.lock().unwrap() = self.ws.load();
    }

    /// 落盘。文件名跟随流程名，位置由 [`Workspace`] 维护。
    pub fn save_flow(&self, flow: &Flow) -> Result<PathBuf, String> {
        self.ws.save(flow)
    }

    /// 只把画布坐标写回磁盘，返回真正更新的节点数。
    ///
    /// 为什么不复用 `save_flow`：那要前端把整条流程发上来，而画布上的节点配置
    /// 可能带着**还没确认的编辑**（属性面板填到一半）。坐标是纯视觉信息，
    /// 用「取内存里那份（= 上次保存的配置）→ 只换 position → 写回」最安全：
    /// 用户的配置改动仍然只在按保存后才生效。
    ///
    /// 不建快照：拖一下节点就在历史里留一条，真正的编辑记录会被挤掉。
    pub fn save_flow_layout(
        &self,
        id: &str,
        layout: &[(String, f32, f32)],
    ) -> Result<usize, String> {
        let _io = self.flow_io.lock().map_err(|e| e.to_string())?;
        let mut flows = self.flows.lock().map_err(|e| e.to_string())?;
        let flow = flows
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or_else(|| format!("流程不存在：{id}"))?;
        let hit = flow.apply_layout(layout);
        // 一个都没命中 = 前端那份画布已经和磁盘对不上了（节点全被删/换流程），
        // 这时候不该拿旧坐标去覆盖文件
        if hit == 0 {
            return Ok(0);
        }
        self.ws.save(flow)?;
        Ok(hit)
    }

    pub fn delete_flow_file(&self, id: &str) -> Result<(), String> {
        self.ws.remove(id)
    }

    /// 新建空白流程并落盘。
    pub fn create_flow(&self, name: String) -> Result<Flow, String> {
        let short = uuid::Uuid::new_v4().to_string();
        let id = format!("flow-{}", &short[..8]);
        let mut flow = Flow::new(id, name);
        flow.description = String::new();
        flow.add_node(Node::new(
            "start",
            "开始",
            NodeKind::SetVar {
                name: "value".into(),
                value: Value::from(""),
            },
        ));
        flow.validate().map_err(|e| e.to_string())?;
        self.save_flow(&flow)?;
        self.flows.lock().unwrap().push(flow.clone());
        Ok(flow)
    }

    pub fn record_run(&self, report: RunReport) {
        self.ctx().record_run(report);
    }

    /// 启动时读回历史运行记录（新→旧）。
    fn load_runs(&mut self) {
        let path = self.data_dir.join("runs.jsonl");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let mut loaded: Vec<RunReport> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        // 文件是追加写，最后一行最新
        loaded.reverse();
        loaded.truncate(100);
        *self.runs.lock().unwrap() = loaded;
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
}

/// 追加一行 JSON；文件过大时压缩成最近 200 行，避免无限增长。
fn append_run_line(path: &PathBuf, report: &RunReport) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(line) = serde_json::to_string(report) else {
        return;
    };

    let too_big = std::fs::metadata(path).map(|m| m.len() > 1_000_000).unwrap_or(false);
    if too_big {
        if let Ok(text) = std::fs::read_to_string(path) {
            let lines: Vec<&str> = text.lines().collect();
            let keep = lines.len().saturating_sub(200);
            let tail = lines[keep..].join("\n");
            let _ = std::fs::write(path, format!("{tail}\n"));
        }
    }

    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn data_dir() -> PathBuf {
    // 测试 / 便携安装的出口：不设这个变量时行为与以前完全一致。
    // 没有它的话，任何自动化测试（跑一条 `--flow`）都会写进用户真实的
    // `~/Library/Application Support/MacRPA`——流程库、运行历史、插件清单全被污染。
    if let Some(dir) = std::env::var_os("MACRPA_DATA_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library")
        .join("Application Support")
        .join("MacRPA")
}

/// 示例流程：不依赖任何权限，用于验证"引擎 → 变量 → 通知"链路。
fn seed_flows() -> Vec<Flow> {
    let mut hello = Flow::new("demo-hello", "示例：第一条流程");
    hello.description = "演示变量与通知节点。不需要辅助功能权限即可运行。".into();
    hello.add_node(Node::new(
        "set_var",
        "设置变量",
        NodeKind::SetVar {
            name: "who".into(),
            value: Value::from("MacRPA"),
        },
    ));
    hello.add_node(Node::new(
        "notify",
        "发送通知",
        NodeKind::Notify {
            title: "MacRPA 已就绪".into(),
            body: "$who 的第一个流程跑通了".into(),
        },
    ));
    hello.connect(Edge::new("set_var", "notify"));

    let mut loop_demo = Flow::new("demo-condition", "示例：条件分支");
    loop_demo.description = "演示条件节点如何按 true/false 边分流。".into();
    loop_demo.add_node(Node::new(
        "init",
        "初始化计数",
        NodeKind::SetVar {
            name: "count".into(),
            value: Value::Int(3),
        },
    ));
    loop_demo.add_node(Node::new(
        "check",
        "判断 count > 1",
        NodeKind::Condition {
            left: "$count".into(),
            op: macrpa_core::flow::CompareOp::Gt,
            right: "1".into(),
            expr: None,
        },
    ));
    loop_demo.add_node(Node::new(
        "yes",
        "走 true 分支",
        NodeKind::SetVar {
            name: "result".into(),
            value: Value::from("count 大于 1"),
        },
    ));
    loop_demo.add_node(Node::new(
        "no",
        "走 false 分支",
        NodeKind::SetVar {
            name: "result".into(),
            value: Value::from("count 不大于 1"),
        },
    ));
    loop_demo.connect(Edge::new("init", "check"));
    loop_demo.connect(Edge::labeled("check", "yes", "true"));
    loop_demo.connect(Edge::labeled("check", "no", "false"));

    vec![hello, loop_demo]
}
