//! 光标位置查询（拾取器用）。

use std::ffi::c_void;

use macrpa_core::geom::Point;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CGPointFFI {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    /// 传 null source 时返回"当前鼠标事件"，可用于读取光标位置。
    fn CGEventCreate(source: *const c_void) -> *const c_void;
    fn CGEventGetLocation(event: *const c_void) -> CGPointFFI;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
}

/// 当前光标位置（全局屏幕坐标，单位 points）。
pub fn cursor_position() -> Point {
    unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return Point::new(0.0, 0.0);
        }
        let p = CGEventGetLocation(ev);
        CFRelease(ev);
        Point::new(p.x, p.y)
    }
}
