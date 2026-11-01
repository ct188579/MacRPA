//! 主显示器尺寸。
//!
//! **为什么不用 AppleScript 问 Finder**：`tell app "Finder" to get bounds of window
//! of desktop` 要先拿到「自动化」权限，没授权就返回 0——而「屏幕多大」是
//! 每个截图节点都要用的基础数据，为一个尺寸去要一条敏感权限不划算。
//!
//! CoreGraphics 的 `CGDisplayBounds` / `CGDisplayPixelsWide` **不需要任何权限**，
//! 而且是进程内调用（微秒级，不 fork）。两者一起给的就是 Retina 换算需要的
//! 全部信息：`scale = 像素宽 / 点宽`。

use std::ffi::c_void;

/// `CGRect` / `CGPoint` / `CGSize` 都是纯 f64 结构体，直接按 C ABI 摆出来即可。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn CGDisplayPixelsHigh(display: u32) -> usize;
}

/// 主显示器的**点**尺寸（= 逻辑分辨率，菜单栏/Dock 用的那套坐标）。
///
/// 取不到（无显示器、远程会话）返回 `None`，调用方自己决定兜底值。
pub fn main_display_points() -> Option<(f64, f64)> {
    let r = unsafe { CGDisplayBounds(CGMainDisplayID()) };
    let (w, h) = (r.size.width, r.size.height);
    // 全 0 说明没拿到真实值（多屏镜像/无头会话），当成失败而不是返回 0×0
    if w <= 0.0 || h <= 0.0 {
        None
    } else {
        Some((w, h))
    }
}

/// 主显示器的**像素**尺寸（Retina 屏上是点数的 2 倍）。
pub fn main_display_pixels() -> Option<(u32, u32)> {
    let id = unsafe { CGMainDisplayID() };
    let (w, h) = unsafe { (CGDisplayPixelsWide(id), CGDisplayPixelsHigh(id)) };
    if w == 0 || h == 0 {
        None
    } else {
        Some((w as u32, h as u32))
    }
}

/// Retina 缩放比（像素 / 点）。1.0 = 非 Retina，2.0 = 常见 Retina。
///
/// 走 AppKit 的 `backingScaleFactor`，不是 `CGDisplayPixelsWide / CGDisplayBounds`——
/// 后者在缩放分辨率下会算出 1.0（见 `objc::backing_scale` 的注释）。
pub fn main_display_scale() -> f64 {
    crate::objc::backing_scale()
}

/// 一次拿全：引擎 / 系统信息节点要的就是这三项。
pub fn display_info() -> Option<macrpa_core::ports::DisplayInfo> {
    let (width, height) = main_display_points()?;
    let info = macrpa_core::ports::DisplayInfo {
        width,
        height,
        scale: main_display_scale(),
    };
    info.is_sane().then_some(info)
}

/// 让 `c_void` 导入不被优化掉（FFI 签名里暂时用不到，但保留导入便于后续扩展）。
#[allow(dead_code)]
type Ptr = *const c_void;

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机断言：本机一定有个主显示器，且点数/像素数都是正数。
    /// 这条测试的价值在于**守住 FFI 的 ABI 摆法**——`CGRect` 结构体一旦
    /// 字段顺序或对齐写错，拿到的是随机数，不会 panic。
    #[test]
    fn main_display_is_readable_on_this_machine() {
        let (w, h) = main_display_points().expect("本机应能读到主显示器");
        assert!(w > 100.0 && h > 100.0, "{w}×{h}");
        let (pw, ph) = main_display_pixels().expect("本机应能读到主显示器像素");
        assert!(pw as f64 >= w && ph as f64 >= h, "像素 {pw}×{ph} 应不小于点 {w}×{h}");
    }

    #[test]
    fn scale_is_sane() {
        let s = main_display_scale();
        assert!((1.0..=4.0).contains(&s), "缩放比 {s} 不合理");
    }
}
