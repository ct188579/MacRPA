//! 拾取器与元素检查命令。
//!
//! `pick` 是产品最核心的交互：给定屏幕坐标，返回元素 + 候选选择器 +
//! 每个候选在目标应用中的命中数量（用于判断"是否唯一命中"）。

use serde::Serialize;
use tauri::State;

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
pub fn snapshot_at(state: State<'_, AppState>, x: f64, y: f64) -> Result<ElementSnapshot, String> {
    state
        .ax
        .snapshot_at(Point::new(x, y))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pick(state: State<'_, AppState>, x: f64, y: f64) -> Result<PickResult, String> {
    let element = state
        .ax
        .snapshot_at(Point::new(x, y))
        .map_err(|e| e.to_string())?;

    let window_rect = state.ax.window_rect(element.handle).ok().flatten();
    let view = element.to_view(window_rect);
    let selector = Selector::generate(&view);

    // 统计每个候选在目标应用树中的命中数
    let mut hits = vec![0usize; selector.candidates.len()];
    let pid = state.ax.pid_of(element.handle).ok();
    if let Some(pid) = pid {
        if let Ok(root) = state.ax.snapshot_app(pid, 20) {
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
