//! 邮件触发的命令层：状态 / 重启。守护本体在 `crate::email_trigger`。

use serde::Serialize;
use tauri::State;

use crate::email_trigger::{self, EmailTriggerItem};
use crate::state::AppState;

/// 给界面的一份服务状态。
#[derive(Debug, Clone, Serialize)]
pub struct EmailTriggerStatus {
    pub running: bool,
    /// 轮询间隔（秒），界面显示"每 2 分钟查一次"
    pub poll_secs: u64,
    /// 所有声明了邮件触发的流程
    pub triggers: Vec<EmailTriggerItem>,
}

#[tauri::command]
pub fn email_trigger_status(state: State<'_, AppState>) -> EmailTriggerStatus {
    build_status(state)
}

/// 添加 / 删除邮件触发器后调：服务按当前流程库重新评估"该不该在跑"。
#[tauri::command]
pub fn email_trigger_restart(state: State<'_, AppState>) -> EmailTriggerStatus {
    if let Some(svc) = state.email_trigger.lock().unwrap().take() {
        svc.stop();
    }
    let items = email_trigger::triggers(&state.flows.lock().unwrap());
    if !items.is_empty() {
        match email_trigger::EmailTriggerService::start(state.ctx()) {
            Ok(svc) => *state.email_trigger.lock().unwrap() = Some(svc),
            Err(e) => eprintln!("[MacRPA] 邮件触发守护启动失败：{e}"),
        }
    }
    build_status(state)
}

fn build_status(state: State<'_, AppState>) -> EmailTriggerStatus {
    EmailTriggerStatus {
        running: state.email_trigger.lock().unwrap().is_some(),
        poll_secs: email_trigger::POLL_SECS,
        triggers: email_trigger::triggers(&state.flows.lock().unwrap()),
    }
}
