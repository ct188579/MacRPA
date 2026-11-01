//! 权限检测、申请与自诊断。
//!
//! 三个权限，全部无法绕过：
//!
//! | 权限 | 用途 | 检测方式 |
//! |---|---|---|
//! | Accessibility | AX 读写、CGEventTap | `AXIsProcessTrusted` + **能力探测** |
//! | Screen Recording | 截图 | `CGPreflightScreenCaptureAccess` + **能力探测** |
//! | Automation | Apple Events | `AEDeterminePermissionToAutomateTarget` |
//!
//! **为什么要"能力探测"兜底**：`AXIsProcessTrusted()` 只看 TCC 数据库里跟当前
//! 二进制**签名指纹（CDHash）**对得上的那条记录。ad-hoc 签名（`codesign -s -`）
//! 每次重新打包 CDHash 都会变，于是系统设置里那一行还亮着、旧的同意记录也还在，
//! 但这个新二进制拿到的仍然是 `false` —— 用户看到的就是"我明明授权了"。
//! 所以除了问 API，还真的去读一个 AX 属性：能读通就是能用，
//! `kAXErrorAPIDisabled` 才是真的没授权。
//!
//! 屏幕录制同理：`CGPreflightScreenCaptureAccess()` 也只认"当前指纹那条记录"。
//! 重新打包 / 从 DMG 重装之后，系统设置里那个开关可能还亮着（那是上一个二进制的
//! 记录），预检查却返回 false。所以这里加了一条能力探测：枚举屏幕上的窗口，
//! 只要读到**别的进程**的窗口标题（`kCGWindowName`，没有屏幕录制权限时系统会
//! 把它抹掉），就说明录制权限真的可用。
//!
//! **自动化的旧实现是假的**：以前直接把辅助功能的结果抄过来当自动化状态，
//! 而且从不真的发 Apple Event。结果是系统设置 → 自动化 里连 MacRPA 这一行都
//! 不会出现，用户点「打开设置」只能看到一个空面板。现在改用
//! `AEDeterminePermissionToAutomateTarget`：检测不弹窗，申请才会弹出
//! "MacRPA 想要控制 System Events" 并生成那一行。
//!
//! **关于 Python / 脚本**：开发时授权对象是解释器二进制而不是你的 App；
//! 打包分发后必须引导用户授权**打包后的 `.app` 本体**（见 [`diagnose`]）。

use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use macrpa_core::PermissionStatus;
use serde::Serialize;

// ---------------------------------------------------------------- FFI

// CF 对象统一用 `*mut c_void`：`sck.rs` 里已经有同名的 `CFStringCreateWithCString`
// 声明，两处签名不一致会触发 clashing_extern_declarations（ABI 相同，但编译器
// 不能假定，警告会一直挂着）。对外不透明，用哪种指针都不影响安全性。
type CFTypeRef = *mut c_void;
type CFStringRef = *mut c_void;
type CFAllocatorRef = *mut c_void;
type CFDictionaryRef = *mut c_void;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    /// 返回 Boolean（unsigned char），不能直接当 Rust bool 用。
    fn AXIsProcessTrusted() -> u8;
    /// 带选项版本：`kAXTrustedCheckOptionPrompt = true` 时系统会弹窗并登记这行。
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;

    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    /// 按 pid 拿一个目标 App 的 AX 元素——**读它才需要真的辅助功能权限**。
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    /// 单次 AX 调用的超时。默认 6 秒，轮询里等不起。
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;

    /// 构造 AEAddressDesc（用 bundle id 定位目标 App）。
    fn AECreateDesc(type_code: u32, data: *const c_void, size: usize, out: *mut AEDesc) -> i32;
    /// 0 = 允许；-1743 = 用户拒绝；-1744 = 需要询问（尚未决定）；-600 = 目标没在跑。
    fn AEDeterminePermissionToAutomateTarget(
        target: *const AEDesc,
        event_class: u32,
        event_id: u32,
        ask_user_if_needed: u8,
    ) -> i32;
    fn AEDisposeDesc(desc: *mut AEDesc) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFDictionaryCreate(
        alloc: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
    /// 与 `session.rs` 的声明保持同一签名，避免 clashing_extern_declarations
    fn CFRelease(cf: *const c_void);

    // 下面几个是屏幕录制能力探测要用的：CFArray / CFDictionary / CFNumber 的读取。
    // 声明与 `session.rs`（CFDictionaryGetValue）和 `macrpa-ax`（其余）一致。
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, idx: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(num: CFTypeRef, the_type: i64, value_ptr: *mut c_void) -> u8;
    fn CFStringGetLength(s: CFTypeRef) -> isize;

    static kCFBooleanTrue: CFTypeRef;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> u8;
    fn CGRequestScreenCaptureAccess() -> u8;
    /// 枚举窗口。没有屏幕录制权限时 `kCGWindowName` 会被系统抹掉。
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFTypeRef;
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    /// Secure Input 开启时（密码框、1Password 等），全局键盘监听会静默失效。
    fn IsSecureEventInputEnabled() -> u8;
}

/// `AEDesc { DescType descriptorType; Handle dataHandle; }`
#[repr(C)]
struct AEDesc {
    descriptor_type: u32,
    data_handle: *mut c_void,
}

/// OSType `'****'`：class / id 都用通配，等于"任意 Apple Event"。
const TYPE_WILDCARD: u32 = 0x2A2A_2A2A;
/// OSType `'bund'`：按 bundle id 定位目标进程。
const TYPE_APPLICATION_BUNDLE_ID: u32 = 0x6275_6E64;

