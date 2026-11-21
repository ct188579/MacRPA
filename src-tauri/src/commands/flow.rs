//! 流程管理命令：增删改查、校验、执行。

use serde::Serialize;
use tauri::State;

use macrpa_core::engine::{Engine, RunOptions, RunReport};
use macrpa_core::flow::{Flow, NodeKind};
use macrpa_core::mcp::ServerConfig;

use crate::snapshots::{self, SnapshotMeta};
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct FlowSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub node_count: usize,
    pub trigger: String,
}

#[tauri::command]
pub fn list_flows(state: State<'_, AppState>) -> Vec<FlowSummary> {
    state
        .flows
        .lock()
        .unwrap()
        .iter()
        .map(|f| FlowSummary {
            id: f.id.clone(),
            name: f.name.clone(),
            description: f.description.clone(),
            node_count: f.nodes.len(),
            trigger: f
                .triggers
                .first()
                .map(crate::trigger::summary)
                .unwrap_or_else(|| "手动".into()),
        })
        .collect()
}

#[tauri::command]
pub fn get_flow(state: State<'_, AppState>, id: String) -> Result<Flow, String> {
    state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or_else(|| format!("流程 {id} 不存在"))
}

#[tauri::command]
pub fn create_flow(state: State<'_, AppState>, name: String) -> Result<Flow, String> {
    state.create_flow(name)
}

#[tauri::command]
pub fn save_flow(state: State<'_, AppState>, flow: Flow) -> Result<(), String> {
    flow.validate().map_err(|e| e.to_string())?;

    // 和 save_flow_layout 抢同一把写锁：否则"拖节点自动存坐标"可能夹在
    // 这次保存的读写之间，把刚写下去的配置又盖回旧版本
    let _io = state.flow_io.lock().map_err(|e| e.to_string())?;

    // 只在内容真的变了才存档：运行流程前也会 save 一次，
    // 每次都存会把真正的编辑记录挤出保留窗口。
    let changed = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow.id)
        .map(|old| serde_json::to_string(old).ok() != serde_json::to_string(&flow).ok())
        .unwrap_or(true);

    state.save_flow(&flow)?;
    if changed {
        // 存档失败不该挡住保存本身——数据已经落盘了，历史丢了是次要问题
        if let Err(e) = snapshots::create(&state.data_dir, &flow, None) {
            tracing::warn!("创建流程快照失败: {e}");
        }
    }

    let mut flows = state.flows.lock().unwrap();
    match flows.iter_mut().find(|f| f.id == flow.id) {
        Some(existing) => *existing = flow,
        None => flows.push(flow),
    }
    Ok(())
}

// ---------------------------------------------------------------- 画布坐标

/// 一个节点的坐标。前端一次发全量（画布上有几个节点就发几条）。
#[derive(Debug, serde::Deserialize)]
pub struct NodeLayout {
    pub id: String,
    pub x: f32,
    pub y: f32,
}

/// 只保存节点位置，返回真正更新的节点数。
///
/// 单独开一条命令而不是让前端把整条流程 save 回来：坐标是"看一眼就知道对不对"
/// 的低风险信息，值得自动保存；但整体保存会连带把属性面板里没确认的编辑一起写死。
#[tauri::command]
pub fn save_flow_layout(
    state: State<'_, AppState>,
    id: String,
    layout: Vec<NodeLayout>,
) -> Result<usize, String> {
    let pairs: Vec<(String, f32, f32)> = layout.into_iter().map(|n| (n.id, n.x, n.y)).collect();
    state.save_flow_layout(&id, &pairs)
}

// ---------------------------------------------------------------- 版本快照
#[tauri::command]
pub fn list_snapshots(state: State<'_, AppState>, flow_id: String) -> Vec<SnapshotMeta> {
    snapshots::list(&state.data_dir, &flow_id)
}

#[tauri::command]
pub fn create_snapshot(
    state: State<'_, AppState>,
    flow_id: String,
    reason: Option<String>,
) -> Result<SnapshotMeta, String> {
    let flow = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow_id)
        .cloned()
        .ok_or_else(|| format!("流程 {flow_id} 不存在"))?;
    snapshots::create(&state.data_dir, &flow, reason.as_deref())
}

/// 恢复到某份快照。
///
/// **恢复之前先给当前状态存一份**，否则"恢复错了"就再也没法回去 ——
/// 撤销一个不可撤销的操作，是最容易让用户失去信任的地方。
#[tauri::command]
pub fn restore_snapshot(
    state: State<'_, AppState>,
    flow_id: String,
    snapshot_id: String,
) -> Result<Flow, String> {
    let restored = snapshots::load(&state.data_dir, &flow_id, &snapshot_id)?;

    if let Some(current) = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow_id)
        .cloned()
    {
        let _ = snapshots::create(&state.data_dir, &current, Some("恢复前自动存档"));
    }

    state.save_flow(&restored)?;
    let mut flows = state.flows.lock().unwrap();
    match flows.iter_mut().find(|f| f.id == flow_id) {
        Some(existing) => *existing = restored.clone(),
        None => flows.push(restored.clone()),
    }
    Ok(restored)
}

