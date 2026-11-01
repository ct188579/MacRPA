//! Webhook 推送（群机器人）。
//!
//! 和 `bark` 是同一类东西——把结果推出本机——但目标换成「群」：
//! 企业微信 / 飞书 / 钉钉 / Slack 的自定义机器人。流程半夜跑完，
//! 消息落到团队群里比落到一个人手机上更容易被看见。
//!
//! **为什么不能直接用 `http` 节点**：三家的 body 形状各不相同
//! （企业微信 `msgtype` + 嵌套 `text.content`，飞书 `msg_type` + `content.text`，
//! Slack 干脆只有一个 `text`），而且成功判定也不一样——都回 HTTP 200，
//! 真正的成败藏在 body 的 `errcode` / `code` 里。让用户为每家的格式
//! 各背一遍，还得自己判成功，等于把这个模块的工作外包给用户。
//!
//! **URL 就是凭证。** 企业微信的 `key=`、Slack 的 `/services/T…/B…/…`、
//! 飞书的 `/open-apis/bot/v2/hook/{uuid}` 全在 URL 里，拿到就能往群里发消息。
//! 所以和 Bark 的 Key 一样：存 `settings.json`（0600），界面只回掩码，
//! **不进流程文件**——流程会被导出分享。
//!
//! **钉钉没做**。它的自定义机器人三种安全设置里，「加签」要
//! `HMAC-SHA256(secret, timestamp + "\n" + secret)` 再 base64，「IP 白名单」
//! 在家庭宽带下不可用，只剩「自定义关键词」能用——一个残缺的支持比没有更
//! 容易让人踩坑。真需要的话用 `http` 节点自己拼，关键词写在正文里即可。

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::http;

/// 推送超时。群机器人正常 1 秒内返回，20 秒留给网络抖动。
const TIMEOUT_SECS: u64 = 20;

/// 支持的四家。`lowercase` 让它和设置页、流程文件里的字符串一致。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Wecom,
    Feishu,
    Slack,
}

impl Kind {
    /// 界面上的名字。用中文全称而不是 `wecom`，因为用户选的是"往哪个群发"。
    pub fn label(self) -> &'static str {
        match self {
            Kind::Wecom => "企业微信群机器人",
            Kind::Feishu => "飞书自定义机器人",
            Kind::Slack => "Slack Incoming Webhook",
        }
    }

    /// URL 长得对不对。只做"能不能看出来"的粗查——
    /// 各家域名会变（飞书有 larksuite 国际版、企业微信有私有化部署），
    /// 认死域名会把合法配置拦掉，所以只查协议和明显的残缺。
    pub fn looks_like_url(self, url: &str) -> bool {
        let u = url.trim();
        let rest = match u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")) {
            Some(r) => r,
            None => return false,
        };
        // 协议后面至少得有个主机名：`https://` 或 `https:///hook` 都不算
        rest.split('/')
            .next()
            .map(|host| host.contains('.') || host.contains(':'))
            .unwrap_or(false)
    }
}

/// 一个群机器人。
///
/// 全部字段 `String` + `#[serde(default)]`：老版本 `settings.json` 里没有
/// 这一段时要能读进来（空表），加字段时也不用写迁移。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Channel {
    /// 稳定 id，流程文件里只存这个
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: Kind,
    /// 用户起的名字（"运维群"），留空则用平台名
    #[serde(default)]
    pub name: String,
    /// 完整的 webhook 地址，含 key / token
    #[serde(default)]
    pub url: String,
}

impl Channel {
    /// 显示名：用户没起名就用平台名。
    pub fn display_name(&self) -> String {
        let n = self.name.trim();
        if n.is_empty() {
            self.kind.label().to_string()
        } else {
            n.to_string()
        }
    }

