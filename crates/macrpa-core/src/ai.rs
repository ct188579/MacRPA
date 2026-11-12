//! AI 节点：调 OpenAI 兼容的 `/chat/completions`。
//!
//! 三个刻意的取舍：
//!
//! 1. **不内置厂商 SDK、不锁厂商。** 只依赖 OpenAI 的接口形状——
//!    国内的通义、Kimi、DeepSeek、智谱，海外的 OpenAI、Groq、OpenRouter，
//!    甚至本地跑的 Ollama / vLLM，都提供兼容端点。用户改 base_url 就能换，
//!    不需要我们适配 N 家 SDK，也不会因为某家涨价就把用户锁死。
//!
//! 2. **API Key 不进流程文件。** 流程 JSON 会被分享、导出、进版本库，
//!    Key 一旦写进去就等于泄露。Key 只存在本机设置（或环境变量），
//!    流程里只留 prompt。
//!
//! 3. **请求体自己拼 JSON，不用宏。** 字段少、要能单测、要能精确控制
//!    `response_format`，手拼比引 serde 派生结构更直接。

use serde_json::{json, Value as Json};

use crate::error::{CoreError, CoreResult};
use crate::http;
use crate::value::Value;

/// 默认端点。留 `v1` 而不带 `/chat/completions`，方便用户只改主机。
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
/// 默认模型：便宜、够快，适合"从一段文本里抽字段"这类 RPA 常见任务。
pub const DEFAULT_MODEL: &str = "gpt-4o-mini";
/// 默认超时。LLM 排队 + 生成长文本，30 秒经常不够。
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// 输出被截断且正文为空时的错误原文。
///
/// 单列成常量是因为调用方要靠它判断"再给一次更大的预算还有救"——
/// 免费端点和推理模型偶尔会把整份预算花在思考上，正文什么都不剩。
pub const ERR_TRUNCATED: &str = "AI 输出被 max_tokens 截断，返回内容为空";

/// 这次失败是不是"预算不够用光了"，值得翻倍重试。
pub fn is_truncated(err: &CoreError) -> bool {
    matches!(err, CoreError::Other(m) if m == ERR_TRUNCATED)
}

/// 硅基流动上"出 JSON 快"的兜底模型。
///
/// 生成流程是**结构化输出**任务：模型只要吐一份一千多字的 JSON，
/// 不需要推理。用推理模型（GLM-Z1 / DeepSeek-R1 这类）实测：
/// 同一份提示词 54.6 秒，其中 6208 字符是 `reasoning_content`，
/// 真正的 JSON 只有 737 字符；更糟的是耗时极不稳定，同一份提示词
/// 另一轮直接超过 180 秒。换成这个模型是 4–9 秒，差别不是"快一点"。
///
/// 为什么是 14B 而不是 7B：三条真实需求各跑两轮，7B 在"百度翻译 + 写 txt"
/// 那条上重复输出到 19K 字符被截断（91.9 秒，JSON 坏掉）；14B 六次全对。
/// 同门的 GLM-4-9B 更快，但有一次把 `flow` 写成了字符串。
pub const FAST_FLOW_MODEL_SILICONFLOW: &str = "Qwen/Qwen2.5-14B-Instruct";

/// 这个模型名看起来是不是"先想一大段再回答"的推理模型。
///
/// 靠名字判断不优雅，但 OpenAI 兼容端点不提供这个信息（`/models` 只给 id）。
/// 下面几类是各家公开的命名约定，拆成 token 后精确匹配，
/// 避免 `-r1` 命中 `gpt-4o-mini` 这类误伤。判错的代价只是
/// "白换了一次模型"或"没换、继续慢"，不会让请求失败。
pub fn is_reasoning_model(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .any(|t| {
            matches!(
                t,
                // DeepSeek-R1 / 各家 R1 蒸馏版
                "r1" | "qwq" | "reasoner" | "reasoning" | "thinking" | "think"
                    // 智谱 GLM-Z1
                    | "z1"
                    // OpenAI o 系列
                    | "o1" | "o3" | "o4"
            ) || t.starts_with("r1")
        })
}

/// 生成流程时该不该换一个"不思考"的模型。
///
/// 只在**已知端点有更快的等价模型**时才换：硅基流动的 Key 通用全站模型，
/// 换成 `Qwen2.5-7B-Instruct` 不需要用户再配一次。其它端点（OpenAI、
/// 自建 vLLM、Ollama）没有这个保证，乱填一个模型名只会让请求 404，
/// 所以宁可慢也不猜。
pub fn flow_model_override(base_url: &str, model: &str) -> Option<&'static str> {
    if !is_reasoning_model(model) {
        return None;
    }
    let host = base_url.to_ascii_lowercase();
    if host.contains("siliconflow") {
        return Some(FAST_FLOW_MODEL_SILICONFLOW);
    }
    None
}

/// 调用配置。来自「设置 → AI」，或环境变量兜底。
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub timeout_secs: u64,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            base_url: std::env::var("MACRPA_AI_BASE_URL")
                .or_else(|_| std::env::var("OPENAI_BASE_URL"))
                .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string()),
            model: std::env::var("MACRPA_AI_MODEL")
                .or_else(|_| std::env::var("OPENAI_MODEL"))
                .unwrap_or_else(|_| DEFAULT_MODEL.to_string()),
            // 环境变量只作兜底：用户可能已经在 shell 里配过，没必要再填一遍
            api_key: std::env::var("MACRPA_AI_KEY")
                .or_else(|_| std::env::var("OPENAI_API_KEY"))
                .ok()
                .filter(|s| !s.trim().is_empty()),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

impl AiConfig {
    /// 只改端口/主机时用户常写成 `http://localhost:11434`，这里补成可用的端点。
    pub fn endpoint(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        let base = if base.is_empty() { DEFAULT_BASE_URL } else { base };
        if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        }
    }

    pub fn require_key(&self) -> CoreResult<&str> {
        match self.api_key.as_deref().map(str::trim) {
            Some(k) if !k.is_empty() => Ok(k),
            // 报错要直接给下一步动作，而不是只说"缺少配置"
            _ => Err(CoreError::Other(
                "未配置 AI API Key：打开「设置 → AI」填写，或设置环境变量 OPENAI_API_KEY"
                    .into(),
            )),
        }
    }
}

/// 一次调用的入参。
pub struct ChatRequest<'a> {
    pub system: Option<&'a str>,
    pub user: &'a str,
    /// 多轮历史（role, content），role 为 "user" / "assistant"。
    /// 小助手对话用；单次调用（AI 节点、连通性测试）留空。
    pub history: Vec<(String, String)>,
    /// 要求模型只输出 JSON 对象（OpenAI 兼容端点多数支持 `json_object`）
    pub json_mode: bool,
    pub model: Option<&'a str>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    /// 随本轮消息一起发的图片（`data:image/png;base64,...`）。
    /// 只挂在**当前这条** user 消息上：历史轮里的图片不重传，省 token。
    pub images: Vec<String>,
    /// 节点里填的自定义参数（已解析成 JSON 对象），会被深合并进请求体。
    /// 各家厂商的可选字段（seed / top_p / thinking / watermark…）靠它透传。
    pub extra: Option<Json>,
}

#[derive(Debug, Clone, Default)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Debug, Clone)]
pub struct AiReply {
    pub text: String,
    pub model: String,
    pub usage: Usage,
}

/// 拼请求体。纯函数，可单测。
pub fn build_payload(cfg: &AiConfig, req: &ChatRequest) -> Json {
    let mut messages: Vec<Json> = Vec::new();
    if let Some(sys) = req.system.map(str::trim).filter(|s| !s.is_empty()) {
        messages.push(json!({ "role": "system", "content": sys }));
    }
    // 历史：只收 user / assistant 两种角色，别的（脏数据）直接丢
    for (role, content) in &req.history {
        let role = match role.as_str() {
            "user" | "assistant" => role.as_str(),
            _ => continue,
        };
        if content.trim().is_empty() {
            continue;
        }
        messages.push(json!({ "role": role, "content": content }));
    }
    // 有图片就换成 OpenAI 兼容的多模态格式：content 从字符串变成
    // [{type:"text"},{type:"image_url"}] 数组。不能只是把 base64 拼进文本——
    // 那样模型收不到图像，只会看到一长串乱码。
    if req.images.is_empty() {
        messages.push(json!({ "role": "user", "content": req.user }));
    } else {
        let text = if req.user.trim().is_empty() {
            "请看这张图。"
        } else {
            req.user
        };
        let mut parts = vec![json!({ "type": "text", "text": text })];
        for url in &req.images {
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": url }
            }));
        }
        messages.push(json!({ "role": "user", "content": parts }));
    }

    let mut body = json!({
        "model": req.model.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&cfg.model),
        "messages": messages,
        "temperature": req.temperature.unwrap_or(0.2),
    });

    if let Some(mt) = req.max_tokens.filter(|n| *n > 0) {
        body["max_tokens"] = json!(mt);
    }
    if req.json_mode {
        // 只给 "json_object"：更细的 json_schema 各家支持程度不一，
        // 而 RPA 场景要的是"能解析"，字段对不对得上由提示词负责。
        body["response_format"] = json!({ "type": "json_object" });
    }
    apply_extra(&mut body, req.extra.as_ref());
    body
}

/// 把节点里的自定义参数深合并进请求体。
///
/// 只处理对象：数组/标量直接覆盖，嵌套对象逐层合并，这样
/// `{"response_format":{"type":"json_object"}}` 这类写法不会把整个字段冲掉。
fn apply_extra(body: &mut Json, extra: Option<&Json>) {
    if let Some(e) = extra {
        merge_json(body, e);
    }
}

