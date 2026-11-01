//! Bark 推送（iPhone 上的 Bark App）。
//!
//! 一次 `POST {server}/{key}/`，body 是 JSON。官方服务器是
//! `https://api.day.app`，但不少人自建 `bark-server`，所以 `server` 可配。
//!
//! **为什么要单独一个模块**：推送这件事有两个入口——流程里的 `bark` 节点，
//! 和设置页的「发送测试推送」。两边如果各写一份拼 URL / 判 `code == 200`
//! 的逻辑，迟早出现"测试能发、流程发不出去"。这里只有一份实现。
//!
//! 设备 Key 是敏感信息（拿到就能给你手机推任意内容），所以和 AI Key 一样
//! 存 `settings.json`（0600），界面只回掩码，**不进流程文件**——流程会被导出分享。

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::http;

/// 官方服务器。自建 bark-server 时用户在设置里改。
pub const DEFAULT_SERVER: &str = "https://api.day.app";

/// 推送超时。Bark 正常 1 秒内返回，20 秒是留给网络抖动的。
const TIMEOUT_SECS: u64 = 20;

/// Bark 的全局配置。
///
/// 全部是 `String` 而不是 `Option<String>`：这里的语义是"空 = 没配"，
/// 不需要区分"从没设置过"和"清空了"——两者行为一样（用默认值）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarkConfig {
    /// 服务器地址，空 = 官方
    #[serde(default)]
    pub server: String,
    /// 设备 Key（Bark App 首页那一串）
    #[serde(default)]
    pub key: String,
    /// 默认分组：手机上按分组折叠，多个流程的通知不会糊成一片
    #[serde(default)]
    pub group: String,
    /// 默认铃声，例如 `alarm` / `bell`
    #[serde(default)]
    pub sound: String,
    /// 默认级别：`active` / `timeSensitive` / `passive`
    #[serde(default)]
    pub level: String,
}

impl Default for BarkConfig {
    fn default() -> Self {
        Self {
            server: String::new(),
            key: String::new(),
            group: String::new(),
            sound: String::new(),
            level: String::new(),
        }
    }
}

impl BarkConfig {
    /// 生效的服务器地址（补默认、去尾斜杠）。
    ///
    /// 用户从浏览器地址栏复制时常带 `https://`，也常带结尾的 `/`；
    /// 两种都得能吃，否则拼出来是 `https://x//key/`，Bark 那边 404。
    pub fn server_or_default(&self) -> String {
        let s = self.server.trim().trim_end_matches('/');
        if s.is_empty() {
            return DEFAULT_SERVER.to_string();
        }
        if s.starts_with("http://") || s.starts_with("https://") {
            s.to_string()
        } else {
            format!("https://{s}")
        }
    }

    pub fn has_key(&self) -> bool {
        !self.key.trim().is_empty()
    }
}

/// 一条要推的消息。`body` 必填，其余留空即不传。
#[derive(Debug, Clone, Copy, Default)]
pub struct Message<'a> {
    pub title: Option<&'a str>,
    pub body: &'a str,
    pub group: Option<&'a str>,
    pub url: Option<&'a str>,
    pub level: Option<&'a str>,
    pub sound: Option<&'a str>,
}

impl Message<'_> {
    /// 拼推送地址。Key 为空直接报错——这是最容易踩的坑
    /// （节点没填、设置也没配，跑起来才发现推不出去）。
    pub fn endpoint(&self, cfg: &BarkConfig) -> CoreResult<String> {
        let key = cfg.key.trim();
        if key.is_empty() {
            return Err(CoreError::Other(
                "Bark 没配设备 Key：到「设置 → 通知」填一次，或在节点里单独填".into(),
            ));
        }
        Ok(format!("{}/{}/", cfg.server_or_default(), key))
    }

    /// 拼请求体。空字符串的字段一律不传——
    /// Bark 对空 `title` 会显示成一条空白标题，比不传难看。
    pub fn payload(&self) -> String {
        let mut obj = serde_json::Map::new();
        let put = |obj: &mut serde_json::Map<String, serde_json::Value>, k: &str, v: Option<&str>| {
            let v = v.map(str::trim).unwrap_or("");
            if !v.is_empty() {
                obj.insert(k.to_string(), serde_json::Value::String(v.to_string()));
            }
        };
        put(&mut obj, "title", self.title);
        put(&mut obj, "body", Some(self.body));
        put(&mut obj, "group", self.group);
        put(&mut obj, "url", self.url);
        put(&mut obj, "level", self.level);
        put(&mut obj, "sound", self.sound);
        serde_json::to_string(&obj).unwrap_or_else(|_| "{}".into())
    }
}