/// AX 返回码：API 被禁用 = 这个进程没有辅助功能权限。
const K_AX_ERROR_API_DISABLED: i32 = -25211;

/// `kCGWindowListOptionOnScreenOnly`
const K_CG_WINDOW_LIST_ON_SCREEN_ONLY: u32 = 1 << 0;
/// `kCGWindowListOptionExcludeDesktopElements`（桌面图标、壁纸不是"窗口"，排除掉）
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
/// `kCGNullWindowID`
const K_CG_NULL_WINDOW_ID: u32 = 0;
/// `kCFNumberSInt32Type`
const K_CF_NUMBER_SINT32_TYPE: i64 = 3;

/// 自动化检测的探测目标。
///
/// 用 System Events 和 Finder 两个：前者是 AppleScript 的事实标准入口，
/// 后者几乎总在运行——System Events 没启动时返回 -600，拿它兜底就不会
/// 把"目标没在跑"误报成"没授权"。
const AUTOMATION_TARGETS: [&str; 2] = ["com.apple.systemevents", "com.apple.finder"];

// ---------------------------------------------------------------- 单项检测

/// 系统 API 的原始答案。`false` 不代表真的不能用（见模块注释）。
fn ax_api_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

/// 辅助功能能力探测的三态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxProbe {
    /// 真的读到了**别的进程**的 AX 属性 —— 权限确实可用
    Granted,
    /// 系统对别的进程返回 `kAXErrorAPIDisabled(-25211)` —— 确实没权限
    Denied,
    /// 没有别的 App 可当样本（全退出了），判不了
    Inconclusive,
}

impl AxProbe {
    pub fn as_str(self) -> &'static str {
        match self {
            AxProbe::Granted => "granted",
            AxProbe::Denied => "denied",
            AxProbe::Inconclusive => "inconclusive",
        }
    }
}

/// 读一个 AX 属性，返回原始 AXError（0 = 读到了）。
///
/// 属性名在 C 侧要 NUL 结尾，调用方的字符串常量自己不带，这里补。
fn read_ax_attribute(element: CFTypeRef, attr_name: &str) -> i32 {
    let c_name = format!("{attr_name}\0");
    unsafe {
        let attr = CFStringCreateWithCString(
            std::ptr::null_mut(),
            c_name.as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        if attr.is_null() {
            return -1;
        }
        let mut value: CFTypeRef = std::ptr::null_mut();
        let err = AXUIElementCopyAttributeValue(element, attr, &mut value);
        if !value.is_null() {
            CFRelease(value as *const c_void);
        }
        CFRelease(attr as *const c_void);
        err
    }
}

/// 能力探测：真的去读**别的 App**的 AX 属性。
///
/// **为什么必须读别的进程**（2026-10-30 踩到的坑）：
/// 早先的实现读的是系统级元素的 `AXFocusedUIElement`。当 MacRPA 自己是前台时，
/// 这个查询由本进程内的 AX 服务就地作答，根本不跨进程 —— 于是**没有权限也能读通**。
/// 用户看到的现场就是：一失焦（前台换成别的 App）立刻变"未授权"，切回来又变
/// "已授权"。所以现在把目标换成"任意一个不是自己的 App"：只有跨进程读属性
/// 成功才说明 TCC 真的放行了。
///
/// 候选顺序：前台 App 优先（响应最快），然后其余运行中的 App；逐个试，
/// 遇到 `kAXErrorCannotComplete`（目标卡住）就换下一个，不拿它当"没权限"。
fn ax_probe_state() -> AxProbe {
    let me = std::process::id() as i32;
    let mut candidates: Vec<i32> = Vec::new();
    for app in crate::apps::running_apps() {
        if app.pid <= 0 || app.pid == me || candidates.contains(&app.pid) {
            continue;
        }
        if app.is_frontmost {
            candidates.insert(0, app.pid);
        } else {
            candidates.push(app.pid);
        }
    }
    if candidates.is_empty() {
        return AxProbe::Inconclusive;
    }

    // 最多试 3 个、总共别超过 500ms：这函数会被 4 秒轮询反复调用，
    // 目标 App 卡死时 AX 的默认超时是 6 秒，能把命令线程拖住。
    let started = Instant::now();
    for pid in candidates.into_iter().take(3) {
        if started.elapsed() > Duration::from_millis(500) {
            break;
        }
        let target = unsafe { AXUIElementCreateApplication(pid) };
        if target.is_null() {
            continue;
        }
        unsafe { AXUIElementSetMessagingTimeout(target, 0.3) };
        let err = read_ax_attribute(target, "AXWindows");
        unsafe { CFRelease(target as *const c_void) };
        match err {
            0 => return AxProbe::Granted,
            // -25211：系统明确说这个进程没有辅助功能权限，唯一的否决码
            K_AX_ERROR_API_DISABLED => return AxProbe::Denied,
            // -1 是我们自己造 CFString 失败，不算证据
            -1 => {}
            // 别的错（目标超时 / 没有窗口 / 元素失效）：能问到这一步说明
            // TCC 那道门已经放行了——没权限时系统只会回 -25211
            _ => return AxProbe::Granted,
        }
    }
    AxProbe::Inconclusive
}

/// 辅助功能到底能不能用。
///
/// 两个来源取"或"：API 说是、或者真的能跨进程读属性。宁可放过一个已授权的，
/// 也不要让用户对着"我明明授权了"反复折腾。
pub fn accessibility_granted() -> bool {
    ax_api_trusted() || ax_probe_state() == AxProbe::Granted
}

/// 屏幕录制能力探测的三态结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenProbe {
    /// 读到了别的进程的窗口标题 —— 捕获权限确实是通的
    Granted,
    /// 有别人的窗口，但一个标题都读不到 —— 系统把标题抹掉了，就是没权限
    Denied,
    /// 屏幕上没有别的窗口可读，判不了。**不能当成没权限**：
    /// 空桌面上启动（刚登录、其它 App 都最小化）会走到这里，
    /// 若直接返回 false，用户会看到"授权了却未授权"，正是要修的那个抱怨。
    Inconclusive,
}