#[tauri::command]
pub fn delete_flow(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.delete_flow_file(&id)?;
    state.flows.lock().unwrap().retain(|f| f.id != id);
    Ok(())
}

/// 导出成可分享的 JSON 文件，返回落盘路径。
///
/// `path` 由界面上的系统保存面板给出（用户自己挑位置和文件名）；不传时退回
/// `~/Downloads`——AI 小助手这类调用方不该被迫先弹一个对话框。
#[tauri::command]
pub fn export_flow(
    state: State<'_, AppState>,
    id: String,
    path: Option<String>,
) -> Result<String, String> {
    let flow = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or_else(|| format!("流程 {id} 不存在"))?;

    let json = serde_json::to_string_pretty(&flow).map_err(|e| e.to_string())?;

    // 用户选了位置：按给定路径写，父目录不在就建出来。同名覆盖是他自己在
    // 系统面板里确认过的（macOS 会先问「替换吗」），这里不再改名。
    if let Some(target) = path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
    {
        let target = ensure_json_path(target);
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        }
        std::fs::write(&target, json).map_err(|e| format!("写入失败：{e}"))?;
        return Ok(target.display().to_string());
    }

    let dir = downloads_dir(&state.data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败：{e}"))?;

    let base = sanitize_file_name(&flow.name);
    let mut path = dir.join(format!("{base}.macrpa.json"));
    // 同名文件不覆盖：导出两次不该把上一份悄悄替换掉
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base}-{n}.macrpa.json"));
        n += 1;
    }
    std::fs::write(&path, json).map_err(|e| format!("写入失败：{e}"))?;
    Ok(path.display().to_string())
}

/// 保存面板里手打的文件名可能没带后缀，补成 `.macrpa.json`——双击时不会
/// 被当成别的普通 JSON 文件。
fn ensure_json_path(path: String) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(path);
    if path.extension().is_some() {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".macrpa.json");
    std::path::PathBuf::from(name)
}


/// 从 JSON 导入一条流程。
///
/// **不覆盖已有流程**：id 撞了就换一个新 id，名字加上「（导入）」。导入本意是
/// "把别人的流程拿进来看看"，静默覆盖掉同 id 的本地流程是不可接受的破坏。
#[tauri::command]
pub fn import_flow(state: State<'_, AppState>, json: String) -> Result<Flow, String> {
    let mut flow: Flow =
        serde_json::from_str(&json).map_err(|e| format!("不是合法的流程 JSON：{e}"))?;
    flow.validate().map_err(|e| format!("流程结构有问题：{e}"))?;

    let existing = state.flows.lock().unwrap();
    if existing.iter().any(|f| f.id == flow.id) {
        let base_id = flow.id.clone();
        let mut n = 2;
        while existing.iter().any(|f| f.id == flow.id) {
            flow.id = format!("{base_id}-import{n}");
            n += 1;
        }
        flow.name = format!("{}（导入）", flow.name);
    }
    drop(existing);

    state.save_flow(&flow)?;
    state.flows.lock().unwrap().push(flow.clone());
    if let Err(e) = snapshots::create(&state.data_dir, &flow, Some("导入")) {
        tracing::warn!("导入后创建快照失败: {e}");
    }
    Ok(flow)
}

/// 导出目录：优先 `~/Downloads`，取不到 HOME 时退回数据目录（总有地方能写）。
fn downloads_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    match std::env::var_os("HOME") {
        Some(home) => std::path::PathBuf::from(home).join("Downloads"),
        None => data_dir.join("exports"),
    }
}

/// 文件名清洗（导出用，和工作目录落盘共用同一套规则）。
fn sanitize_file_name(name: &str) -> String {
    crate::workspace::sanitize_file_name(name)
}

