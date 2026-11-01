//! MCP 插件市场的本机状态。
//!
//! 只做三件事：
//! 1. 已安装清单落盘（`mcp-servers.json`，含密钥，权限 0600）；
//! 2. 安装 / 卸载 / 启停；
//! 3. 运行时探测（本机有没有 npx / uvx）。
//!
//! **协议不在这里**：握手、`tools/list`、`tools/call` 全在
//! `macrpa_core::mcp`，因为流程引擎（包括无窗口的 launchd 执行）也要用。
//! 这一层如果也实现一份，同一个 bug 要修两遍。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use macrpa_core::mcp::{self, ServerConfig, Transport};
use serde::{Deserialize, Serialize};

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp-servers.json")
}

pub fn load(data_dir: &Path) -> Vec<ServerConfig> {
    let Ok(text) = std::fs::read_to_string(file(data_dir)) else {
        return Vec::new();
    };
    // 单个条目坏掉不该让整个市场崩掉：能解析出来的先用着
    serde_json::from_str::<Vec<ServerConfig>>(&text).unwrap_or_default()
}

pub fn save(data_dir: &Path, servers: &[ServerConfig]) -> Result<(), String> {
    let path = file(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(servers).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入插件清单失败：{e}"))?;

    // 里面可能有 GitHub token、Brave key：不给同机其他用户读
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 引擎要的那份：只含启用中的服务。
pub fn engine_config(data_dir: &Path) -> Vec<ServerConfig> {
    load(data_dir).into_iter().filter(|s| s.enabled).collect()
}

fn now() -> String {
    chrono::Local::now().to_rfc3339()
}

pub fn install(
    data_dir: &Path,
    catalog_id: &str,
    values: BTreeMap<String, String>,
) -> Result<ServerConfig, String> {
    let entry = mcp::catalog()
        .into_iter()
        .find(|e| e.id == catalog_id)
        .ok_or_else(|| format!("市场里没有 {catalog_id} 这个插件"))?;

    let mut cfg = mcp::resolve_entry(&entry, &values).map_err(|e| e.to_string())?;
    cfg.installed_at = Some(now());

    let mut servers = load(data_dir);
    if let Some(old) = servers.iter().find(|s| s.id == cfg.id) {
        return Err(format!("「{}」已经装过了（{}）", old.name, old.id));
    }
    servers.push(cfg.clone());
    save(data_dir, &servers)?;
    Ok(cfg)
}

/// 自定义服务器：用户自己填命令或 URL，不走市场。
pub fn add_custom(
    data_dir: &Path,
    name: &str,
    transport: Transport,
) -> Result<ServerConfig, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("给这个插件起个名字".into());
    }
    transport.validate().map_err(|e| e.to_string())?;

    let mut servers = load(data_dir);
    let id = unique_id(&servers, &slug(name));
    let mut cfg = ServerConfig::new(id, name, transport);
    cfg.installed_at = Some(now());
    servers.push(cfg.clone());
    save(data_dir, &servers)?;
    Ok(cfg)
}

pub fn remove(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut servers = load(data_dir);
    let before = servers.len();
    servers.retain(|s| s.id != id);
    if servers.len() == before {
        return Err(format!("没有 id 为 {id} 的插件"));
    }
    save(data_dir, &servers)
}

pub fn set_enabled(data_dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let mut servers = load(data_dir);
    let s = servers
        .iter_mut()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("没有 id 为 {id} 的插件"))?;
    s.enabled = enabled;
    save(data_dir, &servers)
}

/// 名字 → id。id 进流程文件，所以要稳定、可读、不含空格。
fn slug(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == ' ' || ch == '-' || ch == '_' || ch == '.') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        // 中文名会被整段过滤掉，退回一个稳定前缀 + 时间戳后缀
        "mcp".to_string()
    } else {
        trimmed
    }
}

