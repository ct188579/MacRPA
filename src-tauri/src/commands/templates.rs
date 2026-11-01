//! 模板库命令：列出官方模板 / 用模板新建流程。

use tauri::State;

use macrpa_core::flow::Flow;
use macrpa_core::templates::{self, TemplateMeta};

use crate::state::AppState;

#[tauri::command]
pub fn list_templates() -> Vec<TemplateMeta> {
    templates::list()
}

/// 用模板新建一条流程。
///
/// 走的是和「导入 JSON」同一条落盘路径（校验 → 存文件 → 进内存列表 → 快照），
/// 只把 id 换成新的：否则第二次用同一个模板会撞 id。
#[tauri::command]
pub fn create_from_template(state: State<'_, AppState>, id: String) -> Result<Flow, String> {
    let mut flow = templates::get(&id).map_err(|e| e.to_string())?;
    flow.id = fresh_id(&state);
    flow.validate().map_err(|e| format!("模板结构有问题：{e}"))?;

    state.save_flow(&flow)?;
    state.flows.lock().unwrap().push(flow.clone());
    if let Err(e) = crate::snapshots::create(&state.data_dir, &flow, Some("从模板创建")) {
        tracing::warn!("从模板创建后生成快照失败: {e}");
    }
    Ok(flow)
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