/// 结构校验，返回错误列表（空表示通过）。
///
/// 除了 `Flow::validate()` 的结构问题，这里还检查**插件引用**：
/// 结构上完全合法的流程，只要引用了没装的插件，跑起来必然失败。
/// 把这一步提到保存/运行之前，用户就不用靠"跑到一半才红"来发现。
#[tauri::command]
pub fn validate_flow(state: State<'_, AppState>, flow: Flow) -> Vec<String> {
    let mut issues = Vec::new();
    if let Err(e) = flow.validate() {
        issues.push(e.to_string());
    }

    let installed = crate::mcp::engine_config(&state.data_dir);
    for n in &flow.nodes {
        // 切换标签页的定位参数可以离线校验：序号是不是数字、匹配内容是不是空的。
        // 这些错误如果留到运行时才报，用户得跑一遍才知道白填了
        if let NodeKind::BrowserTab { by, value } = &n.kind {
            if let Err(e) = macrpa_core::browser::TabPick::parse(by, value) {
                issues.push(format!("节点「{}」：{e}", n.label));
            }
        }

        // 采集类节点的必填项：选择器空着等到运行时才报，用户会以为是浏览器坏了
        match &n.kind {
            NodeKind::BrowserWait { selector, state, .. } => {
                if selector.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填要等的选择器", n.label));
                }
                if !matches!(state.as_str(), "visible" | "exists" | "hidden" | "gone") {
                    issues.push(format!(
                        "节点「{}」：等待状态「{state}」不认识（可用 visible / exists / hidden / gone）",
                        n.label
                    ));
                }
            }
            NodeKind::BrowserExtract {
                row, columns, ..
            } => {
                if row.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填行选择器", n.label));
                }
                if let Err(e) = macrpa_core::browser::check_columns(columns) {
                    issues.push(format!("节点「{}」：{e}", n.label));
                }
            }
            NodeKind::BrowserNetwork { action, .. } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(a.as_str(), "start" | "read" | "stop") {
                    issues.push(format!(
                        "节点「{}」：抓包动作「{action}」不认识（可用 start / read / stop）",
                        n.label
                    ));
                }
            }
            NodeKind::BrowserDownload { dir, .. } => {
                if dir.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填下载目录", n.label));
                }
            }
            NodeKind::BrowserForm {
                action, selector, ..
            } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(a.as_str(), "select" | "upload" | "hover" | "iframe" | "main") {
                    issues.push(format!(
                        "节点「{}」：表单动作「{action}」不认识（可用 select / upload / hover / iframe / main）",
                        n.label
                    ));
                }
                if a != "main" && selector.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填选择器", n.label));
                }
            }
            NodeKind::Clipboard { action, into, .. } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(a.as_str(), "get" | "set" | "clear") {
                    issues.push(format!(
                        "节点「{}」：剪贴板动作「{action}」不认识（可用 get / set / clear）",
                        n.label
                    ));
                }
                if a == "get" && into.is_none() {
                    issues.push(format!("节点「{}」：读取剪贴板要填存入变量", n.label));
                }
            }
            NodeKind::SysControl { action, value, .. } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(
                    a.as_str(),
                    "volume_set"
                        | "volume_get"
                        | "mute_on"
                        | "mute_off"
                        | "brightness_up"
                        | "brightness_down"
                        | "lock"
                        | "dark_on"
                        | "dark_off"
                ) {
                    issues.push(format!(
                        "节点「{}」：系统控制「{action}」不认识（可用 volume_set / volume_get / \
                         mute_on / mute_off / brightness_up / brightness_down / lock / dark_on / dark_off）",
                        n.label
                    ));
                }
                if a == "volume_set" {
                    let ok = value
                        .as_deref()
                        .and_then(|s| s.trim().parse::<f64>().ok())
                        .is_some_and(|v| (0.0..=100.0).contains(&v));
                    if !ok {
                        issues.push(format!("节点「{}」：设音量要填 0–100 的数字", n.label));
                    }
                }
            }
            NodeKind::FileDiff {
                action, dir, baseline, ..
            } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(a.as_str(), "snapshot" | "compare") {
                    issues.push(format!(
                        "节点「{}」：目录对比动作「{action}」不认识（可用 snapshot / compare）",
                        n.label
                    ));
                }
                if dir.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填目录", n.label));
                }
                if a == "compare" && baseline.is_none() {
                    issues.push(format!(
                        "节点「{}」：比较要填快照变量（先有一个「记录快照」节点存变量）",
                        n.label
                    ));
                }
            }
            NodeKind::Bark { key, body, .. } => {
                if key.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填 Bark 设备 key", n.label));
                }
                if body.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填推送内容", n.label));
                }
            }
            NodeKind::AiVideo { prompt, into, .. } => {
                if prompt.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填画面描述", n.label));
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填视频保存路径", n.label));
                }
            }
            NodeKind::WaitUntil {
                expr,
                timeout_ms,
                interval_ms,
            } => {
                if expr.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填等待条件", n.label));
                }
                if *timeout_ms == 0 {
                    issues.push(format!("节点「{}」：超时不能为 0（那样永远等不到）", n.label));
                } else if *timeout_ms > 86_400_000 {
                    issues.push(format!(
                        "节点「{}」：超时 {timeout_ms} ms 超过 24 小时，多半是单位填错了（这里要毫秒）",
                        n.label
                    ));
                }
                if *interval_ms == 0 {
                    issues.push(format!(
                        "节点「{}」：检查间隔不能为 0（会把 CPU 打满），建议 200",
                        n.label
                    ));
                }
            }
            NodeKind::Window {
                action,
                app,
                x,
                y,
                w,
                h,
                ..
            } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(
                    a.as_str(),
                    "activate"
                        | "raise"
                        | "move"
                        | "resize"
                        | "move_resize"
                        | "maximize"
                        | "fullscreen"
                        | "unfullscreen"
                        | "minimize"
                        | "close"
                        | "info"
                ) {
                    issues.push(format!(
                        "节点「{}」：窗口动作「{action}」不认识（可用 activate / raise / move / \
                         resize / move_resize / maximize / fullscreen / unfullscreen / minimize / \
                         close / info）",
                        n.label
                    ));
                }
                if app.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填应用（bundle id / 应用名 / pid）", n.label));
                }
                // 这里只判「有没有填」——值可能是 $变量，要到运行时才解析得开
                let missing = |v: &Option<String>| v.as_deref().map_or(true, |s| s.trim().is_empty());
                let (nx, ny, nw, nh) = (missing(x), missing(y), missing(w), missing(h));
                match a.as_str() {
                    "move" if nx || ny => {
                        issues.push(format!("节点「{}」：移动要填 X 和 Y", n.label));
                    }
                    "resize" if nw || nh => {
                        issues.push(format!("节点「{}」：调整大小要填宽和高", n.label));
                    }
                    "move_resize" if nx || ny || nw || nh => {
                        issues.push(format!("节点「{}」：移动并缩放要填 X / Y / 宽 / 高", n.label));
                    }
                    _ => {}
                }
            }
            NodeKind::SysInfo { what, into } => {
                let w = what.trim().to_ascii_lowercase();
                if !macrpa_core::sysinfo::KINDS.contains(&w.as_str()) {
                    issues.push(format!(
                        "节点「{}」：读取项「{what}」不认识（可用 {}）",
                        n.label,
                        macrpa_core::sysinfo::KINDS.join(" / ")
                    ));
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填结果存入的变量名", n.label));
                }
            }
            NodeKind::Vision {
                prompt,
                into,
                timeout_secs,
                ..
            } => {
                if prompt.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填要找什么", n.label));
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填结果存入的变量名", n.label));
                }
                if *timeout_secs == 0 {
                    issues.push(format!("节点「{}」：超时不能为 0", n.label));
                } else if *timeout_secs > 300 {
                    issues.push(format!(
                        "节点「{}」：超时 {timeout_secs} 秒太长（多模态一般 5–20 秒，上限 300）",
                        n.label
                    ));
                }
            }
            NodeKind::Http {
                url, timeout_secs, mode, max_events, ..
            } => {
                if url.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填 URL", n.label));
                }
                if *timeout_secs > 3600 {
                    issues.push(format!(
                        "节点「{}」：超时上限 {timeout_secs} 秒太夸张了（上限 3600）",
                        n.label
                    ));
                }
                let m = mode.trim().to_ascii_lowercase();
                if !matches!(m.as_str(), "request" | "sse") {
                    issues.push(format!(
                        "节点「{}」：HTTP 模式「{mode}」不认识（可用 request / sse）",
                        n.label
                    ));
                }
                if m == "sse" && *max_events == 0 {
                    issues.push(format!(
                        "节点「{}」：SSE 模式下「最多收事件数」不能为 0",
                        n.label
                    ));
                }
            }
            NodeKind::Ws {
                url,
                max_messages,
                timeout_secs,
                into,
                ..
            } => {
                if url.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填 WebSocket 地址", n.label));
                }
                if *max_messages == 0 {
                    issues.push(format!(
                        "节点「{}」：至少要收 1 条消息（「最多收」为 0 没有意义）",
                        n.label
                    ));
                }
                if *timeout_secs > 3600 {
                    issues.push(format!(
                        "节点「{}」：等待预算 {timeout_secs} 秒太夸张了（上限 3600）",
                        n.label
                    ));
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填「结果存入变量」", n.label));
                }
            }
            NodeKind::Ssh {
                host,
                port,
                command,
                timeout_secs,
                ..
            } => {
                if host.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填 SSH 主机", n.label));
                }
                if command.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填要执行的命令", n.label));
                }
                // port 是 u16，上限由类型保证；这里只需要拦 0
                if *port == 0 {
                    issues.push(format!("节点「{}」：端口不能是 0", n.label));
                }
                if *timeout_secs > 3600 {
                    issues.push(format!(
                        "节点「{}」：执行预算 {timeout_secs} 秒太夸张了（上限 3600）",
                        n.label
                    ));
                }
            }
            NodeKind::LanShare {
                action,
                paths,
                into,
            } => {
                if action.trim().eq_ignore_ascii_case("start")
                    && paths.iter().all(|p| p.trim().is_empty())
                {
                    issues.push(format!(
                        "节点「{}」：没填要共享的文件（每行一个路径，可用 $变量）",
                        n.label
                    ));
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填「访问地址存入变量」", n.label));
                }
            }
            NodeKind::Power {
                action,
                delay_secs,
            } => {
                const POWER_ACTIONS: [&str; 5] =
                    ["display_sleep", "sleep", "shutdown", "restart", "logout"];
                let a = action.trim().to_ascii_lowercase();
                if !POWER_ACTIONS.contains(&a.as_str()) {
                    issues.push(format!(
                        "节点「{}」：电源动作「{action}」不认识（可用 {}）",
                        n.label,
                        POWER_ACTIONS.join(" / ")
                    ));
                }
                // 允许留空（= 立刻）与 $变量；填了就必须是整数
                let d = delay_secs.trim();
                if !d.is_empty() && !d.starts_with('$') && d.parse::<u64>().is_err() {
                    issues.push(format!(
                        "节点「{}」：延迟要填秒数（0 = 立刻，可留空），「{d}」不是数字",
                        n.label
                    ));
                }
            }
            NodeKind::Notion {
                action,
                target,
                payload,
                into,
                timeout_secs,
                ..
            } => {
                let a = action.trim().to_ascii_lowercase();
                if !macrpa_core::notion::ACTIONS.contains(&a.as_str()) {
                    issues.push(format!(
                        "节点「{}」：Notion 动作「{action}」不认识（可用 {}）",
                        n.label,
                        macrpa_core::notion::ACTIONS.join(" / ")
                    ));
                }
                if target.trim().is_empty() {
                    issues.push(format!(
                        "节点「{}」：没填 target（数据库 / 页面 / 块 ID）",
                        n.label
                    ));
                }
                if let Some(p) = payload.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if serde_json::from_str::<serde_json::Value>(p).is_err() {
                        issues.push(format!(
                            "节点「{}」：payload 不是合法 JSON",
                            n.label
                        ));
                    }
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填「结果存入变量」", n.label));
                }
                if *timeout_secs > 3600 {
                    issues.push(format!(
                        "节点「{}」：超时上限 {timeout_secs} 秒太夸张了（上限 3600）",
                        n.label
                    ));
                }
            }
            NodeKind::FreeApi {
                api,
                params,
                into,
                save_to,
                token,
                url_into: _,
                timeout_secs,
            } => {
                match macrpa_core::freeapi::api_def(api.trim()) {
                    Some(def) => {
                        if def.binary && save_to.as_deref().map(str::trim).unwrap_or("").is_empty()
                        {
                            issues.push(format!(
                                "节点「{}」：「{}」返回图片，请填「保存到」文件路径",
                                n.label, def.label
                            ));
                        }
                        if def.token
                            && token.as_deref().map(str::trim).unwrap_or("").is_empty()
                            && std::env::var("ALAPI_TOKEN")
                                .map(|t| t.trim().is_empty())
                                .unwrap_or(true)
                        {
                            issues.push(format!(
                                "节点「{}」：「{}」需要 ALAPI Token（节点里填，或设置环境变量 ALAPI_TOKEN）",
                                n.label, def.label
                            ));
                        }
                        for name in def.required {
                            let provided = params.iter().any(|l| {
                                l.trim()
                                    .split_once('=')
                                    .map(|(k, v)| k.trim() == *name && !v.trim().is_empty())
                                    .unwrap_or(false)
                            });
                            if !provided {
                                issues.push(format!(
                                    "节点「{}」：「{}」缺少必填参数 {name}",
                                    n.label, def.label
                                ));
                            }
                        }
                        if def.url.contains('{') {
                            // 路径参数必须有同名条目（用户参数或默认值）
                            let names: Vec<&str> =
                                def.url.match_indices('{').map(|(i, _)| {
                                    let rest = &def.url[i + 1..];
                                    rest.split('}').next().unwrap_or("")
                                }).collect();
                            for name in names {
                                let provided = params.iter().any(|l| {
                                    l.trim().split_once('=')
                                        .map(|(k, _)| k.trim() == name)
                                        .unwrap_or(false)
                                }) || def.defaults.iter().any(|(dk, _)| *dk == name);
                                if !provided {
                                    issues.push(format!(
                                        "节点「{}」：「{}」缺少参数 {name}",
                                        n.label, def.label
                                    ));
                                }
                            }
                        }
                    }
                    None => {
                        issues.push(format!(
                            "节点「{}」：免费 API「{api}」不认识",
                            n.label
                        ));
                    }
                }
                for line in params {
                    let line = line.trim();
                    if !line.is_empty() && !line.contains('=') {
                        issues.push(format!(
                            "节点「{}」：参数行应为 name=value：「{line}」",
                            n.label
                        ));
                    }
                }
                if into.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填「结果存入变量」", n.label));
                }
                if *timeout_secs > 3600 {
                    issues.push(format!(
                        "节点「{}」：超时上限 {timeout_secs} 秒太夸张了（上限 3600）",
                        n.label
                    ));
                }
            }
            NodeKind::Database {
                conn,
                action,
                sql,
                into,
                ..
            } => {
                let a = action.trim().to_ascii_lowercase();
                if !matches!(a.as_str(), "query" | "exec") {
                    issues.push(format!(
                        "节点「{}」：数据库动作「{action}」不认识（可用 query / exec）",
                        n.label
                    ));
                }
                if conn.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填数据库连接", n.label));
                }
                if sql.trim().is_empty() {
                    issues.push(format!("节点「{}」：没填 SQL", n.label));
                }
                if a == "query" && into.as_deref().map(str::trim).unwrap_or("").is_empty() {
                    issues.push(format!("节点「{}」：查询要填「结果存入变量」", n.label));
                }
            }
            _ => {}
        }

        let NodeKind::McpCall {
            server,
            tool,
            args,
            ..
        } = &n.kind
        else {
            continue;
        };

        let key = server.trim();
        if key.is_empty() {
            issues.push(format!("节点「{}」没有选择插件", n.label));
            continue;
        }
        if ServerConfig::find(&installed, key).is_none() {
            issues.push(format!(
                "节点「{}」引用的插件「{key}」未安装或已停用",
                n.label
            ));
        }
        if tool.trim().is_empty() {
            issues.push(format!("节点「{}」没有选择工具", n.label));
        }
        // 参数里的 `$变量` 都在字符串里，所以校验阶段仍然应当能解析成 JSON
        if !args.trim().is_empty() {
            match serde_json::from_str::<serde_json::Value>(args) {
                Ok(v) if v.is_object() => {}
                Ok(_) => issues.push(format!("节点「{}」的参数必须是 JSON 对象", n.label)),
                Err(e) => issues.push(format!("节点「{}」的参数不是合法 JSON：{e}", n.label)),
            }
        }
    }

    // 邮件节点：账号在设置里，流程文件只存一个 key。提前拦，
    // 比跑到发信那一步才报"没有找到账号"友好得多。
    let mailboxes = crate::email::engine_config(&state.data_dir);
    for n in &flow.nodes {
        match &n.kind {
            NodeKind::EmailSend {
                account, to, subject, ..
            } => {
                if to.trim().is_empty() {
                    issues.push(format!("节点「{}」没有填写收件人", n.label));
                }
                if subject.trim().is_empty() {
                    issues.push(format!("节点「{}」的主题是空的（很多服务商会直接拒收）", n.label));
                }
                check_mail_account(&mailboxes, &n.label, account, false, &mut issues);
            }
            NodeKind::EmailRead { account, .. } => {
                check_mail_account(&mailboxes, &n.label, account, true, &mut issues);
            }
            _ => {}
        }
    }

    // 子流程：引用的流程必须还在，且不能是自己。
    // 自己调自己不会立刻死——引擎有 8 层嵌套上限——但那是兜底，
    // 校验时就该说清楚"这条流程在调自己"。
    let all = state.flows.lock().unwrap().clone();
    for n in &flow.nodes {
        let NodeKind::SubFlow { flow_id } = &n.kind else {
            continue;
        };
        let key = flow_id.trim();
        if key.is_empty() {
            issues.push(format!("节点「{}」没有选择子流程", n.label));
            continue;
        }
        if key == flow.id {
            issues.push(format!("节点「{}」调用的是流程自己，会无限递归", n.label));
            continue;
        }
        if !all.iter().any(|f| f.id == key) {
            issues.push(format!("节点「{}」引用的子流程「{key}」不存在", n.label));
        }
    }
    issues
}

