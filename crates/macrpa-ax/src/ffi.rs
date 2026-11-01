//! 对 ApplicationServices / CoreFoundation / CoreGraphics 的裸 FFI 声明。
//!
//! **为什么不用现成 crate**：
//! - `axuielement` 在 crates.io 上仅 6,083 次下载、版本 0.10.0，属于极早期库；
//! - `apple-vision` 仅 713 次下载；
//! AX 是全系统地基，不能押注单一未成熟依赖。直接绑定系统框架，行为完全可控，
//! 也便于后续只替换 `native.rs` 而不动上层。
//!
//! **线程安全说明**：`AXUIElementRef` 未实现 Send/Sync。
//! 在 async 运行时里跨 await 持有必须手写 wrapper（见 `native.rs` 的 `RawElement`）。
//! 这是 Rust + AX 组合的已知坑。

#![allow(non_upper_case_globals, non_snake_case, dead_code)]

use std::ffi::c_void;

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFAllocatorRef = *const c_void;
pub type AXUIElementRef = *const c_void;
pub type CGEventRef = *const c_void;
pub type CGEventSourceRef = *const c_void;
pub type CFMachPortRef = *const c_void;
pub type CFRunLoopRef = *const c_void;
pub type CFRunLoopSourceRef = *const c_void;

pub type AXError = i32;

pub const kAXErrorSuccess: AXError = 0;
pub const kAXErrorFailure: AXError = -25200;
pub const kAXErrorAPIDisabled: AXError = -25211;
pub const kAXErrorCannotComplete: AXError = -25204;
pub const kAXErrorNotImplemented: AXError = -25208;
pub const kAXErrorInvalidUIElement: AXError = -25202;

/// AXValue 的类型标识（AXValue.h）
pub const kAXValueTypeCGPoint: u32 = 1;
pub const kAXValueTypeCGSize: u32 = 2;

/// CFStringEncoding
pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;
/// CFNumberType
pub const kCFNumberSInt64Type: i64 = 4;

/// CGEventType
pub const kCGEventMouseMoved: u32 = 5;
pub const kCGEventLeftMouseDown: u32 = 1;
pub const kCGEventLeftMouseUp: u32 = 2;
pub const kCGEventRightMouseDown: u32 = 3;
pub const kCGEventRightMouseUp: u32 = 4;
/// 按住左键移动。拖拽必须用它，用 `MouseMoved` 系统会当成"光标自己跑过去了"，
/// 目标应用根本收不到 drag 语义。
pub const kCGEventLeftMouseDragged: u32 = 6;
pub const kCGEventKeyDown: u32 = 10;
/// 按键抬起。热键服务靠它重新武装（autorepeat 去重），录制器忽略它。
pub const kCGEventKeyUp: u32 = 11;
pub const kCGEventFlagsChanged: u32 = 12;
pub const kCGEventScrollWheel: u32 = 22;
pub const kCGEventOtherMouseDown: u32 = 25;

/// tap 被系统禁用时回调收到的伪类型（`CGEventTapCreate` 文档）
pub const kCGEventTapDisabledByTimeout: u32 = 0xFFFF_FFFE;
pub const kCGEventTapDisabledByUserInput: u32 = 0xFFFF_FFFF;
/// 中键（滚轮键）按下 / 抬起
pub const kCGEventOtherMouseUp: u32 = 26;
pub const kCGMouseButtonCenter: u32 = 2;

/// CGEventTapLocation / Placement / Options
pub const kCGHeadInsertEventTap: u32 = 0;
/// 只旁听，不吞事件 —— 用户的操作必须照常生效，否则录制器会变成"按键黑洞"。
pub const kCGEventTapOptionListenOnly: u32 = 1;

/// CGEventField
pub const kCGMouseEventClickState: u32 = 1;
pub const kCGKeyboardEventKeycode: u32 = 9;
pub const kCGScrollWheelEventDeltaAxis1: u32 = 11;
pub const kCGScrollWheelEventPointDeltaAxis1: u32 = 96;
/// 事件由哪个进程产生 —— 用来过滤掉我们自己合成的事件，避免自我循环录制
pub const kCGEventSourceUnixProcessID: u32 = 41;