    fn check(&self) -> CoreResult<()> {
        let url = self.url.trim();
        if url.is_empty() {
            return Err(CoreError::Other(format!(
                "「{}」没填 Webhook 地址：到「设置 → 通知」补上",
                self.display_name()
            )));
        }
        if !self.kind.looks_like_url(url) {
            return Err(CoreError::Other(format!(
                "「{}」的地址不像 http(s) 链接：{}",
                self.display_name(),
                url.chars().take(40).collect::<String>()
            )));
        }
        Ok(())
    }
}

/// 一条要推的消息。`body` 必填，`title` 可空。
#[derive(Debug, Clone, Copy, Default)]
pub struct Message<'a> {
    pub title: Option<&'a str>,
    pub body: &'a str,
}

impl Message<'_> {
    /// 拼成一段纯文本。标题单独占一行——四家的 text 类型都不支持
    /// 富文本标题，硬塞进正文是最稳的做法。
    pub fn text(&self) -> String {
        let title = self.title.map(str::trim).unwrap_or("");
        let body = self.body.trim();
        if title.is_empty() {
            body.to_string()
        } else if body.is_empty() {
            title.to_string()
        } else {
            format!("{title}\n{body}")
        }
    }

    /// 按平台拼 body。`keyword` 只在钉钉用得上。
    pub fn payload(&self, kind: Kind) -> String {
        let v = match kind {
            // 企业微信：{"msgtype":"text","text":{"content":"…"}}
            Kind::Wecom => serde_json::json!({
                "msgtype": "text",
                "text": { "content": self.text() }
            }),
            // 飞书：{"msg_type":"text","content":{"text":"…"}}
            Kind::Feishu => serde_json::json!({
                "msg_type": "text",
                "content": { "text": self.text() }
            }),
            // Slack：{"text":"…"}。加粗用 *…* 是 Slack 的 mrkdwn，
            // 标题单独一行加粗，比和正文糊在一起清楚。
            Kind::Slack => {
                let title = self.title.map(str::trim).unwrap_or("");
                let body = self.body.trim();
                let text = if title.is_empty() {
                    body.to_string()
                } else if body.is_empty() {
                    format!("*{title}*")
                } else {
                    format!("*{title}*\n{body}")
                };
                serde_json::json!({ "text": text })
            }
        };
        serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())
    }
}

/// 判定服务端是不是真的收了。
///
/// 三家都回 HTTP 200，成败在 body 里：
/// - 企业微信：`{"errcode":0,"errmsg":"ok"}`
/// - 飞书：新版 `{"code":0,"msg":"success"}`，老版 `{"StatusCode":0}`
/// - Slack：纯文本 `ok`
///
/// 拿不到任何已知字段时按 HTTP 2xx 算成功——自建网关常常只回 200 和空体。
fn check_body(kind: Kind, body: &str) -> Result<(), String> {
    let trimmed = body.trim();
    if trimmed.eq_ignore_ascii_case("ok") {
        return Ok(());
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return Ok(());
    };
    let code_of = |key: &str| v.get(key).and_then(|x| x.as_i64());
    let code = match kind {
        Kind::Wecom => code_of("errcode"),
        Kind::Feishu => code_of("code").or_else(|| code_of("StatusCode")),
        Kind::Slack => None,
    };
    match code {
        Some(0) => Ok(()),
        Some(c) => Err(format!(
            "{} 返回失败（{c}）：{}",
            kind.label(),
            trimmed.chars().take(160).collect::<String>()
        )),
        None => Ok(()),
    }
}

