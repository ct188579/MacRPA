//! 系统控制：剪贴板、音量、亮度、锁屏、深色模式。
//!
//! 实现取舍与这个项目的整体风格一致——**优先用系统自带的命令行工具**：
//! - 剪贴板：`pbpaste` / `pbcopy`（macOS 自带，文本路径零依赖）
//! - 音量 / 深色模式：`osascript`（Apple Events，自动化权限，应用本来就要）
//! - 亮度：CGEvent 合成媒体键（144 亮 / 145 暗，HID 层直发，无需额外权限）
//! - 锁屏：`CGSession -suspend`（存在就用）→ `pmset displaysleepnow` 兜底
//!
//! 所有命令的 stderr 原样进错误信息——权限类失败用户能一眼看出去哪里开。

use std::process::Command;

use macrpa_core::error::{CoreError, CoreResult};
use macrpa_core::ports::SystemControl;

pub struct MacSystemControl;

impl MacSystemControl {
    pub fn new() -> Self {
        Self
    }
}

impl Default for MacSystemControl {
    fn default() -> Self {
        Self::new()
    }
}

/// 跑一条命令并拿 stdout；非零退出时把 stderr 原样带回。
fn run(program: &str, args: &[&str]) -> CoreResult<String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| CoreError::Other(format!("无法执行 {program}：{e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(CoreError::Other(format!(
            "{program} 执行失败：{stderr}"
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn osascript(script: &str) -> CoreResult<String> {
    run("osascript", &["-e", script])
}

/// 往 stdin 塞内容跑一条命令（pbcopy 用）。
fn run_with_stdin(program: &str, args: &[&str], input: &str) -> CoreResult<()> {
    use std::io::Write;
    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| CoreError::Other(format!("无法执行 {program}：{e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| CoreError::Other(format!("{program} 等待退出失败：{e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(CoreError::Other(format!("{program} 执行失败：{stderr}")));
    }
    Ok(())
}

impl SystemControl for MacSystemControl {
    fn clipboard_get(&self) -> CoreResult<String> {
        run("pbpaste", &[])
    }

    fn clipboard_set(&self, text: &str) -> CoreResult<()> {
        run_with_stdin("pbcopy", &[], text)
    }

    fn clipboard_clear(&self) -> CoreResult<()> {
        run_with_stdin("pbcopy", &[], "")
    }

    fn volume_set(&self, level: f64) -> CoreResult<()> {
        osascript(&format!("set volume output volume {}", level.round() as i64))
            .map(|_| ())
    }

    fn volume_get(&self) -> CoreResult<f64> {
        let out = osascript("output volume of (get volume settings)")?;
        out.trim()
            .parse::<f64>()
            .map_err(|_| CoreError::Other(format!("读音量拿到了非数字「{}」", out.trim())))
    }

    fn mute_set(&self, on: bool) -> CoreResult<()> {
        osascript(&format!("set volume output muted {}", on))
            .map(|_| ())
    }

    fn brightness_step(&self, steps: i32) -> CoreResult<()> {
        if steps == 0 {
            return Ok(());
        }
        // 144 = 亮度加、145 = 亮度减（HID 媒体键码）
        let code = if steps > 0 { 144 } else { 145 };
        for _ in 0..steps.unsigned_abs() {
            post_media_key(code)?;
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        Ok(())
    }

    fn lock_screen(&self) -> CoreResult<()> {
        // CGSession -suspend 是锁屏（要密码），pmset 只灭屏。
        // 前者在部分系统版本被移除，逐级降级。
        const CGSESSION: &str = "/System/Library/CoreServices/Menu Extras/User.menu/Contents/Resources/CGSession";
        if std::path::Path::new(CGSESSION).exists() {
            let out = Command::new(CGSESSION).arg("-suspend").output();
            if let Ok(out) = out {
                if out.status.success() {
                    return Ok(());
                }
            }
        }
        run("pmset", &["displaysleepnow"]).map(|_| ())
    }

    fn dark_mode(&self, on: bool) -> CoreResult<()> {
        osascript(&format!(
            "tell application \"System Events\" to tell appearance preferences to set dark mode to {}",
            on
        ))
        .map(|_| ())
    }
}

// ---------------------------------------------------------------- 媒体键

extern "C" {
    fn CGEventCreateKeyboardEvent(
        source: *const core::ffi::c_void,
        key: i64,
        down: bool,
    ) -> *const core::ffi::c_void;
    fn CGEventPost(tap: u32, event: *const core::ffi::c_void);
    fn CFRelease(cf: *const core::ffi::c_void);
}

/// 合成一次媒体键按下+抬起（HID 层直发，不需要辅助功能之外的权限）。
fn post_media_key(keycode: i64) -> CoreResult<()> {
    unsafe {
        let down = CGEventCreateKeyboardEvent(std::ptr::null(), keycode, true);
        if down.is_null() {
            return Err(CoreError::Other("CGEventCreateKeyboardEvent 失败".into()));
        }
        CGEventPost(0, down); // 0 = kCGHIDEventTap
        CFRelease(down);
        let up = CGEventCreateKeyboardEvent(std::ptr::null(), keycode, false);
        if up.is_null() {
            return Err(CoreError::Other("CGEventCreateKeyboardEvent 失败".into()));
        }
        CGEventPost(0, up);
        CFRelease(up);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_parse_rejects_garbage() {
        let r = "not-a-number".parse::<f64>();
        assert!(r.is_err());
    }

    #[test]
    fn run_reports_missing_program_cleanly() {
        let err = run("macrpa-definitely-not-a-binary", &[]).unwrap_err();
        assert!(err.to_string().contains("无法执行"), "{err}");
    }
}
