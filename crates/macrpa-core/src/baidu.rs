//! 百度翻译（通用文本翻译 + 大模型文本翻译）。
//!
//! 原来这里是 ALAPI 的「AI 文本翻译」（`api/ai/translate`，一个 token 走天下）。
//! 换成百度翻译的两个理由：
//! - **凭证更稳**：APPID + 密钥是长期凭证，不像免费聚合接口那样以月为单位失效；
//! - **两档可选**：日常文本走通用接口（快、便宜），长句/专业内容走大模型接口
//!   （更准，还能写翻译指令）。
//!
//! 两个接口的区别都写在下面两张常量里：
//! - 通用：`POST form-urlencoded`，签名 `md5(appid+q+salt+密钥)`，q **不**先编码
//! - 大模型：`POST JSON`，`Authorization: Bearer <API Key>`（没 Key 时回落签名
//!   鉴权：body 里补 `salt` + `sign`）
//!
//! **凭证不进流程文件。** 翻译节点最常被导出分享，APPID / 密钥一旦写进 JSON
//! 就等于泄露。这里只从 `RunOptions.baidu`（调用方读设置）拿。
//!
//! 语种代码是百度自己的（`jp` 而不是 `ja`、`kor` 而不是 `ko`），别按 ISO 写。

use md5::{Digest, Md5};
use serde_json::{json, Value as Json};

use crate::error::{CoreError, CoreResult};
use crate::freeapi::urlencode;
use crate::http;

/// 通用文本翻译（标准版）。q 上限 6000 字，建议 2000 字以内。
pub const NMT_URL: &str = "https://fanyi-api.baidu.com/api/trans/vip/translate";
/// 大模型文本翻译（需在开放平台单独开通服务）。
pub const LLM_URL: &str = "https://fanyi-api.baidu.com/ait/api/aiTextTranslate";

/// 百度翻译的凭证。`appid` 不是秘密，`secret` / `api_key` 是——
/// 后两项在设置文件里存钥匙串哨兵，调用方解析成明文后再塞进来。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BaiduConfig {
    pub appid: String,
    /// 平台分配的「密钥」，签名用
    pub secret: String,
    /// 大模型接口的 API Key（管理控制台 → API Key 管理），可选
    pub api_key: String,
}

impl BaiduConfig {
    /// 至少要有一个能用于鉴权的值：通用接口只认密钥，大模型接口认 API Key 或密钥。
    pub fn ready(&self) -> bool {
        !self.appid.trim().is_empty()
            && (!self.secret.trim().is_empty() || !self.api_key.trim().is_empty())
    }
}

/// 走哪个接口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 通用文本翻译
    Nmt,
    /// 大模型文本翻译
    Llm,
}

impl Mode {
    /// 流程文件里存的是字符串（`nmt` / `llm`），认不出来按通用处理——
    /// 与其报"未知模式"，不如给一个能跑的结果。
    pub fn parse(s: &str) -> Mode {
        if s.trim().eq_ignore_ascii_case("llm") {
            Mode::Llm
        } else {
            Mode::Nmt
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Nmt => "百度翻译",
            Mode::Llm => "百度大模型翻译",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            Mode::Nmt => NMT_URL,
            Mode::Llm => LLM_URL,
        }
    }
}

/// 32 位小写 MD5。
pub fn md5_hex(input: &str) -> String {
    let mut h = Md5::new();
    h.update(input.as_bytes());
    h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

/// 百度签名：`md5(appid + q + salt + 密钥)`，q 用**原始文本**（不要先 urlencode）。
pub fn sign(appid: &str, q: &str, salt: &str, secret: &str) -> String {
    md5_hex(&format!("{appid}{q}{salt}{secret}"))
}

/// 随机数：时间戳（秒）+ 纳秒尾巴。不引 rand——这里只要能避开"同一秒同一条
/// 文本"的重复签名就够，不需要密码学随机。
fn make_salt() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}{}", now.as_secs(), now.subsec_nanos() % 100_000)
}

/// 翻译一段文本，返回纯译文（多行原文用 `\n` 隔开时，译文同样按行返回）。
///
/// `from` 可空（默认 `auto`），`to` 空则默认 `zh`；`reference` 只在
/// [`Mode::Llm`] 下生效。
pub fn translate(
    cfg: &BaiduConfig,
    mode: Mode,
    q: &str,
    from: &str,
    to: &str,
    reference: Option<&str>,
    timeout_secs: u64,
) -> CoreResult<String> {
    translate_at(cfg, mode, q, from, to, reference, timeout_secs, None)
}

