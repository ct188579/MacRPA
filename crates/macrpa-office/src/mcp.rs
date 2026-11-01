//! 极简 MCP 服务端（stdio + JSON-RPC 2.0）。
//!
//! 只实现 `tools` 这一种能力：`initialize` / `tools/list` / `tools/call` / `ping`。
//! 这不是"通用 MCP 框架"，而是三个内置办公插件的公共外壳——没有 resource、
//! 没有 prompt、没有 sampling，所以也不需要异步运行时。
//!
//! **为什么不用官方 SDK**：官方 `rmcp` 会拉进 tokio + serde + schemars，
//! 编出来几 MB，而这里要的只是"读一行、回一行"。手写之后整个 crate
//! 的编译依赖里没有 async runtime。
//!
//! 协议上必须守的两条：
//! 1. 每条消息**一行** JSON，回包后立即 flush（父进程按行读）；
//! 2. 没有 `id` 的是通知（`notifications/initialized` 等），**不能回包**，
//!    回了会被对方当成"未知 id 的响应"丢掉，严重的还会让会话错位。

use std::io::{BufRead, Write};

use serde_json::{json, Value as Json};

/// 能接受的协议版本。客户端给的版本在表里就原样回，否则回我们最新支持的那个。
const SUPPORTED: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// 工具执行结果。
///
/// `text` 是给人/模型看的摘要（`content[0].text`），`data` 是结构化结果
/// （`structuredContent`），流程里用 `$变量.字段` 取的就是 `data`。
pub struct Outcome {
    pub text: String,
    pub data: Json,
}

impl Outcome {
    pub fn new(text: impl Into<String>, data: Json) -> Self {
        Self {
            text: text.into(),
            data,
        }
    }
}

pub type Handler = fn(&Json) -> Result<Outcome, String>;

pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// `inputSchema`：界面据此生成参数表单
    pub schema: Json,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub run: Handler,
}

pub struct Server {
    pub name: &'static str,
    pub title: &'static str,
    pub instructions: &'static str,
    pub tools: Vec<ToolSpec>,
}

/// 跑服务循环，直到 stdin 关闭。返回进程退出码。
pub fn serve(server: Server) -> i32 {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout();
    let mut line = String::new();

    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Json>(text) else {
            // 半行 JSON / 对方往 stdin 打日志：跳过，不打断会话
            continue;
        };

        // 没有 id = 通知。`notifications/initialized` 必须被静默吞掉。
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Json::Null);

        let envelope = match dispatch(&server, method, &params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message },
            }),
        };

        if writeln!(out, "{envelope}")
            .and_then(|_| out.flush())
            .is_err()
        {
            break;
        }
    }
    0
}

fn dispatch(s: &Server, method: &str, params: &Json) -> Result<Json, (i64, String)> {
    match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Json::as_str)
                .unwrap_or("");
            let version = if SUPPORTED.contains(&asked) {
                asked
            } else {
                SUPPORTED[0]
            };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": s.name,
                    "title": s.title,
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": s.instructions,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": s.tools.iter().map(tool_json).collect::<Vec<_>>(),
        })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let Some(tool) = s.tools.iter().find(|t| t.name == name) else {
                return Err((-32602, format!("没有名为「{name}」的工具")));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Err((-32602, "arguments 必须是 JSON 对象".into()));
            }
            Ok(match (tool.run)(&args) {
                Ok(o) => json!({
                    "content": [{ "type": "text", "text": o.text }],
                    "structuredContent": o.data,
                    "isError": false,
                }),
                Err(e) => json!({
                    "content": [{ "type": "text", "text": e }],
                    "isError": true,
                }),
            })
        }
        // 有些客户端会顺手问一遍，回空表比回"方法不存在"省事
        "resources/list" => Ok(json!({ "resources": [] })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        other => Err((-32601, format!("不支持的方法：{other}"))),
    }
}

fn tool_json(t: &ToolSpec) -> Json {
    json!({
        "name": t.name,
        "description": t.description,
        "inputSchema": t.schema,
        "annotations": {
            "readOnlyHint": t.read_only,
            "destructiveHint": t.destructive,
            "idempotentHint": t.idempotent,
            "openWorldHint": false,
        },
    })
}
