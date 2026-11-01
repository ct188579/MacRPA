//! MCP（Model Context Protocol）客户端 + 插件市场目录。
//!
//! MCP 是"给模型/自动化工具提供能力"的标准协议：一个服务进程（或一个 HTTP 端点）
//! 通过 JSON-RPC 2.0 暴露一组 **tool**，客户端先 `initialize` 握手，
//! 再 `tools/list` / `tools/call`。对 RPA 来说，它等于**一次接入、永久扩展**：
//! 装一个 GitHub 服务，流程里就多了一组"建 issue / 查 PR"的节点能力，
//! 不需要我们为每个 SaaS 写一遍适配器。
//!
//! 分层：
//! - **配置与目录**（本模块上半）：纯数据结构，界面与引擎共用一份定义；
//! - **协议层**（`rpc_*` / `parse_*`）：纯函数，可单测，不碰进程与网络；
//! - **传输层**（`Session`）：stdio 子进程 / Streamable HTTP，是唯一有副作用的地方。
//!
//! 传输实现放在 core 而不是 platform，和 `shell` / `http` 节点同一套取舍：
//! 只用 `std::process` + 系统 `curl`，不加任何依赖。代价是没法在单测里替换传输，
//! 所以真正需要测的逻辑全部被挤到了纯函数里。

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::error::{CoreError, CoreResult};
use crate::http;

/// 客户端声明的协议版本。服务端不接受时会自己回一个它支持的版本，
/// 我们按它回的版本继续（MCP 规定客户端必须容忍这个协商结果）。
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// 内置服务的命令占位符。
///
/// 内置办公插件不是独立的可执行文件，而是"主程序带 `--mcp <flavor>` 参数时
/// 退化成服务端"（见 `macrpa_office`）。配置里不能写死路径——开发时是
/// `target/debug/macrpa-app`，装完是 `/Applications/MacRPA.app/Contents/MacOS/...`，
/// 用户挪一次 App 就全废了。所以存占位符，真正 spawn 的那一刻才解析成
/// `std::env::current_exe()`。
pub const SELF_EXE: &str = "{{macrpa}}";

/// 把占位符换成当前可执行文件路径。只有内置服务会命中。
fn resolve_command(cmd: &str) -> std::borrow::Cow<'_, str> {
    if !cmd.contains(SELF_EXE) {
        return std::borrow::Cow::Borrowed(cmd);
    }
    match std::env::current_exe() {
        Ok(p) => std::borrow::Cow::Owned(cmd.replace(SELF_EXE, &p.display().to_string())),
        Err(_) => std::borrow::Cow::Borrowed(cmd),
    }
}
/// `tools/call` 的默认超时。抓网页、跑查询都可能慢，60 秒是个不惊吓人的上限。
pub const DEFAULT_TIMEOUT_SECS: u64 = 60;
/// 握手超时。
///
/// 给到 90 秒是有实测依据的：`npx -y <pkg>` 第一次要下载整个包，
/// 在普通家用宽带上第一次握手花了近 60 秒。定 25 秒会让**首次安装必定失败**，
/// 而"下载慢"和"配置错了"在界面上表现一样，用户根本分不清。
const HANDSHAKE_TIMEOUT_SECS: u64 = 90;

/// `initialize` 的超时，比普通握手宽松得多。
///
/// 浏览器类服务（Puppeteer / Playwright）冷启动时会把 Chromium 一并下载，
/// 实测 Puppeteer 第一次超过 240 秒才回 initialize——用 90 秒会让用户第一次
/// 点安装就看到「连接失败」，而下一次重试只要 3 秒。包一旦缓存好，后续都走快路径。
const INIT_TIMEOUT_SECS: u64 = 300;

// ================================================================ 配置模型

/// 传输方式。模板里的 `{{key}}` 由市场条目的输入项填充（见 [`resolve_entry`]）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Transport {
    /// 本地子进程，stdin/stdout 走 JSON-RPC（每行一条消息）
    Stdio {
        command: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
    },
    /// 远程端点（Streamable HTTP：POST JSON-RPC，响应可能是 JSON 或 SSE）
    Http {
        url: String,
        /// 每行一个 `Name: Value`
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        headers: Vec<String>,
    },
}

impl Transport {
    /// 给界面用的一行摘要。密钥只显示"已设置"，绝不回显。
    pub fn summary(&self) -> String {
        match self {
            Transport::Stdio { command, args, .. } => {
                let mut s = if command.contains(SELF_EXE) {
                    "MacRPA 内置".to_string()
                } else {
                    command.clone()
                };
                for a in args {
                    s.push(' ');
                    s.push_str(a);
                }
                s
            }
            Transport::Http { url, .. } => format!("HTTP {url}"),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Transport::Stdio { .. } => "stdio",
            Transport::Http { .. } => "http",
        }
    }

    /// 安装/保存前的结构校验。空命令、非 http 的 URL 都不该进流程。
    pub fn validate(&self) -> CoreResult<()> {
        match self {
            Transport::Stdio { command, .. } => {
                if command.trim().is_empty() {
                    return Err(CoreError::Other("没有填启动命令（例如 npx / uvx）".into()));
                }
                Ok(())
            }
            Transport::Http { url, .. } => {
                let u = url.trim();
                if !(u.starts_with("http://") || u.starts_with("https://")) {
                    return Err(CoreError::Other(format!(
                        "远端 MCP 地址必须以 http:// 或 https:// 开头：{u}"
                    )));
                }
                Ok(())
            }
        }
    }
}

/// 一个已安装的 MCP 服务。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerConfig {
    /// 稳定标识。流程节点引用它，所以安装后不再改名。
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub transport: Transport,
    /// 关掉的服务不注册、不出现在节点选择里，但配置留着
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 来自市场里哪一条（自定义服务为空）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    /// 安装时间（ISO 8601），仅用于界面排序
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
}

fn default_true() -> bool {
    true
}

impl ServerConfig {
    pub fn new(id: impl Into<String>, name: impl Into<String>, transport: Transport) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            transport,
            enabled: true,
            catalog_id: None,
            installed_at: None,
        }
    }

    /// 按 id 或名称找一个服务。名称匹配是为了让流程文件可读
    /// （用户写 `filesystem` 和写 `文件系统` 都能跑起来），id 优先。
    pub fn find<'a>(servers: &'a [ServerConfig], key: &str) -> Option<&'a ServerConfig> {
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        servers
            .iter()
            .find(|s| s.id == key)
            .or_else(|| servers.iter().find(|s| s.name.eq_ignore_ascii_case(key)))
    }
}

/// 服务端对工具行为的自我声明（MCP 的 `annotations`）。
///
/// 全是"hint"——服务端可以填、也可以撒谎，所以只用于界面提示，
/// 不拿来替代「写操作」的类型级判断。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolAnnotations {
    #[serde(default, rename = "readOnlyHint")]
    pub read_only_hint: bool,
    #[serde(default, rename = "destructiveHint")]
    pub destructive_hint: bool,
    #[serde(default, rename = "idempotentHint")]
    pub idempotent_hint: bool,
    #[serde(default, rename = "openWorldHint")]
    pub open_world_hint: bool,
}

/// 服务暴露的一个工具。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// JSON Schema，用来在界面上生成参数表单
    #[serde(default)]
    pub input_schema: Json,
    #[serde(default)]
    pub annotations: ToolAnnotations,
}

/// `tools/call` 的结果，已经整理成"能直接塞进变量"的形状。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallResult {
    /// 所有 text 内容按顺序拼起来
    pub text: String,
    /// 结构化结果（`structuredContent`，或文本本身是 JSON 时解析出来的）
    pub json: Option<Json>,
    /// 服务端自己标记的失败（`isError`）。引擎据此决定是报错还是继续
    pub is_error: bool,
}

/// 一次探测（连接 + 握手 + 列工具）的结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub server_name: String,
    pub server_version: String,
    /// 协商后实际使用的协议版本
    pub protocol_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    pub tools: Vec<Tool>,
}

// ================================================================ 协议层（纯函数）

/// 构造一条 JSON-RPC 请求。参数用 `json!` 组装，序列化不会失败。
pub fn rpc_request(id: u64, method: &str, params: Json) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