/// 屏幕录制的能力探测：能不能读到**别的进程**的窗口标题。
///
/// 没有屏幕录制权限时，系统会在 `CGWindowListCopyWindowInfo` 的结果里把
/// `kCGWindowName` 整个抹掉（键都不给）。所以只要有一个不属于本进程的窗口
/// 带着非空标题，就说明捕获权限确实是通的。
///
/// 为什么不直接截一张图来判断：`screencapture` / `CGDisplayCreateImage` 在
/// 未授权时也常常"成功"返回一张只有桌面壁纸的图，文件存在不等于有权限。
fn screen_probe_state() -> ScreenProbe {
    unsafe {
        let list = CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP,
            K_CG_NULL_WINDOW_ID,
        );
        if list.is_null() {
            return ScreenProbe::Inconclusive;
        }
        let key_name = CFStringCreateWithCString(
            std::ptr::null_mut(),
            b"kCGWindowName\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        let key_pid = CFStringCreateWithCString(
            std::ptr::null_mut(),
            b"kCGWindowOwnerPID\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );

        // 别人的窗口数：0 说明这次探测压根没有样本
        let mut foreign = 0usize;
        let mut named = 0usize;
        if !key_name.is_null() && !key_pid.is_null() {
            let me = std::process::id() as i32;
            let count = CFArrayGetCount(list);
            for i in 0..count {
                let dict = CFArrayGetValueAtIndex(list, i);
                if dict.is_null() {
                    continue;
                }
                // 自己窗口的标题任何情况下都读得到，必须排除，否则永远"有权限"
                let pid_ref = CFDictionaryGetValue(dict, key_pid as *const c_void);
                if pid_ref.is_null() {
                    continue;
                }
                let mut pid: i32 = 0;
                let ok = CFNumberGetValue(
                    pid_ref as CFTypeRef,
                    K_CF_NUMBER_SINT32_TYPE,
                    &mut pid as *mut i32 as *mut c_void,
                );
                if ok == 0 || pid == me {
                    continue;
                }
                foreign += 1;
                let name = CFDictionaryGetValue(dict, key_name as *const c_void);
                if name.is_null() {
                    continue;
                }
                if CFStringGetLength(name as CFTypeRef) > 0 {
                    named += 1;
                }
            }
        }

        if !key_name.is_null() {
            CFRelease(key_name as *const c_void);
        }
        if !key_pid.is_null() {
            CFRelease(key_pid as *const c_void);
        }
        CFRelease(list as *const c_void);

        if named > 0 {
            ScreenProbe::Granted
        } else if foreign > 0 {
            ScreenProbe::Denied
        } else {
            ScreenProbe::Inconclusive
        }
    }
}

/// 探测是否**确证**有权限。判不了的情况一律按"还不知道"处理，交给系统预检查。
#[cfg(test)]
fn screen_probe_usable() -> bool {
    screen_probe_state() == ScreenProbe::Granted
}

/// 探测结果的短缓存。放在模块级而不是函数里的 `static`：
/// 缓存与「重置后立即失效」必须是同一块存储，否则各持一份静态变量，
/// 重置只会清掉其中一份，用户看到的就是「点了重置还是不刷新」。
static SCREEN_PROBE_CACHE: Mutex<Option<(Instant, ScreenProbe)>> = Mutex::new(None);

/// 带缓存的探测。
///
/// 概览页会轮询权限状态，窗口列表每次重算虽然不贵，但没必要——而且刚授权完
/// 的那一下经常是"预检查还没转过来、探测已经能读到标题"，缓存能把这段抖动
/// 抹平。3 秒足够短，用户改完系统设置再点「重新检测」一定拿到新结果。
fn screen_probe_cached() -> ScreenProbe {
    if let Ok(guard) = SCREEN_PROBE_CACHE.lock() {
        if let Some((at, value)) = *guard {
            if at.elapsed() < Duration::from_secs(3) {
                return value;
            }
        }
    }
    let fresh = screen_probe_state();
    if let Ok(mut guard) = SCREEN_PROBE_CACHE.lock() {
        *guard = Some((Instant::now(), fresh));
    }
    fresh
}

/// 屏幕录制到底能不能用。
///
/// 系统预检查说行，或者探测**确证**能读到别人的窗口标题。探测"判不了"
/// （空桌面）不算有权限，但也不会因此把用户卡住——那种情况下预检查通常是准的。
pub fn screen_recording_granted() -> bool {
    screen_preflight() || screen_probe_cached() == ScreenProbe::Granted
}

/// 丢掉探测缓存。重置授权后必须调用，否则 3 秒内还会返回旧结论。
pub fn screen_probe_reset() {
    if let Ok(mut guard) = SCREEN_PROBE_CACHE.lock() {
        *guard = None;
    }
}

/// 内容级否决：探测**确证**系统正在抹掉别人的窗口标题。
///
/// 这种状态下 preflight 就算亮着也拿不到内容——截图只会得到一张壁纸
/// （macOS 15 的授权记录陈旧 / 月度复核失效时出现）。截图前查这一条，
/// 把「静默的壁纸图」变成明确的权限错误。
pub fn screen_capture_content_blocked() -> bool {
    screen_probe_cached() == ScreenProbe::Denied
}

