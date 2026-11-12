//! 真实 macOS Accessibility 实现。
//!
//! 核心是 **三级降级链**：
//!
//! ```text
//! Tier 1  AXPress      → 原生 AppKit 控件（约 70% 有效）
//! Tier 2  AXClick      → 旧版 Cocoa 视图
//! Tier 3  CGEvent 合成 → 读取 AXPosition/AXSize 算中心点，从 HID 层注入
//! ```
//!
//! 浏览器（Chrome/Safari/Arc/Firefox/Edge）的 AX shim 普遍"确认收到但不执行"，
//! 因此它们会自然落到 Tier 3。这是已知行为，不是 bug。
//!
//! **引用计数约定**：
//! - `attr_raw` / `attr_children` 返回 **+1** 引用，由调用方负责释放
//! - `RawElement` 拥有一个 +1 引用，Drop 时释放
//! - 所有返回裸指针的函数都明确标注了所有权归属

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use macrpa_core::error::{CoreError, CoreResult};
use macrpa_core::flow::MouseButton;
use macrpa_core::geom::{Point, Rect, Size};
use macrpa_core::ports::{
    AppInfo, AxAction, AxEngine, ClickTier, ElementHandle, ElementSnapshot, PermissionStatus,
    WindowInfo, WindowOp,
};
use macrpa_core::selector::PathSegment;

use crate::ffi::*;

const MAX_REGISTRY: usize = 50_000;
const MAX_TREE_DEPTH_HARD: usize = 64;

// ---------------------------------------------------------------- CF 对象包装

/// 拥有的 CF 对象，Drop 时释放。
struct CfOwned(CFTypeRef);

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

/// AXUIElement 的拥有者包装。
///
/// `AXUIElementRef` 未实现 Send/Sync，但 AX API 本身可在任意线程调用（内部有锁）。
/// 这里显式声明 Send/Sync，并由 `NativeAxEngine` 的 Mutex 保证访问串行化。
struct RawElement(AXUIElementRef);

unsafe impl Send for RawElement {}
unsafe impl Sync for RawElement {}

impl Drop for RawElement {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0 as CFTypeRef) }
        }
    }
}

impl RawElement {
    fn new(ptr: AXUIElementRef) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }
}

/// 接管一个 +1 引用（来自 `attr_raw` 等），避免中间变量触发 Drop。
fn take_owned(owned: CfOwned) -> Option<RawElement> {
    let ptr = owned.0;
    std::mem::forget(owned);
    RawElement::new(ptr)
}

// ---------------------------------------------------------------- 引擎

pub struct NativeAxEngine {
    registry: Mutex<HashMap<u64, RawElement>>,
    next_id: AtomicU64,
}

impl Default for NativeAxEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeAxEngine {
    pub fn new() -> Self {
        Self {
            registry: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    fn alloc_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn with_element<F, R>(&self, handle: ElementHandle, f: F) -> CoreResult<R>
    where
        F: FnOnce(AXUIElementRef) -> R,
    {
        let map = self.registry.lock().unwrap();
        let el = map
            .get(&handle.0)
            .ok_or_else(|| CoreError::ElementNotFound("句柄已失效，请重新抓取元素".into()))?;
        Ok(f(el.0))
    }

    // ------------------------------------------------------------ 属性

    fn attr_raw(&self, el: AXUIElementRef, name: &str) -> Option<CfOwned> {
        unsafe {
            let key = cfstring_new(name);
            if key.is_null() {
                return None;
            }
            let mut value: CFTypeRef = std::ptr::null();
            let err = AXUIElementCopyAttributeValue(el, key, &mut value);
            CFRelease(key as CFTypeRef);
            if err != kAXErrorSuccess || value.is_null() {
                None
            } else {
                Some(CfOwned(value))
            }
        }
    }

    fn attr_string(&self, el: AXUIElementRef, name: &str) -> Option<String> {
        let v = self.attr_raw(el, name)?;
        unsafe {
            if is_string(v.0) {
                cfstring_to_string(v.0)
            } else if is_number(v.0) {
                cfnumber_to_i64(v.0).map(|n| n.to_string())
            } else if is_boolean(v.0) {
                Some(if CFBooleanGetValue(v.0) != 0 { "true" } else { "false" }.to_string())
            } else {
                None
            }
        }
    }

    fn attr_bool(&self, el: AXUIElementRef, name: &str) -> Option<bool> {
        let v = self.attr_raw(el, name)?;
        unsafe {
            if is_boolean(v.0) {
                Some(CFBooleanGetValue(v.0) != 0)
            } else if is_number(v.0) {
                cfnumber_to_i64(v.0).map(|n| n != 0)
            } else {
                None
            }
        }
    }

    fn attr_point(&self, el: AXUIElementRef, name: &str) -> Option<Point> {
        let v = self.attr_raw(el, name)?;
        let mut p = CGPointFFI::default();
        let ok = unsafe {
            AXValueGetValue(
                v.0,
                kAXValueTypeCGPoint,
                &mut p as *mut CGPointFFI as *mut c_void,
            )
        };
        (ok != 0).then(|| Point::new(p.x, p.y))
    }

    fn attr_size(&self, el: AXUIElementRef, name: &str) -> Option<Size> {
        let v = self.attr_raw(el, name)?;
        let mut s = CGSizeFFI::default();
        let ok = unsafe {
            AXValueGetValue(
                v.0,
                kAXValueTypeCGSize,
                &mut s as *mut CGSizeFFI as *mut c_void,
            )
        };
        (ok != 0).then(|| Size::new(s.width, s.height))
    }

    fn attr_actions(&self, el: AXUIElementRef) -> Vec<String> {
        unsafe {
            let mut arr: CFArrayRef = std::ptr::null();
            let err = AXUIElementCopyActionNames(el, &mut arr);
            if err != kAXErrorSuccess || arr.is_null() {
                return Vec::new();
            }
            let owned = CfOwned(arr);
            let count = CFArrayGetCount(owned.0).max(0);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let item = CFArrayGetValueAtIndex(owned.0, i);
                if !item.is_null() && is_string(item) {
                    if let Some(s) = cfstring_to_string(item) {
                        out.push(s);
                    }
                }
            }
            out
        }
    }

    /// 返回子元素，每个都是 **+1** 引用，调用方负责释放或转交 `RawElement`。
    fn attr_children(&self, el: AXUIElementRef) -> Vec<AXUIElementRef> {
        unsafe {
            let Some(v) = self.attr_raw(el, "AXChildren") else {
                return Vec::new();
            };
            if !is_array(v.0) {
                return Vec::new();
            }
            let count = CFArrayGetCount(v.0).max(0);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let child = CFArrayGetValueAtIndex(v.0, i);
                if child.is_null() {
                    continue;
                }
                CFRetain(child);
                out.push(child);
            }
            out
        }
    }

