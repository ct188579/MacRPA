//! Keychain 凭证保管。
//!
//! **哨兵协议**：配置文件里的秘密字段有三种状态——
//! - 明文（老版本写下的）：读的时候原样用；下次保存时迁进钥匙串；
//! - `"$keychain"`：真值在钥匙串，读取时按 account 取回；
//! - 空：没配。
//!
//! 保存路径统一走 [`store`]：写进钥匙串、文件里落哨兵。这样"明文落盘 0600"
//! 升级成"钥匙串 + 文件只留哨兵"，而**所有读取方一行都不用改**——
//! 它们拿到的仍然是一个字符串，只是可能要先过一次 `resolve`。
//!
//! 为什么用手写 SecItem FFI 而不是 `security-framework` crate：这个项目对
//! 地基依赖的态度一贯是"能 120 行手写就不引一个生态位不明的 crate"
//! （见 macrpa-ax 的 ffi.rs）。这里只用到 generic password 的增删查。
//!
//! 为什么要绕开 settings.rs 头注释里"不用 Keychain"的旧决定：那个决定
//! 写下时担心的是"每次读都弹授权"——那是对**共享钥匙串条目**的行为；
//! 应用访问**自己写入**的 generic password（`kSecAttrAccessibleAfterFirstUnlock`）
//! 不弹窗。菜单栏工具读自己的密码从来不需要点"始终允许"。

use core_foundation::base::{CFTypeRef, TCFType};
use core_foundation::data::CFData;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;

/// 文件里的哨兵值：真值在钥匙串。
pub const SENTINEL: &str = "$keychain";

/// 钥匙串里的服务名（同一台机器上区分"这是 MacRPA 存的"）。
const SERVICE: &str = "com.macrpa.app";

pub fn is_sentinel(v: &str) -> bool {
    v.trim() == SENTINEL
}

/// 存一个秘密：有旧值就更新，没有才新增。
///
/// **为什么不是"先删后加"**：文件钥匙串的条目 ACL 绑定创建它的二进制——
/// 应用原地更新后（新二进制同路径），旧条目删不掉（-25299 会变成 delete
/// 静默失败 + add 撞重复）。`SecItemUpdate` 走查询改值，对"同路径应用
/// 更新自己的条目"是唯一稳的路径；实在没有旧条目才 add。
pub fn store(account: &str, secret: &str) -> Result<(), String> {
    let acct = CFString::new(&qualified_account(account));
    let value = CFData::from_buffer(secret.as_bytes());
    let class = unsafe { cf_str(&kSecClassGenericPassword) };
    let service = CFString::new(SERVICE);

    // 先试更新：查询只给 service + account，更新载荷是 ValueData
    let query = CFDictionary::from_CFType_pairs(&[
        (unsafe { cf_str(&kSecClass) }.as_CFType(), class.as_CFType()),
        (unsafe { cf_str(&kSecAttrService) }.as_CFType(), service.as_CFType()),
        (unsafe { cf_str(&kSecAttrAccount) }.as_CFType(), acct.as_CFType()),
    ]);
    let attrs = CFDictionary::from_CFType_pairs(&[(
        unsafe { cf_str(&kSecValueData) }.as_CFType(),
        value.as_CFType(),
    )]);
    let status = unsafe {
        SecItemUpdate(query.as_concrete_TypeRef() as *const _, attrs.as_concrete_TypeRef() as *const _)
    };
    if status == 0 {
        return Ok(());
    }
    if status != ERR_SEC_ITEM_NOT_FOUND {
        return Err(format!(
            "更新钥匙串失败（OSStatus {status}）。可以到「钥匙串访问」App 里删掉 {SERVICE} 的条目后重试"
        ));
    }

    // 没有旧条目 → 新增
    let accessible = unsafe { cf_str(&kSecAttrAccessibleAfterFirstUnlock) };
    let dict = CFDictionary::from_CFType_pairs(&[
        (unsafe { cf_str(&kSecClass) }.as_CFType(), class.as_CFType()),
        (unsafe { cf_str(&kSecAttrService) }.as_CFType(), service.as_CFType()),
        (unsafe { cf_str(&kSecAttrAccount) }.as_CFType(), acct.as_CFType()),
        (unsafe { cf_str(&kSecValueData) }.as_CFType(), value.as_CFType()),
        (unsafe { cf_str(&kSecAttrAccessible) }.as_CFType(), accessible.as_CFType()),
    ]);
    let status = unsafe { SecItemAdd(dict.as_concrete_TypeRef() as *const _, std::ptr::null_mut()) };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "写入钥匙串失败（OSStatus {status}）。可以到「钥匙串访问」App 里删掉 {SERVICE} 条目后重试"
        ))
    }
}

const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// 取一个秘密。没存过返回 None；钥匙串拒绝（理论上只有用户手动删了条目）也返回 None。
pub fn get(account: &str) -> Option<String> {
    let class = unsafe { cf_str(&kSecClassGenericPassword) };
    let service = CFString::new(SERVICE);
    let acct = CFString::new(&qualified_account(account));
    let dict = CFDictionary::from_CFType_pairs(&[
        (unsafe { cf_str(&kSecClass) }.as_CFType(), class.as_CFType()),
        (unsafe { cf_str(&kSecAttrService) }.as_CFType(), service.as_CFType()),
        (unsafe { cf_str(&kSecAttrAccount) }.as_CFType(), acct.as_CFType()),
        (unsafe { cf_str(&kSecReturnData) }.as_CFType(), unsafe {
            core_foundation::boolean::CFBoolean::true_value().as_CFType()
        }),
        (
            unsafe { cf_str(&kSecMatchLimit) }.as_CFType(),
            unsafe { cf_str(&kSecMatchLimitOne) }.as_CFType(),
        ),
    ]);
    let mut result: CFTypeRef = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(dict.as_concrete_TypeRef() as *const _, &mut result) };
    if status != 0 || result.is_null() {
        return None;
    }
    let data = unsafe { CFData::wrap_under_create_rule(result as *const _) };
    String::from_utf8(data.to_vec()).ok()
}

