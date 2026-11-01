//! OCR：调 macOS 自带的 Vision 框架（`VNRecognizeTextRequest`）。
//!
//! 为什么是 Vision 而不是 Tesseract / PaddleOCR：
//! - **零依赖、零体积**。Tesseract 要带语言包（中英约 30–80 MB），
//!   还要把 C++ 库塞进 bundle 并处理签名；Vision 是系统框架，链接即用。
//! - **中文识别质量更高**。Vision 在 macOS 上用的是苹果自己的模型，
//!   对截图里的 UI 文字（细体、小字号、深浅背景）明显更稳。
//! - **离线、免费、无隐私问题**。所有计算在本机完成，图片不出机器。
//!
//! 代价是只能跑 macOS 10.15+，以及拿不到逐字的坐标 —— 对这个产品完全可接受。
//!
//! 实现方式：直接走 Objective-C 运行时（`objc_msgSend`），不引 `objc2` / `cocoa`
//! 这类封装 crate。这里只用到十来个消息，手写比多背一棵依赖树划算。

#![allow(non_upper_case_globals)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;

use macrpa_core::ports::{OcrLine, OcrOutput};

type Id = *mut c_void;

#[link(name = "objc")]
#[link(name = "Foundation", kind = "framework")]
#[link(name = "Vision", kind = "framework")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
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

/// `objc_msgSend` 是可变签名的：调用方必须自己保证参数与返回值类型匹配。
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

fn msg_id1(obj: Id, sel: &str, a: Id) -> Id {
    send!(extern "C" fn(Id, Id, Id) -> Id, obj, sel, a)
}

fn msg_id2(obj: Id, sel: &str, a: Id, b: Id) -> Id {
    send!(extern "C" fn(Id, Id, Id, Id) -> Id, obj, sel, a, b)
}

fn msg_u64(obj: Id, sel: &str) -> u64 {
    send!(extern "C" fn(Id, Id) -> u64, obj, sel)
}

/// CGFloat 返回值（f64，走 d0 寄存器）。读 f32 之类更窄的类型只会截到垃圾。
fn msg_f64(obj: Id, sel: &str) -> f64 {
    send!(extern "C" fn(Id, Id) -> f64, obj, sel)
}

fn msg_i8_1(obj: Id, sel: &str, a: i8) {
    let f: extern "C" fn(Id, Id, i8) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel), a);
}

fn msg_u64_1(obj: Id, sel: &str, a: u64) {
    let f: extern "C" fn(Id, Id, u64) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel), a);
}

fn msg_void(obj: Id, sel: &str) {
    let f: extern "C" fn(Id, Id) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel));
}

/// `performRequests:error:` —— BOOL 返回值 + NSError**。
fn msg_bool2_err(obj: Id, sel: &str, a: Id, err: *mut Id) -> i8 {
    let f: extern "C" fn(Id, Id, Id, *mut Id) -> i8 =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel), a, err)
}

/// 取 CGRect 返回值。
///
/// 32 字节的结构体装不进寄存器，ABI 规定"由调用方提供一块内存"，
/// 但两种架构的传递方式不同，写错就是段错误：
/// - **arm64**：结果缓冲区地址走 x8，`objc_msgSend` 正常返回。所以这里必须
///   把函数声明成 **返回 CGRect**，让 Rust 按 AAPCS64 去填 x8；
///   写成 `fn(*mut CGRect, Id, Id)` 是错的 —— 那样缓冲区会被放进 x0，
///   而 x8 里是垃圾，Vision 会往野指针写。
/// - **x86_64**：必须换用 `objc_msgSend_stret`，它的第一参数就是缓冲区指针。
#[cfg(target_arch = "aarch64")]
fn msg_rect(obj: Id, sel: &str) -> CGRect {
    let f: extern "C" fn(Id, Id) -> CGRect =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel))
}

#[cfg(target_arch = "x86_64")]
fn msg_rect(obj: Id, sel: &str) -> CGRect {
    #[link(name = "objc")]
    extern "C" {
        fn objc_msgSend_stret();
    }
    let f: extern "C" fn(*mut CGRect, Id, Id) =
        unsafe { std::mem::transmute(objc_msgSend_stret as *const ()) };
    let mut r = CGRect::default();
    f(&mut r, obj, selector(sel));
    r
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

fn nsstring_of(obj: Id) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let ptr: *const c_char = send!(extern "C" fn(Id, Id) -> *const c_char, obj, "UTF8String");
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok().map(|s| s.to_string())
}

/// `alloc` + `init`，并立刻 `autorelease`。
///
/// alloc 出来的对象是 +1 引用，autorelease pool 弹栈时**不会**回收它；
/// 手动 autorelease 之后，函数末尾 pop pool 就能一次清干净，
/// 不用给每条错误分支都写一遍 release。
fn new_obj(cls: Id) -> Option<Id> {
    let alloc = msg_id(cls, "alloc");
    if alloc.is_null() {
        return None;
    }
    let obj = msg_id(alloc, "init");
    if obj.is_null() {
        return None;
    }
    msg_void(obj, "autorelease");
    Some(obj)
}