fn merge_json(dst: &mut Json, src: &Json) {
    let (Some(d), Some(s)) = (dst.as_object_mut(), src.as_object()) else {
        *dst = src.clone();
        return;
    };
    for (k, v) in s {
        match d.get_mut(k) {
            Some(slot) if slot.is_object() && v.is_object() => merge_json(slot, v),
            _ => {
                d.insert(k.clone(), v.clone());
            }
        }
    }
}

/// 解析响应体。纯函数，可单测。
///
/// 错误优先从 `error.message` 取——各家兼容端点的报错都塞在这个位置，
/// 直接把整段 JSON 抛给用户，他得自己找哪一行才是原因。
pub fn parse_reply(raw: &str) -> CoreResult<AiReply> {
    let v: Json = serde_json::from_str(raw)
        .map_err(|e| CoreError::Other(format!("AI 返回的不是 JSON（{e}）：{}", preview(raw))))?;

    if let Some(msg) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(CoreError::Other(format!("AI 接口报错：{msg}")));
    }

    let choice = v
        .get("choices")
        .and_then(|c| c.get(0))
        .ok_or_else(|| CoreError::Other(format!("AI 响应里没有 choices：{}", preview(raw))))?;

    // 有些端点（推理模型）把正文放 content，另一些会返回 content: null + reasoning
    let text = choice
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();

    if text.trim().is_empty() {
        let reason = choice.get("finish_reason").and_then(|f| f.as_str()).unwrap_or("");
        return Err(CoreError::Other(if reason == "length" {
            ERR_TRUNCATED.to_string()
        } else {
            format!("AI 返回了空内容（finish_reason={reason}）")
        }));
    }

    let usage = Usage {
        prompt_tokens: v
            .pointer("/usage/prompt_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
        completion_tokens: v
            .pointer("/usage/completion_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
    };

    Ok(AiReply {
        text,
        model: v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string(),
        usage,
    })
}

fn preview(raw: &str) -> String {
    raw.chars().take(180).collect()
}

// ---------------------------------------------------------------- 工具调用（Agent）

/// 暴露给模型的一个函数（OpenAI `tools[].function`）。
///
/// `name` 必须是 `[a-zA-Z0-9_-]`，MCP 的 `server.tool` 组合要先去 `agent::sanitize`，
/// 再由 `agent::ToolRef` 记住映射回真实服务与工具名。
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Json,
}

/// 模型要求调用的一次工具。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// 原始参数文本。模型偶尔给非法 JSON，保留原文好报错
    pub arguments: String,
}

#[derive(Debug, Clone)]
pub struct ToolReply {
    /// 没有工具调用时的正文；有工具调用时通常为空
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    /// 原样的 assistant message。回填历史必须按原结构发回（含 tool_calls）
    pub message: Json,
    pub model: String,
    pub usage: Usage,
}

/// 拼带工具的请求体。纯函数，可单测。
pub fn build_tool_payload(
    model: &str,
    messages: &[Json],
    tools: &[ToolSpec],
    temperature: f64,
    max_tokens: Option<u32>,
) -> Json {
    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": temperature,
    });
    if !tools.is_empty() {
        let list: Vec<Json> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }
                })
            })
            .collect();
        body["tools"] = json!(list);
        body["tool_choice"] = json!("auto");
    }
    if let Some(mt) = max_tokens.filter(|n| *n > 0) {
        body["max_tokens"] = json!(mt);
    }
    body
}

/// 解析带工具调用的响应。和 [`parse_reply`] 分开：工具轮次的 `content` 本来就允许为空。
pub fn parse_tool_reply(raw: &str) -> CoreResult<ToolReply> {
    let v: Json = serde_json::from_str(raw)
        .map_err(|e| CoreError::Other(format!("AI 返回的不是 JSON（{e}）：{}", preview(raw))))?;

    if let Some(msg) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(CoreError::Other(format!("AI 接口报错：{msg}")));
    }

    let choice = v
        .get("choices")
        .and_then(|c| c.get(0))
        .ok_or_else(|| CoreError::Other(format!("AI 响应里没有 choices：{}", preview(raw))))?;
    let message = choice
        .get("message")
        .cloned()
        .ok_or_else(|| CoreError::Other(format!("AI 响应里没有 message：{}", preview(raw))))?;

    let content = message
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();

    let mut calls = Vec::new();
    if let Some(arr) = message.get("tool_calls").and_then(Json::as_array) {
        for (i, c) in arr.iter().enumerate() {
            let Some(f) = c.get("function") else { continue };
            let name = f.get("name").and_then(Json::as_str).unwrap_or("");
            if name.trim().is_empty() {
                continue;
            }
            let arguments = match f.get("arguments") {
                Some(a) if a.is_string() => a.as_str().unwrap_or("").to_string(),
                // 少数端点直接给对象
                Some(a) => a.to_string(),
                None => "{}".into(),
            };
            calls.push(ToolCall {
                id: c
                    .get("id")
                    .and_then(Json::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("call_{i}")),
                name: name.to_string(),
                arguments,
            });
        }
    }

    if calls.is_empty() && content.trim().is_empty() {
        let reason = choice.get("finish_reason").and_then(|f| f.as_str()).unwrap_or("");
        return Err(CoreError::Other(if reason == "length" {
            ERR_TRUNCATED.to_string()
        } else {
            format!("AI 返回了空内容（finish_reason={reason}）")
        }));
    }

    let usage = Usage {
        prompt_tokens: v
            .pointer("/usage/prompt_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
        completion_tokens: v
            .pointer("/usage/completion_tokens")
            .and_then(|n| n.as_u64())
            .unwrap_or(0),
    };

    Ok(ToolReply {
        content,
        tool_calls: calls,
        message,
        model: v
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string(),
        usage,
    })
}

/// 发一轮带工具的对话。
///
/// 端点不支持 `tools` 时多数会回 400；这里把原文带上，
/// 让用户能一眼看出"是模型/端点不支持"，而不是以为流程写错了。
pub fn chat_tools(
    cfg: &AiConfig,
    messages: &[Json],
    tools: &[ToolSpec],
    model: Option<&str>,
    temperature: Option<f64>,
    max_tokens: Option<u32>,
) -> CoreResult<ToolReply> {
    let key = cfg.require_key()?;
    let url = cfg.endpoint();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{url}"
        )));
    }
    let m = model
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&cfg.model);
    let payload = build_tool_payload(
        m,
        messages,
        tools,
        temperature.unwrap_or(0.2),
        max_tokens,
    );
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];
    let resp = http::request("POST", &url, Some(&body), &headers, cfg.timeout_secs)?;
    parse_tool_reply(&resp.body)
}

/// 真正发请求。
pub fn chat(cfg: &AiConfig, req: &ChatRequest) -> CoreResult<AiReply> {
    let key = cfg.require_key()?;
    let url = cfg.endpoint();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{url}"
        )));
    }

    let payload = build_payload(cfg, req);
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];

    let resp = http::request("POST", &url, Some(&body), &headers, cfg.timeout_secs)?;
    parse_reply(&resp.body)
}

// ---------------------------------------------------------------- 流式输出

/// 一段流式增量。`reasoning` 是推理模型的思考通道（DeepSeek-R1 / 智谱等
/// 会在 delta 里单独给 `reasoning_content`），`content` 是正文。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamChunk {
    pub reasoning: String,
    pub content: String,
    pub model: String,
}

/// 解析一条 SSE 事件的 data 片段。返回 `None` 表示这条不是增量（心跳 / 空块）。
///
/// 各家兼容端点的流式格式基本一致：`choices[0].delta.{content,reasoning_content}`。
/// 个别端点把增量放在 `choices[0].message.content`（非标准但见过），也一并接。
pub fn parse_stream_event(data: &str) -> Option<StreamChunk> {
    let data = data.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let v: Json = serde_json::from_str(data).ok()?;
    let model = v
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let choice = v.get("choices").and_then(|c| c.get(0));
    let pick = |key: &str| -> String {
        let from_delta = choice
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get(key))
            .and_then(|x| x.as_str());
        let from_msg = choice
            .and_then(|c| c.get("message"))
            .and_then(|d| d.get(key))
            .and_then(|x| x.as_str());
        from_delta.or(from_msg).unwrap_or("").to_string()
    };
    let content = pick("content");
    let reasoning = pick("reasoning_content");
    if content.is_empty() && reasoning.is_empty() && model.is_empty() {
        return None;
    }
    Some(StreamChunk {
        reasoning,
        content,
        model,
    })
}

