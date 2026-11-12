//! 本机设置：AI 端点、模型、API Key、网络。
//!
//! 文件叫 `settings.json`，整份就这一个文件——所以网络开关也放这里，
//! 不为一个布尔值再开一个 `net.json`。
//!
//! **Key 不进流程文件。** 流程 JSON 会被导出、分享、丢进版本库，
//! 一旦写进去就等于泄露；这里单独存一份，权限 0600，读出来也永远只回掩码。
//!
//! 用 JSON 而不是 plist/Keychain：
//! - Keychain 每次读都要弹授权（或者让用户选"始终允许"），对"跑一条流程读一次"太重；
//! - 明文文件确实不如 Keychain 安全，但它权限 0600、只在用户自己机器上，
//!   而真正会泄露 Key 的路径是"被写进流程文件分享出去"——那条已经堵死了。
//!
//! 如果将来要接企业部署，把这里换成 Keychain 即可，调用方不用改。

use std::path::{Path, PathBuf};

use crate::keychain;
use macrpa_core::ai::{AiConfig, DEFAULT_BASE_URL, DEFAULT_MODEL, DEFAULT_TIMEOUT_SECS};
use macrpa_core::bark::{BarkConfig, DEFAULT_SERVER as BARK_DEFAULT_SERVER};
use macrpa_core::webhook::{Channel, Kind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// 生图 / 视频 / 向量各自独立的端点。三项都空 = 沿用上面的对话配置，
    /// 这样"只想换个生图模型"的用户不用把端点和 Key 再抄一遍。
    #[serde(default)]
    pub image: ModelEndpoint,
    #[serde(default)]
    pub video: ModelEndpoint,
    #[serde(default)]
    pub embed: ModelEndpoint,
    /// 验证码 OCR 模型。必须支持图片输入；留空不算"沿用对话"，
    /// 而是回落到 macOS 自带 OCR（对话档通常是纯文本模型）。
    #[serde(default)]
    pub ocr: ModelEndpoint,
    /// 出网请求是否跟随 macOS 系统代理。
    ///
    /// 三态而不是 `bool`：`None` = 从没设置过（按默认"跟随"处理），
    /// 这样老版本写下的 settings.json（没有这个键）能自动落到默认值，
    /// 而用户显式关掉后不会被下一次读设置"改回默认"。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_system_proxy: Option<bool>,
    /// 小助手可切换的额外模型。
    ///
    /// 对话档（`model` + `base_url`）始终是默认项；这里存的是"同一个 Key
    /// 下另配的几个模型"或"另一家服务商"。每条自带端点与 Key，
    /// 留空则沿用对话档——所以只加一个模型名就够用。
    #[serde(default)]
    pub assistant_models: Vec<ModelPreset>,
    /// 手机推送（Bark）的默认配置。
    ///
    /// 和 AI Key 同样的理由放这里：设备 Key 泄露等于"谁都能给你手机推消息"，
    /// 而流程文件会被导出分享。`bark` 节点里留空的字段回落到这里。
    #[serde(default)]
    pub bark: BarkConfig,
    /// 群机器人通道（企业微信 / 飞书 / Slack）。
    ///
    /// 存整张表而不是单个：一个人可能同时要「运维群」和「发布群」。
    /// 地址里有 key / token，和 Bark 的设备 Key 同等敏感。
    #[serde(default)]
    pub webhooks: Vec<Channel>,
    /// 无人值守运行失败后的自动告警（热键 / 定时触发失败时推一条）。
    #[serde(default)]
    pub failure_notify: FailureNotify,
    /// Webhook 触发服务（本地端口监听）。
    #[serde(default)]
    pub webhook_trigger: WebhookTrigger,
    /// AI 语义自愈（规则自愈失败后让模型认领元素）。默认关。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heal_with_ai: bool,
    /// 百度翻译的凭证（APPID / 密钥 / API Key）。
    ///
    /// 独立于上面那套 AI 端点：翻译不是大模型，端点也不由用户配。
    /// 密钥与 API Key 同样走钥匙串 + 文件哨兵，导出设置不会带出真值。
    #[serde(default)]
    pub baidu: BaiduSettings,
}

/// 百度翻译凭证。
///
/// `appid` 不是秘密（它在每个请求里都明文出现），但它是"哪个账号"的标识，
/// 所以一起存这里。`secret` 与 `api_key` 存钥匙串，文件里只有哨兵。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BaiduSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appid: Option<String>,
    /// 平台分配的「密钥」：通用翻译的签名、大模型翻译的 sign 回落都用它
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// 大模型翻译的 API Key（管理控制台 → API Key 管理），可选
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// Webhook 触发服务的端口与开放范围。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebhookTrigger {
    /// 监听端口。空 / 0 = 默认 8787
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// 允许局域网访问。默认只绑 127.0.0.1——把"跑流程"的能力开放给
    /// 局域网是对网络环境的信任声明，必须用户显式打开。
    #[serde(default)]
    pub lan: bool,
}

pub const WEBHOOK_DEFAULT_PORT: u16 = 8787;

pub fn webhook_trigger_port(data_dir: &Path) -> u16 {
    load(data_dir)
        .webhook_trigger
        .port
        .filter(|p| *p > 0)
        .unwrap_or(WEBHOOK_DEFAULT_PORT)
}

pub fn webhook_trigger_lan(data_dir: &Path) -> bool {
    load(data_dir).webhook_trigger.lan
}

pub fn set_webhook_trigger_lan(data_dir: &Path, on: bool) -> Result<(), String> {
    let mut s = load(data_dir);
    s.webhook_trigger.lan = on;
    save(data_dir, &s)
}

