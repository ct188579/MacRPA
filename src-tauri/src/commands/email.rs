//! 邮件账号命令层。
//!
//! 只做参数转换与线程调度：协议、MIME、IMAP 都在 `macrpa_core::email`，
//! 清单读写与掩码在 `crate::email`。这一层薄是好事 —— 薄就不会有第二份判断。

use tauri::State;

use crate::email::{self, AccountInput, EmailView, TestResult};
use crate::state::AppState;

#[tauri::command]
pub fn email_accounts(state: State<'_, AppState>) -> EmailView {
    email::view(&state.data_dir)
}

/// 新增或编辑账号。返回整份视图，前端一次 setState 就够了。
#[tauri::command]
pub fn save_email_account(
    state: State<'_, AppState>,
    input: AccountInput,
) -> Result<EmailView, String> {
    email::upsert(&state.data_dir, input)?;
    Ok(email::view(&state.data_dir))
}

#[tauri::command]
pub fn remove_email_account(state: State<'_, AppState>, id: String) -> Result<EmailView, String> {
    email::remove(&state.data_dir, &id)?;
    Ok(email::view(&state.data_dir))
}

/// 连接测试会真连服务器（SMTP 握手 + IMAP 登录），20 秒量级，
/// 必须离开主线程，否则窗口在点下按钮的瞬间就卡住。
#[tauri::command]
pub async fn test_email_account(
    state: State<'_, AppState>,
    id: String,
) -> Result<TestResult, String> {
    let dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || email::test(&dir, &id))
        .await
        .map_err(|e| format!("测试线程异常：{e}"))?
}

/// 发一封测试信。`to` 留空 = 发给自己。
#[tauri::command]
pub async fn send_test_email(
    state: State<'_, AppState>,
    id: String,
    to: String,
) -> Result<String, String> {
    let dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || email::send_test(&dir, &id, &to))
        .await
        .map_err(|e| format!("发送线程异常：{e}"))?
}
