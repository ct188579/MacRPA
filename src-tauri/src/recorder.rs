//! 录制会话：把 CGEventTap 采到的原始事件变成一条可执行的流程。
//!
//! 分层：
//! - 采集：`macrpa_ax::EventTap`（只旁听，不拦事件）
//! - 装配：本模块（AX 解析 + 输入会话 + 双击合并）
//! - 纯逻辑：`macrpa_core::record`（文本推断、流程生成，有单测）
//!
//! ## 为什么点击要先"缓冲"再提交
//!
//! 双击在系统层是 `down(1) up(1) down(2) up(2)`。如果来一个记一个，
//! 会得到"点击 + 双击"两个节点 —— 重放时等于点三次。
//! 所以点击先挂在 `pending_click` 上，等 400ms 或下一次不连续点击再提交；
//! 期间若来了 `count = 上一个 + 1` 的同位置点击，就把它合并成双击。
//!
//! ## 线程模型
//!
//! 采集线程只发事件；本模块的消费线程做 AX 调用（可能几十毫秒）。
//! 两者用 channel 隔开，保证 tap 回调永远不被 AX 卡住（卡住会被系统禁用）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use macrpa_ax::{EventTap, NativeAxEngine, RawEvent};
use macrpa_core::flow::{AppRef, MouseButton, Target};
use macrpa_core::geom::Point;
use macrpa_core::ports::{AxEngine, ElementHandle};
use macrpa_core::keys::{self, is_navigation_key};
use macrpa_core::record::{
    describe_element, is_commit_key, is_shortcut, make_target, resolve_typed_text,
    scroll_pixels_to_lines, RecordedStep, Recorder, TextBuffer,
};
use macrpa_core::selector::Selector;
use macrpa_core::NodeKind;

use serde::Serialize;

/// 一次录制最多保留的步骤数。防止用户录了半小时，内存和 UI 一起崩。
const MAX_STEPS: usize = 2000;
/// 双击合并窗口
const CLICK_MERGE_MS: u64 = 400;
/// 输入会话空闲多久算结束
const TYPING_IDLE_MS: u64 = 1500;
/// 连续滚动合并窗口
const SCROLL_MERGE_MS: u64 = 600;
/// 滚动合并的空间阈值（同一块区域内的连续滚动算一次）
const SCROLL_SAME_AREA_PX: f64 = 60.0;

/// 给前端看的步骤摘要（不含完整选择器，避免每次轮询传一大堆 JSON）。
#[derive(Debug, Clone, Serialize)]
pub struct StepPreview {
    pub index: usize,
    pub label: String,
    pub kind: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveState {
    pub running: bool,
    pub steps: Vec<StepPreview>,
    pub notes: Vec<String>,
    /// 收到的原始事件数 —— UI 用它做"真的在录"的心跳
    pub events: usize,
    pub elapsed_ms: u64,
}

/// `stop()` 的产物。`Recorder` 本身不 Serialize，由命令层转成 `Flow`。
pub struct StopOutcome {
    pub recorder: Recorder,
    pub notes: Vec<String>,
}

#[derive(Default)]
struct Shared {
    steps: Vec<StepPreview>,
    notes: Vec<String>,
    events: usize,
}

pub struct RecorderService {
    inner: Mutex<Option<Running>>,
    shared: Arc<Mutex<Shared>>,
}

struct Running {
    tap: EventTap,
    join: JoinHandle<Recorder>,
    stop: Arc<AtomicBool>,
    started: Instant,
}

impl Default for RecorderService {
    fn default() -> Self {
        Self::new()
    }
}

impl RecorderService {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }

    /// 开始录制。已在录制中会直接返回错误，不会重复起 tap。
    pub fn start(&self, ax: Arc<NativeAxEngine>) -> Result<(), String> {
        let mut guard = self.inner.lock().unwrap();
        if guard.is_some() {
            return Err("已经在录制中".into());
        }

        {
            let mut s = self.shared.lock().unwrap();
            s.steps.clear();
            s.notes.clear();
            s.events = 0;
        }

        let (tx, rx) = channel::<RawEvent>();
        let tap = EventTap::start(move |ev| {
            // 只入队，绝不做 AX —— 回调阻塞会被系统判定超时并禁用 tap
            let _ = tx.send(ev);
        })?;

        let stop = Arc::new(AtomicBool::new(false));
        let shared = self.shared.clone();
        let stop_thread = stop.clone();
        let join = std::thread::Builder::new()
            .name("macrpa-recorder".into())
            .spawn(move || run_session(rx, ax, shared, stop_thread))
            .map_err(|e| format!("无法启动录制线程：{e}"))?;

        *guard = Some(Running {
            tap,
            join,
            stop,
            started: Instant::now(),
        });
        Ok(())
    }