/// 流式对话：每收到一段增量就回调一次。
///
/// 与 [`chat`] 的差别只有传输方式——请求体多一个 `"stream": true`，
/// 响应按 SSE 逐段读。回调里抛出的错误无法回传，所以调用方只做"显示"，
/// 真正的错误靠返回值。
///
/// 兼容性兜底：端点不支持流式会直接回 4xx（带原始报错），
/// 调用方（小助手命令）收到错误后退回 [`chat`] 再要一次，用户不会看到空白。
pub fn chat_stream<F>(
    cfg: &AiConfig,
    req: &ChatRequest,
    mut on_chunk: F,
) -> CoreResult<AiReply>
where
    F: FnMut(&StreamChunk),
{
    let key = cfg.require_key()?;
    let url = cfg.endpoint();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{url}"
        )));
    }

    let mut payload = build_payload(cfg, req);
    payload["stream"] = json!(true);
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
        "Accept: text/event-stream".to_string(),
    ];

    let mut text = String::new();
    let mut reasoning = String::new();
    let mut model = String::new();
    let mut usage = Usage::default();
    let mut api_error: Option<String> = None;

    http::sse_post_stream(&url, Some(&body), &headers, cfg.timeout_secs, |ev| {
        let data = ev.data.trim();
        if data == "[DONE]" {
            return false;
        }
        // 有的端点把报错塞进流里（限流 / 余额不足），不能静默当空块跳过
        if let Ok(v) = serde_json::from_str::<Json>(data) {
            if let Some(msg) = v.pointer("/error/message").and_then(|m| m.as_str()) {
                api_error = Some(msg.to_string());
                return false;
            }
            if let Some(u) = v.get("usage") {
                usage.prompt_tokens = u
                    .get("prompt_tokens")
                    .and_then(|n| n.as_u64())
                    .unwrap_or(usage.prompt_tokens);
                usage.completion_tokens = u
                    .get("completion_tokens")
                    .and_then(|n| n.as_u64())
                    .unwrap_or(usage.completion_tokens);
            }
        }
        if let Some(chunk) = parse_stream_event(data) {
            if !chunk.model.is_empty() {
                model = chunk.model.clone();
            }
            reasoning.push_str(&chunk.reasoning);
            text.push_str(&chunk.content);
            on_chunk(&chunk);
        }
        true
    })?;

    if let Some(msg) = api_error {
        return Err(CoreError::Other(format!("AI 接口报错：{msg}")));
    }
    if text.trim().is_empty() {
        return Err(CoreError::Other(
            if reasoning.trim().is_empty() {
                "AI 流式返回了空内容".to_string()
            } else {
                "AI 只返回了思考过程，正文为空".to_string()
            },
        ));
    }
    Ok(AiReply {
        text,
        model: if model.is_empty() {
            cfg.model.clone()
        } else {
            model
        },
        usage,
    })
}

// ---------------------------------------------------------------- 看图（多模态）

/// 看图用的系统提示：把模型钉在"只输出 JSON、坐标是相对比例"上。
///
/// 不写成用户可编辑的提示词是有意的——返回格式一旦漂移，节点就解析不出坐标，
/// 而用户很难自己发现"模型这次多写了一句客套话"。用户只负责说清要找什么。
///
/// 坐标用 **0–1 的相对比例**而不是像素：各家的多模态接口会按自己的规则把
/// 图片缩到 768 / 2048 之内再喂给模型，模型报的是"它看到的那张图"的像素，
/// 跟本地 PNG 的像素对不上，除以屏幕缩放比就会点到偏的地方（实测 2x 屏上
/// 会差一倍）。比例不受任何缩放影响，换算成屏幕点时只需乘逻辑尺寸。
pub const VISION_SYSTEM: &str = r#"你是一个界面定位器。用户给你一张截图和一句要求，你只输出一个 JSON 对象，不要任何解释。
字段：{"found": true|false, "x": 0.0, "y": 0.0, "text": "命中的元素上的文字"}
- x / y 是**相对坐标**（0 到 1 之间的小数，左上角为 0,0）：x = 元素中心横坐标 / 图片宽度，y = 元素中心纵坐标 / 图片高度。
- 不要给像素值，不要超过 1。
- 找不到就返回 {"found": false, "x": 0, "y": 0, "text": ""}，不要猜。
- 如果有多个候选，选最像的那一个，并在 text 里给出它的文字。"#;

/// 拼多模态请求体。纯函数，可单测。
///
/// `image_data_url` 是 `data:image/png;base64,...`。用 data URL 而不是外链：
/// 截图是本机临时文件，没有任何公网地址可以给模型去下载。
pub fn build_vision_payload(
    cfg: &AiConfig,
    prompt: &str,
    image_data_url: &str,
    model: Option<&str>,
) -> Json {
    json!({
        "model": model.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&cfg.model),
        "messages": [
            { "role": "system", "content": VISION_SYSTEM },
            { "role": "user", "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": image_data_url } }
            ]}
        ],
        // 定位要的是稳定，不是创意
        "temperature": 0,
        // 定位只需要几十个 token，但推理型视觉模型会先花一大段 reasoning，
        // 300 经常还没轮到正文就被 length 截停。给足余量；真超了再报错。
        "max_tokens": 900,
    })
}

/// 看图。`timeout_secs` 由调用方给（大图上传比纯文本慢）。
pub fn vision(
    cfg: &AiConfig,
    prompt: &str,
    image_data_url: &str,
    model: Option<&str>,
    timeout_secs: u64,
) -> CoreResult<AiReply> {
    let key = cfg.require_key()?;
    let url = cfg.endpoint();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{url}"
        )));
    }
    let payload = build_vision_payload(cfg, prompt, image_data_url, model);
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];
    let resp = http::request("POST", &url, Some(&body), &headers, timeout_secs.max(10))?;
    parse_reply(&resp.body).map_err(|e| {
        // 空正文 + finish_reason=length：多半是推理型模型把额度花在 reasoning 上，
        // 正文还没开始就被截停。别让用户对着"max_tokens"瞎猜。
        if e.to_string().contains(ERR_TRUNCATED) {
            CoreError::Other(format!(
                "{e}。看图模型如果带 reasoning（DeepSeek-R1 / Qwen 思考模式等），\
                 思考内容也算 max_tokens；换一个非推理的视觉模型（gpt-4o-mini / qwen-vl-max / glm-4v），\
                 或在端点侧关闭 reasoning 再试"
            ))
        } else {
            e
        }
    })
}

/// 验证码 OCR 的系统提示词。
///
/// 和 [`vision`] 的"找元素"提示词分开：那条要求模型回坐标/描述，
/// 对验证码只会多输出一堆解释。这里只要字符本身，方便直接塞进输入框。
const CAPTCHA_SYSTEM: &str = "你是验证码 OCR。只输出图片中的验证码字符本身：\
不要解释、不要标点、不要空格、不要引号、不要前缀。认不出就输出空字符串。";

/// 用支持图片输入的对话模型识别验证码，返回原始文本（清洗由调用方做）。
///
/// `image_data_url` 是 `data:image/png;base64,...`。模型必须支持
/// OpenAI 的 `image_url` 消息格式（gpt-4o-mini / qwen-vl / glm-4v 等）。
pub fn captcha_text(
    cfg: &AiConfig,
    image_data_url: &str,
    timeout_secs: u64,
) -> CoreResult<String> {
    let key = cfg.require_key()?;
    let url = cfg.endpoint();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{url}"
        )));
    }
    let payload = json!({
        "model": cfg.model,
        "messages": [
            { "role": "system", "content": CAPTCHA_SYSTEM },
            { "role": "user", "content": [
                { "type": "text", "text": "识别这张验证码" },
                { "type": "image_url", "image_url": { "url": image_data_url } }
            ]}
        ],
        "temperature": 0,
        "max_tokens": 60,
    });
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];
    let resp = http::request("POST", &url, Some(&body), &headers, timeout_secs.max(10))?;
    Ok(parse_reply(&resp.body)?.text)
}

/// 把图片文件读成 data URL。
///
/// 超过 `max_bytes` 直接拒绝：一张 8K 截图 base64 之后接近 10 MB，
/// 多数端点会 413，而报错信息往往只说"请求过大"，用户查不出原因。
pub fn image_data_url(path: &std::path::Path, max_bytes: u64) -> CoreResult<String> {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let meta = std::fs::metadata(path)
        .map_err(|e| CoreError::Other(format!("读不到图片 {}：{e}", path.display())))?;
    if meta.len() > max_bytes {
        return Err(CoreError::Other(format!(
            "图片太大（{} MB），上限 {} MB。先缩小或裁剪区域再试",
            meta.len() / 1024 / 1024,
            max_bytes / 1024 / 1024
        )));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| CoreError::Other(format!("读不到图片 {}：{e}", path.display())))?;
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => "image/png",
    };
    Ok(format!("data:{mime};base64,{}", B64.encode(bytes)))
}


// ---------------------------------------------------------------- 生图

pub const DEFAULT_IMAGE_MODEL: &str = "dall-e-3";

pub struct ImageRequest<'a> {
    pub prompt: &'a str,
    pub model: Option<&'a str>,
    /// 如 `1024x1024`；None = 端点默认
    pub size: Option<&'a str>,
    /// 节点里填的自定义参数，深合并进请求体
    pub extra: Option<Json>,
}

#[derive(Debug)]
pub struct ImageResult {
    /// 解码后的 PNG/JPEG 字节，直接写文件即可
    pub bytes: Vec<u8>,
    pub model: String,
}

/// 模型名解析顺序：节点显式填写 > 档位配置（设置页）> 内置默认。
///
/// 节点留空时**必须**先看设置里配的模型，再落内置默认——
/// 否则设置页配了 SiliconFlow 的生图模型、请求却发 `dall-e-3`，
/// 端点就会报 "Model does not exist"。
pub fn pick_model<'a>(node: Option<&'a str>, tier_model: &'a str, default: &'a str) -> &'a str {
    node.map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| Some(tier_model.trim()).filter(|s| !s.is_empty()))
        .unwrap_or(default)
}

/// 拼 `/images/generations` 请求体。纯函数，可单测。
///
/// 固定要 `b64_json`：url 模式返回的是临时链接（多数端点 1 小时过期），
/// 流程跑到下一个节点时链接可能已经失效，而 base64 拿到就是拿到了。
/// gpt-image-1 系列不支持这个参数但本来就只回 b64，发了也不报错。
pub fn build_image_payload(model: &str, req: &ImageRequest) -> Json {
    let mut body = json!({
        "model": model,
        "prompt": req.prompt,
        "n": 1,
        "response_format": "b64_json",
    });
    if let Some(size) = req.size.map(str::trim).filter(|s| !s.is_empty()) {
        body["size"] = json!(size);
    }
    apply_extra(&mut body, req.extra.as_ref());
    body
}