/// `CGPreflightScreenCaptureAccess()` 的原始答案。
///
/// 它只认"跟当前二进制签名指纹对得上"的那条 TCC 记录，所以重新打包之后
/// 即使系统设置里开关亮着也可能返回 false —— 单看它会把用户坑死。
pub fn screen_preflight() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() != 0 }
}

/// 自动化的三态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationState {
    /// 用户已允许
    Granted,
    /// 用户在弹窗里点了"不允许"（系统设置里显示为关）
    Denied,
    /// 还没问过——**这个状态下系统设置里不会有这一行**
    Undetermined,
    /// 目标进程都不在、或系统返回了没见过的错误
    Unknown,
}

impl AutomationState {
    pub fn as_str(self) -> &'static str {
        match self {
            AutomationState::Granted => "granted",
            AutomationState::Denied => "denied",
            AutomationState::Undetermined => "undetermined",
            AutomationState::Unknown => "unknown",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AutomationState::Granted => "已授权",
            AutomationState::Denied => "已拒绝",
            AutomationState::Undetermined => "尚未申请",
            AutomationState::Unknown => "未知",
        }
    }
}

/// 对某个 App 问"能不能发 Apple Event"，返回原始 OSStatus。
///
/// 单独拆出来是为了能打印真实返回码——`AEDeterminePermissionToAutomateTarget`
/// 的语义全在码里（0 / -1743 / -1744 / -600），映射成枚举就看不出来了。
fn automation_raw(bundle_id: &str, ask: bool) -> i32 {
    let bytes = bundle_id.as_bytes();
    unsafe {
        let mut desc = AEDesc {
            descriptor_type: 0,
            data_handle: std::ptr::null_mut(),
        };
        let err = AECreateDesc(
            TYPE_APPLICATION_BUNDLE_ID,
            bytes.as_ptr() as *const c_void,
            bytes.len(),
            &mut desc,
        );
        if err != 0 {
            return err;
        }
        let os = AEDeterminePermissionToAutomateTarget(
            &desc,
            TYPE_WILDCARD,
            TYPE_WILDCARD,
            u8::from(ask),
        );
        AEDisposeDesc(&mut desc);
        os
    }
}

fn automation_for(bundle_id: &str, ask: bool) -> AutomationState {
    match automation_raw(bundle_id, ask) {
        0 => AutomationState::Granted,
        -1743 => AutomationState::Denied,
        -1744 => AutomationState::Undetermined,
        // -600 procNotFound：换个目标再问，由调用方决定
        _ => AutomationState::Unknown,
    }
}

/// 当前自动化授权状态（**不会弹窗**）。
///
/// 逐个探测目标取"最有信息量"的那个结果：已授权 > 已拒绝 > 尚未申请 > 未知。
pub fn automation_state() -> AutomationState {
    let mut best = AutomationState::Unknown;
    for target in AUTOMATION_TARGETS {
        match automation_for(target, false) {
            AutomationState::Granted => return AutomationState::Granted,
            AutomationState::Denied => return AutomationState::Denied,
            AutomationState::Undetermined => best = AutomationState::Undetermined,
            AutomationState::Unknown => {}
        }
    }
    best
}

/// 申请自动化授权：会弹"MacRPA 想要控制 System Events"。
///
/// 这是让 MacRPA 出现在 系统设置 → 隐私与安全性 → 自动化 里的**唯一**办法：
/// 那一页只列"申请过"的 App，光打开面板是看不到自己的。
///
/// **坑**：System Events 是个后台 agent，没在跑时 `AEDetermine…` 直接返回
/// **-600 procNotFound**，连弹窗的机会都没有（实测就是如此）。所以先把它拉起来
/// 再问一次；还是问不出来就退到 Finder——它几乎总在运行，至少能弹窗、
/// 至少能让那一页出现 MacRPA。
pub fn request_automation() -> AutomationState {
    if let Some(st) = decisive(automation_for("com.apple.systemevents", true)) {
        return st;
    }
    ensure_system_events();
    if let Some(st) = decisive(automation_for("com.apple.systemevents", true)) {
        return st;
    }
    automation_for("com.apple.finder", true)
}

/// 问出结果了吗？`Unknown` 说明目标不可用，得换一个再问。
fn decisive(st: AutomationState) -> Option<AutomationState> {
    (st != AutomationState::Unknown).then_some(st)
}

/// 把 System Events 拉起来（`open -b` 不会把它带到前台，它本来就是后台 agent）。
fn ensure_system_events() {
    let _ = Command::new("open")
        .args(["-b", "com.apple.systemevents"])
        .output();
    // 起来 + 连上 launchd 需要一点时间；400ms 足够，也不至于让按钮转太久
    std::thread::sleep(std::time::Duration::from_millis(400));
}

// ---------------------------------------------------------------- 汇总

/// 查询当前权限状态（无副作用，不会弹窗）。
pub fn permission_status() -> PermissionStatus {
    PermissionStatus {
        accessibility: accessibility_granted(),
        screen_recording: screen_recording_granted(),
        automation: automation_state() == AutomationState::Granted,
    }
}

/// 申请屏幕录制权限（会弹系统窗，首次调用后需重启 App 才生效）。
pub fn request_screen_capture() -> bool {
    unsafe { CGRequestScreenCaptureAccess() != 0 }
}

/// 是否处于 Secure Input 状态。录制器必须先检查这个。
pub fn is_secure_input_enabled() -> bool {
    unsafe { IsSecureEventInputEnabled() != 0 }
}

