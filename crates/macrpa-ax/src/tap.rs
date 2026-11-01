//! 全局事件采集：`CGEventTap`。
//!
//! ## 三个必须做对的点
//!
//! 1. **只旁听（`kCGEventTapOptionListenOnly`）**。默认模式的 tap 挂在 HID 层，
//!    返回 null 就能吞掉事件 —— 一旦我们的回调出问题，用户的键盘鼠标就"失灵"了。
//!    只旁听模式返回值被系统忽略，录制器崩了也不影响用户操作。
//!
//! 2. **过滤自己合成的事件**。执行流程时引擎会用 `CGEventPost` 合成点击，
//!    如果录制器正在跑，就会把自己发的点击录进去，形成自我循环。
//!    用 `kCGEventSourceUnixProcessID` 字段比对自身 pid 排除。
//!
//! 3. **tap 会被系统静默禁用**。回调耗时超过 ~1 秒、或用户切换了 Secure Input，
//!    系统会发 `kCGEventTapDisabledByTimeout` 并停止投递事件 —— 表现是"录着录着不动了"。
//!    必须在回调里重新 `CGEventTapEnable`。
//!
//! ## 线程模型
//!
//! `CGEventTap` 的回调由创建它的线程的 CFRunLoop 驱动。所以这里单开一个线程：
//! 建 tap → 挂到 runloop → `CFRunLoopRun()`。停止时从外部 `CFRunLoopStop`。
//!
//! 回调里**只做最轻的事**（读几个字段、发进 channel），绝不做 AX 调用 ——
//! AX 调用可能卡住几百毫秒，超过 tap 的超时阈值就会被系统关掉。

#![allow(non_upper_case_globals)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::ffi::*;

/// 采集到的原始事件（还没做 AX 解析）。
#[derive(Debug, Clone, PartialEq)]
pub enum RawEvent {
    Click {
        x: f64,
        y: f64,
        /// 0=左 1=右 2=中
        button: u8,
        /// 连击次数（双击=2）
        count: u8,
    },
    Scroll {
        x: f64,
        y: f64,
        /// 像素增量，符号沿用 CGEvent：**负=向下**
        delta: f64,
    },
    Key {
        keycode: u16,
        flags: u64,
        /// 事件携带的文本（已按当前键盘布局与修饰键组合）；纯修饰键为 None
        text: Option<String>,
    },
    /// 按键抬起。录制器忽略它；热键服务靠它区分"新按下"和"按住不放的 repeat"。
    KeyUp { keycode: u16 },
    /// tap 被系统禁用后又被我们重新打开 —— UI 上可以提示"录制已自动恢复"
    Recovered,
}

impl RawEvent {
    /// 粗略位置，用于把连续事件归到同一个目标上。
    pub fn point(&self) -> Option<(f64, f64)> {
        match self {
            RawEvent::Click { x, y, .. } | RawEvent::Scroll { x, y, .. } => Some((*x, *y)),
            _ => None,
        }
    }
}

/// 回调上下文。挂在 tap 的 `userInfo` 上。
struct TapCtx {
    on_event: Box<dyn FnMut(RawEvent)>,
    /// 建好 tap 后回填，供回调里重新 enable
    tap: CFMachPortRef,
    own_pid: i32,
}

/// CFRunLoopRef 是裸指针，本身不 Send；跨线程只用于 `CFRunLoopStop`（该 API 线程安全）。
struct SendRunLoop(CFRunLoopRef);
unsafe impl Send for SendRunLoop {}

pub struct EventTap {
    stop: Arc<AtomicBool>,
    runloop: Arc<Mutex<Option<SendRunLoop>>>,
    join: Option<JoinHandle<()>>,
}

impl EventTap {
    /// 启动采集。`on_event` 在采集线程上被调用，**不要在里面做耗时操作**。
    pub fn start<F>(on_event: F) -> Result<Self, String>
    where
        F: FnMut(RawEvent) + Send + 'static,
    {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("辅助功能权限未授予，无法监听全局事件".into());
        }

        let stop = Arc::new(AtomicBool::new(false));
        let runloop_slot: Arc<Mutex<Option<SendRunLoop>>> = Arc::new(Mutex::new(None));
        // 用 channel 把"tap 建好了"或"建失败"回传给调用方，避免 start() 早于 tap 就绪
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();

