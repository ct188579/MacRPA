//! AI 小助手：对话式搭建 / 排查工作流。
//!
//! 与 [`crate::ai`]（流程里的 AI 节点）的分工：那个是"流程的一环"，
//! 这个是"流程之外的人机协作层"。三件事：
//!
//! 1. **对话**：用户用一句中文说需求，助手给出中文回复，需要时直接产出流程
//!    （不再有"逐项确认 / 智能放行 / 自由执行"三档权限——生成流程是这个功能
//!    的主路径，拦一道确认只会让"我说一句话，你给我一条流程"变得拖沓）。
//!    协议仍是 `{"reply": "...", "action": {...} | null}`，解析失败整体降级成纯文本。
//!
//! 2. **自愈与语法复核**：`build_flow` 生成流程 JSON 后**必须**过
//!    [`Flow::validate`]，再把流程序列化、反序列化一遍确认语法真的没问题；
//!    有问题把清单喂回去让它自己改（最多两轮修复）——
//!    "生成 → 校验 → 带着报错重试"这个闭环让小模型也能稳定产出可用流程。
//!    用户指定保存路径时，落盘前还会再跑一次同样的复核。
//!
//! 3. **知识库**：回答"这个节点怎么用 / 为什么跑不通"时，从官网教程导出的
//!    一份 Markdown 手册（[`crate::docs_kb`]）里取最相关的几段塞进系统提示词。
//!    手册与 `docs-content/` 手动保持同步：流程格式、全部节点的字段与默认值、
//!    全部插件的安装参数与工具都在里面，所以助手答的是当前版本的文档，
//!    而不是模型记忆里的旧版本。
//!
//! OpenAI 兼容协议打底（OpenAI / 智谱 / DeepSeek / Ollama / Kimi…），
//! 换厂商就是换 `base_url`，见「设置 → AI」。流式输出走 SSE，
//! 思考过程（`reasoning_content`）与正文分开回调，界面能折叠展示。

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::ai::{self, AiConfig, ChatRequest};
use crate::custom_node::CustomNode;
use crate::docs_kb;
use crate::error::{CoreError, CoreResult};
use crate::flow::Flow;
use crate::paths;

/// 把文本里所有**顶层** JSON 对象的字节区间扫出来（字符串与转义感知）。
///
/// 不能用 `find('{')..rfind('}')` 代替：模型偶尔会把同一份 JSON 输出两遍
/// （一遍紧凑、一遍美化），从第一个 `{` 到最后一个 `}` 之间夹着两个对象，
/// 整段 `from_str` 必然失败——于是界面就把原始 JSON 当正文吐出来了。
/// 只能按括号深度把每个对象单独切出来。
///
/// 只认 ASCII 的 `{ } " \`，按字节遍历是安全的：这些字符不可能出现在
/// UTF-8 多字节序列的中间，切出来的边界一定落在字符边界上。
fn json_object_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut in_str = false;
    let mut escaped = false;

    for (i, &b) in text.as_bytes().iter().enumerate() {
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    start = i;
                }
                depth += 1;
            }
            b'}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        spans.push((start, i + 1));
                    }
                }
            }
            _ => {}
        }
    }
    spans
}

/// 解析模型输出里的一个 JSON 对象。
///
/// 模型经常不听 json_mode 的话：包 markdown 围栏、前面加一段闲话、
/// 甚至把同一份结果连写两遍。四级容错：直解 → 剥围栏 → 逐个顶层对象挑
/// （优先带 `reply` 的那个）→ 实在没有就报错，由调用方整段降级成纯文本。
fn parse_json_obj(text: &str) -> CoreResult<Json> {
    let t = text.trim();
    if let Ok(v) = serde_json::from_str::<Json>(t) {
        return Ok(v);
    }
    // 小模型常把 `reply` 里的换行 / 制表符原样吐出来，严格 JSON 会直接判非法。
    // 先修掉字符串内部的裸控制字符，再试一次；修不好就继续走下面的容错。
    let fixed = escape_control_chars(t);
    if let Ok(v) = serde_json::from_str::<Json>(&fixed) {
        return Ok(v);
    }
    let stripped = fixed
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if let Ok(v) = serde_json::from_str::<Json>(stripped) {
        return Ok(v);
    }

    // 逐对象切：带 reply 的第一份就是答案（重复输出时后面那份是同一内容的美化版）。
    // 没有 reply 的先留着，等整轮扫完还是没有再退而求其次。
    let mut fallback: Option<Json> = None;
    for (s, e) in json_object_spans(&fixed) {
        if let Ok(v) = serde_json::from_str::<Json>(&fixed[s..e]) {
            if v.get("reply").map(|r| r.is_string()).unwrap_or(false) {
                return Ok(v);
            }
            if fallback.is_none() {
                fallback = Some(v);
            }
        }
    }
    if let Some(v) = fallback {
        return Ok(v);
    }
    Err(CoreError::Other("输出不是合法 JSON".into()))
}

/// 把 JSON 字符串字面量里的裸换行 / 制表符转成转义形式。
///
/// 只在引号内部动手，字符串外的缩进、换行保持原样；已经转义过的 `\\n`
/// 由 `escaped` 标志跳过，不会二次转义。
fn escape_control_chars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut escaped = false;
    for c in s.chars() {
        if in_str {
            if escaped {
                out.push(c);
                escaped = false;
                continue;
            }
            match c {
                '\\' => {
                    out.push(c);
                    escaped = true;
                }
                '"' => {
                    in_str = false;
                    out.push(c);
                }
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        } else {
            if c == '"' {
                in_str = true;
            }
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------- 动作

/// 助手建议的一个动作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssistAction {
    /// 按需求生成一条新流程（直接创建，不再要用户二次确认）。
    ///
    /// 生成的流程一律落到用户的工作目录里——那是左侧目录树展示的东西。
    /// `path` 因此只剩"放进哪个子文件夹"的含义：模型给绝对路径时，
    /// 命令层会把它拉回工作目录（见 `Workspace::save_ai_flow`）。
    BuildFlow {
        requirement: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// 修复当前流程（需要流程与报错上下文，由运行面板触发）
    FixFlow { context: String },
    /// 只解释 / 诊断，不改任何东西
    Diagnose { context: String },
    /// 纯对话，没有动作
    #[serde(other)]
    Chat,
}

impl AssistAction {
    /// 界面按钮上的动词。
    pub fn label(&self) -> &'static str {
        match self {
            AssistAction::BuildFlow { .. } => "生成流程",
            AssistAction::FixFlow { .. } => "修复流程",
            AssistAction::Diagnose { .. } => "诊断",
            AssistAction::Chat => "对话",
        }
    }
}

// ---------------------------------------------------------------- 对话

/// 一轮对话记录（role: "user" | "assistant"）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct AssistantReply {
    pub text: String,
    pub action: AssistAction,
    pub usage: ai::Usage,
}

/// 对话系统提示词。
///
/// 三段拼起来：
/// 1. 身份 + 输出协议（仍然是 reply/action JSON，流式解码后才好逐字显示）；
/// 2. 什么时候该直接建流程——用户说"帮我做一个…"就是命令，不再问确认；
/// 3. 教程摘录（[`docs_kb::excerpts`] 按本轮消息检索），让"这个字段怎么填"
///    这类问题答案来自当前版本文档。
fn chat_system_prompt(message: &str) -> String {
    let docs = docs_kb::excerpts(message, 3600);
    let docs_block = if docs.is_empty() {
        String::new()
    } else {
        format!("\n\n## 产品文档摘录（回答时优先依据这里，别凭记忆编）\n{docs}")
    };
    format!(
        "你是 MacRPA（macOS 桌面 RPA 工具）的内置 AI小助手。用户会用中文跟你聊自动化需求。\
只输出一个 JSON 对象，格式：\
{{\"reply\":\"给用户看的中文回复（可以用 markdown 列表和代码）\",\"action\":null 或 {{...}}}}\
。**整条回复只能有这一个对象**：不要重复输出、不要前后加说明、不要在 JSON 之外再写一遍正文。\
action 只能是三种：\
1) build_flow：{{\"type\":\"build_flow\",\"requirement\":\"可直接执行的完整需求\",\"path\":null}}——\
用户说「帮我做一个 / 搭一条 / 写个工作流 / 把这个自动化」时就给这个 action，不要反问确认；\
requirement 要补齐触发方式、数据来源、输出位置等细节，生成器会直接照它出流程。\
生成的流程会自动存进用户左侧的「工作目录」，所以 path 一律给 null；\
只有用户明确说要放进某个子文件夹（如「放到报表文件夹里」）时，path 才填那个文件夹名（如 \"报表\"）。\
**不要写绝对路径、不要写 ~/Desktop、不要自己编文件名**——文件落在哪儿由工作目录决定，\
写到工作目录外面用户在左侧就看不到，会以为你根本没生成。\
2) fix_flow：{{\"type\":\"fix_flow\",\"context\":\"失败情况\"}}——用户要你修当前流程时。\
3) diagnose：{{\"type\":\"diagnose\",\"context\":\"报错\"}}——只想解释原因时。\
用户只是提问、闲聊、查用法时 action 为 null。\
**没给 action 就绝对不要说「已生成 / 已创建 / 已搭好 / 已修复」**——\
用户会照着这句话去画布上找一个根本不存在的流程。\
给了 build_flow 也**别用完成式**：这一轮只是把需求转给生成器，流程还没建出来，\
说「我来搭这条流程，生成要几十秒」就够了，建好与否由界面告诉用户。\
回答节点用法、字段含义、报错排查时要具体：点名节点、给出字段值示例，不要泛泛而谈。{docs_block}"
    )
}

/// 小助手单轮的输出预算。
///
/// 推理模型（deepseek-flash / R1 / GLM-Z1 这类）的 `reasoning_content`
/// **也计入 max_tokens**：同一个 2000 的预算，普通模型能说两千字，
/// 深度思考的模型可能全花在思考上、正文一个字不剩（finish_reason=length）。
/// 所以起步 2000，撞到截断就翻倍重来，上限 16000——不直接把起步值调高，
/// 是因为部分端点（如 GLM-4-Flash）的输出上限只有 4095，开口就要 8000 会 400。
const CHAT_BUDGET_MIN: u32 = 2000;
const CHAT_BUDGET_CAP: u32 = 16000;

fn chat_request<'a>(
    system: &'a str,
    history: &[ChatTurn],
    message: &'a str,
    model: Option<&'a str>,
    images: &[String],
) -> ChatRequest<'a> {
    ChatRequest {
        system: Some(system),
        user: message,
        history: history
            .iter()
            .map(|t| (t.role.clone(), t.content.clone()))
            .collect(),
        json_mode: true,
        model,
        temperature: Some(0.3),
        max_tokens: Some(2000),
        images: images.to_vec(),
        extra: None,
    }
}