/// 同上，`url` 可覆盖（单测指向本地假端点用）。
#[allow(clippy::too_many_arguments)]
pub fn translate_at(
    cfg: &BaiduConfig,
    mode: Mode,
    q: &str,
    from: &str,
    to: &str,
    reference: Option<&str>,
    timeout_secs: u64,
    url: Option<&str>,
) -> CoreResult<String> {
    let q = q.trim();
    if q.is_empty() {
        return Err(CoreError::Other("要翻译的文本是空的".into()));
    }
    let appid = cfg.appid.trim();
    let secret = cfg.secret.trim();
    let api_key = cfg.api_key.trim();

    if appid.is_empty() {
        return Err(CoreError::Other(
            "还没配百度翻译 APPID：设置 → AI → 百度翻译（在 fanyi-api.baidu.com 开发者信息页查看）".into(),
        ));
    }

    let from = {
        let v = from.trim();
        if v.is_empty() {
            "auto"
        } else {
            v
        }
    };
    let to = {
        let v = to.trim();
        if v.is_empty() {
            "zh"
        } else {
            v
        }
    };
    // 百度不接受 auto 作为目标语言；这个错很常见（把源语言选了自动检测，
    // 复制到目标语言也留着 auto），在本地拦下比等服务器回 58001 清楚
    if to == "auto" {
        return Err(CoreError::Other(
            "目标语言不能是「自动检测」，请选一个具体语种".into(),
        ));
    }

    let timeout = if timeout_secs == 0 { 30 } else { timeout_secs };
    let salt = make_salt();
    let url = url.unwrap_or_else(|| mode.url());

    let (body, headers) = match mode {
        Mode::Nmt => {
            if secret.is_empty() {
                return Err(CoreError::Other(
                    "通用文本翻译用签名鉴权，需要「密钥」：设置 → AI → 百度翻译".into(),
                ));
            }
            let body = format!(
                "q={}&from={}&to={}&appid={}&salt={}&sign={}",
                urlencode(q),
                urlencode(from),
                urlencode(to),
                urlencode(appid),
                urlencode(&salt),
                sign(appid, q, &salt, secret),
            );
            (
                body,
                vec!["Content-Type: application/x-www-form-urlencoded".to_string()],
            )
        }
        Mode::Llm => {
            let mut obj = json!({
                "appid": appid,
                "q": q,
                "from": from,
                "to": to,
                "model_type": "llm",
            });
            if let Some(r) = reference.map(str::trim).filter(|r| !r.is_empty()) {
                obj["reference"] = json!(r);
            }
            let mut headers = vec!["Content-Type: application/json".to_string()];
            if !api_key.is_empty() {
                headers.push(format!("Authorization: Bearer {api_key}"));
            } else if !secret.is_empty() {
                // 文档写明本接口"亦兼容通用文本翻译的 sign 鉴权"：
                // 没建 API Key 的账号把 salt/sign 放 body 里照样能调
                obj["salt"] = json!(salt);
                obj["sign"] = json!(sign(appid, q, &salt, secret));
            } else {
                return Err(CoreError::Other(
                    "大模型翻译需要 API Key（或「密钥」走签名鉴权）：设置 → AI → 百度翻译".into(),
                ));
            }
            (
                obj.to_string(),
                headers,
            )
        }
    };

    let (status, _, bytes) = http::request_raw_full("POST", url, Some(&body), &headers, timeout)?;
    parse_response(mode, status, &bytes)
}

/// 解析响应。两个接口的正常返回长得一样（`trans_result[].dst`），
/// 错误也都用 `error_code` / `error_msg`，所以一份解析就够了。
fn parse_response(mode: Mode, status: u16, bytes: &[u8]) -> CoreResult<String> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let v: Json = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => {
            let preview: String = text.chars().take(200).collect();
            return Err(CoreError::Other(format!(
                "{}返回的不是 JSON（HTTP {status}）：{preview}",
                mode.label()
            )));
        }
    };

    if let Some(code) = error_code(&v) {
        if code != 0 {
            let msg = v.get("error_msg").and_then(|m| m.as_str()).unwrap_or("").trim();
            return Err(CoreError::Other(format!(
                "{}报错 {code}：{msg}{}",
                mode.label(),
                error_hint(code)
            )));
        }
    }
    if status >= 400 {
        let preview: String = text.chars().take(200).collect();
        return Err(CoreError::Other(format!(
            "{}返回 HTTP {status}：{preview}",
            mode.label()
        )));
    }

    // 正常形状：{ from, to, trans_result: [{src, dst}] }
    if let Some(s) = pick_translation(&v) {
        return Ok(s);
    }
    let preview: String = text.chars().take(200).collect();
    Err(CoreError::Other(format!(
        "{}的响应里没有译文：{preview}",
        mode.label()
    )))
}

