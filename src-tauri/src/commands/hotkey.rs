//! 热键相关命令：状态 / 开关 / 重载 / 组合键校验。
//!
//! 「开关」只有一个：`set_hotkeys_enabled`。开关同时决定两件事——
//! 现在是否监听、下次启动是否自动常驻。两个开关语义重叠会让用户分不清
//! "我打开了为什么没生效"，所以合成一个。

use std::collections::HashMap;

use serde::Serialize;
use tauri::State;

use macrpa_core::flow::Trigger;
use macrpa_core::hotkey::{self, Registry};
use macrpa_core::ports::AxEngine;

use crate::hotkeys::{Fire, HotkeyService};
use crate::state::AppState;

/// 一个热键触发器的注册状态。
#[derive(Debug, Clone, Serialize)]
pub struct BindingInfo {
    /// `flow_id#index`，与触发器列表里的行对应
    pub id: String,
    pub flow_id: String,
    pub flow_name: String,
    pub index: usize,
    /// 规范化后的 combo（`cmd+shift+r`）
    pub combo: String,
    /// 符号写法（`⇧⌘R`）
    pub display: String,
    /// `active` / `conflict` / `invalid`
    pub state: &'static str,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceInfo {
    pub running: bool,
    /// 辅助功能权限。没有它连 tap 都建不起来
    pub accessibility: bool,
    /// 下次启动是否自动开始监听
    pub autostart: bool,
    pub active: usize,
    pub fired: u64,
    pub skipped: u64,
    pub last_error: Option<String>,
    pub bindings: Vec<BindingInfo>,
    pub recent: Vec<Fire>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HotkeyParse {
    pub ok: bool,
    pub combo: String,
    pub display: String,
    pub error: Option<String>,
}

/// 组合键校验 + 规范化。输入框实时调用。
#[tauri::command]
pub fn describe_hotkey(combo: String) -> HotkeyParse {
    if combo.trim().is_empty() {
        return HotkeyParse {
            ok: false,
            combo: String::new(),
            display: String::new(),
            error: Some("请输入组合键，例如 cmd+shift+r 或 ⌘⇧R".into()),
        };
    }
    match hotkey::parse(&combo) {
        Ok(h) => HotkeyParse {
            ok: true,
            combo: h.combo,
            display: h.display,
            error: None,
        },
        Err(e) => HotkeyParse {
            ok: false,
            combo: combo.clone(),
            display: String::new(),
            error: Some(e.to_string()),
        },
    }
}

#[tauri::command]
pub fn hotkey_status(state: State<'_, AppState>) -> ServiceInfo {
    build_info(&state)
}

/// 打开 / 关闭热键服务（同时记住下次启动是否常驻）。
#[tauri::command]
pub fn set_hotkeys_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<ServiceInfo, String> {
    if enabled {
        state.hotkeys.start(state.ctx())?;
    } else {
        state.hotkeys.stop();
    }
    crate::hotkeys::set_autostart(&state.data_dir, enabled)?;
    Ok(build_info(&state))
}

/// 流程改动后重建注册表。服务没开时只是一个空操作（返回当前状态）。
#[tauri::command]
pub fn reload_hotkeys(state: State<'_, AppState>) -> Result<ServiceInfo, String> {
    state.hotkeys.reload(state.ctx())?;
    Ok(build_info(&state))
}

fn build_info(state: &State<'_, AppState>) -> ServiceInfo {
    let flows = state.flows.lock().unwrap().clone();
    let reqs = HotkeyService::requests(&flows);
    let reg = Registry::build(&reqs);

    // id → 被拒原因。撞车和非法组合键都在这里，靠 parse 是否成功区分。
    let rejected: HashMap<&str, &str> = reg
        .rejected()
        .iter()
        .map(|r| (r.id.as_str(), r.reason.as_str()))
        .collect();

    let mut bindings = Vec::new();
    for f in &flows {
        for (i, t) in f.triggers.iter().enumerate() {
            let Trigger::Hotkey { combo } = t else {
                continue;
            };
            let id = format!("{}#{}", f.id, i);
            let (canon, display, state_s, detail) = match hotkey::parse(combo) {
                Err(e) => (
                    combo.clone(),
                    combo.clone(),
                    "invalid",
                    Some(e.to_string()),
                ),
                Ok(h) => match rejected.get(id.as_str()) {
                    Some(reason) => (
                        h.combo,
                        h.display,
                        "conflict",
                        Some((*reason).to_string()),
                    ),
                    None => (h.combo, h.display, "active", None),
                },
            };
            bindings.push(BindingInfo {
                id,
                flow_id: f.id.clone(),
                flow_name: f.name.clone(),
                index: i,
                combo: canon,
                display,
                state: state_s,
                detail,
            });
        }
    }

    let (running, fired, skipped, last_error, recent) = state.hotkeys.snapshot();
    ServiceInfo {
        running,
        accessibility: state.ax.permission().accessibility,
        autostart: crate::hotkeys::autostart(&state.data_dir),
        active: bindings.iter().filter(|b| b.state == "active").count(),
        fired,
        skipped,
        last_error,
        bindings,
        recent,
    }
}