/// 「运行失败 → 自动推送」的配置。
///
/// 只对**无人值守**的运行生效（手动跑失败时用户正看着屏幕）。
/// 三个通道都可选、可以同时选：Bark 到手机最快，群机器人让团队看见，
/// 邮件留档——半夜定时任务挂了，总得有人知道。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FailureNotify {
    /// 总开关。关 = 一个都不发（默认，行为与旧版一致）
    #[serde(default)]
    pub enabled: bool,
    /// 推到 Bark（用上面已配的 Bark 默认配置）
    #[serde(default)]
    pub bark: bool,
    /// 推到选中的群机器人通道 id
    #[serde(default)]
    pub webhook_ids: Vec<String>,
    /// 发邮件用的邮箱账号 id（email-accounts.json 里的一条）；空 = 不发邮件
    #[serde(default)]
    pub email_account: String,
}

/// 小助手可选的一个模型。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelPreset {
    /// 稳定 id（前端用它做选中值），新建时由前端生成
    pub id: String,
    /// 下拉里显示的名字；留空则用 model 名
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// 给界面看的模型条目：同样只回掩码。
#[derive(Debug, Clone, Serialize)]
pub struct ModelPresetView {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub has_key: bool,
    pub key_hint: String,
}

/// 一类模型的独立端点配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelEndpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// 给界面看的视图：**不含完整 Key**。
#[derive(Debug, Clone, Serialize)]
pub struct AiSettingsView {
    pub base_url: String,
    pub model: String,
    pub timeout_secs: u64,
    pub has_key: bool,
    /// 掩码，例如 `sk-…8f2a`；没有 Key 时为空
    pub key_hint: String,
    /// Key 是从环境变量读到的（用户没在界面里填过）
    pub from_env: bool,
    /// 生图 / 视频 / 向量 / 验证码模型的独立端点（不含完整 Key）
    pub image: EndpointView,
    pub video: EndpointView,
    pub embed: EndpointView,
    pub ocr: EndpointView,
    /// 小助手可切换的额外模型（不含明文 Key）
    pub assistant_models: Vec<ModelPresetView>,
    pub defaults: AiDefaults,
    /// AI 语义自愈开关（引擎行为，不是某个模型档位的属性）
    pub heal_with_ai: bool,
}