    /// 停止并产出录制结果。
    pub fn stop(&self) -> Result<StopOutcome, String> {
        let running = self
            .inner
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| "当前没有在录制".to_string())?;

        running.stop.store(true, Ordering::Relaxed);
        running.tap.stop();
        let recorder = running
            .join
            .join()
            .map_err(|_| "录制线程异常退出".to_string())?;

        Ok(StopOutcome {
            notes: recorder.notes().to_vec(),
            recorder,
        })
    }

    /// 前端轮询用。
    pub fn live(&self) -> LiveState {
        let guard = self.inner.lock().unwrap();
        let shared = self.shared.lock().unwrap();
        LiveState {
            running: guard.is_some(),
            steps: shared.steps.clone(),
            notes: shared.notes.clone(),
            events: shared.events,
            elapsed_ms: guard
                .as_ref()
                .map(|r| r.started.elapsed().as_millis() as u64)
                .unwrap_or(0),
        }
    }
}

// ---------------------------------------------------------------- 消费线程

struct TypingSession {
    target: Target,
    handle: ElementHandle,
    before: String,
    buffer: TextBuffer,
    last_at: Instant,
}

struct PendingClick {
    x: f64,
    y: f64,
    button: u8,
    count: u8,
    at: Instant,
}

struct PendingScroll {
    x: f64,
    y: f64,
    delta: f64,
    at: Instant,
}

