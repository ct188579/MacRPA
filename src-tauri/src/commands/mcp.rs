//! 插件市场（MCP）相关的 Tauri 命令。
//!
//! 所有命令都返回**整份** `MarketView`：界面做一次 `setState` 就能保持一致。
//! 分别返回"新装的那个"再让前端自己拼，很容易出现"装了但工具列表没刷新"。

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use macrpa_core::mcp::{self, CatalogEntry, Probe, ServerConfig, Tool, Transport};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::mcp::{self as registry, RuntimeInfo};
use crate::state::AppState;

/// 一次探测的缓存。存下来是为了重开市场时还能看到工具列表，
/// 而不用每次都重新握手（`npx` 冷启动要好几秒）。
#[derive(Debug, Clone, Default)]
pub struct ProbeCache {
    pub tools: Vec<Tool>,
    pub server_name: String,
    pub server_version: String,
    pub protocol_version: String,
    pub probed_at: String,
    pub ms: u64,
    pub error: Option<String>,
}

impl ProbeCache {
    fn from_probe(p: &Probe, ms: u64) -> Self {
        Self {
            tools: p.tools.clone(),
            server_name: p.server_name.clone(),
            server_version: p.server_version.clone(),
            protocol_version: p.protocol_version.clone(),
            probed_at: chrono::Local::now().format("%H:%M:%S").to_string(),
            ms,
            error: None,
        }
    }

    fn failed(err: &str, ms: u64) -> Self {
        Self {
            tools: Vec::new(),
            server_name: String::new(),
            server_version: String::new(),
            protocol_version: String::new(),
            probed_at: chrono::Local::now().format("%H:%M:%S").to_string(),
            ms,
            error: Some(err.to_string()),
        }
    }
}

/// 界面用的单个插件视图。
#[derive(Debug, Clone, Serialize)]
pub struct MarketServer {
    #[serde(flatten)]
    pub config: ServerConfig,
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub protocol_version: String,
    /// 上次探测时间（`HH:MM:SS`），空 = 还没测过
    #[serde(default)]
    pub probed_at: String,
    #[serde(default)]
    pub probe_ms: u64,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// 市场条目 + "本机能不能跑"。
#[derive(Debug, Clone, Serialize)]
pub struct CatalogItem {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    /// 需要的运行时已就绪。false 时界面提示"先装 Node.js / uv"，
    /// 而不是让用户点了安装再看 ENOENT
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MarketView {
    pub entries: Vec<CatalogItem>,
    pub servers: Vec<MarketServer>,
    pub runtime: RuntimeInfo,
}

/// 给界面看的传输配置：**密钥一律掩码**。
///
/// 和 `settings.rs` 的 AI Key 同一套规矩：密钥只在"引擎执行"时从文件读，
/// 界面只需要知道"有没有设置"，不需要知道值。
fn masked(t: &Transport) -> Transport {
    match t {
        Transport::Stdio { command, args, env } => Transport::Stdio {
            command: command.clone(),
            args: args.clone(),
            env: env
                .iter()
                .map(|(k, v)| {
                    let shown = if v.trim().is_empty() {
                        String::new()
                    } else {
                        "••••••".to_string()
                    };
                    (k.clone(), shown)
                })
                .collect(),
        },
        Transport::Http { url, headers } => Transport::Http {
            url: url.clone(),
            headers: headers
                .iter()
                .map(|h| match h.split_once(':') {
                    Some((k, v)) if !v.trim().is_empty() => format!("{k}: ••••••"),
                    _ => h.clone(),
                })
                .collect(),
        },
    }
}

/// 把清单与探测缓存合成视图。缓存里没有的工具列表就是空 ——
/// 界面据此显示"还没测试连接"，而不是假装"这个插件没有工具"。
fn view(state: &AppState) -> MarketView {
    let rt = registry::runtime();
    let cache = state.mcp_probes.lock().unwrap();
    let servers = registry::load(&state.data_dir)
        .into_iter()
        .map(|mut cfg| {
            cfg.transport = masked(&cfg.transport);
            let c = cache.get(&cfg.id).cloned().unwrap_or_default();
            MarketServer {
                config: cfg,
                tools: c.tools,
                server_name: c.server_name,
                server_version: c.server_version,
                protocol_version: c.protocol_version,
                probed_at: c.probed_at,
                probe_ms: c.ms,
                last_error: c.error,
            }
        })
        .collect();
    MarketView {
        entries: mcp::catalog()
            .into_iter()
            .map(|entry| CatalogItem {
                ready: rt.has(&entry.runtime),
                entry,
            })
            .collect(),
        servers,
        runtime: rt,
    }
}

/// 探测一个服务并写进缓存（阻塞调用放线程池，命令本身不会卡住）。
/// 返回错误文案（成功时 None），方便调用方决定要不要提示。
async fn probe_cached(state: &AppState, id: &str) -> Option<String> {
    let Ok(cfg) = find_cfg(state, id) else {
        return Some(format!("没有 id 为 {id} 的插件"));
    };

    let started = std::time::Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || mcp::probe(&cfg)).await;
    let ms = started.elapsed().as_millis() as u64;

