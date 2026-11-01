//! macOS 平台能力适配层。
//!
//! 与 `macrpa-ax` 的分工：
//! - `macrpa-ax` 负责 **UI 元素级** 的读写与事件合成
//! - `macrpa-platform` 负责 **系统级** 能力：调度、截图、应用枚举、权限检测
//!
//! 所有 v0 中用命令行工具（`screencapture` / `osascript` / `launchctl`）实现的路径，
//! 都标注了 v1 的原生 API 替换计划。

pub mod apps;
mod objc;
pub mod browser;
pub mod display;
pub mod ocr;
pub mod permission;
pub mod pointer;
pub mod proxy;
pub mod sck;
pub mod scheduler;
pub mod screenshot;
pub mod session;
pub mod system;

pub use apps::{
    installed_apps, launch_app, launch_app_and_wait, pid_of_bundle, running_apps,
};
pub use browser::{WsBrowserDriver, WsCdp};
pub use display::{display_info, main_display_pixels, main_display_points, main_display_scale};
pub use ocr::NativeOcr;
pub use permission::{open_privacy_pane, permission_status, request_screen_capture};
pub use pointer::cursor_position;
pub use proxy::{parse_scutil_proxy, system_proxy, SystemProxy};
pub use scheduler::{CronSpec, LaunchdJob, ScheduleKind};
pub use screenshot::{capture_screen, NativeCapturer};
pub use session::screen_locked;
pub use system::MacSystemControl;