fn run_session(
    rx: std::sync::mpsc::Receiver<RawEvent>,
    ax: Arc<NativeAxEngine>,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
) -> Recorder {
    let start = Instant::now();
    let mut rec = Recorder::new();
    let mut typing: Option<TypingSession> = None;
    let mut click: Option<PendingClick> = None;
    let mut scroll: Option<PendingScroll> = None;
    let mut secure_warned = false;
    let mut recovered_warned = false;

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }

        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(ev) => {
                shared.lock().unwrap().events += 1;

                if matches!(&ev, RawEvent::Recovered) && !recovered_warned {
                    recovered_warned = true;
                    push_note(
                        &shared,
                        &mut rec,
                        "系统曾暂停事件监听，已自动恢复（录制可能有少量遗漏）",
                    );
                }

                match ev {
                    RawEvent::Click {
                        x,
                        y,
                        button,
                        count,
                    } => {
                        flush_typing(&mut typing, &ax, &mut rec, &shared, start);
                        flush_scroll(&mut scroll, &ax, &mut rec, &shared, start);

                        // 双击合并：同位置、够近、连击数递增
                        if let Some(p) = click.take() {
                            let near = (p.x - x).abs() < 6.0 && (p.y - y).abs() < 6.0;
                            let soon = p.at.elapsed().as_millis() as u64 <= CLICK_MERGE_MS;
                            if near && soon && p.button == button && count == p.count + 1 {
                                click = Some(PendingClick { count, ..p });
                                continue;
                            }
                            commit_click(&ax, &mut rec, &shared, start, p);
                        }
                        click = Some(PendingClick {
                            x,
                            y,
                            button,
                            count,
                            at: Instant::now(),
                        });
                    }

                    RawEvent::Scroll { x, y, delta } => {
                        flush_typing(&mut typing, &ax, &mut rec, &shared, start);

                        // 先判断能否并入上一段滚动（借用期间不能动 scroll）
                        let merged = match scroll.as_mut() {
                            Some(s) => {
                                let near = (s.x - x).abs() < SCROLL_SAME_AREA_PX
                                    && (s.y - y).abs() < SCROLL_SAME_AREA_PX;
                                let soon = s.at.elapsed().as_millis() as u64 <= SCROLL_MERGE_MS;
                                if near && soon {
                                    s.delta += delta;
                                    s.at = Instant::now();
                                    true
                                } else {
                                    false
                                }
                            }
                            None => false,
                        };
                        if merged {
                            continue;
                        }
                        flush_scroll(&mut scroll, &ax, &mut rec, &shared, start);
                        scroll = Some(PendingScroll {
                            x,
                            y,
                            delta,
                            at: Instant::now(),
                        });
                    }

                    RawEvent::Key {
                        keycode,
                        flags,
                        text,
                    } => {
                        if macrpa_platform::permission::is_secure_input_enabled() {
                            if !secure_warned {
                                secure_warned = true;
                                push_note(
                                    &shared,
                                    &mut rec,
                                    "检测到安全输入（密码框），键盘监听被系统阻断，这段时间的输入没有录制",
                                );
                            }
                            continue;
                        }

                        let shortcut = is_shortcut(flags);
                        let commit = is_commit_key(keycode);

                        // 输入会话中的普通按键（含方向键、退格）都算"输入的一部分"，
                        // 由 AX 值差集统一还原，不逐键记录
                        if typing.is_some() && !shortcut && !commit {
                            if let Some(t) = typing.as_mut() {
                                if let Some(txt) = text {
                                    t.buffer.push(&txt);
                                }
                                t.last_at = Instant::now();
                            }
                            continue;
                        }

                        // 快捷键 / 提交键 / 无会话时的导航键 → 单独一个按键节点
                        if shortcut
                            || commit
                            || (typing.is_none() && is_navigation_key(keycode))
                        {
                            flush_typing(&mut typing, &ax, &mut rec, &shared, start);
                            match keys::combo_of(keycode, flags) {
                                Some(combo) => {
                                    let step = rec.push_key(elapsed_ms(start), combo);
                                    push_step(&shared, step);
                                }
                                None => push_note(
                                    &shared,
                                    &mut rec,
                                    "有一个无法识别名字的按键（F13+ / Fn 区），没有录上",
                                ),
                            }
                            continue;
                        }

                        // 纯修饰键事件（无可见字符）跳过
                        let Some(txt) = text else { continue };

                        // 开始输入会话：记下焦点元素和它的初始值
                        if typing.is_none() {
                            flush_click(&ax, &mut rec, &shared, start, &mut click);
                            match start_typing(&ax) {
                                Some(t) => typing = Some(t),
                                None => {
                                    push_note(
                                        &shared,
                                        &mut rec,
                                        "无法读取焦点元素，这段输入没有录制（自绘控件可能不暴露 AXValue）",
                                    );
                                    continue;
                                }
                            }
                        }

                        if let Some(t) = typing.as_mut() {
                            t.buffer.push(&txt);
                            t.last_at = Instant::now();
                        }
                    }

                    // 抬起键不产生步骤：录制的是"按下"这个动作，重放时也是按一下
                    RawEvent::KeyUp { .. } => {}

                    RawEvent::Recovered => {}
                }

                if rec.steps().len() >= MAX_STEPS {
                    push_note(
                        &shared,
                        &mut rec,
                        &format!("步骤数已达上限 {MAX_STEPS}，后续操作不再记录"),
                    );
                    break;
                }
            }

            Err(RecvTimeoutError::Timeout) => {
                // 空闲检查：输入/滚动/点击都要"攒一会儿"再提交
                if let Some(t) = typing.as_ref() {
                    if t.last_at.elapsed().as_millis() as u64 >= TYPING_IDLE_MS {
                        flush_typing(&mut typing, &ax, &mut rec, &shared, start);
                    }
                }
                if let Some(s) = scroll.as_ref() {
                    if s.at.elapsed().as_millis() as u64 >= SCROLL_MERGE_MS {
                        flush_scroll(&mut scroll, &ax, &mut rec, &shared, start);
                    }
                }
                if let Some(p) = click.as_ref() {
                    if p.at.elapsed().as_millis() as u64 >= CLICK_MERGE_MS {
                        flush_click(&ax, &mut rec, &shared, start, &mut click);
                    }
                }
            }

            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    // 收尾：把还在缓冲里的东西全部落盘
    flush_typing(&mut typing, &ax, &mut rec, &shared, start);
    flush_scroll(&mut scroll, &ax, &mut rec, &shared, start);
    flush_click(&ax, &mut rec, &shared, start, &mut click);

    rec
}

// ---------------------------------------------------------------- 提交动作

fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn flush_click(
    ax: &NativeAxEngine,
    rec: &mut Recorder,
    shared: &Arc<Mutex<Shared>>,
    start: Instant,
    slot: &mut Option<PendingClick>,
) {
    if let Some(p) = slot.take() {
        commit_click(ax, rec, shared, start, p);
    }
}