/// 解析生图响应。b64 与 url 两种都接——url 会被立刻下载下来，
/// 因为过期时间不受我们控制。
pub fn parse_image_reply(raw: &str) -> CoreResult<ImageResult> {
    let v: Json = serde_json::from_str(raw)
        .map_err(|e| CoreError::Other(format!("生图接口返回的不是 JSON（{e}）：{}", preview(raw))))?;

    if let Some(msg) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(CoreError::Other(format!("生图接口报错：{msg}")));
    }

    let item = v
        .get("data")
        .and_then(|d| d.get(0))
        .ok_or_else(|| CoreError::Other(format!("生图响应里没有 data：{}", preview(raw))))?;

    let model = v
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();

    if let Some(b64) = item.get("b64_json").and_then(|b| b.as_str()) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| CoreError::Other(format!("图片 base64 解码失败：{e}")))?;
        if bytes.is_empty() {
            return Err(CoreError::Other("生图接口返回了空图片".into()));
        }
        return Ok(ImageResult { bytes, model });
    }

    if let Some(url) = item.get("url").and_then(|u| u.as_str()) {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(CoreError::Other(format!("生图返回的链接不合法：{url}")));
        }
        // 图片是二进制，必须走 raw 通道——String 的 UTF-8 转换会损坏字节
        let resp = http::request_raw("GET", url, None, &[], 60)?;
        if resp.bytes.is_empty() {
            return Err(CoreError::Other("下载生成的图片失败：响应为空".into()));
        }
        return Ok(ImageResult {
            bytes: resp.bytes,
            model,
        });
    }

    Err(CoreError::Other(format!(
        "生图响应里既没有 b64_json 也没有 url：{}",
        preview(raw)
    )))
}

/// 生成一张图并拿到字节。
pub fn generate_image(cfg: &AiConfig, req: &ImageRequest) -> CoreResult<ImageResult> {
    let key = cfg.require_key()?;
    // /chat/completions 换成 /images/generations：两者同源不同路径
    let base = cfg.endpoint().replace("/chat/completions", "/images/generations");
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{base}"
        )));
    }

    let model = pick_model(req.model, &cfg.model, DEFAULT_IMAGE_MODEL);
    let payload = build_image_payload(model, req);
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];

    // 生图比对话慢得多：超时给足 3 倍
    let resp = http::request("POST", &base, Some(&body), &headers, cfg.timeout_secs.max(60) * 3)?;
    parse_image_reply(&resp.body)
}

// ---------------------------------------------------------------- 向量（Embeddings）

/// 默认向量模型。OpenAI 官方与 SiliconFlow 等兼容端点都有同名/同族实现。
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";

pub struct EmbedRequest<'a> {
    pub input: &'a str,
    /// 留空 = 用配置里的模型（向量端点通常要单独写模型名，见设置页「向量模型」）
    pub model: Option<&'a str>,
}

#[derive(Debug)]
pub struct EmbedResult {
    pub vector: Vec<f32>,
    pub model: String,
}

/// 余弦相似度。任一向量全零时返回 0（而不是 NaN）——空文本也会产生零向量，
/// 检索时不该因为一条脏数据把整个查询变 NaN。
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for i in 0..a.len() {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// 拼向量的请求体。纯函数，可单测。
pub fn build_embed_payload(model: &str, req: &EmbedRequest) -> Json {
    json!({
        "model": model,
        "input": [req.input],
    })
}

/// 解析 /embeddings 响应。只取第一条（输入就是单条文本）。
pub fn parse_embed_reply(raw: &str) -> CoreResult<EmbedResult> {
    let v: Json = serde_json::from_str(raw)
        .map_err(|e| CoreError::Other(format!("向量接口返回的不是 JSON（{e}）：{}", preview(raw))))?;

    if let Some(msg) = v
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
    {
        return Err(CoreError::Other(format!("向量接口报错：{msg}")));
    }

    let item = v
        .get("data")
        .and_then(|d| d.get(0))
        .ok_or_else(|| CoreError::Other(format!("向量响应里没有 data：{}", preview(raw))))?;

    let vector: Vec<f32> = serde_json::from_value(item.get("embedding").cloned().unwrap_or(Json::Null))
        .map_err(|_| CoreError::Other("向量响应的 embedding 不是数字数组".into()))?;
    if vector.is_empty() {
        return Err(CoreError::Other("向量接口返回了空向量".into()));
    }

    let model = v
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    Ok(EmbedResult { vector, model })
}

/// 把一段文本变成向量。
pub fn embed(cfg: &AiConfig, req: &EmbedRequest) -> CoreResult<EmbedResult> {
    let key = cfg.require_key()?;
    // /chat/completions 换成 /embeddings：与生图同一套拼接规则
    let base = cfg.endpoint().replace("/chat/completions", "/embeddings");
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "向量模型端点必须以 http:// 或 https:// 开头：{base}"
        )));
    }

    let model = pick_model(req.model, &cfg.model, DEFAULT_EMBED_MODEL);
    let payload = build_embed_payload(model, req);
    let body = serde_json::to_string(&payload)?;
    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];

    let resp = http::request("POST", &base, Some(&body), &headers, cfg.timeout_secs.max(30))?;
    parse_embed_reply(&resp.body)
}

// ---------------------------------------------------------------- 文生视频

/// 默认视频模型。各家视频模型名字不统一，用户大概率要覆盖。
pub const DEFAULT_VIDEO_MODEL: &str = "cogvideox-flash";
/// 轮询上限。文生视频普遍 1–5 分钟，10 分钟是宽裕的安全线。
pub const DEFAULT_VIDEO_POLL_SECS: u64 = 600;

/// 文生视频入参。
pub struct VideoRequest<'a> {
    pub prompt: &'a str,
    /// 留空 = 用默认视频模型（或环境变量 MACRPA_AI_VIDEO_MODEL）
    pub model: Option<&'a str>,
    /// 秒；None = 端点默认
    pub duration: Option<u64>,
    /// 如 `1080x1080` / `720x1280`；None = 端点默认
    pub size: Option<&'a str>,
    /// 轮询上限秒
    pub poll_secs: u64,
    /// 节点里填的自定义参数，深合并进请求体
    pub extra: Option<Json>,
}

#[derive(Debug)]
pub struct VideoResult {
    /// MP4 字节，直接写文件
    pub bytes: Vec<u8>,
    pub model: String,
    /// 从提交到拿到成片花的秒数（轮询等待）
    pub waited_secs: u64,
}

/// 拼创建任务的请求体。纯函数，可单测。
///
/// 走 OpenAI `/videos` 协议（Sora 风格）：POST 建 → GET 轮询 → 拿 url 下载。
/// 这是当前事实上的兼容标准，多数网关（one-api / new-api 类）都做了适配。
pub fn build_video_payload(model: &str, req: &VideoRequest) -> Json {
    let mut body = json!({
        "model": model,
        "prompt": req.prompt,
    });
    if let Some(d) = req.duration.filter(|d| *d > 0) {
        body["seconds"] = json!(d);
    }
    if let Some(size) = req.size.map(str::trim).filter(|s| !s.is_empty()) {
        body["size"] = json!(size);
    }
    apply_extra(&mut body, req.extra.as_ref());
    body
}

/// 是否是 DashScope（阿里云百炼 / 万相）原生的异步任务接口。
///
/// 这类端点用户填的就是完整提交地址（`/api/v1/services/aigc/video-generation/video-synthesis`），
/// 不能按 OpenAI 那样再拼 `/videos`，否则 404。
pub fn is_dashscope_video(base: &str) -> bool {
    base.contains("/services/aigc/")
}

/// 视频提交地址：用户在设置里填什么就用什么，不再自动拼 `/videos`。
///
/// 不同厂商的视频接口路径完全不一样（OpenAI 是 `…/videos`，百炼是
/// `…/video-synthesis`），猜不出来，不如让用户直接填完整地址。
pub fn video_submit_url(cfg_endpoint: &str) -> String {
    cfg_endpoint.trim().trim_end_matches('/').to_string()
}

/// DashScope 的轮询地址固定是 `{host}/api/v1/tasks/{task_id}`，
/// 和提交时的 `/services/aigc/...` 不是一个路径。
pub fn dashscope_task_url(submit: &str, task_id: &str) -> String {
    match submit.find("/api/v1/") {
        Some(pos) => format!("{}/api/v1/tasks/{task_id}", &submit[..pos]),
        None => format!("{}/{}", submit.trim_end_matches('/'), task_id),
    }
}

/// DashScope 视频请求体：`input.prompt` + `parameters.size/duration`。
///
/// 尺寸要 `1280*720` 这种星号写法，UI 下拉里是 `1280x720`，这里转一下；
/// `480p` / `720p` 这类清晰度写法原样透传（新版模型支持）。
pub fn build_dashscope_video_payload(model: &str, req: &VideoRequest) -> Json {
    let mut params = serde_json::Map::new();
    if let Some(size) = req.size.map(str::trim).filter(|s| !s.is_empty()) {
        params.insert("size".into(), json!(size.replace('x', "*")));
    }
    if let Some(d) = req.duration.filter(|d| *d > 0) {
        params.insert("duration".into(), json!(d));
    }
    let mut body = json!({
        "model": model,
        "input": { "prompt": req.prompt },
    });
    if !params.is_empty() {
        body["parameters"] = Json::Object(params);
    }
    // 百炼的可选参数（prompt_extend、watermark…）都在 parameters 里，
    // 用户写 {"parameters": {...}} 时在这里逐层并进去
    apply_extra(&mut body, req.extra.as_ref());
    body
}