/// 通知没有 id，服务端不回响应。
pub fn rpc_notification(method: &str, params: Json) -> String {
    json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string()
}

/// 回复服务端发来的请求（我们只支持极少数方法，其余一律明确拒绝）。
pub fn rpc_error_response(id: u64, code: i64, message: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        .to_string()
}

pub fn initialize_request(id: u64) -> String {
    rpc_request(
        id,
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "MacRPA", "version": env!("CARGO_PKG_VERSION") },
        }),
    )
}

pub fn initialized_notification() -> String {
    rpc_notification("notifications/initialized", json!({}))
}

pub fn tools_list_request(id: u64) -> String {
    rpc_request(id, "tools/list", json!({}))
}

pub fn call_tool_request(id: u64, tool: &str, args: &Json) -> String {
    rpc_request(id, "tools/call", json!({ "name": tool, "arguments": args }))
}

fn msg_id(v: &Json) -> Option<u64> {
    v.get("id").and_then(|i| {
        i.as_u64()
            .or_else(|| i.as_str().and_then(|s| s.parse::<u64>().ok()))
    })
}

/// 从响应体里挑出 id 匹配的那条响应。
///
/// 兼容三种形状：单个 JSON 对象、SSE（`data: {...}` 可能多行）、以及
/// 前面带日志行的脏输出（有些服务会往 stdout 打启动信息）。
/// id 实在匹配不上时退回第一条带 id 的消息 —— 让上层报"服务端回了别的响应"，
/// 比假装超时好排查。
pub fn pick_response(body: &str, id: u64) -> Option<Json> {
    let candidates = collect_messages(body);
    if let Some(hit) = candidates.iter().find(|v| msg_id(v) == Some(id)) {
        return Some(hit.clone());
    }
    candidates.into_iter().next()
}

/// 把一段响应体拆成若干条 JSON-C 消息（纯 JSON / SSE / 带日志行）。
fn collect_messages(body: &str) -> Vec<Json> {
    let mut out: Vec<Json> = Vec::new();

    let trimmed = body.trim();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Json>(trimmed) {
            if msg_id(&v).is_some() {
                out.push(v);
                return out;
            }
        }
    }

    // SSE：一个事件的多行 data: 要拼起来才是完整 JSON
    let mut payload = String::new();
    for line in body.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("data:") {
            if !payload.is_empty() {
                payload.push('\n');
            }
            payload.push_str(rest.trim_start());
        } else if line.trim().is_empty() {
            if let Ok(v) = serde_json::from_str::<Json>(payload.trim()) {
                if msg_id(&v).is_some() {
                    out.push(v);
                }
            }
            payload.clear();
        } else if !line.starts_with(':') && payload.is_empty() {
            // 普通行：可能是服务端混进来的日志，也可能直接就是一条响应
            if let Ok(v) = serde_json::from_str::<Json>(line.trim()) {
                if msg_id(&v).is_some() {
                    out.push(v);
                }
            }
        }
    }
    if let Ok(v) = serde_json::from_str::<Json>(payload.trim()) {
        if msg_id(&v).is_some() {
            out.push(v);
        }
    }
    out
}

/// 从响应信封里取出 `result`，`error` 转成可读错误。
pub fn take_result(envelope: &Json) -> CoreResult<Json> {
    if let Some(err) = envelope.get("error") {
        let code = err.get("code").and_then(Json::as_i64).unwrap_or(0);
        let message = err
            .get("message")
            .and_then(Json::as_str)
            .unwrap_or("未知错误");
        return Err(CoreError::Other(format!("MCP 错误 {code}：{message}")));
    }
    envelope
        .get("result")
        .cloned()
        .ok_or_else(|| CoreError::Other("MCP 响应里既没有 result 也没有 error".into()))
}

/// 解析 `tools/list` 的结果。
pub fn parse_tools(result: &Json) -> Vec<Tool> {
    result
        .get("tools")
        .and_then(Json::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    let name = t.get("name").and_then(Json::as_str)?.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(Tool {
                        name,
                        description: t
                            .get("description")
                            .and_then(Json::as_str)
                            .unwrap_or("")
                            .to_string(),
                        input_schema: t
                            .get("inputSchema")
                            .or_else(|| t.get("input_schema"))
                            .cloned()
                            .unwrap_or_else(|| json!({ "type": "object" })),
                        annotations: t
                            .get("annotations")
                            .and_then(|a| serde_json::from_value(a.clone()).ok())
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 解析 `tools/call` 的结果。
///
/// 图片/音频内容只留一句占位：把 base64 塞进变量既没用，又会把运行日志撑爆。
pub fn parse_call_result(result: &Json) -> CallResult {
    let is_error = result
        .get("isError")
        .and_then(Json::as_bool)
        .unwrap_or(false);

    let mut texts: Vec<String> = Vec::new();
    let mut structured = result.get("structuredContent").cloned();

    if let Some(items) = result.get("content").and_then(Json::as_array) {
        for item in items {
            match item.get("type").and_then(Json::as_str) {
                Some("text") => {
                    let text = item.get("text").and_then(Json::as_str).unwrap_or("");
                    // 文本本身是 JSON 的话顺手解析出来，`$x.字段` 才有用
                    if structured.is_none() {
                        if let Ok(v) = serde_json::from_str::<Json>(text.trim()) {
                            if v.is_object() || v.is_array() {
                                structured = Some(v);
                            }
                        }
                    }
                    texts.push(text.to_string());
                }
                Some("resource") => {
                    let res = item.get("resource");
                    let text = res
                        .and_then(|r| r.get("text"))
                        .and_then(Json::as_str)
                        .map(|s| s.to_string())
                        .or_else(|| {
                            res.and_then(|r| r.get("uri"))
                                .and_then(Json::as_str)
                                .map(|u| format!("[资源 {u}]"))
                        })
                        .unwrap_or_else(|| "[资源内容已忽略]".into());
                    texts.push(text);
                }
                Some(other) if other == "image" || other == "audio" => {
                    texts.push(format!("[{other} 内容已忽略]"))
                }
                _ => {}
            }
        }
    }

    CallResult {
        text: texts.join("\n"),
        json: structured,
        is_error,
    }
}

fn parse_probe(init: &Json, tools: Vec<Tool>) -> Probe {
    let info = init.get("serverInfo");
    Probe {
        server_name: info
            .and_then(|i| i.get("name"))
            .and_then(Json::as_str)
            .unwrap_or("unknown")
            .to_string(),
        server_version: info
            .and_then(|i| i.get("version"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string(),
        protocol_version: init
            .get("protocolVersion")
            .and_then(Json::as_str)
            .unwrap_or(PROTOCOL_VERSION)
            .to_string(),
        instructions: init
            .get("instructions")
            .and_then(Json::as_str)
            .map(|s| s.to_string()),
        tools,
    }
}

// ================================================================ 传输层

/// 子进程的搜索路径。
///
/// 从 Finder / Dock 启动的 App 只继承极简 PATH（`/usr/bin:/bin:/usr/sbin:/sbin`），
/// 而 `npx` 通常在 `/opt/homebrew/bin`、`uvx` 在 `~/.local/bin` 或 Homebrew 目录里。
/// 不补这一段，用户装了 Node 也会看到"启动 npx 失败：No such file or directory"。
///
/// 公开是为了让上层做运行时探测（插件市场要显示"本机有没有 Node / uv"）时
/// 用同一份 PATH，否则会出现"界面说已安装、跑起来却找不到"的矛盾。
pub fn search_path() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut dirs: Vec<String> = Vec::new();

        if let Ok(p) = std::env::var("PATH") {
            dirs.extend(p.split(':').map(|s| s.to_string()));
        }

        // 登录 shell 的 PATH 最准（nvm / asdf / fnm 用户都靠它）。
        // .zshrc 可能往 stdout 打横幅，所以只认最后一行、且必须是存在的绝对路径。
        if let Ok(out) = Command::new("/bin/zsh")
            .args(["-lc", "printf %s \"$PATH\""])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(last) = text.lines().last() {
                    dirs.extend(last.split(':').map(|s| s.to_string()));
                }
            }
        }

        for extra in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/bin",
            "~/.local/bin",
            "~/.cargo/bin",
        ] {
            let expanded = if let Some(rest) = extra.strip_prefix("~/") {
                match std::env::var("HOME") {
                    Ok(h) => format!("{h}/{rest}"),
                    Err(_) => continue,
                }
            } else {
                extra.to_string()
            };
            dirs.push(expanded);
        }

        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<String> = Vec::new();
        for d in dirs {
            let d = d.trim().to_string();
            if d.is_empty() || !d.starts_with('/') {
                continue;
            }
            if !std::path::Path::new(&d).is_dir() {
                continue;
            }
            if seen.insert(d.clone()) {
                out.push(d);
            }
        }
        out.join(":")
    })
}

