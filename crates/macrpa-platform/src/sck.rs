//! ScreenCaptureKit 原生截屏（macOS 14+）。
//!
//! 为什么必须换掉 `screencapture` / CGWindowList：
//! macOS 26 (Tahoe) 上 `CGWindowListCreateImage` / `CGDisplayCreateImage`
//! 存在已确认的行为变更——只截到桌面壁纸与菜单栏，应用窗口全部丢失。
//! ScreenCaptureKit 是 Apple 官方指定的替代，且和 Vision OCR 一样可以
//! 用手写的 objc_msgSend 绑定调，不引 `screencapturekit` crate（体积纪律）。
//!
//! 实现要点：
//! - SCK 全部是**异步 API**（completion handler）。这里用 `dispatch_semaphore`
//!   把它同步化——引擎的执行模型就是一个线程跑到底。
//! - completion handler 是 **ObjC block**。项目没有引 block crate，
//!   手写 block 结构体（`_NSConcreteStackBlock` + invoke + descriptor）。
//!   ⚠️ 运行时可能把栈上 block **拷贝**到回调线程，所以结果不能写在
//!   block 自身里，要写在堆上的共享 cell——所有拷贝里保存的是同一个指针。
//! - 权限：屏幕录制（TCC）。先 `CGPreflightScreenCaptureAccess`，
//!   没授权就主动请求一次，仍失败则给出"去哪授权"的明确指引。
//! - macOS 14 以下没有 `SCScreenshotManager`，调用方按类是否存在回退 CLI。

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;

use macrpa_core::error::CoreResult;
use macrpa_core::geom::Rect;
use macrpa_core::CoreError;

use super::screenshot::CaptureError;

type Id = *mut c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
    static _NSConcreteStackBlock: c_void;
}

// libdispatch 的符号都在 libSystem 里，默认链接
extern "C" {
    fn dispatch_semaphore_create(value: i64) -> Id;
    fn dispatch_semaphore_wait(sem: Id, timeout: u64) -> i64;
    fn dispatch_semaphore_signal(sem: Id) -> i64;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(alloc: Id, c_str: *const c_char, encoding: u32) -> Id;
    fn CFURLCreateWithFileSystemPath(alloc: Id, path: Id, style: i64, is_dir: i8) -> Id;
}

// 与 permission.rs 的声明保持一致（Boolean 风格 u8），避免 clashing_extern_declarations
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    // 权限判定已统一收口到 permission.rs（预检查 + 能力探测的合并判据），
    // 这里只保留"申请"这一个入口，免得两处各判一套、结论对不上。
    fn CGRequestScreenCaptureAccess() -> u8;
    fn CGImageRelease(image: Id);
}

#[link(name = "ScreenCaptureKit", kind = "framework")]
extern "C" {
    // 只为加载框架、注册 ObjC 类；全部调用走 objc_msgSend
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    fn CGImageDestinationCreateWithURL(url: Id, kind: Id, count: u64, options: Id) -> Id;
    fn CGImageDestinationAddImage(dest: Id, image: Id, properties: Id);
    fn CGImageDestinationFinalize(dest: Id) -> i8;
}

const KCFSTRINGENCODING_UTF8: u32 = 0x0800_0100;
const KCFURLPOSIXPATHSTYLE: i64 = 0;

macro_rules! send {
    ($sig:ty, $obj:expr, $sel:expr $(, $arg:expr)*) => {{
        let f: $sig = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
        f($obj, sel($sel) $(, $arg)*)
    }};
}

fn class(name: &str) -> Option<Id> {
    let c = CString::new(name).ok()?;
    let id = unsafe { objc_getClass(c.as_ptr()) };
    (!id.is_null()).then_some(id)
}

fn sel(name: &str) -> Id {
    let c = CString::new(name).unwrap_or_default();
    unsafe { sel_registerName(c.as_ptr()) }
}

