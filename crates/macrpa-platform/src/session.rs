//! 用户会话状态：锁屏检测。
//!
//! **为什么锁屏对 RPA 是大事**：锁屏后整个用户会话的窗口都不可见、不可点，
//! AX 自动化必然失败——而且失败得毫无规律（有的 App 还能读，有的直接报
//! `APIDisabled`）。定时任务偏偏最爱在半夜跑，那时屏幕多半锁着。
//! 所以无人值守的运行在开始前先问一句"锁了吗"，锁着就等解锁再跑。
//!
//! 检测走 `CGSessionCopyCurrentDictionary`：会话字典里的
//! `CGSSessionScreenIsLocked` 就是登录窗口那个"锁"的正式信号，
//! 不需要任何权限（它只是读自己会话的属性），微秒级。

/// 屏幕当前是否被锁住（登录窗口可见）。
///
/// 拿不到会话字典（SSH 进来的终端、launchd 预登录上下文）时返回 `false`：
/// **测不出来就当没锁**——无头环境里没有"锁屏"的概念，把它当成锁会让
/// 所有定时任务在服务器上永远等不到解锁。
pub fn screen_locked() -> bool {
    use std::ffi::c_void;
    use std::ffi::CString;

    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCStringNoCopy(
            alloc: *const c_void,
            c_str: *const std::os::raw::c_char,
            encoding: u32,
            contents_deallocator: *const c_void,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
        // CoreFoundation 的两个单例。kCFAllocatorNull 让 CFString 不接管
        // CString 的内存（否则双 free）；kCFBooleanTrue 用来比对值指针。
        static kCFAllocatorNull: *const c_void;
        static kCFBooleanTrue: *const c_void;
    }

    const K_CF_ENCODING_UTF8: u32 = 0x0800_0100;

    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        if dict.is_null() {
            return false;
        }
        let key_c = CString::new("CGSSessionScreenIsLocked").expect("键名没有 NUL");
        let key = CFStringCreateWithCStringNoCopy(
            std::ptr::null(),
            key_c.as_ptr(),
            K_CF_ENCODING_UTF8,
            kCFAllocatorNull,
        );
        let locked = if key.is_null() {
            false
        } else {
            let val = CFDictionaryGetValue(dict, key);
            CFRelease(key);
            !val.is_null() && val == kCFBooleanTrue
        };
        CFRelease(dict);
        locked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机测试：没法自动断言"此刻锁没锁"，但至少验证不会崩、不会误报
    /// API 错误（字典读不到时按 false 处理）。CI 的无头环境应该稳定返回 false。
    #[test]
    #[ignore = "需要真实 GUI 会话"]
    fn screen_locked_returns_without_error() {
        let _ = screen_locked();
    }
}