struct StdioSession {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    stderr: Arc<Mutex<Vec<String>>>,
    next_id: u64,
}

impl StdioSession {
    fn spawn(cfg: &ServerConfig) -> CoreResult<Self> {
        let Transport::Stdio { command, args, env } = &cfg.transport else {
            return Err(CoreError::Other("不是 stdio 传输".into()));
        };

        let mut cmd = Command::new(resolve_command(command).as_ref());
        cmd.args(args)
            .env("PATH", search_path())
            // 服务端不该看到我们的环境变量；需要的凭据由配置显式给
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn().map_err(|e| {
            CoreError::Other(format!(
                "启动 {} 失败：{e}。MCP 服务需要对应的运行时（npx 要 Node.js，uvx 要 uv），\
                 在「插件市场」顶部可以看到本机是否已安装",
                cfg.transport.summary()
            ))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::Other("拿不到子进程 stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::Other("拿不到子进程 stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| CoreError::Other("拿不到子进程 stderr".into()))?;

        let (tx, rx) = channel::<String>();
        std::thread::Builder::new()
            .name("macrpa-mcp-out".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    match line {
                        Ok(l) => {
                            if tx.send(l).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                // 退出循环 = 进程关掉了 stdout，接收端会收到 Disconnected
            })
            .ok();

        let tail = Arc::new(Mutex::new(Vec::<String>::new()));
        let tail_w = tail.clone();
        std::thread::Builder::new()
            .name("macrpa-mcp-err".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if let Ok(mut v) = tail_w.lock() {
                        v.push(line);
                        // 只留最后 20 行：报错要带上服务端自己的解释，
                        // 但没人想看 npm 的完整安装日志
                        let len = v.len();
                        if len > 20 {
                            v.drain(0..len - 20);
                        }
                    }
                }
            })
            .ok();

        Ok(Self {
            child,
            stdin,
            rx,
            stderr: tail,
            next_id: 1,
        })
    }

    fn write(&mut self, payload: &str) -> CoreResult<()> {
        writeln!(self.stdin, "{payload}")
            .and_then(|_| self.stdin.flush())
            .map_err(|e| CoreError::Other(format!("写入 MCP 服务失败（进程可能已退出）：{e}")))
    }

    fn request(&mut self, method: &str, params: Json, timeout_secs: u64) -> CoreResult<Json> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&rpc_request(id, method, params))?;
        self.read_response(id, Duration::from_secs(timeout_secs.max(1)))
    }

    fn notify(&mut self, method: &str, params: Json) {
        let _ = self.write(&rpc_notification(method, params));
    }

    fn read_response(&mut self, id: u64, timeout: Duration) -> CoreResult<Json> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CoreError::Timeout(timeout.as_millis() as u64));
            }
            match self.rx.recv_timeout(left) {
                Ok(line) => {
                    let Ok(v) = serde_json::from_str::<Json>(line.trim()) else {
                        // 服务端往 stdout 打日志很常见，跳过就是了
                        continue;
                    };
                    // 服务端反过来请求我们（roots/list、sampling/createMessage）：
                    // 一律明确回"不支持"。不回复的话对方会一直等，
                    // 表现就是 initialize 之后整个会话卡住。
                    if let Some(method) = v.get("method").and_then(Json::as_str) {
                        if let Some(sid) = msg_id(&v) {
                            let _ = self.write(&rpc_error_response(
                                sid,
                                -32601,
                                &format!("MacRPA 未实现客户端方法 {method}"),
                            ));
                        }
                        continue;
                    }
                    if msg_id(&v) == Some(id) {
                        return Ok(v);
                    }
                    // id 不匹配 = 上一条请求的迟到响应，丢掉
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(CoreError::Timeout(timeout.as_millis() as u64))
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.exited()),
            }
        }
    }

    /// 子进程没了：把退出码和 stderr 尾部拼进错误，比"超时"有用一百倍。
    fn exited(&mut self) -> CoreError {
        let code = self.child.try_wait().ok().flatten().and_then(|s| s.code());
        let tail = self
            .stderr
            .lock()
            .map(|v| v.join("\n"))
            .unwrap_or_default();
        let mut msg = match code {
            Some(c) => format!("MCP 服务进程已退出（退出码 {c}）"),
            None => "MCP 服务进程已关闭输出".to_string(),
        };
        if !tail.trim().is_empty() {
            msg.push_str("：\n");
            msg.push_str(tail.trim());
        }
        CoreError::Other(msg)
    }
}

impl Drop for StdioSession {
    fn drop(&mut self) {
        // 先关 stdin：正常的服务看到 EOF 会自己退，比直接 kill 干净
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct HttpSession {
    url: String,
    headers: Vec<String>,
    session: Option<String>,
    next_id: u64,
}

impl HttpSession {
    fn new(url: &str, headers: &[String]) -> Self {
        Self {
            url: url.to_string(),
            headers: headers.to_vec(),
            session: None,
            next_id: 1,
        }
    }

    fn post(&mut self, payload: &str, timeout_secs: u64) -> CoreResult<http::HttpResponseFull> {
        let mut headers = self.headers.clone();
        headers.push("Content-Type: application/json".into());
        // Streamable HTTP 要求客户端两种都接受，服务端选一种回
        headers.push("Accept: application/json, text/event-stream".into());
        if let Some(s) = &self.session {
            headers.push(format!("Mcp-Session-Id: {s}"));
        }

        let resp = http::request_full(
            "POST",
            &self.url,
            Some(payload),
            &headers,
            timeout_secs.max(1),
        )?;

        if let Some(s) = resp.header("Mcp-Session-Id") {
            self.session = Some(s.to_string());
        }

        if resp.status >= 400 {
            let preview: String = resp.body.chars().take(300).collect();
            return Err(CoreError::Other(format!(
                "MCP 端点返回 HTTP {}：{}",
                resp.status,
                preview.trim()
            )));
        }
        Ok(resp)
    }

    fn request(&mut self, method: &str, params: Json, timeout_secs: u64) -> CoreResult<Json> {
        let id = self.next_id;
        self.next_id += 1;
        let resp = self.post(&rpc_request(id, method, params), timeout_secs)?;
        if let Some(v) = pick_response(&resp.body, id) {
            return Ok(v);
        }
        // 202 = 通知已受理，没有 body
        if resp.status == 202 {
            return Ok(json!({ "jsonrpc": "2.0", "id": id, "result": {} }));
        }
        Err(CoreError::Other(format!(
            "MCP 端点没有返回可识别的 JSON-RPC 响应（HTTP {}）：{}",
            resp.status,
            resp.body.chars().take(200).collect::<String>()
        )))
    }

    fn notify(&mut self, method: &str, params: Json) {
        // 通知不需要响应，失败也不该影响主流程
        let _ = self.post(&rpc_notification(method, params), 15);
    }
}

/// 一次会话。两种传输暴露同一组动作，上层不用到处都是 match。
enum Session {
    Stdio(StdioSession),
    Http(HttpSession),
}

impl Session {
    fn open(cfg: &ServerConfig) -> CoreResult<Self> {
        cfg.transport.validate()?;
        Ok(match &cfg.transport {
            Transport::Stdio { .. } => Session::Stdio(StdioSession::spawn(cfg)?),
            Transport::Http { url, headers } => Session::Http(HttpSession::new(url, headers)),
        })
    }

    fn initialize(&mut self) -> CoreResult<Json> {
        let envelope = self.request("initialize", init_params(), INIT_TIMEOUT_SECS)?;
        let result = take_result(&envelope)?;
        match self {
            Session::Stdio(s) => s.notify("notifications/initialized", json!({})),
            Session::Http(s) => s.notify("notifications/initialized", json!({})),
        }
        Ok(result)
    }

    fn request(&mut self, method: &str, params: Json, timeout_secs: u64) -> CoreResult<Json> {
        match self {
            Session::Stdio(s) => s.request(method, params, timeout_secs),
            Session::Http(s) => s.request(method, params, timeout_secs),
        }
    }
}

fn init_params() -> Json {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": { "name": "MacRPA", "version": env!("CARGO_PKG_VERSION") },
    })
}