    // ------------------------------------------------------------ 树遍历

    /// 构造单个元素（不含子树）的快照并注册句柄。
    ///
    /// `el` 的引用仍归调用方所有，本函数自行 retain 一份移入注册表。
    fn snapshot_single(&self, el: AXUIElementRef) -> ElementSnapshot {
        let id = self.alloc_id();
        unsafe { CFRetain(el as CFTypeRef) };
        let snapshot = ElementSnapshot {
            handle: ElementHandle(id),
            role: self.attr_string(el, "AXRole").unwrap_or_default(),
            subrole: self.attr_string(el, "AXSubrole"),
            title: self.attr_string(el, "AXTitle"),
            description: self.attr_string(el, "AXDescription"),
            identifier: self.attr_string(el, "AXIdentifier"),
            value: self.attr_string(el, "AXValue"),
            enabled: self.attr_bool(el, "AXEnabled").unwrap_or(true),
            position: self.attr_point(el, "AXPosition"),
            size: self.attr_size(el, "AXSize"),
            actions: self.attr_actions(el),
            path: self.build_path(el),
            children: Vec::new(),
        };
        if let Some(raw) = RawElement::new(el) {
            let mut map = self.registry.lock().unwrap();
            if map.len() >= MAX_REGISTRY {
                map.clear();
            }
            map.insert(id, raw);
        }
        snapshot
    }

    /// 抓取整棵树。`el` 的引用由调用方持有，本函数内部自行 retain。
    fn snapshot_root(&self, el: AXUIElementRef, max_depth: usize) -> ElementSnapshot {
        let depth_cap = max_depth.min(MAX_TREE_DEPTH_HARD);
        let mut pending: Vec<(u64, RawElement)> = Vec::new();

        let root_role = self
            .attr_string(el, "AXRole")
            .unwrap_or_else(|| "AXUnknown".into());
        let mut path = vec![PathSegment {
            role: root_role,
            index: 0,
        }];

        // walk 消费一个 +1 引用，这里先补上
        unsafe { CFRetain(el as CFTypeRef) };
        let snap = self.walk(el, 0, depth_cap, &mut path, &mut pending);

        let mut map = self.registry.lock().unwrap();
        if map.len() + pending.len() >= MAX_REGISTRY {
            // 粗暴但安全的回收：整体清空，旧句柄失效
            map.clear();
        }
        for (id, raw) in pending {
            map.insert(id, raw);
        }
        snap
    }

    /// `el` 传入的是 **+1 引用**，由本函数消费（移入 `pending`）。
    fn walk(
        &self,
        el: AXUIElementRef,
        depth: usize,
        max_depth: usize,
        path: &mut Vec<PathSegment>,
        pending: &mut Vec<(u64, RawElement)>,
    ) -> ElementSnapshot {
        let id = self.alloc_id();
        let role = self
            .attr_string(el, "AXRole")
            .unwrap_or_else(|| "AXUnknown".into());

        let mut children = Vec::new();
        if depth < max_depth {
            for (i, child) in self.attr_children(el).into_iter().enumerate() {
                let child_role = self
                    .attr_string(child, "AXRole")
                    .unwrap_or_else(|| "AXUnknown".into());
                path.push(PathSegment {
                    role: child_role,
                    index: i,
                });
                // child 的 +1 引用被递归消费
                let snap = self.walk(child, depth + 1, max_depth, path, pending);
                path.pop();
                children.push(snap);
            }
        }

        let snapshot = ElementSnapshot {
            handle: ElementHandle(id),
            role,
            subrole: self.attr_string(el, "AXSubrole"),
            title: self.attr_string(el, "AXTitle"),
            description: self.attr_string(el, "AXDescription"),
            identifier: self.attr_string(el, "AXIdentifier"),
            value: self.attr_string(el, "AXValue"),
            enabled: self.attr_bool(el, "AXEnabled").unwrap_or(true),
            position: self.attr_point(el, "AXPosition"),
            size: self.attr_size(el, "AXSize"),
            actions: self.attr_actions(el),
            path: path.clone(),
            children,
        };

        // 最后才把元素移入注册表（此时所有属性已读完）
        if let Some(raw) = RawElement::new(el) {
            pending.push((id, raw));
        }
        snapshot
    }

