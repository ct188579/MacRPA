//! WebSocket 客户端（`tungstenite` 同步模式，wss 走 native-tls / Security.framework）。
//!
//! 语义设计成"**一次会话**"而不是长连接订阅：连接 → （可选）发一条 →
//! 收 N 条或超时 → 断开、结果存变量。RPA 流程里 WebSocket 的用途九成是
//! "调一下实时接口拿结果"（语音识别、行情快照、机器人回复），长驻订阅
//! 会让流程"跑不完"，状态也没法复现——真要持续监听，用定时触发的流程
//! 反复跑这个节点就够了。
//!
//! 读超时挂在底层 TCP 流上：服务端沉默不算错误，预算内收到的消息照常带回。

use std::time::{Duration, Instant};

use crate::error::{CoreError, CoreResult};

/// 收到的一条消息。二进制消息记长度占位（变量里塞字节毫无用处）。
#[derive(Debug, Clone, PartialEq)]
pub struct WsMessage {
    /// text / binary
    pub kind: String,
    pub text: String,
}

/// 连一次 WebSocket：可选发送一条文本，然后收消息直到收满 / 到时间预算 /
/// 对端关闭。返回收到的消息（按到达顺序）。
pub fn ws_roundtrip(
    url: &str,
    message: Option<&str>,
    max_messages: usize,
    timeout_secs: u64,
) -> CoreResult<Vec<WsMessage>> {
    let url = url.trim();
    if !(url.starts_with("ws://") || url.starts_with("wss://")) {
        return Err(CoreError::Other(format!(
            "WebSocket 地址必须以 ws:// 或 wss:// 开头：{url}"
        )));
    }
    if max_messages == 0 {
        return Err(CoreError::Other("至少要收 1 条消息（max_messages ≥ 1）".into()));
    }
    let wait = Duration::from_secs(timeout_secs.max(1));
    let deadline = Instant::now() + wait;

    let (mut ws, _resp) = tungstenite::connect(url)
        .map_err(|e| CoreError::Other(format!("WebSocket 连接失败：{e}")))?;

    // 读超时挂到底层 TCP 流：这样"沉默到预算耗尽"能及时醒过来，
    // 而不是无限等下一条消息
    set_read_timeout(ws.get_ref(), wait)?;

    if let Some(msg) = message.map(str::trim).filter(|s| !s.is_empty()) {
        ws.send(tungstenite::Message::text(msg))
            .map_err(|e| CoreError::Other(format!("WebSocket 发送失败：{e}")))?;
    }

    let mut out = Vec::new();
    loop {
        if out.len() >= max_messages {
            break;
        }
        let remain = deadline.saturating_duration_since(Instant::now());
        if remain.is_zero() {
            break;
        }
        set_read_timeout(ws.get_ref(), remain)?;
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => {
                out.push(WsMessage {
                    kind: "text".into(),
                    text: t.to_string(),
                });
            }
            Ok(tungstenite::Message::Binary(b)) => {
                out.push(WsMessage {
                    kind: "binary".into(),
                    text: format!("<binary {} 字节>", b.len()),
                });
            }
            Ok(tungstenite::Message::Close(_)) => break,
            // ping/pong/frame 跳过，不占 max_messages
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                // 时间预算耗尽
                break;
            }
            Err(e) => {
                return Err(CoreError::Other(format!("WebSocket 读取失败：{e}")));
            }
        }
    }
    let _ = ws.close(None);
    if out.is_empty() {
        return Err(CoreError::Other(format!(
            "WebSocket 在 {timeout_secs} 秒内没有收到任何消息（可加大等待时长）：{url}"
        )));
    }
    Ok(out)
}

/// 给底层 TCP 流挂读超时。TLS 包装的两层都要透过去找真流。
fn set_read_timeout(
    stream: &tungstenite::stream::MaybeTlsStream<std::net::TcpStream>,
    d: Duration,
) -> CoreResult<()> {
    match stream {
        tungstenite::stream::MaybeTlsStream::Plain(s) => {
            s.set_read_timeout(Some(d))
                .map_err(|e| CoreError::Other(format!("设置读超时失败：{e}")))
        }
        tungstenite::stream::MaybeTlsStream::NativeTls(s) => {
            s.get_ref()
                .set_read_timeout(Some(d))
                .map_err(|e| CoreError::Other(format!("设置读超时失败：{e}")))
        }
        #[allow(unreachable_patterns)]
        _ => Ok(()), // 其他 TLS 后端：不挂超时也能跑，只是沉默时等到底
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本地假 WS 服务端：握手后先推一条，再回声一条，然后保持沉默。
    fn echo_server() -> (u16, std::thread::JoinHandle<()>) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.send(tungstenite::Message::text("hello first"))
                .unwrap();
            // 读到客户端发来的就回声，最多等 5 秒
            let _ = std::thread::sleep(Duration::from_millis(50));
            if let Ok(Ok(tungstenite::Message::Text(t))) =
                std::thread::scope(|s| {
                    s.spawn(|| ws.read()).join()
                })
            {
                let _ = ws.send(tungstenite::Message::text(format!("echo: {t}")));
            }
            // 保持沉默 2 秒再关，逼客户端按预算收手
            std::thread::sleep(Duration::from_secs(2));
        });
        (port, h)
    }

    #[test]
    fn ws_rejects_non_ws_url() {
        let err = ws_roundtrip("http://x", None, 1, 1).unwrap_err().to_string();
        assert!(err.contains("ws://"), "{err}");
        let err = ws_roundtrip("ws://x", None, 0, 1).unwrap_err().to_string();
        assert!(err.contains("max_messages"), "{err}");
    }

    #[test]
    fn ws_roundtrip_against_local_server() {
        let (port, server) = echo_server();
        let msgs = ws_roundtrip(
            &format!("ws://127.0.0.1:{port}/ws"),
            Some("ping"),
            2,
            3,
        )
        .expect("应收到 2 条");
        assert_eq!(msgs.len(), 2, "{msgs:?}");
        assert_eq!(msgs[0].kind, "text");
        assert_eq!(msgs[0].text, "hello first");
        assert_eq!(msgs[1].text, "echo: ping");
        server.join().unwrap();
    }

    #[test]
    fn ws_timeout_with_no_messages_is_error() {
        // 连上后服务端一直沉默：1s 预算耗尽 → 报错
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let started = Instant::now();
            let _ = ws.read(); // 挂住等，客户端超时后断开
            tracing::debug!("server waited {:?}", started.elapsed());
        });
        let started = Instant::now();
        let err = ws_roundtrip(&format!("ws://127.0.0.1:{port}"), None, 1, 1)
            .unwrap_err()
            .to_string();
        assert!(err.contains("没有收到任何消息"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3), "要按预算掐断");
        server.join().unwrap();
    }
}