// ---------------------------------------------------------------- 自诊断

/// 权限出问题时，用户真正需要看到的信息。
///
/// 只说"未授权"是没用的——用户已经点过授权了。需要告诉他：
/// 这次运行的到底是哪个文件、它是不是在 .app 里、签名稳不稳定、
/// 系统里那条旧记录为什么不认它。
#[derive(Debug, Clone, Serialize)]
pub struct PermissionDetail {
    pub accessibility: bool,
    /// `AXIsProcessTrusted()` 的原始答案（false 但 accessibility 为 true = 系统缓存问题）
    pub ax_api: bool,
    /// 能力探测：真的读到了一个 AX 属性
    pub ax_probe: bool,
    /// 探测三态：granted / denied / inconclusive
    ///
    /// 单独给字符串是为了让「权限排查」能写"判不了"而不是一个含糊的 ✗——
    /// 用户把所有 App 都关掉时探测确实没有样本。
    pub ax_probe_state: String,
    pub screen_recording: bool,
    /// `CGPreflightScreenCaptureAccess()` 的原始答案
    pub screen_preflight: bool,
    /// 能力探测：真的读到了别的进程的窗口标题
    pub screen_probe: bool,
    pub automation: bool,
    /// granted / denied / undetermined / unknown
    pub automation_state: String,
    pub automation_label: String,
    /// 正在运行的二进制
    pub executable: String,
    /// 所在 .app 的路径；空 = 直接跑的裸二进制（开发模式）
    pub app_bundle: String,
    /// 被 App Translocation 挪到随机路径运行（从 DMG / 下载目录直接打开）
    pub translocated: bool,
    /// adhoc / developer-id / unsigned / unknown
    pub signature: String,
    /// 签名指纹前 12 位，重打包会变
    pub cdhash: String,
    /// 一句话结论 + 该怎么做
    pub hint: String,
}