/// `error_code` 可能是数字也可能是字符串（文档示例两种都出现过）。
fn error_code(v: &Json) -> Option<i64> {
    let raw = v.get("error_code")?;
    if let Some(n) = raw.as_i64() {
        return Some(n);
    }
    raw.as_str().and_then(|s| s.trim().parse::<i64>().ok())
}

/// 从各种可能的形状里挖出译文：
/// - 顶层 `trans_result`
/// - `data.trans_result`
/// - `data` 直接是字符串
fn pick_translation(v: &Json) -> Option<String> {
    if let Some(s) = join_trans_result(v.get("trans_result")) {
        return Some(s);
    }
    let data = v.get("data")?;
    if let Some(s) = data.as_str() {
        return Some(s.to_string());
    }
    join_trans_result(data.get("trans_result"))
}

fn join_trans_result(v: Option<&Json>) -> Option<String> {
    let arr = v?.as_array()?;
    let lines: Vec<String> = arr
        .iter()
        .filter_map(|item| {
            item.get("dst")
                .and_then(|d| d.as_str())
                .or_else(|| item.as_str())
                .map(str::to_string)
        })
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

/// 百度错误码 → 用户能照着做的提示（错误码表见 api.fanyi.baidu.com/doc/23）。
fn error_hint(code: i64) -> String {
    let hint = match code {
        52001 => "请求超时：原文太长或语种不合法，拆短后重试",
        52002 => "百度侧系统错误，稍后重试",
        52003 => "未授权用户：检查 APPID 是否正确、是否已开通对应服务",
        54000 => "必填参数为空：检查文本与语种",
        54001 => "签名错误：检查「密钥」是否配对（APPID 与密钥必须同属一个账号）",
        54003 => "访问频率受限：降低调用频率，或认证后升级版本",
        54004 => "账户余额不足：到百度翻译控制台充值",
        54005 => "长文本请求过于频繁，等 3 秒再试",
        58000 => "客户端 IP 非法：到开发者信息页把 IP 限制改为留空",
        58001 => "译文语言方向不支持：检查目标语种代码（日语是 jp、韩语是 kor）",
        58002 => "服务已关闭：到控制台开启该服务",
        58003 => "此 IP 已被封禁：同一 IP 当天用了多个 APPID，次日解封",
        58004 => "模型参数错误：model_type 只能是 llm 或 nmt",
        59002 => "翻译指令过长（上限 500 字）",
        59003 => "请求文本过长（上限 6000 字）",
        59004 => "QPS 超限，降低并发",
        59005 => "tag_handling 参数非法",
        59006 => "标签解析失败",
        59007 => "忽略标签超过 20 个",
        90107 => "认证未通过或未生效：到「我的认证」查看进度",
        20003 => "请求内容存在安全风险，换一段文本试试",
        _ => "",
    };
    if hint.is_empty() {
        String::new()
    } else {
        format!("（{hint}）")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn cfg() -> BaiduConfig {
        BaiduConfig {
            appid: "2015063000000001".into(),
            secret: "1234567890".into(),
            api_key: String::new(),
        }
    }

    /// 起一个只回一次的 HTTP 服务，把收到的请求体原样带回来。
    fn serve_capture(status: u16, body: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                if line.trim_end().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                head.push_str(&line);
            }
            let mut buf = vec![0u8; len];
            if len > 0 {
                let _ = reader.read_exact(&mut buf);
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
            String::from_utf8_lossy(&buf).into_owned()
        });
        (port, handle)
    }

    #[test]
    fn md5_matches_rfc1321_vector() {
        assert_eq!(md5_hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
    }

    /// 文档给的签名示例，逐字对过：appid+q+salt+密钥 = 2015063000000001apple654781234567890
    #[test]
    fn sign_matches_baidu_documented_example() {
        assert_eq!(
            sign("2015063000000001", "apple", "65478", "1234567890"),
            "a1a7461d92e5194c5cae3182b5b24de1"
        );
    }

    #[test]
    fn nmt_posts_signed_form() {
        let (port, server) = serve_capture(
            200,
            r#"{"from":"en","to":"zh","trans_result":[{"src":"apple","dst":"苹果"}]}"#,
        );
        let out = translate_at(
            &cfg(),
            Mode::Nmt,
            "apple",
            "en",
            "zh",
            None,
            5,
            Some(&format!("http://127.0.0.1:{port}/x")),
        )
        .unwrap();
        assert_eq!(out, "苹果");
        let body = server.join().unwrap();
        assert!(body.contains("q=apple"), "{body}");
        assert!(body.contains("from=en") && body.contains("to=zh"), "{body}");
        assert!(body.contains("appid=2015063000000001"), "{body}");
        // 签名必须进请求体，否则百度一律回 54001
        assert!(body.contains("sign="), "{body}");
    }

    #[test]
    fn nmt_joins_multiline_results() {
        let (port, server) = serve_capture(
            200,
            r#"{"trans_result":[{"dst":"第一行"},{"dst":"第二行"}]}"#,
        );
        let out = translate_at(
            &cfg(),
            Mode::Nmt,
            "a\nb",
            "auto",
            "zh",
            None,
            5,
            Some(&format!("http://127.0.0.1:{port}/x")),
        )
        .unwrap();
        assert_eq!(out, "第一行\n第二行");
        server.join().unwrap();
    }

    #[test]
    fn llm_sends_bearer_and_reference() {
        let (port, server) = serve_capture(
            200,
            r#"{"from":"zh","to":"en","trans_result":[{"src":"你好","dst":"Hello"}]}"#,
        );
        let mut c = cfg();
        c.api_key = "bce-key".into();
        let out = translate_at(
            &c,
            Mode::Llm,
            "你好",
            "zh",
            "en",
            Some("采用学术风格翻译"),
            5,
            Some(&format!("http://127.0.0.1:{port}/x")),
        )
        .unwrap();
        assert_eq!(out, "Hello");
        let body = server.join().unwrap();
        let v: Json = serde_json::from_str(&body).unwrap();
        assert_eq!(v.get("model_type").and_then(|x| x.as_str()), Some("llm"));
        assert_eq!(
            v.get("reference").and_then(|x| x.as_str()),
            Some("采用学术风格翻译")
        );
        // 配了 API Key 就不该再塞 salt/sign
        assert!(v.get("sign").is_none(), "{body}");
    }

    #[test]
    fn llm_falls_back_to_sign_without_api_key() {
        let (port, server) = serve_capture(200, r#"{"trans_result":[{"dst":"Hello"}]}"#);
        let out = translate_at(
            &cfg(),
            Mode::Llm,
            "你好",
            "zh",
            "en",
            None,
            5,
            Some(&format!("http://127.0.0.1:{port}/x")),
        )
        .unwrap();
        assert_eq!(out, "Hello");
        let body = server.join().unwrap();
        let v: Json = serde_json::from_str(&body).unwrap();
        assert!(v.get("sign").is_some(), "{body}");
        assert!(v.get("salt").is_some(), "{body}");
    }

    #[test]
    fn error_code_becomes_actionable_message() {
        let (port, server) = serve_capture(200, r#"{"error_code":"54001","error_msg":"Invalid Sign"}"#);
        let err = translate_at(
            &cfg(),
            Mode::Nmt,
            "apple",
            "en",
            "zh",
            None,
            5,
            Some(&format!("http://127.0.0.1:{port}/x")),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("54001"), "{err}");
        assert!(err.contains("签名"), "{err}");
        server.join().unwrap();
    }

    #[test]
    fn missing_appid_points_to_settings_page() {
        let err = translate(&BaiduConfig::default(), Mode::Nmt, "hi", "en", "zh", None, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("设置"), "{err}");
    }

    #[test]
    fn auto_target_language_is_rejected_locally() {
        let err = translate(&cfg(), Mode::Nmt, "hi", "en", "auto", None, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("目标语言"), "{err}");
    }

    #[test]
    fn mode_parses_and_falls_back() {
        assert_eq!(Mode::parse("llm"), Mode::Llm);
        assert_eq!(Mode::parse("LLM"), Mode::Llm);
        assert_eq!(Mode::parse("nmt"), Mode::Nmt);
        assert_eq!(Mode::parse(""), Mode::Nmt);
    }

    #[test]
    fn ready_needs_appid_and_one_credential() {
        assert!(!BaiduConfig::default().ready());
        assert!(!BaiduConfig {
            appid: "a".into(),
            ..Default::default()
        }
        .ready());
        assert!(BaiduConfig {
            appid: "a".into(),
            api_key: "k".into(),
            ..Default::default()
        }
        .ready());
    }
}
