//! macOS 系统代理。
//!
//! **为什么不用 `networksetup -getwebproxy Wi-Fi`**：那要先知道网络服务名
//! （`Wi-Fi` / `Ethernet` / 用户自定义的名字），而且只读那一个服务的配置；
//! `scutil --proxy` 给的是**系统当前生效的合并结果**，正是"应用该不该走代理"要的答案。
//!
//! 读到的只是"往哪转发"。macOS 把代理认证的用户名密码存在钥匙串里，
//! 这里拿不到——带认证的代理会 407，所以界面必须说清楚。
//!
//! PAC / WPAD 只能给出"配了"，不能执行：PAC 是一段 JS，
//! 按 URL 返回该走哪个代理，我们没法在 Rust 里跑它。

use std::collections::HashMap;

use serde::Serialize;

/// 系统代理配置。字段全是"配了才有值"，空结构体 = 直连。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SystemProxy {
    /// 完整 URL，例如 `http://127.0.0.1:7897`
    pub http: Option<String>,
    pub https: Option<String>,
    /// `socks5://127.0.0.1:7897`
    pub socks5: Option<String>,
    /// PAC 脚本地址（配了但我们跑不了）
    pub pac_url: Option<String>,
    /// 开着 WPAD 自动发现
    pub auto_discovery: bool,
    /// 例外列表，原样保留：`127.0.0.1`、`*.local`、`10.0.0.0/8`、`<local>`
    pub exceptions: Vec<String>,
}

impl SystemProxy {
    /// 一个可用的转发代理都没有。
    pub fn is_empty(&self) -> bool {
        self.http.is_none() && self.https.is_none() && self.socks5.is_none()
    }

    /// 配了代理但用不上（只有 PAC / WPAD）——界面要解释为什么还是直连。
    pub fn unusable(&self) -> bool {
        self.is_empty() && (self.pac_url.is_some() || self.auto_discovery)
    }
}

/// 读当前系统代理。失败时返回空结构体（当作直连），不让一次读配置失败拦住整个应用启动。
pub fn system_proxy() -> SystemProxy {
    match std::process::Command::new("scutil").arg("--proxy").output() {
        Ok(o) if o.status.success() => parse_scutil_proxy(&String::from_utf8_lossy(&o.stdout)),
        Ok(o) => {
            tracing::warn!("scutil --proxy 退出码 {:?}，按直连处理", o.status.code());
            SystemProxy::default()
        }
        Err(e) => {
            tracing::warn!("读系统代理失败：{e}，按直连处理");
            SystemProxy::default()
        }
    }
}

