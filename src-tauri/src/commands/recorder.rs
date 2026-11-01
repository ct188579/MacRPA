//! 录制器命令：开始 / 停止（出草稿）/ 提交草稿。
//!
//! **为什么停止不再直接生成流程**：录完才发现"刚才那一下点错了"是常态，
//! 以前只能生成完再去画布上删节点。现在停止只产出**草稿**（步骤列表），
//! 用户在面板里删改、调顺序、改文案，确认后才落成流程。

use serde::{Deserialize, Serialize};
use tauri::State;

use macrpa_core::flow::{Flow, NodeKind};
use macrpa_core::record::flow_from_steps;

use crate::recorder::LiveState;
use crate::state::AppState;

/// 草稿里的一步。
///
/// `node` 直接放 NodeKind 的 JSON（`{"type":"click",…}`）而不是拆成十几个字段：
/// 前端只改它关心的那几个（文本、次数、行数），其余原样带回来，
/// 加新节点类型时这里不用跟着改。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftStep {
    pub node: serde_json::Value,
    pub label: String,
    pub at_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct RecordingDraft {
    pub steps: Vec<DraftStep>,
    pub notes: Vec<String>,
}

#[tauri::command]
pub fn recorder_status(state: State<'_, AppState>) -> LiveState {
    state.recorder.live()
}

#[tauri::command]
pub fn start_recording(state: State<'_, AppState>) -> Result<(), String> {
    state.recorder.start(state.ax.clone())
}

/// 停止录制，返回可编辑的草稿。`discard = true` 表示整段丢掉。
#[tauri::command]
pub fn stop_recording(
    state: State<'_, AppState>,
    discard: Option<bool>,
) -> Result<RecordingDraft, String> {
    let outcome = state.recorder.stop()?;
    let notes = outcome.notes;

    if discard.unwrap_or(false) {
        return Ok(RecordingDraft {
            steps: Vec::new(),
            notes,
        });
    }

    let (steps, _) = outcome.recorder.into_parts();
    let steps = steps
        .into_iter()
        .map(|s| DraftStep {
            node: serde_json::to_value(&s.node).unwrap_or(serde_json::Value::Null),
            label: s.label,
            at_ms: s.at_ms,
        })
        .collect();

    Ok(RecordingDraft { steps, notes })
}

/// 把（用户改过的）草稿落成流程。
#[tauri::command]
pub fn commit_recording(
    state: State<'_, AppState>,
    steps: Vec<DraftStep>,
    name: Option<String>,
) -> Result<Flow, String> {
    if steps.is_empty() {
        return Err("没有可生成的步骤".into());
    }

    let mut pairs: Vec<(NodeKind, String)> = Vec::with_capacity(steps.len());
    for (i, s) in steps.into_iter().enumerate() {
        let kind: NodeKind = serde_json::from_value(s.node)
            .map_err(|e| format!("第 {} 步的数据不合法：{e}", i + 1))?;
        let label = if s.label.trim().is_empty() {
            kind.type_name().to_string()
        } else {
            s.label
        };
        pairs.push((kind, label));
    }

    let name = name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(default_name);

    let flow = flow_from_steps(pairs, new_flow_id(), name)
        .ok_or_else(|| "没有可生成的步骤".to_string())?;

    state.save_flow(&flow)?;
    state.flows.lock().unwrap().push(flow.clone());
    if let Err(e) = crate::snapshots::create(&state.data_dir, &flow, Some("录制生成")) {
        tracing::warn!("录制生成后创建快照失败: {e}");
    }
    Ok(flow)
}

fn new_flow_id() -> String {
    let short = uuid::Uuid::new_v4().to_string();
    format!("flow-{}", &short[..8])
}

fn default_name() -> String {
    format!("录制 {}", chrono::Local::now().format("%m-%d %H:%M"))
}
