//! 触发器的展示文案与 launchd 映射。
//!
//! 放在 app 层而不是 core，是因为 cron 的解析/描述在 `macrpa-platform`，
//! 而 core 不能反向依赖 platform。

use std::path::PathBuf;

use macrpa_core::flow::Trigger;
use macrpa_platform::scheduler::{CronSpec, ScheduleKind};

/// 稳定的类型标识，前端按它选表单。
pub fn kind(t: &Trigger) -> &'static str {
    match t {
        Trigger::Manual => "manual",
        Trigger::Schedule { .. } => "schedule",
        Trigger::FileWatch { .. } => "file_watch",
        Trigger::Hotkey { .. } => "hotkey",
        Trigger::Webhook { .. } => "webhook",
        Trigger::Email { .. } => "email",
        Trigger::Login => "login",
    }
}

/// 人类可读描述。
pub fn summary(t: &Trigger) -> String {
    match t {
        Trigger::Manual => "手动".into(),
        Trigger::Schedule { cron } => CronSpec::parse(cron)
            .map(|c| c.describe())
            .unwrap_or_else(|_| format!("cron 非法：{cron}")),
        Trigger::FileWatch { path } => format!("文件变化：{path}"),
        Trigger::Hotkey { combo } => format!("热键 {combo}"),
        Trigger::Webhook { token } => format!("Webhook（token {}…）", short_token(token)),
        Trigger::Email { account, query } => {
            let q = if query.trim().is_empty() { "未读".to_string() } else { query.trim().to_string() };
            format!("邮件触发（{q}）")
        }
        Trigger::Login => "登录时".into(),
    }
}

/// token 只露前 8 位：日志和列表里能对上"是哪条"，又不能拿它发请求。
pub fn short_token(token: &str) -> String {
    token.chars().take(8).collect()
}

/// 英文版人类可读描述（界面切成英文时用，中文那套照旧）。
///
/// 前端按语言二选一，而不是把 lang 传进来：这些字符串还会进 launchd 日志和
/// CLI 输出，那些地方只该有一种语言。
pub fn summary_en(t: &Trigger) -> String {
    match t {
        Trigger::Manual => "Manual".into(),
        Trigger::Schedule { cron } => CronSpec::parse(cron)
            .map(|c| c.describe_en())
            .unwrap_or_else(|_| format!("invalid cron: {cron}")),
        Trigger::FileWatch { path } => format!("File change: {path}"),
        Trigger::Hotkey { combo } => format!("Hotkey {combo}"),
        Trigger::Webhook { token } => format!("Webhook (token {}…)", short_token(token)),
        Trigger::Email { query, .. } => {
            let q = if query.trim().is_empty() { "unseen".to_string() } else { query.trim().to_string() };
            format!("Email trigger ({q})")
        }
        Trigger::Login => "At login".into(),
    }
}

/// 不能交给 launchd 的原因，英文版。与 `to_schedule_kind` 的 Err 文案一一对应。
pub fn reason_en(t: &Trigger) -> String {
    match t {
        Trigger::Schedule { cron } => CronSpec::parse(cron)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default(),
        Trigger::FileWatch { path } => {
            if path.trim().is_empty() {
                "Watch path is empty".into()
            } else {
                String::new()
            }
        }
        Trigger::Login => String::new(),
        Trigger::Manual => "Manual triggers need no launchd job".into(),
        Trigger::Hotkey { .. } => {
            "Hotkeys are watched by the running app, not by launchd (flip the switch under Hotkey service)"
                .into()
        }
        Trigger::Webhook { .. } => {
            "Webhooks are served by the running app on a local port, not by launchd".into()
        }
        Trigger::Email { .. } => {
            "Email triggers poll the mailbox from the running app, not from launchd".into()
        }
    }
}

/// 能不能交给 launchd 跑。
pub fn is_schedulable(t: &Trigger) -> bool {
    matches!(
        t,
        Trigger::Schedule { .. } | Trigger::FileWatch { .. } | Trigger::Login
    )
}

pub fn to_schedule_kind(t: &Trigger) -> Result<ScheduleKind, String> {
    match t {
        Trigger::Schedule { cron } => CronSpec::parse(cron)
            .map(ScheduleKind::Calendar)
            .map_err(|e| e.to_string()),
        Trigger::FileWatch { path } => {
            if path.trim().is_empty() {
                return Err("文件监听路径为空".into());
            }
            Ok(ScheduleKind::WatchPaths(vec![PathBuf::from(path)]))
        }
        Trigger::Login => Ok(ScheduleKind::AtLogin),
        Trigger::Manual => Err("手动触发不需要安装定时任务".into()),
        Trigger::Hotkey { .. } => Err(
            "热键由应用常驻监听，不能装成 launchd 任务（在下面「热键服务」里打开开关即可生效）"
                .into(),
        ),
        Trigger::Webhook { .. } => Err(
            "Webhook 由应用常驻的本地端口服务，不能装成 launchd 任务（应用开着就生效）".into()
        ),
        Trigger::Email { .. } => Err(
            "邮件触发由应用常驻轮询邮箱，不能装成 launchd 任务（应用开着就生效）".into()
        ),
    }
}