/// 解析 `scutil --proxy` 的输出。
///
/// 形如：
/// ```text
/// <dictionary> {
///   ExceptionsList : <array> {
///     0 : 127.0.0.1
///     1 : 10.0.0.0/8
///   }
///   HTTPEnable : 1
///   HTTPPort : 7897
///   HTTPProxy : 127.0.0.1
///   ProxyAutoConfigEnable : 0
/// }
/// ```
///
/// 只有 `ExceptionsList` 是数组，其余都是 `键 : 值`，所以逐行扫一遍就够，
/// 不需要真正的 plist 解析器（也避免为一个只读场景引依赖）。
pub fn parse_scutil_proxy(text: &str) -> SystemProxy {
    let mut kv: HashMap<&str, &str> = HashMap::new();
    let mut exceptions = Vec::new();
    let mut in_exceptions = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line == "}" {
            in_exceptions = false;
            continue;
        }
        // `<dictionary> {` / `<array> {` 这类开括号行没有键
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "ExceptionsList" {
            in_exceptions = true;
            continue;
        }
        if in_exceptions {
            // `0 : *.local` —— 序号是键，值才是例外规则
            if !v.is_empty() {
                exceptions.push(v.to_string());
            }
            continue;
        }
        if v.starts_with('<') {
            // 其他嵌套结构，跳过
            continue;
        }
        kv.insert(k, v);
    }

    let on = |key: &str| kv.get(key).is_some_and(|v| *v == "1");

    // `HTTPProxy :` 空值 = 没填，端口 0 = 没填
    let host_port = |host_key: &str, port_key: &str| -> Option<String> {
        let host = kv.get(host_key).map(|s| s.trim()).filter(|s| !s.is_empty())?;
        match kv.get(port_key).and_then(|p| p.trim().parse::<u16>().ok()) {
            Some(port) if port > 0 => Some(format!("{host}:{port}")),
            _ => Some(host.to_string()),
        }
    };

    let pick = |enable: &str, host: &str, port: &str, scheme: &str| -> Option<String> {
        if !on(enable) {
            return None;
        }
        host_port(host, port).map(|hp| format!("{scheme}://{hp}"))
    };

    SystemProxy {
        http: pick("HTTPEnable", "HTTPProxy", "HTTPPort", "http"),
        // HTTPS 代理也是用 http:// 连的（先 CONNECT 再握手），这是标准写法
        https: pick("HTTPSEnable", "HTTPSProxy", "HTTPSPort", "http"),
        socks5: pick("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "socks5"),
        pac_url: if on("ProxyAutoConfigEnable") {
            kv.get("ProxyAutoConfigURLString")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        },
        auto_discovery: on("ProxyAutoDiscoveryEnable"),
        exceptions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机（Clash 类工具）的典型输出，三个代理都开在同一端口
    const CLASH: &str = r#"<dictionary> {
  ExceptionsList : <array> {
    0 : 127.0.0.1
    1 : 192.168.0.0/16
    2 : 10.0.0.0/8
    3 : localhost
    4 : *.local
    5 : <local>
  }
  FTPPassive : 1
  HTTPEnable : 1
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
  ProxyAutoConfigEnable : 0
  SOCKSEnable : 1
  SOCKSPort : 7897
  SOCKSProxy : 127.0.0.1
}"#;

    #[test]
    fn parses_three_schemes_and_exceptions() {
        let p = parse_scutil_proxy(CLASH);
        assert_eq!(p.http.as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(p.https.as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(p.socks5.as_deref(), Some("socks5://127.0.0.1:7897"));
        assert_eq!(p.exceptions.len(), 6);
        assert!(p.exceptions.contains(&"<local>".to_string()));
        assert!(!p.is_empty());
        assert!(!p.unusable());
        assert_eq!(p.pac_url, None);
        assert!(!p.auto_discovery);
    }

    /// 关掉全部代理时 `HTTPProxy` 是空值、端口是 0——不能拼出 `http://:0`
    #[test]
    fn disabled_proxies_yield_nothing() {
        let text = r#"<dictionary> {
  HTTPEnable : 0
  HTTPPort : 0
  HTTPProxy :
  HTTPSEnable : 0
  HTTPSPort : 0
  HTTPSProxy :
  SOCKSEnable : 0
  SOCKSPort : 0
  SOCKSProxy :
  ProxyAutoConfigEnable : 0
}"#;
        let p = parse_scutil_proxy(text);
        assert_eq!(p, SystemProxy::default());
        assert!(p.is_empty());
        assert!(!p.unusable(), "没配就是直连，不是配了用不上");
    }

    /// 开关打开但 host 是空的：某些工具会留下这种半截配置
    #[test]
    fn enabled_but_blank_host_is_ignored() {
        let text = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 8080\n  HTTPProxy : \n}";
        let p = parse_scutil_proxy(text);
        assert_eq!(p.http, None);
        assert!(p.is_empty());
    }

    #[test]
    fn pac_only_marks_proxy_unusable() {
        let text = r#"<dictionary> {
  ProxyAutoConfigEnable : 1
  ProxyAutoConfigURLString : http://pac.corp.example.com/proxy.pac
  ProxyAutoDiscoveryEnable : 1
}"#;
        let p = parse_scutil_proxy(text);
        assert!(p.is_empty());
        assert!(p.unusable());
        assert_eq!(
            p.pac_url.as_deref(),
            Some("http://pac.corp.example.com/proxy.pac")
        );
        assert!(p.auto_discovery);
    }

    /// 只有 SOCKS 的场景：http/https 都得空着，别把 socks 当成 http 代理
    #[test]
    fn socks_only() {
        let text = "<dictionary> {\n  SOCKSEnable : 1\n  SOCKSPort : 1080\n  SOCKSProxy : 127.0.0.1\n}";
        let p = parse_scutil_proxy(text);
        assert_eq!(p.http, None);
        assert_eq!(p.https, None);
        assert_eq!(p.socks5.as_deref(), Some("socks5://127.0.0.1:1080"));
    }

    #[test]
    fn garbage_input_is_not_a_crash() {
        assert_eq!(parse_scutil_proxy(""), SystemProxy::default());
        assert_eq!(parse_scutil_proxy("totally not a plist"), SystemProxy::default());
    }
}