/// 从各家形状不一的 JSON 里把「任务 id / 状态 / 视频 url」抠出来。纯函数，可单测。
///
/// 兼容三种常见形状：
/// - OpenAI /videos：`{ id, status }` → 完成后 `{ status, url }`
/// - task 包装：`{ task_id, task_status, task_result: { video_url } }`
/// - output 包装（DashScope 风格）：`{ output: { task_id, task_status, video_url } }`
pub fn parse_video_task(raw: &str) -> CoreResult<VideoTask> {
    let v: Json = serde_json::from_str(raw)
        .map_err(|e| CoreError::Other(format!("视频接口返回的不是 JSON（{e}）：{}", preview(raw))))?;

    // 先取状态：带 status/task_status 的响应是轮询响应，
    // 它的 error 字段属于「任务失败」，不能在这里抢着报错——
    // 要让调用方走统一的 failed 分支。
    let status_raw = ["status", "task_status"]
        .iter()
        .find_map(|k| v.get(k).and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/output/task_status").and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/data/0/status").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string();

    if status_raw.is_empty() {
        if let Some(msg) = v
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return Err(CoreError::Other(format!("视频接口报错：{msg}")));
        }
        // DashScope 的错误体是平铺的 {code, message}（如 AccessDenied），
        // 不拦下来会被当成「没有任务 id」，把真正的鉴权/权限原因盖掉。
        if let (Some(code), Some(msg)) = (
            v.get("code").and_then(|x| x.as_str()),
            v.get("message").and_then(|x| x.as_str()),
        ) {
            return Err(CoreError::Other(format!("视频接口报错（{code}）：{msg}")));
        }
    }

    // request_id 不是任务 id：它是每次请求的追踪号，拿它去轮询只会得到 404，
    // 把「同步返回没成片」伪装成「任务查不到」。
    let id = ["id", "task_id"]
        .iter()
        .find_map(|k| v.get(k).and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/output/task_id").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string();

    let url = ["url", "video_url"]
        .iter()
        .find_map(|k| v.get(k).and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/output/video_url").and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/task_result/video_url").and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/output/results/0/url").and_then(|x| x.as_str()))
        .or_else(|| v.pointer("/data/0/url").and_then(|x| x.as_str()))
        .map(|s| s.to_string());

    let model = v
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();

    // 同步调用（百炼独享部署）不会带状态字段，直接回最终结果：有 url 就当成已完成。
    let status = if status_raw.is_empty() && url.is_some() {
        "succeeded".to_string()
    } else {
        normalize_video_status(&status_raw)
    };
    let error = if status == "failed" {
        v.pointer("/error/message")
            .or_else(|| v.get("message"))
            .or_else(|| v.pointer("/output/message"))
            .and_then(|m| m.as_str())
            .map(|s| s.to_string())
            .or_else(|| (!status_raw.is_empty()).then(|| status_raw.clone()))
            .filter(|s| !s.trim().is_empty())
    } else {
        None
    };

    Ok(VideoTask {
        id,
        status,
        url,
        model,
        error,
    })
}

#[derive(Debug)]
pub struct VideoTask {
    pub id: String,
    /// 归一化：pending / running / succeeded / failed
    pub status: String,
    pub url: Option<String>,
    pub model: String,
    pub error: Option<String>,
}

/// 把各家状态词归一化。succeeded / success / completed / SUCCEEDED 都是一个意思。
pub fn normalize_video_status(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    if s.is_empty() {
        return "pending".into();
    }
    if s.contains("fail") || s.contains("error") || s.contains("cancel") {
        return "failed".into();
    }
    if s.contains("succeed") || s.contains("success") || s.contains("complete") || s == "done" {
        return "succeeded".into();
    }
    if s.contains("run") || s.contains("progress") || s.contains("generat") {
        return "running".into();
    }
    // queued / submitted / 未知词：都当"还没跑完"
    "pending".into()
}

/// 提交任务 + 轮询 + 下载成片。
///
/// 创建响应里直接带 url（部分网关同步返回）时跳过轮询，立刻下载。
pub fn generate_video(cfg: &AiConfig, req: &VideoRequest) -> CoreResult<VideoResult> {
    let key = cfg.require_key()?;
    // 用户在设置里可能填的是完整任务地址（DashScope 原生），也可能是
    // OpenAI 兼容的 `…/videos`；直接用原值，不再猜后缀。
    let base = video_submit_url(&cfg.base_url);
    if base.is_empty() {
        return Err(CoreError::Other(
            "视频模型没有配置端点：请在「设置 → AI → 视频模型」里填写视频接口的完整地址\
             （OpenAI 兼容是 https://…/v1/videos，阿里云百炼是 https://…/api/v1/services/aigc/video-generation/video-synthesis）"
                .to_string(),
        ));
    }
    let dashscope = is_dashscope_video(&base);
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Err(CoreError::Other(format!(
            "AI 端点必须以 http:// 或 https:// 开头：{base}"
        )));
    }

    let headers = vec![
        format!("Authorization: Bearer {key}"),
        "Content-Type: application/json".to_string(),
    ];
    let async_headers = |mode: &str| {
        let mut h = headers.clone();
        h.push(format!("X-DashScope-Async: {mode}"));
        h
    };

    // 优先级：节点 > 环境变量（全局视频覆盖）> 设置里的视频模型 > 内置默认
    let env_model = std::env::var("MACRPA_AI_VIDEO_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let tier = env_model.as_deref().unwrap_or(&cfg.model);
    let model = pick_model(req.model, tier, DEFAULT_VIDEO_MODEL);
    // 1) 提交
    let payload = if dashscope {
        serde_json::to_string(&build_dashscope_video_payload(model, req))?
    } else {
        serde_json::to_string(&build_video_payload(model, req))?
    };
    // 视频接口的调用方式各家不同，先按异步提交（官方 curl 示例都是 enable）：
    // - 公共端点 / 大部分独享部署：异步创建任务，再轮询
    // - 少数「标准版」部署只支持同步：会 403「does not support asynchronous calls」
    //   这时自动改用 X-DashScope-Async: disable，一次请求等到出片
    let resp = if dashscope {
        match http::request(
            "POST",
            &base,
            Some(&payload),
            &async_headers("enable"),
            cfg.timeout_secs.max(60),
        ) {
            Ok(r) => r,
            Err(e) if e.to_string().contains("does not support asynchronous calls") => {
                let sync_timeout = cfg.timeout_secs.max(req.poll_secs.max(300));
                match http::request(
                    "POST",
                    &base,
                    Some(&payload),
                    &async_headers("disable"),
                    sync_timeout,
                ) {
                    Ok(r) => r,
                    Err(e2) if e2.to_string().contains("does not support synchronous calls") => {
                        return Err(CoreError::Other(format!(
                            "视频接口既拒绝异步也拒绝同步。请检查：① 部署类型（标准版仅支持同步，API 版仅支持异步）；② 模型名是否填的是该部署的 deployed_model；③ API Key 是否属于部署所在的业务空间。异步错误：{e}；同步错误：{e2}"
                        )));
                    }
                    Err(e2) => return Err(e2),
                }
            }
            Err(e) => return Err(e),
        }
    } else {
        http::request(
            "POST",
            &base,
            Some(&payload),
            &headers,
            cfg.timeout_secs.max(60),
        )?
    };
    let mut task = parse_video_task(&resp.body)?;
    if task.id.is_empty() && task.status != "succeeded" {
        return Err(CoreError::Other(format!(
            "视频接口没有返回任务 id：{}",
            preview(&resp.body)
        )));
    }
    // 创建响应里的 model 在后续轮询响应里未必重复出现，先留住
    let mut model = task.model.clone();

    // 2) 轮询（创建响应已带 url 就跳过）
    let poll_url = if task.id.is_empty() {
        base.clone()
    } else if dashscope {
        dashscope_task_url(&base, &task.id)
    } else {
        format!("{base}/{}", task.id)
    };
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(req.poll_secs.max(30));
    let mut waited: u64 = 0;
    while task.status != "succeeded" {
        if task.status == "failed" {
            return Err(CoreError::Other(format!(
                "视频生成失败：{}",
                task.error.unwrap_or_else(|| "端点没给原因".into())
            )));
        }
        if std::time::Instant::now() >= deadline {
            return Err(CoreError::Other(format!(
                "等待视频生成超过 {} 秒还没完成（任务 {id}）。可以加大「最长等待」再跑一次，\
                 多数任务不会白费——任务还在端点那边跑着",
                req.poll_secs.max(30),
                id = task.id
            )));
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
        waited += 5;
        let resp = http::request("GET", &poll_url, None, &headers, cfg.timeout_secs.max(30))?;
        task = parse_video_task(&resp.body)?;
        if !task.model.is_empty() {
            model = task.model.clone();
        }
    }

    // 3) 下载成片
    let url = task.url.clone().ok_or_else(|| {
        CoreError::Other(format!(
            "视频已完成但没有返回下载链接（任务 {id}，状态字段里找不到 url/video_url）",
            id = task.id
        ))
    })?;
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(CoreError::Other(format!("视频下载链接不合法：{url}")));
    }
    let raw = http::request_raw("GET", &url, None, &[], cfg.timeout_secs.max(60) * 2)?;
    if raw.bytes.is_empty() {
        return Err(CoreError::Other("下载生成的视频失败：响应为空".into()));
    }

    Ok(VideoResult {
        bytes: raw.bytes,
        model: if model.is_empty() {
            req.model.unwrap_or(DEFAULT_VIDEO_MODEL).to_string()
        } else {
            model
        },
        waited_secs: waited,
    })
}