/// 账号引用检查。`need_imap` 为真时还要求配了收信。
fn check_mail_account(
    accounts: &[macrpa_core::email::Account],
    label: &str,
    key: &str,
    need_imap: bool,
    issues: &mut Vec<String>,
) {
    let key = key.trim();
    if key.is_empty() {
        if accounts.is_empty() {
            issues.push(format!("节点「{label}」还没有可用的邮箱账号（到「设置 → 邮件账号」添加）"));
        }
        return;
    }
    match macrpa_core::email::Account::find(accounts, key) {
        None => issues.push(format!("节点「{label}」引用的邮箱账号「{key}」不存在")),
        Some(a) if need_imap && a.imap.is_none() => issues.push(format!(
            "节点「{label}」要收信，但账号「{key}」没有配置 IMAP"
        )),
        Some(_) => {}
    }
}

#[tauri::command]
pub async fn run_flow(
    state: State<'_, AppState>,
    id: String,
    // 从指定节点起跑（跳过上游）。None = 从入口跑。
    start_from: Option<String>,
    // 演练模式：只解析目标、不真的点/输入。
    dry_run: Option<bool>,
    // 试跑到这个节点（含）就停。前端「试跑此节点」= start_from + stop_after 同值。
    stop_after: Option<String>,
    // 断点定义（含条件 / 命中计数 / 日志）。非空时引擎会在这些节点**执行前**停下等指令。
    breakpoints: Option<Vec<macrpa_core::debug::Breakpoint>>,
    // 从第一个节点之前就停（「单步运行」）。
    debug: Option<bool>,
    // 流程入参（运行弹窗 / 深链 query 填的）。键 = 流程声明的入参名；
    // 引擎只认声明过的名字，未声明的会被丢弃。
    params: Option<std::collections::HashMap<String, String>>,
) -> Result<RunReport, String> {
    let flow = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or_else(|| format!("流程 {id} 不存在"))?;

    flow.validate().map_err(|e| e.to_string())?;

    // 入参覆盖：文本按声明类型解析（默认值是数字就按数字收）。
    // 解析不了的按字符串塞——比报错友好，变量本来就能当文本用。
    let overrides: std::collections::HashMap<String, macrpa_core::value::Value> = params
        .unwrap_or_default()
        .into_iter()
        .filter(|(k, _)| flow.variables.iter().any(|v| &v.name == k))
        .map(|(k, raw)| {
            let declared = flow.variables.iter().find(|v| v.name == k);
            let val = coerce_param(&raw, declared.map(|v| &v.value));
            (k, val)
        })
        .collect();

    let ax = state.ax.clone();
    let ocr = state.ocr.clone();
    // 先登记再执行：同一流程并发第二次直接拒绝。
    // 中止标志的克隆进了 opts，guard 跟着函数活着，函数返回时自动注销。
    let guard = state.cancel.begin(&id)?;
    // 只有真的要用调试才登记：普通运行不该多一张"永远没暂停"的表，
    // 界面轮询 `debug_state` 在没登记时也会如实回 paused: false。
    let bps = breakpoints.unwrap_or_default();
    let pause_on_start = debug.unwrap_or(false);
    let debug_handle = if pause_on_start || !bps.is_empty() {
        Some(state.debug.begin(&id, bps, pause_on_start))
    } else {
        None
    };
    // 进度板先登记再执行：界面是轮询的，晚一步登记就会漏掉开头几步的高亮。
    let progress = std::sync::Arc::new(macrpa_core::progress::Progress::new());
    state
        .progress
        .lock()
        .unwrap()
        .insert(id.clone(), progress.clone());
    // 收尾必须无条件执行：中途任何一个 `?` 提前返回都要把登记撤掉，
    // 否则下一次运行会被这份"僵尸进度"顶掉，界面永远显示上一次的结果。
    let _progress_slot = ProgressSlot {
        map: state.progress.clone(),
        flow_id: id.clone(),
        board: progress.clone(),
    };
    let opts = RunOptions {
        dry_run: dry_run.unwrap_or(false),
        param_overrides: overrides,
        ai_heal: crate::settings::ai_heal_enabled(&state.data_dir),
        start_from,
        stop_after,
        debug: debug_handle.as_ref().map(|h| h.debugger()),
        // 进度板：界面靠它高亮"当前跑到哪个节点"。普通运行也要有——
        // 不调试不代表不想看着它一步步走。
        progress: Some(progress.clone()),
        // 子流程要能引到任意一条已保存的流程：把流程库整个传进去。
        // 引擎是纯逻辑层，读不到磁盘，这一步也只能由调用方做。
        sub_flows: state.flows.lock().unwrap().clone(),
        // AI 配置从设置读，绝不从流程文件读：Key 不能跟着流程被分享出去。
        // 生图 / 视频 / 向量各有独立档；某档留空时设置层会回落到对话配置。
        ai: crate::settings::ai_config(&state.data_dir),
        ai_image: crate::settings::image_config(&state.data_dir),
        ai_video: crate::settings::video_config(&state.data_dir),
        ai_embed: crate::settings::embed_config(&state.data_dir),
        // 百度翻译凭证同样只从设置读：翻译节点会被导出分享
        baidu: crate::settings::baidu_config(&state.data_dir),
        // 向量知识库文件放数据目录下，随流程库一起备份
        vector_dir: Some(state.data_dir.join("vector_store")),
        mcp: crate::mcp::engine_config(&state.data_dir),
        email: crate::email::engine_config(&state.data_dir),
        // Bark 默认值同样从设置读：节点留空的字段回落到「设置 → 通知」
        bark: crate::settings::bark_config(&state.data_dir),
        webhooks: crate::settings::webhook_channels(&state.data_dir),
        // 自定义节点清单从数据目录读；清单坏了也只是少几个节点，不影响别的流程
        custom_nodes: crate::custom_nodes::engine_config(&state.data_dir),
        cancel: Some(guard.flag()),
        ..Default::default()
    };
    // 全局环境变量作为初始 $变量 注入。放在 spawn_blocking 外面读：
    // 文件很小，但读盘不该占住执行线程。
    let globals = crate::globals::values(&state.data_dir);
    let report = tauri::async_runtime::spawn_blocking(move || {
        let engine =
            Engine::new(ax.as_ref(), opts)
                .with_vars(globals)
                .with_ocr(ocr.as_ref())
                .with_browser(&macrpa_platform::WsBrowserDriver)
                .with_capture(&macrpa_platform::NativeCapturer)
                .with_system(&macrpa_platform::MacSystemControl);
        engine.run(&flow)
    })
    .await
    .map_err(|e| format!("执行线程异常: {e}"))?;

    state.record_run(report.clone());
    Ok(report)
}

