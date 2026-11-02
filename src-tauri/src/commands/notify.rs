//! 通知（Bark 推送）命令层。
//!
//! 很薄：配置读写与掩码在 `crate::settings`，发请求在 `macrpa_core::bark`。
//! 这里只做参数转换和线程调度——**测试推送一定要离开主线程**，
//! 它是真实网络请求，卡住主线程就是整个窗口冻住。

use tauri::State;

use crate::settings::{self, BarkView, FailureNotify, WebhookView};
use crate::state::AppState;
use macrpa_core::webhook::Kind;

/// 打开 系统设置 → 通知。通知节点属性面板的「打开系统设置」按钮用。
///
/// MacRPA 要等第一次请求过授权才会出现在这个列表里，所以面板的引导
/// 顺序是：先「申请通知权限」，被拒绝过才来这里手动打开。
#[tauri::command]
pub fn open_notification_settings() -> Result<(), String> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.notifications")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法打开系统设置：{e}"))
}

#[tauri::command]
pub fn bark_view(state: State<'_, AppState>) -> BarkView {
    settings::bark_view(&state.data_dir)
}

/// 保存配置。`key` 为 `None` = 保留原来的（界面只有掩码，没法回传明文）。
#[tauri::command]
pub fn save_bark(
    state: State<'_, AppState>,
    server: String,
    key: Option<String>,
    group: String,
    sound: String,
    level: String,
) -> Result<BarkView, String> {
    settings::set_bark(&state.data_dir, server, key, group, sound, level)?;
    Ok(settings::bark_view(&state.data_dir))
}

/// 发一条测试推送。
///
/// 用**已保存**的配置而不是界面上的输入框：用户还没点保存就点测试，
/// 测的是"屏幕上那串"，容易造成"测试通过、流程推不出去"。
#[tauri::command]
pub async fn test_bark(state: State<'_, AppState>) -> Result<String, String> {
    let dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let cfg = settings::bark_config(&dir);
        let msg = macrpa_core::bark::Message {
            title: Some("MacRPA"),
            body: "测试推送：配置成功，流程可以推到这台设备了",
            ..Default::default()
        };
        macrpa_core::bark::send(&cfg, &msg)
            .map(|_| "已送达，去手机上看看".to_string())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("推送线程异常：{e}"))?
}

// ---------------------------------------------------------------- 群机器人

#[tauri::command]
pub fn webhooks_view(state: State<'_, AppState>) -> Vec<WebhookView> {
    settings::webhook_views(&state.data_dir)
}

/// 新增或修改一个通道。`id` 空 = 新建；`url` 为 `None` = 保留原地址。
#[tauri::command]
pub fn save_webhook(
    state: State<'_, AppState>,
    id: String,
    kind: Kind,
    name: String,
    url: Option<String>,
) -> Result<Vec<WebhookView>, String> {
    settings::save_webhook(&state.data_dir, id, kind, name, url)?;
    Ok(settings::webhook_views(&state.data_dir))
}

#[tauri::command]
pub fn delete_webhook(state: State<'_, AppState>, id: String) -> Result<Vec<WebhookView>, String> {
    settings::delete_webhook(&state.data_dir, &id)?;
    Ok(settings::webhook_views(&state.data_dir))
}

/// 往指定通道真发一条测试消息。
///
/// 和 `test_bark` 一样用**已保存**的配置，并且必须离开主线程——
/// 这是真实网络请求。
#[tauri::command]
pub async fn test_webhook(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ch = settings::webhook_channels(&dir)
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("找不到通道「{id}」"))?;
        let msg = macrpa_core::webhook::Message {
            title: Some("MacRPA"),
            body: "测试消息：配置成功，流程可以推到这个群了",
        };
        macrpa_core::webhook::send(&ch, &msg)
            .map(|_| format!("已推送到「{}」", ch.display_name()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("推送线程异常：{e}"))?
}

// ---------------------------------------------------------------- 失败自动告警

#[tauri::command]
pub fn failure_notify_view(state: State<'_, AppState>) -> FailureNotify {
    settings::failure_notify(&state.data_dir)
}

/// 整份替换失败告警配置。结构简单（全是布尔与 id 列表），前端直接传整个对象。
#[tauri::command]
pub fn save_failure_notify(
    state: State<'_, AppState>,
    cfg: FailureNotify,
) -> Result<FailureNotify, String> {
    settings::set_failure_notify(&state.data_dir, cfg)?;
    Ok(settings::failure_notify(&state.data_dir))
}