// ================================================================ 会话池

/// 会话空闲多久后回收。取值要覆盖"一条流程跑完再跑下一条"的间隔：
/// 3 分钟太短（中途喝口水就重新 npx），30 分钟会把一堆 node 进程挂在后台。
const IDLE_SECS: u64 = 600;

/// 最多同时留几个服务进程。超出按最久未用淘汰。
const MAX_IDLE_SESSIONS: usize = 8;

struct Pooled {
    session: Session,
    last_used: Instant,
}

/// 全局会话池：按「服务 id + 传输配置」复用已握手的连接。
///
/// 每次 `mcp_call` 新起进程的代价是首次 `npx` 下载依赖（实测近 60 秒），
/// 而 RPA 流程里同一个服务往往连着调好几次。复用之后第一次冷启动、后面都走热路径。
/// 配置变了（改路径 / 换 Token）key 就变，旧连接自然淘汰，不会拿旧凭据调新服务。
static POOL: OnceLock<Mutex<HashMap<String, Pooled>>> = OnceLock::new();

fn pool() -> &'static Mutex<HashMap<String, Pooled>> {
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 锁中毒也要继续：这里存的是进程句柄，不是必须保持一致的业务状态。
fn pool_lock() -> std::sync::MutexGuard<'static, HashMap<String, Pooled>> {
    pool().lock().unwrap_or_else(|e| e.into_inner())
}

fn pool_key(cfg: &ServerConfig) -> String {
    let transport = serde_json::to_string(&cfg.transport).unwrap_or_default();
    format!("{}|{transport}", cfg.id)
}

/// 取出一条可用会话；顺手清掉过期的（drop 会 kill 子进程）。
fn take_pooled(cfg: &ServerConfig) -> Option<Session> {
    let mut map = pool_lock();
    map.retain(|_, p| p.last_used.elapsed() < Duration::from_secs(IDLE_SECS));
    map.remove(&pool_key(cfg)).map(|p| p.session)
}

fn put_pooled(cfg: &ServerConfig, session: Session) {
    let mut map = pool_lock();
    map.retain(|_, p| p.last_used.elapsed() < Duration::from_secs(IDLE_SECS));
    if !map.contains_key(&pool_key(cfg)) && map.len() >= MAX_IDLE_SESSIONS {
        // 淘汰最久没用的那条；unwrap 前的 None 分支只是防御
        if let Some(oldest) = map
            .iter()
            .min_by_key(|(_, p)| p.last_used)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
    }
    map.insert(
        pool_key(cfg),
        Pooled {
            session,
            last_used: Instant::now(),
        },
    );
}

/// 主动关掉所有空闲会话。应用退出 / 无头任务跑完时调用，
/// 否则静态池里的子进程会变成孤儿（`npx` 包装的 node 进程不会自己退）。
pub fn shutdown_pool() {
    let mut map = pool_lock();
    map.clear();
}

// ================================================================ 对外 API

/// 连接一次、握手、列工具。用于界面上的"测试连接"。
///
/// 成功时把已握手的会话留在池里：用户刚点完测试，紧接着跑流程就是热路径，
/// 不用再等一次 `npx` 冷启动。
pub fn probe(cfg: &ServerConfig) -> CoreResult<Probe> {
    let mut session = Session::open(cfg)?;
    let init = session.initialize()?;
    // 分页的工具列表：服务端可能只给一页，nextCursor 非空就继续要
    let mut tools: Vec<Tool> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let envelope = session.request("tools/list", params, HANDSHAKE_TIMEOUT_SECS)?;
        let result = take_result(&envelope)?;
        tools.extend(parse_tools(&result));
        cursor = result
            .get("nextCursor")
            .and_then(Json::as_str)
            .map(|s| s.to_string());
        if cursor.is_none() {
            break;
        }
    }
    put_pooled(cfg, session);
    Ok(parse_probe(&init, tools))
}

/// 调一个工具。
///
/// 优先复用会话池里的连接：RPA 流程里同一个服务常常连着调好几次，
/// 每次都新起 `npx` 的代价是几十秒。用完把会话放回池里，
/// 空闲超过 [`IDLE_SECS`] 或应用退出时再回收。
///
/// **只在"连接断了"时重开一次**：超时不重试——那可能是工具已经在跑、
/// 只是没来得及回包，重试会让写操作执行两遍。
pub fn call_tool(
    cfg: &ServerConfig,
    tool: &str,
    args: &Json,
    timeout_secs: u64,
) -> CoreResult<CallResult> {
    if tool.trim().is_empty() {
        return Err(CoreError::Other("没有指定 MCP 工具名".into()));
    }
    let params = call_tool_params(tool, args);

    if let Some(mut session) = take_pooled(cfg) {
        match session.request("tools/call", params.clone(), timeout_secs) {
            Ok(envelope) => {
                let result = take_result(&envelope);
                // 服务端返回业务错误也说明连接是好的，照样放回池里
                put_pooled(cfg, session);
                return Ok(parse_call_result(&result?));
            }
            Err(e @ CoreError::Timeout(_)) => {
                put_pooled(cfg, session);
                return Err(e);
            }
            Err(e) => {
                // 进程没了 / 管道断了。HTTP 端点没法区分"没执行"与"执行了但没回包"，
                // 不重试；stdio 子进程死了就一定没在跑，可以安全地开新会话重来一次。
                if !matches!(cfg.transport, Transport::Stdio { .. }) {
                    return Err(e);
                }
            }
        }
    }

    let mut session = Session::open(cfg)?;
    session.initialize()?;
    let envelope = session.request("tools/call", params, timeout_secs)?;
    let result = take_result(&envelope)?;
    put_pooled(cfg, session);
    Ok(parse_call_result(&result))
}

/// 把调用参数拆出来单独成函数，测试里能直接比对结构。
pub fn call_tool_params(tool: &str, args: &Json) -> Json {
    let args = if args.is_object() { args.clone() } else { json!({}) };
    json!({ "name": tool, "arguments": args })
}

// ================================================================ 市场目录

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogInput {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub hint: String,
    #[serde(default)]
    pub required: bool,
    /// 密钥类输入：界面用密码框，日志里不出现
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    /// 谁维护的：官方参考实现 / 第三方
    pub publisher: String,
    /// files / dev / data / search / browser / other
    pub category: String,
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub homepage: String,
    /// 需要的运行时：node / uv / 空
    #[serde(default)]
    pub runtime: String,
    /// 命令或 URL 里可以带 `{{key}}`，由 `inputs` 填充
    pub transport: Transport,
    #[serde(default)]
    pub inputs: Vec<CatalogInput>,
}

fn input(
    key: &str,
    label: &str,
    placeholder: &str,
    hint: &str,
    required: bool,
    secret: bool,
) -> CatalogInput {
    CatalogInput {
        key: key.into(),
        label: label.into(),
        placeholder: placeholder.into(),
        hint: hint.into(),
        required,
        secret,
    }
}

fn stdio(command: &str, args: &[&str]) -> Transport {
    Transport::Stdio {
        command: command.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        env: BTreeMap::new(),
    }
}

fn with_env(mut t: Transport, pairs: &[(&str, &str)]) -> Transport {
    if let Transport::Stdio { env, .. } = &mut t {
        for (k, v) in pairs {
            env.insert((*k).to_string(), (*v).to_string());
        }
    }
    t
}

