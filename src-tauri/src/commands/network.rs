//! 网络：出网请求是否跟随 macOS 系统代理。
//!
//! 决策点只有一个：[`macrpa_core::http::set_proxy`]。这里负责把
//! "设置里的开关 + 系统当前代理"翻译成 core 能吃的 [`ProxySpec`]，
//! 并回一份给界面看的视图（检测到什么、当前实际怎么走）。
//!
//! **为什么不让 http.rs 自己读系统配置**：core 是纯库，不该 fork `scutil`；
//! 而且"什么时候读"（启动、切开关、用户点重新检测）是应用层才知道的事。

use std::path::Path;

use serde::Serialize;
use tauri::State;

use macrpa_core::http::{self, ProxySpec};
use macrpa_platform::SystemProxy;

use crate::settings;
use crate::state::AppState;

/// 系统里检测到的代理。只用于显示，不参与路由决策。
#[derive(Debug, Serialize)]
pub struct DetectedProxy {
    pub http: Option<String>,
    pub https: Option<String>,
    pub socks5: Option<String>,
    pub pac_url: Option<String>,
    pub auto_discovery: bool,
    pub exceptions: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct NetworkView {
    pub use_system_proxy: bool,
    /// `None` = 系统里一个代理都没配
    pub proxy: Option<DetectedProxy>,
    /// 环境变量里的代理。开关关掉后不会用，界面要提示一句，
    /// 否则"我在终端里设了 HTTP_PROXY，怎么流程还是连不上"会很难查。
    pub env_proxy: Option<String>,
    /// 当前实际怎么走的一句话说明
    pub note: String,
}

fn env_proxy() -> Option<String> {
    [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .iter()
    .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
}

fn detected(sys: &SystemProxy) -> Option<DetectedProxy> {
    if sys.is_empty() && sys.pac_url.is_none() && !sys.auto_discovery {
        return None;
    }
    Some(DetectedProxy {
        http: sys.http.clone(),
        https: sys.https.clone(),
        socks5: sys.socks5.clone(),
        pac_url: sys.pac_url.clone(),
        auto_discovery: sys.auto_discovery,
        exceptions: sys.exceptions.clone(),
    })
}

/// 读设置 + 读系统代理 → 落到 core → 回视图。
///
/// 三处会调用它：应用启动（[`crate::state::AppState::new`]）、打开设置页、
/// 用户点「重新读取」。三处走同一份实现，避免"设置页显示开着但请求其实没走代理"。
pub fn apply(data_dir: &Path) -> NetworkView {
    let on = settings::use_system_proxy(data_dir);
    let sys = macrpa_platform::system_proxy();

    if on {
        // 开着但一个代理都没配时也给 `Some(空 spec)`：那样 reqwest 会照旧读
        // 环境变量（CI / 服务器里只设 HTTPS_PROXY 的场景），而不是被我们掐死。
        http::set_proxy(Some(ProxySpec {
            http: sys.http.clone(),
            https: sys.https.clone(),
            socks5: sys.socks5.clone(),
            exceptions: sys.exceptions.clone(),
        }));
    } else {
        // 关 = 确定直连。不退回去听环境变量，否则"关了还在走代理"没法解释。
        http::set_proxy(None);
    }

    let env = env_proxy();
    let note = if !on {
        "已关闭：所有出网请求直连，环境变量里的代理也不会用".to_string()
    } else if !sys.is_empty() {
        "已开启：跟随系统代理".to_string()
    } else if env.is_some() {
        // 系统没配（或只配了跑不了的 PAC）时 reqwest 会读环境变量，
        // 所以这句不能写成"当前直连"
        "系统没有可用的代理配置，按环境变量走".to_string()
    } else if sys.unusable() {
        "系统用 PAC / 自动发现决定路由，跑不了脚本，当前直连".to_string()
    } else {
        "已开启，但系统没有配置代理，当前直连".to_string()
    };

    NetworkView {
        use_system_proxy: on,
        proxy: detected(&sys),
        env_proxy: env,
        note,
    }
}

#[tauri::command]
pub fn get_network_settings(state: State<'_, AppState>) -> NetworkView {
    apply(&state.data_dir)
}

#[tauri::command]
pub fn save_network_settings(
    state: State<'_, AppState>,
    use_system_proxy: bool,
) -> Result<NetworkView, String> {
    settings::set_use_system_proxy(&state.data_dir, use_system_proxy)?;
    Ok(apply(&state.data_dir))
}

/// 重新读一遍系统代理。用户在 Clash 里换了节点/端口，不用重启应用。
#[tauri::command]
pub fn refresh_system_proxy(state: State<'_, AppState>) -> NetworkView {
    apply(&state.data_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只有 PAC 的系统配置也要回给界面——否则用户看到"系统没配代理"
    /// 却在自己的设置里明明配了 PAC，只会更困惑
    #[test]
    fn pac_only_config_is_still_reported() {
        let sys = SystemProxy {
            pac_url: Some("http://pac/proxy.pac".into()),
            auto_discovery: true,
            ..Default::default()
        };
        let d = detected(&sys).expect("PAC 也要显示");
        assert_eq!(d.pac_url.as_deref(), Some("http://pac/proxy.pac"));
        assert!(d.auto_discovery);
    }

    #[test]
    fn plain_empty_config_reports_nothing() {
        assert!(detected(&SystemProxy::default()).is_none());
    }

    /// 例外列表单独存在时（代理全关但例外还在）不算"配了代理"
    #[test]
    fn exceptions_alone_are_not_a_proxy() {
        let sys = SystemProxy {
            exceptions: vec!["*.local".into()],
            ..Default::default()
        };
        assert!(detected(&sys).is_none());
    }
}