/// 聊一轮（非流式）。前端优先用 [`chat_stream`]；这条路径是流式失败后的兜底。
///
/// `images` 是本轮要一起发过去的图片（data URL）。用户贴截图问"这个界面怎么点"，
/// 只有文字模型是看不到按钮在哪的。
pub fn chat(
    cfg: &AiConfig,
    history: &[ChatTurn],
    message: &str,
    model: Option<&str>,
    images: &[String],
) -> CoreResult<AssistantReply> {
    let system = chat_system_prompt(message);
    let mut budget = CHAT_BUDGET_MIN;
    loop {
        let mut req = chat_request(&system, history, message, model, images);
        req.max_tokens = Some(budget);
        match ai::chat(cfg, &req) {
            Ok(reply) => {
                let (text, action) = parse_assistant_reply(&reply.text);
                return Ok(AssistantReply {
                    text,
                    action,
                    usage: reply.usage,
                });
            }
            // 预算被思考吃光：翻倍再问一次（见 CHAT_BUDGET_MIN 的说明）
            Err(e) if ai::is_truncated(&e) && budget < CHAT_BUDGET_CAP => {
                budget = (budget * 2).min(CHAT_BUDGET_CAP);
            }
            Err(e) => return Err(e),
        }
    }
}

/// 流式增量回调里的通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// 推理模型的思考过程（界面折叠展示）
    Reasoning,
    /// 给用户看的正文（已经解码，不再是 JSON 片段）
    Text,
}

/// 聊一轮（流式）。正文从 `{"reply":"…"}` 里逐字解出来，思考过程原样透传。
///
/// 模型输出是 JSON，直接推给界面会看到 `{\"reply\":\"好` 这种碎片；
/// 所以这里一边收原始增量、一边用 [`partial_reply_text`] 做前缀解码，
/// 只把"新增的中文"回调出去。JSON 里其他字段（action）在收完后统一解析。
pub fn chat_stream<F>(
    cfg: &AiConfig,
    history: &[ChatTurn],
    message: &str,
    model: Option<&str>,
    images: &[String],
    mut emit: F,
) -> CoreResult<AssistantReply>
where
    F: FnMut(StreamKind, &str),
{
    let system = chat_system_prompt(message);
    let mut budget = CHAT_BUDGET_MIN;
    loop {
        let mut req = chat_request(&system, history, message, model, images);
        req.max_tokens = Some(budget);
        match stream_once(cfg, &req, &mut emit) {
            // 预算被思考吃光（正文还没开始就 length）：翻倍再流一次。
            // 上一轮已经推出去的思考内容会保留在界面上，第二轮接着补正文，
            // 比"思考完了却什么都没说"更可接受。
            Err(e) if ai::is_truncated(&e) && budget < CHAT_BUDGET_CAP => {
                budget = (budget * 2).min(CHAT_BUDGET_CAP);
            }
            other => return other,
        }
    }
}

fn stream_once<F>(
    cfg: &AiConfig,
    req: &ChatRequest<'_>,
    emit: &mut F,
) -> CoreResult<AssistantReply>
where
    F: FnMut(StreamKind, &str),
{
    let mut raw = String::new();
    let mut emitted_chars = 0usize;
    let mut plain_emitted = 0usize;

    // 思考通道：标签可能被拆成两段增量（`<thi` + `nk>`）到达，先发出去就再也
    // 收不回来。所以每次都基于"已累积的整段思考"重新算清洗结果，并且故意压住
    // 末尾十几个字符——比任意标签都长，够把半截标签挡住；流结束时再补发。
    const THINK_TAG_HOLD: usize = 12;
    let mut reasoning_raw = String::new();
    let mut reasoning_sent = 0usize;

    let reply = ai::chat_stream(cfg, req, |chunk| {
        if !chunk.reasoning.is_empty() {
            reasoning_raw.push_str(&chunk.reasoning);
            let cleaned: Vec<char> = strip_think_tags(&reasoning_raw).chars().collect();
            let upto = cleaned.len().saturating_sub(THINK_TAG_HOLD);
            if upto > reasoning_sent {
                let delta: String = cleaned[reasoning_sent..upto].iter().collect();
                reasoning_sent = upto;
                emit(StreamKind::Reasoning, &delta);
            }
        }
        if chunk.content.is_empty() {
            return;
        }
        raw.push_str(&chunk.content);

        // 端点忽略 json_mode、直接吐纯文本：原样当正文流出去
        let looks_like_json = raw.trim_start().starts_with('{') || raw.contains("\"reply\"");
        if !looks_like_json {
            let chars: Vec<char> = raw.chars().collect();
            if chars.len() > plain_emitted {
                let delta: String = chars[plain_emitted..].iter().collect();
                plain_emitted = chars.len();
                emit(StreamKind::Text, &delta);
            }
            return;
        }

        let decoded = partial_reply_text(&raw);
        let chars: Vec<char> = decoded.chars().collect();
        if chars.len() > emitted_chars {
            let delta: String = chars[emitted_chars..].iter().collect();
            emitted_chars = chars.len();
            emit(StreamKind::Text, &delta);
        }
    })?;

    // 流结束：把压住的尾巴补上（否则思考区最后十来个字永远是缺的）
    let cleaned: Vec<char> = strip_think_tags(&reasoning_raw).chars().collect();
    if cleaned.len() > reasoning_sent {
        let tail: String = cleaned[reasoning_sent..].iter().collect();
        emit(StreamKind::Reasoning, &tail);
    }

    let (text, action) = parse_assistant_reply(&reply.text);
    Ok(AssistantReply {
        text,
        action,
        usage: reply.usage,
    })
}

/// 去掉模型自带的思考标签（`<think>` / `<thinking>`，含闭合形式）。
///
/// 推理模型（GLM-Z1 这类）在 `reasoning_content` 里会把标签一起吐出来，
/// 流式拼接后折叠区第一行就成了 `<think>`。标签只有这几种固定写法，
/// 整串替换比按位置解析省事，也不会误伤正文——正文里真要写 `<think>`
/// 这种字面量，`reply` 里的反引号代码块会把它挡住，代价可以接受。
fn strip_think_tags(s: &str) -> String {
    let mut out = s.to_string();
    for tag in [
        "<think>",
        "</think>",
        "<thinking>",
        "</thinking>",
        "<|start_of_thought|>",
        "<|end_of_thought|>",
    ] {
        if out.contains(tag) {
            out = out.replace(tag, "");
        }
    }
    out.trim_start().to_string()
}