/// 发一条消息，成功返回服务端原文。
pub fn send(ch: &Channel, msg: &Message) -> CoreResult<String> {
    ch.check()?;
    let body = msg.payload(ch.kind);
    let resp = http::request(
        "POST",
        ch.url.trim(),
        Some(&body),
        &["Content-Type: application/json".to_string()],
        TIMEOUT_SECS,
    )?;
    check_body(ch.kind, &resp.body).map_err(CoreError::Other)?;
    Ok(resp.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(kind: Kind) -> Channel {
        Channel {
            id: "c1".into(),
            kind,
            name: "运维群".into(),
            url: "https://example.com/hook".into(),
        }
    }

    fn msg() -> Message<'static> {
        Message {
            title: Some("报表跑完了"),
            body: "共 128 行，2 处异常",
        }
    }

    #[test]
    fn each_platform_uses_its_own_shape() {
        let m = msg();

        let wecom: serde_json::Value = serde_json::from_str(&m.payload(Kind::Wecom)).unwrap();
        assert_eq!(wecom["msgtype"], "text");
        assert_eq!(wecom["text"]["content"], "报表跑完了\n共 128 行，2 处异常");

        let feishu: serde_json::Value = serde_json::from_str(&m.payload(Kind::Feishu)).unwrap();
        assert_eq!(feishu["msg_type"], "text");
        assert_eq!(feishu["content"]["text"], "报表跑完了\n共 128 行，2 处异常");

        let slack: serde_json::Value = serde_json::from_str(&m.payload(Kind::Slack)).unwrap();
        assert_eq!(slack["text"], "*报表跑完了*\n共 128 行，2 处异常");
    }

    #[test]
    fn empty_title_collapses_to_body_only() {
        let m = Message {
            title: Some("   "),
            body: "只有正文",
        };
        assert_eq!(m.text(), "只有正文");
        let v: serde_json::Value = serde_json::from_str(&m.payload(Kind::Slack)).unwrap();
        assert_eq!(v["text"], "只有正文");
    }

    #[test]
    fn empty_url_points_at_settings() {
        let mut c = ch(Kind::Wecom);
        c.url = "  ".into();
        let err = c.check().unwrap_err().to_string();
        assert!(err.contains("设置"), "报错要指路到设置页：{err}");
        assert!(err.contains("运维群"), "要说清是哪个通道：{err}");
    }

    #[test]
    fn url_must_be_http() {
        let mut c = ch(Kind::Slack);
        c.url = "hooks.slack.com/services/x".into();
        assert!(c.check().is_err());
        c.url = "https://hooks.slack.com/services/x".into();
        assert!(c.check().is_ok());
        // 只有协议没有主机名
        c.url = "https:///hook".into();
        assert!(c.check().is_err());
    }

    #[test]
    fn success_is_judged_from_the_body_not_the_status() {
        for (kind, body) in [
            (Kind::Wecom, r#"{"errcode":0,"errmsg":"ok"}"#),
            (Kind::Feishu, r#"{"code":0,"msg":"success"}"#),
            (Kind::Feishu, r#"{"StatusCode":0,"StatusMessage":"success"}"#),
            (Kind::Slack, "ok"),
            // 自建网关只回 200 + 空体
            (Kind::Wecom, ""),
            (Kind::Slack, "<html>ok</html>"),
        ] {
            assert!(
                check_body(kind, body).is_ok(),
                "{:?} 应该算成功：{body}",
                kind
            );
        }
    }

    #[test]
    fn failure_carries_the_server_message() {
        let err = check_body(
            Kind::Wecom,
            r#"{"errcode":93000,"errmsg":"invalid webhook url"}"#,
        )
        .unwrap_err();
        assert!(err.contains("93000"));
        assert!(err.contains("invalid webhook url"));

        let err = check_body(Kind::Feishu, r#"{"code":19021,"msg":"sign match fail"}"#).unwrap_err();
        assert!(err.contains("19021"));
    }

    #[test]
    fn display_name_falls_back_to_platform() {
        let mut c = ch(Kind::Feishu);
        c.name = "  ".into();
        assert_eq!(c.display_name(), "飞书自定义机器人");
        c.name = "发布通知".into();
        assert_eq!(c.display_name(), "发布通知");
    }

    #[test]
    fn kind_round_trips_as_lowercase() {
        for (kind, s) in [
            (Kind::Wecom, "\"wecom\""),
            (Kind::Feishu, "\"feishu\""),
            (Kind::Slack, "\"slack\""),
        ] {
            assert_eq!(serde_json::to_string(&kind).unwrap(), s);
            assert_eq!(serde_json::from_str::<Kind>(s).unwrap(), kind);
        }
    }
}
