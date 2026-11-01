//! 自定义节点的命令层：查看 / 保存 / 试跑。
//!
//! 三个命令都很薄——校验和解析在 `macrpa_core::custom_node`，存盘在
//! `crate::custom_nodes`。这里只做参数转换和错误映射。

use macrpa_core::engine::{Engine, RunOptions, RunStatus};
use macrpa_core::flow::{Flow, Node, NodeKind};
use tauri::State;

use crate::custom_nodes::{self, View};
use crate::state::AppState;

#[tauri::command]
pub fn custom_nodes_view(state: State<'_, AppState>) -> View {
    custom_nodes::view(&state.data_dir)
}

/// 保存清单。**先解析再落盘**：坏清单不能把好的那份覆盖掉。
#[tauri::command]
pub fn custom_nodes_save(state: State<'_, AppState>, raw: String) -> Result<View, String> {
    custom_nodes::save(&state.data_dir, &raw)?;
    Ok(custom_nodes::view(&state.data_dir))
}

/// 试跑一条自定义节点：只带默认值，跑一次看它到底通不通。
///
/// 为什么值得单独做一个命令：用户写完清单最想知道的是"参数拼对了吗、
/// 命令路径对不对、输出长什么样"，而把这几个问题放到画布上去试，
/// 每次都要先搭一条流程。这里用默认值直接跑一遍，报错原样带回来。
#[tauri::command]
pub async fn custom_nodes_test(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let list = custom_nodes::load(&state.data_dir)?;
    let def = list
        .iter()
        .find(|n| n.id == id)
        .cloned()
        .ok_or_else(|| format!("自定义节点「{id}」不在清单里"))?;

    // 缺必填项时当场说清楚，不必等引擎跑起来
    def.merge_args(&serde_json::Map::new())
        .map_err(|e| e.to_string())?;

    let mut flow = Flow::new("__custom_test", "自定义节点试跑");
    flow.add_node(Node::new(
        "t",
        def.label.clone(),
        NodeKind::Custom {
            node: def.id.clone(),
            args: Default::default(),
        },
    ));

    let ax = state.ax.clone();
    let opts = RunOptions {
        custom_nodes: list,
        // exec.kind = "mcp" 的节点试跑时也要找得到插件，否则"明明装好了"
        // 却报「没有安装或已停用」，用户会被引去插件市场重装
        mcp: crate::mcp::engine_config(&state.data_dir),
        ..Default::default()
    };
    let report = tauri::async_runtime::spawn_blocking(move || {
        Engine::new(ax.as_ref(), opts).run(&flow)
    })
    .await
    .map_err(|e| format!("执行线程异常：{e}"))?;

    match report.status {
        RunStatus::Completed => Ok(report
            .steps
            .last()
            .map(|s| s.message.clone())
            .unwrap_or_else(|| "完成".into())),
        _ => Err(report.error.unwrap_or_else(|| "执行失败".into())),
    }
}