fn msg_id(obj: Id, s: &str) -> Id {
    send!(extern "C" fn(Id, Id) -> Id, obj, s)
}
fn msg_id2(obj: Id, s: &str, a: Id, b: Id) -> Id {
    send!(extern "C" fn(Id, Id, Id, Id) -> Id, obj, s, a, b)
}
fn msg_f64(obj: Id, s: &str) -> f64 {
    send!(extern "C" fn(Id, Id) -> f64, obj, s)
}
fn msg_i64(obj: Id, s: &str) -> i64 {
    send!(extern "C" fn(Id, Id) -> i64, obj, s)
}
fn msg_void_f64(obj: Id, s: &str, a: f64) {
    send!(extern "C" fn(Id, Id, f64), obj, s, a)
}
fn msg_void_bool(obj: Id, s: &str, a: bool) {
    send!(extern "C" fn(Id, Id, i8), obj, s, a as i8)
}
/// `setSourceRect:` —— CGRect 按值传参（arm64 走浮点寄存器，x86_64 走栈）
fn msg_void_rect(obj: Id, s: &str, x: f64, y: f64, w: f64, h: f64) {
    send!(extern "C" fn(Id, Id, f64, f64, f64, f64), obj, s, x, y, w, h)
}

/// 读 NSString 的 UTF-8 内容。
unsafe fn ns_string(s: Id) -> String {
    let c: *const c_char = send!(extern "C" fn(Id, Id) -> *const c_char, s, "UTF8String");
    if c.is_null() {
        return String::new();
    }
    CStr::from_ptr(c).to_string_lossy().into_owned()
}

fn cf_str(s: &str) -> Id {
    let c = CString::new(s).unwrap_or_default();
    unsafe { CFStringCreateWithCString(std::ptr::null_mut(), c.as_ptr(), KCFSTRINGENCODING_UTF8) }
}

// ---------------------------------------------------------------- block ABI

/// 最小 ObjC block 结构：isa + 头 + invoke + descriptor + 尾部数据。
///
/// `cell` 指向堆上的结果槽：运行时把栈上 block 拷贝（memcpy）到回调线程时，
/// 指针原样保留，所有副本写的是同一块内存——结果因此不会丢，
/// 也不需要 descriptor 的 copy/dispose 辅助函数。
#[repr(C)]
struct SyncBlock {
    isa: Id,
    flags: u32,
    reserved: u32,
    invoke: unsafe extern "C" fn(*mut SyncBlock, Id, Id),
    desc: *const BlockDesc,
    cell: *mut ResultCell,
}

#[repr(C)]
struct BlockDesc {
    reserved: usize,
    size: usize,
}

/// 异步回调的结果槽。`a`/`b` 是 (对象, NSError)。
#[repr(C)]
struct ResultCell {
    a: Id,
    b: Id,
    sem: Id,
}

static SYNC_DESC: BlockDesc = BlockDesc {
    reserved: 0,
    size: std::mem::size_of::<SyncBlock>(),
};

/// shareableContent 回调：(SCShareableContent, NSError)
unsafe extern "C" fn on_content(block: *mut SyncBlock, content: Id, err: Id) {
    let cell = (*block).cell;
    (*cell).a = content;
    (*cell).b = err;
    dispatch_semaphore_signal((*cell).sem);
}

/// captureImage 回调：(CGImage, NSError)
unsafe extern "C" fn on_image(block: *mut SyncBlock, image: Id, err: Id) {
    let cell = (*block).cell;
    (*cell).a = image;
    (*cell).b = err;
    dispatch_semaphore_signal((*cell).sem);
}

/// 发起异步调用并等它完成。`fire` 负责"把 block 交给 msgSend"；
/// 它返回 Err（比如找不到某个类）时直接失败，不再傻等信号量。
unsafe fn call_and_wait(
    fire: impl FnOnce(*mut SyncBlock) -> Result<(), CaptureError>,
    invoke: unsafe extern "C" fn(*mut SyncBlock, Id, Id),
    wait_secs: u64,
) -> CoreResult<(Id, Id)> {
    let cell = Box::into_raw(Box::new(ResultCell {
        a: std::ptr::null_mut(),
        b: std::ptr::null_mut(),
        sem: dispatch_semaphore_create(0),
    }));
    if (*cell).sem.is_null() {
        drop(Box::from_raw(cell));
        return Err(CoreError::Other("dispatch_semaphore 创建失败".into()));
    }

    let mut block = SyncBlock {
        isa: &_NSConcreteStackBlock as *const _ as Id,
        flags: 0,
        reserved: 0,
        invoke,
        desc: &SYNC_DESC,
        cell,
    };
    if let Err(e) = fire(&mut block as *mut SyncBlock) {
        drop(Box::from_raw(cell));
        return Err(CoreError::Other(e.to_string()));
    }

    // 等回调。超时不代表没回调（可能还在排队），但流程不能被无限挂死。
    let waited = dispatch_semaphore_wait((*cell).sem, wait_secs * 1_000_000_000);
    let out = ((*cell).a, (*cell).b);
    drop(Box::from_raw(cell));

    if waited != 0 {
        return Err(CoreError::Other(format!(
            "ScreenCaptureKit {wait_secs} 秒内没有回调，截屏超时"
        )));
    }
    Ok(out)
}