/// 一类模型端点给界面的视图。
///
/// `base_url` / `model` 回的是**用户存过的原文**（空 = 没填），
/// 生效值放在 `effective_*` 里供 placeholder 显示——如果回生效值，
/// 保存时就会把对话模型的配置固化进来，「沿用」语义就死了。
#[derive(Debug, Clone, Serialize)]
pub struct EndpointView {
    pub base_url: String,
    pub model: String,
    pub own_key: bool,
    pub key_hint: String,
    /// 生效的端点 / 模型（已按"沿用对话配置"回落）
    pub effective_base_url: String,
    pub effective_model: String,
    /// 生效的 Key 是否存在（自己的或沿用对话的）
    pub has_key: bool,
    /// 三项都没填 = 完全沿用对话模型
    pub inherit: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiDefaults {
    pub base_url: String,
    pub model: String,
    pub timeout_secs: u64,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

pub fn load(data_dir: &Path) -> AiSettings {
    let Ok(text) = std::fs::read_to_string(file(data_dir)) else {
        return AiSettings::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(data_dir: &Path, s: &AiSettings) -> Result<(), String> {
    let path = file(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入设置失败：{e}"))?;

    // 含 Key 的文件不给同机其他用户读
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 把设置与环境变量合成运行时配置。设置里的值优先。
/// 对话模型的运行时配置：界面填的值 → 环境变量兜底。
pub fn ai_config(data_dir: &Path) -> AiConfig {
    merge(&load(data_dir), &ModelEndpoint::default(), AI_KEY_ID)
}

/// 百度翻译的运行时配置（密钥已从钥匙串解析成明文）。
///
/// 通用翻译只认「密钥」（签名鉴权），大模型翻译优先用 API Key、
/// 没有 Key 时回落「密钥」——所以 `ready` 是"APPID + 两者之一"。
pub fn baidu_config(data_dir: &Path) -> macrpa_core::baidu::BaiduConfig {
    let s = load(data_dir);
    let resolve = |v: &Option<String>, id: &str| -> String {
        v.as_deref()
            .map(|x| keychain::resolve(x, id))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    macrpa_core::baidu::BaiduConfig {
        appid: s
            .baidu
            .appid
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_string(),
        secret: resolve(&s.baidu.secret, BAIDU_SECRET_ID),
        api_key: resolve(&s.baidu.api_key, BAIDU_API_KEY_ID),
    }
}

/// 给界面看的百度翻译配置：**不回明文**，只回掩码与"有没有配"。
#[derive(Debug, Clone, Serialize)]
pub struct BaiduView {
    pub appid: String,
    pub has_secret: bool,
    pub secret_hint: String,
    pub has_api_key: bool,
    pub api_key_hint: String,
    /// APPID + 至少一个凭证都有了（决定界面「测试」按钮是否可点）
    pub ready: bool,
}

pub fn baidu_view(data_dir: &Path) -> BaiduView {
    let cfg = baidu_config(data_dir);
    let hint = |v: &str| if v.is_empty() { String::new() } else { mask(v) };
    BaiduView {
        appid: cfg.appid.clone(),
        has_secret: !cfg.secret.is_empty(),
        secret_hint: hint(&cfg.secret),
        has_api_key: !cfg.api_key.is_empty(),
        api_key_hint: hint(&cfg.api_key),
        ready: cfg.ready(),
    }
}

/// 保存百度翻译凭证。三态与 AI Key 一致：
/// `None` = 保持原样，`Some("")` = 清除，`Some("x")` = 覆盖。
pub fn save_baidu(
    data_dir: &Path,
    appid: Option<String>,
    secret: Option<String>,
    api_key: Option<String>,
) -> Result<(), String> {
    let mut s = load(data_dir);
    if let Some(v) = appid {
        let v = v.trim().to_string();
        s.baidu.appid = if v.is_empty() { None } else { Some(v) };
    }
    let field = |cur: &mut Option<String>, id: &str, incoming: Option<String>| {
        if let Some(k) = incoming {
            let mut f = cur.clone().unwrap_or_default();
            write_secret(&mut f, id, Some(k.trim()));
            *cur = if f.is_empty() { None } else { Some(f) };
        }
    };
    field(&mut s.baidu.secret, BAIDU_SECRET_ID, secret);
    field(&mut s.baidu.api_key, BAIDU_API_KEY_ID, api_key);
    save(data_dir, &s)
}

/// 钥匙串账号名（settings.json 各秘密字段的稳定标识，改了等于旧秘密丢失）
pub const AI_KEY_ID: &str = "ai.api_key";
pub const AI_IMAGE_KEY_ID: &str = "ai.image_key";
pub const AI_VIDEO_KEY_ID: &str = "ai.video_key";
pub const AI_EMBED_KEY_ID: &str = "ai.embed_key";
pub const AI_OCR_KEY_ID: &str = "ai.ocr_key";
pub const BARK_KEY_ID: &str = "bark.key";
pub const BAIDU_SECRET_ID: &str = "baidu.secret";
pub const BAIDU_API_KEY_ID: &str = "baidu.api_key";

/// 把"某类模型的独立端点"叠在对话配置上：每项独立回落
/// （该档存过的值 → 对话模型的值 → 环境变量）。
fn merge(s: &AiSettings, ep: &ModelEndpoint, ep_key_id: &str) -> AiConfig {
    let env = AiConfig::default();

    let pick = |stored: &Option<String>, fallback: Option<String>| -> String {
        stored
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .or_else(|| fallback.filter(|v| !v.trim().is_empty()))
            .unwrap_or_default()
    };

    // 对话模型的 Key：界面填的 → 环境变量。
    // 文件里可能是钥匙串哨兵：读的时候必须解析成真值（这一层是唯一出口，
    // 引擎和助手拿到的永远是明文或空，不需要知道哨兵协议的存在）。
    let stored_chat_key = s
        .api_key
        .as_deref()
        .map(|v| keychain::resolve(v, AI_KEY_ID))
        .unwrap_or_default();
    let chat_key = if stored_chat_key.trim().is_empty() {
        None
    } else {
        Some(stored_chat_key)
    }
    .or_else(|| env.api_key.clone());

    let ep_key = ep
        .api_key
        .as_deref()
        .map(|v| {
            // 独立档的钥匙串账号用模型档 id 区分不了（merge 不知道自己是谁）——
            // 所以独立档 Key 的钥匙串账号在 setter 里就定死了：文件值若不是
            // 哨兵，直接用；是哨兵，按调用方传入的 resolver 兜底。这里简化：
            // 独立档只支持明文与哨兵两种，哨兵按 merge 的 caller 传入的 id 解析。
            v.to_string()
        })
        .filter(|v| !v.trim().is_empty());
    let ep_key = ep_key.map(|v| keychain::resolve(&v, ep_key_id));

    AiConfig {
        base_url: pick(&ep.base_url, Some(pick(&s.base_url, Some(env.base_url)))),
        model: pick(&ep.model, Some(pick(&s.model, Some(env.model)))),
        api_key: {
            let k = pick(&ep_key, chat_key);
            if k.trim().is_empty() {
                None
            } else {
                Some(k)
            }
        },
        timeout_secs: s
            .timeout_secs
            .filter(|v| *v > 0)
            .unwrap_or(env.timeout_secs),
    }
}

/// 小助手这次用哪套配置。
///
/// `model_id` 为空（或指向已删除的条目）= 对话档；否则取那一条，
/// 端点 / Key 留空就回落到对话档——这样"只加一个模型名"也能直接用。
/// 回落到对话档而不是报错：用户删掉一个模型后，界面上残留的选中值
/// 不该让整轮对话失败。
pub fn assistant_config(data_dir: &Path, model_id: Option<&str>) -> AiConfig {
    let base = ai_config(data_dir);
    let Some(id) = model_id.map(str::trim).filter(|v| !v.is_empty()) else {
        return base;
    };
    let s = load(data_dir);
    let Some(p) = s.assistant_models.iter().find(|p| p.id == id) else {
        return base;
    };
    let pick = |v: &Option<String>, fallback: String| -> String {
        v.as_deref()
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .unwrap_or(fallback)
    };
    AiConfig {
        base_url: pick(&p.base_url, base.base_url.clone()),
        model: pick(&Some(p.model.clone()), base.model.clone()),
        api_key: match p.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(k) => {
                let resolved = keychain::resolve(k, &format!("ai.model.{}", p.id));
                if resolved.trim().is_empty() {
                    None
                } else {
                    Some(resolved)
                }
            }
            None => base.api_key.clone(),
        },
        timeout_secs: base.timeout_secs,
    }
}

/// 生成流程用的配置：在小助手当前配置的基础上，把"只会想不会快"的
/// 推理模型换成同端点的快模型，并把超时放宽。
///
/// 返回值第二项是**被换掉的模型名**（没换就是 `None`）。界面要把它写出来：
/// 用户在小助手底部选了 GLM-Z1，结果这条流程是 Qwen 生成的——不说清楚，
/// 下次他会以为选模型没用。
///
/// 为什么值得为这一处特判：生成流程是纯结构化输出，模型只需要吐一千多字
/// JSON。实测同一提示词，GLM-Z1-9B 54.6 秒（6208 字符思维链只换来 737 字符
/// JSON），Qwen2.5-7B-Instruct 8.2 秒。慢到超时不是"模型不好"，是拿推理
/// 模型干了不该它干的活。
pub fn flow_config(data_dir: &Path, model_id: Option<&str>) -> (AiConfig, Option<String>) {
    let mut cfg = assistant_config(data_dir, model_id);
    let original = cfg.model.clone();
    match macrpa_core::ai::flow_model_override(&cfg.base_url, &cfg.model) {
        Some(fast) => {
            cfg.model = fast.to_string();
            (cfg, Some(original))
        }
        None => {
            // 没换模型也可能慢（推理模型在别家端点）：把超时放宽到 3 分钟，
            // 默认 120 秒对"生成一份完整流程"经常不够，超时后整轮白等
            cfg.timeout_secs = cfg.timeout_secs.max(180);
            (cfg, None)
        }
    }
}

/// 整表替换小助手模型列表。
///
/// `api_key` 三态：`None` = 保留该 id 原来的 Key（界面只有掩码，没法回传明文），
/// `Some("")` = 清除，`Some("sk-…")` = 覆盖。新建条目没有旧值可留，传 `None`
/// 就是"没配 Key"（沿用对话档），不会把别的条目的 Key 串过来。
pub fn set_assistant_models(
    data_dir: &Path,
    list: Vec<(String, String, Option<String>, String, Option<String>)>,
) -> Result<(), String> {
    let mut s = load(data_dir);
    let old = s.assistant_models.clone();
    s.assistant_models = list
        .into_iter()
        .filter(|(_, _, _, model, _)| !model.trim().is_empty())
        .map(|(id, name, base_url, model, api_key)| {
            let id = id.trim().to_string();
            let keep = old
                .iter()
                .find(|p| p.id == id)
                .and_then(|p| p.api_key.clone());
            ModelPreset {
                id,
                name: name.trim().to_string(),
                base_url: base_url.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
                model: model.trim().to_string(),
                api_key: match api_key {
                    Some(k) => Some(k.trim().to_string()).filter(|v| !v.is_empty()),
                    None => keep,
                },
            }
        })
        .collect();
    save(data_dir, &s)
}

pub fn image_config(data_dir: &Path) -> AiConfig {
    merge(&load(data_dir), &load(data_dir).image, AI_IMAGE_KEY_ID)
}

pub fn video_config(data_dir: &Path) -> AiConfig {
    merge(&load(data_dir), &load(data_dir).video, AI_VIDEO_KEY_ID)
}

/// 验证码 OCR 模型。
///
/// 返回 `None` 表示这一档一个字都没填——引擎回落到 macOS 自带 OCR。
/// 不能像 image/video 那样无条件 `merge`：对话档往往是纯文本模型，
/// 把 `deepseek-chat` 拿去读图片只会得到 400，还不如用本机 Vision。
pub fn ocr_config(data_dir: &Path) -> Option<AiConfig> {
    let s = load(data_dir);
    let own = s.ocr.base_url.is_some() || s.ocr.model.is_some() || s.ocr.api_key.is_some();
    own.then(|| merge(&s, &s.ocr, AI_OCR_KEY_ID))
}

pub fn embed_config(data_dir: &Path) -> AiConfig {
    let s = load(data_dir);
    let mut cfg = merge(&s, &s.embed, AI_EMBED_KEY_ID);
    // 向量模型名**不能**跟着对话模型回落：拿 `deepseek-*` 去调 `/embeddings`
    // 只会得到 400/404，用户看到的是"知识库节点报错"，很难联想到模型名。
    // 端点与 Key 仍然沿用对话配置（多数服务商共用），只有模型名换默认向量模型。
    let own_model = s
        .embed
        .model
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if own_model.is_none() {
        cfg.model = macrpa_core::ai::DEFAULT_EMBED_MODEL.to_string();
    }
    cfg
}

/// 出网请求是否跟随系统代理。
///
/// 默认**跟随**：macOS 用户配了系统代理就是为了让应用走它，
/// 一个 RPA 工具悄悄绕过代理会表现成"网络坏了"。
pub fn use_system_proxy(data_dir: &Path) -> bool {
    load(data_dir).use_system_proxy.unwrap_or(true)
}

/// 只改这一个开关，其他设置原样保留（`load` → 改一个字段 → `save`）。
pub fn set_use_system_proxy(data_dir: &Path, on: bool) -> Result<(), String> {
    let mut s = load(data_dir);
    s.use_system_proxy = Some(on);
    save(data_dir, &s)
}

// ---------------------------------------------------------------- 通知（Bark）

/// 给界面看的 Bark 配置：**不含完整设备 Key**。
#[derive(Debug, Clone, Serialize)]
pub struct BarkView {
    /// 存过的服务器原文（空 = 用官方服务器）
    pub server: String,
    /// 官方服务器地址，界面拿它当 placeholder
    pub default_server: String,
    pub has_key: bool,
    /// 掩码，例如 `abcd…9f2e`
    pub key_hint: String,
    pub group: String,
    pub sound: String,
    pub level: String,
}

pub fn bark_config(data_dir: &Path) -> BarkConfig {
    let mut b = load(data_dir).bark;
    // 文件里可能是钥匙串哨兵：读的这层统一解析（settings.rs 头注释的旧决定
    // 已按"应用自己的 generic password 不弹授权"升级成混合方案，见 keychain.rs）
    b.key = keychain::resolve(&b.key, BARK_KEY_ID);
    b
}

/// 保存 Bark 配置。
///
/// `key` 是三态：`None` = 不动原来的（界面只拿到掩码，没法回传明文）；
/// `Some("")` = 清除；`Some("abcd1234")` = 覆盖。和 AI Key 的编辑语义一致。
pub fn set_bark(
    data_dir: &Path,
    server: String,
    key: Option<String>,
    group: String,
    sound: String,
    level: String,
) -> Result<(), String> {
    let mut s = load(data_dir);
    s.bark.server = server.trim().trim_end_matches('/').to_string();
    if let Some(k) = key {
        write_secret(&mut s.bark.key, BARK_KEY_ID, Some(k.trim()));
    }
    s.bark.group = group.trim().to_string();
    s.bark.sound = sound.trim().to_string();
    s.bark.level = level.trim().to_string();
    save(data_dir, &s)
}

pub fn bark_view(data_dir: &Path) -> BarkView {
    let b = bark_config(data_dir);
    let key = b.key.trim();
    BarkView {
        server: b.server.clone(),
        default_server: BARK_DEFAULT_SERVER.to_string(),
        has_key: !key.is_empty(),
        key_hint: if key.is_empty() {
            String::new()
        } else {
            mask(key)
        },
        group: b.group.clone(),
        sound: b.sound.clone(),
        level: b.level.clone(),
    }
}

// ---------------------------------------------------------------- 群机器人

/// 给界面看的通道条目：**不含完整地址**。
///
/// 只回主机名和尾部几位——足够用户认出"这是哪个群"（真正的区分靠 `name`），
/// 又不足以被人抄走往群里发消息。
#[derive(Debug, Clone, Serialize)]
pub struct WebhookView {
    pub id: String,
    /// `wecom` / `feishu` / `slack`，界面按它显示图标和说明
    pub kind: Kind,
    /// 平台全名，用户没起名时当标题
    pub kind_label: String,
    pub name: String,
    pub url_hint: String,
    pub has_url: bool,
}

pub fn webhook_channels(data_dir: &Path) -> Vec<Channel> {
    load(data_dir).webhooks
}

pub fn webhook_views(data_dir: &Path) -> Vec<WebhookView> {
    webhook_channels(data_dir)
        .into_iter()
        .map(|c| {
            // 先算完再移动字段：`display_name()` 借的是 `&self`
            let name = c.display_name();
            let kind_label = c.kind.label().to_string();
            let url_hint = mask_url(&c.url);
            let has_url = !c.url.trim().is_empty();
            WebhookView {
                id: c.id,
                kind: c.kind,
                kind_label,
                name,
                url_hint,
                has_url,
            }
        })
        .collect()
}

/// 新增或修改一个通道。
///
/// `id` 为空 = 新建（由这里生成 id）；否则按 id 覆盖。
/// `url` 为 `None` = 保留原来的地址——界面只有掩码，编辑时没法回传明文。
pub fn save_webhook(
    data_dir: &Path,
    id: String,
    kind: Kind,
    name: String,
    url: Option<String>,
) -> Result<(), String> {
    let mut s = load(data_dir);
    let id = id.trim().to_string();
    let url = url.map(|u| u.trim().to_string());
    let name = name.trim().to_string();

    if id.is_empty() {
        let new_id = uuid::Uuid::new_v4().to_string();
        let url = url.unwrap_or_default();
        if url.is_empty() {
            return Err("新建通道必须填 Webhook 地址".into());
        }
        s.webhooks.push(Channel {
            id: new_id,
            kind,
            name,
            url,
        });
        return save(data_dir, &s);
    }

    let Some(ch) = s.webhooks.iter_mut().find(|c| c.id == id) else {
        return Err(format!("找不到通道「{id}」"));
    };
    ch.kind = kind;
    ch.name = name;
    if let Some(u) = url {
        ch.url = u;
    }
    if ch.url.trim().is_empty() {
        return Err("Webhook 地址不能为空".into());
    }
    save(data_dir, &s)
}

pub fn delete_webhook(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut s = load(data_dir);
    let before = s.webhooks.len();
    s.webhooks.retain(|c| c.id != id);
    if s.webhooks.len() == before {
        return Err(format!("找不到通道「{id}」"));
    }
    save(data_dir, &s)
}

// ---------------------------------------------------------------- 失败自动告警

/// 秘密字段的三态写入（与界面 Key 输入框的三态语义一一对应）：
/// `Some("")` = 清除（钥匙串条目一并删掉）、`Some(明文)` = 写钥匙串、文件落哨兵、
/// `None` / 不调用 = 保留原值。文件里从此只有哨兵——导出、备份、同步都不带真值。
pub fn write_secret(field: &mut String, key_id: &str, incoming: Option<&str>) {
    match incoming {
        None => {}
        Some("") => {
            keychain::delete(key_id);
            *field = String::new();
        }
        Some(v) => {
            // 写失败（钥匙串异常）时保留明文并交由 0600 文件权限兜底：
            // "存不上钥匙串就把 Key 丢了"比"降级保存"更不可接受
            if keychain::store(key_id, v).is_ok() {
                *field = keychain::SENTINEL.to_string();
            } else {
                *field = v.to_string();
            }
        }
    }
}

/// AI 自愈开关（默认关）。开着但没配模型时引擎会自动跳过（ai_heal::suggest 内部兜底）。
pub fn ai_heal_enabled(data_dir: &Path) -> bool {
    load(data_dir).heal_with_ai
}

/// 只改 AI 自愈开关，其他设置原样保留。
pub fn set_heal_with_ai(data_dir: &Path, on: bool) -> Result<(), String> {
    let mut s = load(data_dir);
    s.heal_with_ai = on;
    save(data_dir, &s)
}

/// 读失败告警配置（引擎侧的失败推送用它决定发到哪里）。
pub fn failure_notify(data_dir: &Path) -> FailureNotify {
    load(data_dir).failure_notify
}

/// 整份替换失败告警配置。
pub fn set_failure_notify(data_dir: &Path, cfg: FailureNotify) -> Result<(), String> {
    let mut s = load(data_dir);
    s.failure_notify = cfg;
    save(data_dir, &s)
}

/// 地址掩码：只留主机名和尾部 4 位。
///
/// `https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=693a91f6-…` →
/// `qyapi.weixin.qq.com/…a91f6`。整串太长，塞进属性面板会把输入框撑爆；
/// 而用户认通道靠的是名字，不是地址。
fn mask_url(url: &str) -> String {
    let u = url.trim();
    if u.is_empty() {
        return String::new();
    }
    let host = u
        .split("://")
        .nth(1)
        .unwrap_or(u)
        .split('/')
        .next()
        .unwrap_or("");
    let tail: String = {
        let chars: Vec<char> = u.chars().collect();
        chars.iter().skip(chars.len().saturating_sub(4)).collect()
    };
    if host.is_empty() {
        format!("…{tail}")
    } else {
        format!("{host}/…{tail}")
    }
}

pub fn view(data_dir: &Path) -> AiSettingsView {
    let s = load(data_dir);
    let cfg = ai_config(data_dir);

    let stored_key = s
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let from_env = stored_key.is_none() && cfg.api_key.is_some();

    let endpoint_view = |ep: &ModelEndpoint, eff: &AiConfig| -> EndpointView {
        let own_key = ep.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty());
        let inherit = own_key.is_none()
            && ep.base_url.as_deref().map(str::trim).filter(|v| !v.is_empty()).is_none()
            && ep.model.as_deref().map(str::trim).filter(|v| !v.is_empty()).is_none();
        EndpointView {
            base_url: ep.base_url.clone().unwrap_or_default(),
            model: ep.model.clone().unwrap_or_default(),
            own_key: own_key.is_some(),
            key_hint: own_key.map(mask).unwrap_or_default(),
            effective_base_url: eff.base_url.clone(),
            effective_model: eff.model.clone(),
            has_key: eff.api_key.is_some(),
            inherit,
        }
    };

    AiSettingsView {
        base_url: cfg.base_url.clone(),
        model: cfg.model.clone(),
        timeout_secs: cfg.timeout_secs,
        has_key: cfg.api_key.is_some(),
        key_hint: cfg.api_key.as_deref().map(mask).unwrap_or_default(),
        from_env,
        image: endpoint_view(&s.image, &image_config(data_dir)),
        video: endpoint_view(&s.video, &video_config(data_dir)),
        embed: endpoint_view(&s.embed, &embed_config(data_dir)),
        // OCR 没配时用对话配置当 placeholder（界面显示"会沿用"），
        // 但运行时 `ocr_config` 返回 None，引擎走本机 OCR，不会拿对话模型去读图。
        ocr: endpoint_view(&s.ocr, &ocr_config(data_dir).unwrap_or_else(|| cfg.clone())),
        assistant_models: s
            .assistant_models
            .iter()
            .map(|p| ModelPresetView {
                id: p.id.clone(),
                name: if p.name.trim().is_empty() {
                    p.model.clone()
                } else {
                    p.name.clone()
                },
                base_url: p.base_url.clone().unwrap_or_default(),
                model: p.model.clone(),
                has_key: p.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty()).is_some(),
                key_hint: p
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(mask)
                    .unwrap_or_default(),
            })
            .collect(),
        defaults: AiDefaults {
            base_url: DEFAULT_BASE_URL.to_string(),
            model: DEFAULT_MODEL.to_string(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        },
        heal_with_ai: s.heal_with_ai,
    }
}

/// `sk-proj-abcdef...8f2a` → `sk-…8f2a`
///
/// 露出前 3 位是为了让用户能对上"这是我哪一把 Key"（同一个账号常有好几把），
/// 露后 4 位用于和厂商后台的最后四位核对。中间一律不显示。
fn mask(key: &str) -> String {
    let k = key.trim();
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 8 {
        return "…".into();
    }
    let head: String = chars.iter().take(3).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn mask_keeps_head_and_tail_only() {
        assert_eq!(mask("sk-proj-1234567890abcdef8f2a"), "sk-…8f2a");
        assert_eq!(mask("short"), "…");
    }

    #[test]
    fn flow_config_swaps_reasoning_model_on_siliconflow() {
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                model: Some("THUDM/GLM-Z1-9B-0414".into()),
                base_url: Some("https://api.siliconflow.cn/v1".into()),
                assistant_models: vec![ModelPreset {
                    id: "m1".into(),
                    name: "GLM-Z1".into(),
                    base_url: None,
                    model: "THUDM/GLM-Z1-9B-0414".into(),
                    api_key: None,
                }],
                ..Default::default()
            },
        )
        .unwrap();
        let (cfg, switched) = flow_config(&dir, Some("m1"));
        assert_eq!(cfg.model, macrpa_core::ai::FAST_FLOW_MODEL_SILICONFLOW);
        // 端点 / Key 跟着原来的走：换的只是"谁来写这份 JSON"
        assert_eq!(cfg.base_url, "https://api.siliconflow.cn/v1");
        assert_eq!(switched.as_deref(), Some("THUDM/GLM-Z1-9B-0414"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flow_config_keeps_fast_model_but_widens_timeout() {
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                model: Some("Qwen/Qwen2.5-14B-Instruct".into()),
                base_url: Some("https://api.siliconflow.cn/v1".into()),
                timeout_secs: Some(120),
                ..Default::default()
            },
        )
        .unwrap();
        let (cfg, switched) = flow_config(&dir, None);
        assert_eq!(cfg.model, "Qwen/Qwen2.5-14B-Instruct");
        assert!(switched.is_none(), "已经在用快模型，不该再换");
        // 出完整流程比一次普通对话慢，120 秒经常不够
        assert_eq!(cfg.timeout_secs, 180);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_then_load_roundtrips() {
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                model: Some("m".into()),
                api_key: Some("sk-12345678".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let s = load(&dir);
        assert_eq!(s.model.as_deref(), Some("m"));
        assert_eq!(s.api_key.as_deref(), Some("sk-12345678"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn view_never_exposes_the_key() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                api_key: Some("sk-secret-1234567890".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let v = view(&dir);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("secret"), "视图里不能出现 Key 全文：{json}");
        assert!(v.has_key);
        assert_eq!(v.key_hint, "sk-…7890");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn empty_settings_fall_back_to_defaults() {
        let dir = tmp();
        let cfg = ai_config(&dir);
        assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
        assert_eq!(cfg.model, DEFAULT_MODEL);
        assert_eq!(cfg.timeout_secs, DEFAULT_TIMEOUT_SECS);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn blank_stored_values_do_not_override_defaults() {
        // 用户在输入框里清空再保存，应该回到默认值而不是"端点为空"
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                base_url: Some("   ".into()),
                model: Some("".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = ai_config(&dir);
        assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
        assert_eq!(cfg.model, DEFAULT_MODEL);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn empty_endpoint_falls_back_to_chat_config() {
        // 生图档什么都没填：端点 / 模型 / Key 全部沿用对话模型
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                base_url: Some("https://api.example.com/v1".into()),
                model: Some("chat-model".into()),
                api_key: Some("sk-chat-key-12345678".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = image_config(&dir);
        assert_eq!(cfg.base_url, "https://api.example.com/v1");
        assert_eq!(cfg.model, "chat-model");
        assert_eq!(cfg.api_key.as_deref(), Some("sk-chat-key-12345678"));

        let v = view(&dir);
        assert!(v.image.inherit);
        assert_eq!(v.image.effective_model, "chat-model");
        assert!(v.image.has_key);
        assert_eq!(v.image.key_hint, "", "沿用的 Key 不显示自己的掩码");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn endpoint_overrides_field_by_field() {
        // 只填模型 = 只覆盖模型，端点和 Key 照旧沿用
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                base_url: Some("https://chat.example.com/v1".into()),
                api_key: Some("sk-chat-key-12345678".into()),
                image: ModelEndpoint {
                    model: Some("img-model".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = image_config(&dir);
        assert_eq!(cfg.base_url, "https://chat.example.com/v1");
        assert_eq!(cfg.model, "img-model");
        assert_eq!(cfg.api_key.as_deref(), Some("sk-chat-key-12345678"));

        let v = view(&dir);
        assert!(!v.image.inherit);
        assert_eq!(v.image.base_url, "", "视图回的是存过的原文（空 = 沿用）");
        assert_eq!(v.image.model, "img-model");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn endpoint_key_beats_chat_key_beats_env() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                api_key: Some("sk-chat-key-12345678".into()),
                embed: ModelEndpoint {
                    api_key: Some("sk-embed-key-87654321".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = embed_config(&dir);
        assert_eq!(cfg.api_key.as_deref(), Some("sk-embed-key-87654321"));

        // 清空独立 Key 后回落到对话模型的 Key
        save(
            &dir,
            &AiSettings {
                api_key: Some("sk-chat-key-12345678".into()),
                embed: ModelEndpoint {
                    api_key: None,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = embed_config(&dir);
        assert_eq!(cfg.api_key.as_deref(), Some("sk-chat-key-12345678"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 没设置过 = 跟随系统代理（macOS 用户的直觉：配了代理就是给应用用的）
    #[test]
    fn system_proxy_defaults_to_on() {
        let dir = tmp();
        assert!(use_system_proxy(&dir), "空设置应当默认跟随系统代理");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 显式关掉之后不能被"默认值"覆盖回来——三态存 `Option<bool>` 就是为了这个
    #[test]
    fn explicit_off_survives_reload() {
        let dir = tmp();
        set_use_system_proxy(&dir, false).unwrap();
        assert!(!use_system_proxy(&dir));
        // 再存一次别的设置，开关不能被顺手改回去
        let mut s = load(&dir);
        s.model = Some("m".into());
        save(&dir, &s).unwrap();
        assert!(!use_system_proxy(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 老版本写下的 settings.json 没有这个键，要能读进来并落到默认值
    #[test]
    fn legacy_file_without_proxy_key_falls_back_to_on() {
        let dir = tmp();
        std::fs::write(file(&dir), r#"{"model":"old-model"}"#).unwrap();
        assert_eq!(load(&dir).model.as_deref(), Some("old-model"));
        assert!(use_system_proxy(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 切开关不该碰 AI 配置（曾经把整个结构体重建过一次，Key 就丢了）
    #[test]
    fn toggling_proxy_keeps_ai_settings() {
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                base_url: Some("https://api.example.com/v1".into()),
                model: Some("m".into()),
                api_key: Some("sk-12345678".into()),
                ..Default::default()
            },
        )
        .unwrap();
        set_use_system_proxy(&dir, false).unwrap();
        let s = load(&dir);
        assert_eq!(s.model.as_deref(), Some("m"));
        assert_eq!(s.api_key.as_deref(), Some("sk-12345678"));
        assert_eq!(s.use_system_proxy, Some(false));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_file_is_not_world_readable() {        #[cfg(unix)]        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tmp();
            save(
                &dir,
                &AiSettings {
                    api_key: Some("sk-12345678".into()),
                    ..Default::default()
                },
            )
            .unwrap();
            let mode = std::fs::metadata(file(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "含 Key 的文件必须是 0600");
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    // ---- 通知（Bark）----

    #[test]
    fn bark_view_never_exposes_the_key() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        set_bark(
            &dir,
            "https://bark.example.com/".into(),
            Some("abcdefgh12345678".into()),
            "MacRPA".into(),
            "alarm".into(),
            "timeSensitive".into(),
        )
        .unwrap();
        let v = bark_view(&dir);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("12345678"), "视图里不能出现设备 Key 全文：{json}");
        assert!(v.has_key);
        assert_eq!(v.key_hint, "abc…5678");
        assert_eq!(v.server, "https://bark.example.com", "尾斜杠要抹掉");
        assert_eq!(v.group, "MacRPA");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Key 三态：None 保留、Some("") 清除、Some(v) 覆盖
    #[test]
    fn bark_key_is_tri_state() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        let base = || ("".to_string(), "g".to_string(), "".to_string(), "".to_string());

        set_bark(&dir, "".into(), Some("first-key-1234".into()), "g".into(), "".into(), "".into())
            .unwrap();
        // 只改分组，Key 传 None → 保留
        let (srv, grp, snd, lvl) = base();
        set_bark(&dir, srv, None, "新分组".into(), snd, lvl).unwrap();
        assert_eq!(bark_config(&dir).key, "first-key-1234");
        assert_eq!(bark_config(&dir).group, "新分组");

        // 传空串 → 清除
        let (srv, grp, snd, lvl) = base();
        set_bark(&dir, srv, Some("".into()), grp, snd, lvl).unwrap();
        assert!(bark_config(&dir).key.is_empty());
        assert!(!bark_view(&dir).has_key);
        std::fs::remove_dir_all(&dir).ok();
    }

    // ---- 群机器人 ----

    fn seed_webhook(dir: &Path) -> String {
        save_webhook(
            dir,
            "".into(),
            Kind::Wecom,
            "运维群".into(),
            Some("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=693a91f6-0000-1111".into()),
        )
        .unwrap();
        webhook_channels(dir)[0].id.clone()
    }

    #[test]
    fn webhook_view_never_exposes_the_url() {
        let dir = tmp();
        let id = seed_webhook(&dir);
        let v = &webhook_views(&dir)[0];
        assert_eq!(v.id, id);
        assert_eq!(v.name, "运维群");
        assert_eq!(v.kind_label, "企业微信群机器人");
        assert!(v.has_url);
        assert!(!v.url_hint.contains("693a91f6"), "完整 key 不能回给界面");
        assert!(v.url_hint.starts_with("qyapi.weixin.qq.com/"), "{}", v.url_hint);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 编辑时界面只有掩码，`url = None` 必须保留原地址
    #[test]
    fn editing_webhook_without_url_keeps_the_old_one() {
        let dir = tmp();
        let id = seed_webhook(&dir);
        save_webhook(&dir, id.clone(), Kind::Wecom, "改个名".into(), None).unwrap();
        let ch = &webhook_channels(&dir)[0];
        assert_eq!(ch.name, "改个名");
        assert!(ch.url.contains("693a91f6"), "地址被清空了：{}", ch.url);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn new_webhook_requires_a_url() {
        let dir = tmp();
        let err = save_webhook(&dir, "".into(), Kind::Slack, "s".into(), None).unwrap_err();
        assert!(err.contains("地址"), "{err}");
        assert!(webhook_channels(&dir).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn deleting_a_webhook_is_reported_when_missing() {
        let dir = tmp();
        let id = seed_webhook(&dir);
        delete_webhook(&dir, &id).unwrap();
        assert!(webhook_channels(&dir).is_empty());
        assert!(delete_webhook(&dir, &id).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 存通道不能顺手把 AI 配置或 Bark 冲掉
    #[test]
    fn saving_webhook_keeps_other_settings() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        set_bark(&dir, "".into(), Some("bk-1234".into()), "".into(), "".into(), "".into()).unwrap();
        seed_webhook(&dir);
        let s = load(&dir);
        // Key 进了钥匙串、文件里只剩哨兵；读配置时解析回真值
        assert_eq!(s.bark.key, crate::keychain::SENTINEL);
        assert_eq!(bark_config(&dir).key, "bk-1234");
        assert_eq!(s.webhooks.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 老版本 settings.json 没有 webhooks 键：读成空表，不报错
    #[test]
    fn legacy_file_without_webhooks_key_loads() {
        let dir = tmp();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(file(&dir), r#"{"model":"gpt-4o-mini"}"#).unwrap();
        assert!(webhook_channels(&dir).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 老版本 settings.json 没有 bark 键，要能读进来（默认空配置）
    #[test]
    fn legacy_file_without_bark_key_loads() {
        let dir = tmp();
        std::fs::write(file(&dir), r#"{"model":"old"}"#).unwrap();
        let b = bark_config(&dir);
        assert!(b.key.is_empty());
        assert_eq!(b.server_or_default(), BARK_DEFAULT_SERVER);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 存 Bark 不能顺手把 AI 配置冲掉（同一个文件，整份重写）
    #[test]
    fn saving_bark_keeps_ai_settings() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        save(
            &dir,
            &AiSettings {
                api_key: Some("sk-12345678".into()),
                model: Some("m".into()),
                ..Default::default()
            },
        )
        .unwrap();
        set_bark(&dir, "".into(), Some("bk-1234".into()), "".into(), "".into(), "".into()).unwrap();
        let s = load(&dir);
        assert_eq!(s.api_key.as_deref(), Some("sk-12345678"));
        assert_eq!(s.model.as_deref(), Some("m"));
        // Key 进钥匙串、文件剩哨兵；读配置解析回真值
        assert_eq!(s.bark.key, crate::keychain::SENTINEL);
        assert_eq!(bark_config(&dir).key, "bk-1234");
        std::fs::remove_dir_all(&dir).ok();
    }
}
