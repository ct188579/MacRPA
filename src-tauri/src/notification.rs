//! 系统通知（UNUserNotificationCenter）接线。
//!
//! 为什么通知归属很重要：`osascript display notification` 发出的通知挂在
//! **「脚本编辑器」**名下，macOS 13+ 上那个 App 的通知权限默认是关的，
//! 于是 notify 节点"成功执行"却什么也弹不出来——而且 osascript 永远退出 0，
//! 引擎想报错都拿不到信号。改走应用自己的 UNUserNotificationCenter 后：
//! 通知归属 MacRPA、权限可查询可申请（通知节点属性面板负责这两件事）。
//!
//! 为什么只在打包环境启用：裸二进制（`tauri dev`、launchd 直拉）没有
//! bundle identifier，UNUserNotificationCenter 一碰就抛 NSException 把
//! 整个进程 abort 掉——就是热键闪退那一类事故。所以插件不注册、引擎端口
//! 不装，notify 节点回落 osascript。

use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use macrpa_core::engine::Notifier;

/// 当前进程是不是跑在打包出的 .app 里。
///
/// 判据就一条：可执行文件路径在 `xxx.app/Contents/MacOS/` 下。
/// 裸二进制没有 bundle id，装通知端口等于埋一颗 abort 雷。
pub fn running_in_bundle() -> bool {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().contains(".app/Contents/MacOS"))
        .unwrap_or(false)
}

/// 用应用自己的通知权限发通知。
///
/// 授权的申请 / 引导在通知节点属性面板（前端）做，这里只管发：
/// 未授权时 `show()` 返回错误，原样进运行报告——用户能看到失败原因，
/// 而不是像 osascript 那样静默吞掉。
pub fn make_notifier(handle: AppHandle) -> Notifier {
    Notifier(std::sync::Arc::new(
        move |title: &str, body: &str| {
            handle
                .notification()
                .builder()
                .title(title)
                .body(body)
                .show()
                .map_err(|e| {
                    format!(
                        "系统通知发送失败：{e}（从未授权的话，到通知节点属性面板里申请权限）"
                    )
                })
        },
    ))
}
