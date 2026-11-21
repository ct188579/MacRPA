//! 模板库命令：列出官方模板 / 用模板新建流程 / 把当前流程另存为模板。
//!
//! 官方模板编译进二进制（见 `macrpa_core::templates`）；用户自己另存的模板
//! 落在 `{data_dir}/templates/*.json`，和流程文件同构，只是不参与流程列表。
//! 两者的 id 用 `user:` 前缀区分，取模板时先看前缀再决定从哪读。

use std::fs;
use std::path::{Path, PathBuf};

use tauri::State;

use macrpa_core::flow::Flow;
use macrpa_core::templates::{self, TemplateMeta};

use crate::state::AppState;

/// 用户模板的 id 前缀。带前缀的 id 只可能来自 `templates/` 目录。
const USER_PREFIX: &str = "user:";

fn user_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("templates")
}

/// 文件名只保留安全字符：模板名可能带斜杠、冒号，直接当文件名会写失败或写到别的目录。
fn file_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "未命名模板".into()
    } else {
        trimmed
    }
}

/// 同名时加序号，绝不覆盖已有模板。
fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.json"));
    let mut n = 2;
    while path.exists() && n < 999 {
        path = dir.join(format!("{stem} {n}.json"));
        n += 1;
    }
    path
}

fn user_meta(stem: &str, flow: &Flow) -> TemplateMeta {
    TemplateMeta {
        id: format!("{USER_PREFIX}{stem}"),
        name: flow.name.clone(),
        category: "我的模板".into(),
        description: flow.description.clone(),
        node_count: flow.nodes.len(),
        needs: Vec::new(),
    }
}

/// 读目录里的用户模板；坏文件跳过，不让一个手改坏的 JSON 把整个模板库拖没。
fn list_user(data_dir: &Path) -> Vec<TemplateMeta> {
    let dir = user_dir(data_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, TemplateMeta)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(flow) = serde_json::from_str::<Flow>(&text) else {
            tracing::warn!("用户模板 {:?} 解析失败，已跳过", path);
            continue;
        };
        out.push((stem.to_string(), user_meta(stem, &flow)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, m)| m).collect()
}

fn read_user(data_dir: &Path, stem: &str) -> Result<Flow, String> {
    let path = user_dir(data_dir).join(format!("{stem}.json"));
    let text =
        fs::read_to_string(&path).map_err(|e| format!("读取模板 {} 失败：{e}", path.display()))?;
    serde_json::from_str::<Flow>(&text).map_err(|e| format!("模板 {} 解析失败：{e}", path.display()))
}

#[tauri::command]
pub fn list_templates(state: State<'_, AppState>) -> Vec<TemplateMeta> {
    // 自己的模板排前面：刚另存完就能看到，不用在 17 张官方卡片里找。
    let mut out = list_user(&state.data_dir);
    out.extend(templates::list());
    out
}

/// 用模板新建一条流程。
///
/// 走的是和「导入 JSON」同一条落盘路径（校验 → 存文件 → 进内存列表 → 快照），
/// 只把 id 换成新的：否则第二次用同一个模板会撞 id。
#[tauri::command]
pub fn create_from_template(state: State<'_, AppState>, id: String) -> Result<Flow, String> {
    let mut flow = match id.strip_prefix(USER_PREFIX) {
        Some(stem) => read_user(&state.data_dir, stem)?,
        None => templates::get(&id).map_err(|e| e.to_string())?,
    };
    flow.id = fresh_id(&state);
    flow.validate().map_err(|e| format!("模板结构有问题：{e}"))?;

    state.save_flow(&flow)?;
    state.flows.lock().unwrap().push(flow.clone());
    if let Err(e) = crate::snapshots::create(&state.data_dir, &flow, Some("从模板创建")) {
        tracing::warn!("从模板创建后生成快照失败: {e}");
    }
    Ok(flow)
}

/// 把当前流程另存为模板。
///
/// 不复制触发器：模板是"结构 + 参数"的起点，把定时任务一起存进去，
/// 下一条流程建出来就带着别人的定时器，容易在后台悄悄跑起来。
#[tauri::command]
pub fn save_flow_as_template(
    state: State<'_, AppState>,
    flow_id: String,
    name: String,
    description: String,
) -> Result<TemplateMeta, String> {
    let mut flow = state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == flow_id)
        .cloned()
        .ok_or_else(|| format!("流程不存在：{flow_id}"))?;

    let name = name.trim();
    if name.is_empty() {
        return Err("模板名称不能为空".into());
    }
    flow.name = name.to_string();
    flow.description = description.trim().to_string();
    flow.triggers = vec![macrpa_core::flow::Trigger::Manual];

    let dir = user_dir(&state.data_dir);
    fs::create_dir_all(&dir).map_err(|e| format!("创建模板目录失败：{e}"))?;
    let path = unique_path(&dir, &file_stem(name));
    let json = serde_json::to_string_pretty(&flow).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("未命名模板");
    Ok(user_meta(stem, &flow))
}

fn fresh_id(state: &AppState) -> String {
    let existing = state.flows.lock().unwrap();
    loop {
        let short = uuid::Uuid::new_v4().to_string();
        let id = format!("flow-{}", &short[..8]);
        if !existing.iter().any(|f| f.id == id) {
            return id;
        }
    }
}