/// 发一条推送，成功返回服务端原文（`{"code":200,"message":"success"}`）。
///
/// 判定成功看 body 里的 `code` 而不是 HTTP 状态：Bark 在 Key 无效时
/// 也回 200，只是 body 里 `code` 是 400。
///
/// **分组 / 铃声 / 级别留空时用设置里的默认值**：这三个是"口味"而不是
/// "内容"，每条流程都重写一遍没有意义。想覆盖就在节点里填。
pub fn send(cfg: &BarkConfig, msg: &Message) -> CoreResult<String> {
    let url = msg.endpoint(cfg)?;
    let or_default = |own: Option<&str>, fallback: &str| -> Option<String> {
        let own = own.map(str::trim).unwrap_or("");
        if !own.is_empty() {
            return Some(own.to_string());
        }
        let f = fallback.trim();
        if f.is_empty() {
            None
        } else {
            Some(f.to_string())
        }
    };
    let group = or_default(msg.group, &cfg.group);
    let sound = or_default(msg.sound, &cfg.sound);
    let level = or_default(msg.level, &cfg.level);
    let eff = Message {
        group: group.as_deref(),
        sound: sound.as_deref(),
        level: level.as_deref(),
        ..*msg
    };
    let body = eff.payload();
    let resp = http::request(
        "POST",
        &url,
        Some(&body),
        &["Content-Type: application/json".to_string()],
        TIMEOUT_SECS,
    )?;
    let ok = serde_json::from_str::<serde_json::Value>(&resp.body)
        .ok()
        .and_then(|v| v.get("code").and_then(|c| c.as_i64()))
        .map(|c| c == 200)
        .unwrap_or(true); // 拿不到 code 字段时以 HTTP 2xx 为准（自建服务可能不回 JSON）
    if !ok {
        return Err(CoreError::Other(format!(
            "Bark 返回失败：{}",
            resp.body.chars().take(120).collect::<String>()
        )));
    }
    Ok(resp.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(key: &str) -> BarkConfig {
        BarkConfig {
            key: key.into(),
            ..Default::default()
        }
    }

    #[test]
    fn endpoint_uses_official_server_by_default() {
        let m = Message {
            body: "hi",
            ..Default::default()
        };
        assert_eq!(
            m.endpoint(&cfg("abc123")).unwrap(),
            "https://api.day.app/abc123/"
        );
    }

    /// 自建服务器的三种写法都要能吃：带协议、不带协议、带尾斜杠
    #[test]
    fn endpoint_normalizes_custom_server() {
        let m = Message {
            body: "hi",
            ..Default::default()
        };
        for server in ["https://bark.me", "https://bark.me/", "bark.me"] {
            let c = BarkConfig {
                server: server.into(),
                key: "k".into(),
                ..Default::default()
            };
            assert_eq!(m.endpoint(&c).unwrap(), "https://bark.me/k/", "server={server}");
        }
        // 自建的常常是 http
        let c = BarkConfig {
            server: "http://192.168.1.9:8080".into(),
            key: "k".into(),
            ..Default::default()
        };
        assert_eq!(m.endpoint(&c).unwrap(), "http://192.168.1.9:8080/k/");
    }

    #[test]
    fn empty_key_is_a_clear_error() {
        let m = Message {
            body: "hi",
            ..Default::default()
        };
        let err = m.endpoint(&cfg("   ")).unwrap_err().to_string();
        assert!(err.contains("设置"), "报错要指路到设置页：{err}");
    }

    #[test]
    fn payload_skips_blank_fields() {
        let m = Message {
            title: Some("  "),
            body: "报表跑完了",
            group: Some("MacRPA"),
            url: None,
            level: Some(""),
            sound: None,
        };
        let v: serde_json::Value = serde_json::from_str(&m.payload()).unwrap();
        assert_eq!(v["body"], "报表跑完了");
        assert_eq!(v["group"], "MacRPA");
        assert!(v.get("title").is_none(), "空白标题不该发出去");
        assert!(v.get("level").is_none());
        assert!(v.get("url").is_none());
    }
}
