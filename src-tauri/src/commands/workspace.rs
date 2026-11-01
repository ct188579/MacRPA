//! 流程目录树命令：把工作目录的真实结构读给界面。
//!
//! 这一层只做「文件系统 → JSON 树」的翻译和用户操作的路由，
//! 落盘细节全在 [`crate::workspace`]。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::State;

use macrpa_core::flow::Flow;

use crate::state::AppState;
use crate::workspace::Entry;

#[derive(Debug, Serialize)]
pub struct TreeNode {
    /// 显示名。文件夹 = 目录名，流程 = 流程名（找不到流程时退回文件名）
    pub name: String,
    /// 相对工作目录的路径，用 `/` 分隔；根是空串
    pub rel: String,
    /// `dir` / `flow` / `bad`（坏文件：JSON 解析不出来）
    pub kind: &'static str,
    pub id: Option<String>,
    pub node_count: usize,
    pub trigger: String,
    pub error: Option<String>,
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Serialize)]
pub struct FlowTree {
    /// 工作目录绝对路径（界面标题、「在访达中显示」都用它）
    pub root: String,
    pub count: usize,
    pub nodes: Vec<TreeNode>,
}

#[tauri::command]
pub fn flow_tree(state: State<'_, AppState>) -> FlowTree {
    build_tree(&state)
}

#[tauri::command]
pub fn create_folder(
    state: State<'_, AppState>,
    parent: Option<String>,
    name: String,
) -> Result<FlowTree, String> {
    state
        .ws
        .create_dir(parent.as_deref().unwrap_or(""), &name)?;
    Ok(build_tree(&state))
}

#[tauri::command]
pub fn delete_folder(
    state: State<'_, AppState>,
    rel: String,
    recursive: Option<bool>,
) -> Result<FlowTree, String> {
    state.ws.remove_dir(&rel, recursive.unwrap_or(false))?;
    state.reload_flows();
    Ok(build_tree(&state))
}

#[tauri::command]
pub fn move_flow(
    state: State<'_, AppState>,
    flow_id: String,
    target_dir: Option<String>,
) -> Result<FlowTree, String> {
    state
        .ws
        .move_to(&flow_id, target_dir.as_deref().unwrap_or(""))?;
    Ok(build_tree(&state))
}

// ---------------------------------------------------------------- 右键菜单

/// 在某个文件夹里新建一条流程。`parent` 为空 = 根目录。
///
/// 返回新建的流程本体，界面拿到 id 就能直接打开它。
#[tauri::command]
pub fn create_flow_in(
    state: State<'_, AppState>,
    name: Option<String>,
    parent: Option<String>,
) -> Result<Flow, String> {
    let dir = parent.unwrap_or_default();
    let base = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "未命名流程".into());
    let name = free_name(&state.flows.lock().unwrap(), &base);
    let flow = state.create_flow(name)?;
    // create_flow 一律落在根目录，这里再挪进目标文件夹
    if !dir.trim().is_empty() {
        if let Err(e) = state.ws.move_to(&flow.id, dir.trim()) {
            // 挪失败也要把刚建的那条留在根上，然后如实报错：
            // 静默留下一条"凭空出现在根目录"的流程更让人困惑
            return Err(format!("已创建，但没能放进文件夹：{e}"));
        }
    }
    Ok(flow)
}

/// 复制一条流程到指定文件夹（粘贴）。
///
/// 复制必须换 id：同一个 id 出现两份，保存和运行会指向随机的那一个。
#[tauri::command]
pub fn duplicate_flow(
    state: State<'_, AppState>,
    flow_id: String,
    target_dir: Option<String>,
) -> Result<Flow, String> {
    let src = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow_id)
        .cloned()
        .ok_or_else(|| format!("流程 {flow_id} 不存在"))?;

    let short = uuid::Uuid::new_v4().to_string();
    let mut copy = src;
    let base = format!("{} 副本", copy.name);
    copy.name = free_name(&state.flows.lock().unwrap(), &base);
    copy.id = format!("flow-{}", &short[..8]);

    state
        .ws
        .save_new_in(&copy, target_dir.as_deref().unwrap_or(""))?;
    state.flows.lock().unwrap().push(copy.clone());
    Ok(copy)
}

/// 重命名流程：文件也跟着改名。
#[tauri::command]
pub fn rename_flow(state: State<'_, AppState>, flow_id: String, name: String) -> Result<(), String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("名字不能为空".into());
    }
    let old = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow_id)
        .cloned()
        .ok_or_else(|| format!("流程 {flow_id} 不存在"))?;
    if old.name == name {
        return Ok(());
    }

    // 先改文件名（同名会在这里报错，此时内容还没动），再写内容
    state.ws.rename_file(&flow_id, &name)?;
    let mut next = old;
    next.name = name;
    state.ws.save(&next)?;
    if let Some(f) = state.flows.lock().unwrap().iter_mut().find(|f| f.id == flow_id) {
        f.name = next.name;
    }
    Ok(())
}

#[tauri::command]
pub fn rename_folder(
    state: State<'_, AppState>,
    rel: String,
    name: String,
) -> Result<FlowTree, String> {
    state.ws.rename_dir(&rel, &name)?;
    Ok(build_tree(&state))
}