/// 从"还没收完的整段 JSON"里解出 `reply` 字段当前能确定的前缀。
///
/// 只在 `"reply"` 出现后才开始解码；转义序列不完整（比如只收到 `\u4e`）
/// 就停在那里，等下一段增量补齐——半截 unicode 直接显示会变成乱码。
/// 找不到 reply 字段（模型把回复写成纯文本）返回空串。
fn partial_reply_text(raw: &str) -> String {
    let Some(key) = raw.find("\"reply\"") else {
        return String::new();
    };
    let rest = &raw[key + "\"reply\"".len()..];
    let Some(colon) = rest.find(':') else {
        return String::new();
    };
    let rest = &rest[colon + 1..];
    let Some(start) = rest.find('"') else {
        return String::new();
    };
    let body = &rest[start + 1..];

    let mut out = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => {
                let Some(esc) = chars.next() else { break };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::new();
                        for _ in 0..4 {
                            match chars.next() {
                                Some(h) => hex.push(h),
                                None => return out, // 4 位没凑齐：等下一段
                            }
                        }
                        match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            Some(ch) => out.push(ch),
                            None => return out,
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// 解析模型输出。模型不听话（回了纯文本 / 包了 markdown 围栏 / action 写错）都要兜住：
/// JSON 解析失败先尽量把 `reply` 的开头捞出来，捞不到才整段当文本——聊天体验
/// 挂掉比动作没触发糟糕得多。
pub fn parse_assistant_reply(text: &str) -> (String, AssistAction) {
    let Ok(v) = parse_json_obj(text) else {
        // 整段 JSON 坏掉（常见于输出被 max_tokens 截断）时，别把半截协议原文
        // 当正文展示：`reply` 字段的开头往往已经能解出来，捞它比展示 `{"reply":"…`
        // 体面得多；捞不到才退回整段文本。
        let recovered = partial_reply_text(text).trim().to_string();
        if !recovered.is_empty() {
            return (strip_think_tags(&recovered), AssistAction::Chat);
        }
        return (text.trim().to_string(), AssistAction::Chat);
    };
    let reply = v
        .get("reply")
        .and_then(|r| r.as_str())
        .map(|s| strip_think_tags(s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| text.trim().to_string());

    let action = match v.get("action") {
        Some(Json::Null) | None => AssistAction::Chat,
        Some(a) => match a.get("type").and_then(|t| t.as_str()) {
            Some("build_flow") => AssistAction::BuildFlow {
                requirement: a
                    .get("requirement")
                    .and_then(|r| r.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                path: a
                    .get("path")
                    .and_then(|r| r.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            },
            Some("fix_flow") => AssistAction::FixFlow {
                context: a
                    .get("context")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            },
            Some("diagnose") => AssistAction::Diagnose {
                context: a
                    .get("context")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            },
            _ => AssistAction::Chat,
        },
    };
    (reply, action)
}

// ---------------------------------------------------------------- 流程生成 / 修复

#[derive(Debug, Clone)]
pub struct FlowProposal {
    /// 给用户看的说明（做了什么、怎么设计的）
    pub explanation: String,
    pub flow: Flow,
    /// 校验问题清单；为空 = 可以直接用
    pub issues: Vec<String>,
}

/// 供模型参考的节点目录：只列生成流程真正需要的字段。
/// 每个节点一行，字段名与 serde 严格一致——模型抄错一个下划线，
/// 反序列化就整体失败，所以这份目录是整个功能的可靠性地基。
const NODE_CATALOG: &str = r#"## 节点类型（type 字段，snake_case）

界面：click{target,button:left|right|middle,count} | type_text{target,text,clear_first} | read_text{target,into} | press{target} | scroll{target,delta} | key{combo:"cmd+s"|return|tab|down,count} | wait_for{target,state:exists|not_exists|enabled|value_changed,timeout_ms} | assert{target,state}
数据：set_var{name,value:{type:str|int|float|bool,value:…}} | compute{name,expr} | table_transform{source,op:filter|sort|dedupe|select|group|join,condition,column,columns,ascending,agg:count|sum|avg|min|max,value_column,other,right_column,into}（source 是表格变量名；filter 的 condition 用 $row.列名 引用当前行，如 "$row.金额 > 90"；group 用 column+agg+value_column；join 用 column+other+columns）
  ↳ 注：Excel / Word / PDF 的读写**没有独立节点**，一律用 mcp_call 调内置插件——server 填 "office-excel"（excel_info/excel_read/excel_write/excel_append/excel_set_cells）、"office-word"（word_info/word_read/word_write/word_replace）、"office-pdf"（pdf_info/pdf_extract/pdf_merge/pdf_split/pdf_create）。**word_write 和 pdf_create 的内容参数叫 `markdown`（不是 text）**，必填 `path` + `markdown`。写 Excel 典型写法：{"server":"office-excel","tool":"excel_write","args":"{\"path\":\"~/Downloads/结果.xlsx\",\"sheet\":\"Sheet1\",\"rows\":\"$rows\"}","into":"saved"}。excel_read 存下来的变量是 {rows,records,row_count}：rows 是含表头的二维数组（写回去能原样往返），records 是 {列名:值} 对象数组（遍历用它，$row.姓名 才有效，所以 loop.over 要填 "sheet.records"）。
控制流：condition{left,op:eq|ne|gt|ge|lt|le|contains|starts_with|is_empty|is_not_empty,right}（出边 label true/false）| loop{count,over,body_entry}（body 边 label body）| wait_until{expr,timeout_ms:30000,interval_ms:200}（expr 为真就继续，用于等文件出现/变量变化，比固定 sleep 稳）| break | continue | parallel{flows:["流程id",…]}（最多 8 条已保存流程同时跑，全部结束才继续；分支变量各跑各的副本，按声明顺序合并，同名以后者为准）
系统：shell{program,args,into} | apple_script{script,into} | http{method,url,body,headers:["Name: Value"],into,timeout_secs,save_to,mode:"request"|"sse",max_events} | websocket{url,message,max_messages,timeout_secs,into}（收到的消息是 JSON 数组 [{"kind":"text","text":"…"}]） | ssh{host,port:22,user,password,command,timeout_secs:30,into}（远端跑命令，stdout 进 into；密码留空走密钥认证） | open_app{bundle_id,path,wait_ms,wait_window_secs:10,into}（wait_window_secs 是等窗口画出来的上限，0=不等） | file_op{op:copy|move|delete|mkdir,from,to} | clipboard{action:get|set|clear,text,into} | sys_control{action:volume_get|volume_set|mute_on|mute_off|brightness_up|brightness_down|lock|dark_on|dark_off,value,into} | keep_awake{seconds:"1800",keep_display:true} | power{action:display_sleep|sleep|shutdown|restart|logout,delay_secs:"0"}（delay_secs 填秒数则节点立刻返回、到点才息屏/关机，上限 86400） | mac_util{action:empty_trash|trash|zip|unzip|tar_gz|untar_gz|reveal,input,output,into} | file_diff{action:snapshot|compare,dir,baseline,into} | screenshot{into,path,region,target:file|clipboard,delay_secs,display,cursor}（path 留空 = 落临时目录；要长期保留就填绝对路径或 ~/…，支持 $变量，父目录自动建，只填目录会自动起名；target=clipboard 时不产生文件） | ocr{path,langs:"zh-Hans,en-US",fast,into,lines_into} | window{action:activate|raise|move|resize|move_resize|maximize|fullscreen|unfullscreen|minimize|close|info,app,x,y,w,h,title,into}（app 填 bundle id 或应用名；move/resize 要填对应坐标） | sys_info{what:all|front_app|battery|disk|memory|wifi|screen,into}（结果按 $into.键 取，如 $sys.disk.free_gb）
Android：android{action:launch|tap|type|swipe|key|read_text|screenshot,device,package,by:text|resource_id|content_desc|coordinate,selector,text,x,y,x2,y2,duration_ms,keycode,path,into}（ADB 控制 Android 设备；device 填 `adb devices` 显示的 serial，USB 调试需在手机上授权；type 使用 `adb input text`，中文/表情支持有限；游戏或自绘页面可用坐标点击；read_text 结果写入 into）
人机协作：notify{title,body}（macOS 本地通知）| bark{key,title,body,group,url,level,sound}（推到 iPhone；key/group/sound/level 留空 = 用设置页「通知」里的默认值，生成流程时优先留空）| webhook{channel,title,body}（推到企业微信 / 飞书 / Slack 群机器人。**channel 一律填 null**——通道 id 是用户本机配置，你拿不到，用户会在属性面板里自己选。**不要把 webhook 地址写进流程**，它是凭证）| human{message,timeout_ms}
数据库：database{kind:sqlite|mysql|postgresql|mongo,conn,user,password,action:query|exec,sql,into}（mongo 的 sql 填 mongosh 表达式，如 db.users.find({age:{$gt:18}})，连接填 host:port/库名）
AI：ai{system,prompt,input,into,json,model} | ai_image{prompt,model,size,into}（model 留空 = 设置里的生图模型） | ai_video{prompt,model,duration,size,poll_secs,into}（model 留空 = 设置里的视频模型） | vision{prompt,image,into,click,model,timeout_secs:60}（image 留空则现截一张全屏，模型返回 {found,x,y,text}；click=true 直接点；模型必须支持图片输入） | vector_store{mode:write|query,kb,text,into,top_k:4}（本地向量知识库：write 把 text 向量化后存进库 kb；query 检索最相关的 top_k 条，结果存成 [{text,score}]，把命中的文本拼进 ai 节点的 prompt 就是知识库问答）
Agent：agent{goal,context,tools,max_steps,allow_destructive,model,temperature,json,into,trace_into}（一个节点内跑完「模型 → 调工具 → 观察 → 再模型」，goal / context 支持 $变量；tools 每行一个「服务.工具」或「服务.*」，内置工具 builtin.http_get / file_read / ax_query / screenshot 只读，builtin.click / type_text / key / open_app 必须逐个点名并把 allow_destructive 设 true——builtin.* 只展开只读的四个。**操作界面时不要输出坐标**：先 builtin.ax_query 拿到 role / title / identifier，再把同样的条件交给 builtin.click / type_text。tools 留空 = 纯推理）
浏览器：browser_open{browser,headless,port,url,keep_open}（browser 留空 = Chrome 系；填 safari 走系统自带的 safaridriver，需用户先执行一次 sudo safaridriver --enable；Safari 没有无头模式，也不支持 browser_network 抓包和 browser_form 的 iframe）| browser_navigate{url,timeout_ms} | browser_click{selector} | browser_type{selector,text,captcha}（captcha 填验证码元素的选择器就自动 OCR 并填入 selector） | browser_wait{selector,state:visible|exists|hidden|gone,timeout_ms} | browser_extract{row,columns:"列名: css @属性",into,limit} | browser_network{action:start|read|stop,wait_ms,into,filter} | browser_download{trigger,dir,into,timeout_ms} | browser_form{action:select|upload|hover|iframe|main,selector,value} | browser_tab{by:first|last|index|title|url|new,value} | browser_read{selector,into} | browser_eval{js,into} | browser_screenshot{path}
扩展：mcp_call{server,tool,args,into,save_to}（save_to 可选：把工具返回的文本落盘，markitdown 的 convert_to_markdown 用它把 Markdown 存成 .md；调 MCP 插件：office-excel / office-word / office-pdf 是编译进主程序的官方插件，在插件市场点一次「安装」就能用，不需要 Node/Python；Notion 等第三方服务要先在插件市场装成 MCP 插件。args 是 JSON 字符串，整串的 "$变量" 会替换成真实值，表格变量会变成数组） | custom{node,其它字段平铺}（用户自定义节点：node 填清单里的 id，其余字段按清单里该节点的 fields 平铺在节点上，例如 {"type":"custom","node":"erp_stock","sku":"A1","out":"stock"}。**id 是用户本机配置，你只能填用户自己列出来的那几个**——编一个不存在的 id，跑起来会直接报「不在清单里」） | notion{action:query_db|create_page|append_blocks|retrieve,token,target,payload,into}（已从前端面板移除，保留仅兼容旧流程；新流程建议走 mcp_call） | free_api{api,params:["name=value"],into,save_to}（9 个免鉴权接口 + 1 个 ALAPI 会员接口，api 可选 hash/captcha/qrcode/password/mock/picsum/ping/mgc/bing/video_parse（video_parse 需 ALAPI Token）；qrcode/picsum 返回图片必须给 save_to 如 /tmp/qr.png；参数按接口填，如 hash→type=md5,text=内容；qrcode→text；picsum→width,height；ping→url；mgc→msg；video_parse→url） | img_base64{source,data_uri,into}（把本地图片或图片网址转成 base64，本地算不经第三方；data_uri=true 加 data:image/png;base64, 前缀，可直接塞进 <img src> / Markdown） | email_send{account,to,cc,subject,body,html,attachments} | email_read{account,mailbox,query,limit,into,body_into}

## target 结构（界面节点的 target 字段）

{"description":"提交按钮","app":null,"selector":{"candidates":[{"kind":"role_and_title","role":"AXButton","title":"按钮文案"}],"min_score":0.75,"min_margin":0.15}}

## 完整流程示例

{"id":"demo","name":"示例","description":"说明","variables":[],"entry":"n1",
 "nodes":[
  {"id":"n1","label":"设变量","type":"set_var","name":"kw","value":{"type":"str","value":"发票"}},
  {"id":"n2","label":"打开备忘录","type":"open_app","bundle_id":"com.apple.Notes","wait_ms":5000},
  {"id":"n3","label":"通知","type":"notify","title":"完成","body":"关键词 $kw"}
 ],
 "edges":[{"from":"n1","to":"n2"},{"from":"n2","to":"n3"}],
 "triggers":[{"type":"manual"}]}"#;

/// 用户已装的自定义节点清单，拼进提示词。
///
/// 不给这段的后果：模型要么完全不会用自定义节点（用户明明装好了，生成的流程还是绕远路），
/// 要么自己编一个 id（跑起来报「不在清单里」）。所以「有」和「没有」都要说清楚——
/// 空表时明确禁止，比不说更有效。
fn custom_block(custom: &[CustomNode]) -> String {
    if custom.is_empty() {
        return "\n\n## 自定义节点\n用户当前没有安装任何自定义节点，\
                不要生成 type 为 custom 的节点。"
            .to_string();
    }
    let mut s = String::from(
        "\n\n## 用户已装的自定义节点（只能用这些 id，不许编）\n\
         形状：{\"type\":\"custom\",\"node\":\"<id>\",<该节点的字段平铺在这里>}。\
         字段值支持 $变量。exec.into 指定的变量名见下面每个节点的「产出」。\n",
    );
    for c in custom {
        s.push_str(&format!("- {}（{}）", c.id, c.label));
        if !c.description.is_empty() {
            s.push_str(&format!("：{}", c.description));
        }
        let fields: Vec<String> = c
            .fields
            .iter()
            .map(|f| {
                format!(
                    "{}{}:{}",
                    f.key,
                    if f.required { "*" } else { "" },
                    f.kind
                )
            })
            .collect();
        if !fields.is_empty() {
            s.push_str(&format!("；字段 {}", fields.join(", ")));
        }
        if c.is_destructive() {
            s.push_str("；【写操作】");
        }
        s.push('\n');
    }
    s
}

fn flow_system_prompt(requirement: &str, custom: &[CustomNode]) -> String {
    let notes = docs_kb::node_notes(requirement, 2400);
    let docs_block = if notes.is_empty() {
        String::new()
    } else {
        format!("\n\n## 相关教程摘录（字段含义以这里为准）\n{notes}")
    };
    let custom_section = custom_block(custom);
    format!(
        "你是 MacRPA 的流程生成器。根据需求生成一条 macOS 自动化流程，只输出一个 JSON 对象：\
{{\"explanation\":\"中文说明（怎么实现的、用在哪）\",\"flow\":{{流程 JSON}}}}。\
要求：\
1. flow 的结构是 {{id,name,description,variables,entry,nodes,edges,triggers}}；\
2. id 用小写字母数字连字符；每个节点有唯一 id 和中文 label；entry 指向第一个节点；\
3. edges 是 [{{\"from\":\"节点id\",\"to\":\"节点id\"}}]，线性流程一条边接一条；\
4. 界面节点的 target 用 role_and_title 候选；open_app 的 bundle_id 不确定时用 com.apple. 开头系统应用或留空走 path；\
5. 变量引用写 $名字；不确定的字段就省略，不要编造字段名；\
6. 常见系统 bundle_id：备忘录 com.apple.Notes、访达 com.apple.finder、终端 com.apple.Terminal、\
Safari com.apple.Safari、文本编辑 com.apple.TextEdit、计算器 com.apple.calculator；\
7. 输出必须是严格 JSON：不要注释、不要尾逗号、不要用省略号占位，字符串里的引号要转义——\
这份 JSON 会被直接解析成流程文件，语法错一点就整条渲染失败。\n\n{NODE_CATALOG}{docs_block}{custom_section}"
    )
}

/// 流程 JSON 的完整复核：结构校验 + 序列化往返。
///
/// `Flow::validate` 只查引用关系，查不出"某个节点字段的类型写错了"——
/// 那种错误在反序列化时才炸，而流程文件是用户会存下来、下次再打开的，
/// 落到盘上才发现就晚了。所以生成后、落盘前都跑一遍这个。
pub fn check_flow_json(flow: &Flow) -> Vec<String> {
    let issues = validate_issues(flow);
    if !issues.is_empty() {
        return issues;
    }
    let text = match serde_json::to_string_pretty(flow) {
        Ok(s) => s,
        Err(e) => return vec![format!("流程无法序列化为 JSON：{e}")],
    };
    // 往返一次：能读回来才算语法真的没问题
    match serde_json::from_str::<Flow>(&text) {
        Ok(_) => Vec::new(),
        Err(e) => vec![format!("流程 JSON 语法复核失败（直接打开会渲染失败）：{e}")],
    }
}

/// 把流程写成用户指定路径的文件。
///
/// 三条硬约束，都是为了"用户指定工作流文件"这个场景不翻车：
/// 1. 写盘前复核语法，有问题直接拒绝——宁可不写，也不留一个打不开的文件；
/// 2. `~` 展开成家目录（用户在聊天里写 `~/Desktop/a.json` 是常态）；
/// 3. 先写临时文件再 rename，中途失败不会留下半截 JSON。
pub fn save_flow_file(flow: &Flow, path: &str) -> CoreResult<String> {
    let issues = check_flow_json(flow);
    if !issues.is_empty() {
        return Err(CoreError::Other(format!(
            "流程语法复核未通过，未写文件：{}",
            issues.join("；")
        )));
    }
    let target = paths::expand_tilde(path.trim());
    if target.trim().is_empty() {
        return Err(CoreError::Other("保存路径为空".into()));
    }
    let body = serde_json::to_string_pretty(flow)
        .map_err(|e| CoreError::Other(format!("流程序列化失败：{e}")))?;

    let dest = std::path::PathBuf::from(&target);
    if let Some(dir) = dest.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::Other(format!("建目录失败 {}：{e}", dir.display())))?;
        }
    }
    let tmp = dest.with_extension(format!(
        "{}.tmp{}",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("json"),
        std::process::id()
    ));
    std::fs::write(&tmp, body)
        .map_err(|e| CoreError::Other(format!("写临时文件失败 {}：{e}", tmp.display())))?;
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        CoreError::Other(format!("保存流程文件失败 {}：{e}", dest.display()))
    })?;
    Ok(target)
}