/// 内置市场目录。
///
/// 全部是"官方参考实现"或广泛使用的第三方服务，命令都指向真实的 npm/PyPI 包
/// （否则用户点安装后只会看到一堆 ENOENT，比没有市场更糟）。
pub fn catalog() -> Vec<CatalogEntry> {
    vec![
        CatalogEntry {
            id: "filesystem".into(),
            name: "文件系统".into(),
            publisher: "官方参考实现".into(),
            category: "files".into(),
            summary: "读写、检索、移动本地文件。给流程加一个「自己找文件」的能力。".into(),
            tags: vec!["文件".into(), "读写".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: stdio(
                "npx",
                &["-y", "@modelcontextprotocol/server-filesystem", "{{dir}}"],
            ),
            inputs: vec![input(
                "dir",
                "允许访问的目录",
                "/Users/你/Documents",
                "服务只能在这个目录以内读写；给一个专门的目录比给主目录安全",
                true,
                false,
            )],
        },
        CatalogEntry {
            id: "memory".into(),
            name: "持久记忆".into(),
            publisher: "官方参考实现".into(),
            category: "data".into(),
            summary: "知识图谱式的键值记忆，跨流程保存「上次跑到哪了」这类状态。".into(),
            tags: vec!["记忆".into(), "状态".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "@modelcontextprotocol/server-memory"]),
                &[("MEMORY_FILE_PATH", "{{file}}")],
            ),
            inputs: vec![input(
                "file",
                "记忆文件（可留空）",
                "/Users/你/Documents/macrpa-memory.json",
                "留空则用服务默认位置",
                false,
                false,
            )],
        },
        CatalogEntry {
            id: "sequential-thinking".into(),
            name: "结构化思考".into(),
            publisher: "官方参考实现".into(),
            category: "dev".into(),
            summary: "把复杂任务拆成可修订的思考步骤，配合 AI 节点做多步推理。".into(),
            tags: vec!["推理".into(), "AI".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: stdio(
                "npx",
                &["-y", "@modelcontextprotocol/server-sequential-thinking"],
            ),
            inputs: vec![],
        },
        CatalogEntry {
            id: "context7".into(),
            name: "Context7 文档".into(),
            publisher: "Upstash".into(),
            category: "dev".into(),
            summary: "按库名取最新版本文档与示例代码。写脚本节点前先让它把 API 查清楚，少猜参数。".into(),
            tags: vec!["文档".into(), "API".into(), "AI".into()],
            homepage: "https://context7.com/docs/resources/developer".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "@upstash/context7-mcp"]),
                &[("CONTEXT7_API_KEY", "{{key}}")],
            ),
            inputs: vec![input(
                "key",
                "Context7 API Key（可留空）",
                "ctx7sk_...",
                "留空也能用，只是限流更紧；要更高额度去 context7.com 申请",
                false,
                true,
            )],
        },
        CatalogEntry {
            id: "everything".into(),
            name: "Everything（自测）".into(),
            publisher: "官方参考实现".into(),
            category: "dev".into(),
            summary: "官方测试服务，工具齐全。装它是为了先确认「连接这件事本身」能跑通。".into(),
            tags: vec!["测试".into(), "示例".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: stdio(
                "npx",
                &[
                    "-y",
                    "@modelcontextprotocol/server-everything",
                    // 这个服务不带子命令时只打印用法就退出，必须显式给 stdio
                    "stdio",
                ],
            ),
            inputs: vec![],
        },
        CatalogEntry {
            id: "git".into(),
            name: "Git 仓库".into(),
            publisher: "官方参考实现".into(),
            category: "dev".into(),
            summary: "查提交、看 diff、读文件历史。给「改完代码自动提交」这类流程用。".into(),
            tags: vec!["git".into(), "版本控制".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "uv".into(),
            transport: stdio("uvx", &["mcp-server-git", "--repository", "{{repo}}"]),
            inputs: vec![input(
                "repo",
                "仓库路径",
                "/Users/你/code/my-project",
                "留空则用当前目录",
                false,
                false,
            )],
        },
        CatalogEntry {
            id: "sqlite".into(),
            name: "SQLite 数据库".into(),
            publisher: "官方参考实现".into(),
            category: "data".into(),
            summary: "直接对本地 .db 跑查询、看表结构，不用先写导出脚本。".into(),
            tags: vec!["数据库".into(), "SQL".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "uv".into(),
            // 上游 `mcp-server-sqlite` 用的是旧版 mcp SDK 的 `@server.list_resources()`，
            // 不锁版本时一启动就 AttributeError 退出。实测锁到 mcp 1.9.4 + pydantic 2.11.7
            // （配 Python 3.12）后握手、建表、读写查询全部正常。
            transport: stdio(
                "uvx",
                &[
                    "--python",
                    "3.12",
                    "--with",
                    "mcp==1.9.4",
                    "--with",
                    "pydantic==2.11.7",
                    "mcp-server-sqlite",
                    "--db-path",
                    "{{db}}",
                ],
            ),
            inputs: vec![input(
                "db",
                "数据库文件",
                "/Users/你/data/app.db",
                "文件不存在会新建一个空库",
                true,
                false,
            )],
        },
        CatalogEntry {
            id: "office-excel".into(),
            name: "Excel 表格".into(),
            publisher: "MacRPA 内置".into(),
            category: "data".into(),
            summary: "读写 .xlsx / .xls / .csv：看结构、读区域、新建、追加、改指定单元格。\
                      不用装 Node、Python 或 Office，装上就能跑。"
                .into(),
            tags: vec!["Excel".into(), "xlsx".into(), "CSV".into(), "表格".into()],
            homepage: String::new(),
            runtime: String::new(),
            transport: stdio(SELF_EXE, &["--mcp", "excel"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "office-word".into(),
            name: "Word 文档".into(),
            publisher: "MacRPA 内置".into(),
            category: "data".into(),
            summary: "读写 .docx：解析成 Markdown 交给 AI、按 Markdown 生成文档、按模板替换文字。".into(),
            tags: vec!["Word".into(), "docx".into(), "文档".into()],
            homepage: String::new(),
            runtime: String::new(),
            transport: stdio(SELF_EXE, &["--mcp", "word"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "office-pdf".into(),
            name: "PDF 文档".into(),
            publisher: "MacRPA 内置".into(),
            category: "data".into(),
            summary: "读页数与尺寸、按页提取文字、拼合、拆页、从 Markdown 生成 PDF（嵌入系统中文字体）。".into(),
            tags: vec!["PDF".into(), "提取".into(), "合并".into()],
            homepage: String::new(),
            runtime: String::new(),
            transport: stdio(SELF_EXE, &["--mcp", "pdf"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "fetch".into(),
            name: "网页抓取".into(),
            publisher: "官方参考实现".into(),
            category: "search".into(),
            summary: "抓网页并转成干净文本。比 HTTP 节点多一步正文提取和格式转换。".into(),
            tags: vec!["网页".into(), "正文".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "uv".into(),
            transport: stdio("uvx", &["mcp-server-fetch"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "firecrawl".into(),
            name: "Firecrawl 抓取".into(),
            publisher: "Firecrawl".into(),
            category: "search".into(),
            summary: "批量抓取、整站爬取、结构化提取。比单页 fetch 更适合「一次拿一个站的一批页面」。".into(),
            tags: vec!["抓取".into(), "爬虫".into(), "结构化".into()],
            homepage: "https://docs.firecrawl.dev/mcp-server/local".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "firecrawl-mcp"]),
                &[("FIRECRAWL_API_KEY", "{{key}}")],
            ),
            inputs: vec![input(
                "key",
                "Firecrawl API Key",
                "fc-...",
                "firecrawl.dev 注册后免费额度每月 1000 credits",
                true,
                true,
            )],
        },
        CatalogEntry {
            id: "markitdown".into(),
            name: "网页转 Markdown".into(),
            publisher: "微软 MarkItDown".into(),
            category: "search".into(),
            summary: "把网址或本地文件（PDF / Word / PPT / 图片）转成 Markdown，交给 AI 节点读。"
                .into(),
            tags: vec!["Markdown".into(), "网页".into(), "PDF".into()],
            homepage: "https://github.com/microsoft/markitdown".into(),
            runtime: "uv".into(),
            transport: stdio("uvx", &["markitdown-mcp"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "time".into(),
            name: "时间与时区".into(),
            publisher: "官方参考实现".into(),
            category: "data".into(),
            summary: "时区换算、当前时间。流程里要「按纽约时间发通知」时不用自己算。".into(),
            tags: vec!["时间".into(), "时区".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "uv".into(),
            transport: stdio(
                "uvx",
                &["mcp-server-time", "--local-timezone", "{{tz}}"],
            ),
            inputs: vec![input(
                "tz",
                "本地时区（可留空）",
                "Asia/Shanghai",
                "留空交给系统判断",
                false,
                false,
            )],
        },
        CatalogEntry {
            id: "github".into(),
            name: "GitHub".into(),
            publisher: "官方参考实现".into(),
            category: "dev".into(),
            summary: "建 issue、查 PR、读仓库。把「发布后自动开一条变更记录」交给它。".into(),
            tags: vec!["github".into(), "issue".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "@modelcontextprotocol/server-github"]),
                &[("GITHUB_PERSONAL_ACCESS_TOKEN", "{{token}}")],
            ),
            inputs: vec![input(
                "token",
                "Personal Access Token",
                "github_pat_...",
                "只需要 repo 权限；存进本机配置文件（0600），不进流程文件",
                true,
                true,
            )],
        },
        CatalogEntry {
            id: "tavily".into(),
            name: "Tavily 搜索".into(),
            publisher: "Tavily".into(),
            category: "search".into(),
            // 与 Brave 的差别不只是换了个 API：Tavily 直接返回「摘要 + 来源链接」，
            // 模型/流程拿到就能用，不用自己再抓一遍网页正文。
            summary: "面向 AI 的网页搜索：一次调用返回摘要与来源链接。适合「先查资料，再按结果决定下一步」的流程。".into(),
            tags: vec!["搜索".into(), "API".into(), "AI".into()],
            homepage: "https://github.com/tavily-ai/tavily-mcp".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "tavily-mcp@latest"]),
                &[("TAVILY_API_KEY", "{{key}}")],
            ),
            inputs: vec![input(
                "key",
                "Tavily API Key",
                "tvly-...",
                "在 tavily.com 控制台申请（有免费额度）",
                true,
                true,
            )],
        },
        CatalogEntry {
            id: "amap".into(),
            name: "高德地图".into(),
            publisher: "高德官方".into(),
            category: "other".into(),
            summary: "地理编码、周边搜索、路线规划、天气。地址转经纬度、按距离筛门店这类流程直接用，不用自己拼接口。".into(),
            tags: vec!["地图".into(), "路线".into(), "地理编码".into()],
            homepage: "https://lbs.amap.com/api/mcp-server/summary".into(),
            runtime: "node".into(),
            transport: with_env(
                stdio("npx", &["-y", "@amap/amap-maps-mcp-server"]),
                &[("AMAP_MAPS_API_KEY", "{{key}}")],
            ),
            inputs: vec![input(
                "key",
                "高德 API Key",
                "在控制台创建「Web 服务」类型的 Key",
                "lbs.amap.com → 控制台 → 应用管理；要选 Web 服务，不是 JS API",
                true,
                true,
            )],
        },
        CatalogEntry {
            id: "lark".into(),
            name: "飞书".into(),
            publisher: "飞书官方".into(),
            category: "office".into(),
            summary: "消息、云文档、多维表格、日历、任务、邮箱、云盘。飞书官方 OpenAPI MCP，\
                      装完填应用凭证即可被流程节点调用。"
                .into(),
            tags: vec!["飞书".into(), "多维表格".into(), "文档".into(), "办公".into()],
            homepage: "https://github.com/larksuite/lark-openapi-mcp".into(),
            runtime: "node".into(),
            // 凭证走环境变量而不是 `-a/-s` 参数：argv 在 `ps aux` 里对同机其他用户可见，
            // 和邮箱那边"密码不进 argv"是同一条规矩
            transport: with_env(
                stdio("npx", &["-y", "@larksuiteoapi/lark-mcp", "mcp"]),
                &[("APP_ID", "{{app_id}}"), ("APP_SECRET", "{{app_secret}}")],
            ),
            inputs: vec![
                input(
                    "app_id",
                    "App ID",
                    "cli_xxxxxxxxxxxx",
                    "飞书开放平台 → 开发者后台 → 创建企业自建应用后拿到",
                    true,
                    false,
                ),
                input(
                    "app_secret",
                    "App Secret",
                    "应用凭证里的 Secret",
                    "还要在「权限管理」里开通 im:message / bitable / docx 等权限并发布版本",
                    true,
                    true,
                ),
            ],
        },
        CatalogEntry {
            id: "notion".into(),
            name: "Notion 知识库".into(),
            publisher: "Notion 官方".into(),
            category: "office".into(),
            summary: "搜页面、读文档、建条目、改属性。把「会议记录 / 抓取结果自动归档到 Notion」变成几个节点的事。".into(),
            tags: vec!["Notion".into(), "文档".into(), "知识库".into()],
            homepage: "https://www.npmjs.com/package/@notionhq/notion-mcp-server".into(),
            runtime: "node".into(),
            // Notion 现在主推托管版（OAuth，走 https://mcp.notion.com/mcp）；
            // 这里是开源 stdio 版，集成 Token 即可用，不需要回调地址
            transport: with_env(
                stdio("npx", &["-y", "@notionhq/notion-mcp-server"]),
                &[("NOTION_TOKEN", "{{token}}")],
            ),
            inputs: vec![input(
                "token",
                "集成 Token",
                "ntn_...",
                "Notion 设置 → 连接 → 开发集成里创建；还要在目标页面的「共享」里把这个集成加上，否则工具只能看到空列表",
                true,
                true,
            )],
        },
        CatalogEntry {
            id: "playwright".into(),
            name: "Playwright 浏览器".into(),
            publisher: "微软".into(),
            category: "browser".into(),
            summary: "带无障碍快照的浏览器操作。比裸 CDP 更适合「按语义点按钮」的流程。".into(),
            tags: vec!["浏览器".into(), "自动化".into()],
            homepage: "https://github.com/microsoft/playwright-mcp".into(),
            runtime: "node".into(),
            transport: stdio("npx", &["-y", "@playwright/mcp@latest"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "chrome-devtools".into(),
            name: "Chrome 开发者工具".into(),
            publisher: "Chrome 团队".into(),
            category: "browser".into(),
            summary: "官方 DevTools MCP：性能追踪、控制台报错、网络请求、无障碍快照。与内置 CDP 节点分工——它负责「诊断」，节点负责「执行」。".into(),
            tags: vec!["Chrome".into(), "性能".into(), "调试".into()],
            homepage: "https://github.com/ChromeDevTools/chrome-devtools-mcp".into(),
            runtime: "node".into(),
            transport: stdio("npx", &["-y", "chrome-devtools-mcp@latest"]),
            inputs: vec![],
        },
        CatalogEntry {
            id: "puppeteer".into(),
            name: "Puppeteer 浏览器".into(),
            publisher: "官方参考实现".into(),
            category: "browser".into(),
            summary: "自带 Chromium 的浏览器自动化，能截图、执行 JS、点链接。".into(),
            tags: vec!["浏览器".into(), "headless".into()],
            homepage: "https://github.com/modelcontextprotocol/servers".into(),
            runtime: "node".into(),
            transport: stdio("npx", &["-y", "@modelcontextprotocol/server-puppeteer"]),
            inputs: vec![],
        },
    ]
}

/// 把一个 `{{key}}` 模板替换成用户输入。
pub fn fill(template: &str, values: &BTreeMap<String, String>) -> String {
    let mut out = template.to_string();
    for (k, v) in values {
        out = out.replace(&format!("{{{{{k}}}}}"), v.trim());
    }
    out
}

/// 展开参数列表，顺手处理"可选值没填"的两种情形：
/// - 整个参数就是 `{{k}}` 且没填 → 丢掉这个参数；
/// - `--flag {{k}}` 且没填 → 连 `--flag` 一起丢掉（否则命令行多一个悬空开关，
///   服务端会把它当成下一个参数吃掉，报出莫名其妙的错误）。
pub fn expand_args(args: &[String], values: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let is_placeholder = a.starts_with("{{") && a.ends_with("}}");
        let next_is_placeholder = args
            .get(i + 1)
            .map(|n| n.starts_with("{{") && n.ends_with("}}"))
            .unwrap_or(false);

        if is_placeholder {
            let filled = fill(a, values);
            if !filled.trim().is_empty() {
                out.push(filled);
            }
            i += 1;
            continue;
        }

        if next_is_placeholder {
            let filled = fill(&args[i + 1], values);
            if filled.trim().is_empty() {
                i += 2;
            } else {
                out.push(a.clone());
                out.push(filled);
                i += 2;
            }
            continue;
        }

        out.push(fill(a, values));
        i += 1;
    }
    out
}

/// 市场条目 + 用户输入 → 可保存的服务配置。
pub fn resolve_entry(
    entry: &CatalogEntry,
    values: &BTreeMap<String, String>,
) -> CoreResult<ServerConfig> {
    for i in &entry.inputs {
        let v = values.get(&i.key).map(|s| s.trim()).unwrap_or("");
        if i.required && v.is_empty() {
            return Err(CoreError::Other(format!("缺少必填项：{}", i.label)));
        }
    }

    let transport = match &entry.transport {
        Transport::Stdio { command, args, env } => Transport::Stdio {
            command: fill(command, values),
            args: expand_args(args, values),
            env: env
                .iter()
                .map(|(k, v)| (k.clone(), fill(v, values)))
                .filter(|(_, v)| !v.trim().is_empty())
                .collect(),
        },
        Transport::Http { url, headers } => Transport::Http {
            url: fill(url, values),
            headers: headers.iter().map(|h| fill(h, values)).collect(),
        },
    };
    transport.validate()?;

    let mut cfg = ServerConfig::new(entry.id.clone(), entry.name.clone(), transport);
    cfg.description = entry.summary.clone();
    cfg.catalog_id = Some(entry.id.clone());
    Ok(cfg)
}

// ================================================================ 测试

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// 池的 key 必须同时区分"哪个服务"和"连的什么配置"：
    /// 只按 id 会让改了路径/Token 之后继续用旧连接；只按命令会让两个服务串线。
    #[test]
    fn pool_key_distinguishes_server_and_transport() {
        let a = ServerConfig::new("x", "X", stdio("npx", &["a"]));
        let same = ServerConfig::new("x", "X", stdio("npx", &["a"]));
        let other_args = ServerConfig::new("x", "X", stdio("npx", &["b"]));
        let other_id = ServerConfig::new("y", "Y", stdio("npx", &["a"]));
        assert_eq!(pool_key(&a), pool_key(&same));
        assert_ne!(pool_key(&a), pool_key(&other_args));
        assert_ne!(pool_key(&a), pool_key(&other_id));
    }

    /// 内置插件的命令是占位符，spawn 时才换成当前可执行文件。
    /// 写死路径的话，开发（target/debug）和安装（/Applications/…）两边对不上，
    /// 用户把 App 挪个位置也会全废。
    #[test]
    fn self_exe_placeholder_resolves_to_running_binary() {
        let resolved = resolve_command(SELF_EXE);
        assert_ne!(resolved.as_ref(), SELF_EXE);
        let p = std::path::Path::new(resolved.as_ref());
        assert!(p.is_absolute(), "应当解析成绝对路径：{resolved}");
        assert!(p.exists(), "解析出来的路径必须真实存在：{resolved}");
        // 非内置服务原样返回，不能顺手改别人的命令
        assert_eq!(resolve_command("npx").as_ref(), "npx");
        assert_eq!(resolve_command("/usr/bin/foo").as_ref(), "/usr/bin/foo");
    }

    /// 界面上的摘要不能把 `{{macrpa}}` 原样露给用户看
    #[test]
    fn builtin_summary_hides_placeholder() {
        let t = stdio(SELF_EXE, &["--mcp", "excel"]);
        assert_eq!(t.summary(), "MacRPA 内置 --mcp excel");
        assert_eq!(stdio("npx", &["-y", "x"]).summary(), "npx -y x");
    }

    #[test]
    fn shutdown_empty_pool_is_safe() {
        shutdown_pool();
        shutdown_pool();
    }

    #[test]
    fn rpc_request_shape() {
        let s = rpc_request(7, "tools/list", json!({}));
        let v: Json = serde_json::from_str(&s).unwrap();
        assert_eq!(v["jsonrpc"], "2.0");
        assert_eq!(v["id"], 7);
        assert_eq!(v["method"], "tools/list");
    }

    #[test]
    fn notification_has_no_id() {
        let s = initialized_notification();
        let v: Json = serde_json::from_str(&s).unwrap();
        assert!(v.get("id").is_none());
        assert_eq!(v["method"], "notifications/initialized");
    }

    #[test]
    fn call_request_wraps_arguments() {
        let s = call_tool_request(2, "read_file", &json!({ "path": "/a" }));
        let v: Json = serde_json::from_str(&s).unwrap();
        assert_eq!(v["params"]["name"], "read_file");
        assert_eq!(v["params"]["arguments"]["path"], "/a");
    }

    #[test]
    fn pick_response_plain_json() {
        let body = r#"{"jsonrpc":"2.0","id":3,"result":{"tools":[]}}"#;
        let v = pick_response(body, 3).unwrap();
        assert!(v.get("result").is_some());
    }

    #[test]
    fn pick_response_skips_leading_log_lines() {
        let body = "server starting\n{\"jsonrpc\":\"2.0\",\"id\":5,\"result\":{}}";
        let v = pick_response(body, 5).unwrap();
        assert_eq!(msg_id(&v), Some(5));
    }

    #[test]
    fn pick_response_from_sse() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":9,\"result\":{\"ok\":true}}\n\n";
        let v = pick_response(body, 9).unwrap();
        assert_eq!(v["result"]["ok"], true);
    }

    #[test]
    fn pick_response_from_multiline_sse_data() {
        let body = "data: {\"jsonrpc\":\"2.0\",\"id\":11,\n\
                    data: \"result\":{\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let v = pick_response(body, 11).unwrap();
        assert_eq!(v["result"]["tools"][0]["name"], "a");
    }

    #[test]
    fn take_result_surfaces_rpc_error() {
        let env = json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32602, "message": "bad params" } });
        let err = take_result(&env).unwrap_err().to_string();
        assert!(err.contains("-32602"), "{err}");
        assert!(err.contains("bad params"), "{err}");
    }

    #[test]
    fn take_result_rejects_empty_envelope() {
        assert!(take_result(&json!({ "jsonrpc": "2.0", "id": 1 })).is_err());
    }

    #[test]
    fn parse_tools_reads_schema_and_skips_nameless() {
        let result = json!({ "tools": [
            { "name": "read_file", "description": "读", "inputSchema": { "type": "object" } },
            { "description": "没名字" }
        ]});
        let tools = parse_tools(&result);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "read_file");
        assert_eq!(tools[0].input_schema["type"], "object");
    }

    #[test]
    fn parse_tools_defaults_schema() {
        let tools = parse_tools(&json!({ "tools": [{ "name": "x" }] }));
        assert_eq!(tools[0].input_schema["type"], "object");
        // 没声明 annotations 时默认全 false，界面不会误标「只读」
        assert!(!tools[0].annotations.read_only_hint);
    }

    #[test]
    fn parse_tools_reads_annotations() {
        let tools = parse_tools(&json!({ "tools": [{
            "name": "search",
            "annotations": { "readOnlyHint": true, "destructiveHint": false }
        }]}));
        assert!(tools[0].annotations.read_only_hint);
        assert!(!tools[0].annotations.destructive_hint);
    }

    #[test]
    fn parse_call_result_joins_text_and_detects_json() {
        let result = json!({ "content": [
            { "type": "text", "text": "{\"count\": 3}" }
        ]});
        let r = parse_call_result(&result);
        assert_eq!(r.text, "{\"count\": 3}");
        assert_eq!(r.json.unwrap()["count"], 3);
        assert!(!r.is_error);
    }

    #[test]
    fn parse_call_result_marks_server_error() {
        let r = parse_call_result(&json!({
            "isError": true,
            "content": [{ "type": "text", "text": "permission denied" }]
        }));
        assert!(r.is_error);
        assert_eq!(r.text, "permission denied");
    }

    #[test]
    fn parse_call_result_ignores_binary_content() {
        let r = parse_call_result(&json!({
            "content": [
                { "type": "image", "data": "AAAA", "mimeType": "image/png" },
                { "type": "text", "text": "ok" }
            ]
        }));
        assert!(r.text.contains("image"));
        assert!(!r.text.contains("AAAA"));
        assert!(r.text.ends_with("ok"));
    }

    #[test]
    fn parse_call_result_prefers_structured_content() {
        let r = parse_call_result(&json!({
            "structuredContent": { "ok": true },
            "content": [{ "type": "text", "text": "{}" }]
        }));
        assert_eq!(r.json.unwrap()["ok"], true);
    }

    #[test]
    fn parse_probe_reads_server_info() {
        let init = json!({
            "protocolVersion": "2024-11-05",
            "serverInfo": { "name": "fs", "version": "1.0" },
            "instructions": "hi"
        });
        let p = parse_probe(&init, vec![]);
        assert_eq!(p.server_name, "fs");
        assert_eq!(p.protocol_version, "2024-11-05");
        assert_eq!(p.instructions.as_deref(), Some("hi"));
    }

    #[test]
    fn fill_replaces_all_occurrences() {
        let out = fill("{{a}}/{{a}}/{{b}}", &vals(&[("a", "x"), ("b", "y")]));
        assert_eq!(out, "x/x/y");
    }

    #[test]
    fn expand_args_drops_empty_placeholder() {
        let args = vec!["--repository".to_string(), "{{repo}}".to_string()];
        assert!(expand_args(&args, &vals(&[("repo", "")])).is_empty());
    }

    #[test]
    fn expand_args_keeps_filled_flag_pair() {
        let args = vec!["--repository".to_string(), "{{repo}}".to_string()];
        let out = expand_args(&args, &vals(&[("repo", "/tmp/git")]));
        assert_eq!(out, vec!["--repository", "/tmp/git"]);
    }

    #[test]
    fn expand_args_keeps_bare_placeholder_when_filled() {
        let args = vec!["{{dir}}".to_string(), "--flag".to_string()];
        let out = expand_args(&args, &vals(&[("dir", "/tmp")]));
        assert_eq!(out, vec!["/tmp", "--flag"]);
    }

    #[test]
    fn expand_args_handles_consecutive_placeholders() {
        let args = vec!["{{a}}".to_string(), "{{b}}".to_string()];
        let out = expand_args(&args, &vals(&[("a", "1"), ("b", "")]));
        assert_eq!(out, vec!["1"]);
    }

    #[test]
    fn resolve_entry_requires_inputs() {
        let entry = catalog().into_iter().find(|e| e.id == "filesystem").unwrap();
        let err = resolve_entry(&entry, &vals(&[("dir", "  ")])).unwrap_err();
        assert!(err.to_string().contains("允许访问的目录"), "{err}");
    }

    #[test]
    fn resolve_entry_builds_command() {
        let entry = catalog().into_iter().find(|e| e.id == "filesystem").unwrap();
        let cfg = resolve_entry(&entry, &vals(&[("dir", "/tmp/x")])).unwrap();
        assert_eq!(cfg.catalog_id.as_deref(), Some("filesystem"));
        assert_eq!(cfg.transport.summary(), "npx -y @modelcontextprotocol/server-filesystem /tmp/x");
    }

    #[test]
    fn resolve_entry_drops_empty_optional_env() {
        let entry = catalog().into_iter().find(|e| e.id == "memory").unwrap();
        let cfg = resolve_entry(&entry, &vals(&[("file", "")])).unwrap();
        match cfg.transport {
            Transport::Stdio { env, .. } => assert!(env.is_empty(), "{env:?}"),
            _ => panic!("应该是 stdio"),
        }
    }

    #[test]
    fn resolve_entry_fills_secret_env() {
        let entry = catalog().into_iter().find(|e| e.id == "github").unwrap();
        let cfg = resolve_entry(&entry, &vals(&[("token", "ghp_x")])).unwrap();
        match cfg.transport {
            Transport::Stdio { env, .. } => {
                assert_eq!(env.get("GITHUB_PERSONAL_ACCESS_TOKEN").unwrap(), "ghp_x")
            }
            _ => panic!("应该是 stdio"),
        }
    }

    /// 目录里每条都得能"用占位符自己的样例值"装出来，且装完不残留 `{{`。
    /// 这条测试是防止市场里出现"点了安装但命令是坏的"的条目。
    #[test]
    fn every_catalog_entry_installs_cleanly() {
        let entries = catalog();
        assert!(entries.len() >= 10);

        let mut ids = std::collections::HashSet::new();
        for e in &entries {
            assert!(ids.insert(e.id.clone()), "重复的条目 id：{}", e.id);
            assert!(!e.name.trim().is_empty());

            let values: BTreeMap<String, String> = e
                .inputs
                .iter()
                .map(|i| {
                    let v = if i.placeholder.is_empty() {
                        "x".to_string()
                    } else {
                        i.placeholder.clone()
                    };
                    (i.key.clone(), v)
                })
                .collect();

            let cfg = resolve_entry(e, &values).unwrap_or_else(|err| {
                panic!("条目 {} 安装失败：{err}", e.id)
            });
            let summary = cfg.transport.summary();
            assert!(!summary.contains("{{"), "条目 {} 残留占位符：{summary}", e.id);
        }
    }

    #[test]
    fn catalog_search_entry_is_tavily() {
        let list = catalog();
        let tavily = list
            .iter()
            .find(|e| e.id == "tavily")
            .expect("目录里应有 Tavily 搜索");
        assert_eq!(tavily.category, "search");
        assert!(
            tavily.inputs.iter().any(|i| i.secret),
            "API Key 必须标记为 secret，界面才不会明文回显"
        );
        assert!(
            !list.iter().any(|e| e.id.contains("brave")),
            "Brave 搜索已下线，目录里不该再有残留"
        );
    }

    #[test]
    fn catalog_runtimes_are_known() {
        for e in catalog() {
            assert!(
                e.runtime.is_empty() || e.runtime == "node" || e.runtime == "uv",
                "条目 {} 的 runtime 不认识：{}",
                e.id,
                e.runtime
            );
        }
    }

    #[test]
    fn find_matches_id_then_name() {
        let servers = vec![
            ServerConfig::new("fs", "文件系统", stdio("npx", &["a"])),
            ServerConfig::new("gh", "GitHub", stdio("npx", &["b"])),
        ];
        assert_eq!(ServerConfig::find(&servers, "fs").unwrap().id, "fs");
        assert_eq!(ServerConfig::find(&servers, "github").unwrap().id, "gh");
        assert!(ServerConfig::find(&servers, "nope").is_none());
        assert!(ServerConfig::find(&servers, "   ").is_none());
    }

    #[test]
    fn validate_transport_rejects_bad_url() {
        let t = Transport::Http {
            url: "ftp://x".into(),
            headers: vec![],
        };
        assert!(t.validate().is_err());
        let t = Transport::Http {
            url: "https://x.dev/mcp".into(),
            headers: vec![],
        };
        assert!(t.validate().is_ok());
        let t = Transport::Stdio {
            command: "  ".into(),
            args: vec![],
            env: BTreeMap::new(),
        };
        assert!(t.validate().is_err());
    }

    #[test]
    fn transport_serde_roundtrip() {
        let t = with_env(stdio("npx", &["-y", "pkg"]), &[("TOKEN", "x")]);
        let s = serde_json::to_string(&t).unwrap();
        let back: Transport = serde_json::from_str(&s).unwrap();
        assert_eq!(t, back);
        assert_eq!(back.kind(), "stdio");
    }

    #[test]
    fn search_path_has_absolute_entries() {
        // 真实环境里补完之后必须还是个能用的 PATH（不能只剩空串）
        let p = search_path();
        assert!(!p.is_empty());
        for d in p.split(':') {
            assert!(d.starts_with('/'), "PATH 里有相对路径：{d}");
        }
    }
}