fn commit_click(
    ax: &NativeAxEngine,
    rec: &mut Recorder,
    shared: &Arc<Mutex<Shared>>,
    start: Instant,
    p: PendingClick,
) {
    let Some((target, pid)) = target_at(ax, p.x, p.y) else {
        push_note(shared, rec, "有一处点击没有找到可访问元素，已跳过");
        return;
    };
    // 点到自己界面上（开始/停止按钮）不该被录进去
    if pid == std::process::id() as i32 {
        return;
    }

    let button = match p.button {
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        _ => MouseButton::Left,
    };
    let step = rec.push_click(elapsed_ms(start), target, button, p.count);
    push_step(shared, step);
}

fn flush_typing(
    slot: &mut Option<TypingSession>,
    ax: &NativeAxEngine,
    rec: &mut Recorder,
    shared: &Arc<Mutex<Shared>>,
    start: Instant,
) {
    let Some(t) = slot.take() else { return };

    // 首选 AX 回读：中文、自动纠错、粘贴都能拿到真实文本
    let after = ax.read(t.handle).ok().and_then(|s| s.value);
    let Some((text, clear_first)) =
        resolve_typed_text(&t.before, after.as_deref(), t.buffer.as_str())
    else {
        return;
    };

    let step = rec.push_typing(elapsed_ms(start), t.target, text, clear_first);
    push_step(shared, step);
}

fn flush_scroll(
    slot: &mut Option<PendingScroll>,
    ax: &NativeAxEngine,
    rec: &mut Recorder,
    shared: &Arc<Mutex<Shared>>,
    start: Instant,
) {
    let Some(s) = slot.take() else { return };
    let lines = scroll_pixels_to_lines(s.delta);
    if lines == 0.0 {
        return;
    }
    let Some((target, pid)) = target_at(ax, s.x, s.y) else {
        return;
    };
    if pid == std::process::id() as i32 {
        return;
    }
    let step = rec.push_scroll(elapsed_ms(start), target, lines);
    push_step(shared, step);
}

fn push_step(shared: &Arc<Mutex<Shared>>, step: &RecordedStep) {
    let mut s = shared.lock().unwrap();
    let index = s.steps.len() + 1;
    s.steps.push(StepPreview {
        index,
        label: step.label.clone(),
        kind: node_kind_name(&step.node),
        at_ms: step.at_ms,
    });
}

fn push_note(shared: &Arc<Mutex<Shared>>, rec: &mut Recorder, msg: &str) {
    rec.note(msg);
    let mut s = shared.lock().unwrap();
    if !s.notes.iter().any(|n| n == msg) {
        s.notes.push(msg.to_string());
    }
}

fn node_kind_name(kind: &NodeKind) -> String {
    match kind {
        NodeKind::Click { .. } => "click",
        NodeKind::TypeText { .. } => "type_text",
        NodeKind::Key { .. } => "key",
        NodeKind::Scroll { .. } => "scroll",
        _ => "other",
    }
    .to_string()
}

// ---------------------------------------------------------------- AX 辅助

/// 坐标 → (Target, pid)。目标应用 pid 是必须的：引擎的 resolve 只认 pid。
fn target_at(ax: &NativeAxEngine, x: f64, y: f64) -> Option<(Target, i32)> {
    let el = ax.snapshot_at(Point::new(x, y)).ok()?;
    let pid = ax.pid_of(el.handle).ok()?;
    Some((build_target(ax, &el, pid), pid))
}

/// 记录输入前的状态：焦点元素 + 它的当前值 + 选择器。
fn start_typing(ax: &NativeAxEngine) -> Option<TypingSession> {
    let el = ax.focused().ok()?;
    let pid = ax.pid_of(el.handle).ok()?;
    Some(TypingSession {
        target: build_target(ax, &el, pid),
        handle: el.handle,
        before: el.value.unwrap_or_default(),
        buffer: TextBuffer::default(),
        last_at: Instant::now(),
    })
}

fn build_target(
    ax: &NativeAxEngine,
    el: &macrpa_core::ports::ElementSnapshot,
    pid: i32,
) -> Target {
    let window = ax.window_rect(el.handle).ok().flatten();
    let selector = Selector::generate(&el.to_view(window));
    let desc = describe_element(
        &el.role,
        el.title.as_deref(),
        el.description.as_deref(),
        el.identifier.as_deref(),
        el.value.as_deref(),
    );
    make_target(
        desc,
        Some(AppRef {
            bundle_id: None,
            name: None,
            pid: Some(pid),
        }),
        selector,
    )
}