/// CGEventFlags
pub const kCGEventFlagMaskShift: u64 = 0x0002_0000;
pub const kCGEventFlagMaskControl: u64 = 0x0004_0000;
pub const kCGEventFlagMaskAlternate: u64 = 0x0008_0000;
pub const kCGEventFlagMaskCommand: u64 = 0x0010_0000;

/// 虚拟键码（`Carbon/HIToolbox/Events.h`）—— 录制器只需要记住要用的这些
pub const kVK_Return: u16 = 36;
pub const kVK_Tab: u16 = 48;
pub const kVK_Space: u16 = 49;
pub const kVK_Delete: u16 = 51;
pub const kVK_Escape: u16 = 53;
pub const kVK_ForwardDelete: u16 = 117;
pub const kVK_LeftArrow: u16 = 123;
pub const kVK_RightArrow: u16 = 124;
pub const kVK_DownArrow: u16 = 125;
pub const kVK_UpArrow: u16 = 126;

/// CGMouseButton
pub const kCGMouseButtonLeft: u32 = 0;
pub const kCGMouseButtonRight: u32 = 1;

/// CGEventTapLocation
pub const kCGHIDEventTap: u32 = 0;

/// CGEventSourceStateID
pub const kCGEventSourceStateHIDSystemState: u32 = 1;

/// CGScrollEventUnit
pub const kCGScrollEventUnitLine: u32 = 1;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPointFFI {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSizeFFI {
    pub width: f64,
    pub height: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
    pub fn CFGetTypeID(cf: CFTypeRef) -> usize;

    pub fn CFStringGetTypeID() -> usize;
    pub fn CFNumberGetTypeID() -> usize;
    pub fn CFBooleanGetTypeID() -> usize;
    pub fn CFArrayGetTypeID() -> usize;

    pub fn CFArrayGetCount(array: CFArrayRef) -> isize;
    pub fn CFArrayGetValueAtIndex(array: CFArrayRef, idx: isize) -> CFTypeRef;

    pub fn CFBooleanGetValue(b: CFTypeRef) -> u8;
    pub fn CFNumberGetValue(num: CFTypeRef, the_type: i64, value_ptr: *mut c_void) -> u8;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external: u8,
    ) -> CFStringRef;

    pub fn CFStringGetCString(
        s: CFStringRef,
        buffer: *mut u8,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    pub fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    pub fn CFStringGetLength(s: CFStringRef) -> isize;

    /// CFBoolean 常量。符号本身存的是指针，读取需要在 unsafe 块内。
    pub static kCFBooleanTrue: CFTypeRef;
    pub static kCFBooleanFalse: CFTypeRef;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    pub fn AXIsProcessTrusted() -> u8;

    pub fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;

    pub fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;

    pub fn AXUIElementCopyActionNames(element: AXUIElementRef, names: *mut CFArrayRef) -> AXError;

    pub fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;

    pub fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;

    pub fn AXUIElementCopyElementAtPosition(
        application: AXUIElementRef,
        x: f32,
        y: f32,
        element: *mut AXUIElementRef,
    ) -> AXError;

    pub fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut i32) -> AXError;

    /// 设置单次 AX 调用的超时（秒）。目标应用卡死时避免调用方一起挂住。
    pub fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, timeout: f32) -> AXError;

    pub fn AXValueGetValue(value: CFTypeRef, the_type: u32, value_ptr: *mut c_void) -> u8;

    /// 把 CGPoint / CGSize / CGRect 包成 AXValue，用于设置 `AXPosition` / `AXSize`。
    /// 返回 +1 引用，调用方负责 CFRelease。
    pub fn AXValueCreate(the_type: u32, value_ptr: *const c_void) -> CFTypeRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventSourceCreate(state_id: u32) -> CGEventSourceRef;

    pub fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: u32,
        mouse_cursor_position: CGPointFFI,
        mouse_button: u32,
    ) -> CGEventRef;

    pub fn CGEventCreateScrollWheelEvent(
        source: CGEventSourceRef,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        ...
    ) -> CGEventRef;

    /// `key_down`: true=按下，false=抬起。修饰键要靠 `CGEventSetFlags` 单独设。
    pub fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: u16,
        key_down: bool,
    ) -> CGEventRef;

    pub fn CGEventSetFlags(event: CGEventRef, flags: u64);

    pub fn CGEventPost(tap: u32, event: CGEventRef);
}

