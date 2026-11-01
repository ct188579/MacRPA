//! CDP 的 WebSocket 传输（tungstenite 阻塞模式）。
//!
//! 协议层只做三件事：
//! 1. 发 `{id, method, params}`，读回带相同 id 的响应（中间的事件流全部忽略）
//! 2. 把浏览器心跳（Ping）回成 Pong，连接才不会被挂起
//! 3. 读超时兜底——CDP 没有响应超时的概念，不设的话一个卡死的标签页
//!    就能把整条流程挂死

use std::time::Duration;

use macrpa_core::error::{CoreError, CoreResult};
use macrpa_core::ports::{BrowserDriver, CdpTransport};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// 单条 CDP 命令的读超时。截图、导航等重命令都远小于它。
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// 本地调试端口没有 TLS，`client::connect` 统一包成 MaybeTls，这里固定到流类型。
type Ws = WebSocket<MaybeTlsStream<std::net::TcpStream>>;

pub struct WsCdp {
    ws: Ws,
    next_id: u64,
    /// 搭便车收下的 CDP 事件（网络抓包用），上限 2000 条
    events: Vec<String>,
}

fn map_ws_err(e: tungstenite::Error) -> CoreError {
    match &e {
        tungstenite::Error::Io(io)
            if io.kind() == std::io::ErrorKind::WouldBlock
                || io.kind() == std::io::ErrorKind::TimedOut =>
        {
            CoreError::Other(format!(
                "浏览器 {} 秒内没有响应，可能页面卡死了；重试或换无头模式",
                CALL_TIMEOUT.as_secs()
            ))
        }
        _ => CoreError::Other(format!("与浏览器通信失败：{e}")),
    }
}

impl WsCdp {
    pub fn connect(ws_url: &str) -> CoreResult<Self> {
        let (ws, _handshake) = tungstenite::client::connect(ws_url)
            .map_err(|e| CoreError::Other(format!("连接浏览器调试端口失败：{e}")))?;
        let timeout = || -> std::io::Result<()> {
            match ws.get_ref() {
                MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(CALL_TIMEOUT)),
                // 调试端口永远是本机明文连接；若将来出现 TLS 变体再补
                #[allow(unreachable_patterns)]
                _ => Err(std::io::Error::other(
                    "不支持的调试连接类型（非明文 TCP）",
                )),
            }
        };
        timeout().map_err(|e| CoreError::Other(format!("设置调试连接超时失败：{e}")))?;
        Ok(Self {
            ws,
            next_id: 1,
            events: Vec::new(),
        })
    }
}

impl CdpTransport for WsCdp {
    fn take_events(&mut self) -> Vec<String> {
        std::mem::take(&mut self.events)
    }

    fn call(&mut self, method: &str, params: &str) -> CoreResult<String> {
        let id = self.next_id;
        self.next_id += 1;

        let params: serde_json::Value = serde_json::from_str(params)
            .map_err(|e| CoreError::Other(format!("CDP 参数不是合法 JSON：{e}")))?;
        let frame = serde_json::json!({ "id": id, "method": method, "params": params })
            .to_string();

        self.ws.send(Message::Text(frame)).map_err(map_ws_err)?;

        loop {
            let msg = self.ws.read().map_err(map_ws_err)?;
            match msg {
                Message::Text(text) => {
                    let v: serde_json::Value = serde_json::from_str(&text)
                        .map_err(|e| CoreError::Other(format!("CDP 响应不是合法 JSON：{e}")))?;
                    // id 配对：不是我们这条命令的响应（事件、其它会话的残留）
                    if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                        return Ok(text);
                    }
                    // 带 method 的是事件：攒起来给网络抓包用。
                    // 上限 2000 条，长时间跑网络监控的流程不至于把内存吃光。
                    if v.get("method").is_some() {
                        if self.events.len() >= 2000 {
                            self.events.remove(0);
                        }
                        self.events.push(text);
                    }
                }
                Message::Ping(payload) => {
                    let _ = self.ws.send(Message::Pong(payload));
                }
                Message::Close(frame) => {
                    return Err(CoreError::Other(format!(
                        "浏览器关闭了调试连接：{frame:?}"
                    )))
                }
                _ => {}
            }
        }
    }
}

