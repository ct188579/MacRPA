//! Webhook 触发服务：应用常驻的本地 HTTP 端点，收到请求就跑对应流程。
//!
//! `GET/POST http://<host>:<port>/run/<token>?名字=值`（POST 可带 JSON 体）
//!
//! **为什么不复用 `lan_share` 的服务器**：那边的语义是"只读文件"，
//! 这边是"跑流程"——路径解析、参数合并、响应形状完全不同，硬凑一个
//! 泛化服务器只会两边都变难改。共享的只有"纯 std TcpListener、
//! 每连接一个线程、绝不引入 tokio"这个风格。
//!
//! **安全模型**：token 是唯一的授权凭证（uuid，界面里才能看到全文）。
//! 默认只绑 `127.0.0.1`——快捷指令从手机来的场景需要在设置里显式打开
//! "允许局域网访问"，开放范围是用户的选择，不该默认替他做。
//! 每条流程同一时刻只跑一次（复用 cancel 登记表的并发拒绝）。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use macrpa_core::flow::{Flow, Trigger};
use macrpa_core::value::Value;
use serde::Serialize;

use crate::state::RunCtx;

/// 单请求读入上限。流程入参不至于超过 1 MB；超过就当恶意请求掐断。
const MAX_BODY: usize = 1024 * 1024;
/// wait=1 时同步等结果；非 wait 立即返回 started。
pub struct WebhookServer {
    /// 关停标志：accept 循环退出由它驱动（TcpListener 没有 async cancel，
    /// 短超时的阻塞 accept + 标志位是最朴素的可行解）。
    shutdown: Arc<AtomicBool>,
    /// 监听线程。Drop 时不 join（进程退出由 Tauri 管），只置标志。
    _port: u16,
    lan: bool,
}

impl WebhookServer {
    /// 绑定端口并开始接受请求。失败（端口被占）返回 Err，调用方记录状态。
    pub fn start(ctx: RunCtx, port: u16, lan: bool) -> std::io::Result<Self> {
        let addr = if lan { "0.0.0.0" } else { "127.0.0.1" };
        let listener = TcpListener::bind((addr, port))?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let flag = shutdown.clone();
        std::thread::Builder::new()
            .name("webhook-trigger".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if flag.load(Ordering::SeqCst) {
                        break;
                    }
                    match conn {
                        Ok(stream) => {
                            let ctx = ctx.clone();
                            std::thread::spawn(move || handle_conn(stream, ctx));
                        }
                        Err(_) => continue,
                    }
                }
            })?;
        Ok(Self {
            shutdown,
            _port: port,
            lan,
        })
    }

    /// 停止监听（重开端口 / 换绑定范围时用）。
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    pub fn lan(&self) -> bool {
        self.lan
    }
}

impl Drop for WebhookServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 给界面状态用的一条触发入口。
#[derive(Debug, Clone, Serialize)]
pub struct WebhookEndpoint {
    pub flow_id: String,
    pub flow_name: String,
    pub token: String,
}

