//! 邮件触发守护：常驻轮询邮箱，命中条件的新邮件触发对应流程。
//!
//! **为什么轮询而不是 IMAP IDLE**：`openssl s_client` 命令流做 IDLE 要自己
//! 维持长连接、处理挂断重连，工程量翻倍还多一种"悄悄断了"的失败模式。
//! 两分钟一轮对"收个邮件跑个流程"足够及时，失败模式只有一种（这轮没连上）。
//!
//! **去重**：IMAP 的 UNSEEN 不会因为我们读了就变 SEEN（`email_read` 刻意用
//! BODY.PEEK 不改已读状态），所以处理过哪封必须自己记账——
//! `email-trigger-state.json` 里存 `{账号:邮箱夹:uid}`，上限 1000 条滚动淘汰。
//!
//! **基线**：状态文件第一次建立时（新装 / 删过状态），当轮命中的**全部只记账
//! 不触发**——否则应用每次启动都会把邮箱里攒的历史未读跑一遍，谁也受不了。
//! 代价是"装好触发器后恰好在那两分钟里来的第一封信"也要等下一轮，可接受。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use macrpa_core::flow::{Flow, Trigger};
use macrpa_core::value::Value;
use serde::{Deserialize, Serialize};

use crate::state::RunCtx;

/// 轮询间隔。两分钟对邮件足够"实时"；更快只是给 IMAP 服务器添堵。
pub const POLL_SECS: u64 = 120;
/// 每轮每账号最多取的信数（配合 search_criteria 的 UNSEEN / 关键词过滤）。
const FETCH_LIMIT: usize = 20;

pub struct EmailTriggerService {
    shutdown: Arc<AtomicBool>,
}