/// 把模型输出的 JSON 文本转成流程变量。
///
/// 模型常把 JSON 包在 ```json 围栏里，或前后带一句"好的，结果如下："。
/// 直接 `from_str` 会失败，而用户看到的只是一句"解析失败"，很难自己想到去清理围栏。
pub fn parse_json_value(text: &str) -> CoreResult<Value> {
    let cleaned = strip_fence(text);
    let v: Json = serde_json::from_str(&cleaned)
        .map_err(|e| CoreError::Other(format!("AI 输出的不是合法 JSON（{e}）：{}", preview(text))))?;
    Ok(json_to_value(&v))
}

fn strip_fence(text: &str) -> String {
    let t = text.trim();
    if !t.starts_with("```") {
        // 没有围栏，但仍可能前后带说明文字：截取第一个 { 到最后一个 }
        return slice_object(t);
    }
    let after = t.trim_start_matches("```");
    // 跳过 ```json 这种语言标记
    let after = after.split_once('\n').map(|(_, rest)| rest).unwrap_or(after);
    let body = after.trim_end_matches("```").trim_end_matches('`').trim();
    slice_object(body)
}

fn slice_object(t: &str) -> String {
    match (t.find('{'), t.rfind('}')) {
        (Some(a), Some(b)) if b > a => t[a..=b].to_string(),
        _ => t.to_string(),
    }
}