/// 暂停期间改一个变量。下次放行时生效；没在暂停时返回 false（按钮应当是灰的）。
///
/// 值从 JSON 来：字符串按"数字/布尔像就转"的规则收——用户在输入框里填
/// `3` 大概率想要数字，填 `true` 想要布尔；填别的都是字符串。
#[tauri::command]
pub fn debug_set_var(
    state: State<'_, AppState>,
    flow_id: String,
    name: String,
    value: serde_json::Value,
) -> Result<bool, String> {
    let val = json_to_value(&value);
    Ok(state
        .debug
        .get(&flow_id)
        .map(|dbg| dbg.edit_var(&name, val))
        .unwrap_or(false))
}

/// JSON → 流程变量。数字/布尔按字面量转，其余全按字符串。
fn json_to_value(v: &serde_json::Value) -> macrpa_core::value::Value {
    use macrpa_core::value::Value;
    match v {
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Null => Value::Str(String::new()),
        other => Value::Str(other.to_string()),
    }
}

#[tauri::command]
pub fn list_runs(state: State<'_, AppState>) -> Vec<RunReport> {
    state.runs.lock().unwrap().clone()
}

/// 请求中止一条正在跑的流程。
///
/// 返回 `false` = 这条流程没有在跑（多半是刚跑完），界面可以据此提示"已经结束了"，
/// 比静默无反应更让人放心。真正的停止发生在下一个节点边界 —— 正在执行的
/// 单次系统调用（一次 curl / 一次 CDP 请求）不会被打断，它们各自有超时。
#[tauri::command]
pub fn cancel_flow(state: State<'_, AppState>, flow_id: String) -> bool {
    let flag = state.cancel.cancel(&flow_id);
    // 卡在断点上的引擎不会自己去看中止标志（它正阻塞在调试器里），
    // 所以这里必须显式把它放走，否则「停止」在调试状态下毫无反应。
    let waiting = state.debug.cancel(&flow_id);
    flag || waiting
}

