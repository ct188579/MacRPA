//! AI 小助手命令：对话 / 生成流程 / 修复流程 / 诊断。
//!
//! 助手只"提案"，落地动作由前端在拿到结果后调用已有的 flow 命令完成
//! （新建 / 覆盖保存 / 重跑）。"逐项确认 / 智能放行 / 自由执行"三档权限已移除：
//! 小助手的主路径就是"说一句话直接建流程"，额外确认只会让它变慢。
//! 真正需要保护的是**流程文件能不能打开**——那由 core 的语法复核兜底。
//!
//! `assistant_chat_stream` 是主路径：思考过程与正文分两条事件推给界面。
//! 端点不支持 SSE 时前端改调 `assistant_chat`（非流式）兜底。

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::State;

use macrpa_core::assistant::{self, AssistAction, FlowProposal, StreamKind};
use macrpa_core::flow::Flow;

use crate::settings;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct AssistantChatResult {
    pub text: String,
    /// 结构化动作（build_flow / fix_flow / diagnose / chat），前端渲染成动作卡片
    pub action: AssistAction,
    pub model: String,
}

/// 流式增量事件。`kind=reasoning` 进折叠的思考区，`kind=text` 进正文气泡。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamEvent {
    Reasoning { text: String },
    Text { text: String },
}

#[tauri::command]
pub async fn assistant_chat(
    state: State<'_, AppState>,
    history: Vec<assistant::ChatTurn>,
    message: String,
    model_id: Option<String>,
    images: Option<Vec<String>>,
) -> Result<AssistantChatResult, String> {
    // 用户在小助手底部选了别的模型就用那一条；没选（或条目已被删）= 对话档
    let cfg = settings::assistant_config(&state.data_dir, model_id.as_deref());
    let model = cfg.model.clone();
    let images = images.unwrap_or_default();
    let reply = tauri::async_runtime::spawn_blocking(move || {
        assistant::chat(&cfg, &history, &message, None, &images)
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))?
    .map_err(|e| e.to_string())?;
    Ok(AssistantChatResult {
        text: reply.text,
        action: reply.action,
        model,
    })
}

/// 流式对话。每段增量通过 `on_event` 推送；返回值是完整结果（含 action）。
///
/// 注意：这里没有取消参数。用户点"停止"时前端直接丢弃本轮的 channel——
/// 请求仍在后台跑完（后端读流不会因此中断），但界面不再更新，
/// 下一条消息也不会被上一轮污染。为一次聊天引入取消登记表不划算。
#[tauri::command]
pub async fn assistant_chat_stream(
    state: State<'_, AppState>,
    history: Vec<assistant::ChatTurn>,
    message: String,
    model_id: Option<String>,
    images: Option<Vec<String>>,
    on_event: Channel<StreamEvent>,
) -> Result<AssistantChatResult, String> {
    let cfg = settings::assistant_config(&state.data_dir, model_id.as_deref());
    let model = cfg.model.clone();
    let images = images.unwrap_or_default();
    let reply = tauri::async_runtime::spawn_blocking(move || {
        assistant::chat_stream(&cfg, &history, &message, None, &images, |kind, text| {
            let ev = match kind {
                StreamKind::Reasoning => StreamEvent::Reasoning {
                    text: text.to_string(),
                },
                StreamKind::Text => StreamEvent::Text {
                    text: text.to_string(),
                },
            };
            // 发送失败只可能是前端把面板关了：不是错误，静默丢
            let _ = on_event.send(ev);
        })
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))?
    .map_err(|e| e.to_string())?;
    Ok(AssistantChatResult {
        text: reply.text,
        action: reply.action,
        model,
    })
}

#[derive(Debug, Serialize)]
pub struct FlowProposalResult {
    pub explanation: String,
    pub flow: Flow,
    pub issues: Vec<String>,
    /// 实际写入工作目录的文件路径（生成成功就一定有，不再等用户点保存）
    pub saved_path: Option<String>,
    /// 落点被改写时的说明（模型给了工作目录外的路径，文件被拉回来了）
    pub saved_note: Option<String>,
    /// 这次真正用来生成流程的模型
    pub model: String,
    /// 被自动换掉的模型名：用户选的是推理模型，生成时换成了同端点的快模型
    pub model_switched_from: Option<String>,
}