impl EmailTriggerService {
    pub fn start(ctx: RunCtx) -> std::io::Result<Self> {
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        std::thread::Builder::new()
            .name("email-trigger".into())
            .spawn(move || loop {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                poll_all(&ctx);
                for _ in 0..POLL_SECS {
                    if flag.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            })?;
        Ok(Self { shutdown })
    }

    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

impl Drop for EmailTriggerService {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 给界面状态的一条触发项。
#[derive(Debug, Clone, Serialize)]
pub struct EmailTriggerItem {
    pub flow_id: String,
    pub flow_name: String,
    pub account: String,
    pub query: String,
}

/// 当前有哪些流程声明了邮件触发。
pub fn triggers(flows: &[Flow]) -> Vec<EmailTriggerItem> {
    let mut out = Vec::new();
    for f in flows {
        for t in &f.triggers {
            if let Trigger::Email { account, query } = t {
                out.push(EmailTriggerItem {
                    flow_id: f.id.clone(),
                    flow_name: f.name.clone(),
                    account: account.clone(),
                    query: query.clone(),
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- 处理状态

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SeenState {
    /// `{账号id:邮箱夹:uid}` → 处理时间（ISO 8601）
    seen: HashMap<String, String>,
}

fn state_file(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("email-trigger-state.json")
}

fn load_seen(data_dir: &std::path::Path) -> SeenState {
    let Ok(text) = std::fs::read_to_string(state_file(data_dir)) else {
        return SeenState::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_seen(data_dir: &std::path::Path, state: &SeenState) {
    let path = state_file(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, serde_json::to_string(state).unwrap_or_default());
}

fn dedup_key(account_id: &str, mailbox: &str, uid: u32) -> String {
    format!("{account_id}:{mailbox}:{uid}")
}

/// 一轮轮询：扫所有声明了邮件触发的流程。
///
/// 单独抽出来（不用 self）是为了测试能直接喂假数据路径——真实轮询里
/// IMAP 走系统 `openssl`，单测环境跑不了；能测的是"命中 → 触发 → 记账"、
/// "已见过 → 跳过"、"基线轮只记账"这三条主干。
pub fn poll_all(ctx: &RunCtx) {
    let flows = ctx.flows.lock().unwrap().clone();
    let items = triggers(&flows);
    if items.is_empty() {
        return;
    }
    let accounts = crate::email::engine_config(&ctx.data_dir);
    let mut seen = load_seen(&ctx.data_dir);
    let baseline = seen.seen.is_empty();

    // 同一账号多流程共享一轮取信，避免两分钟里对同一邮箱登录两次
    let mut fetched: HashMap<String, Vec<macrpa_core::email::Mail>> = HashMap::new();
    for item in &items {
        let Some(acc) = accounts.iter().find(|a| a.id == item.account) else {
            tracing::warn!(
                "邮件触发的账号「{}」不存在（流程「{}」），到设置 → 通知 → 邮件里检查",
                item.account,
                item.flow_name
            );
            continue;
        };
        if !fetched.contains_key(&item.account) {
            match macrpa_core::email::fetch(
                acc,
                "INBOX",
                &item.query,
                FETCH_LIMIT,
                macrpa_core::email::DEFAULT_TIMEOUT_SECS,
            ) {
                Ok(list) => {
                    fetched.insert(item.account.clone(), list);
                }
                Err(e) => {
                    tracing::warn!("邮件触发取信失败（{}）：{e}", acc.email);
                    continue;
                }
            }
        }
        let Some(mails) = fetched.get(&item.account) else { continue };
        let flow = flows
            .iter()
            .find(|f| f.id == item.flow_id)
            .cloned()
            .expect("items 就是从这份 flows 里抽的");
        for mail in mails {
            let key = dedup_key(&item.account, "INBOX", mail.uid);
            if seen.seen.contains_key(&key) {
                continue;
            }
            seen.seen.insert(
                key,
                chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            );
            if baseline {
                // 基线轮：只记账不触发，防止历史未读雪崩
                continue;
            }
            let mut extra = std::collections::HashMap::new();
            extra.insert("email_from".to_string(), Value::Str(mail.from.clone()));
            extra.insert("email_subject".to_string(), Value::Str(mail.subject.clone()));
            extra.insert("email_body".to_string(), Value::Str(mail.body.clone()));
            extra.insert("email_date".to_string(), Value::Str(mail.date.clone()));
            match crate::execute_flow_full(ctx, &flow, Default::default(), extra) {
                Ok(report) => tracing::info!(
                    "邮件触发「{}」（{}）→ {}，{} 步",
                    flow.name,
                    mail.subject,
                    crate::status_text(report.status),
                    report.steps.len()
                ),
                // 并发拒绝（流程正在跑）很常见：这封信已经记了账，下一轮
                // 同一封信不会再触发——宁可少跑一次也不能重复跑
                Err(e) => tracing::warn!("邮件触发「{}」未执行：{e}", flow.name),
            }
        }
    }

    // 滚动淘汰：只留最近 1000 条，文件不无限膨胀
    if seen.seen.len() > 1000 {
        let mut by_time: Vec<_> = seen.seen.iter().collect();
        by_time.sort_by(|a, b| b.1.cmp(a.1)); // ISO 8601 字符串按字典序即时间序
        seen.seen = by_time
            .into_iter()
            .take(1000)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
    }
    save_seen(&ctx.data_dir, &seen);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seen_state_round_trips() {
        let dir = std::env::temp_dir().join(format!("macrpa-et-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = SeenState::default();
        s.seen.insert("a:INBOX:1".into(), "2026-01-01".into());
        save_seen(&dir, &s);
        let back = load_seen(&dir);
        assert_eq!(back.seen.get("a:INBOX:1").map(String::as_str), Some("2026-01-01"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_state_file_is_empty_baseline() {
        let dir = std::env::temp_dir().join(format!("macrpa-et-{}", uuid::Uuid::new_v4()));
        assert!(load_seen(&dir).seen.is_empty(), "新装的机器就是基线轮");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dedup_key_uses_all_three_parts() {
        assert_ne!(
            dedup_key("a", "INBOX", 1),
            dedup_key("a", "Archive", 1),
            "换邮箱夹不能撞"
        );
    }
}