/// 一次运行的进度板登记。析构即注销。
///
/// 用守卫生效期而不是在函数末尾手写 remove：`run_flow` 里有多处 `?`，
/// 漏一处就会留下一条永远"还在跑"的登记，界面会一直显示上一次的高亮。
struct ProgressSlot {
    map: crate::state::ProgressMap,
    flow_id: String,
    board: std::sync::Arc<macrpa_core::progress::Progress>,
}

impl Drop for ProgressSlot {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap();
        // 只摘自己那一条：极端情况下同一流程已经被新的运行顶替，
        // 直接 remove 会把新运行的进度板一起删掉
        if let Some(cur) = map.get(&self.flow_id) {
            if std::sync::Arc::ptr_eq(cur, &self.board) {
                map.remove(&self.flow_id);
            }
        }
    }
}

/// 当前跑到哪个节点。界面在运行期间轮询（和 `debug_state` 同一种做法）。
///
/// 没在跑的时候返回全空——轮询一个不存在的运行天然安全。
#[tauri::command]
pub fn run_progress(
    state: State<'_, AppState>,
    flow_id: String,
) -> macrpa_core::progress::ProgressView {
    state
        .progress
        .lock()
        .unwrap()
        .get(&flow_id)
        .map(|p| p.view())
        .unwrap_or_default()
}

