//! 极简 Objective-C 运行时绑定。
//!
//! 只做一件事：用 `NSWorkspace` / `NSRunningApplication` 查"谁在跑"。
//!
//! 为什么不继续用 `osascript` + System Events：那条路要**自动化权限**
//! （Apple Events 授权），没授权时直接 `A privilege violation occurred. (-10004)`，
//! 而 AppKit 的 `runningApplications` 不需要任何权限、不需要起子进程，
//! 调用开销从 ~200ms 降到微秒级。
//!
//! 这里刻意不引 `objc2` / `cocoa` crate：需要的就六个消息，
//! 自己写 60 行比多背一棵依赖树划算（本项目的硬指标之一是体积）。

#![allow(non_upper_case_globals)]

use std::ffi::{c_char, c_void, CStr, CString};

use macrpa_core::ports::AppInfo;

type Id = *mut c_void;

#[link(name = "objc")]
#[link(name = "AppKit", kind = "framework")]
#[link(name = "Foundation", kind = "framework")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

fn class(name: &str) -> Option<Id> {
    let c = CString::new(name).ok()?;
    let id = unsafe { objc_getClass(c.as_ptr()) };
    (!id.is_null()).then_some(id)
}

fn selector(name: &str) -> Id {
    let c = CString::new(name).unwrap_or_default();
    unsafe { sel_registerName(c.as_ptr()) }
}

/// objc_msgSend 是"可变签名"的：调用方必须自己保证参数与返回值类型匹配。
/// 下面每个 helper 就是一个固定签名，用错了会崩，所以只允许经由它们调用。
macro_rules! send {
    ($sig:ty, $obj:expr, $sel:expr $(, $arg:expr)*) => {{
        let f: $sig = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        f($obj, selector($sel) $(, $arg)*)
    }};
}

fn msg_id(obj: Id, sel: &str) -> Id {
    send!(extern "C" fn(Id, Id) -> Id, obj, sel)
}

fn msg_id1(obj: Id, sel: &str, arg: Id) -> Id {
    send!(extern "C" fn(Id, Id, Id) -> Id, obj, sel, arg)
}

fn msg_idx(obj: Id, sel: &str, arg: u64) -> Id {
    send!(extern "C" fn(Id, Id, u64) -> Id, obj, sel, arg)
}

fn msg_i64(obj: Id, sel: &str) -> i64 {
    send!(extern "C" fn(Id, Id) -> i64, obj, sel)
}

fn msg_i32(obj: Id, sel: &str) -> i32 {
    send!(extern "C" fn(Id, Id) -> i32, obj, sel)
}

fn msg_bool(obj: Id, sel: &str) -> bool {
    let v: i8 = send!(extern "C" fn(Id, Id) -> i8, obj, sel);
    v != 0
}

/// CGFloat 在 64 位上是 f64，返回值走浮点寄存器。
fn msg_f64(obj: Id, sel: &str) -> f64 {
    send!(extern "C" fn(Id, Id) -> f64, obj, sel)
}

/// 先发一次取 NSString* 的消息，再读它的 UTF-8 内容。
///
/// 两步都不能省：`localizedName` 返回的是对象指针，直接当 `char*` 读
/// 会立刻段错误（踩过）。
fn msg_string(obj: Id, sel: &str) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let ns = msg_id(obj, sel);
    if ns.is_null() {
        return None;
    }
    let ptr: *const c_char = send!(extern "C" fn(Id, Id) -> *const c_char, ns, "UTF8String");
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok().map(|s| s.to_string())
}

fn nsstring(s: &str) -> Option<Id> {
    let cls = class("NSString")?;
    let c = CString::new(s).ok()?;
    let id: Id = send!(
        extern "C" fn(Id, Id, *const c_char) -> Id,
        cls,
        "stringWithUTF8String:",
        c.as_ptr()
    );
    (!id.is_null()).then_some(id)
}

