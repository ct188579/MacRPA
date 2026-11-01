//! Notion 集成（官方 REST API，`api.notion.com/v1`）。
//!
//! 和整个项目的插件哲学一致：**不引 SDK**，直接对 REST API 发请求——
//! Notion 的 API 面很稳，四个动作覆盖 RPA 最常用的读写：
//! - `query_db`：查数据库（POST `/databases/{id}/query`），筛选/排序/分页都写在 payload 里
//! - `create_page`：建页面（POST `/pages`），payload 里给 parent + properties
//! - `append_blocks`：往页面/块后追加内容块（PATCH `/blocks/{id}/children`）
//! - `retrieve`：读一个页面（GET `/pages/{id}`）
//!
//! 集成 token 在 Notion「Integrations」里建，形如 `ntn_...` 或 `secret_...`。
//! 结果一律是原始 JSON 文本存进变量（下游 AI 节点 / HTTP 节点都能继续加工），
//! 错误时把 Notion 返回的 `message` 原样带出来——比裸状态码好排查得多。

use serde_json::Value as Json;

use crate::error::{CoreError, CoreResult};
use crate::http;

/// Notion API 版本头。固定官方日期版本，API 变更不会悄悄破坏已有流程。
pub const NOTION_VERSION: &str = "2022-06-28";
const BASE: &str = "https://api.notion.com/v1";

/// 四个动作。写字符串而不是 enum：与节点面板的下拉值、流程 JSON 保持一致。
pub const ACTIONS: [&str; 4] = ["query_db", "create_page", "append_blocks", "retrieve"];

/// 一次调用的结果。`ok` 由状态码决定，body 是原始 JSON。
#[derive(Debug, Clone)]
pub struct NotionResult {
    pub status: u16,
    pub body: String,
}

impl NotionResult {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// 校验动作名 + payload 是合法 JSON。抽出来让 engine 和测试共用。
pub fn validate_action(action: &str, payload: Option<&str>) -> CoreResult<()> {
    if !ACTIONS.contains(&action.trim()) {
        return Err(CoreError::Other(format!(
            "Notion 动作「{action}」不认识（可用 {}）",
            ACTIONS.join(" / ")
        )));
    }
    if let Some(p) = payload.map(str::trim).filter(|s| !s.is_empty()) {
        if serde_json::from_str::<Json>(p).is_err() {
            return Err(CoreError::Other(
                "Notion payload 不是合法 JSON（query_db / create_page / append_blocks 都要求 JSON 对象）"
                    .into(),
            ));
        }
    }
    Ok(())
}

/// 按 Notion 错误响应的形状抽 `message`；抽不到就把 body 原样带上（截断）。
fn describe_error_body(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Json>(body) {
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            return msg.to_string();
        }
    }
    body.chars().take(200).collect()
}

/// 拼 API URL。target 里的空白要去掉（用户从 Notion 复制 ID 时常带上不可见字符）。
fn url_for(action: &str, target: &str) -> String {
    let id = target.trim().replace(' ', "");
    match action.trim() {
        "query_db" => format!("{BASE}/databases/{id}/query"),
        "create_page" => format!("{BASE}/pages"),
        "append_blocks" => format!("{BASE}/blocks/{id}/children"),
        // retrieve 默认按页面读；读数据库用 query_db 更合适
        _ => format!("{BASE}/pages/{id}"),
    }
}

/// 调一次 Notion API。`token` 为集成 token（不校验前缀，Notion 换格式也不碎）。
pub fn call(
    token: &str,
    action: &str,
    target: &str,
    payload: Option<&str>,
    timeout_secs: u64,
) -> CoreResult<NotionResult> {
    let token = token.trim();
    if token.is_empty() {
        return Err(CoreError::Other(
            "Notion token 为空：填集成 token（Integrations 页面生成），或设环境变量 NOTION_TOKEN".into(),
        ));
    }
    validate_action(action, payload)?;

    let method = match action.trim() {
        "retrieve" => "GET",
        "append_blocks" => "PATCH",
        // query_db 是 POST /query，create_page 是 POST /pages
        _ => "POST",
    };
    let body = payload.map(str::trim).filter(|s| !s.is_empty());
    // retrieve 是 GET，带 body 会直接被 Notion 拒
    let body = if method == "GET" { None } else { body };
    let headers = vec![
        format!("Authorization: Bearer {token}"),
        format!("Notion-Version: {NOTION_VERSION}"),
        "Content-Type: application/json".into(),
    ];
    let url = url_for(action, target);
    let resp = http::request_full(method, &url, body, &headers, timeout_secs)?;
    if !(200..300).contains(&resp.status) {
        let status = resp.status;
        return Err(CoreError::Other(format!(
            "Notion API HTTP {status}：{}",
            describe_error_body(&resp.body)
        )));
    }
    Ok(NotionResult {
        status: resp.status,
        body: resp.body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_urls_map_correctly() {
        assert_eq!(
            url_for("query_db", "abc123"),
            format!("{BASE}/databases/abc123/query")
        );
        assert_eq!(url_for("create_page", "ignored"), format!("{BASE}/pages"));
        assert_eq!(
            url_for("append_blocks", " blk 456 "),
            format!("{BASE}/blocks/blk456/children")
        );
        assert_eq!(url_for("retrieve", "p789"), format!("{BASE}/pages/p789"));
    }

    #[test]
    fn validate_rejects_unknown_action_and_bad_json() {
        assert!(validate_action("query_db", Some(r#"{"page_size":5}"#)).is_ok());
        assert!(validate_action("append_blocks", None).is_ok());
        let err = validate_action("drop_all", None).unwrap_err().to_string();
        assert!(err.contains("query_db"), "{err}");
        let err = validate_action("query_db", Some("{bad")).unwrap_err().to_string();
        assert!(err.contains("JSON"), "{err}");
    }

    #[test]
    fn empty_token_fails_fast_before_network() {
        let err = call("  ", "query_db", "x", None, 5).unwrap_err().to_string();
        assert!(err.contains("NOTION_TOKEN"), "{err}");
    }

    #[test]
    fn error_body_message_extraction() {
        assert_eq!(
            describe_error_body(r#"{"object":"error","status":404,"code":"object_not_found","message":"Could not find database with ID."}"#),
            "Could not find database with ID."
        );
        // 非 JSON：原样截断
        assert_eq!(describe_error_body("<html>oops</html>"), "<html>oops</html>");
    }
}
