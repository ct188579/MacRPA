//! Agent 运行时：工具白名单解析、函数 schema、系统提示、轨迹表。
//!
//! 引擎只负责"什么时候调模型、调完把结果放哪"，这里放不依赖引擎状态的纯逻辑，
//! 好单测，也让「一体化 Agent」和「可视化 Agent 循环」共用同一份工具语义。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::ai::ToolSpec;
use crate::error::{CoreError, CoreResult};
use crate::mcp::{Probe, ServerConfig};
use crate::value::{Column, DataTable, Value};

/// 默认最多几轮「模型 → 工具 → 模型」。
pub const DEFAULT_MAX_STEPS: u32 = 8;
/// 步数硬上限：再大就不是 Agent 而是失控循环了。
pub const MAX_STEPS_LIMIT: u32 = 30;
/// 单次工具结果最多回灌多少字符。抓一个网页就几十 KB，不截断两轮就爆上下文。
pub const OBSERVATION_CHARS: usize = 4000;

/// 工具的实际执行目标。
#[derive(Debug, Clone)]
pub enum ToolTarget {
    Mcp { cfg: ServerConfig, tool: String },
    Builtin { name: String },
}

/// 一个已解析、可执行、可暴露给模型的工具。
#[derive(Debug, Clone)]
pub struct ToolRef {
    /// 暴露给模型的名字（`[a-zA-Z0-9_-]`，见 [`sanitize`]）
    pub exposed: String,
    /// 给人看的名字（`server.tool` / `builtin.http_get`）
    pub label: String,
    pub description: String,
    pub parameters: Json,
    pub destructive: bool,
    pub target: ToolTarget,
}

impl ToolRef {
    pub fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.exposed.clone(),
            description: format!("{}（{}）", self.description, self.label),
            parameters: self.parameters.clone(),
        }
    }
}

/// 工具名的合法化。OpenAI 的 function name 只允许字母数字、下划线和短横线。
pub fn sanitize(server: &str, tool: &str) -> String {
    let mut out = String::with_capacity(server.len() + tool.len() + 2);
    for (i, c) in server.chars().chain(std::iter::once('_')).chain(tool.chars()).enumerate() {
        if i >= 64 {
            break;
        }
        out.push(if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            c
        } else {
            '_'
        });
    }
    if out.is_empty() {
        "tool".into()
    } else {
        out
    }
}