impl FlowProposalResult {
    /// 生成结果直接落到工作目录。
    ///
    /// 小助手的主路径是"说一句话就拿到一条能跑的流程"，所以**不再等用户点
    /// 保存**：生成成功就落盘、登记进内存里的流程列表，左侧目录树立刻能看到。
    /// `hint` 只决定放进哪个子文件夹——模型给的绝对路径一律以工作目录为准
    /// （见 [`Workspace::save_ai_flow`]），否则文件会飘到桌面上去。
    fn into_workspace(state: &AppState, p: FlowProposal, hint: Option<String>) -> Self {
        let FlowProposal {
            explanation,
            mut flow,
            mut issues,
        } = p;
        let mut saved_path = None;
        let mut saved_note = None;
        // 只有流程本身没问题才落盘：把坏流程写成文件，用户下次打开就渲染失败
        if issues.is_empty() {
            // id 撞车会污染流程库（加载时同 id 只认第一个），换一个新的
            {
                let flows = state.flows.lock().unwrap();
                if flows.iter().any(|f| f.id == flow.id) {
                    let u = uuid::Uuid::new_v4().to_string();
                    flow.id = format!("flow-{}", &u[..8]);
                }
            }
            match state.ws.save_ai_flow(&flow, hint.as_deref()) {
                Ok((path, note)) => {
                    saved_path = Some(path.to_string_lossy().to_string());
                    saved_note = note;
                    // 树里靠「文件路径 ↔ 流程 id」对号入座，不登记就会显示成坏文件
                    state.flows.lock().unwrap().push(flow.clone());
                }
                Err(e) => issues.push(format!("保存到工作目录失败：{e}")),
            }
        }
        Self {
            explanation,
            flow,
            issues,
            saved_path,
            saved_note,
            model: String::new(),
            model_switched_from: None,
        }
    }

    /// 只包装结果，不动磁盘：修复流程的位置由它在工作目录里的原文件决定，
    /// 用户在运行面板点「应用」时才写回去。
    fn proposed(p: FlowProposal) -> Self {
        Self {
            explanation: p.explanation,
            flow: p.flow,
            issues: p.issues,
            saved_path: None,
            saved_note: None,
            model: String::new(),
            model_switched_from: None,
        }
    }

    /// 记下这次实际用的模型，供界面说明
    fn with_model(mut self, model: String, switched_from: Option<String>) -> Self {
        self.model = model;
        self.model_switched_from = switched_from;
        self
    }
}

/// 按需求生成一条新流程。后端带自愈重试 + JSON 语法复核；
/// 复核通过就直接写进**工作目录**——左侧目录树看到的东西才是用户认的"建好了"。
///
/// `model_id` 是小助手面板里选中的模型。生成走这条配置，但会经过
/// [`settings::flow_config`] 的"别拿推理模型出 JSON"换挡。
#[tauri::command]
pub async fn assistant_build_flow(
    state: State<'_, AppState>,
    requirement: String,
    path: Option<String>,
    model_id: Option<String>,
) -> Result<FlowProposalResult, String> {
    let (cfg, switched) = settings::flow_config(&state.data_dir, model_id.as_deref());
    let model = cfg.model.clone();
    let custom = crate::custom_nodes::engine_config(&state.data_dir);
    let proposal = tauri::async_runtime::spawn_blocking(move || {
        assistant::build_flow(&cfg, &requirement, &custom)
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))?;
    Ok(FlowProposalResult::into_workspace(state.inner(), proposal, path).with_model(model, switched))
}

/// 修复一条已有流程。failure 是给模型看的失败摘要（节点 + 报错）。
///
/// 同样走 `flow_config`：修流程也是"吐一份 JSON"，推理模型只会让它更慢。
#[tauri::command]
pub async fn assistant_fix_flow(
    state: State<'_, AppState>,
    flow: Flow,
    failure: String,
    model_id: Option<String>,
) -> Result<FlowProposalResult, String> {
    let (cfg, switched) = settings::flow_config(&state.data_dir, model_id.as_deref());
    let model = cfg.model.clone();
    let custom = crate::custom_nodes::engine_config(&state.data_dir);
    let proposal = tauri::async_runtime::spawn_blocking(move || {
        assistant::fix_flow(&cfg, &flow, &failure, &custom)
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))?;
    Ok(FlowProposalResult::proposed(proposal).with_model(model, switched))
}

#[derive(Debug, Serialize)]
pub struct DiagnosisResult {
    pub diagnosis: String,
}

/// 一键 AI 诊断：只解释报错，不改流程。
#[tauri::command]
pub async fn assistant_diagnose(
    state: State<'_, AppState>,
    flow: Flow,
    error_text: String,
) -> Result<DiagnosisResult, String> {
    let cfg = settings::ai_config(&state.data_dir);
    let text = tauri::async_runtime::spawn_blocking(move || {
        assistant::diagnose_error(&cfg, &flow, &error_text)
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))?
    .map_err(|e| e.to_string())?;
    Ok(DiagnosisResult { diagnosis: text })
}