// ---------------------------------------------------------------- 对外接口

/// 当前系统是否具备走原生路径的条件（macOS 14+ 的 SCScreenshotManager）。
pub fn available() -> bool {
    class("SCScreenshotManager").is_some() && class("SCStreamConfiguration").is_some()
}

/// 屏幕录制权限是否已授予（不弹窗）。
///
/// 不直接用 `CGPreflightScreenCaptureAccess`：那个 API 只认"跟当前二进制签名
/// 指纹对得上"的 TCC 记录，重新打包 / 重装之后即使系统设置里开关是亮的也会
/// 返回 false。用合并判据，避免"授权了却截不了图"。
pub fn screen_recording_authorized() -> bool {
    crate::permission::screen_recording_granted()
}

/// 原生截一张 PNG（整屏或区域，区域为全局屏幕坐标 points）。
pub fn capture_png(path: &Path, region: Option<Rect>) -> Result<(), CaptureError> {
    unsafe { capture_png_inner(path, region) }
}

unsafe fn capture_png_inner(path: &Path, region: Option<Rect>) -> Result<(), CaptureError> {
    // 屏幕录制权限是硬前提：SCK 在未授权时的行为是回调里带错误，
    // 与其让用户读 NSError，不如提前拦下来并说清楚去哪授权。
    if !crate::permission::screen_recording_granted() {
        CGRequestScreenCaptureAccess(); // 弹一次系统授权框
        // 刚申请完，缓存里的旧结论立刻作废再判
        crate::permission::screen_probe_reset();
        if !crate::permission::screen_recording_granted() {
            return Err(CaptureError::PermissionDenied);
        }
    }

    let pool = objc_autoreleasePoolPush();

    let result = capture_with_pool(path, region);

    objc_autoreleasePoolPop(pool);
    result
}

unsafe fn capture_with_pool(
    path: &Path,
    region: Option<Rect>,
) -> Result<(), CaptureError> {
    // 1) 可共享内容 → 第一个显示器
    let (content, err) = call_and_wait(
        |block| {
            let cls = class("SCShareableContent")
                .ok_or_else(|| CaptureError::Failed("找不到 SCShareableContent".into()))?;
            send!(
                extern "C" fn(Id, Id, i8, i8, *mut SyncBlock),
                cls,
                "shareableContentExcludingDesktopWindows:onScreenWindowsOnly:completionHandler:",
                0,
                1,
                block
            );
            Ok::<(), CaptureError>(())
        },
        on_content,
        10,
    )
    .map_err(|e| CaptureError::Failed(e.to_string()))?;
    if let Some(e) = ns_error(err) {
        return Err(CaptureError::Failed(format!("枚举屏幕失败：{e}")));
    }
    if content.is_null() {
        return Err(CaptureError::Failed("枚举屏幕失败：返回为空".into()));
    }

    let displays = msg_id(content, "displays");
    let display = msg_id(displays, "firstObject");
    if display.is_null() {
        return Err(CaptureError::Failed("没有找到显示器".into()));
    }

    // 2) 内容过滤器：整块显示器、不排除任何窗口
    let empty = msg_id(class("NSArray").expect("NSArray"), "array");
    let filter = msg_id2(
        class("SCContentFilter").expect("SCContentFilter"),
        "filterWithDisplay:excludingWindows:",
        display,
        empty,
    );
    if filter.is_null() {
        return Err(CaptureError::Failed("创建内容过滤器失败".into()));
    }

    // 3) 流配置：输出尺寸（像素）+ 缩放；区域截屏用 sourceRect（points，
    //    原点在显示器左上角，与 AX 全局坐标一致）
    let config = msg_id(
        msg_id(class("SCStreamConfiguration").expect("SCStreamConfiguration"), "alloc"),
        "init",
    );
    let scale = {
        let screen = msg_id(class("NSScreen").expect("NSScreen"), "mainScreen");
        let f = if screen.is_null() { 2.0 } else { msg_f64(screen, "backingScaleFactor") };
        if f < 1.0 { 2.0 } else { f }
    };
    let (w, h) = match region {
        Some(r) => {
            msg_void_rect(config, "setSourceRect:", r.origin.x, r.origin.y, r.size.width, r.size.height);
            (r.size.width, r.size.height)
        }
        None => (
            msg_i64(display, "width") as f64,
            msg_i64(display, "height") as f64,
        ),
    };
    if w <= 0.0 || h <= 0.0 {
        return Err(CaptureError::Failed("显示器尺寸异常".into()));
    }
    msg_void_f64(config, "setWidth:", w * scale);
    msg_void_f64(config, "setHeight:", h * scale);
    msg_void_f64(config, "setScaleFactor:", scale);
    msg_void_bool(config, "setShowsCursor:", false);

    // 4) SCScreenshotManager 同步等图
    let (image, err) = call_and_wait(
        |block| {
            let cls = class("SCScreenshotManager")
                .ok_or_else(|| CaptureError::Failed("找不到 SCScreenshotManager".into()))?;
            send!(
                extern "C" fn(Id, Id, Id, Id, *mut SyncBlock),
                cls,
                "captureImageWithFilter:configuration:completionHandler:",
                filter,
                config,
                block
            );
            Ok::<(), CaptureError>(())
        },
        on_image,
        10,
    )
    .map_err(|e| CaptureError::Failed(e.to_string()))?;
    if let Some(e) = ns_error(err) {
        return Err(CaptureError::Failed(format!("截屏失败：{e}")));
    }
    if image.is_null() {
        return Err(CaptureError::Failed("截屏失败：返回空图像".into()));
    }

    // 5) CGImage → PNG（ImageIO）
    let written = write_png(&image, path);
    CGImageRelease(image);
    written
}