    /// 从根到目标的路径。`el` 为借用引用，不转移所有权。
    fn build_path(&self, el: AXUIElementRef) -> Vec<PathSegment> {
        let mut chain: Vec<AXUIElementRef> = vec![el];
        let mut owned: Vec<RawElement> = Vec::new();
        let mut guard = 0;

        let mut cursor = self.attr_raw(el, "AXParent").and_then(take_owned);
        while let Some(e) = cursor {
            if guard >= 32 {
                // 超深，丢弃当前 e（Drop 释放）
                break;
            }
            guard += 1;
            chain.push(e.0);
            let next = self.attr_raw(e.0, "AXParent").and_then(take_owned);
            owned.push(e);
            cursor = next;
        }

        let mut path = Vec::with_capacity(chain.len());
        for (i, node) in chain.iter().enumerate() {
            let role = self.attr_string(*node, "AXRole").unwrap_or_default();
            let index = if i + 1 < chain.len() {
                self.index_among_siblings(*node, chain[i + 1])
            } else {
                0
            };
            path.push(PathSegment { role, index });
        }
        path.reverse();
        // owned 在此 Drop，自动释放父链
        path
    }

    fn index_among_siblings(&self, el: AXUIElementRef, parent: AXUIElementRef) -> usize {
        let kids = self.attr_children(parent);
        let mut found = 0;
        for (i, k) in kids.iter().enumerate() {
            unsafe {
                if CFEqual(*k as CFTypeRef, el as CFTypeRef) != 0 {
                    found = i;
                }
                CFRelease(*k as CFTypeRef);
            }
        }
        found
    }

    fn element_center(&self, el: AXUIElementRef) -> Option<Point> {
        let p = self.attr_point(el, "AXPosition")?;
        let s = self.attr_size(el, "AXSize")?;
        let r = Rect {
            origin: p,
            size: s,
        };
        (!r.is_empty()).then(|| r.center())
    }

    // ------------------------------------------------------------ 事件合成

    /// `button` 决定按下 / 抬起用哪组事件类型；移动永远不带按键语义。
    /// 右键在 AX 里没有"按下"动作，所以三键统一从 HID 层进来。
    fn synthetic_click(&self, point: Point, button: MouseButton) -> CoreResult<()> {
        let (down_type, up_type, cg_button) = match button {
            MouseButton::Left => (kCGEventLeftMouseDown, kCGEventLeftMouseUp, kCGMouseButtonLeft),
            MouseButton::Right => (kCGEventRightMouseDown, kCGEventRightMouseUp, kCGMouseButtonRight),
            MouseButton::Middle => (
                kCGEventOtherMouseDown,
                kCGEventOtherMouseUp,
                kCGMouseButtonCenter,
            ),
        };
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if src.is_null() {
                return Err(CoreError::Other("无法创建 CGEventSource".into()));
            }
            let src_owned = CfOwned(src as CFTypeRef);
            let p = CGPointFFI {
                x: point.x,
                y: point.y,
            };

            let moved =
                CGEventCreateMouseEvent(src_owned.0, kCGEventMouseMoved, p, kCGMouseButtonLeft);
            if !moved.is_null() {
                CGEventPost(kCGHIDEventTap, moved);
                CFRelease(moved);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));

            let down = CGEventCreateMouseEvent(src_owned.0, down_type, p, cg_button);
            if down.is_null() {
                return Err(CoreError::Other("无法创建鼠标按下事件".into()));
            }
            CGEventPost(kCGHIDEventTap, down);
            CFRelease(down);

            std::thread::sleep(std::time::Duration::from_millis(35));

