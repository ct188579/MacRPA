//! HTTP 客户端（reqwest blocking）。
//!
//! v0.6 前走系统 `curl` 子进程——轻，但串行、无法流式、每次起进程，
//! 且错误信息要靠退出码猜。现在换成 `reqwest`（blocking 模式，引擎跑在
//! spawn_blocking 线程池里，不会触发"不能在 async 运行时里阻塞"）。
//!
//! 升级换来的能力：
//! - **gzip / brotli / deflate 自动解压**——此前 curl 拿到压缩响应是乱码
//! - **默认跟随重定向**（最多 10 跳）——此前 curl 不带 `-L`，301 就断
//! - 二进制响应完整可取（`request_raw`）——此前 body 是 String，
//!   下载图片时 UTF-8 转换会悄悄损坏字节
//! - 统一超时、明确的错误信息
//!
//! 兼容性红线：`request` / `request_full` 的签名和 4xx/5xx 语义不变，
//! AI 节点、Bark、MCP、浏览器发现端口全走这里，不能有行为回归。
//! 回环地址永远不走代理（环境挂着 HTTP_PROXY 时 CDP 调试端口收 502 的教训）。

use std::time::Duration;

use crate::error::{CoreError, CoreResult};

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// 二进制响应。下载图片 / 视频 / 附件用——字节必须原样，不能过 String。
#[derive(Debug)]
pub struct HttpResponseRaw {
    pub status: u16,
    pub bytes: Vec<u8>,
}

/// 带响应头的响应。MCP 的 Streamable HTTP 要靠 `Mcp-Session-Id` 续上会话。
#[derive(Debug)]
pub struct HttpResponseFull {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponseFull {
    /// 按名字取响应头（大小写不敏感）。重定向/重复头时取第一个。
    pub fn header(&self, name: &str) -> Option<&str> {
        let want = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == want)
            .map(|(_, v)| v.as_str())
    }
}

const USER_AGENT: &str = concat!("MacRPA/", env!("CARGO_PKG_VERSION"));

/// 代理策略。
///
/// **为什么不在这里直接读系统代理**：core 是纯库，不能去 fork `scutil`——
/// 那是 `macrpa-platform` 的职责。这里只接收解析好的结果，由 app 层在
/// 启动和用户切开关时灌进来（[`set_proxy`]）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxySpec {
    /// 完整 URL，例如 `http://127.0.0.1:7897`
    pub http: Option<String>,
    pub https: Option<String>,
    pub socks5: Option<String>,
    /// 系统例外列表，命中就不走代理（`*.local`、`10.0.0.0/8`…）
    pub exceptions: Vec<String>,
}

static PROXY: std::sync::OnceLock<std::sync::RwLock<Option<ProxySpec>>> = std::sync::OnceLock::new();

fn proxy_slot() -> &'static std::sync::RwLock<Option<ProxySpec>> {
    PROXY.get_or_init(|| std::sync::RwLock::new(None))
}

/// 设置代理策略。
///
/// - `None` = **完全直连**，连 `HTTP_PROXY` 环境变量都不看。
///   这是"关掉系统代理"的语义：必须是确定的直连，而不是"退回去听环境变量"，
///   否则用户在 Clash 里切了直连、应用却因为终端里残留的变量走了另一个代理。
/// - `Some(spec)` = 先用 spec 里的代理；spec 一个代理都没配时**不加** `no_proxy`，
///   让 reqwest 照旧读环境变量（CI / 服务器里只设 `HTTPS_PROXY` 的场景）。
pub fn set_proxy(spec: Option<ProxySpec>) {
    if let Ok(mut w) = proxy_slot().write() {
        *w = spec;
    }
}

/// 当前代理策略。`None` = 直连。
pub fn proxy() -> Option<ProxySpec> {
    proxy_slot().read().ok().and_then(|g| g.clone())
}

/// 回环地址不查代理——reqwest 会读 `HTTP_PROXY` 环境变量，
/// 公司网络/某些工具注入的代理会把 127.0.0.1 的请求也带走。
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    // 去掉路径/查询，再去掉用户信息
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    // IPv6 字面量 [::1]:9222
    if authority.starts_with('[') {
        return authority
            .split_once(']')
            .map(|(h, _)| h.trim_start_matches('[').to_string())
            .unwrap_or(authority.to_string());
    }
    authority.split(':').next().unwrap_or(authority).to_string()
}