/// 内置工具（不依赖 MCP 服务，流程离线也能跑）。
///
/// ## 哪些是只读的
///
/// `http_get` / `file_read` / `ax_query` / `screenshot` 都不改外部状态，
/// `builtin.*` 展开时**只给这几个**。`click` / `type_text` / `key` / `open_app`
/// 会动别人的界面，必须显式点名（`builtin.click`）并且还要在节点上勾
/// 「允许破坏性操作」——两道门，缺一不可。
///
/// ## 为什么参数里没有坐标
///
/// 见 [`crate::agent_ui`]：模型没有可靠的屏幕坐标概念，让它输出 `(x, y)`
/// 的结果是"点了别处还不报错"。所以这里只接受 role / title / identifier，
/// 坐标由引擎从 AX 树里读。
pub fn builtin_specs() -> Vec<ToolRef> {
    let app_param = json!({
        "type": "string",
        "description": "目标应用：bundle id（如 com.apple.TextEdit）或应用名（如 文本编辑）。必须是正在运行的"
    });

    vec![
        ToolRef {
            exposed: "builtin_http_get".into(),
            label: "builtin.http_get".into(),
            description: "用 GET 抓取一个网页或 JSON 接口，返回响应正文".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "完整 http(s) 地址" }
                },
                "required": ["url"]
            }),
            destructive: false,
            target: ToolTarget::Builtin {
                name: "http_get".into(),
            },
        },
        ToolRef {
            exposed: "builtin_file_read".into(),
            label: "builtin.file_read".into(),
            description: "读取本机文本文件（UTF-8），支持 ~ 开头的路径".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "文件路径" }
                },
                "required": ["path"]
            }),
            destructive: false,
            target: ToolTarget::Builtin {
                name: "file_read".into(),
            },
        },
        ToolRef {
            exposed: "builtin_ax_query".into(),
            label: "builtin.ax_query".into(),
            description: "看某个应用当前界面上有哪些元素（角色 / 标题 / 标识符 / 值）。\
                          操作界面之前**先调这个**，再按返回的 role、title 去点。\
                          不给条件时列出所有可操作元素"
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "app": app_param,
                    "role": { "type": "string", "description": "角色，如 AXButton / AXTextField。AX 前缀可省，大小写不敏感" },
                    "title": { "type": "string", "description": "元素标题，如「保存」。支持部分匹配" },
                    "identifier": { "type": "string", "description": "元素的程序标识符（精确匹配，最稳）" },
                    "limit": { "type": "integer", "description": "最多返回几条，默认 40" }
                },
                "required": ["app"]
            }),
            destructive: false,
            target: ToolTarget::Builtin {
                name: "ax_query".into(),
            },
        },
        ToolRef {
            exposed: "builtin_screenshot".into(),
            label: "builtin.screenshot".into(),
            description: "截一张屏存成 PNG，返回文件路径。AX 树读不到内容时（游戏、远程桌面、\
                          自绘界面）用它，再由后续节点交给视觉模型看"
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "保存路径，默认存到临时目录" }
                }
            }),
            destructive: false,
            target: ToolTarget::Builtin {
                name: "screenshot".into(),
            },
        },
        ToolRef {
            exposed: "builtin_click".into(),
            label: "builtin.click".into(),
            description: "点击界面元素。**必须**用 role / title / identifier 指定目标，\
                          命中多个会报错并列出候选，不会替你猜"
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "app": app_param,
                    "role": { "type": "string", "description": "角色，如 AXButton" },
                    "title": { "type": "string", "description": "元素标题" },
                    "identifier": { "type": "string", "description": "元素标识符（精确匹配）" }
                },
                "required": ["app"]
            }),
            destructive: true,
            target: ToolTarget::Builtin {
                name: "click".into(),
            },
        },
        ToolRef {
            exposed: "builtin_type_text".into(),
            label: "builtin.type_text".into(),
            description: "往输入框里写文本（支持中文）。不指定元素时写给当前焦点元素".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "app": app_param,
                    "text": { "type": "string", "description": "要写入的文本" },
                    "role": { "type": "string", "description": "输入框角色，通常是 AXTextField / AXTextArea" },
                    "title": { "type": "string", "description": "输入框标题或占位符" },
                    "identifier": { "type": "string", "description": "输入框标识符" },
                    "clear_first": { "type": "boolean", "description": "先清空原有内容，默认 true" }
                },
                "required": ["app", "text"]
            }),
            destructive: true,
            target: ToolTarget::Builtin {
                name: "type_text".into(),
            },
        },
        ToolRef {
            exposed: "builtin_key".into(),
            label: "builtin.key".into(),
            description: "给当前焦点应用发快捷键，如 cmd+s、cmd+shift+4、return".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "combo": { "type": "string", "description": "组合键，用 + 连接，如 cmd+s" },
                    "count": { "type": "integer", "description": "按几次，默认 1" }
                },
                "required": ["combo"]
            }),
            destructive: true,
            target: ToolTarget::Builtin {
                name: "key".into(),
            },
        },
        ToolRef {
            exposed: "builtin_open_app".into(),
            label: "builtin.open_app".into(),
            description: "启动一个应用并等它出现在进程列表里。后续操作它之前先调这个".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string", "description": "bundle id（如 com.apple.Safari）或应用名" },
                    "wait_ms": { "type": "integer", "description": "最多等多久，默认 4000 毫秒" }
                },
                "required": ["app"]
            }),
            destructive: true,
            target: ToolTarget::Builtin {
                name: "open_app".into(),
            },
        },
    ]
}