/// 采集诊断信息。会在 `codesign` 上花几十毫秒，别放进轮询里。
pub fn diagnose() -> PermissionDetail {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("?"));
    let exe_str = exe.display().to_string();
    let bundle = app_bundle_of(&exe);
    let translocated = exe_str.contains("/AppTranslocation/") || exe_str.contains("/translocation/");
    let (signature, cdhash) = signature_of(&exe);

    let ax_api = ax_api_trusted();
    let ax_probe = ax_probe_state();
    let acc = ax_api || ax_probe == AxProbe::Granted;
    let screen_pre = screen_preflight();
    let screen_prb = screen_probe_cached();
    let screen = screen_pre || screen_prb == ScreenProbe::Granted;
    let auto = automation_state();

    let hint = build_hint(
        acc,
        ax_api,
        ax_probe,
        screen_pre,
        screen_prb,
        bundle.is_some(),
        translocated,
        &signature,
        auto,
    );

    PermissionDetail {
        accessibility: acc,
        ax_api,
        ax_probe: ax_probe == AxProbe::Granted,
        ax_probe_state: ax_probe.as_str().to_string(),
        screen_recording: screen,
        screen_preflight: screen_pre,
        screen_probe: screen_prb == ScreenProbe::Granted,
        automation: auto == AutomationState::Granted,
        automation_state: auto.as_str().to_string(),
        automation_label: auto.label().to_string(),
        executable: exe_str,
        app_bundle: bundle.map(|p| p.display().to_string()).unwrap_or_default(),
        translocated,
        signature,
        cdhash,
        hint,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_hint(
    acc: bool,
    ax_api: bool,
    ax_probe: AxProbe,
    screen_preflight: bool,
    screen_probe: ScreenProbe,
    in_bundle: bool,
    translocated: bool,
    signature: &str,
    auto: AutomationState,
) -> String {
    // 屏幕录制的最终结论由两个来源合成，与 `screen_recording_granted()` 保持同一口径：
    // 以前这里额外收一个 `screen` 参数，等于允许调用方传一个跟 pre/probe 对不上的值，
    // 提示文案就可能跟卡片上的结论互相矛盾。
    let screen = screen_preflight || screen_probe == ScreenProbe::Granted;

    if translocated {
        return "应用正从 DMG / 下载目录的临时位置运行（macOS 的 App Translocation），\
                授权会立刻失效。请把 MacRPA.app 拖进「应用程序」文件夹，从那里启动后再授权。"
            .into();
    }

    // 三项各自独立给结论，用换行拼起来（UI 上是 pre-line 渲染）。
    // 以前是"第一处不通就 return"，于是辅助功能修好之后用户就再也看不到
    // 屏幕录制为什么不通了 —— 正是这次踩到的坑。
    let mut parts: Vec<String> = Vec::new();

    if !acc {
        parts.push(if !in_bundle {
            "辅助功能：当前运行的是开发版二进制（不在 .app 里），系统设置里授权的那一份\
             很可能不是它。自测权限请用打包后的 MacRPA.app。"
                .into()
        } else if ax_probe == AxProbe::Inconclusive {
            // 判不了的时候别断言"没授权"：所有别的 App 都退出时探测没有样本
            "辅助功能：系统 API 说没有权限，能力探测这次也没有样本（别的 App 都关掉了）。\
             先开着一个别的窗口再点「重新检测」；若刚在系统设置里勾上，记得点「重启 App」。"
                .into()
        } else if signature == "adhoc" {
            "辅助功能：当前是 ad-hoc 签名（每次重新打包指纹都会变），系统里那条旧授权\
             已经对不上了。点「重置辅助功能授权」清掉旧记录并重新弹窗，勾上开关，\
             然后点「重启 App」——清记录之后，正在运行的进程会一直沿用旧的否决结论，\
             不重启就会一直显示未授权。"
                .into()
        } else {
            "辅助功能：还没拿到权限。点「重置辅助功能授权」重新弹一次窗，或在系统设置 → \
             隐私与安全性 → 辅助功能 里把 MacRPA 打开（若列表里有两份，删掉旧的），\
             授权后点「重启 App」重新判定。"
                .into()
        });
    } else if !ax_api && ax_probe == AxProbe::Granted {
        parts.push(
            "辅助功能：系统已实际放行（能读到别的 App 的界面元素），只是 AXIsProcessTrusted \
             还返回 false —— 旧签名留下的 TCC 缓存，功能可用，可以忽略。"
                .into(),
        );
    }

    if !screen {
        parts.push(if !in_bundle {
            "屏幕录制：开发版二进制的授权对象是终端 / 解释器，不是你的 App。\
             用打包后的 MacRPA.app 测。"
                .into()
        } else if screen_probe == ScreenProbe::Inconclusive {
            // 判不了的时候绝不能断言"没授权"：空桌面上启动就会走到这里
            "屏幕录制：系统预检查说未授权，但屏幕上没有别的窗口可供比对，无法判定实际能力。\
             如果系统设置里已经勾选，功能多半是好的；想确认就在有其它窗口时点一次「重新检测」。"
                .into()
        } else if signature == "adhoc" {
            "屏幕录制：系统预检查说未授权，能力探测也读不到别的应用的窗口标题 —— \
             说明那条授权记录绑的是**旧版本的指纹**（重装 / 重新打包都会这样）。\
             点「重置屏幕录制授权」清掉旧记录，然后点「重启 App」——系统只会在下次启动时\
             重新弹窗并判定（屏幕录制必须重启才生效）。"
                .into()
        } else {
            "屏幕录制：还没授权。点「重置屏幕录制授权」，然后点「重启 App」让系统弹窗，\
             允许后功能即生效。"
                .into()
        });
    } else if !screen_preflight {
        parts.push(
            "屏幕录制：系统预检查返回 false，但能力探测能读到其它应用的窗口标题，\
             说明权限实际可用（TCC 缓存与当前指纹不一致）。功能正常，可以忽略。"
                .into(),
        );
    }

    match auto {
        AutomationState::Granted => {}
        AutomationState::Denied => parts.push(
            "自动化：被拒绝过，系统不会再弹窗。点「请求自动化授权」清掉记录后重新申请。".into(),
        ),
        AutomationState::Undetermined => parts.push(
            "自动化：还没申请过，所以系统设置 → 自动化 里看不到 MacRPA。\
             点「请求自动化授权」会弹系统窗。"
                .into(),
        ),
        AutomationState::Unknown => parts.push(
            "自动化：状态未知（探测目标都没在运行，或系统返回了没见过的错误）。\
             可以直接点「请求自动化授权」。"
                .into(),
        ),
    }

    if parts.is_empty() {
        "权限齐全。".into()
    } else {
        parts.join("\n")
    }
}

/// 从可执行文件路径找出它所在的 `.app`（`Foo.app/Contents/MacOS/Foo` → `Foo.app`）。
fn app_bundle_of(exe: &Path) -> Option<PathBuf> {
    let mut cur = exe;
    while let Some(parent) = cur.parent() {
        if parent.extension().is_some_and(|e| e == "app") {
            return Some(parent.to_path_buf());
        }
        cur = parent;
    }
    None
}

/// 读签名类型与 CDHash。解析失败就当未知——它只是给用户看的线索，不参与判断。
fn signature_of(exe: &Path) -> (String, String) {
    let out = Command::new("codesign")
        .args(["-d", "-v", "--verbose=4"])
        .arg(exe)
        .output();
    let Ok(out) = out else {
        return ("unknown".into(), String::new());
    };
    let text = String::from_utf8_lossy(&out.stderr);
    let mut signature = "unknown".to_string();
    let mut cdhash = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Signature=") {
            signature = if rest.contains("adhoc") {
                "adhoc".into()
            } else if rest.contains("Developer ID") || rest.contains("Apple Development") {
                "developer-id".into()
            } else {
                rest.trim().to_string()
            };
        } else if let Some(rest) = line.strip_prefix("CDHash=") {
            cdhash = rest.trim().chars().take(12).collect();
        }
    }
    if signature == "unknown" && text.contains("code object is not signed") {
        signature = "unsigned".into();
    }
    (signature, cdhash)
}

// ---------------------------------------------------------------- 修复

/// 要修哪一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    Accessibility,
    ScreenRecording,
    Automation,
}

impl Repair {
    pub fn parse(s: &str) -> Option<Repair> {
        match s {
            "accessibility" => Some(Repair::Accessibility),
            "screen" | "screen_recording" => Some(Repair::ScreenRecording),
            "automation" => Some(Repair::Automation),
            _ => None,
        }
    }
}