fn is_loopback(url: &str) -> bool {
    matches!(
        host_of(url).as_str(),
        "127.0.0.1" | "localhost" | "::1" | "0.0.0.0"
    )
}

/// 一条请求该走哪个代理：`None` = 直连。
fn route(spec: Option<&ProxySpec>, url: &str) -> Option<String> {
    let spec = spec?;
    if is_loopback(url) {
        return None;
    }
    let host = host_of(url);
    if spec.exceptions.iter().any(|e| exception_matches(e, &host)) {
        return None;
    }
    let is_https = url.trim_start().to_ascii_lowercase().starts_with("https:");
    let pick = if is_https {
        // 只配了 HTTP 代理时，HTTPS 请求也走它（代理会用 CONNECT 隧道）
        spec.https.as_ref().or(spec.http.as_ref())
    } else {
        spec.http.as_ref().or(spec.https.as_ref())
    };
    pick.cloned().or_else(|| spec.socks5.clone())
}

/// 系统例外列表的匹配规则（照 macOS 的语义）：
/// - `127.0.0.1` 精确匹配主机名
/// - `*.local` 后缀匹配（`printer.local`，`local` 自身也算）
/// - `10.0.0.0/8` CIDR，只对 IPv4 字面量生效
/// - `<local>` 指"不含点的单段主机名"（`printer`、`nas`）
fn exception_matches(pattern: &str, host: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    let h = host.to_ascii_lowercase();

    if p == "<local>" {
        return !h.contains('.') && h.parse::<std::net::IpAddr>().is_err();
    }
    if let Some((net, bits)) = p.split_once('/') {
        let (Ok(net), Ok(bits), Ok(ip)) = (
            net.parse::<std::net::Ipv4Addr>(),
            bits.parse::<u8>(),
            h.parse::<std::net::Ipv4Addr>(),
        ) else {
            return false;
        };
        if bits > 32 {
            return false;
        }
        let mask = if bits == 0 {
            0
        } else {
            u32::MAX << (32 - bits)
        };
        return (u32::from(net) & mask) == (u32::from(ip) & mask);
    }
    if let Some(suffix) = p.strip_prefix("*.") {
        return h == suffix || h.ends_with(&format!(".{suffix}"));
    }
    h == p
}

/// 组装 blocking client。每次请求新建一次——RPA 的请求频率是"人工节奏"，
/// 连接池复用省的那点握手远不值得引入共享状态的复杂度。
fn build_client(timeout_secs: u64, url: &str) -> reqwest::blocking::Client {
    let mut b = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.max(1)))
        .user_agent(USER_AGENT)
        // 重定向是常理：API 换域名、链接短链都靠它。curl 时代不带 -L 反而是坑
        .redirect(reqwest::redirect::Policy::limited(10));

    let spec = proxy();
    match route(spec.as_ref(), url) {
        // 开关关着、目标是回环、或命中例外：确定直连
        None => b = b.no_proxy(),
        Some(p) => match reqwest::Proxy::all(&p) {
            Ok(proxy) => b = b.proxy(proxy),
            // 代理 URL 写坏了不能把请求变成"悄悄直连"——留给下面的报错路径
            Err(e) => tracing::warn!("代理地址不可用（{p}）：{e}"),
        },
    }
    b.build().expect("reqwest client 构建失败")
}

/// 把 "Name: Value" 文本行解析成头。空行跳过，没有冒号的行报错（带行内容定位）。
pub fn parse_header_lines(lines: &[String]) -> CoreResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for l in lines {
        let l = l.trim();
        if l.is_empty() {
            continue;
        }
        let Some((k, v)) = l.split_once(':') else {
            return Err(CoreError::Other(format!(
                "请求头格式不对（要写成 Name: Value）：{l}"
            )));
        };
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() {
            return Err(CoreError::Other(format!("请求头缺名字：{l}")));
        }
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

fn send(
    client: &reqwest::blocking::Client,
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &[(String, String)],
) -> CoreResult<reqwest::blocking::Response> {
    let m = reqwest::Method::from_bytes(method.trim().to_uppercase().as_bytes())
        .unwrap_or(reqwest::Method::GET);
    let mut req = client.request(m, url);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    if let Some(b) = body.filter(|b| !b.is_empty()) {
        // 没显式给 Content-Type 就按 JSON 发——这类接口占九成
        let has_ct = headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase() == "content-type");
        if !has_ct {
            req = req.header("Content-Type", "application/json");
        }
        req = req.body(b.to_string());
    }
    req.send().map_err(|e| {
        CoreError::Other(format!("请求 {method} {url} 失败：{}", describe_error(&e)))
    })
}