// ---------------------------------------------------------------- 事件监听

/// `CGEventTapCallBack`。返回 `event` 表示放行；返回 null 表示吞掉。
/// listen-only 模式下返回值被忽略，但签名必须一致。
pub type CGEventTapCallBack = extern "C" fn(
    proxy: *mut c_void,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;

    pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    pub fn CGEventGetLocation(event: CGEventRef) -> CGPointFFI;
    pub fn CGEventGetFlags(event: CGEventRef) -> u64;
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;

    /// 读出事件携带的 Unicode 文本（已是组合后的字符，Shift 等修饰键已生效）。
    pub fn CGEventKeyboardGetUnicodeString(
        event: CGEventRef,
        max_len: usize,
        actual_len: *mut usize,
        buf: *mut u16,
    );
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub fn CFMachPortCreateRunLoopSource(
        alloc: CFAllocatorRef,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    pub fn CFMachPortInvalidate(port: CFMachPortRef);
    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRun();
    pub fn CFRunLoopStop(rl: CFRunLoopRef);

    pub static kCFRunLoopCommonModes: CFStringRef;
}

// ---------------------------------------------------------------- 转换辅助

/// 由 Rust &str 构造 CFString（调用方负责 CFRelease）。
///
/// # Safety
/// 无特殊前置条件；返回值非空时由调用方释放。
pub unsafe fn cfstring_new(s: &str) -> CFStringRef {
    CFStringCreateWithBytes(
        std::ptr::null(),
        s.as_ptr(),
        s.len() as isize,
        kCFStringEncodingUTF8,
        0,
    )
}

/// 把 CFStringRef 读成 Rust String。
///
/// # Safety
/// `s` 必须是有效的 CFStringRef。
pub unsafe fn cfstring_to_string(s: CFStringRef) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let len = CFStringGetLength(s);
    let max = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    if max <= 1 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; max as usize];
    let ok = CFStringGetCString(s, buf.as_mut_ptr(), max, kCFStringEncodingUTF8);
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8(buf[..end].to_vec()).ok()
}

/// 读取 CFNumber 的 i64 值。
///
/// # Safety
/// `num` 必须是有效的 CFNumberRef。
pub unsafe fn cfnumber_to_i64(num: CFTypeRef) -> Option<i64> {
    let mut out: i64 = 0;
    let ok = CFNumberGetValue(num, kCFNumberSInt64Type, &mut out as *mut i64 as *mut c_void);
    if ok == 0 {
        None
    } else {
        Some(out)
    }
}

/// 判断 CFType 的实际类型（用 TypeID 比较，比 downcast 更省事）。
///
/// # Safety
/// `v` 必须是有效 CFTypeRef。
pub unsafe fn type_id_of(v: CFTypeRef) -> usize {
    CFGetTypeID(v)
}

pub unsafe fn is_string(v: CFTypeRef) -> bool {
    type_id_of(v) == CFStringGetTypeID()
}

pub unsafe fn is_number(v: CFTypeRef) -> bool {
    type_id_of(v) == CFNumberGetTypeID()
}

pub unsafe fn is_boolean(v: CFTypeRef) -> bool {
    type_id_of(v) == CFBooleanGetTypeID()
}

pub unsafe fn is_array(v: CFTypeRef) -> bool {
    type_id_of(v) == CFArrayGetTypeID()
}

/// AXError → 可读说明。
pub fn ax_error_desc(code: AXError) -> &'static str {
    match code {
        kAXErrorSuccess => "成功",
        kAXErrorAPIDisabled => "辅助功能权限未授予（kAXErrorAPIDisabled）",
        kAXErrorInvalidUIElement => "元素已失效（kAXErrorInvalidUIElement）",
        kAXErrorCannotComplete => "目标应用未响应（kAXErrorCannotComplete）",
        kAXErrorNotImplemented => "目标不支持该操作（kAXErrorNotImplemented）",
        kAXErrorFailure => "AX 调用失败（kAXErrorFailure）",
        _ => "未知 AX 错误",
    }
}