/// 从模型输出里提取（说明, 流程）。flow 缺 id/entry 等字段时补默认值，
/// 但 nodes 为空就无能为力了——那是真生成失败。
pub fn extract_flow(text: &str) -> CoreResult<(String, Flow)> {
    let v = parse_json_obj(text)?;
    // 模型有时把流程对象直接放在顶层而不是 "flow" 字段里，两种都接
    let flow_json = if v.get("nodes").is_some() {
        v.clone()
    } else {
        v.get("flow").cloned().ok_or_else(|| {
            crate::error::CoreError::Other("模型输出里没有 flow 字段".into())
        })?
    };
    let explanation = v
        .get("explanation")
        .and_then(|e| e.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let mut flow: Flow = serde_json::from_value(flow_json)
        .map_err(|e| crate::error::CoreError::Other(format!("流程 JSON 不合法：{e}")))?;
    if flow.id.trim().is_empty() {
        flow.id = format!("ai-{}", uuid::Uuid::new_v4().simple());
    }
    if flow.name.trim().is_empty() {
        flow.name = "AI 生成的流程".into();
    }
    if flow.entry.trim().is_empty() {
        flow.entry = flow.nodes.first().map(|n| n.id.clone()).unwrap_or_default();
    }
    if flow.triggers.is_empty() {
        flow.triggers = vec![crate::flow::Trigger::Manual];
    }
    Ok((explanation, flow))
}

/// 流程的可用性问题清单。`Flow::validate` 管结构，这里管"能跑但会坑"的部分。
pub fn validate_issues(flow: &Flow) -> Vec<String> {
    let mut issues = Vec::new();
    if let Err(e) = flow.validate() {
        issues.push(e.to_string());
        return issues;
    }
    for n in &flow.nodes {
        if let crate::flow::NodeKind::Placeholder { note } = &n.kind {
            issues.push(format!(
                "节点「{}」用了未实现类型 placeholder（{note}），换成具体节点",
                n.label
            ));
        }
        // 自定义节点没填 id：引擎会报「自定义节点「」不在清单里」，
        // 那个空引号对用户毫无信息量，在这里就点出来。
        if let crate::flow::NodeKind::Custom { node, .. } = &n.kind {
            if node.trim().is_empty() {
                issues.push(format!(
                    "节点「{}」是自定义节点但没填 node（清单里的 id），\
                     到「设置 → 自定义节点」里查一下 id 再填",
                    n.label
                ));
            }
        }
        // 界面动作却没给定位候选：跑起来必然 ElementNotFound
        if let Some(t) = n.kind.target() {            if t.selector.candidates.is_empty() {
                issues.push(format!(
                    "界面节点「{}」没有定位候选（selector.candidates 为空），\
                     运行时会报「找不到元素」。请补 role_and_title 候选",
                    n.label
                ));
            }
        }
    }
    issues
}

/// 生成/修复流程的输出是一整份 JSON，比普通对话长得多。
///
/// 免费端点和推理模型偶尔会把整份预算花在"思考"上，正文一个字都不剩
/// （finish_reason=length、content 为空）。这时翻倍预算再要一次，
/// 比把"生成失败"直接甩给用户有用——实测同一条需求的小流程并不需要
/// 超过 4000，第二次几乎都能出结果。
fn chat_flow(cfg: &AiConfig, system: &str, user: &str) -> CoreResult<ai::AiReply> {
    const BASE: u32 = 4000;
    const CAP: u32 = 16000;
    let mut budget = BASE;
    loop {
        let req = ChatRequest {
            system: Some(system),
            user,
            history: Vec::new(),
            json_mode: true,
            model: None,
            temperature: Some(0.2),
            max_tokens: Some(budget),
            images: Vec::new(),
            extra: None,
        };
        match ai::chat(cfg, &req) {
            Err(e) if ai::is_truncated(&e) && budget < CAP => budget = (budget * 2).min(CAP),
            other => return other,
        }
    }
}

/// 按需求生成流程。带两轮自愈：产出过不了校验（字段类型错、边悬空、
/// JSON 语法坏掉）时，把问题清单拼回提示词再要一次——
/// 多数小错误一轮就能改好，剩下的第二轮兜底。
///
/// `custom` 是用户已装的自定义节点：只用来告诉模型「有哪些 id 可用」，
/// 不参与校验（清单坏了也不该拦住生成，跑的时候才点名）。
pub fn build_flow(cfg: &AiConfig, requirement: &str, custom: &[CustomNode]) -> FlowProposal {
    let system = flow_system_prompt(requirement, custom);
    let mut user = requirement.to_string();
    let mut best: Option<(String, Flow, Vec<String>)> = None;

    for _ in 0..3 {
        let reply = match chat_flow(cfg, &system, &user) {
            Ok(r) => r,
            Err(e) => {
                return FlowProposal {
                    explanation: String::new(),
                    flow: Flow::new("ai-failed", "生成失败"),
                    issues: vec![format!("调用 AI 失败：{e}")],
                };
            }
        };
        match extract_flow(&reply.text) {
            Ok((explanation, flow)) => {
                let issues = check_flow_json(&flow);
                if issues.is_empty() {
                    return FlowProposal {
                        explanation,
                        flow,
                        issues,
                    };
                }
                best = Some((explanation, flow, issues.clone()));
                user = format!(
                    "{requirement}\n\n你上一轮生成的流程有这些问题，请修正后重新输出完整 JSON：\n- {}",
                    issues.join("\n- ")
                );
            }
            Err(e) => {
                best = Some((
                    String::new(),
                    Flow::new("ai-failed", "生成失败"),
                    vec![e.to_string()],
                ));
                user = format!(
                    "{requirement}\n\n你上一轮的输出无法解析（{e}）。\
                     请只输出一个 JSON 对象，不要加任何解释文字或 markdown 代码块，\
                     并确保 JSON 语法完整、没有尾逗号和省略号。"
                );
            }
        }
    }

    let (explanation, flow, issues) = best
        .unwrap_or_else(|| {
            (
                String::new(),
                Flow::new("ai-failed", "生成失败"),
                vec!["未知错误".into()],
            )
        });
    FlowProposal {
        explanation,
        flow,
        issues,
    }
}

/// 修复流程。`failure` 是给人看的失败摘要（节点名 + 报错 + 状态）。
/// 同样带自愈重试，且修完必须通过完整的 JSON 复核（含语法往返）。
pub fn fix_flow(
    cfg: &AiConfig,
    flow: &Flow,
    failure: &str,
    custom: &[CustomNode],
) -> FlowProposal {
    let original =
        serde_json::to_string_pretty(flow).unwrap_or_else(|_| "{}".to_string());
    let system = flow_system_prompt(failure, custom);
    let mut user = format!(
        "下面这条流程运行失败了。请诊断原因，修好它，并输出完整的修复后流程 JSON。\
改动尽量小：只修坏的地方，不要顺手重写整个流程。\
输出必须是严格 JSON，语法错一点流程就打不开了。\n\n\
## 运行失败情况\n{failure}\n\n## 当前流程 JSON\n{original}"
    );
    let mut best: Option<(String, Flow, Vec<String>)> = None;

    for _ in 0..3 {
        let reply = match chat_flow(cfg, &system, &user) {
            Ok(r) => r,
            Err(e) => {
                return FlowProposal {
                    explanation: String::new(),
                    flow: flow.clone(),
                    issues: vec![format!("调用 AI 失败：{e}")],
                };
            }
        };
        match extract_flow(&reply.text) {
            Ok((diagnosis, fixed)) => {
                let issues = check_flow_json(&fixed);
                if issues.is_empty() {
                    return FlowProposal {
                        explanation: diagnosis,
                        flow: fixed,
                        issues,
                    };
                }
                best = Some((diagnosis, fixed, issues.clone()));
                user = format!(
                    "{user}\n\n你上一轮修复后的流程仍有问题，请修正后重新输出完整 JSON：\n- {}",
                    issues.join("\n- ")
                );
            }
            Err(e) => {
                best = Some((String::new(), flow.clone(), vec![e.to_string()]));
                user = format!(
                    "{user}\n\n你上一轮的输出无法解析（{e}）。请只输出一个 JSON 对象。"
                );
            }
        }
    }

    let (explanation, fixed, issues) = best.unwrap_or_else(|| {
        (
            String::new(),
            flow.clone(),
            vec!["未知错误".into()],
        )
    });
    FlowProposal {
        explanation,
        flow: fixed,
        issues,
    }
}

// ---------------------------------------------------------------- 诊断

/// 一键 AI 诊断：解释运行报错。只读，不改流程。
pub fn diagnose_error(cfg: &AiConfig, flow: &Flow, error_text: &str) -> CoreResult<String> {
    let flow_json =
        serde_json::to_string_pretty(flow).unwrap_or_else(|_| "{}".to_string());
    let system = "你是 MacRPA 的流程诊断助手。用户会给你一条失败的自动化流程和报错信息。\
用中文解释：1）最可能的失败原因；2）具体怎么改（改哪个节点、填什么值）。\
不要输出 JSON，直接输出简洁的中文说明，不超过 300 字。";
    let user = format!("## 报错\n{error_text}\n\n## 流程 JSON\n{flow_json}");
    // 诊断正文只有几百字，但推理模型同样会先把预算花在思考上，按同一套翻倍策略重试
    let mut budget = CHAT_BUDGET_MIN;
    loop {
        let req = ChatRequest {
            system: Some(system),
            user: &user,
            history: Vec::new(),
            json_mode: false,
            model: None,
            temperature: Some(0.2),
            max_tokens: Some(budget),
            images: Vec::new(),
            extra: None,
        };
        match ai::chat(cfg, &req) {
            Ok(reply) => return Ok(reply.text.trim().to_string()),
            Err(e) if ai::is_truncated(&e) && budget < CHAT_BUDGET_CAP => {
                budget = (budget * 2).min(CHAT_BUDGET_CAP);
            }
            Err(e) => return Err(e),
        }
    }
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Edge, Node, NodeKind, Target};
    use crate::value::Value;

    fn cfg(port: u16) -> AiConfig {
        AiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            model: "m".into(),
            api_key: Some("sk".into()),
            timeout_secs: 10,
        }
    }

    fn set_var_node(id: &str, name: &str, v: &str) -> Node {
        Node::new(
            id,
            "设变量",
            NodeKind::SetVar {
                name: name.into(),
                value: Value::Str(v.into()),
            },
        )
    }

    fn simple_flow() -> Flow {
        let mut f = Flow::new("f", "测试");
        f.add_node(set_var_node("n1", "x", "1"));
        f.add_node(Node::new(
            "n2",
            "通知",
            NodeKind::Notify {
                title: "完成".into(),
                body: "$x".into(),
            },
        ));
        f.connect(Edge::new("n1", "n2"));
        f
    }

    // ---- 对话回复解析 ----

    #[test]
    fn reply_parses_action_and_text() {
        let (text, action) = parse_assistant_reply(
            r#"{"reply":"好的，我来帮你搭","action":{"type":"build_flow","requirement":"每天备份下载目录"}}"#,
        );
        assert_eq!(text, "好的，我来帮你搭");
        assert_eq!(
            action,
            AssistAction::BuildFlow {
                requirement: "每天备份下载目录".into(),
                path: None,
            }
        );
    }

    #[test]
    fn reply_keeps_user_specified_path() {
        let (_, action) = parse_assistant_reply(
            r#"{"reply":"好","action":{"type":"build_flow","requirement":"x","path":"~/Desktop/a.json"}}"#,
        );
        assert_eq!(
            action,
            AssistAction::BuildFlow {
                requirement: "x".into(),
                path: Some("~/Desktop/a.json".into()),
            }
        );
    }

    #[test]
    fn reply_tolerates_bare_newlines_in_json() {
        // 端点把 reply 里的换行原样吐出来（不是 \n 转义）时，不能被判成非法 JSON
        let raw = "{\"reply\":\"第一行\n第二行\",\"action\":null}";
        let (text, _) = parse_assistant_reply(raw);
        assert_eq!(text, "第一行\n第二行");
    }

    #[test]
    fn reply_recovers_from_truncated_json() {
        // 输出被 max_tokens 截断：只剩半截 reply，也展示已解出的部分而不是协议原文
        let raw = r#"{"reply":"自定义节点就是往设置里粘一段 JSON 清单\n\n## 1. 清单内容"#;
        let (text, action) = parse_assistant_reply(raw);
        assert!(text.starts_with("自定义节点就是往设置里粘一段 JSON 清单"));
        assert!(!text.starts_with("{\"reply\""));
        assert_eq!(action, AssistAction::Chat);
    }

    // ---- 流式增量解码 ----

    #[test]
    fn partial_reply_decodes_growing_json() {
        let full: Vec<char> = r#"{"reply":"第一行\n第二行 \"quoted\"","action":null}"#.chars().collect();
        // 按字符逐个喂进去（SSE 增量本身也是按字符到达的）：
        // 每一步解出来的都应该正好是已收到的前缀
        let mut last = String::new();
        for i in 1..=full.len() {
            let prefix: String = full[..i].iter().collect();
            let got = partial_reply_text(&prefix);
            assert!(
                got.starts_with(&last),
                "已输出内容不能回退：第 {i} 个字符 {got:?} 不再是 {last:?} 的前缀"
            );
            last = got;
        }
        assert_eq!(last, "第一行\n第二行 \"quoted\"");
    }

    #[test]
    fn partial_reply_waits_for_full_unicode_escape() {
        // 只收到 "\u4e" 时必须停住，不能输出半个字符
        assert_eq!(partial_reply_text(r#"{"reply":"\u4e"#), "");
        assert_eq!(partial_reply_text(r#"{"reply":"\u4e2d"#), "中");
        // 反斜杠刚出现、转义符还没到时也一样
        assert_eq!(partial_reply_text(r#"{"reply":"abc\"#), "abc");
    }

    #[test]
    fn reply_survives_duplicated_json_objects() {
        // 模型把同一份结果连写两遍：一遍紧凑、一遍美化。
        // 整段 from_str 失败、"首尾大括号之间"也失败——曾经的样子是界面
        // 直接把这段 JSON 当正文吐出来（用户看到的就是"没渲染"）。
        let text = concat!(
            r#"{"reply":"已修复流程，添加条件循环控制重试。请检查以下配置：\n1. 读取CSV节点：确保路径正确且文件存在","action":{"type":"fix_flow","context":"MCP工具节点超时无自动重试"}}"#,
            "\n",
            "{\n  \"reply\": \"已修复流程，添加条件循环控制重试。请检查以下配置：\\n1. 读取CSV节点：确保路径正确且文件存在\",\n  \"action\": {\n    \"type\": \"fix_flow\",\n    \"context\": \"MCP工具节点超时无自动重试\"\n  }\n}"
        );
        let (reply, action) = parse_assistant_reply(text);
        assert!(reply.starts_with("已修复流程"), "正文应是解出来的 reply：{reply}");
        assert!(!reply.contains("\"action\""), "不能把协议字段漏进正文：{reply}");
        assert_eq!(
            action,
            AssistAction::FixFlow {
                context: "MCP工具节点超时无自动重试".into()
            }
        );
    }

    #[test]
    fn reply_skips_prose_around_json() {
        // 前后都有闲话时，按括号深度切出来的那个对象才是答案
        let (reply, action) = parse_assistant_reply(
            "好的，先说明一下思路。\n{\"reply\":\"先设变量再截图\",\"action\":{\"type\":\"diagnose\",\"context\":\"x\"}}\n上面就是结论。",
        );
        assert_eq!(reply, "先设变量再截图");
        assert_eq!(action, AssistAction::Diagnose { context: "x".into() });
    }

    #[test]
    fn json_spans_ignore_braces_inside_strings() {
        // 正文里的花括号、引号、转义不能把括号深度带偏
        let text = r#"{"reply":"用 {a} 包一层，再写 \"}\" 结尾","action":null}{"#;
        let spans = json_object_spans(text);
        assert_eq!(spans.len(), 1);
        let v: Json = serde_json::from_str(&text[spans[0].0..spans[0].1]).unwrap();
        assert_eq!(v["reply"], "用 {a} 包一层，再写 \"}\" 结尾");
    }

    #[test]
    fn partial_reply_ignores_text_without_field() {
        assert_eq!(partial_reply_text("好的，我直接说中文"), "");
    }

    #[test]
    fn reply_without_action_is_chat() {
        let (text, action) =
            parse_assistant_reply(r#"{"reply":"RPA 是机器人流程自动化","action":null}"#);
        assert_eq!(text, "RPA 是机器人流程自动化");
        assert_eq!(action, AssistAction::Chat);
    }

    #[test]
    fn reply_falls_back_to_plain_text_when_not_json() {
        // 模型没听 json_mode 的话：整段当回复，聊天不能挂
        let (text, action) = parse_assistant_reply("我觉得可以直接用 AppleScript 做。");
        assert!(text.contains("AppleScript"));
        assert_eq!(action, AssistAction::Chat);
    }

    #[test]
    fn reply_fenced_json_is_tolerated() {
        let (_, action) = parse_assistant_reply(
            "```json\n{\"reply\":\"ok\",\"action\":{\"type\":\"diagnose\",\"context\":\"超时\"}}\n```",
        );
        assert_eq!(
            action,
            AssistAction::Diagnose {
                context: "超时".into()
            }
        );
    }

    #[test]
    fn unknown_action_type_degrades_to_chat() {
        let (_, action) =
            parse_assistant_reply(r#"{"reply":"嗯","action":{"type":"格式化硬盘"}}"#);
        assert_eq!(action, AssistAction::Chat);
    }

    // ---- 流程提取与校验 ----

    #[test]
    fn extract_flow_from_wrapper() {
        let text = r#"{"explanation":"先设变量再通知","flow":{"id":"a","name":"A","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],
            "edges":[],"triggers":[]}}"#;
        let (exp, flow) = extract_flow(text).unwrap();
        assert_eq!(exp, "先设变量再通知");
        assert_eq!(flow.nodes.len(), 1);
        assert_eq!(flow.entry, "n1");
    }

    #[test]
    fn extract_flow_fills_missing_defaults() {
        // 模型常忘 triggers / entry
        let text = r#"{"flow":{"id":"b","name":"B","nodes":[
            {"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"int","value":3}}],"edges":[]}}"#;
        let (_, flow) = extract_flow(text).unwrap();
        assert_eq!(flow.entry, "n1", "entry 缺省应落到第一个节点");
        assert_eq!(flow.triggers.len(), 1, "triggers 缺省应补 manual");
    }

    #[test]
    fn extract_flow_accepts_top_level_flow_object() {
        let text = r#"{"id":"c","name":"C","nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],"edges":[]}"#;
        let (_, flow) = extract_flow(text).unwrap();
        assert_eq!(flow.nodes.len(), 1);
    }

    #[test]
    fn extract_flow_rejects_missing_flow() {
        let err = extract_flow(r#"{"explanation":"啥也没有"}"#).unwrap_err();
        assert!(err.to_string().contains("flow 字段"), "{err}");
    }

    #[test]
    fn check_flow_json_passes_clean_flow() {
        assert!(check_flow_json(&simple_flow()).is_empty());
    }

    #[test]
    fn check_flow_json_catches_dangling_edge() {
        let mut f = simple_flow();
        f.connect(Edge::new("n1", "不存在"));
        let issues = check_flow_json(&f);
        assert!(!issues.is_empty(), "悬空边必须被拦住");
    }

    #[test]
    fn save_flow_file_roundtrips_and_creates_dirs() {
        let dir = std::env::temp_dir().join(format!("macrpa-ai-save-{}", std::process::id()));
        let path = dir.join("nested").join("flow.json");
        let saved = save_flow_file(&simple_flow(), path.to_str().unwrap()).unwrap();
        assert_eq!(saved, path.to_str().unwrap());

        let text = std::fs::read_to_string(&path).unwrap();
        let back: Flow = serde_json::from_str(&text).expect("写出去的文件必须能读回来");
        assert_eq!(back.nodes.len(), 2);
        assert_eq!(back.entry, "n1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_flow_file_refuses_broken_flow() {
        let dir = std::env::temp_dir().join(format!("macrpa-ai-broken-{}", std::process::id()));
        let path = dir.join("flow.json");
        let mut f = simple_flow();
        f.connect(Edge::new("n1", "幽灵节点"));
        let err = save_flow_file(&f, path.to_str().unwrap()).unwrap_err();
        assert!(err.to_string().contains("语法复核未通过"), "{err}");
        assert!(!path.exists(), "校验失败不能留下文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_issues_reports_empty_selector_and_placeholder() {
        let mut f = Flow::new("f", "有坑的流程");
        f.add_node(Node::new(
            "n1",
            "点击",
            NodeKind::Click {
                target: Target::default(), // candidates 为空
                point: None,
                button: crate::flow::MouseButton::Left,
                count: 1,
            },
        ));
        f.add_node(Node::new(
            "n2",
            "占位",
            NodeKind::Placeholder {
                note: "还没实现".into(),
            },
        ));
        f.connect(Edge::new("n1", "n2"));
        let issues = validate_issues(&f);
        assert!(issues.iter().any(|i| i.contains("定位候选")), "{issues:?}");
        assert!(issues.iter().any(|i| i.contains("placeholder")), "{issues:?}");
    }

    /// 自定义节点没填 id 时，引擎那句话是「自定义节点「」不在清单里」——
    /// 空引号没法定位，所以在复核阶段就点出是哪个节点。
    #[test]
    fn validate_issues_reports_custom_node_without_id() {
        let mut f = Flow::new("f", "空的");
        f.add_node(Node::new(
            "n1",
            "查库存",
            NodeKind::Custom {
                node: "  ".into(),
                args: serde_json::Map::new(),
            },
        ));
        f.entry = "n1".into();
        let issues = validate_issues(&f);
        assert!(
            issues.iter().any(|i| i.contains("没填 node")),
            "{issues:?}"
        );
    }

    #[test]
    fn validate_issues_catches_broken_structure() {
        let mut f = simple_flow();
        // 悬空边
        f.connect(Edge::new("n2", "ghost"));
        let issues = validate_issues(&f);
        assert!(!issues.is_empty(), "悬空边必须被报告");
    }

    #[test]
    fn validate_issues_empty_for_good_flow() {
        assert!(validate_issues(&simple_flow()).is_empty());
    }

    // ---- 提示词内容 ----

    #[test]
    fn flow_prompt_contains_catalog_and_example() {
        let p = flow_system_prompt("每天备份下载目录", &[]);
        assert!(p.contains("keep_awake"), "新节点要进目录");
        assert!(p.contains("mac_util"), "{p}");
        assert!(p.contains("power{action:display_sleep"), "{p}");
        assert!(p.contains("role_and_title"), "{p}");
        assert!(p.contains("com.apple.Notes"), "{p}");
    }

    /// 没有自定义节点时必须**明说禁止**，而不是留白。
    /// 留白时模型会照着目录里那行 custom 语法自己编一个 id，
    /// 用户跑起来才发现「不在清单里」。
    #[test]
    fn prompt_forbids_custom_nodes_when_none_installed() {
        let p = flow_system_prompt("查库存", &[]);
        assert!(p.contains("没有安装任何自定义节点"), "{p}");
        assert!(p.contains("不要生成 type 为 custom"), "{p}");
    }

    /// 装了清单就得把 id 和字段一起报给模型：只说「有自定义节点」
    /// 等于没说，模型不知道 id 叫什么、字段该填哪些。
    #[test]
    fn prompt_lists_installed_custom_nodes_with_fields() {
        let nodes = crate::custom_node::parse(
            r#"[{"id":"erp_stock","label":"查 ERP 库存","description":"按编码查库存",
                 "fields":[{"key":"sku","label":"商品编码","required":true},
                           {"key":"out","label":"存到变量"}],
                 "exec":{"kind":"shell","program":"/bin/echo"}}]"#,
        )
        .unwrap();
        let p = flow_system_prompt("查一下 A1 的库存", &nodes);
        assert!(p.contains("erp_stock"), "{p}");
        assert!(p.contains("查 ERP 库存"), "{p}");
        assert!(p.contains("sku*"), "必填字段要带星号：{p}");
        assert!(p.contains("out:text"), "{p}");
        assert!(!p.contains("没有安装任何自定义节点"), "{p}");
    }

    // ---- 端到端：本地假端点 ----

    /// 起一个本地假 OpenAI 端点，按脚本顺序回响应。
    fn fake_server(responses: Vec<String>) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for resp in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_len = 0usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim_end().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_lowercase().strip_prefix("content-length: ") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut body).unwrap();
                }
                let _ = String::from_utf8_lossy(&body); // 请求体只确认能收
                let out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp.len(),
                    resp
                );
                stream.write_all(out.as_bytes()).unwrap();
            }
        });
        (port, handle)
    }

    fn wrap(content: &str) -> String {
        // content 里常有字面换行（多行 JSON 示例），塞进 JSON 字符串前必须转义
        let esc = content
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t");
        format!(r#"{{"choices":[{{"message":{{"content":"{esc}"}}}}]}}"#)
    }

    /// 端点把预算花光了、正文一个字没剩时的响应（免费模型/推理模型会这样）
    fn truncated() -> String {
        r#"{"choices":[{"message":{"content":""},"finish_reason":"length"}]}"#.to_string()
    }

    #[test]
    fn chat_round_trip_against_local_server() {
        let (port, server) = fake_server(vec![wrap(
            r#"{"reply":"我来修","action":{"type":"fix_flow","context":"元素找不到"}}"#,
        )]);
        let reply = chat(
            &cfg(port),
            &[ChatTurn {
                role: "user".into(),
                content: "上一条".into(),
            }],
            "流程失败了帮我修",
            None,
            &[],
        )
        .expect("本地端点应成功");
        assert_eq!(reply.text, "我来修");
        assert_eq!(
            reply.action,
            AssistAction::FixFlow {
                context: "元素找不到".into()
            }
        );
        server.join().unwrap();
    }

    /// 拼一段 SSE 响应体：每项是一段 delta，最后补 `[DONE]`。
    fn sse_body(deltas: &[Json]) -> String {
        let mut out = String::new();
        for d in deltas {
            out.push_str(&format!(
                "data: {}\n\n",
                serde_json::json!({ "choices": [{ "delta": d }] })
            ));
        }
        out.push_str("data: [DONE]\n\n");
        out
    }

    #[test]
    fn stream_decodes_content_and_separates_reasoning() {
        // 正文故意拆成两段，且第二段才补上 JSON 的收尾引号：
        // 验证"边收边解码"不会把半截 JSON 漏给界面。
        let body = sse_body(&[
            serde_json::json!({ "reasoning_content": "先想" }),
            serde_json::json!({ "content": r#"{"reply":"你"# }),
            serde_json::json!({ "content": "好\"}" }),
        ]);
        let (port, server) = fake_server(vec![body]);

        let mut reasoning = String::new();
        let mut text = String::new();
        let reply = chat_stream(&cfg(port), &[], "打个招呼", None, &[], |kind, delta| {
            match kind {
                StreamKind::Reasoning => reasoning.push_str(delta),
                StreamKind::Text => text.push_str(delta),
            }
        })
        .expect("流式端点应成功");

        assert_eq!(reasoning, "先想");
        assert_eq!(text, "你好", "增量拼起来应正好等于正文");
        assert_eq!(reply.text, "你好");
        assert_eq!(reply.action, AssistAction::Chat);
        server.join().unwrap();
    }

    #[test]
    fn stream_survives_duplicated_json_reply() {
        // 端到端复现用户看到的那次：模型把同一份结果连写两遍（紧凑 + 美化），
        // 流式阶段只能吐一次正文，收尾也得解出 reply 而不是把协议原样交出去。
        let dup = concat!(
            r#"{"reply":"已修复流程","action":{"type":"fix_flow","context":"超时"}}"#,
            "\n",
            "{\n  \"reply\": \"已修复流程\",\n  \"action\": { \"type\": \"fix_flow\", \"context\": \"超时\" }\n}"
        );
        let body = sse_body(&[
            serde_json::json!({ "content": &dup[..40] }),
            serde_json::json!({ "content": &dup[40..] }),
        ]);
        let (port, server) = fake_server(vec![body]);

        let mut text = String::new();
        let reply = chat_stream(&cfg(port), &[], "帮我修一下", None, &[], |kind, delta| {
            if kind == StreamKind::Text {
                text.push_str(delta);
            }
        })
        .expect("流式端点应成功");

        assert_eq!(text, "已修复流程", "流式阶段不能把协议字段吐出来");
        assert_eq!(reply.text, "已修复流程");
        assert_eq!(
            reply.action,
            AssistAction::FixFlow {
                context: "超时".into()
            }
        );
        server.join().unwrap();
    }

    #[test]
    fn think_tags_are_stripped() {
        // 折叠区里只该有思考内容本身，标签是模型/端点漏出来的包装
        assert_eq!(strip_think_tags("<think>\n用户想要打开 Chrome</think>结束"), "用户想要打开 Chrome结束");
        assert_eq!(strip_think_tags("  <thinking>先看节点</thinking>  "), "先看节点  ");
        assert_eq!(strip_think_tags("没有标签"), "没有标签");
    }

    #[test]
    fn stream_strips_think_tag_split_across_chunks() {
        // 用户实际遇到的样子：reasoning_content 带 `<think>`，且标签被拆成两段增量。
        // 半截标签绝不能漏给界面（漏了就再也收不回来）。
        let body = sse_body(&[
            serde_json::json!({ "reasoning_content": "<thi" }),
            serde_json::json!({ "reasoning_content": "nk>用户想要打开 Chrome" }),
            serde_json::json!({ "reasoning_content": "，直接调 browser_open" }),
            serde_json::json!({ "content": r#"{"reply":"已为您生成流程","action":null}"# }),
        ]);
        let (port, server) = fake_server(vec![body]);

        let mut reasoning = String::new();
        let reply = chat_stream(&cfg(port), &[], "搭个打开 Chrome 的流程", None, &[], |kind, d| {
            if kind == StreamKind::Reasoning {
                reasoning.push_str(d);
            }
        })
        .expect("流式端点应成功");

        assert_eq!(reasoning, "用户想要打开 Chrome，直接调 browser_open");
        assert!(!reasoning.contains('<'), "半截标签漏出来了：{reasoning}");
        assert_eq!(reply.text, "已为您生成流程");
        server.join().unwrap();
    }

    #[test]
    fn reply_strips_think_tag_inside_json() {
        // 有的端点把标签塞进 reply 字符串里
        let (text, _) = parse_assistant_reply(r#"{"reply":"<think>想一下</think>好了","action":null}"#);
        assert_eq!(text, "想一下好了");
    }

    #[test]
    fn build_flow_self_heals_one_bad_attempt() {
        // 第一轮：edges 引用了不存在的节点（悬空边）；
        // 第二轮：修好。验证"生成 → 校验 → 带着报错重试"闭环。
        let bad = r#"{"explanation":"v1","flow":{"id":"x","name":"X","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],
            "edges":[{"from":"n1","to":"ghost"}],"triggers":[]}}"#;
        let good = r#"{"explanation":"v2 修好了","flow":{"id":"x","name":"X","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],
            "edges":[],"triggers":[]}}"#;
        let (port, server) = fake_server(vec![wrap(bad), wrap(good)]);

        let proposal = build_flow(&cfg(port), "设个变量", &[]);
        assert!(proposal.issues.is_empty(), "{:?}", proposal.issues);
        assert_eq!(proposal.explanation, "v2 修好了");
        assert_eq!(proposal.flow.nodes.len(), 1);
        server.join().unwrap();
    }

    #[test]
    fn build_flow_retries_with_bigger_budget_when_output_truncated() {
        // 第一次端点返回 finish_reason=length 且正文为空（预算被思考吃光）。
        // 这不是"生成失败"，翻倍预算再问一次就应该拿到结果。
        let good = r#"{"explanation":"重试成功","flow":{"id":"x","name":"X","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],
            "edges":[],"triggers":[]}}"#;
        let (port, server) = fake_server(vec![truncated(), wrap(good)]);

        let proposal = build_flow(&cfg(port), "设个变量", &[]);
        assert!(proposal.issues.is_empty(), "{:?}", proposal.issues);
        assert_eq!(proposal.explanation, "重试成功");
        server.join().unwrap();
    }

    #[test]
    fn build_flow_reports_issues_when_both_attempts_fail() {
        let bad = r#"{"explanation":"还是坏","flow":{"id":"x","name":"X","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}}],
            "edges":[{"from":"n1","to":"ghost"}],"triggers":[]}}"#;
        let (port, server) = fake_server(vec![wrap(bad), wrap(bad)]);
        let proposal = build_flow(&cfg(port), "设个变量", &[]);
        assert!(!proposal.issues.is_empty(), "两轮都失败要带着问题清单回来");
        server.join().unwrap();
    }

    #[test]
    fn fix_flow_returns_valid_fixed_flow() {
        // 当前流程：悬空边（结构坏）。模型回一个修好的版本。
        let mut f = simple_flow();
        f.connect(Edge::new("n2", "ghost"));
        let fixed = r#"{"explanation":"删掉了悬空边","flow":{"id":"f","name":"测试","entry":"n1",
            "nodes":[{"id":"n1","label":"设","type":"set_var","name":"x","value":{"type":"str","value":"1"}},
                     {"id":"n2","label":"通知","type":"notify","title":"完成","body":"$x"}],
            "edges":[{"from":"n1","to":"n2"}],"triggers":[]}}"#;
        let (port, server) = fake_server(vec![wrap(fixed)]);
        let proposal = fix_flow(&cfg(port), &f, "节点「通知」后流程中断", &[]);
        assert!(proposal.issues.is_empty(), "{:?}", proposal.issues);
        assert_eq!(proposal.flow.edges.len(), 1);
        assert!(proposal.explanation.contains("悬空"));
        server.join().unwrap();
    }

    /// 节点目录是「模型能生成什么」的唯一来源，漏一行就等于那个节点不存在。
    /// Agent 节点曾整段缺失（模型只会生成 AI 对话节点），所以给它留个钉子。
    #[test]
    fn catalog_covers_the_agent_node_and_its_hand_tools() {
        assert!(NODE_CATALOG.contains("agent{goal,context,tools"), "Agent 节点不在目录里");
        assert!(NODE_CATALOG.contains("allow_destructive"), "缺写操作开关");
        for tool in ["ax_query", "click", "type_text", "key", "open_app", "screenshot"] {
            assert!(NODE_CATALOG.contains(tool), "内置工具 {tool} 没写进目录");
        }
        // 坐标是这个功能最容易退化的地方：模型一旦开始输出 x/y，寻址就退化成猜
        assert!(!NODE_CATALOG.contains("坐标 (x"), "目录不该鼓励用坐标");
    }

    #[test]
    fn diagnose_returns_text() {
        let (port, server) = fake_server(vec![wrap(
            "原因：按钮文案改版了。建议重新拾取「提交」按钮的定位。",
        )]);
        let text = diagnose_error(&cfg(port), &simple_flow(), "ElementNotFound: 提交").unwrap();
        assert!(text.contains("重新拾取"), "{text}");
        server.join().unwrap();
    }
}