/// 解析节点里填的工具白名单。
///
/// 每行一个：`server.tool` / `server/tool` / `server.*`，内置工具写 `builtin.http_get`。
/// 空列表 = **不开放任何工具**（纯推理），这是安全默认值。
pub fn resolve_tools(servers: &[ServerConfig], specs: &[String]) -> CoreResult<Vec<ToolRef>> {
    let mut out: Vec<ToolRef> = Vec::new();
    let mut probes: BTreeMap<String, Probe> = BTreeMap::new();
    let builtins = builtin_specs();

    for raw in specs {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (server_key, tool) = split_spec(line).ok_or_else(|| {
            CoreError::Other(format!(
                "工具「{line}」格式不对：应为「服务.工具」，例如 filesystem.read_file"
            ))
        })?;

        if server_key == "builtin" {
            if tool == "*" {
                // `builtin.*` 只展开**只读**工具。写工具（click / type_text /
                // key / open_app）必须逐个点名——"一键全开"不该顺手把
                // "能点别人界面"也打开，那正是最容易出事的权限。
                out.extend(builtins.iter().filter(|t| !t.destructive).cloned());
                continue;
            }
            let want = tool.trim_start_matches("builtin.");
            let found = builtins
                .iter()
                .find(|t| match &t.target {
                    ToolTarget::Builtin { name } => name == want,
                    _ => false,
                })
                .cloned()
                .ok_or_else(|| {
                    CoreError::Other(format!(
                        "没有内置工具「{want}」。可用：{}",
                        builtins
                            .iter()
                            .map(|t| t.label.as_str())
                            .collect::<Vec<_>>()
                            .join(" / ")
                    ))
                })?;
            push_unique(&mut out, found);
            continue;
        }

        let cfg = ServerConfig::find(servers, server_key).ok_or_else(|| {
            CoreError::Other(format!(
                "MCP 服务「{server_key}」没有安装或已停用 —— 到「插件市场」装上它，再回到这里选工具"
            ))
        })?;

        if !probes.contains_key(&cfg.id) {
            let p = crate::mcp::probe(cfg)?;
            probes.insert(cfg.id.clone(), p);
        }
        let probe = probes.get(&cfg.id).expect("刚刚插入");

        if tool == "*" {
            for t in &probe.tools {
                push_unique(&mut out, mcp_tool_ref(cfg, t));
            }
            continue;
        }

        let t = probe.tools.iter().find(|t| t.name == tool).ok_or_else(|| {
            CoreError::Other(format!(
                "服务「{server_key}」没有工具「{tool}」。可用：{}",
                if probe.tools.is_empty() {
                    "（该服务没有暴露任何工具）".to_string()
                } else {
                    probe
                        .tools
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ")
                }
            ))
        })?;
        push_unique(&mut out, mcp_tool_ref(cfg, t));
    }

    Ok(out)
}

fn split_spec(s: &str) -> Option<(&str, &str)> {
    // 先按 `.` 切（常见写法），再退回 `/`（MCP 的 stdio 习惯写法）
    let (a, b) = s.split_once('.').or_else(|| s.split_once('/'))?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return None;
    }
    Some((a, b))
}

fn mcp_tool_ref(cfg: &ServerConfig, t: &crate::mcp::Tool) -> ToolRef {
    ToolRef {
        exposed: sanitize(&cfg.id, &t.name),
        label: format!("{}.{}", cfg.id, t.name),
        description: t.description.clone(),
        parameters: if t.input_schema.is_object() {
            t.input_schema.clone()
        } else {
            json!({ "type": "object" })
        },
        // 服务端可以撒谎；这里只用于"没勾允许破坏性操作时先拦住"，
        // 真正危险的动作仍应放在人工审批之后
        destructive: t.annotations.destructive_hint || !t.annotations.read_only_hint,
        target: ToolTarget::Mcp {
            cfg: cfg.clone(),
            tool: t.name.clone(),
        },
    }
}

fn push_unique(out: &mut Vec<ToolRef>, mut t: ToolRef) {
    if out.iter().any(|e| e.exposed == t.exposed) {
        let mut n = 2;
        while out.iter().any(|e| e.exposed == format!("{}_{n}", t.exposed)) {
            n += 1;
        }
        t.exposed = format!("{}_{n}", t.exposed);
    }
    out.push(t);
}

/// Agent 的系统提示。把"一次只调一个工具、够了就回答"写死在提示里，
/// 不靠模型自由发挥——否则它很容易连环调工具、最后忘了给结论。
pub fn system_prompt(tools: &[ToolRef], max_steps: u32) -> String {
    let list = if tools.is_empty() {
        "（本次没有可用工具，只能基于已知信息直接回答）".to_string()
    } else {
        tools
            .iter()
            .map(|t| format!("- {}：{}", t.label, t.description))
            .collect::<Vec<_>>()
            .join("\n")
    };
    // 明确"最终答案不要 JSON 包装"：很多模型会把结论也包成 {"answer": ...}
    format!(
        "你是一个在自动化流程里执行任务的 Agent。可用工具：\n{list}\n\n\
规则：\n\
1. 一次只调用一个工具，拿到结果后再决定下一步。\n\
2. 信息已经足够时，直接给出最终答案，不要再调用工具。\n\
3. 只能使用上面列出的工具，不要编造工具或结果。\n\
4. 工具报错时读取错误信息，换一条路；同一个调用不要重复超过一次。\n\
5. 最多 {max_steps} 步，请优先选择最短路径。\n\
6. 最终答案用简体中文，直接输出正文（除非上游要求 JSON）。"
    )
}

