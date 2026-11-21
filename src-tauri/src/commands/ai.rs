//! AI 设置与连通性测试。

use std::time::Instant;

use serde::Serialize;
use tauri::State;

use macrpa_core::ai::{self, ChatRequest};

use crate::settings::{self, AiSettingsView, BaiduView};
use crate::state::AppState;

#[tauri::command]
pub fn get_ai_settings(state: State<'_, AppState>) -> AiSettingsView {
    settings::view(&state.data_dir)
}

/// 保存 AI 设置。
///
/// 对话档的 `base_url` / `model` / `timeout_secs` 与 `api_key` 一样是三态：
/// - `None`      → 保持原样（保存生图档时前端不会带对话档的值，不能误清空）
/// - `Some("")`  → 清除（回落默认值）
/// - `Some("xx")`→ 覆盖
///
/// `api_key` 的三态还有一层用意：不让界面拿到明文 Key，
/// 已保存的 Key 只显示掩码，输入框留空就是"不改"。
///
/// `timeout_secs`：`None` = 保持，`Some(0)` = 恢复默认，`Some(n)` = 覆盖。
#[tauri::command]
pub fn save_ai_settings(
    state: State<'_, AppState>,
    base_url: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
    timeout_secs: Option<u64>,
    image: Option<EndpointPatch>,
    video: Option<EndpointPatch>,
    embed: Option<EndpointPatch>,
    ocr: Option<EndpointPatch>,
) -> Result<AiSettingsView, String> {
    let mut s = settings::load(&state.data_dir);
    if let Some(v) = base_url {
        let v = v.trim().to_string();
        s.base_url = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = model {
        let v = v.trim().to_string();
        s.model = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = timeout_secs {
        s.timeout_secs = if v == 0 { None } else { Some(v) };
    }
    if let Some(k) = api_key {
        // Key 进钥匙串、文件落哨兵（"" = 清除；见 settings::write_secret）
        let mut field = s.api_key.clone().unwrap_or_default();
        settings::write_secret(&mut field, settings::AI_KEY_ID, Some(k.trim()));
        s.api_key = if field.is_empty() { None } else { Some(field) };
    }
    if let Some(p) = image {
        p.apply(&mut s.image);
    }
    if let Some(p) = video {
        p.apply(&mut s.video);
    }
    if let Some(p) = embed {
        p.apply(&mut s.embed);
    }
    if let Some(p) = ocr {
        p.apply(&mut s.ocr);
    }
    settings::save(&state.data_dir, &s)?;
    Ok(settings::view(&state.data_dir))
}

/// 保存小助手可切换的模型列表（整表替换）。
///
/// 单独一个命令而不是塞进 `save_ai_settings`：列表的增删改是"整份提交"，
/// 和对话档的三态补丁语义不同，混在一起容易把某个字段误清空。
#[tauri::command]
pub fn save_assistant_models(
    state: State<'_, AppState>,
    models: Vec<AssistantModelInput>,
) -> Result<AiSettingsView, String> {
    let list = models
        .into_iter()
        .map(|m| (m.id, m.name, m.base_url, m.model, m.api_key))
        .collect();
    settings::set_assistant_models(&state.data_dir, list)?;
    Ok(settings::view(&state.data_dir))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantModelInput {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub base_url: Option<String>,
    pub model: String,
    /// 三态：缺省 = 保留原 Key，"" = 清除，其它 = 覆盖
    pub api_key: Option<String>,
}

/// 生图 / 视频 / 向量端点的保存载荷。每个字段三种取值：
/// `None` = 保持原样，`Some("")` = 清除（回落对话模型），`Some("x")` = 覆盖。
///
/// 必须带 `rename_all = "camelCase"`：前端传的是 `baseUrl` / `apiKey`，
/// serde 默认按 `base_url` 精确匹配，少这个属性端点字段永远反序列化成
/// `None`（保存"成功"但值被静默丢弃）。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointPatch {
    base_url: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
}

impl EndpointPatch {
    fn apply(self, ep: &mut settings::ModelEndpoint) {
        let field = |cur: &mut Option<String>, v: Option<String>| {
            if let Some(v) = v {
                let v = v.trim().to_string();
                *cur = if v.is_empty() { None } else { Some(v) };
            }
        };
        field(&mut ep.base_url, self.base_url);
        field(&mut ep.model, self.model);
        field(&mut ep.api_key, self.api_key);
    }
}

#[derive(Debug, Serialize)]
pub struct AiTestResult {
    pub model: String,
    pub latency_ms: u64,
    pub reply: String,
}

/// 用当前设置真发一次最小请求。
///
/// 为什么值得单独做一个按钮：Key 错、端点错、余额不足、模型名写错，
/// 这四种情况的报错长得完全不一样，但都表现为"流程跑到 AI 节点才失败"。
/// 在设置页当场试一次，能把排查从"翻日志猜"变成"看这一行"。
#[tauri::command]
pub async fn test_ai_connection(state: State<'_, AppState>) -> Result<AiTestResult, String> {
    let cfg = settings::ai_config(&state.data_dir);
    let model = cfg.model.clone();

    let started = Instant::now();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        ai::chat(
            &cfg,
            &ChatRequest {
                system: Some("你是一个连通性测试端点，只回复用户要求的内容。"),
                user: "只回复两个字：可用",
                history: Vec::new(),
                json_mode: false,
                model: None,
                // 测试要快、要稳定：温度 0 + 极小的输出上限
                temperature: Some(0.0),
                max_tokens: Some(16),
                images: Vec::new(),
                extra: None,
            },
        )
    })
    .await
    .map_err(|e| format!("测试线程异常：{e}"))?;
    let latency_ms = started.elapsed().as_millis() as u64;

    let reply = match outcome {
        Ok(r) => r,
        /*
         * 推理模型（deepseek-flash / R1 / GLM-Z1 这类）会先把 16 token 的预算
         * 全花在 `reasoning_content` 上，正文是空的，core 按"被截断"报错。
         * 但这里的目的是验证 Key / 端点 / 模型名，**HTTP 200 就已经说明通了**——
         * 把它当成失败去吓用户是错的。真实输出留给正常对话。
         */
        Err(e) if ai::is_truncated(&e) => {
            return Ok(AiTestResult {
                model,
                latency_ms,
                reply: "（已连通，输出预算被模型的思考过程用尽）".to_string(),
            })
        }
        Err(e) => return Err(e.to_string()),
    };

    Ok(AiTestResult {
        model: if reply.model.is_empty() {
            model
        } else {
            reply.model
        },
        latency_ms,
        reply: reply.text.trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 前端传的是 camelCase（baseUrl / apiKey）。少 `rename_all` 时
    /// `base_url` 永远是 None，保存"成功"但端点被静默丢弃——回归过一次。
    #[test]
    fn endpoint_patch_accepts_camel_case_keys() {
        let p: EndpointPatch =
            serde_json::from_str(r#"{"baseUrl":"https://x/v1","model":"m","apiKey":"sk-1"}"#)
                .expect("camelCase 键必须能反序列化");
        let mut ep = settings::ModelEndpoint::default();
        p.apply(&mut ep);
        assert_eq!(ep.base_url.as_deref(), Some("https://x/v1"));
        assert_eq!(ep.model.as_deref(), Some("m"));
        assert_eq!(ep.api_key.as_deref(), Some("sk-1"));
    }

    /// 三态：缺字段 = 保持原样，"" = 清除。
    #[test]
    fn endpoint_patch_missing_and_empty_semantics() {
        let mut ep = settings::ModelEndpoint {
            base_url: Some("https://keep/v1".into()),
            model: Some("keep".into()),
            api_key: Some("sk".into()),
        };
        let p: EndpointPatch = serde_json::from_str(r#"{"baseUrl":"", "model":"new"}"#).unwrap();
        p.apply(&mut ep);
        assert_eq!(ep.base_url, None, "空串 = 清除");
        assert_eq!(ep.model.as_deref(), Some("new"));
        assert_eq!(ep.api_key.as_deref(), Some("sk"), "缺字段 = 保持原样");
    }
}

/// AI 语义自愈开关（设置 → AI → 高级）。
#[tauri::command]
pub fn set_heal_with_ai(state: State<'_, AppState>, on: bool) -> Result<bool, String> {
    crate::settings::set_heal_with_ai(&state.data_dir, on)?;
    Ok(crate::settings::ai_heal_enabled(&state.data_dir))
}

// ---------------------------------------------------------------- 百度翻译

/// 百度翻译凭证（只回掩码）。
///
/// 单独一组命令而不是塞进 `get_ai_settings`：翻译跟大模型端点没有关系，
/// 混进 AI 视图会让"我只想配个翻译"的人以为还得先填个模型端点。
#[tauri::command]
pub fn get_baidu_settings(state: State<'_, AppState>) -> BaiduView {
    crate::settings::baidu_view(&state.data_dir)
}

/// 保存百度翻译凭证。三项都是三态：`None` = 保持，`""` = 清除，其它 = 覆盖。
#[tauri::command]
pub fn save_baidu_settings(
    state: State<'_, AppState>,
    appid: Option<String>,
    secret: Option<String>,
    api_key: Option<String>,
) -> Result<BaiduView, String> {
    crate::settings::save_baidu(&state.data_dir, appid, secret, api_key)?;
    Ok(crate::settings::baidu_view(&state.data_dir))
}

#[derive(Debug, Serialize)]
pub struct BaiduTestResult {
    pub text: String,
    pub latency_ms: u64,
    /// 这次用哪一档测的（`nmt` / `llm`），界面显示出来便于判断
    pub mode: String,
}

/// 用当前凭证真翻一句。
///
/// 为什么要试译而不是"检查 Key 格式"：百度这套错法特别多（APPID 与密钥
/// 不同账号、服务没开通、IP 白名单、签名算错都只表现为一个错误码），
/// 当场翻一句能把 54001 / 52003 这类错误直接摆在用户眼前。
#[tauri::command]
pub async fn test_baidu_translate(
    state: State<'_, AppState>,
) -> Result<BaiduTestResult, String> {
    let cfg = crate::settings::baidu_config(&state.data_dir);
    // 有密钥就先测通用接口（大多数人都只配了这个）；只配了 API Key 就测大模型
    let mode = if !cfg.secret.trim().is_empty() {
        macrpa_core::baidu::Mode::Nmt
    } else {
        macrpa_core::baidu::Mode::Llm
    };

    let started = Instant::now();
    let text = tauri::async_runtime::spawn_blocking(move || {
        macrpa_core::baidu::translate(&cfg, mode, "你好", "zh", "en", None, 20)
    })
    .await
    .map_err(|e| format!("测试线程异常：{e}"))?
    .map_err(|e| e.to_string())?;

    Ok(BaiduTestResult {
        text: text.trim().to_string(),
        latency_ms: started.elapsed().as_millis() as u64,
        mode: match mode {
            macrpa_core::baidu::Mode::Nmt => "nmt".into(),
            macrpa_core::baidu::Mode::Llm => "llm".into(),
        },
    })
}