/// 取一个还没被占用的显示名：`未命名流程` 已经有了就叫 `未命名流程 2`。
fn free_name(existing: &[Flow], base: &str) -> String {
    if !existing.iter().any(|f| f.name == base) {
        return base.to_string();
    }
    for n in 2..=999 {
        let cand = format!("{base} {n}");
        if !existing.iter().any(|f| f.name == cand) {
            return cand;
        }
    }
    format!("{base} {}", &uuid::Uuid::new_v4().to_string()[..4])
}

/// 换工作目录。`path` 为空 = 弹系统选择框。
///
/// 返回 `None` 表示用户在系统面板里点了取消——那不是错误，
/// 界面不该弹红条，只是什么都不做。
#[tauri::command]
pub fn set_workspace_root(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<FlowTree>, String> {
    let target = match path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => match pick_folder()? {
            Some(p) => PathBuf::from(p),
            None => return Ok(None),
        },
    };

    state.ws.set_root(&target)?;
    // 换了目录就要重新扫：新目录里可能已经有流程（比如从旧机器拷过来的）
    state.reload_flows();
    Ok(Some(build_tree(&state)))
}

/// 在访达里定位。`rel` 为空 = 打开工作目录本身。
#[tauri::command]
pub fn reveal_path(state: State<'_, AppState>, rel: Option<String>) -> Result<(), String> {
    let root = state.ws.root();
    let target = match rel.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => root.join(r),
        None => root,
    };
    if !target.exists() {
        return Err(format!("路径不存在：{}", target.display()));
    }
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(&target)
        .status()
        .map_err(|e| format!("打开访达失败：{e}"))?;
    Ok(())
}

// ---------------------------------------------------------------- 内部

fn build_tree(state: &AppState) -> FlowTree {
    let root = state.ws.root();
    let entries = state.ws.scan();
    let paths = state.ws.paths();

    // 绝对路径 → (id, 节点数, 触发方式)：树里每个文件都要显示这些
    let flows: Vec<Flow> = state.flows.lock().unwrap().clone();
    let mut meta: HashMap<PathBuf, (String, usize, String)> = HashMap::new();
    for f in &flows {
        if let Some(p) = paths.get(&f.id) {
            meta.insert(
                p.clone(),
                (
                    f.id.clone(),
                    f.nodes.len(),
                    f.triggers
                        .first()
                        .map(crate::trigger::summary)
                        .unwrap_or_else(|| "手动".into()),
                ),
            );
        }
    }

    // 按父目录分组，避免每层都重新过滤一遍全表
    let mut children: HashMap<String, Vec<&Entry>> = HashMap::new();
    for e in &entries {
        let parent = e
            .rel
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        children.entry(parent).or_default().push(e);
    }

    FlowTree {
        root: root.to_string_lossy().to_string(),
        count: flows.len(),
        nodes: build_level(&root, "", &children, &meta),
    }
}

fn build_level(
    root: &Path,
    rel: &str,
    children: &HashMap<String, Vec<&Entry>>,
    meta: &HashMap<PathBuf, (String, usize, String)>,
) -> Vec<TreeNode> {
    let Some(list) = children.get(rel) else {
        return Vec::new();
    };

    let mut dirs: Vec<&Entry> = list.iter().copied().filter(|e| e.is_dir).collect();
    let mut files: Vec<&Entry> = list.iter().copied().filter(|e| !e.is_dir).collect();
    // 文件夹在前、文件在后，各自按名字排——和代码编辑器的习惯一致
    dirs.sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));
    files.sort_by(|a, b| a.rel.to_lowercase().cmp(&b.rel.to_lowercase()));

    let mut out = Vec::new();

    for d in dirs {
        out.push(TreeNode {
            name: leaf_name(&d.rel),
            rel: d.rel.clone(),
            kind: "dir",
            id: None,
            node_count: 0,
            trigger: String::new(),
            error: None,
            children: build_level(root, &d.rel, children, meta),
        });
    }

    for f in files {
        let abs = root.join(&f.rel);
        match meta.get(&abs) {
            Some((id, node_count, trigger)) => out.push(TreeNode {
                name: leaf_name(&f.rel).trim_end_matches(".json").to_string(),
                rel: f.rel.clone(),
                kind: "flow",
                id: Some(id.clone()),
                node_count: *node_count,
                trigger: trigger.clone(),
                error: None,
                children: Vec::new(),
            }),
            None => out.push(TreeNode {
                name: leaf_name(&f.rel),
                rel: f.rel.clone(),
                kind: "bad",
                id: None,
                node_count: 0,
                trigger: String::new(),
                error: Some("不是合法的流程文件".into()),
                children: Vec::new(),
            }),
        }
    }

    out
}

fn leaf_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_string()
}

/// 系统目录选择器。用 osascript 而不是引 dialog 插件：
/// 整个应用只在这一处需要原生目录选择，多一个插件就多一套权限配置。
fn pick_folder() -> Result<Option<String>, String> {
    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg("set f to choose folder with prompt \"选择流程工作目录\"\nreturn POSIX path of f")
        .output()
        .map_err(|e| format!("打开目录选择器失败：{e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // -128 = 用户点了取消
        if err.contains("-128") || err.contains("User canceled") || err.contains("用户已取消") {
            return Ok(None);
        }
        return Err(format!("选择目录失败：{}", err.trim()));
    }

    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if path.is_empty() { None } else { Some(path) })
}