/// 删一个秘密。返回是否真的删了东西（errSecItemNotFound 不算错）。
pub fn delete(account: &str) -> bool {
    let class = unsafe { cf_str(&kSecClassGenericPassword) };
    let service = CFString::new(SERVICE);
    let acct = CFString::new(&qualified_account(account));
    let dict = CFDictionary::from_CFType_pairs(&[
        (unsafe { cf_str(&kSecClass) }.as_CFType(), class.as_CFType()),
        (unsafe { cf_str(&kSecAttrService) }.as_CFType(), service.as_CFType()),
        (unsafe { cf_str(&kSecAttrAccount) }.as_CFType(), acct.as_CFType()),
    ]);
    let status = unsafe { SecItemDelete(dict.as_concrete_TypeRef() as *const _) };
    status == 0
}

/// 测试专用：真实钥匙串是**进程级共享资源**，而单元测试并行跑、还共用
/// 同一批账号名（bark.key / ai.api_key / email.<slug>.smtp）——不串行就会
/// 互相清掉对方的条目，出现"单跑通过、合跑随机挂"的经典症状。所有
/// 触碰钥匙串的测试在函数体第一行拿这个锁。
#[cfg(test)]
pub fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    use std::sync::Mutex;
    static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// 钥匙串账号名的统一出口。测试环境追加进程唯一后缀：
/// 并行测试共用固定账号名会互踩（同名条目只有一个值），
/// 而旧二进制的残留条目新二进制删不掉（ACL 绑定创建者）——
/// 唯一名让每轮测试都在干净的命名空间里跑。运行时原样返回。
pub fn qualified_account(id: &str) -> String {
    #[cfg(test)]
    {
        use std::sync::OnceLock;
        static SUFFIX: OnceLock<String> = OnceLock::new();
        let suffix = SUFFIX.get_or_init(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());
        return format!("{id}.{suffix}");
    }
    #[cfg(not(test))]
    {
        id.to_string()
    }
}

/// 把文件里读到的字段值解析成真值：明文原样回；哨兵查钥匙串（没有 = 空）。
pub fn resolve(stored: &str, account: &str) -> String {
    if is_sentinel(stored) {
        get(account).unwrap_or_default()
    } else {
        stored.to_string()
    }
}

// ---------------------------------------------------------------- FFI

extern "C" {
    fn SecItemAdd(query: *const std::ffi::c_void, result: *mut *const std::ffi::c_void) -> i32;
    fn SecItemCopyMatching(
        query: *const std::ffi::c_void,
        result: *mut *const std::ffi::c_void,
    ) -> i32;
    fn SecItemDelete(query: *const std::ffi::c_void) -> i32;
    fn SecItemUpdate(
        query: *const std::ffi::c_void,
        attributes: *const std::ffi::c_void,
    ) -> i32;
}

// Security.framework 的常量是 extern CFString，声明成数据符号直接引用。
// 不透明类型用零长数组声明：拿到的是 `&'static c_void` 引用。
extern "C" {
    static kSecClass: [std::ffi::c_void; 0];
    static kSecClassGenericPassword: [std::ffi::c_void; 0];
    static kSecAttrService: [std::ffi::c_void; 0];
    static kSecAttrAccount: [std::ffi::c_void; 0];
    static kSecValueData: [std::ffi::c_void; 0];
    static kSecAttrAccessible: [std::ffi::c_void; 0];
    static kSecAttrAccessibleAfterFirstUnlock: [std::ffi::c_void; 0];
    static kSecReturnData: [std::ffi::c_void; 0];
    static kSecMatchLimit: [std::ffi::c_void; 0];
    static kSecMatchLimitOne: [std::ffi::c_void; 0];
}

/// 拿一个 extern CFString 常量的值。
///
/// 这些符号（kSecClass 等）本身是 **CFStringRef 变量**——符号地址里存的才是
/// CFString 指针。先解引用取出指针，再按 get 规则包一层（持有 +1 引用，
/// CFType Drop 时释放）。直接把符号地址当 CFString 用会 SIGBUS。
unsafe fn cf_str(sym: &'static [std::ffi::c_void; 0]) -> CFString {
    let raw = (sym.as_ptr() as *const *const std::ffi::c_void).read();
    CFString::wrap_under_get_rule(raw as *const _)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机测试：写 → 读 → 删。需要 macOS GUI 会话（钥匙串在无头 CI 上行为不同）。
    #[test]
    #[ignore = "需要真实钥匙串"]
    fn store_get_delete_round_trip() {
        let account = "macrpa-test-uuid";
        store(account, "secret-123").unwrap();
        assert_eq!(get(account).as_deref(), Some("secret-123"));
        assert!(delete(account));
        assert_eq!(get(account), None);
    }

    #[test]
    fn sentinel_detection() {
        assert!(is_sentinel("$keychain"));
        assert!(is_sentinel(" $keychain "));
        assert!(!is_sentinel("sk-123"));
        assert!(!is_sentinel(""));
    }

    #[test]
    fn resolve_passthrough_for_plain_text() {
        // 明文（老文件）原样回，不碰钥匙串
        assert_eq!(resolve("sk-123", "any-account"), "sk-123");
    }
}