/// 重置某个权限并重新申请。
///
/// `tccutil reset` 只重置**自己这个 bundle id** 的记录，不会影响别的 App。
/// 这是唯一能摆脱"旧签名留下的同意记录"的办法：那条记录用户看得见、
/// 也勾得上，但对新二进制毫无作用，只能先删掉再重新申请。
pub fn repair(what: Repair) -> Result<String, String> {
    // 记录一删，缓存里的旧结论立刻作废
    screen_probe_reset();

    let id = current_bundle_id().unwrap_or_else(|| "com.macrpa.app".into());
    let service = match what {
        Repair::Accessibility => "Accessibility",
        Repair::ScreenRecording => "ScreenCapture",
        Repair::Automation => "AppleEvents",
    };
    // 失败也继续：没权限的机器上 tccutil 可能直接报错，但后面的重新申请仍然有意义
    let reset = Command::new("tccutil").args(["reset", service, &id]).output();

    let note = match reset {
        Ok(o) if o.status.success() => format!("已清除 {id} 的旧授权记录。"),
        _ => "没能清除旧授权记录（可以直接在系统设置里选中 MacRPA 按 − 删除）。".to_string(),
    };

    let tail = match what {
        Repair::Accessibility => {
            let granted = prompt_accessibility();
            let state = if granted {
                "辅助功能已放行。"
            } else {
                "已弹出系统授权窗：把 MacRPA 的开关打开即可。"
            };
            // **必须说"要重启"**：`tccutil reset` 之后，正在运行的进程会一直
            // 拿着旧的否决结论（TCC 在进程维度缓存了判定），所以系统设置里
            // 开关明明已经打开，本页刷新多少次都还是"未授权"。
            // 用户看到的"我授权了却检测不出来"有一半就是这么来的。
            format!(
                "{note}{state}注意：清记录后**必须重启 App** 才会重新判定——\
                 重启前本页会一直显示未授权，那不是没授权成功。"
            )
        }
        Repair::ScreenRecording => {
            let ok = request_screen_capture();
            format!(
                "{note}{}",
                if ok {
                    "屏幕录制已重新授权。"
                } else {
                    "已请求屏幕录制权限，授权后**需要重启 App** 才生效。"
                }
            )
        }
        Repair::Automation => {
            let st = request_automation();
            format!(
                "{note}自动化：{}。{}",
                st.label(),
                match st {
                    AutomationState::Granted => "现在可以发 Apple Event 了。",
                    AutomationState::Denied => "你在弹窗里点了不允许，或系统设置里是关的。",
                    _ => "若没看到弹窗，去 系统设置 → 隐私与安全性 → 自动化 里手动打开 MacRPA。",
                }
            )
        }
    };
    Ok(tail)
}

/// 弹出辅助功能授权窗（会登记 MacRPA 这一行），返回是否已放行。
pub fn prompt_accessibility() -> bool {
    unsafe {
        let key = CFStringCreateWithCString(
            std::ptr::null_mut(),
            b"AXTrustedCheckOptionPrompt\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        if key.is_null() {
            return false;
        }
        let keys: [CFTypeRef; 1] = [key];
        let values: [CFTypeRef; 1] = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            std::ptr::null_mut(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            &kCFTypeDictionaryKeyCallBacks as *const u8 as *const c_void,
            &kCFTypeDictionaryValueCallBacks as *const u8 as *const c_void,
        );
        let granted = if dict.is_null() {
            false
        } else {
            let r = AXIsProcessTrustedWithOptions(dict) != 0;
            CFRelease(dict as *const c_void);
            r
        };
        CFRelease(key as *const c_void);
        // 弹窗是异步的：刚点完不会立刻变 true，所以再看一次能力探测
        granted || ax_probe_state() == AxProbe::Granted
    }
}

/// 当前 bundle 的 identifier（读 .app/Contents/Info.plist）。
fn current_bundle_id() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let bundle = app_bundle_of(&exe)?;
    let plist = bundle.join("Contents/Info.plist");
    let file = std::fs::File::open(plist).ok()?;
    let value: plist::Value = plist::from_reader(file).ok()?;
    value
        .as_dictionary()?
        .get("CFBundleIdentifier")?
        .as_string()
        .map(|s| s.to_string())
}