/// 扫流程库，收集所有声明了 webhook 触发器的流程（token → 流程）。
pub fn endpoints(flows: &[Flow]) -> Vec<WebhookEndpoint> {
    let mut out = Vec::new();
    for f in flows {
        for t in &f.triggers {
            if let Trigger::Webhook { token } = t {
                out.push(WebhookEndpoint {
                    flow_id: f.id.clone(),
                    flow_name: f.name.clone(),
                    token: token.clone(),
                });
            }
        }
    }
    out
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

/// 读完一个请求（请求行 + 头 + 按 Content-Length 的体）。
fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    // 头部逐字节读太慢，按块读到 \r\n\r\n 为止；体再按 Content-Length 读
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "连接关闭",
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_head_end(&buf) {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "请求头过大",
            ));
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_uppercase();
    let target = parts.next().unwrap_or_default().to_string();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }
    if content_length > MAX_BODY {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "请求体过大",
        ));
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);

    let (path, query_str) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target, String::new()),
    };
    let mut query = HashMap::new();
    for pair in query_str.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(url_decode(k), url_decode(v));
    }
    Ok(Request {
        method,
        path,
        query,
        body,
    })
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            // 这里是 form 语义的 query：+ 当空格（与 deeplink 的路径参数不同）
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn handle_conn(mut stream: TcpStream, ctx: RunCtx) {
    let resp = match read_request(&mut stream) {
        Ok(req) => handle(req, ctx),
        Err(e) => json_response(400, &serde_json::json!({ "ok": false, "error": e.to_string() })),
    };
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

/// 一次请求的完整处理：鉴权（token）→ 收参数 → 跑流程 → 回 JSON。
fn handle(req: Request, ctx: RunCtx) -> String {
    let token = match req.path.strip_prefix("/run/") {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => {
            return json_response(
                404,
                &serde_json::json!({ "ok": false, "error": "路径要是 /run/<token>" }),
            )
        }
    };
    let flow = ctx
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| {
            f.triggers
                .iter()
                .any(|t| matches!(t, Trigger::Webhook { token: t } if t == &token))
        })
        .cloned();
    let Some(flow) = flow else {
        return json_response(
            404,
            &serde_json::json!({ "ok": false, "error": "token 不对应任何流程（流程删了或 token 改了）" }),
        );
    };

    // 参数合并：query 先来，POST 的 JSON 体覆盖同名（体是"正式"参数的位置）
    let mut raw: HashMap<String, String> = req.query.clone();
    if !req.body.is_empty() {
        match serde_json::from_slice::<serde_json::Value>(&req.body) {
            Ok(serde_json::Value::Object(map)) => {
                for (k, v) in map {
                    let s = match v {
                        serde_json::Value::String(s) => s,
                        other => other.to_string(),
                    };
                    raw.insert(k, s);
                }
            }
            Ok(_) => {
                return json_response(
                    400,
                    &serde_json::json!({ "ok": false, "error": "POST 体必须是 JSON 对象" }),
                )
            }
            Err(e) => {
                return json_response(
                    400,
                    &serde_json::json!({ "ok": false, "error": format!("POST 体不是合法 JSON：{e}") }),
                )
            }
        }
    }

    // 只认声明过的入参；必填的当场拦下（跑起来才失败，调用方看到的就是 500 混沌）
    let mut overrides: HashMap<String, Value> = HashMap::new();
    for v in &flow.variables {
        match raw.get(&v.name) {
            Some(s) => {
                overrides.insert(v.name.clone(), crate::commands::flow::coerce_param(s, Some(&v.value)));
            }
            None => {
                if v.required && value_blank(&v.value) {
                    let name = if v.description.trim().is_empty() {
                        v.name.clone()
                    } else {
                        format!("{}（{}）", v.name, v.description)
                    };
                    return json_response(
                        400,
                        &serde_json::json!({ "ok": false, "error": format!("缺少必填入参 {name}") }),
                    );
                }
            }
        }
    }
    let _ = raw; // 未声明的键到此丢弃

    let wait = matches!(req.query.get("wait").map(String::as_str), Some("1" | "true"));
    if !wait {
        let ctx2 = ctx.clone();
        let flow2 = flow.clone();
        let overrides2 = overrides.clone();
        std::thread::spawn(move || {
            let _ = crate::execute_flow_with(&ctx2, &flow2, overrides2);
        });
        return json_response(
            200,
            &serde_json::json!({ "ok": true, "status": "started", "flow": flow.name }),
        );
    }

    // wait=1：同步等结果。HTTP 客户端断开不影响流程——跑完照常记历史。
    let report = match crate::execute_flow_with(&ctx, &flow, overrides) {
        Ok(r) => r,
        Err(e) => {
            // 并发拒绝（同一条流程已在跑）给 409：调用方该重试而不是当失败
            let conflict = e.contains("已在运行") || e.contains("并发");
            return json_response(
                if conflict { 409 } else { 400 },
                &serde_json::json!({ "ok": false, "error": e }),
            );
        }
    };
    let ok = matches!(report.status, macrpa_core::engine::RunStatus::Completed);
    let mut vars = serde_json::Map::new();
    for (k, v) in report.variables.iter().take(20) {
        let json = macrpa_core::agent::value_to_json(v);
        let text = json.to_string();
        let clipped: String = text.chars().take(500).collect();
        vars.insert(k.clone(), serde_json::Value::String(clipped));
    }
    json_response(
        if ok { 200 } else { 500 },
        &serde_json::json!({
            "ok": ok,
            "status": status_str(report.status),
            "error": report.error,
            "duration_ms": report.duration_ms,
            "variables": vars,
        }),
    )
}

fn status_str(s: macrpa_core::engine::RunStatus) -> &'static str {
    use macrpa_core::engine::RunStatus;
    match s {
        RunStatus::Completed => "completed",
        RunStatus::Failed => "failed",
        RunStatus::Cancelled => "cancelled",
        RunStatus::Paused => "paused",
    }
}

fn value_blank(v: &Value) -> bool {
    matches!(v, Value::Str(s) if s.trim().is_empty())
}

fn json_response(status: u16, body: &serde_json::Value) -> String {
    format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status_text(status),
        body.to_string().len(),
        body
    )
}

fn status_text(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_decode_handles_percent_and_plus() {
        assert_eq!(url_decode("%E5%8C%97%E4%BA%AC"), "北京");
        assert_eq!(url_decode("a+b"), "a b");
        assert_eq!(url_decode("bad%G1"), "bad%G1");
    }

    #[test]
    fn endpoints_collects_webhook_triggers_only() {
        use macrpa_core::flow::{Edge, Node, NodeKind};
        let mut f = Flow::new("f", "带钩子");
        f.add_node(Node::new("n", "n", NodeKind::Sleep { seconds: "0".into() }));
        f.triggers = vec![
            Trigger::Manual,
            Trigger::Webhook { token: "tok-1".into() },
        ];
        assert_eq!(endpoints(&[f]).len(), 1);
    }

    #[test]
    fn json_response_has_headers_and_body() {
        let resp = json_response(404, &serde_json::json!({"ok": false}));
        assert!(resp.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(resp.contains("application/json"));
        assert!(resp.contains("\"ok\":false"));
    }
}