        let slot = runloop_slot.clone();
        let join = thread::Builder::new()
            .name("macrpa-event-tap".into())
            .spawn(move || {
                let ctx = Box::new(TapCtx {
                    on_event: Box::new(on_event),
                    tap: std::ptr::null(),
                    own_pid: std::process::id() as i32,
                });
                let ctx_ptr = Box::into_raw(ctx);

                let mask = mask_bit(kCGEventLeftMouseDown)
                    | mask_bit(kCGEventRightMouseDown)
                    | mask_bit(kCGEventOtherMouseDown)
                    | mask_bit(kCGEventScrollWheel)
                    | mask_bit(kCGEventKeyDown)
                    | mask_bit(kCGEventKeyUp)
                    | mask_bit(kCGEventFlagsChanged);

                let tap = unsafe {
                    CGEventTapCreate(
                        kCGHIDEventTap,
                        kCGHeadInsertEventTap,
                        kCGEventTapOptionListenOnly,
                        mask,
                        tap_callback,
                        ctx_ptr as *mut c_void,
                    )
                };

                if tap.is_null() {
                    unsafe { drop(Box::from_raw(ctx_ptr)) };
                    let _ = ready_tx.send(Err(
                        "无法创建事件监听（通常是辅助功能权限未生效，试试重启应用）".into(),
                    ));
                    return;
                }

                // 回填 tap，供回调里重新 enable
                unsafe { (*ctx_ptr).tap = tap };

                let source = unsafe { CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0) };
                if source.is_null() {
                    unsafe {
                        CFMachPortInvalidate(tap);
                        CFRelease(tap as CFTypeRef);
                        drop(Box::from_raw(ctx_ptr));
                    }
                    let _ = ready_tx.send(Err("无法创建 RunLoop source".into()));
                    return;
                }

                unsafe {
                    let rl = CFRunLoopGetCurrent();
                    *slot.lock().unwrap() = Some(SendRunLoop(rl));
                    CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                    CGEventTapEnable(tap, true);
                }

                let _ = ready_tx.send(Ok(()));

                // 阻塞直到 CFRunLoopStop
                unsafe { CFRunLoopRun() };

                unsafe {
                    CGEventTapEnable(tap, false);
                    CFMachPortInvalidate(tap);
                    CFRelease(source as CFTypeRef);
                    CFRelease(tap as CFTypeRef);
                    drop(Box::from_raw(ctx_ptr));
                }
            })
            .map_err(|e| format!("无法启动采集线程：{e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                runloop: runloop_slot,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => Err("采集线程异常退出".into()),
        }
    }

    /// 停止采集并等线程退出。
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(SendRunLoop(rl)) = *self.runloop.lock().unwrap() {
            if !rl.is_null() {
                unsafe { CFRunLoopStop(rl) };
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for EventTap {
    fn drop(&mut self) {
        // stop() 已经处理过；这里兜底防止线程泄漏
        if self.join.is_some() {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(SendRunLoop(rl)) = *self.runloop.lock().unwrap() {
                if !rl.is_null() {
                    unsafe { CFRunLoopStop(rl) };
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }
}

fn mask_bit(event_type: u32) -> u64 {
    1u64 << event_type
}

extern "C" fn tap_callback(
    _proxy: *mut c_void,
    event_type: u32,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    // panic 穿过 FFI 边界是未定义行为，必须全部兜住
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if user_info.is_null() {
            return;
        }
        let ctx = unsafe { &mut *(user_info as *mut TapCtx) };

        // tap 被系统关掉了：立刻重开，否则后续事件全部收不到
        if event_type == kCGEventTapDisabledByTimeout
            || event_type == kCGEventTapDisabledByUserInput
        {
            if !ctx.tap.is_null() {
                unsafe { CGEventTapEnable(ctx.tap, true) };
            }
            (ctx.on_event)(RawEvent::Recovered);
            return;
        }

        if event.is_null() {
            return;
        }

        // 过滤自己合成的事件（执行流程时的点击/滚动不能被录进来）
        let src_pid =
            unsafe { CGEventGetIntegerValueField(event, kCGEventSourceUnixProcessID) } as i32;
        if src_pid == ctx.own_pid {
            return;
        }

        match event_type {
            kCGEventLeftMouseDown | kCGEventRightMouseDown | kCGEventOtherMouseDown => {
                let p = unsafe { CGEventGetLocation(event) };
                let button = match event_type {
                    kCGEventRightMouseDown => 1,
                    kCGEventOtherMouseDown => 2,
                    _ => 0,
                };
                let count = unsafe {
                    CGEventGetIntegerValueField(event, kCGMouseEventClickState)
                }
                .clamp(1, 3) as u8;
                (ctx.on_event)(RawEvent::Click {
                    x: p.x,
                    y: p.y,
                    button,
                    count,
                });
            }
            kCGEventScrollWheel => {
                let p = unsafe { CGEventGetLocation(event) };
                let dy = unsafe {
                    CGEventGetIntegerValueField(event, kCGScrollWheelEventPointDeltaAxis1)
                } as f64;
                if dy != 0.0 {
                    (ctx.on_event)(RawEvent::Scroll {
                        x: p.x,
                        y: p.y,
                        delta: dy,
                    });
                }
            }
            kCGEventKeyDown => {
                let keycode =
                    unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
                let flags = unsafe { CGEventGetFlags(event) };
                (ctx.on_event)(RawEvent::Key {
                    keycode,
                    flags,
                    text: unicode_of(event),
                });
            }
            kCGEventKeyUp => {
                let keycode =
                    unsafe { CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode) } as u16;
                (ctx.on_event)(RawEvent::KeyUp { keycode });
            }
            // FlagsChanged 只用于判断修饰键状态；文本里已经带上了组合结果，不必单独处理
            _ => {}
        }
    }));

    event
}

/// 读出事件携带的文本。返回 None 表示这个键不产生可见字符（方向键、修饰键等）。
fn unicode_of(event: CGEventRef) -> Option<String> {
    let mut buf = [0u16; 8];
    let mut len: usize = 0;
    unsafe {
        CGEventKeyboardGetUnicodeString(event, buf.len(), &mut len, buf.as_mut_ptr());
    }
    if len == 0 || len > buf.len() {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len]);
    // 退格是 DEL 控制字符，交给调用方按"删一个字符"处理
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_bits_are_distinct() {
        assert_ne!(mask_bit(kCGEventKeyDown), mask_bit(kCGEventScrollWheel));
        assert_eq!(mask_bit(kCGEventKeyDown), 1 << 10);
    }

    #[test]
    fn raw_event_reports_position() {
        let c = RawEvent::Click {
            x: 1.0,
            y: 2.0,
            button: 0,
            count: 1,
        };
        assert_eq!(c.point(), Some((1.0, 2.0)));
        let k = RawEvent::Key {
            keycode: 0,
            flags: 0,
            text: None,
        };
        assert_eq!(k.point(), None);
    }
}