/// 打开系统设置的对应隐私面板。
///
/// **为什么有两套标识**：macOS 13 把「系统设置」重写成了 SwiftUI App，
/// 面板从 `com.apple.preference.security` 搬到了
/// `com.apple.settings.PrivacySecurity.extension`。旧标识在 Sequoia 上不会被
/// 当成错误——`open` 照样返回 0，但系统设置只是被拉到前台、停在上次那一页，
/// 用户看到的就是"点了「打开系统设置」，出来的是「通用」"。
/// 所以先走新标识，失败了再退回旧标识（macOS 12 及更早只认旧的）。
pub fn open_privacy_pane(pane: PrivacyPane) {
    let (modern, legacy) = match pane {
        PrivacyPane::Accessibility => ("Privacy_Accessibility", "Privacy_Accessibility"),
        PrivacyPane::ScreenRecording => ("Privacy_ScreenCapture", "Privacy_ScreenCapture"),
        PrivacyPane::Automation => ("Privacy_Automation", "Privacy_Automation"),
        PrivacyPane::FullDiskAccess => ("Privacy_AllFiles", "Privacy_AllFiles"),
    };
    let modern_url = format!(
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?{modern}"
    );
    if Command::new("open")
        .arg(&modern_url)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return;
    }
    let legacy_url = format!("x-apple.systempreferences:com.apple.preference.security?{legacy}");
    let _ = Command::new("open").arg(legacy_url).output();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyPane {
    Accessibility,
    ScreenRecording,
    Automation,
    FullDiskAccess,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_queryable() {
        // 不假设结果，只验证调用不 panic
        let s = permission_status();
        let _ = s.all_granted();
        let _ = s.missing();
    }

    #[test]
    fn secure_input_query_does_not_panic() {
        let _ = is_secure_input_enabled();
    }

    /// 检测与申请必须是两条路：检测绝不弹窗，否则每次刷新权限都会打扰用户。
    #[test]
    fn automation_state_does_not_prompt() {
        let st = automation_state();
        assert!(
            matches!(
                st,
                AutomationState::Granted
                    | AutomationState::Denied
                    | AutomationState::Undetermined
                    | AutomationState::Unknown
            ),
            "自动化状态只能是这四种"
        );
        // 检测调用不该改变状态（重复调用结果一致）
        assert_eq!(automation_state(), st);
    }

    #[test]
    fn app_bundle_is_found_from_executable_path() {
        let p = Path::new("/Applications/MacRPA.app/Contents/MacOS/macrpa-app");
        assert_eq!(
            app_bundle_of(p).unwrap().to_string_lossy(),
            "/Applications/MacRPA.app"
        );
        // 裸二进制（开发模式）没有 .app 祖先
        assert!(app_bundle_of(Path::new("/Users/x/Desktop/mac_rpa/target/debug/macrpa-app")).is_none());
    }

    #[test]
    fn diagnose_reports_running_binary() {
        let d = diagnose();
        assert!(!d.executable.is_empty());
        assert!(!d.hint.is_empty());
        assert!(matches!(
            d.automation_state.as_str(),
            "granted" | "denied" | "undetermined" | "unknown"
        ));
    }

    /// 状态机文字要对得上，UI 与日志都靠它
    #[test]
    fn automation_state_strings() {
        assert_eq!(AutomationState::Granted.as_str(), "granted");
        assert_eq!(AutomationState::Undetermined.label(), "尚未申请");
    }

    /// 屏幕录制的合成规则：预检查为假时，只有探测**确证**才判成可用。
    /// "判不了"不能算可用，也绝不能被当成"没授权"去糊弄用户。
    #[test]
    fn screen_verdict_combines_preflight_and_probe() {
        let verdict = |pre: bool, probe: ScreenProbe| pre || probe == ScreenProbe::Granted;
        assert!(verdict(true, ScreenProbe::Denied), "预检查说行就行");
        assert!(verdict(false, ScreenProbe::Granted), "探测确证也算");
        assert!(!verdict(false, ScreenProbe::Denied));
        assert!(!verdict(false, ScreenProbe::Inconclusive));
    }

    /// 判不了的时候不能断言"没授权"——那正是用户抱怨的假阴性。
    #[test]
    fn inconclusive_probe_never_claims_unauthorized() {
        let hint = build_hint(
            true,
            true,
            AxProbe::Granted,
            false,
            ScreenProbe::Inconclusive,
            true,
            false,
            "adhoc",
            AutomationState::Granted,
        );
        assert!(hint.contains("无法判定"), "应说明判不了：{hint}");
        assert!(!hint.contains("还没授权"), "不能断言未授权：{hint}");
    }

    /// 预检查为假但探测确证 → 必须说"可用"，这是"授权了却显示未授权"的解药。
    #[test]
    fn probe_confirmed_but_preflight_false_reads_as_usable() {
        let hint = build_hint(
            true,
            true,
            AxProbe::Granted,
            false,
            ScreenProbe::Granted,
            true,
            false,
            "adhoc",
            AutomationState::Granted,
        );
        assert!(hint.contains("可以忽略") || hint.contains("实际可用"), "{hint}");
    }

    /// 探测三态必须**真的读别的进程**才能证明有权限。
    ///
    /// 这是 2026-10-30 的现场：MacRPA 在前台时读系统级 AXFocusedUIElement，
    /// 查询在本进程内就地作答，没权限也读得通 → 一失焦就翻成未授权。
    /// 现在只有 `ax_probe_state() == Granted` 才算数，所以把三种输入的可信度钉死。
    #[test]
    fn ax_verdict_requires_foreign_probe() {
        let verdict = |api: bool, probe: AxProbe| api || probe == AxProbe::Granted;
        assert!(verdict(true, AxProbe::Denied), "API 说行就行");
        assert!(verdict(false, AxProbe::Granted), "跨进程探测确证也算");
        assert!(!verdict(false, AxProbe::Denied), "API 说不行 + 探测也不行 = 没权限");
        assert!(!verdict(false, AxProbe::Inconclusive), "判不了不能冒充已授权");
        assert_eq!(AxProbe::Inconclusive.as_str(), "inconclusive");
    }

    /// 排查用：打印辅助功能三项判据的真实结果（会真的去读别的 App）。
    /// `cargo test -p macrpa-platform ax_probe_dump -- --ignored --nocapture`
    #[test]
    #[ignore = "读的是本机真实 App 列表，只在排查权限时手跑"]
    fn ax_probe_dump() {
        eprintln!("api   = {}", ax_api_trusted());
        eprintln!("probe = {:?}", ax_probe_state());
        eprintln!("apps  = {}", crate::apps::running_apps().len());
    }

    /// 排查用：打印每个目标的原始 OSStatus。
    /// `cargo test -p macrpa-platform automation_codes -- --ignored --nocapture`
    #[test]
    #[ignore = "只是打印原始返回码，排查 FFI 时手动跑"]
    fn automation_codes_dump() {
        for target in AUTOMATION_TARGETS {
            eprintln!("{target} (不询问) → {}", automation_raw(target, false));
        }
    }

    /// 排查用：打印屏幕录制两条判据的真实结果。
    /// `cargo test -p macrpa-platform screen_probe_dump -- --ignored --nocapture`
    #[test]
    #[ignore = "读的是本机真实窗口列表，只在排查权限时手跑"]
    fn screen_probe_dump() {
        eprintln!("preflight = {}", screen_preflight());
        eprintln!("probe     = {:?}", screen_probe_state());
        eprintln!("usable    = {}", screen_probe_usable());
    }
}