fn describe_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "请求超时（可加大超时上限后重试）".into();
    }
    if e.is_connect() {
        // reqwest 的 Display 只有一句笼统的 "error sending request for url"，
        // 真正的根因（代理拒连 / DNS 解析失败 / TLS 握手失败）藏在 source 链里。
        // 不走一遍链，用户看到的永远是同一句废话，没法自查。
        let mut parts: Vec<String> = Vec::new();
        let mut cur: Option<&dyn std::error::Error> = Some(e);
        while let Some(err) = cur {
            let msg = err.to_string();
            if parts.last().map(|p| p != &msg).unwrap_or(true) {
                parts.push(msg);
            }
            cur = err.source();
        }
        let mut out = format!("连接失败：{}", parts.join(" ← "));
        // 环境代理是这类报错的头号根因：reqwest 默认读 HTTP(S)_PROXY，
        // 代理软件没开 / 换了端口 / 拒绝转发该域名，外部请求就会集体连不上。
        let proxy = std::env::var("HTTPS_PROXY")
            .or_else(|_| std::env::var("https_proxy"))
            .or_else(|_| std::env::var("HTTP_PROXY"))
            .or_else(|_| std::env::var("http_proxy"))
            .ok();
        if let Some(p) = proxy {
            if !p.trim().is_empty() {
                out.push_str(&format!(
                    "。注意：当前环境配置了代理 {p}——若代理软件未运行或拒绝转发该域名就会这样报错，可退出代理软件、或去掉代理环境变量后重试"
                ));
            }
        }
        return out;
    }
    format!("{e}")
}

/// 发一个请求，拿回「状态码 / 响应头 / 原始字节」。
/// **不**把 4xx/5xx 当异常——调用方自己定语义。
pub fn request_raw_full(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &[String],
    timeout_secs: u64,
) -> CoreResult<(u16, Vec<(String, String)>, Vec<u8>)> {
    let hs = parse_header_lines(headers)?;
    let client = build_client(timeout_secs, url);
    let resp = send(&client, method, url, body, &hs)?;

    let status = resp.status().as_u16();
    let mut out_headers = Vec::new();
    for (k, v) in resp.headers() {
        if let Ok(v) = v.to_str() {
            out_headers.push((k.to_string(), v.to_string()));
        }
    }
    let bytes = resp
        .bytes()
        .map_err(|e| CoreError::Other(format!("读取响应失败：{}", describe_error(&e))))?
        .to_vec();
    Ok((status, out_headers, bytes))
}