pub(crate) fn json_to_value(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .or_else(|| n.as_f64().map(Value::Float))
            .unwrap_or(Value::Null),
        Json::String(s) => Value::Str(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(json_to_value).collect()),
        Json::Object(map) => Value::Map(
            map.iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AiConfig {
        AiConfig {
            base_url: "https://api.example.com/v1".into(),
            model: "test-model".into(),
            api_key: Some("sk-test".into()),
            timeout_secs: 60,
        }
    }

    fn req<'a>(user: &'a str) -> ChatRequest<'a> {
        ChatRequest {
            system: None,
            user,
            history: Vec::new(),
            json_mode: false,
            model: None,
            temperature: None,
            max_tokens: None,
            images: Vec::new(),
            extra: None,
        }
    }

    #[test]
    fn endpoint_appends_path_once() {
        assert_eq!(
            cfg().endpoint(),
            "https://api.example.com/v1/chat/completions"
        );
        // 用户直接把完整地址粘进来时不能再拼一遍
        let mut c = cfg();
        c.base_url = "https://x.dev/v1/chat/completions".into();
        assert_eq!(c.endpoint(), "https://x.dev/v1/chat/completions");
        // 末尾斜杠不该产生双斜杠
        c.base_url = "http://localhost:11434/v1/".into();
        assert_eq!(c.endpoint(), "http://localhost:11434/v1/chat/completions");
    }

    #[test]
    fn missing_key_says_what_to_do() {
        let mut c = cfg();
        c.api_key = None;
        let err = c.require_key().unwrap_err().to_string();
        assert!(err.contains("设置"), "错误信息要给出下一步：{err}");
        assert!(err.contains("OPENAI_API_KEY"), "也要提示环境变量：{err}");
    }

    #[test]
    fn payload_has_model_messages_and_json_mode() {
        let c = cfg();
        let mut r = req("你好");
        r.json_mode = true;
        r.system = Some("只输出 JSON");
        r.temperature = Some(0.9);
        r.max_tokens = Some(128);

        let p = build_payload(&c, &r);
        assert_eq!(p["model"], "test-model");
        assert_eq!(p["messages"][0]["role"], "system");
        assert_eq!(p["messages"][1]["content"], "你好");
        assert_eq!(p["response_format"]["type"], "json_object");
        assert_eq!(p["temperature"], 0.9);
        assert_eq!(p["max_tokens"], 128);
    }

    #[test]
    fn payload_omits_json_mode_when_off() {
        let p = build_payload(&cfg(), &req("hi"));
        assert!(p.get("response_format").is_none());
        assert_eq!(p["messages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn payload_interleaves_history_between_system_and_user() {
        let mut r = req("现在呢？");
        r.system = Some("你是小助手");
        r.history = vec![
            ("user".into(), "第一条".into()),
            ("assistant".into(), "第一条回复".into()),
            ("tool".into(), "脏数据应被丢弃".into()),
            ("user".into(), "  ".into()), // 空白内容同样丢弃
        ];
        let p = build_payload(&cfg(), &r);
        let msgs = p["messages"].as_array().unwrap();
        let roles: Vec<&str> = msgs.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(msgs[1]["content"], "第一条");
        assert_eq!(msgs[2]["content"], "第一条回复");
        assert_eq!(msgs[3]["content"], "现在呢？");
    }

    #[test]
    fn node_model_overrides_config() {
        let mut r = req("hi");
        r.model = Some("stronger-model");
        let p = build_payload(&cfg(), &r);
        assert_eq!(p["model"], "stronger-model");
    }

    #[test]
    fn parse_reply_reads_text_and_usage() {
        let raw = r#"{"model":"m1","choices":[{"message":{"content":"  结果  "}}],
                      "usage":{"prompt_tokens":12,"completion_tokens":7}}"#;
        let r = parse_reply(raw).unwrap();
        assert_eq!(r.text, "  结果  "); // 不擅自 trim：用户可能依赖缩进
        assert_eq!(r.model, "m1");
        assert_eq!(r.usage.prompt_tokens, 12);
        assert_eq!(r.usage.completion_tokens, 7);
    }

    #[test]
    fn parse_reply_surfaces_api_error_message() {
        let raw = r#"{"error":{"message":"Incorrect API key provided"}}"#;
        let err = parse_reply(raw).unwrap_err().to_string();
        assert!(err.contains("Incorrect API key"), "{err}");
    }

    #[test]
    fn parse_reply_explains_truncation() {
        let raw = r#"{"choices":[{"message":{"content":""},"finish_reason":"length"}]}"#;
        let err = parse_reply(raw).unwrap_err().to_string();
        assert!(err.contains("max_tokens"), "{err}");
    }

    #[test]
    fn parse_reply_rejects_html_error_page() {
        // 代理网关 502 时常返回 HTML，不能报"未知错误"
        let err = parse_reply("<html><body>502</body></html>")
            .unwrap_err()
            .to_string();
        assert!(err.contains("不是 JSON"), "{err}");
    }

    #[test]
    fn json_value_handles_fenced_output() {
        let v = parse_json_value("```json\n{\"a\":1}\n```").unwrap();
        match v {
            Value::Map(m) => assert_eq!(m.get("a"), Some(&Value::Int(1))),
            other => panic!("期望 Map，得到 {other:?}"),
        }
    }

    #[test]
    fn json_value_handles_chatty_prefix() {
        let v = parse_json_value("好的，结果如下：{\"名字\":\"张三\"} 希望有帮助").unwrap();
        match v {
            Value::Map(m) => assert_eq!(
                m.get("名字"),
                Some(&Value::Str("张三".into()))
            ),
            other => panic!("期望 Map，得到 {other:?}"),
        }
    }

    #[test]
    fn json_value_keeps_nested_structure() {
        let v = parse_json_value(r#"{"items":[1,2],"ok":true,"none":null}"#).unwrap();
        match v {
            Value::Map(m) => {
                assert_eq!(m.get("items"), Some(&Value::List(vec![Value::Int(1), Value::Int(2)])));
                assert_eq!(m.get("ok"), Some(&Value::Bool(true)));
                assert_eq!(m.get("none"), Some(&Value::Null));
            }
            other => panic!("期望 Map，得到 {other:?}"),
        }
    }

    #[test]
    fn image_payload_uses_defaults_and_size() {
        let mut r = ImageRequest { prompt: "一只猫", model: None, size: None, extra: None };
        let p = build_image_payload(DEFAULT_IMAGE_MODEL, &r);
        assert_eq!(p["model"], DEFAULT_IMAGE_MODEL);
        assert_eq!(p["n"], 1);
        assert_eq!(p["response_format"], "b64_json");
        assert!(p.get("size").is_none());

        r.model = Some("  ");
        r.size = Some("1024x1024");
        let p = build_image_payload(DEFAULT_IMAGE_MODEL, &r);
        assert_eq!(p["model"], DEFAULT_IMAGE_MODEL);
        assert_eq!(p["size"], "1024x1024");
    }

    #[test]
    fn pick_model_prefers_node_then_tier_then_default() {
        // 节点显式填写：最优先（含首尾空白）
        assert_eq!(pick_model(Some(" my-img "), "cfg-model", "def"), "my-img");
        // 节点留空/空白：用设置里配的档位模型
        assert_eq!(pick_model(None, "cfg-model", "def"), "cfg-model");
        assert_eq!(pick_model(Some("  "), "cfg-model", "def"), "cfg-model");
        // 档位也没配：内置默认
        assert_eq!(pick_model(None, "  ", "def"), "def");
        assert_eq!(pick_model(None, "", "def"), "def");
        // 生图档的实际场景：设置配了 SiliconFlow 模型，节点留空
        assert_eq!(
            pick_model(None, "Kwai-Kolors/Kolors", DEFAULT_IMAGE_MODEL),
            "Kwai-Kolors/Kolors"
        );
    }

    #[test]
    fn image_reply_decodes_b64() {
        use base64::Engine as _;
        let png = vec![0x89u8, b'P', b'N', b'G', 1, 2, 3];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let raw = format!(
            r#"{{"model":"img-1","data":[{{"b64_json":"{b64}"}}]}}"#
        );
        let r = parse_image_reply(&raw).unwrap();
        assert_eq!(r.bytes, png);
        assert_eq!(r.model, "img-1");
    }

    #[test]
    fn image_reply_downloads_url() {
        // url 模式：起本地端点当"图片服务器"，验证真的会去下载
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
            let body = b"PNGDATA";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });

        // 端口在 bind 时就确定了，URL 不需要等线程回来——
        // 先 join 再发请求会让两边互相等（第一版就死在这里）
        let url = format!("http://127.0.0.1:{port}/img.png");

        let raw = format!(r#"{{"data":[{{"url":"{url}"}}]}}"#);
        let r = parse_image_reply(&raw).unwrap();
        assert_eq!(r.bytes, b"PNGDATA");
        server.join().unwrap();
    }

    #[test]
    fn image_reply_surfaces_api_error() {
        let err = parse_image_reply(r#"{"error":{"message":"billing hard limit reached"}}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("billing"), "{err}");
    }

    #[test]
    fn image_reply_rejects_missing_data() {
        let err = parse_image_reply(r#"{"created":1}"#).unwrap_err().to_string();
        assert!(err.contains("没有 data"), "{err}");
    }

    #[test]
    fn json_value_rejects_garbage() {
        let err = parse_json_value("我不太确定").unwrap_err().to_string();
        assert!(err.contains("不是合法 JSON"), "{err}");
    }

    // ---------------------------------------------------- 文生视频

    fn vreq<'a>(prompt: &'a str) -> VideoRequest<'a> {
        VideoRequest {
            prompt,
            model: None,
            duration: None,
            size: None,
            poll_secs: 30,
            extra: None,
        }
    }

    #[test]
    fn video_payload_defaults_and_optional_fields() {
        let p = build_video_payload(DEFAULT_VIDEO_MODEL, &vreq("一只猫在奔跑"));
        assert_eq!(p["model"], DEFAULT_VIDEO_MODEL);
        assert_eq!(p["prompt"], "一只猫在奔跑");
        assert!(p.get("seconds").is_none());
        assert!(p.get("size").is_none());

        let mut r = vreq("hi");
        r.model = Some("  ");
        r.duration = Some(5);
        r.size = Some("1080x1080");
        let p = build_video_payload(DEFAULT_VIDEO_MODEL, &r);
        assert_eq!(p["model"], DEFAULT_VIDEO_MODEL);
        assert_eq!(p["seconds"], 5);
        assert_eq!(p["size"], "1080x1080");
    }

    #[test]
    fn video_submit_url_handles_dashscope_and_openai() {
        let ds = "https://ws-iglsxr0maso0vgb1.cn-beijing.maas.aliyuncs.com/api/v1/services/aigc/video-generation/video-synthesis";
        // 原样使用用户填的完整地址，聊天后缀不会再被替换成 /videos
        assert_eq!(video_submit_url(ds), ds);
        assert_eq!(
            dashscope_task_url(ds, "t1"),
            "https://ws-iglsxr0maso0vgb1.cn-beijing.maas.aliyuncs.com/api/v1/tasks/t1"
        );
        assert_eq!(
            video_submit_url("https://api.openai.com/v1/videos"),
            "https://api.openai.com/v1/videos"
        );
    }

    #[test]
    fn dashscope_video_payload_uses_input_and_parameters() {
        let mut r = vreq("一只猫在奔跑");
        r.duration = Some(5);
        r.size = Some("1280x720");
        let p = build_dashscope_video_payload("wan2.2-t2v-plus", &r);
        assert_eq!(p["model"], "wan2.2-t2v-plus");
        assert_eq!(p["input"]["prompt"], "一只猫在奔跑");
        assert_eq!(p["parameters"]["size"], "1280*720");
        assert_eq!(p["parameters"]["duration"], 5);

        let p = build_dashscope_video_payload("wan2.2-t2v-plus", &vreq("hi"));
        assert!(p.get("parameters").is_none());
    }

    #[test]
    fn video_status_normalizes_vendor_words() {
        assert_eq!(normalize_video_status(""), "pending");
        assert_eq!(normalize_video_status("queued"), "pending");
        assert_eq!(normalize_video_status("in_progress"), "running");
        assert_eq!(normalize_video_status("RUNNING"), "running");
        assert_eq!(normalize_video_status("succeeded"), "succeeded");
        assert_eq!(normalize_video_status("TASK_STATUS_SUCCEEDED"), "succeeded");
        assert_eq!(normalize_video_status("completed"), "succeeded");
        assert_eq!(normalize_video_status("failed"), "failed");
        assert_eq!(normalize_video_status("UNKNOWN"), "pending");
    }

    #[test]
    fn video_task_parses_three_shapes() {
        // OpenAI /videos
        let t = parse_video_task(r#"{"id":"v_1","status":"queued"}"#).unwrap();
        assert_eq!(t.id, "v_1");
        assert_eq!(t.status, "pending");
        assert!(t.url.is_none());

        // 完成态带 url
        let t = parse_video_task(r#"{"id":"v_1","status":"succeeded","url":"https://x.dev/v.mp4"}"#)
            .unwrap();
        assert_eq!(t.status, "succeeded");
        assert_eq!(t.url.as_deref(), Some("https://x.dev/v.mp4"));

        // task 包装（one-api 类网关）
        let t = parse_video_task(
            r#"{"task_id":"t9","task_status":"success","task_result":{"video_url":"https://x.dev/9.mp4"}}"#,
        )
        .unwrap();
        assert_eq!(t.id, "t9");
        assert_eq!(t.status, "succeeded");
        assert_eq!(t.url.as_deref(), Some("https://x.dev/9.mp4"));

        // output 包装（DashScope 风格）
        let t = parse_video_task(
            r#"{"output":{"task_id":"d1","task_status":"FAILED","message":"bad prompt"}}"#,
        )
        .unwrap();
        assert_eq!(t.id, "d1");
        assert_eq!(t.status, "failed");
        assert_eq!(t.error.as_deref(), Some("bad prompt"));
    }

    #[test]
    fn video_task_surfaces_api_error() {
        let err = parse_video_task(r#"{"error":{"message":"insufficient quota"}}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("insufficient quota"), "{err}");
    }

    #[test]
    fn sync_video_response_without_status_is_succeeded() {
        // 独享部署同步调用：没有 status/task_status，直接带回 video_url
        let t = parse_video_task(
            r#"{"request_id":"r1","output":{"video_url":"https://x.dev/v.mp4"}}"#,
        )
        .unwrap();
        assert_eq!(t.status, "succeeded");
        assert!(t.id.is_empty(), "request_id 不能当任务 id");
        assert_eq!(t.url.as_deref(), Some("https://x.dev/v.mp4"));
    }

    #[test]
    fn dashscope_access_denied_surfaces_code_and_message() {
        let err = parse_video_task(
            r#"{"code":"AccessDenied","message":"current user api does not support asynchronous calls","request_id":"r1"}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("AccessDenied"), "{err}");
        assert!(err.contains("does not support asynchronous calls"), "{err}");
    }

    /// 端到端：本地假端点模拟「创建 → 轮询 pending → 成功带 url → 下载二进制」。
    #[test]
    fn video_end_to_end_against_local_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let read_headers = |stream: &mut std::net::TcpStream| -> (usize, String) {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_len = 0usize;
                let mut first = String::new();
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let l = line.trim_end().to_string();
                    if l.is_empty() {
                        break;
                    }
                    if first.is_empty() {
                        first = l.clone();
                    }
                    if let Some(v) = l
                        .to_lowercase()
                        .strip_prefix("content-length: ")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut body).unwrap();
                }
                (content_len, String::from_utf8_lossy(&body).to_string())
            };
            let reply_json = |stream: &mut std::net::TcpStream, body: &str| {
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            };

            // 1) POST 创建
            let (mut stream, _) = listener.accept().unwrap();
            let (_, body) = read_headers(&mut stream);
            assert!(body.contains("\"prompt\""), "提示词没送出去：{body}");
            reply_json(
                &mut stream,
                r#"{"id":"v_42","status":"queued","model":"v-model"}"#,
            );

            // 2) 第一次轮询：还在跑
            let (mut stream, _) = listener.accept().unwrap();
            let (cl, _) = read_headers(&mut stream);
            assert!(cl == 0, "轮询不该带 body");
            reply_json(&mut stream, r#"{"id":"v_42","status":"in_progress"}"#);

            // 3) 第二次轮询：完成 + url
            let (mut stream, _) = listener.accept().unwrap();
            read_headers(&mut stream);
            let url_body = format!(
                r#"{{"id":"v_42","status":"succeeded","url":"http://127.0.0.1:{port}/file.mp4"}}"#
            );
            reply_json(&mut stream, &url_body);

            // 4) 下载成片（二进制）
            let (mut stream, _) = listener.accept().unwrap();
            read_headers(&mut stream);
            let bytes: Vec<u8> = vec![0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0xFF];
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(&bytes).unwrap();
        });

        let cfg = AiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "m".into(),
            api_key: Some("sk-xyz".into()),
            timeout_secs: 10,
        };
        let r = generate_video(&cfg, &vreq("一只猫"))
            .expect("本地视频端点应成功");
        assert_eq!(r.bytes, vec![0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0xFF]);
        assert_eq!(r.model, "v-model");
        assert!(r.waited_secs >= 5, "中间轮询过一次，至少等了一轮");
        server.join().unwrap();
    }

    #[test]
    fn video_falls_back_to_sync_when_deployment_rejects_async() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let read = |stream: &mut std::net::TcpStream| -> String {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut headers = String::new();
                let mut content_len = 0usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let l = line.trim_end().to_string();
                    if l.is_empty() {
                        break;
                    }
                    if let Some(v) = l.to_lowercase().strip_prefix("content-length: ") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                    headers.push_str(&l);
                    headers.push('\n');
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut body).unwrap();
                }
                headers
            };
            let reply = |stream: &mut std::net::TcpStream, code: &str, body: &str| {
                let resp = format!(
                    "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).unwrap();
            };

            // 1) 异步被拒：该部署只支持同步
            let (mut stream, _) = listener.accept().unwrap();
            let headers = read(&mut stream);
            assert!(
                headers.to_lowercase().contains("x-dashscope-async: enable"),
                "第一次应带异步头：{headers}"
            );
            reply(
                &mut stream,
                "403 Forbidden",
                r#"{"code":"AccessDenied","message":"current user api does not support asynchronous calls","request_id":"r0"}"#,
            );

            // 2) 自动改同步后成功，直接带回 video_url
            let (mut stream, _) = listener.accept().unwrap();
            let headers = read(&mut stream);
            assert!(
                headers.to_lowercase().contains("x-dashscope-async: disable"),
                "回退时应带同步头：{headers}"
            );
            let body =
                format!(r#"{{"request_id":"r1","output":{{"video_url":"http://127.0.0.1:{port}/out.mp4"}}}}"#);
            reply(&mut stream, "200 OK", &body);

            // 3) 下载成片
            let (mut stream, _) = listener.accept().unwrap();
            read(&mut stream);
            let bytes: Vec<u8> = vec![0x00, 0x01, 0x02];
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.write_all(&bytes).unwrap();
        });

        let cfg = AiConfig {
            base_url: format!(
                "http://127.0.0.1:{port}/api/v1/services/aigc/video-generation/video-synthesis"
            ),
            model: "deployed-model".into(),
            api_key: Some("sk".into()),
            timeout_secs: 5,
        };
        let r = generate_video(&cfg, &vreq("一只猫")).expect("应自动回退到同步调用");
        assert_eq!(r.bytes, vec![0x00, 0x01, 0x02]);
        server.join().unwrap();
    }

    #[test]
    fn video_failing_task_is_a_failure() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let handle = |mut stream: std::net::TcpStream, body: &str| {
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
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).unwrap();
            };
            let (stream, _) = listener.accept().unwrap();
            handle(stream, r#"{"id":"v_bad","status":"queued"}"#);
            let (stream, _) = listener.accept().unwrap();
            handle(stream, r#"{"id":"v_bad","status":"failed","error":{"message":"content blocked"}}"#);
        });

        let cfg = AiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "m".into(),
            api_key: Some("sk".into()),
            timeout_secs: 5,
        };
        let err = generate_video(&cfg, &vreq("x")).unwrap_err().to_string();
        assert!(err.contains("视频生成失败"), "{err}");
        assert!(err.contains("content blocked"), "{err}");
        server.join().unwrap();
    }
    /// 端到端：起一个本地假端点，验证「拼请求 → 发出去 → 解响应」整条链路。
    ///
    /// 不走外网：测试要能在飞机上跑，也不能因为厂商接口抖动就红。
    /// 但必须真发一次——只测 `build_payload` 的话，header 拼错、body 没送出去
    /// 这类问题永远发现不了。
    #[test]
    fn chat_talks_to_a_local_openai_compatible_server() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());

            let mut content_len = 0usize;
            let mut auth = String::new();
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                let l = line.trim_end();
                if l.is_empty() {
                    break;
                }
                if l.to_lowercase().starts_with("content-length: ") {
                    content_len = l[16..].trim().parse().unwrap_or(0);
                }
                // reqwest/hyper 会把请求头名统一小写，这里大小写不敏感地匹配
                if l.to_lowercase().starts_with("authorization: ") {
                    auth = l[15..].trim().to_string();
                }
            }
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body).unwrap();

            let resp_body = r#"{"model":"fake-model","choices":[{"message":{"content":"可用"}}],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            (auth, String::from_utf8_lossy(&body).to_string())
        });

        let cfg = AiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "m".into(),
            api_key: Some("sk-xyz".into()),
            timeout_secs: 10,
        };
        let reply = chat(&cfg, &req("你好")).expect("本地端点应成功");
        assert_eq!(reply.text, "可用");
        assert_eq!(reply.usage.completion_tokens, 2);

        let (auth, body) = server.join().unwrap();
        assert_eq!(auth, "Bearer sk-xyz", "Key 必须走 Authorization 头");
        assert!(body.contains("\"model\":\"m\""), "{body}");
        assert!(body.contains("你好"), "提示词没送出去：{body}");
    }

    // ---------------------------------------------------- 工具调用（Agent）

    fn echo_tool() -> ToolSpec {
        ToolSpec {
            name: "fs_read".into(),
            description: "读文件".into(),
            parameters: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        }
    }

    #[test]
    fn tool_payload_includes_tools_only_when_present() {
        let msgs = vec![json!({ "role": "user", "content": "hi" })];
        let p = build_tool_payload("m", &msgs, &[echo_tool()], 0.2, None);
        assert_eq!(p["tool_choice"], "auto");
        let t = &p["tools"][0];
        assert_eq!(t["type"], "function");
        assert_eq!(t["function"]["name"], "fs_read");
        assert_eq!(t["function"]["parameters"]["type"], "object");
        assert!(p.get("max_tokens").is_none());

        // 没有工具时不要发 tools 空数组：部分端点会拒绝
        let p = build_tool_payload("m", &msgs, &[], 0.2, Some(64));
        assert!(p.get("tools").is_none());
        assert!(p.get("tool_choice").is_none());
        assert_eq!(p["max_tokens"], 64);
    }

    #[test]
    fn tool_reply_allows_empty_content_when_calling_tools() {
        let raw = r#"{"model":"m","choices":[{"message":{"role":"assistant","content":null,
            "tool_calls":[{"id":"c1","type":"function",
            "function":{"name":"fs_read","arguments":"{\"path\":\"/tmp/a\"}"}}]},
            "finish_reason":"tool_calls"}]}"#;
        let r = parse_tool_reply(raw).unwrap();
        assert!(r.content.is_empty());
        assert_eq!(r.tool_calls.len(), 1);
        assert_eq!(r.tool_calls[0].id, "c1");
        assert_eq!(r.tool_calls[0].name, "fs_read");
        assert!(r.tool_calls[0].arguments.contains("/tmp/a"));
        // 原样 message 必须带 tool_calls，回填历史不能丢
        assert_eq!(r.message["tool_calls"][0]["id"], "c1");
    }

    #[test]
    fn tool_reply_explains_empty_and_truncated_answers() {
        let empty = r#"{"choices":[{"message":{"role":"assistant","content":""},"finish_reason":"stop"}]}"#;
        let err = parse_tool_reply(empty).unwrap_err().to_string();
        assert!(err.contains("空内容"), "{err}");

        let cut = r#"{"choices":[{"message":{"role":"assistant","content":null},"finish_reason":"length"}]}"#;
        let err = parse_tool_reply(cut).unwrap_err().to_string();
        assert!(err.contains("max_tokens"), "{err}");

        let bad = r#"{"error":{"message":"tools not supported"}}"#;
        let err = parse_tool_reply(bad).unwrap_err().to_string();
        assert!(err.contains("tools not supported"), "{err}");
    }

    #[test]
    fn reasoning_models_are_recognized_by_name() {
        // 用户实际在用的两个：都会先想几千 token 再出 JSON
        assert!(is_reasoning_model("THUDM/GLM-Z1-9B-0414"));
        assert!(is_reasoning_model("deepseek-ai/DeepSeek-R1-0528-Qwen3-8B"));
        assert!(is_reasoning_model("deepseek-r1:7b"));
        assert!(is_reasoning_model("Qwen/QwQ-32B"));
        assert!(is_reasoning_model("o3-mini"));
        // 普通对话 / 指令模型不能被误判，否则会白换一次模型
        assert!(!is_reasoning_model("Qwen/Qwen2.5-7B-Instruct"));
        assert!(!is_reasoning_model("gpt-4o-mini"));
        assert!(!is_reasoning_model("THUDM/glm-4-9b-chat"));
        assert!(!is_reasoning_model("gpt-4.1"));
    }

    #[test]
    fn flow_override_only_on_known_endpoint() {
        // 硅基流动的 Key 通用全站：换成不思考的小模型是安全的
        let base = "https://api.siliconflow.cn/v1";
        assert_eq!(
            flow_model_override(base, "THUDM/GLM-Z1-9B-0414"),
            Some(FAST_FLOW_MODEL_SILICONFLOW)
        );
        // 已经在用快模型：不动
        assert_eq!(
            flow_model_override(base, FAST_FLOW_MODEL_SILICONFLOW),
            None
        );
        // 别的端点不猜模型名——猜错就是 404，比慢更糟
        assert_eq!(
            flow_model_override("https://api.openai.com/v1", "o3-mini"),
            None
        );
        assert_eq!(
            flow_model_override("http://localhost:11434/v1", "deepseek-r1:7b"),
            None
        );
    }
}
