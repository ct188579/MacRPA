//! 截图。
//!
//! v0 使用系统自带 `screencapture` 命令行：
//! - 优点：零依赖、行为稳定、自动处理 Retina 缩放
//! - 缺点：进程启动开销约 80–150ms，且拿不到窗口级元数据
//!
//! TODO(v1): 换成 ScreenCaptureKit（`SCScreenshotManager`）。
//! **原因**：macOS 26 (Tahoe) 上 `CGWindowListCreateImage` / `CGDisplayCreateImage`
//! 存在已确认的行为变更，可能只截到桌面壁纸与菜单栏，应用窗口全部丢失。
//! ScreenCaptureKit 需要"屏幕录制"权限，且授权后必须重启 App 才生效。

use std::path::{Path, PathBuf};
use std::process::Command;

use macrpa_core::Rect;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("截图失败：{0}")]
    Failed(String),
    #[error("IO 错误：{0}")]
    Io(#[from] std::io::Error),
    #[error("截图权限未授予（屏幕录制）：打开「系统设置 → 隐私与安全性 → 屏幕录制」勾选 MacRPA，然后重启 App。若开关本来就是亮的（重装 / 重新打包后常见），先在 MacRPA 的「设置 → 权限」里点「重置屏幕录制授权」，再重新授权并重启")]
    PermissionDenied,
}

pub type Result<T> = std::result::Result<T, CaptureError>;

/// 截取整个屏幕到指定路径（PNG）。
pub fn capture_screen(path: &Path) -> Result<()> {
    run_capture(path, None, None)
}

/// 截取指定区域（全局屏幕坐标，单位 points）。
pub fn capture_region(path: &Path, region: Rect) -> Result<()> {
    run_capture(path, Some(region), None)
}

/// 截取指定窗口。
///
/// `window_id` 来自 `CGWindowID`（v1 由 AX 层提供）。
pub fn capture_window(path: &Path, window_id: u32) -> Result<()> {
    run_capture(path, None, Some(window_id))
}

fn run_capture(path: &Path, region: Option<Rect>, window_id: Option<u32>) -> Result<()> {
    // 权限硬前提：未授权时 screencapture 也会 exit 0，但图里只有壁纸。
    // 探测在 macOS 15 上可能误判成"有权限"，所以这里以 preflight 为准直接拦下，
    // 把「AI 看图找不到目标」变成明确的权限错误。
    if !super::permission::screen_recording_granted() {
        return Err(CaptureError::PermissionDenied);
    }
    // 内容级权限校验：未授权时 screencapture 也会 exit 0，但图里只有壁纸——
    // 先探测一次，把「静默的壁纸图」变成明确的权限错误。
    if super::permission::screen_capture_content_blocked() {
        return Err(CaptureError::PermissionDenied);
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut cmd = Command::new("screencapture");
    // -x: 不播放快门音
    // -o: 不包含窗口阴影
    cmd.arg("-x");
    if window_id.is_some() {
        cmd.arg("-o");
    }
    if let Some(r) = region {
        // screencapture 的 -R 使用 points，与 AX 坐标一致
        cmd.arg("-R").arg(format!(
            "{},{},{},{}",
            r.origin.x.round() as i64,
            r.origin.y.round() as i64,
            r.size.width.round() as i64,
            r.size.height.round() as i64
        ));
    }
    if let Some(id) = window_id {
        cmd.arg("-l").arg(id.to_string());
    }
    cmd.arg(path);

    let out = cmd.output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("not authorized") || stderr.contains("permission") {
            return Err(CaptureError::PermissionDenied);
        }
        return Err(CaptureError::Failed(stderr.trim().to_string()));
    }

    if !path.exists() {
        return Err(CaptureError::Failed("命令成功但文件未生成".into()));
    }
    Ok(())
}

/// 生成一个临时截图路径。
pub fn temp_capture_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "macrpa-{}.png",
        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
    ))
}

// ---------------------------------------------------------------- 引擎端口

/// 引擎用的截屏实现：macOS 26+ 走 ScreenCaptureKit 原生路径（那里 CLI 已废），
/// 26 以下回退久经考验的 `screencapture` CLI。
///
/// 不在原生失败时静默回退 CLI：macOS 26 上 CLI 只能截到壁纸，
/// 一张"看起来成功其实没内容"的截图比明确报错更坑。
pub struct NativeCapturer;

impl macrpa_core::ports::ScreenCapturer for NativeCapturer {
    fn capture(
        &self,
        path: &Path,
        region: Option<macrpa_core::Rect>,
    ) -> macrpa_core::error::CoreResult<()> {
        let result = if super::sck::available() {
            super::sck::capture_png(path, region)
        } else {
            match region {
                Some(r) => capture_region(path, r),
                None => capture_screen(path),
            }
        };
        result.map_err(|e| macrpa_core::error::CoreError::Other(e.to_string()))
    }

    fn display(&self) -> Option<macrpa_core::ports::DisplayInfo> {
        super::display::display_info()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_path_has_png_extension() {
        let p = temp_capture_path();
        assert_eq!(p.extension().unwrap(), "png");
        assert!(p.to_string_lossy().contains("macrpa-"));
    }

    #[test]
    fn region_formatting_uses_points() {
        // 仅验证格式化逻辑，不实际截图（避免 CI 无权限失败）
        let r = Rect::new(10.4, 20.6, 100.2, 50.9);
        let s = format!(
            "{},{},{},{}",
            r.origin.x.round() as i64,
            r.origin.y.round() as i64,
            r.size.width.round() as i64,
            r.size.height.round() as i64
        );
        assert_eq!(s, "10,21,100,51");
    }
}