/// `alloc` + 两参 `initWith...` + `autorelease`。
///
/// 不能先 `init` 再调 `initWithURL:options:` —— VNImageRequestHandler 没有
/// 可用的 `init`，重复初始化属于未定义行为。
fn new_obj2(cls: Id, sel: &str, a: Id, b: Id) -> Option<Id> {
    let alloc = msg_id(cls, "alloc");
    if alloc.is_null() {
        return None;
    }
    let obj = msg_id2(alloc, sel, a, b);
    if obj.is_null() {
        return None;
    }
    msg_void(obj, "autorelease");
    Some(obj)
}

/// 识别一张图里的文字。
///
/// `langs` 为空 = 交给 Vision 自动判断（它会用系统语言列表）。
/// `fast` = `VNRequestTextRecognitionLevelFast`，快 2–3 倍但小字容易错。
pub fn recognize(path: &Path, langs: &[String], fast: bool) -> Result<OcrOutput, String> {
    if !path.exists() {
        return Err(format!("图片不存在：{}", path.display()));
    }

    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = recognize_inner(path, langs, fast);
        objc_autoreleasePoolPop(pool);
        result
    }
}

unsafe fn recognize_inner(
    path: &Path,
    langs: &[String],
    fast: bool,
) -> Result<OcrOutput, String> {
    let url_cls = class("NSURL").ok_or("系统缺少 NSURL")?;
    let handler_cls = class("VNImageRequestHandler").ok_or("系统缺少 Vision 框架")?;
    let request_cls = class("VNRecognizeTextRequest").ok_or("系统不支持文字识别（需 macOS 10.15+）")?;

    let path_str = path.to_string_lossy().to_string();
    let ns_path = nsstring(&path_str).ok_or("路径无法转换为字符串")?;
    let url = msg_id1(url_cls, "fileURLWithPath:", ns_path);
    if url.is_null() {
        return Err(format!("无法打开图片：{path_str}"));
    }
    // options 传 nil：默认选项即可（不缩放、不旋转）
    let handler = new_obj2(handler_cls, "initWithURL:options:", url, std::ptr::null_mut())
        .ok_or_else(|| format!("无法读取图片（格式不支持？）：{path_str}"))?;
    let request = new_obj(request_cls).ok_or("创建识别请求失败")?;

    // VNRequestTextRecognitionLevelAccurate = 0, Fast = 1
    msg_u64_1(request, "setRecognitionLevel:", if fast { 1 } else { 0 });
    // 语言纠错：**开**。
    // 一开始担心它把编号里的 O 修成 0、把金额改掉，实测（截图里含
    // "600 B" / "09:00" / "16:44:47"）数字都对；关掉它反而让中文识别
    // 退化成拼音乱码。所以信苹果的默认值。
    msg_i8_1(request, "setUsesLanguageCorrection:", 1);
    if !langs.is_empty() {
        let arr_cls = class("NSMutableArray").ok_or("系统缺少 NSMutableArray")?;
        let arr = msg_id(arr_cls, "array");
        for l in langs {
            if let Some(s) = nsstring(l) {
                msg_void_id(arr, "addObject:", s);
            }
        }
        msg_id1(request, "setRecognitionLanguages:", arr);
    }

    // 请求数组：arrayWithObject: 比可变数组 + addObject 少一次分配
    let nsarray_cls = class("NSArray").ok_or("系统缺少 NSArray")?;
    let requests = msg_id1(nsarray_cls, "arrayWithObject:", request);
    if requests.is_null() {
        return Err("构造识别请求失败".into());
    }
    let mut err: Id = std::ptr::null_mut();
    let ok = msg_bool2_err(handler, "performRequests:error:", requests, &mut err as *mut Id);
    if ok == 0 {
        // err 可能是 NULL（例如被信号打断），解引用前必须判空
        let msg = if err.is_null() {
            "未知错误".to_string()
        } else {
            nsstring_of(msg_id(err, "localizedDescription"))
                .unwrap_or_else(|| "未知错误".into())
        };
        return Err(format!("识别失败：{msg}"));
    }
    let results = msg_id(request, "results");
    let count = if results.is_null() { 0 } else { msg_u64(results, "count") };
    let mut lines: Vec<OcrLine> = Vec::with_capacity(count as usize);
    for i in 0..count {
        let obs = msg_u64_id(results, "objectAtIndex:", i);
        if obs.is_null() {
            continue;
        }
        // topCandidates:1 —— 只要最优候选，RPA 要的是"能用的文本"，不是备选列表
        let cands = msg_u64_id(obs, "topCandidates:", 1);
        if cands.is_null() || msg_u64(cands, "count") == 0 {
            continue;
        }
        let best = msg_u64_id(cands, "objectAtIndex:", 0);
        let text = match nsstring_of(msg_id(best, "string")) {
            Some(t) if !t.trim().is_empty() => t,
            _ => continue,
        };
    // ⚠ VNConfidence 是 CGFloat（f64，返回值在 d0）：按 f32 读只会拿到
    // d0 低 32 位的垃圾。这里按 f64 收再转 f32 存进端口结构体。
    let confidence = msg_f64(best, "confidence") as f32;
        let rect = msg_rect(obs, "boundingBox");
    lines.push(OcrLine {
            text,
            confidence,
            // Vision 的坐标是归一化的，原点在左下角
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        });
    }

    Ok(build_output(lines))
}