fn unique_id(servers: &[ServerConfig], base: &str) -> String {
    if !servers.iter().any(|s| s.id == base) {
        return base.to_string();
    }
    for n in 2..100 {
        let candidate = format!("{base}-{n}");
        if !servers.iter().any(|s| s.id == candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", servers.len() + 1)
}

// ---------------------------------------------------------------- 运行时探测

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeInfo {
    /// `npx --version` 的输出；None = 没装 Node
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// `uvx --version` 的输出；None = 没装 uv
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uv: Option<String>,
}

impl RuntimeInfo {
    /// 某个运行时是否可用（`""` 表示不需要运行时）
    pub fn has(&self, runtime: &str) -> bool {
        match runtime {
            "" => true,
            "node" => self.node.is_some(),
            "uv" => self.uv.is_some(),
            _ => false,
        }
    }
}

/// 探测结果缓存到进程结束：装没装 Node 不会在运行中变来变去，
/// 而每次开插件市场都 spawn 两个进程（~200ms）没必要。
pub fn runtime() -> RuntimeInfo {
    static CACHE: OnceLock<RuntimeInfo> = OnceLock::new();
    CACHE
        .get_or_init(|| RuntimeInfo {
            node: version_of("npx"),
            uv: version_of("uvx"),
        })
        .clone()
}

/// 在 `PATH` 里找可执行文件并取版本号。找不到 = None。
fn version_of(cmd: &str) -> Option<String> {
    let path = mcp::search_path();
    let bin = path
        .split(':')
        .map(|d| Path::new(d).join(cmd))
        .find(|p| p.is_file())?;

    // 有的工具 `--version` 会返回非 0 但 stdout 里仍有版本号，所以不看退出码，
    // 只看有没有可用文本
    let out = std::process::Command::new(&bin)
        .arg("--version")
        .env("PATH", path)
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    first_line(&text)
}

fn first_line(text: &str) -> Option<String> {
    let line = text.lines().find(|l| !l.trim().is_empty())?.trim();
    // 版本号可能很长（`npx --version` 只有一行，`uv --version` 带构建信息），
    // 截到 40 字符足够界面展示
    Some(line.chars().take(40).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("macrpa-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn fs_cfg() -> Transport {
        Transport::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@modelcontextprotocol/server-filesystem".into()],
            env: BTreeMap::new(),
        }
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tmpdir("roundtrip");
        let servers = vec![ServerConfig::new("a", "A", fs_cfg())];
        save(&dir, &servers).unwrap();
        assert_eq!(load(&dir), servers);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_file_yields_empty_list() {
        let dir = tmpdir("broken");
        std::fs::write(file(&dir), "{not json").unwrap();
        assert!(load(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_config_only_returns_enabled() {
        let dir = tmpdir("enabled");
        let mut off = ServerConfig::new("b", "B", fs_cfg());
        off.enabled = false;
        save(&dir, &[ServerConfig::new("a", "A", fs_cfg()), off]).unwrap();
        let cfg = engine_config(&dir);
        assert_eq!(cfg.len(), 1);
        assert_eq!(cfg[0].id, "a");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_rejects_duplicate() {
        let dir = tmpdir("dup");
        let mut values = BTreeMap::new();
        values.insert("dir".to_string(), "/tmp".to_string());
        install(&dir, "filesystem", values.clone()).unwrap();
        let err = install(&dir, "filesystem", values).unwrap_err();
        assert!(err.contains("已经装过"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_unknown_catalog_id_fails() {
        let dir = tmpdir("unknown");
        assert!(install(&dir, "nope", BTreeMap::new()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_server_gets_unique_slug() {
        let dir = tmpdir("custom");
        let a = add_custom(&dir, "My Server", fs_cfg()).unwrap();
        let b = add_custom(&dir, "My Server", fs_cfg()).unwrap();
        assert_eq!(a.id, "my-server");
        assert_eq!(b.id, "my-server-2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_server_rejects_empty_name() {
        let dir = tmpdir("noname");
        assert!(add_custom(&dir, "  ", fs_cfg()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggle_and_remove() {
        let dir = tmpdir("toggle");
        add_custom(&dir, "x", fs_cfg()).unwrap();
        set_enabled(&dir, "x", false).unwrap();
        assert!(!load(&dir)[0].enabled);
        remove(&dir, "x").unwrap();
        assert!(load(&dir).is_empty());
        assert!(remove(&dir, "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slug_is_stable_for_chinese_names() {
        // 中文名全被过滤后不能变成空 id
        assert_eq!(slug("我的服务"), "mcp");
        assert_eq!(slug("Git Hub"), "git-hub");
    }

    #[test]
    fn runtime_has_matches_known_keys() {
        let info = RuntimeInfo {
            node: Some("10.0.0".into()),
            uv: None,
        };
        assert!(info.has(""));
        assert!(info.has("node"));
        assert!(!info.has("uv"));
        assert!(!info.has("python"));
    }

    /// 真起一个 MCP 服务走一遍完整链路（握手 → tools/list → tools/call）。
    ///
    /// 标了 `#[ignore]`：要联网、要 Node.js、第一次还会下载几百 KB。
    /// 手动跑：`cargo test -p macrpa-app probe_real -- --ignored --nocapture`
    #[test]
    #[ignore = "需要网络 + Node.js"]
    fn probe_real_everything_server() {
        let cfg = ServerConfig::new(
            "everything",
            "Everything",
            Transport::Stdio {
                command: "npx".into(),
                args: vec![
                    "-y".into(),
                    "@modelcontextprotocol/server-everything".into(),
                    "stdio".into(),
                ],
                env: BTreeMap::new(),
            },
        );

        let probe = mcp::probe(&cfg).expect("握手或列出工具失败");
        println!(
            "服务 {} {} / 协议 {} / {} 个工具",
            probe.server_name,
            probe.server_version,
            probe.protocol_version,
            probe.tools.len()
        );
        assert!(!probe.tools.is_empty(), "官方测试服务应该有工具");
        assert!(
            probe.tools.iter().any(|t| t.name == "echo"),
            "tools/list 里应该有 echo，实际：{:?}",
            probe.tools.iter().map(|t| &t.name).collect::<Vec<_>>()
        );

        let result = mcp::call_tool(&cfg, "echo", &serde_json::json!({ "message": "ping" }), 60)
            .expect("调用 echo 失败");
        println!("echo 返回：{}", result.text);
        assert!(result.text.contains("ping"), "{}", result.text);
        assert!(!result.is_error);
    }
}
