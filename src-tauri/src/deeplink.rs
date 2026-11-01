//! URL Scheme（`macrpa://`）的解析与待办登记。
//!
//! 支持两种动作：
//! - `macrpa://run/<流程id>?字段=值&…` —— 带参数运行（参数先解析保存，
//!   流程入参功能接上后从这里注入）
//! - `macrpa://open/<流程id>` —— 只打开到画布，不运行
//!
//! **为什么要登记而不是直接跑**：冷启动时 macOS 先带 URL 拉起进程，
//! React 窗口要几百毫秒后才挂载——此刻发事件没人听，URL 就丢了。
//! 所以解析结果先进 `pending` 队列，再发一个不带载荷的「poke」事件；
//! 前端挂载完成后统一来取（`take_pending_url_actions`，取走即清空）。
//! 取走唯一消费权之后，事件晚到、重复 poke 都不会造成双跑。
//!
//! **安全模型与热键一致**：执行的是用户自己机器上已保存的流程。
//! 浏览器要打开 `macrpa://` 链接时系统会先弹确认框，用户点头才会进到这里；
//! 应用内不校验来源——快捷指令 / 访达 / 终端调起的信任级别相同。

use serde::Serialize;

/// 一个 URL 载荷。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UrlAction {
    /// `run`（运行）或 `open`（打开到画布）
    pub action: String,
    pub flow_id: String,
    /// `run` 时 query 里的参数（百分号解码后的原值；类型由流程入参声明决定）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<UrlParam>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UrlParam {
    pub name: String,
    pub value: String,
}

/// 解析一个 `macrpa://` URL。不是本应用的 scheme 时返回 `None`。
///
/// 手写解析而不是引 `url` crate：自定义 scheme 的形态就两种，
/// 而 `url::Url` 对非注册 scheme 的 host/path 切分有自己的一套规则，
/// 出了差异反而难查。
pub fn parse(raw: &str) -> Option<UrlAction> {
    let url = raw.trim();
    let rest = url
        .strip_prefix("macrpa://")
        .or_else(|| url.strip_prefix("MACRPA://"))?;
    let (authority, query) = match rest.split_once('?') {
        Some((a, q)) => (a, Some(q)),
        None => (rest, None),
    };
    // 动作在 host 位，流程 id 在 path 首段：macrpa://run/abc?…
    let mut segs = authority.split('/');
    let action = segs.next()?.trim().to_ascii_lowercase();
    if action != "run" && action != "open" {
        return None;
    }
    let flow_id = segs.next().map(str::trim).unwrap_or_default();
    if !is_flow_id(flow_id) {
        return None;
    }
    // 多余的路径段说明这不是我们定义的形态（比如 macrpa://run/a/b）：
    // 宁可拒绝也别猜"用户大概是指 a"
    if segs.next().is_some() {
        return None;
    }

    let mut params = Vec::new();
    if action == "run" {
        if let Some(q) = query {
            for pair in q.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (name, value) = match pair.split_once('=') {
                    Some((n, v)) => (percent_decode(n), percent_decode(v)),
                    // 有名没值：当空串，运行时按"缺省"处理
                    None => (percent_decode(pair), String::new()),
                };
                let name = name.trim().to_string();
                if !name.is_empty() {
                    params.push(UrlParam { name, value });
                }
            }
        }
    }
    Some(UrlAction {
        action,
        flow_id: flow_id.to_string(),
        params,
    })
}

/// 流程 id 是 uuid 或字母数字串；这里只挡明显不是 id 的东西（空、带斜杠）。
/// 不存在的 id 会在运行/打开时得到"流程不存在"的明确报错。
fn is_flow_id(s: &str) -> bool {
    !s.is_empty() && !s.contains('/') && !s.contains('?') && !s.contains('#')
}

/// `%XX` → 字节。`+` 不当空格：那是 form 编码的规矩，query 传路径时会把
/// 路径里的 `+` 偷偷改掉。非法序列（`%G1`、结尾 `%`）原样保留——
/// 参数值是用户手写的，悄悄丢字符比保留难查。
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &s[i + 1..i + 3];
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_run_with_params() {
        let a = parse("macrpa://run/abc-123?city=%E5%8C%97%E4%BA%AC&days=3").unwrap();
        assert_eq!(a.action, "run");
        assert_eq!(a.flow_id, "abc-123");
        assert_eq!(a.params.len(), 2);
        assert_eq!(a.params[0].name, "city");
        assert_eq!(a.params[0].value, "北京");
        assert_eq!(a.params[1].value, "3");
    }

    #[test]
    fn parses_open_without_query() {
        let a = parse("macrpa://open/demo").unwrap();
        assert_eq!(a.action, "open");
        assert_eq!(a.flow_id, "demo");
        assert!(a.params.is_empty(), "open 不带参数");
    }

    #[test]
    fn scheme_is_case_insensitive_but_action_normalizes() {
        assert_eq!(parse("MACRPA://RUN/abc").unwrap().action, "run");
    }

    #[test]
    fn rejects_other_schemes_and_unknown_actions() {
        assert!(parse("https://run/abc").is_none());
        assert!(parse("macrpa://delete/abc").is_none());
        assert!(parse("macrpa://run/").is_none(), "没有流程 id");
        assert!(parse("macrpa://run/abc/def").is_none(), "id 里带斜杠");
        assert!(parse("").is_none());
    }

    #[test]
    fn invalid_percent_sequences_survive() {
        let a = parse("macrpa://run/abc?path=/tmp/a%Gb&tail=%").unwrap();
        assert_eq!(a.params[0].value, "/tmp/a%Gb");
        assert_eq!(a.params[1].value, "%");
    }

    #[test]
    fn plus_is_not_a_space() {
        let a = parse("macrpa://run/abc?dir=/tmp/a+b").unwrap();
        assert_eq!(a.params[0].value, "/tmp/a+b");
    }

    #[test]
    fn valueless_param_becomes_empty_string() {
        let a = parse("macrpa://run/abc?flag&x=1").unwrap();
        assert_eq!(a.params[0].name, "flag");
        assert_eq!(a.params[0].value, "");
        assert_eq!(a.params[1].value, "1");
    }
}
