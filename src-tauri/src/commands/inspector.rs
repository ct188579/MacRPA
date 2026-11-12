//! 拾取器与元素检查命令。
//!
//! `pick` 是产品最核心的交互：给定屏幕坐标，返回元素 + 候选选择器 +
//! 每个候选在目标应用中的命中数量（用于判断"是否唯一命中"）。
//!
//! AX 查询是**同步阻塞**的（目标 App 冷启动时最坏要等几秒），所以这两个命令
//! 都丢进 `spawn_blocking`：主线程要留给 WebView 的事件循环，别让界面卡住。

use serde::Serialize;
use tauri::State;

use macrpa_ax::NativeAxEngine;
use macrpa_core::error::CoreError;
use macrpa_core::geom::{Point, Rect};
use macrpa_core::ports::{AxEngine, ElementSnapshot};
use macrpa_core::selector::{Selector, SelectorCandidate};

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct PickResult {
    pub element: ElementSnapshot,
    pub window_rect: Option<Rect>,
    /// 元素所属进程，画布编辑目标时直接写入 `Target.app.pid`
    pub pid: Option<i32>,
    /// 按稳定性排序的候选选择器
    pub candidates: Vec<SelectorCandidate>,
    /// 与 `candidates` 一一对应的命中数量。1 表示唯一命中（理想值）。
    pub hits: Vec<usize>,
}

#[tauri::command]
pub fn snapshot_app(
    state: State<'_, AppState>,
    pid: i32,
    depth: Option<usize>,
) -> Result<ElementSnapshot, String> {
    state
        .ax
        .snapshot_app(pid, depth.unwrap_or(12))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn snapshot_at(
    state: State<'_, AppState>,
    x: f64,
    y: f64,
) -> Result<ElementSnapshot, String> {
    let ax = state.ax.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ax.snapshot_at(Point::new(x, y)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("读取元素失败：{e}"))?
}

#[tauri::command]
pub async fn pick(state: State<'_, AppState>, x: f64, y: f64) -> Result<PickResult, String> {
    let ax = state.ax.clone();
    tauri::async_runtime::spawn_blocking(move || pick_at(&ax, x, y))
        .await
        .map_err(|e| format!("拾取失败：{e}"))?
}

fn pick_at(ax: &NativeAxEngine, x: f64, y: f64) -> Result<PickResult, String> {
    let element = ax
        .snapshot_at(Point::new(x, y))
        .map_err(ax_error_text)?;

    let window_rect = ax.window_rect(element.handle).ok().flatten();
    let view = element.to_view(window_rect);
    let selector = Selector::generate(&view);

    // 统计每个候选在目标应用树中的命中数
    let mut hits = vec![0usize; selector.candidates.len()];
    let pid = ax.pid_of(element.handle).ok();
    if let Some(pid) = pid {
        if let Ok(root) = ax.snapshot_app(pid, 20) {
            let views: Vec<_> = root
                .flatten()
                .iter()
                .map(|n| n.to_view(window_rect))
                .collect();
            for (i, cand) in selector.candidates.iter().enumerate() {
                hits[i] = views.iter().filter(|v| cand.score(v) >= 0.75).count();
            }
        }
    }

    Ok(PickResult {
        element,
        window_rect,
        pid,
        candidates: selector.candidates,
        hits,
    })
}

/// 把 -25204 翻译成用户能照着做的提示；其余错误原样透出。
fn ax_error_text(e: CoreError) -> String {
    match e {
        CoreError::AxFailure(_, -25204) => {
            "目标应用没有响应辅助功能请求（可能正忙，或尚未启用辅助功能支持）。\
             等它响应后再拾取，或改用坐标点击。"
                .into()
        }
        other => other.to_string(),
    }
}