            let up = CGEventCreateMouseEvent(src_owned.0, up_type, p, cg_button);
            if up.is_null() {
                return Err(CoreError::Other("无法创建鼠标抬起事件".into()));
            }
            CGEventPost(kCGHIDEventTap, up);
            CFRelease(up);
        }
        Ok(())
    }

    fn synthetic_scroll(&self, point: Point, lines: f64) -> CoreResult<()> {
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if src.is_null() {
                return Err(CoreError::Other("无法创建 CGEventSource".into()));
            }
            let src_owned = CfOwned(src as CFTypeRef);

            let p = CGPointFFI {
                x: point.x,
                y: point.y,
            };
            let moved =
                CGEventCreateMouseEvent(src_owned.0, kCGEventMouseMoved, p, kCGMouseButtonLeft);
            if !moved.is_null() {
                CGEventPost(kCGHIDEventTap, moved);
                CFRelease(moved);
            }

            let ev = CGEventCreateScrollWheelEvent(
                src_owned.0,
                kCGScrollEventUnitLine,
                1,
                lines.round() as i32,
            );
            if ev.is_null() {
                return Err(CoreError::Other("无法创建滚轮事件".into()));
            }
            CGEventPost(kCGHIDEventTap, ev);
            CFRelease(ev);
        }
        Ok(())
    }

    /// 只移动光标，不按键。悬停靠它。
    fn synthetic_move(&self, point: Point) -> CoreResult<()> {
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if src.is_null() {
                return Err(CoreError::Other("无法创建 CGEventSource".into()));
            }
            let src_owned = CfOwned(src as CFTypeRef);
            let p = CGPointFFI {
                x: point.x,
                y: point.y,
            };
            let moved =
                CGEventCreateMouseEvent(src_owned.0, kCGEventMouseMoved, p, kCGMouseButtonLeft);
            if moved.is_null() {
                return Err(CoreError::Other("无法创建鼠标移动事件".into()));
            }
            CGEventPost(kCGHIDEventTap, moved);
            CFRelease(moved);
        }
        Ok(())
    }

    /// 按住左键拖拽。
    ///
    /// **必须分步**：`kCGEventLeftMouseDragged` 事件只带"当前在哪"，应用靠
    /// 连续几个事件的位移判断"这是拖，不是点完手抖"。一步跳到终点，
    /// 大多数应用（Finder、绘图工具、滑块）会当成没拖过。
    ///
    /// 步数按 `duration_ms` 定：每步约 16ms（≈60fps），最少 6 步保证
    /// 位移序列有意义，最多 120 步避免长拖拽时事件刷爆。
    fn synthetic_drag(&self, from: Point, to: Point, duration_ms: u64) -> CoreResult<()> {
        let ms = duration_ms.clamp(80, 10_000);
        let steps = ((ms / 16) as usize).clamp(6, 120);
        let step_delay = std::time::Duration::from_millis((ms / steps as u64).max(1));

        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if src.is_null() {
                return Err(CoreError::Other("无法创建 CGEventSource".into()));
            }
            let src_owned = CfOwned(src as CFTypeRef);
            let at = |x: f64, y: f64| CGPointFFI { x, y };

            // 1) 先把光标放到起点（不按键），否则按下的位置可能还是上一次的旧位置
            let moved =
                CGEventCreateMouseEvent(src_owned.0, kCGEventMouseMoved, at(from.x, from.y), 0);
            if !moved.is_null() {
                CGEventPost(kCGHIDEventTap, moved);
                CFRelease(moved);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));

            // 2) 按下
            let down =
                CGEventCreateMouseEvent(src_owned.0, kCGEventLeftMouseDown, at(from.x, from.y), 0);
            if down.is_null() {
                return Err(CoreError::Other("无法创建鼠标按下事件".into()));
            }
            CGEventPost(kCGHIDEventTap, down);
            CFRelease(down);
            std::thread::sleep(std::time::Duration::from_millis(20));

            // 3) 分步拖动
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let p = at(
                    from.x + (to.x - from.x) * t,
                    from.y + (to.y - from.y) * t,
                );
                let ev =
                    CGEventCreateMouseEvent(src_owned.0, kCGEventLeftMouseDragged, p, 0);
                if ev.is_null() {
                    return Err(CoreError::Other("无法创建鼠标拖动事件".into()));
                }
                CGEventPost(kCGHIDEventTap, ev);
                CFRelease(ev);
                std::thread::sleep(step_delay);
            }

            // 4) 抬起。终点停一下再抬：有些控件在抬起瞬间读光标位置判定落点
            std::thread::sleep(std::time::Duration::from_millis(30));
            let up =
                CGEventCreateMouseEvent(src_owned.0, kCGEventLeftMouseUp, at(to.x, to.y), 0);
            if up.is_null() {
                return Err(CoreError::Other("无法创建鼠标抬起事件".into()));
            }
            CGEventPost(kCGHIDEventTap, up);
            CFRelease(up);
        }
        Ok(())
    }

    // ------------------------------------------------------------ 动作原语

    /// 合成按键。发给系统 HID 层，路由到当前焦点应用 —— 与用户手敲同一路径。
    fn synthetic_keys(&self, stroke: macrpa_core::keys::KeyStroke, count: u8) -> CoreResult<()> {
        unsafe {
            let src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
            if src.is_null() {
                return Err(CoreError::Other("无法创建 CGEventSource".into()));
            }
            let src_owned = CfOwned(src as CFTypeRef);

            for _ in 0..count.max(1) {
                let down = CGEventCreateKeyboardEvent(src_owned.0, stroke.keycode, true);
                if down.is_null() {
                    return Err(CoreError::Other("无法合成按键事件".into()));
                }
                CGEventSetFlags(down, stroke.flags);
                CGEventPost(kCGHIDEventTap, down);
                CFRelease(down);

                let up = CGEventCreateKeyboardEvent(src_owned.0, stroke.keycode, false);
                if !up.is_null() {
                    CGEventSetFlags(up, stroke.flags);
                    CGEventPost(kCGHIDEventTap, up);
                    CFRelease(up);
                }

                // 给目标应用一点处理时间，连按时尤其重要
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        Ok(())
    }

    fn perform_action(&self, el: AXUIElementRef, action: &str) -> AXError {
        unsafe {
            let a = cfstring_new(action);
            if a.is_null() {
                return kAXErrorFailure;
            }
            let err = AXUIElementPerformAction(el, a);
            CFRelease(a as CFTypeRef);
            err
        }
    }

    fn set_attr_string(&self, el: AXUIElementRef, attr: &str, value: &str) -> AXError {
        unsafe {
            let k = cfstring_new(attr);
            let v = cfstring_new(value);
            if k.is_null() || v.is_null() {
                if !k.is_null() {
                    CFRelease(k as CFTypeRef);
                }
                if !v.is_null() {
                    CFRelease(v as CFTypeRef);
                }
                return kAXErrorFailure;
            }
            let err = AXUIElementSetAttributeValue(el, k, v as CFTypeRef);
            CFRelease(k as CFTypeRef);
            CFRelease(v as CFTypeRef);
            err
        }
    }

    fn set_attr_bool(&self, el: AXUIElementRef, attr: &str, value: bool) -> AXError {
        unsafe {
            let k = cfstring_new(attr);
            if k.is_null() {
                return kAXErrorFailure;
            }
            let v: CFTypeRef = if value {
                kCFBooleanTrue
            } else {
                kCFBooleanFalse
            };
            let err = AXUIElementSetAttributeValue(el, k, v);
            CFRelease(k as CFTypeRef);
            err
        }
    }

    /// 元素所属窗口的矩形（选择器归一化几何用）。
    fn window_rect_of(&self, el: AXUIElementRef) -> Option<Rect> {
        if let Some(p) = self.attr_point(el, "AXPosition") {
            if let Some(s) = self.attr_size(el, "AXSize") {
                if self.attr_string(el, "AXRole").as_deref() == Some("AXWindow") {
                    return Some(Rect {
                        origin: p,
                        size: s,
                    });
                }
            }
        }

        let mut owned: Vec<RawElement> = Vec::new();
        let mut cursor = self.attr_raw(el, "AXParent").and_then(take_owned);
        let mut guard = 0;
        while let Some(e) = cursor {
            if guard >= 32 {
                break;
            }
            guard += 1;
            if self.attr_string(e.0, "AXRole").as_deref() == Some("AXWindow") {
                let p = self.attr_point(e.0, "AXPosition")?;
                let s = self.attr_size(e.0, "AXSize")?;
                return Some(Rect {
                    origin: p,
                    size: s,
                });
            }
            let next = self.attr_raw(e.0, "AXParent").and_then(take_owned);
            owned.push(e);
            cursor = next;
        }
        None
    }

    // ------------------------------------------------------------ 窗口

    /// 读某个属性下的元素数组（`AXWindows`），返回 **+1 引用**列表。
    fn attr_elements(&self, el: AXUIElementRef, name: &str) -> Vec<AXUIElementRef> {
        unsafe {
            let Some(v) = self.attr_raw(el, name) else {
                return Vec::new();
            };
            if !is_array(v.0) {
                return Vec::new();
            }
            let count = CFArrayGetCount(v.0).max(0);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let item = CFArrayGetValueAtIndex(v.0, i);
                if !item.is_null() {
                    CFRetain(item);
                    out.push(item as AXUIElementRef);
                }
            }
            out
        }
    }

    fn set_attr_point(&self, el: AXUIElementRef, attr: &str, p: Point) -> AXError {
        unsafe {
            let k = cfstring_new(attr);
            if k.is_null() {
                return kAXErrorFailure;
            }
            let pt = CGPointFFI { x: p.x, y: p.y };
            let v = AXValueCreate(
                kAXValueTypeCGPoint,
                &pt as *const CGPointFFI as *const c_void,
            );
            if v.is_null() {
                CFRelease(k as CFTypeRef);
                return kAXErrorFailure;
            }
            let err = AXUIElementSetAttributeValue(el, k, v);
            CFRelease(v);
            CFRelease(k as CFTypeRef);
            err
        }
    }

    fn set_attr_size(&self, el: AXUIElementRef, attr: &str, s: Size) -> AXError {
        unsafe {
            let k = cfstring_new(attr);
            if k.is_null() {
                return kAXErrorFailure;
            }
            let sz = CGSizeFFI {
                width: s.width,
                height: s.height,
            };
            let v = AXValueCreate(
                kAXValueTypeCGSize,
                &sz as *const CGSizeFFI as *const c_void,
            );
            if v.is_null() {
                CFRelease(k as CFTypeRef);
                return kAXErrorFailure;
            }
            let err = AXUIElementSetAttributeValue(el, k, v);
            CFRelease(v);
            CFRelease(k as CFTypeRef);
            err
        }
    }

    /// 挑一个窗口：按标题匹配优先，否则聚焦窗口 / 主窗口 / 第一个窗口。
    ///
    /// 返回 **+1 引用**的窗口元素（调用方负责 CFRelease）。
    fn pick_window(&self, app: AXUIElementRef, title: Option<&str>) -> CoreResult<RawElement> {
        let windows = self.attr_elements(app, "AXWindows");
        let owned: Vec<RawElement> = windows.into_iter().map(RawElement).collect();

        if let Some(want) = title.map(str::trim).filter(|t| !t.is_empty()) {
            let want_lower = want.to_lowercase();
            if let Some(w) = owned.iter().find(|w| {
                self.attr_string(w.0, "AXTitle")
                    .map(|t| t.to_lowercase().contains(&want_lower))
                    .unwrap_or(false)
            }) {
                // 需要返回一个新的 +1 引用，这里补一次 retain
                unsafe { CFRetain(w.0 as CFTypeRef) };
                return Ok(RawElement(w.0));
            }
        }

        for attr in ["AXFocusedWindow", "AXMainWindow"] {
            if let Some(w) = self.attr_raw(app, attr).and_then(take_owned) {
                return Ok(w);
            }
        }
        if let Some(first) = owned.first() {
            unsafe { CFRetain(first.0 as CFTypeRef) };
            return Ok(RawElement(first.0));
        }
        Err(CoreError::ElementNotFound("目标应用没有窗口".into()))
    }

    fn read_window_info(&self, win: AXUIElementRef) -> WindowInfo {
        let p = self.attr_point(win, "AXPosition").unwrap_or(Point::new(0.0, 0.0));
        let s = self.attr_size(win, "AXSize").unwrap_or(Size {
            width: 0.0,
            height: 0.0,
        });
        WindowInfo {
            title: self.attr_string(win, "AXTitle").unwrap_or_default(),
            x: p.x,
            y: p.y,
            w: s.width,
            h: s.height,
            fullscreen: self
                .attr_raw(win, "AXFullScreen")
                .map(|v| unsafe { CFBooleanGetValue(v.0) != 0 })
                .unwrap_or(false),
        }
    }

    /// 按标准按钮子元素执行动作（最大化 = 绿点、关闭 = 红点）。
    fn press_button(&self, win: AXUIElementRef, attr: &str) -> CoreResult<()> {
        let btn = self
            .attr_raw(win, attr)
            .and_then(take_owned)
            .ok_or_else(|| CoreError::ElementNotFound(format!("这个窗口没有 {attr}")))?;
        let err = self.perform_action(btn.0, "AXPress");
        if err != kAXErrorSuccess {
            return Err(CoreError::AxFailure(
                format!("{attr} 按下失败：{}", ax_error_desc(err)),
                err,
            ));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- trait 实现

impl AxEngine for NativeAxEngine {
    fn permission(&self) -> PermissionStatus {
        macrpa_platform::permission::permission_status()
    }

    fn request_permission(&self) -> PermissionStatus {
        let st = self.permission();
        if !st.accessibility {
            // 走 AXIsProcessTrustedWithOptions(prompt) 而不是只开面板：
            // 面板里要先把 App 加进去才有开关，而"加进去"这件事只有弹窗能做
            let _ = macrpa_platform::permission::prompt_accessibility();
        }
        if !st.screen_recording {
            macrpa_platform::permission::open_privacy_pane(
                macrpa_platform::permission::PrivacyPane::ScreenRecording,
            );
        }
        // 自动化不在这里申请：跑流程时突然弹"是否允许控制 System Events"会打断用户，
        // 由界面上显式的「请求自动化授权」按钮触发（见 commands::system::request_automation）。
        self.permission()
    }

    fn running_apps(&self) -> CoreResult<Vec<AppInfo>> {
        Ok(macrpa_platform::running_apps())
    }

    fn pid_of_bundle(&self, bundle_id: &str) -> Option<i32> {
        macrpa_platform::pid_of_bundle(bundle_id)
    }

    fn open_app(&self, bundle_id: &str, path: Option<&str>, wait_ms: u64) -> CoreResult<i32> {
        macrpa_platform::launch_app_and_wait(bundle_id, path, wait_ms).map_err(CoreError::Other)
    }

    /// 看一眼该应用有没有可见窗口。只读 `AXWindows` 的数量，不抓整棵树——
    /// 这个方法会被"等窗口就绪"轮询，每次开销必须小。
    ///
    /// 属性读不到（应用正在启动 / 无窗口）按 `Some(false)` 处理，让调用方
    /// 继续等到自己的超时；只有没有辅助功能权限时才返回 `None`（判断不了）。
    fn has_window(&self, pid: i32) -> Option<bool> {
        if !self.permission().accessibility {
            return None;
        }
        unsafe {
            let app = RawElement::new(AXUIElementCreateApplication(pid))?;
            AXUIElementSetMessagingTimeout(app.0, 1.0);
            let Some(v) = self.attr_raw(app.0, "AXWindows") else {
                return Some(false);
            };
            if !is_array(v.0) {
                return Some(false);
            }
            Some(CFArrayGetCount(v.0) > 0)
        }
    }

    fn window(&self, pid: i32, title: Option<&str>, op: &WindowOp) -> CoreResult<WindowInfo> {
        if !self.permission().accessibility {
            return Err(CoreError::PermissionDenied);
        }
        unsafe {
            let app = RawElement::new(AXUIElementCreateApplication(pid))
                .ok_or_else(|| CoreError::Other(format!("无法为 pid {pid} 创建 AX 元素")))?;
            AXUIElementSetMessagingTimeout(app.0, 2.0);

            // 激活应用不需要窗口元素：AXFrontmost 就是"把它切到前台"
            if matches!(op, WindowOp::Activate) {
                let err = self.set_attr_bool(app.0, "AXFrontmost", true);
                if err != kAXErrorSuccess {
                    return Err(CoreError::AxFailure(
                        format!("激活应用失败：{}", ax_error_desc(err)),
                        err,
                    ));
                }
                // 顺带把窗口提到最前，多屏 / 多窗口时更符合预期
                if let Ok(w) = self.pick_window(app.0, title) {
                    let _ = self.perform_action(w.0, "AXRaise");
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
                let win = self.pick_window(app.0, title)?;
                return Ok(self.read_window_info(win.0));
            }

            let win = self.pick_window(app.0, title)?;
            let bad = |label: &str, err: AXError| {
                CoreError::AxFailure(format!("{label} 失败：{}", ax_error_desc(err)), err)
            };
            match op {
                WindowOp::Raise => {
                    let err = self.perform_action(win.0, "AXRaise");
                    if err != kAXErrorSuccess {
                        return Err(bad("置于最前", err));
                    }
                }
                WindowOp::Move { x, y } => {
                    let err = self.set_attr_point(win.0, "AXPosition", Point::new(*x, *y));
                    if err != kAXErrorSuccess {
                        return Err(bad("移动窗口", err));
                    }
                }
                WindowOp::Resize { w, h } => {
                    let err = self.set_attr_size(
                        win.0,
                        "AXSize",
                        Size {
                            width: *w,
                            height: *h,
                        },
                    );
                    if err != kAXErrorSuccess {
                        return Err(bad("缩放窗口", err));
                    }
                }
                WindowOp::MoveResize { x, y, w, h } => {
                    // 先改尺寸再改位置：部分应用会按旧尺寸把窗口顶回屏幕内，
                    // 顺序反了会出现"位置对了、大小被改回去"
                    let e1 = self.set_attr_size(
                        win.0,
                        "AXSize",
                        Size {
                            width: *w,
                            height: *h,
                        },
                    );
                    let e2 = self.set_attr_point(win.0, "AXPosition", Point::new(*x, *y));
                    if e1 != kAXErrorSuccess || e2 != kAXErrorSuccess {
                        return Err(bad("移动并缩放", if e1 != kAXErrorSuccess { e1 } else { e2 }));
                    }
                }
                WindowOp::Maximize => self.press_button(win.0, "AXZoomButton")?,
                WindowOp::Fullscreen(on) => {
                    let err = self.set_attr_bool(win.0, "AXFullScreen", *on);
                    if err != kAXErrorSuccess {
                        return Err(bad("切换全屏", err));
                    }
                }
                WindowOp::Minimize => {
                    let err = self.set_attr_bool(win.0, "AXMinimized", true);
                    if err != kAXErrorSuccess {
                        return Err(bad("最小化", err));
                    }
                }
                WindowOp::Close => self.press_button(win.0, "AXCloseButton")?,
                WindowOp::Info => {}
                WindowOp::Activate => unreachable!("已在上面单独处理"),
            }

            // AX 的属性写入是异步的：不等一下回读到的还是旧值
            std::thread::sleep(std::time::Duration::from_millis(80));
            Ok(self.read_window_info(win.0))
        }
    }

    fn snapshot_app(&self, pid: i32, max_depth: usize) -> CoreResult<ElementSnapshot> {
        if !self.permission().accessibility {
            return Err(CoreError::PermissionDenied);
        }
        unsafe {
            let app = RawElement::new(AXUIElementCreateApplication(pid))
                .ok_or_else(|| CoreError::Other(format!("无法为 pid {pid} 创建 AX 元素")))?;
            // 目标无响应时避免调用方一起挂死
            AXUIElementSetMessagingTimeout(app.0, 2.0);
            Ok(self.snapshot_root(app.0, max_depth))
        }
    }

    fn snapshot_window(&self, pid: i32) -> CoreResult<ElementSnapshot> {
        if !self.permission().accessibility {
            return Err(CoreError::PermissionDenied);
        }
        unsafe {
            let app = RawElement::new(AXUIElementCreateApplication(pid))
                .ok_or_else(|| CoreError::Other(format!("无法为 pid {pid} 创建 AX 元素")))?;
            AXUIElementSetMessagingTimeout(app.0, 2.0);

            let win = self
                .attr_raw(app.0, "AXFocusedWindow")
                .or_else(|| self.attr_raw(app.0, "AXMainWindow"))
                .and_then(take_owned)
                .ok_or_else(|| CoreError::ElementNotFound("目标应用没有聚焦窗口".into()))?;

            Ok(self.snapshot_root(win.0, 40))
        }
    }

    fn snapshot_at(&self, point: Point) -> CoreResult<ElementSnapshot> {
        if !self.permission().accessibility {
            return Err(CoreError::PermissionDenied);
        }
        // 目标 App 的 AX 服务可能是**懒启动**的（浏览器 / Electron 尤其明显）：
        // 第一次查询在 2 秒内答不上来就回 `kAXErrorCannotComplete`（-25204），
        // 而紧接着的第二次往往就能通。所以这里重试一次，并把超时放宽到 4 秒。
        let mut last_err = kAXErrorSuccess;
        for (attempt, timeout) in [2.0_f32, 4.0].into_iter().enumerate() {
            unsafe {
                let sys = RawElement::new(AXUIElementCreateSystemWide())
                    .ok_or_else(|| CoreError::Other("无法创建 system-wide 元素".into()))?;
                AXUIElementSetMessagingTimeout(sys.0, timeout);

                let mut out: AXUIElementRef = std::ptr::null();
                let err = AXUIElementCopyElementAtPosition(
                    sys.0,
                    point.x as f32,
                    point.y as f32,
                    &mut out,
                );
                if err == kAXErrorSuccess {
                    let el = RawElement::new(out)
                        .ok_or_else(|| CoreError::ElementNotFound("该位置没有可访问元素".into()))?;

                    // el 的所有权移入注册表
                    return Ok(self.snapshot_single(el.0));
                }
                if !out.is_null() {
                    CFRelease(out as CFTypeRef);
                }
                last_err = err;
                // 只有"目标没答上来"值得重试；其余错误（无权限、元素失效）重试也没用
                if err != kAXErrorCannotComplete {
                    break;
                }
                if attempt == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
        Err(CoreError::AxFailure(
            ax_error_desc(last_err).into(),
            last_err,
        ))
    }

    fn focused(&self) -> CoreResult<ElementSnapshot> {
        if !self.permission().accessibility {
            return Err(CoreError::PermissionDenied);
        }
        unsafe {
            let sys = RawElement::new(AXUIElementCreateSystemWide())
                .ok_or_else(|| CoreError::Other("无法创建 system-wide 元素".into()))?;
            AXUIElementSetMessagingTimeout(sys.0, 1.0);

            let attr = cfstring_new("AXFocusedUIElement");
            if attr.is_null() {
                return Err(CoreError::Other("无法构造 AXFocusedUIElement".into()));
            }
            let mut out: CFTypeRef = std::ptr::null();
            let err = AXUIElementCopyAttributeValue(sys.0, attr, &mut out);
            CFRelease(attr as CFTypeRef);

            if err != kAXErrorSuccess || out.is_null() {
                return Err(CoreError::ElementNotFound(
                    "当前没有获得焦点的元素".into(),
                ));
            }
            let el = RawElement::new(out as AXUIElementRef)
                .ok_or_else(|| CoreError::ElementNotFound("焦点元素无效".into()))?;
            Ok(self.snapshot_single(el.0))
        }
    }

    fn read(&self, handle: ElementHandle) -> CoreResult<ElementSnapshot> {
        self.with_element(handle, |el| {
            let mut path = self.build_path(el);
            if path.is_empty() {
                path = vec![PathSegment {
                    role: self.attr_string(el, "AXRole").unwrap_or_default(),
                    index: 0,
                }];
            }
            ElementSnapshot {
                handle,
                role: self.attr_string(el, "AXRole").unwrap_or_default(),
                subrole: self.attr_string(el, "AXSubrole"),
                title: self.attr_string(el, "AXTitle"),
                description: self.attr_string(el, "AXDescription"),
                identifier: self.attr_string(el, "AXIdentifier"),
                value: self.attr_string(el, "AXValue"),
                enabled: self.attr_bool(el, "AXEnabled").unwrap_or(true),
                position: self.attr_point(el, "AXPosition"),
                size: self.attr_size(el, "AXSize"),
                actions: self.attr_actions(el),
                path,
                children: Vec::new(),
            }
        })
    }

    fn perform(&self, handle: ElementHandle, action: AxAction) -> CoreResult<ClickTier> {
        // 先算中心点（合成事件需要），避免在持有锁时做耗时操作
        let center = self.with_element(handle, |el| self.element_center(el))?;

        match action {
            AxAction::Press => {
                let err = self.with_element(handle, |el| self.perform_action(el, "AXPress"))?;
                if err == kAXErrorSuccess {
                    Ok(ClickTier::AxPress)
                } else {
                    Err(CoreError::AxFailure(ax_error_desc(err).into(), err))
                }
            }

            AxAction::Click => {
                let t1 = self.with_element(handle, |el| self.perform_action(el, "AXPress"))?;
                if t1 == kAXErrorSuccess {
                    return Ok(ClickTier::AxPress);
                }
                let t2 = self.with_element(handle, |el| self.perform_action(el, "AXClick"))?;
                if t2 == kAXErrorSuccess {
                    return Ok(ClickTier::AxClick);
                }
                let p = center.ok_or_else(|| {
                    CoreError::Other("元素没有有效几何信息，无法合成点击".into())
                })?;
                self.synthetic_click(p, MouseButton::Left)?;
                Ok(ClickTier::Synthetic)
            }

            AxAction::SetValue(text) => {
                // 先聚焦：很多应用不聚焦就不接受设值
                let _ = self.with_element(handle, |el| self.set_attr_bool(el, "AXFocused", true));

                // 依次尝试三个属性名：原生 AppKit / 旧 WebKit / Electron-CEF
                for attr in ["AXValue", "AXValueAttribute", "AXText"] {
                    let err =
                        self.with_element(handle, |el| self.set_attr_string(el, attr, &text))?;
                    if err == kAXErrorSuccess {
                        return Ok(ClickTier::AxPress);
                    }
                }
                Err(CoreError::AxFailure(
                    "文本设值失败：三个属性名均不可写（该控件可能需要键盘事件）".into(),
                    kAXErrorFailure,
                ))
            }

            AxAction::Focus => {
                let err = self.with_element(handle, |el| self.set_attr_bool(el, "AXFocused", true))?;
                if err == kAXErrorSuccess {
                    return Ok(ClickTier::AxPress);
                }
                let err2 = self.with_element(handle, |el| self.perform_action(el, "AXRaise"))?;
                if err2 == kAXErrorSuccess {
                    Ok(ClickTier::AxClick)
                } else {
                    Err(CoreError::AxFailure(ax_error_desc(err).into(), err))
                }
            }

            AxAction::ScrollDown(lines) => {
                let p = center
                    .ok_or_else(|| CoreError::Other("元素没有有效几何信息，无法滚动".into()))?;
                self.synthetic_scroll(p, lines)?;
                Ok(ClickTier::Synthetic)
            }
        }
    }

    fn release(&self, handle: ElementHandle) {
        self.registry.lock().unwrap().remove(&handle.0);
    }

    fn send_keys(&self, stroke: macrpa_core::keys::KeyStroke, count: u8) -> CoreResult<()> {
        self.synthetic_keys(stroke, count)
    }

    fn click_point(&self, point: Point) -> CoreResult<()> {
        // 与 AX 三级降级里的合成点击同一套实现：移动 → 按下 → 抬起
        self.synthetic_click(point, MouseButton::Left)
    }

    fn click_point_with(&self, point: Point, button: MouseButton) -> CoreResult<()> {
        self.synthetic_click(point, button)
    }

    fn move_mouse(&self, point: Point) -> CoreResult<()> {
        self.synthetic_move(point)
    }

    fn drag(&self, from: Point, to: Point, duration_ms: u64) -> CoreResult<()> {
        self.synthetic_drag(from, to, duration_ms)
    }
}

/// 供上层使用的窗口矩形查询（拾取器需要）。
impl NativeAxEngine {
    pub fn window_rect(&self, handle: ElementHandle) -> CoreResult<Option<Rect>> {
        self.with_element(handle, |el| self.window_rect_of(el))
    }

    /// 查询元素所属进程（拾取器需要据此统计选择器命中数）。
    pub fn pid_of(&self, handle: ElementHandle) -> CoreResult<i32> {
        let (err, pid) = self.with_element(handle, |el| unsafe {
            let mut pid: i32 = 0;
            let err = AXUIElementGetPid(el, &mut pid);
            (err, pid)
        })?;
        if err == kAXErrorSuccess && pid > 0 {
            Ok(pid)
        } else {
            Err(CoreError::AxFailure(ax_error_desc(err).into(), err))
        }
    }
}