/// 解析模型给的参数文本，必须是 JSON 对象。
pub fn parse_args(raw: &str) -> CoreResult<Json> {
    let text = raw.trim();
    if text.is_empty() {
        return Ok(json!({}));
    }
    let v: Json = serde_json::from_str(text).map_err(|e| {
        CoreError::Other(format!(
            "工具参数不是合法 JSON：{e}；模型给了：{}",
            clip(text, 200)
        ))
    })?;
    if !v.is_object() {
        return Err(CoreError::Other(
            "工具参数必须是 JSON 对象，例如 {\"path\": \"/tmp/a.txt\"}".into(),
        ));
    }
    Ok(v)
}

/// 按字符截断（不能用字节切，中文会被切成乱码）。
pub fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("…（已截断）");
    out
}

/// 轨迹表：每步一行，复盘 / 写日志 / 接表格节点都能直接用。
pub fn trace_table() -> DataTable {
    DataTable::new(
        ["step", "thought", "action", "args", "observation", "ok", "ms"]
            .iter()
            .map(|c| Column::new(*c))
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn push_trace(
    t: &mut DataTable,
    step: u32,
    thought: &str,
    action: &str,
    args: &str,
    observation: &str,
    ok: bool,
    ms: u128,
) {
    t.push_row(vec![
        Value::Int(step as i64),
        Value::Str(clip(thought, 500)),
        Value::Str(action.to_string()),
        Value::Str(clip(args, 500)),
        Value::Str(clip(observation, 500)),
        Value::Bool(ok),
        Value::Int(ms as i64),
    ]);
}

// ---------------------------------------------------------------- 工具快照（可视化循环用）

/// 可视化 Agent 把「启动」节点解析好的工具存进变量，后续决策节点再从变量里读回来。
///
/// 不重新 `probe` 的原因：每轮都探测一次会让 8 步的循环多出 8 次进程往返，
/// 而且服务在循环中途被卸载时会变成"前面能跑、后面突然报错"。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredTool {
    exposed: String,
    label: String,
    description: String,
    parameters: Json,
    destructive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server: Option<ServerConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    builtin: Option<String>,
}

pub fn tools_to_json(tools: &[ToolRef]) -> Json {
    Json::Array(
        tools
            .iter()
            .map(|t| {
                let (server, tool, builtin) = match &t.target {
                    ToolTarget::Mcp { cfg, tool } => (Some(cfg.clone()), Some(tool.clone()), None),
                    ToolTarget::Builtin { name } => (None, None, Some(name.clone())),
                };
                let stored = StoredTool {
                    exposed: t.exposed.clone(),
                    label: t.label.clone(),
                    description: t.description.clone(),
                    parameters: t.parameters.clone(),
                    destructive: t.destructive,
                    server,
                    tool,
                    builtin,
                };
                serde_json::to_value(stored).unwrap_or(Json::Null)
            })
            .collect(),
    )
}

pub fn tools_from_json(v: &Json) -> CoreResult<Vec<ToolRef>> {
    let arr = v.as_array().ok_or_else(|| {
        CoreError::Other("Agent 的工具清单不是数组，请重新运行「Agent 启动」节点".into())
    })?;
    let mut out = Vec::new();
    for item in arr {
        let s: StoredTool = serde_json::from_value(item.clone()).map_err(|e| {
            CoreError::Other(format!("Agent 的工具清单已损坏（{e}），请重新运行「Agent 启动」节点"))
        })?;
        let target = match (&s.server, &s.builtin) {
            (Some(cfg), _) => ToolTarget::Mcp {
                cfg: cfg.clone(),
                tool: s.tool.clone().unwrap_or_default(),
            },
            (None, Some(name)) => ToolTarget::Builtin { name: name.clone() },
            _ => {
                return Err(CoreError::Other(format!(
                    "工具「{}」缺少执行目标，请重新运行「Agent 启动」节点",
                    s.label
                )))
            }
        };
        out.push(ToolRef {
            exposed: s.exposed,
            label: s.label,
            description: s.description,
            parameters: s.parameters,
            destructive: s.destructive,
            target,
        });
    }
    Ok(out)
}

/// 流程变量 → JSON。写记忆文件和回填对话历史都要用。
pub fn value_to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => Json::from(*f),
        Value::Str(s) => Json::String(s.clone()),
        Value::List(l) => Json::Array(l.iter().map(value_to_json).collect()),
        Value::Table(t) => Json::String(format!("[表格 {} 行]", t.len())),
        Value::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), value_to_json(v))).collect()),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_replaces_illegal_chars() {
        assert_eq!(sanitize("my server", "read.file"), "my_server_read_file");
        assert_eq!(sanitize("ok", "a-b_c"), "ok_a-b_c");
    }

    #[test]
    fn split_spec_accepts_dot_and_slash() {
        assert_eq!(split_spec("fs.read"), Some(("fs", "read")));
        assert_eq!(split_spec("fs/read"), Some(("fs", "read")));
        assert_eq!(split_spec("broken"), None);
        assert_eq!(split_spec(".read"), None);
    }

    #[test]
    fn resolve_builtin_http_get() {
        let tools = resolve_tools(&[], &["builtin.http_get".into()]).unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].exposed, "builtin_http_get");
        assert!(!tools[0].destructive);
        assert!(matches!(&tools[0].target, ToolTarget::Builtin { name } if name == "http_get"));
    }

    #[test]
    fn resolve_unknown_builtin_lists_available() {
        let err = resolve_tools(&[], &["builtin.nope".into()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("http_get"), "{err}");
    }

    #[test]
    fn resolve_unknown_server_points_to_market() {
        let err = resolve_tools(&[], &["nope.read".into()])
            .unwrap_err()
            .to_string();
        assert!(err.contains("插件市场"), "{err}");
    }

    #[test]
    fn duplicate_exposed_names_get_suffix() {
        let a = builtin_specs()[0].clone();
        let mut list = vec![a.clone()];
        push_unique(&mut list, a);
        assert_eq!(list[1].exposed, "builtin_http_get_2");
    }

    #[test]
    fn system_prompt_lists_tools_and_limit() {
        let tools = resolve_tools(&[], &["builtin.file_read".into()]).unwrap();
        let p = system_prompt(&tools, 6);
        assert!(p.contains("builtin.file_read"), "{p}");
        assert!(p.contains("最多 6 步"), "{p}");
        assert!(p.contains("一次只调用一个工具"), "{p}");
    }

    #[test]
    fn system_prompt_without_tools_says_so() {
        let p = system_prompt(&[], 8);
        assert!(p.contains("没有可用工具"), "{p}");
    }

    #[test]
    fn parse_args_rejects_non_object() {
        assert!(parse_args("[1,2]").is_err());
        assert_eq!(parse_args("").unwrap(), json!({}));
        assert_eq!(parse_args("{\"a\":1}").unwrap()["a"], json!(1));
    }

    #[test]
    fn clip_counts_chars_not_bytes() {
        assert_eq!(clip("中文中文", 3), "中文中…（已截断）");
    }

    #[test]
    fn trace_row_has_seven_columns() {
        let mut t = trace_table();
        push_trace(&mut t, 1, "想", "builtin.http_get", "{}", "ok", true, 12);
        assert_eq!(t.len(), 1);
        assert_eq!(t.columns.len(), 7);
        assert_eq!(t.get_by_name(0, "action"), Some(&Value::from("builtin.http_get")));
    }

    #[test]
    fn tool_snapshot_round_trips_builtin_and_mcp() {
        let tools = resolve_tools(&[], &["builtin.*".into()]).unwrap();
        let stored = tools_to_json(&tools);
        let back = tools_from_json(&stored).unwrap();
        assert_eq!(back.len(), tools.len());
        assert_eq!(back[0].exposed, tools[0].exposed);
        assert_eq!(back[0].label, tools[0].label);
        assert!(matches!(&back[0].target, ToolTarget::Builtin { name } if name == "http_get"));
        assert!(matches!(&back[1].target, ToolTarget::Builtin { name } if name == "file_read"));

        let mcp = ToolRef {
            exposed: "fs_read".into(),
            label: "fs.read".into(),
            description: "读文件".into(),
            parameters: json!({ "type": "object" }),
            destructive: true,
            target: ToolTarget::Mcp {
                cfg: ServerConfig::new("fs", "文件系统", crate::mcp::Transport::Stdio {
                    command: "echo".into(),
                    args: vec![],
                    env: Default::default(),
                }),
                tool: "read".into(),
            },
        };
        let back = tools_from_json(&tools_to_json(&[mcp])).unwrap();
        assert!(back[0].destructive);
        assert!(matches!(&back[0].target, ToolTarget::Mcp { cfg, tool } if cfg.id == "fs" && tool == "read"));
    }
}
