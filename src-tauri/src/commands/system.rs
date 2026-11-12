//! 系统类命令：权限、应用列表、元信息。

use serde::Serialize;
use tauri::State;

use macrpa_core::ports::{AppInfo, AxEngine, InstalledApp, PermissionStatus};

use crate::state::AppState;

#[tauri::command]
pub async fn android_devices() -> Result<Vec<macrpa_core::android::AndroidDevice>, String> {
    tauri::async_runtime::spawn_blocking(macrpa_core::android::list_devices)
        .await
        .map_err(|e| format!("读取 Android 设备失败：{e}"))?
        .map_err(|e| e.to_string())
}

#[derive(Debug, Serialize)]
pub struct AppMeta {
    pub version: String,
    pub data_dir: String,
    pub flows_dir: String,
    pub os_version: String,
}

#[tauri::command]
pub fn permission_status(state: State<'_, AppState>) -> PermissionStatus {
    state.ax.permission()
}

#[tauri::command]
pub fn request_permission(state: State<'_, AppState>) -> PermissionStatus {
    state.ax.request_permission()
}

/// 权限自诊断：告诉用户"这次运行的到底是哪个文件、系统那条授权为什么对不上"。
///
/// 会调 `codesign` 读签名指纹，几十毫秒量级——不要放进轮询里，只在
/// 权限页打开 / 用户点「重新检测」时调。
#[tauri::command]
pub fn permission_detail() -> macrpa_platform::permission::PermissionDetail {
    macrpa_platform::permission::diagnose()
}

/// 申请自动化（Apple Events）授权：会弹系统窗，并在 系统设置 → 自动化 里
/// 生成 MacRPA 这一行。返回申请后的状态（granted / denied / undetermined / unknown）。
#[tauri::command]
pub fn request_automation() -> String {
    macrpa_platform::permission::request_automation()
        .as_str()
        .to_string()
}

/// 重置某个权限的旧记录并重新申请。`kind`：accessibility / screen / automation
#[tauri::command]
pub fn repair_permission(kind: String) -> Result<String, String> {
    use macrpa_platform::permission::{repair, Repair};
    let what = Repair::parse(&kind).ok_or_else(|| format!("未知的权限项：{kind}"))?;
    repair(what)
}

/// 重启自己。
///
/// 屏幕录制是唯一「授权后必须重启进程才生效」的权限：TCC 的判定在进程启动时
/// 就缓存下来了，`CGPreflightScreenCaptureAccess` 在同一个进程里永远不会
/// 翻成 true。没有这个入口，用户只能是「授权 → 看到还是未授权 → 以为没成功」。
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

/// 打开系统设置的隐私面板。`pane` 取值：accessibility / screen / automation / full_disk
#[tauri::command]
pub fn open_privacy_pane(pane: String) {
    use macrpa_platform::permission::{open_privacy_pane as open, PrivacyPane};
    let p = match pane.as_str() {
        "screen" => PrivacyPane::ScreenRecording,
        "automation" => PrivacyPane::Automation,
        "full_disk" => PrivacyPane::FullDiskAccess,
        _ => PrivacyPane::Accessibility,
    };
    open(p);
}

/// 用系统默认浏览器打开网页（顶栏的「使用文档」「GitHub 仓库」）。
///
/// **只放行 http/https**：这个命令最后会 `open <url>`，如果允许 `file://`
/// 或者带 `--args` 的东西，等于给界面开了一个任意本地打开的执行入口。
/// 空白字符也挡掉——`open` 会把带空格的参数当多个目标处理。
#[tauri::command]
pub fn open_external(url: String) -> Result<(), String> {
    let u = validate_external_url(&url)?;
    let status = std::process::Command::new("open")
        .arg(u)
        .status()
        .map_err(|e| format!("调起浏览器失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("系统没能打开这个链接（open 退出码 {:?}）", status.code()))
    }
}

fn validate_external_url(url: &str) -> Result<&str, String> {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(format!("只支持 http/https 链接：{u}"));
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("链接里不能有空白字符".into());
    }
    Ok(u)
}

#[tauri::command]
pub fn list_apps(state: State<'_, AppState>) -> Result<Vec<AppInfo>, String> {
    state.ax.running_apps().map_err(|e| e.to_string())
}

/// 本机已安装的 App（扫 .app bundle，与"正在运行"无关）。
///
/// `refresh = true` 会重新扫描——用户刚装了新 App 时用。
/// 正常打开属性面板走缓存，避免每次都扫 200 个 bundle。
#[tauri::command]
pub fn list_installed_apps(
    state: State<'_, AppState>,
    refresh: Option<bool>,
) -> Vec<InstalledApp> {
    state.installed_apps(refresh.unwrap_or(false))
}

/// 当前光标位置（拾取器用：用户把鼠标移到目标上，点一下即可）。
#[tauri::command]
pub fn cursor_position() -> macrpa_core::geom::Point {
    macrpa_platform::cursor_position()
}

#[tauri::command]
pub fn app_meta(state: State<'_, AppState>) -> AppMeta {
    AppMeta {
        version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: state.data_dir.to_string_lossy().to_string(),
        flows_dir: state.ws.root().to_string_lossy().to_string(),
        os_version: os_version(),
    }
}

/// 重画菜单栏（切换界面语言时调用）。
///
/// 只有 App 菜单里那几项文字会变，菜单结构不变——所以直接整条重建最省事。
/// 语言没变时 [`crate::menubar::set_language`] 会直接返回，不做无谓重建。
#[tauri::command]
pub fn set_menu_language(app: tauri::AppHandle, lang: String) -> Result<(), String> {
    crate::menubar::set_language(&app, &lang)
}

fn os_version() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::validate_external_url;

    #[test]
    fn accepts_http_and_https() {
        assert_eq!(
            validate_external_url("https://github.com/x/y").unwrap(),
            "https://github.com/x/y"
        );
        assert!(validate_external_url("  http://example.com/a?b=1  ").is_ok());
    }

    #[test]
    fn rejects_other_schemes() {
        for bad in [
            "file:///etc/passwd",
            "x-apple.systempreferences:com.apple.preference",
            "javascript:alert(1)",
            "/Users/me/Downloads/a.html",
            "",
        ] {
            assert!(validate_external_url(bad).is_err(), "应当拒绝：{bad}");
        }
    }

    /// `open a b` 会把第二个词当成另一个打开目标
    #[test]
    fn rejects_whitespace_and_control_chars() {
        assert!(validate_external_url("https://a.com/x y").is_err());
        assert!(validate_external_url("https://a.com/\n--args").is_err());
    }
}