/// 主屏的 backing scale factor（像素 / 点）。1.0 = 非 Retina，2.0 = Retina。
///
/// **不能用 `CGDisplayPixelsWide / CGDisplayBounds.width`**：在「更多空间」
/// 这类缩放分辨率下两者是相等的（本机实测 1800 / 1800），但 `screencapture`
/// 出来的 PNG 是 3600 宽——除出来 1.0，会让 vision 的坐标偏一倍。
/// AppKit 的 `backingScaleFactor` 才是「一个点几个像素」的定义，直接是 2.0。
pub fn backing_scale() -> f64 {
    let Some(cls) = class("NSScreen") else {
        return 1.0;
    };
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let screen = msg_id(cls, "mainScreen");
        let s = if screen.is_null() {
            1.0
        } else {
            msg_f64(screen, "backingScaleFactor")
        };
        objc_autoreleasePoolPop(pool);
        if s > 0.0 {
            s
        } else {
            1.0
        }
    }
}

/// 正在运行的 GUI 应用。
///
/// 只取 `activationPolicy == 0`（regular，有 Dock 图标）的，
/// 过滤掉菜单栏小工具和后台进程 —— 等价于旧实现里的 `background only is false`。
///
/// 返回 `None` 表示 AppKit 不可用（理论上不会发生），调用方可以退回 osascript。
pub fn running_apps() -> Option<Vec<AppInfo>> {
    let workspace_cls = class("NSWorkspace")?;

    unsafe {
        let pool = objc_autoreleasePoolPush();

        let ws = msg_id(workspace_cls, "sharedWorkspace");
        if ws.is_null() {
            objc_autoreleasePoolPop(pool);
            return None;
        }

        let array = msg_id(ws, "runningApplications");
        let count = if array.is_null() { 0 } else { msg_i64(array, "count") };

        let mut out = Vec::with_capacity(count.max(0) as usize);
        for i in 0..count.max(0) {
            let app = msg_idx(array, "objectAtIndex:", i as u64);
            if app.is_null() {
                continue;
            }
            // NSApplicationActivationPolicyRegular = 0
            if msg_i64(app, "activationPolicy") != 0 {
                continue;
            }
            let pid = msg_i32(app, "processIdentifier");
            if pid <= 0 {
                continue;
            }
            let bundle_id = msg_string(app, "bundleIdentifier");
            let name = msg_string(app, "localizedName")
                .or_else(|| bundle_id.clone())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            out.push(AppInfo {
                pid,
                name,
                bundle_id,
                is_frontmost: msg_bool(app, "isActive"),
            });
        }

        objc_autoreleasePoolPop(pool);

        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Some(out)
    }
}

/// 按 bundle id 查进程。App 没开返回 `None`。
pub fn pid_of_bundle(bundle_id: &str) -> Option<i32> {
    if bundle_id.is_empty() {
        return None;
    }
    let cls = class("NSRunningApplication")?;
    let needle = nsstring(bundle_id)?;

    unsafe {
        let pool = objc_autoreleasePoolPush();
        let array = msg_id1(cls, "runningApplicationsWithBundleIdentifier:", needle);
        let pid = if array.is_null() || msg_i64(array, "count") == 0 {
            None
        } else {
            let app = msg_idx(array, "objectAtIndex:", 0);
            let pid = msg_i32(app, "processIdentifier");
            (pid > 0).then_some(pid)
        };
        objc_autoreleasePoolPop(pool);
        pid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_and_selector_resolve() {
        // AppKit 已经链接进来了，这几个类一定存在
        assert!(class("NSWorkspace").is_some());
        assert!(class("NSString").is_some());
        assert!(class("不存在的类").is_none());
    }

    /// 真机冒烟：`cargo test -p macrpa-platform -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn smoke_running_apps() {
        let apps = running_apps().expect("AppKit 应当可用");
        println!("运行中的 GUI 应用 {} 个", apps.len());
        for a in apps.iter().take(8) {
            println!("  {} ({}) pid={} front={}", a.name, a.bundle_id.as_deref().unwrap_or("-"), a.pid, a.is_frontmost);
        }
        assert!(!apps.is_empty(), "至少应该有一个前台应用");
        // Finder 永远在跑
        assert!(pid_of_bundle("com.apple.finder").is_some());
        assert!(pid_of_bundle("com.example.not-running").is_none());
    }
}