/// 发一个请求并保留响应头。**不**把 4xx/5xx 当异常——
/// JSON-RPC 的错误也会带 4xx，调用方需要读 body 里的错误码。
pub fn request_full(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &[String],
    timeout_secs: u64,
) -> CoreResult<HttpResponseFull> {
    let (status, headers, bytes) = request_raw_full(method, url, body, headers, timeout_secs)?;
    Ok(HttpResponseFull {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// 发一个请求。4xx/5xx 一律当失败。
pub fn request(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &[String],
    timeout_secs: u64,
) -> CoreResult<HttpResponse> {
    let (status, _, bytes) = request_raw_full(method, url, body, headers, timeout_secs)?;
    if status >= 400 {
        // 4xx/5xx 当失败处理：静默把错误页当数据存进变量，
        // 后面节点会拿着一段 HTML 继续跑，排查成本极高。
        let body = String::from_utf8_lossy(&bytes);
        let preview: String = body.chars().take(200).collect();
        return Err(CoreError::Other(format!("HTTP {status}：{preview}")));
    }
    Ok(HttpResponse {
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// 发一个请求，拿回原始字节。4xx/5xx 当失败。
pub fn request_raw(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &[String],
    timeout_secs: u64,
) -> CoreResult<HttpResponseRaw> {
    let (status, _, bytes) = request_raw_full(method, url, body, headers, timeout_secs)?;
    if status >= 400 {
        let body = String::from_utf8_lossy(&bytes);
        let preview: String = body.chars().take(200).collect();
        return Err(CoreError::Other(format!("HTTP {status}：{preview}")));
    }
    Ok(HttpResponseRaw { status, bytes })
}

// ------------------------------------------------------------ SSE

/// 一条 Server-Sent Event。`event` 缺省是 "message"（SSE 规范默认值）。
#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
}

/// 解析一个 SSE 事件块（两次空行之间的文本）。
///
/// 规范要点：`data:` 行可多条（拼成一段，`\n` 连接）；`event:` / `id:` 各一条；
/// `:` 开头是注释；没有 `data:` 的块不派发。
pub fn parse_sse_block(block: &str) -> Option<SseEvent> {
    let mut event = String::new();
    let mut data_lines: Vec<&str> = Vec::new();
    let mut id: Option<String> = None;
    for line in block.lines() {
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "data" => data_lines.push(value),
            "event" => event = value.to_string(),
            "id" => id = Some(value.to_string()),
            // retry 等其他字段 v0 忽略
            _ => {}
        }
    }
    if data_lines.is_empty() {
        return None;
    }
    Some(SseEvent {
        event: if event.is_empty() {
            "message".to_string()
        } else {
            event
        },
        data: data_lines.join("\n"),
        id,
    })
}

/// 订阅一个 SSE 端点，收够 `max_events` 条或到 `wait_secs` 时间预算为止。
///
/// `wait_secs` 是**总预算**（reqwest blocking 的超时覆盖整个响应读取），
/// 服务端慢慢吞吞吐吐也好、一直不发也好，最多等这么久；预算内收到的事件
/// 全部带回，不算失败——SSE 服务端"没有新数据"是常态，不是错误。
pub fn sse_stream(
    url: &str,
    headers: &[String],
    max_events: usize,
    wait_secs: u64,
) -> CoreResult<Vec<SseEvent>> {
    let hs = parse_header_lines(headers)?;
    let client = build_client(wait_secs.max(1), url);
    let resp = send(&client, "GET", url, None, &hs)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(CoreError::Other(format!("SSE 连接 HTTP {status}：{url}")));
    }
    let mut resp = resp;

    let mut events = Vec::new();
    let mut buf = String::new();
    let mut chunk = [0u8; 4096];
    loop {
        // 先把缓冲里已成块的事件消化掉（一块 = 空行分隔）
        while let Some(pos) = find_event_boundary(&buf) {
            let block: String = buf.drain(..=pos).collect();
            if let Some(ev) = parse_sse_block(&block) {
                events.push(ev);
            }
            if events.len() >= max_events {
                return Ok(events);
            }
        }
        use std::io::Read;
        match resp.read(&mut chunk) {
            Ok(0) => {
                // 连接关闭：剩下的尾巴如果凑成一块也派发
                if !buf.trim().is_empty() {
                    if let Some(ev) = parse_sse_block(&buf) {
                        events.push(ev);
                    }
                }
                return Ok(events);
            }
            Ok(n) => buf.push_str(&String::from_utf8_lossy(&chunk[..n])),
            Err(e) => {
                // 时间预算耗尽：收到的事件照常返回，一条没收才算失败。
                // reqwest 会把自己的超时错误包进 io::Error（kind 常是 Other），
                // 得钻到内层 reqwest::Error 才能认出是超时。
                let inner_timeout = e
                    .get_ref()
                    .and_then(|r| r.downcast_ref::<reqwest::Error>())
                    .map(|re| re.is_timeout())
                    .unwrap_or(false);
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock
                    || inner_timeout
                {
                    if events.is_empty() {
                        return Err(CoreError::Other(format!(
                            "SSE 在 {wait_secs} 秒内没有收到任何事件（可加大等待时长）：{url}"
                        )));
                    }
                    return Ok(events);
                }
                return Err(CoreError::Other(format!("SSE 读取失败：{e}")));
            }
        }
    }
}

/// POST 一个 SSE 请求，每收到一条事件就回调一次。
///
/// 与 [`sse_stream`] 的区别：那个攒够 N 条才返回，适合"跑完再看"；
/// 这个是"边收边用"，AI 流式输出靠它。回调返回 `false` 表示提前收工
/// （收到 `[DONE]` 时调用方就靠这个停）。
///
/// 超时按"整个响应"算（reqwest blocking 的行为）：已经收到事件后超时算正常结束，
/// 一条都没收到才算失败。流式输出本来就可能比普通请求久，超时上限由调用方给。
pub fn sse_post_stream<F>(
    url: &str,
    body: Option<&str>,
    headers: &[String],
    wait_secs: u64,
    mut on_event: F,
) -> CoreResult<()>
where
    F: FnMut(&SseEvent) -> bool,
{
    let hs = parse_header_lines(headers)?;
    let client = build_client(wait_secs.max(1), url);
    let mut resp = send(&client, "POST", url, body, &hs)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        let mut text = String::new();
        use std::io::Read;
        let _ = resp.read_to_string(&mut text);
        let preview: String = text.chars().take(400).collect();
        return Err(CoreError::Other(format!("HTTP {status}：{preview}")));
    }

    let mut buf = String::new();
    let mut chunk = [0u8; 4096];
    let mut got_any = false;
    loop {
        while let Some(pos) = find_event_boundary(&buf) {
            let block: String = buf.drain(..=pos).collect();
            if let Some(ev) = parse_sse_block(&block) {
                got_any = true;
                if !on_event(&ev) {
                    return Ok(());
                }
            }
        }
        use std::io::Read;
        match resp.read(&mut chunk) {
            Ok(0) => {
                if !buf.trim().is_empty() {
                    if let Some(ev) = parse_sse_block(&buf) {
                        on_event(&ev);
                    }
                }
                return Ok(());
            }
            Ok(n) => buf.push_str(&String::from_utf8_lossy(&chunk[..n])),
            Err(e) => {
                let inner_timeout = e
                    .get_ref()
                    .and_then(|r| r.downcast_ref::<reqwest::Error>())
                    .map(|re| re.is_timeout())
                    .unwrap_or(false);
                let timed_out = e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock
                    || inner_timeout;
                if timed_out {
                    if !got_any {
                        return Err(CoreError::Other(format!(
                            "流式输出在 {wait_secs} 秒内没有任何返回（可加大 AI 超时）：{url}"
                        )));
                    }
                    return Ok(());
                }
                return Err(CoreError::Other(format!("流式读取失败：{e}")));
            }
        }
    }
}

/// 在缓冲里找事件块边界（`\n\n` 或 `\r\n\r\n`），返回块起始到分隔符结束的偏移。
fn find_event_boundary(buf: &str) -> Option<usize> {
    let bytes = buf.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\n' {
            if bytes[i + 1] == b'\n' {
                return Some(i + 1);
            }
            // \r\n\r\n：i 是第一个 \n，i+1 是 \r，i+2 应为 \n
            if bytes[i + 1] == b'\r' && i + 2 < bytes.len() && bytes[i + 2] == b'\n' {
                return Some(i + 2);
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 代理路由 ----
    //
    // 注意：`set_proxy` 是进程级全局状态，测试之间会互相影响。
    // 所以这里只测纯函数 `route` / `exception_matches`，不碰全局开关——
    // 需要验"开关真的改变了请求走向"的地方在 app 层用真机验证。

    fn spec() -> ProxySpec {
        ProxySpec {
            http: Some("http://127.0.0.1:7897".into()),
            https: Some("http://127.0.0.1:7897".into()),
            socks5: Some("socks5://127.0.0.1:7897".into()),
            exceptions: vec!["*.local".into(), "10.0.0.0/8".into(), "<local>".into()],
        }
    }

    #[test]
    fn no_spec_means_direct() {
        assert_eq!(route(None, "https://api.openai.com/v1/chat"), None);
    }

    #[test]
    fn https_and_http_share_the_configured_proxy() {
        let s = spec();
        assert_eq!(
            route(Some(&s), "https://api.openai.com/v1/chat").as_deref(),
            Some("http://127.0.0.1:7897")
        );
        assert_eq!(
            route(Some(&s), "http://example.com/a").as_deref(),
            Some("http://127.0.0.1:7897")
        );
    }

    /// 只配了 HTTPS 代理时，HTTP 请求也走它（比"http 请求悄悄直连"可预测）
    #[test]
    fn falls_back_to_the_other_scheme() {
        let only_https = ProxySpec {
            https: Some("http://127.0.0.1:9000".into()),
            ..Default::default()
        };
        assert_eq!(
            route(Some(&only_https), "http://example.com/").as_deref(),
            Some("http://127.0.0.1:9000")
        );

        let only_socks = ProxySpec {
            socks5: Some("socks5://127.0.0.1:1080".into()),
            ..Default::default()
        };
        assert_eq!(
            route(Some(&only_socks), "https://example.com/").as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
    }

    /// CDP 调试端口永远直连——公司代理会把 127.0.0.1:9222 也带走，
    /// 表现成"浏览器明明开着却连不上"。
    #[test]
    fn loopback_never_goes_through_proxy() {
        let s = spec();
        for url in [
            "http://127.0.0.1:9222/json/version",
            "http://localhost:1420/",
            "http://[::1]:9333/json/list",
        ] {
            assert_eq!(route(Some(&s), url), None, "{url}");
        }
    }

    #[test]
    fn exception_list_is_honored() {
        let s = spec();
        assert_eq!(route(Some(&s), "http://printer.local/status"), None);
        assert_eq!(route(Some(&s), "http://10.1.2.3/api"), None);
        assert_eq!(route(Some(&s), "http://nas/x"), None, "<local> 匹配单段主机名");
        // 不在例外里：照常走代理
        assert!(route(Some(&s), "http://11.1.2.3/api").is_some());
        assert!(route(Some(&s), "http://printer.local.evil.com/").is_some());
    }

    #[test]
    fn exception_matching_rules() {
        assert!(exception_matches("127.0.0.1", "127.0.0.1"));
        assert!(!exception_matches("127.0.0.1", "127.0.0.2"));
        assert!(exception_matches("*.local", "printer.local"));
        assert!(exception_matches("*.local", "local"), "后缀本身也算");
        assert!(!exception_matches("*.local", "notlocal"));
        assert!(exception_matches("10.0.0.0/8", "10.255.1.1"));
        assert!(!exception_matches("10.0.0.0/8", "11.0.0.1"));
        assert!(exception_matches("192.168.0.0/16", "192.168.5.5"));
        assert!(!exception_matches("192.168.0.0/16", "192.169.5.5"));
        assert!(!exception_matches("10.0.0.0/8", "example.com"), "CIDR 不匹配域名");
        assert!(exception_matches("<local>", "printer"));
        assert!(!exception_matches("<local>", "printer.local"));
        assert!(!exception_matches("", "anything"));
    }

    /// 系统里一个代理都没配（只有例外列表）：route 返回 None，
    /// 由 build_client 决定"不 no_proxy、留给环境变量"。
    #[test]
    fn empty_spec_routes_nowhere() {
        let s = ProxySpec {
            exceptions: vec!["*.local".into()],
            ..Default::default()
        };
        assert_eq!(route(Some(&s), "https://example.com/"), None);
    }

    #[test]
    fn header_lines_parse_and_report_bad_lines() {
        let hs = parse_header_lines(&[
            "Authorization: Bearer sk-x".into(),
            "  ".into(),
            "X-A: 1".into(),
        ])
        .unwrap();
        assert_eq!(
            hs,
            vec![
                ("Authorization".into(), "Bearer sk-x".into()),
                ("X-A".into(), "1".into())
            ]
        );

        let err = parse_header_lines(&["no-colon-here".into()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("Name: Value"), "{err}");
    }

    #[test]
    fn loopback_detection_covers_common_shapes() {
        for url in [
            "http://127.0.0.1:9222/json",
            "http://localhost:1420/",
            "http://user:pw@127.0.0.1:8791/page.html",
            "http://[::1]:9333/json/list",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        assert!(!is_loopback("https://api.day.app/"));
        assert!(!is_loopback("http://192.168.1.5:8080/"));
    }

    /// 连接失败必须把根因写出来，而不是只留一句笼统的
    /// "error sending request for url"。回环地址上开一个端口再立刻关掉，
    /// 连它会得到确定的 connect refused（macOS/Linux 行为一致）。
    #[test]
    fn connect_error_includes_root_cause_and_proxy_hint() {
        // 先开再关：确保这个端口此刻必然无人监听
        let addr = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap()
        };
        let url = format!("http://{addr}/x");
        let err = request("GET", &url, None, &[], 5).unwrap_err().to_string();
        assert!(err.contains("连接失败"), "{err}");
        // 根因细节必须出现：hyper 的 refused 错误文案是 "Connection refused"
        assert!(
            err.to_lowercase().contains("refused") || err.contains("tcp connect"),
            "报错应包含根因细节：{err}"
        );

        // 环境里有代理变量时，报错要提示这可能是根因
        let saved = std::env::var("HTTPS_PROXY").ok();
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:1");
        let err2 = request("GET", &url, None, &[], 5).unwrap_err().to_string();
        match saved {
            Some(v) => std::env::set_var("HTTPS_PROXY", v),
            None => std::env::remove_var("HTTPS_PROXY"),
        }
        assert!(err2.contains("代理"), "{err2}");
    }

    /// 本地起一个真 HTTP 服务，验证整条链路：方法、头、体、状态码、UA。
    #[test]
    fn request_round_trips_against_local_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut content_len = 0usize;
            let mut ua = String::new();
            let mut ct_seen = false;
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                let l = line.trim_end();
                if l.is_empty() {
                    break;
                }
                // hyper 会把请求头名统一小写，这里大小写不敏感地匹配
                let lower = l.to_lowercase();
                if let Some(v) = lower.strip_prefix("content-length: ") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("user-agent: ") {
                    // 从原行取值，保住大小写
                    ua = l["user-agent: ".len()..].trim().to_string();
                }
                if lower.starts_with("content-type: application/json") {
                    ct_seen = true;
                }
            }
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body).unwrap();

            let resp_body = br#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(resp_body).unwrap();
            (ua, ct_seen, String::from_utf8_lossy(&body).to_string())
        });

        let url = format!("http://127.0.0.1:{port}/api");
        let resp = request("POST", &url, Some(r#"{"k":1}"#), &[], 5).expect("本地请求应成功");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, r#"{"ok":true}"#);

        let (ua, ct_seen, body) = server.join().unwrap();
        assert!(ua.starts_with("MacRPA/"), "要带默认 UA：{ua}");
        assert!(ct_seen, "没给 Content-Type 时应默认 application/json");
        assert_eq!(body, r#"{"k":1}"#);
    }

    #[test]
    fn request_treats_4xx_as_failure_with_preview() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            // 第一连接：request 用（期待 502 报错）
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let resp_body = "<html>bad gateway page</html>";
            let resp = format!(
                "HTTP/1.1 502 Bad Gateway\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(resp.as_bytes()).unwrap();

            // 第二连接：request_full 用（502 不报错，读 body）
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let url = format!("http://127.0.0.1:{port}/x");
        let err = request("GET", &url, None, &[], 5).unwrap_err().to_string();
        assert!(err.contains("502"), "{err}");
        assert!(err.contains("bad gateway"), "错误里要带响应预览：{err}");

        let full = request_full("GET", &url, None, &[], 5).unwrap();
        assert_eq!(full.status, 502);
        assert!(full.body.contains("bad gateway"));
        server.join().unwrap();
    }

    #[test]
    fn request_raw_keeps_binary_intact() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // 非 UTF-8 安全的字节序列（0xFF 0xFE 在 UTF-8 里非法）
        let payload: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0xFF, 0xFE, 0x00, 0x01];
        let expected = payload.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(&payload).unwrap();
        });

        let url = format!("http://127.0.0.1:{port}/bin");
        let raw = request_raw("GET", &url, None, &[], 5).expect("raw 请求应成功");
        assert_eq!(raw.bytes, expected, "二进制必须原样");
        server.join().unwrap();
    }

    #[test]
    fn request_follows_redirects() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s1, _) = listener.accept().unwrap();
            let mut r1 = BufReader::new(s1.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                r1.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            s1.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .unwrap();

            let (mut s2, _) = listener.accept().unwrap();
            let mut r2 = BufReader::new(s2.try_clone().unwrap());
            loop {
                line.clear();
                r2.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let resp_body = "arrived";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            s2.write_all(resp.as_bytes()).unwrap();
        });

        let url = format!("http://127.0.0.1:{port}/jump");
        let resp = request("GET", &url, None, &[], 5).expect("重定向后应拿到最终响应");
        assert_eq!(resp.body, "arrived");
        server.join().unwrap();
    }

    #[test]
    fn timeout_produces_readable_error() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // 收下请求但延迟回复，逼客户端按 1s 超时掐断
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        });

        let url = format!("http://127.0.0.1:{port}/slow");
        let started = std::time::Instant::now();
        let err = request("GET", &url, None, &[], 1).unwrap_err().to_string();
        assert!(err.contains("超时"), "{err}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "要按 1s 超时掐断"
        );
        server.join().unwrap();
    }

    // ---------- SSE ----------

    #[test]
    fn sse_block_parse_covers_spec_cases() {
        let ev = parse_sse_block("event: add\ndata: {\"a\":1}\nid: 42").unwrap();
        assert_eq!(ev.event, "add");
        assert_eq!(ev.data, r#"{"a":1}"#);
        assert_eq!(ev.id.as_deref(), Some("42"));

        // 无 event 字段 → message；多 data 行拼接；带前导空格剥掉
        let ev = parse_sse_block("data: line1\ndata:line 2").unwrap();
        assert_eq!(ev.event, "message");
        assert_eq!(ev.data, "line1\nline 2");
        assert_eq!(ev.id, None);

        // 注释行与 retry 忽略
        let ev = parse_sse_block(": keep-alive\nretry: 3000\ndata: x").unwrap();
        assert_eq!(ev.data, "x");

        // 没有 data 的块不派发
        assert!(parse_sse_block("event: ping").is_none());
        assert!(parse_sse_block("").is_none());
    }

    #[test]
    fn sse_stream_collects_events_until_close() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            stream.write_all(head.as_bytes()).unwrap();
            // 三条事件，跨多个 TCP 包写，\r\n\r\n 分隔
            stream
                .write_all(b"event: add\ndata: {\"n\":1}\r\n\r\n")
                .unwrap();
            stream.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(60));
            stream.write_all(b"data: plain\r\n\r\n").unwrap();
            stream.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(60));
            stream.write_all(b"data: tail-no-trailing-newline").unwrap();
            stream.flush().unwrap();
        });

        let url = format!("http://127.0.0.1:{port}/stream");
        let events = sse_stream(&url, &["Accept: text/event-stream".into()], 10, 5).unwrap();
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(events[0].event, "add");
        assert_eq!(events[0].data, r#"{"n":1}"#);
        assert_eq!(events[1].event, "message");
        // 尾巴没有换行结尾也要收进来
        assert_eq!(events[2].data, "tail-no-trailing-newline");
        server.join().unwrap();
    }

    #[test]
    fn sse_stream_stops_at_max_events() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
            stream.write_all(head.as_bytes()).unwrap();
            // 连发 5 条，客户端只要 2 条就该提前收手（会提前断开，写入失败忽略）
            for i in 0..5 {
                let _ = stream
                    .write_all(format!("data: {i}\n\n").as_bytes());
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        });

        let url = format!("http://127.0.0.1:{port}/many");
        let events = sse_stream(&url, &[], 2, 5).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].data, "1");
        server.join().unwrap();
    }

    #[test]
    fn sse_stream_times_out_with_zero_events() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // 收下请求后保持沉默，一条事件也不发
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";
            stream.write_all(head.as_bytes()).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(3));
        });

        let url = format!("http://127.0.0.1:{port}/silent");
        let started = std::time::Instant::now();
        let err = sse_stream(&url, &[], 5, 1).unwrap_err().to_string();
        assert!(err.contains("没有收到任何事件"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        server.join().unwrap();
    }
}
