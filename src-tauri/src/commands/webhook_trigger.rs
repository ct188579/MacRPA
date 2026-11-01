//! Webhook 触发服务的命令层：状态 / 开放范围 / 重启。
//!
//! 服务本体在 `crate::webhook_server`。这里管"什么时候在跑"：
//! 有声明触发器的流程才启动；改了绑定范围 / 端口要重启才生效。

use serde::Serialize;
use tauri::State;

use crate::settings;
use crate::state::AppState;
use crate::webhook_server::{self, WebhookEndpoint};

/// 给界面的一份服务状态。
#[derive(Debug, Clone, Serialize)]
pub struct WebhookTriggerStatus {
    pub running: bool,
    pub port: u16,
    /// 当前是否允许局域网访问（跑着的服务以这个为准）
    pub lan: bool,
    /// 启动失败的原因（端口被占等）；None = 正常
    pub error: Option<String>,
    /// 所有声明了 webhook 触发器的流程（URL 拼好给界面复制）
    pub endpoints: Vec<WebhookEndpoint>,
    /// 请求示例（wait=1 同步等结果）
    pub example: String,
}

#[tauri::command]
pub fn webhook_trigger_status(state: State<'_, AppState>) -> WebhookTriggerStatus {
    build_status(&state)
}

#[tauri::command]
pub fn webhook_trigger_set_lan(state: State<'_, AppState>, on: bool) -> Result<WebhookTriggerStatus, String> {
    settings::set_webhook_trigger_lan(&state.data_dir, on)?;
    restart(&state);
    Ok(build_status(&state))
}

/// 重新评估"该不该在跑"：先停旧的，再按当前流程库启动。
/// 添加 / 删除 webhook 触发器后前端调一次，状态就对上了。
#[tauri::command]
pub fn webhook_trigger_restart(state: State<'_, AppState>) -> WebhookTriggerStatus {
    restart(&state);
    build_status(&state)
}

fn restart(state: &State<'_, AppState>) {
    // 先停旧服务（Drop 里会置关停标志）
    if let Some(srv) = state.webhook.lock().unwrap().take() {
        srv.stop();
    }
    *state.webhook_error.lock().unwrap() = None;

    let eps = webhook_server::endpoints(&state.flows.lock().unwrap());
    if eps.is_empty() {
        return; // 没有触发器就不占端口
    }
    let port = settings::webhook_trigger_port(&state.data_dir);
    let lan = settings::webhook_trigger_lan(&state.data_dir);
    match webhook_server::WebhookServer::start(state.ctx(), port, lan) {
        Ok(srv) => *state.webhook.lock().unwrap() = Some(srv),
        Err(e) => {
            *state.webhook_error.lock().unwrap() =
                Some(format!("端口 {port} 启动失败：{e}（可能被别的程序占用，换个端口或释放它）"))
        }
    }
}

fn build_status(state: &State<'_, AppState>) -> WebhookTriggerStatus {
    let running = state.webhook.lock().unwrap().is_some();
    let lan = state.webhook.lock().unwrap().as_ref().map(|s| s.lan()).unwrap_or_else(|| settings::webhook_trigger_lan(&state.data_dir));
    let port = settings::webhook_trigger_port(&state.data_dir);
    let endpoints = webhook_server::endpoints(&state.flows.lock().unwrap());
    let host = if lan { "<本机局域网IP>" } else { "127.0.0.1" };
    let example = endpoints
        .first()
        .map(|e| {
            format!(
                "curl \"http://{host}:{port}/run/{}?limit=3\"  ·  加 &wait=1 同步等结果",
                e.token
            )
        })
        .unwrap_or_default();
    WebhookTriggerStatus {
        running,
        port,
        lan,
        error: state.webhook_error.lock().unwrap().clone(),
        endpoints,
        example,
    }
}