/// NSError 的 localizedDescription（非 NSError 返回 None）。
unsafe fn ns_error(obj: Id) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let desc = msg_id(obj, "localizedDescription");
    if desc.is_null() {
        return None;
    }
    let s = ns_string(desc);
    if s.is_empty() { None } else { Some(s) }
}

unsafe fn write_png(image: &Id, path: &Path) -> Result<(), CaptureError> {
    let path_str = path.to_string_lossy().into_owned();
    let url = CFURLCreateWithFileSystemPath(
        std::ptr::null_mut(),
        cf_str(&path_str),
        KCFURLPOSIXPATHSTYLE,
        0,
    );
    if url.is_null() {
        return Err(CaptureError::Failed("创建文件 URL 失败".into()));
    }
    let dest = CGImageDestinationCreateWithURL(url, cf_str("public.png"), 1, std::ptr::null_mut());
    if dest.is_null() {
        return Err(CaptureError::Failed(format!("无法写入 {path_str}")));
    }
    CGImageDestinationAddImage(dest, *image, std::ptr::null_mut());
    let ok = CGImageDestinationFinalize(dest);
    if ok == 0 {
        return Err(CaptureError::Failed("PNG 编码失败".into()));
    }
    if !path.exists() {
        return Err(CaptureError::Failed("编码成功但文件未生成".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本机是 macOS 14+（构建目标），类必须存在——不存在说明判旧逻辑会误走 CLI。
    #[test]
    fn sck_classes_are_present() {
        assert!(available(), "SCScreenshotManager / SCStreamConfiguration 应该存在");
    }

    #[test]
    fn untrusted_environment_reports_permission_cleanly() {
        // 在没有屏幕录制权限的进程里，应该得到明确的 PermissionDenied，
        // 而不是崩溃或挂起。授权过的机器上这个测试会直接通过（截屏成功）。
        if !screen_recording_authorized() {
            let out = std::panic::catch_unwind(|| {
                capture_png(
                    std::path::Path::new("/tmp/macrpa-sck-test.png"),
                    None,
                )
            });
            match out {
                Ok(Err(CaptureError::PermissionDenied)) => {} // 预期
                Ok(Ok(())) => {}                              // 授权中途生效
                Ok(Err(e)) => panic!("应报权限错误，实际 {e}"),
                Err(_) => panic!("不该 panic"),
            }
        }
    }
}