/// 当前暂停在哪。界面在运行期间轮询（约 6 次/秒）——比事件通道简单，
/// 而且"轮询一个可能不存在的运行"天然是安全的，不需要处理监听器泄漏。
#[tauri::command]
pub fn debug_state(state: State<'_, AppState>, flow_id: String) -> crate::debug::PausedView {
    state.debug.paused(&flow_id)
}

/// 放行暂停中的流程。`step = true` = 只走一个节点，到下一个边界再停。
///
/// 返回 false 表示"现在没有暂停中的运行"——界面据此可以提示已结束，
/// 而不是让「继续」按钮看起来坏了。
#[tauri::command]
pub fn debug_resume(state: State<'_, AppState>, flow_id: String, step: Option<bool>) -> bool {
    state.debug.resume(&flow_id, step.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_keeps_chinese_and_strips_path_chars() {
        assert_eq!(sanitize_file_name("每日报表"), "每日报表");
        assert_eq!(sanitize_file_name("a/b:c*d"), "a-b-c-d");
        assert_eq!(sanitize_file_name("  "), "flow");
        // 前导点会被当成隐藏文件，必须去掉
        assert_eq!(sanitize_file_name(".hidden"), "hidden");
    }
}

/// 把请求里来的文本参数转成声明类型的值。
///
/// 手动弹窗 / Webhook query 里来的**永远是字符串**，但声明的默认值可能是
/// 数字或布尔——按默认值的类型解释，比一律塞字符串好用：`limit=3` 声明成
/// 数字后，下游表达式 `$limit > 2` 才能直接比。
pub fn coerce_param(raw: &str, declared: Option<&macrpa_core::value::Value>) -> macrpa_core::value::Value {
    use macrpa_core::value::Value;
    match declared {
        Some(Value::Int(_)) => raw.trim().parse::<i64>().map(Value::Int).unwrap_or(Value::Str(raw.to_string())),
        Some(Value::Float(_)) => raw
            .trim()
            .parse::<f64>()
            .map(Value::Float)
            .unwrap_or(Value::Str(raw.to_string())),
        Some(Value::Bool(_)) => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "是" => Value::Bool(true),
            "false" | "0" | "no" | "否" => Value::Bool(false),
            _ => Value::Str(raw.to_string()),
        },
        _ => Value::Str(raw.to_string()),
    }
}