    let cache = match result {
        Ok(Ok(p)) => ProbeCache::from_probe(&p, ms),
        Ok(Err(e)) => ProbeCache::failed(&e.to_string(), ms),
        Err(e) => ProbeCache::failed(&format!("探测线程异常：{e}"), ms),
    };
    let err = cache.error.clone();
    state.mcp_probes.lock().unwrap().insert(id.to_string(), cache);
    err
}

fn find_cfg(state: &AppState, id: &str) -> Result<ServerConfig, String> {
    registry::load(&state.data_dir)
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("没有 id 为 {id} 的插件"))
}

#[tauri::command]
pub fn mcp_market(state: State<'_, AppState>) -> MarketView {
    view(&state)
}

/// 从市场目录安装。装完立刻试连一次：让用户在点下"安装"的当下就知道
/// 这条命令在本机能不能跑起来，而不是等到流程跑到一半才报错。
#[tauri::command]
pub async fn install_mcp_server(
    state: State<'_, AppState>,
    catalog_id: String,
    values: BTreeMap<String, String>,
) -> Result<MarketView, String> {
    let cfg = registry::install(&state.data_dir, &catalog_id, values)?;
    probe_cached(&state, &cfg.id).await;
    Ok(view(&state))
}

#[derive(Debug, Deserialize)]
pub struct CustomMcp {
    pub name: String,
    /// `stdio` 或 `http`
    pub kind: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: String,
    /// 每行一个 `KEY=VALUE`
    #[serde(default)]
    pub env: String,
    #[serde(default)]
    pub url: String,
    /// 每行一个 `Name: Value`
    #[serde(default)]
    pub headers: String,
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[tauri::command]
pub async fn add_mcp_server(
    state: State<'_, AppState>,
    server: CustomMcp,
) -> Result<MarketView, String> {
    let transport = if server.kind == "http" {
        Transport::Http {
            url: server.url.trim().to_string(),
            headers: lines(&server.headers),
        }
    } else {
        // 参数按 shell 习惯用空格分隔。这里不做引号解析：
        // 需要带空格的参数请写成 URL 形式，或者用 JSON 参数（工具调用阶段）
        let args: Vec<String> = server
            .args
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();
        let mut env = BTreeMap::new();
        for line in lines(&server.env) {
            match line.split_once('=') {
                Some((k, v)) => {
                    env.insert(k.trim().to_string(), v.trim().to_string());
                }
                None => return Err(format!("环境变量要写成 KEY=VALUE：{line}")),
            }
        }
        Transport::Stdio {
            command: server.command.trim().to_string(),
            args,
            env,
        }
    };

    let cfg = registry::add_custom(&state.data_dir, &server.name, transport)?;
    probe_cached(&state, &cfg.id).await;
    Ok(view(&state))
}

#[tauri::command]
pub fn remove_mcp_server(state: State<'_, AppState>, id: String) -> Result<MarketView, String> {
    registry::remove(&state.data_dir, &id)?;
    state.mcp_probes.lock().unwrap().remove(&id);
    Ok(view(&state))
}

#[tauri::command]
pub fn set_mcp_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<MarketView, String> {
    registry::set_enabled(&state.data_dir, &id, enabled)?;
    Ok(view(&state))
}

/// 测试连接：握手 + 列工具。失败信息原样进视图
/// （服务端的 stderr 尾部会带在里面，通常一句话就能定位问题）。
#[tauri::command]
pub async fn probe_mcp_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<MarketView, String> {
    // 探测失败不抛异常：界面要同时拿到"失败原因"和"其余插件的状态"，
    // 把错误写进视图比中断整个刷新更好用
    probe_cached(&state, &id).await;
    Ok(view(&state))
}

/// 给流程节点用的工具摘要：名字 + 描述 + 参数 Schema + 只读提示。
#[derive(Debug, Clone, Serialize)]
pub struct McpToolOption {
    pub name: String,
    pub description: String,
    /// `inputSchema` 原样给前端，由它按 properties 生成表单
    pub schema: serde_json::Value,
    pub read_only: bool,
    pub destructive: bool,
}

/// 给流程节点选择器用：只要"启用中的服务 + 工具清单"。
#[derive(Debug, Clone, Serialize)]
pub struct McpOption {
    pub id: String,
    pub name: String,
    pub tools: Vec<McpToolOption>,
    pub probed: bool,
}

#[tauri::command]
pub fn mcp_options(state: State<'_, AppState>) -> Vec<McpOption> {
    let cache = state.mcp_probes.lock().unwrap().clone();
    registry::load(&state.data_dir)
        .into_iter()
        .filter(|s| s.enabled)
        .map(|s| {
            let c = cache.get(&s.id);
            McpOption {
                tools: c
                    .map(|c| {
                        c.tools
                            .iter()
                            .map(|t| McpToolOption {
                                name: t.name.clone(),
                                description: t.description.clone(),
                                schema: t.input_schema.clone(),
                                read_only: t.annotations.read_only_hint,
                                destructive: t.annotations.destructive_hint,
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                probed: c.map(|c| c.error.is_none() && !c.tools.is_empty()).unwrap_or(false),
                id: s.id,
                name: s.name,
            }
        })
        .collect()
}

/// 探测缓存类型别名，供 [`AppState`] 声明字段用。
pub type ProbeMap = Mutex<HashMap<String, ProbeCache>>;