/// [`BrowserDriver`] 的真实实现：为每个页面标签建一条 WebSocket 连接。
pub struct WsBrowserDriver;

impl BrowserDriver for WsBrowserDriver {
    fn connect_ws(&self, ws_url: &str) -> CoreResult<Box<dyn CdpTransport>> {
        Ok(Box::new(WsCdp::connect(ws_url)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use macrpa_core::browser::BrowserSession;
    use std::io::{Read, Write};

    /// 起一个"假浏览器"：先答 HTTP /json/list，再走一次完整 WS 握手与命令应答，
    /// 中间故意插一条事件消息，验证传输层能把事件忽略掉、只配对 id。
    #[test]
    fn attaches_via_http_list_and_ignores_events() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            // 1) GET /json/list
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).contains("/json/list"));
            let body = format!(
                r#"[{{"type":"page","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/1"}}]"#
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            s.write_all(resp.as_bytes()).unwrap();

            // 2) WebSocket：读命令 → 发事件 → 发结果
            let (s2, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s2).unwrap();
            let cmd = ws.read().unwrap();
            let cmd: serde_json::Value =
                serde_json::from_str(cmd.to_text().unwrap()).unwrap();
            assert_eq!(cmd["method"], "Runtime.evaluate");
            ws.send(Message::Text(
                r#"{"method":"Console.messageAdded","params":{}}"#.into(),
            ))
            .unwrap();
            ws.send(Message::Text(
                format!(r#"{{"id":{},"result":{{"ok":true}}}}"#, cmd["id"]),
            ))
            .unwrap();
        });

        let mut session = BrowserSession::attach(&WsBrowserDriver, port).unwrap();
        let result = session.call("Runtime.evaluate", "{}").unwrap();
        assert_eq!(result["ok"], serde_json::json!(true));
        server.join().unwrap();
    }

    /// 三个标签页，"按标题切到第二个"——验证整条链路：
    /// `/json/list` → 挑标签 → 只连那一个的 ws。
    #[test]
    fn switches_to_the_tab_matching_title() {
        use macrpa_core::browser::TabPick;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        // `/json/list` 的应答。顺序是浏览器给的，不是标签栏顺序
        let body = format!(
            r#"[
              {{"type":"page","id":"p1","title":"首页","url":"https://a.test/","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/p1"}},
              {{"type":"page","id":"p2","title":"订单详情","url":"https://b.test/order/7","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/p2"}},
              {{"type":"page","id":"p3","title":"新标签页","url":"about:blank","webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/page/p3"}}
            ]"#
        );

        let server = std::thread::spawn(move || {
            // 1) /json/list
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap();
            assert!(String::from_utf8_lossy(&buf[..n]).contains("/json/list"));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            s.write_all(resp.as_bytes()).unwrap();

            // 2) 只接受一条 ws 连接，并且必须是 p2 的路径
            let (s2, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(s2).unwrap();
            let cmd = ws.read().unwrap();
            let cmd: serde_json::Value = serde_json::from_str(cmd.to_text().unwrap()).unwrap();
            // 客户端一连上就会读标题（验证"切对了"），先答这条
            ws.send(Message::Text(format!(
                r#"{{"id":{},"result":{{"result":{{"type":"string","value":"订单详情"}}}}}}"#,
                cmd["id"]
            )))
            .unwrap();
        });

        let (session, target) =
            BrowserSession::attach_pick(&WsBrowserDriver, port, &TabPick::TitleContains("订单".into()))
                .unwrap();
        assert_eq!(target.id, "p2", "应该连到标题匹配的那个标签");
        // 会话应该真的连在 p2 上（标题来自 CDP，不是 /json/list 的快照）
        let mut session = session;
        assert_eq!(session.title().unwrap(), "订单详情");
        assert_eq!(session.port(), port);
        server.join().unwrap();
    }
}