/// `addObject:`（id 参数、无返回值）
fn msg_void_id(obj: Id, sel: &str, a: Id) {
    let f: extern "C" fn(Id, Id, Id) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel), a);
}

/// `objectAtIndex:` / `topCandidates:`（u64 参数、id 返回）
fn msg_u64_id(obj: Id, sel: &str, a: u64) -> Id {
    let f: extern "C" fn(Id, Id, u64) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    f(obj, selector(sel), a)
}

/// 排序 + 拼文本。抽成纯函数，好在没有图片的情况下单测排序逻辑。
fn build_output(mut lines: Vec<OcrLine>) -> OcrOutput {
    lines.sort_by(|a, b| {
        // Vision 的 y 是"从底往上"，换算成"从上往下"再比
        let ta = 1.0 - (a.y + a.height);
        let tb = 1.0 - (b.y + b.height);
        // 同一行内的轻微高度差不算换行：0.01 ≈ 1% 图高
        if (ta - tb).abs() > 0.01 {
            ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal)
        }
    });

    let text = lines
        .iter()
        .map(|l| l.text.trim())
        .collect::<Vec<_>>()
        .join("\n");

    OcrOutput { text, lines }
}

/// 端口实现：给流程引擎用。
pub struct NativeOcr;

impl macrpa_core::ports::OcrEngine for NativeOcr {
    fn recognize(
        &self,
        path: &Path,
        langs: &[String],
        fast: bool,
    ) -> macrpa_core::CoreResult<OcrOutput> {
        recognize(path, langs, fast).map_err(macrpa_core::CoreError::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64, w: f64, h: f64) -> OcrLine {
        OcrLine {
            text: text.into(),
            confidence: 0.9,
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn sorts_top_to_bottom_then_left_to_right() {
        // y 是"从下往上"，所以 y 大的在上
        let out = build_output(vec![
            line("右下", 0.5, 0.1, 0.2, 0.05),
            line("左上", 0.1, 0.9, 0.2, 0.05),
            line("右上", 0.5, 0.9, 0.2, 0.05),
            line("左下", 0.1, 0.1, 0.2, 0.05),
        ]);
        assert_eq!(out.text, "左上\n右上\n左下\n右下");
    }

    #[test]
    fn treats_small_height_difference_as_same_row() {
        // 同一行的两个字识别框高度略有差异，不该被拆成两行
        let out = build_output(vec![
            line("金额", 0.6, 0.5, 0.1, 0.05),
            line("合计", 0.1, 0.505, 0.1, 0.05),
        ]);
        assert_eq!(out.text, "合计\n金额", "应按左右顺序而非上下：{}", out.text);
    }

    #[test]
    fn trims_and_joins_with_newlines() {
        let out = build_output(vec![line("  a  ", 0.1, 0.9, 0.1, 0.05), line("b", 0.1, 0.8, 0.1, 0.05)]);
        assert_eq!(out.text, "a\nb");
        assert_eq!(out.lines.len(), 2);
    }

    #[test]
    fn missing_file_reports_the_path() {
        let err = recognize(Path::new("/tmp/绝对不存在的图片-xyz.png"), &[], false).unwrap_err();
        assert!(err.contains("不存在"), "{err}");
    }

    /// 真机冒烟：需要一张有文字的图片。
    /// `MACRPA_OCR_IMAGE=/tmp/shot.png cargo test -p macrpa-platform -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn smoke_recognize_real_image() {
        let Ok(path) = std::env::var("MACRPA_OCR_IMAGE") else {
            println!("跳过：未设置 MACRPA_OCR_IMAGE");
            return;
        };
        let langs: Vec<String> = std::env::var("MACRPA_OCR_LANGS").unwrap_or_default()
            .split(',').filter(|s| !s.is_empty()).map(str::to_string).collect();
        let out = recognize(Path::new(&path), &langs, false).expect("识别应成功");
        println!("识别到 {} 行：\n{}", out.lines.len(), out.text);
        assert!(!out.lines.is_empty(), "应当识别出文字");
    }
}
