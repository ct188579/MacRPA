//! 全局热键服务：应用常驻时监听按键，命中就跑对应流程。
//!
//! 为什么热键不能交给 launchd：launchd 只在"某个时刻"拉起进程，没有常驻监听的能力。
//! 热键必须由一个已经在跑、且能拿到全局按键事件的进程来处理 —— 也就是这个应用本身。
//!
//! ## 三层线程，各管一件事
//!
//! ```text
//! tap 线程（CGEventTap 回调）   只判断"这次按下命中了吗"，然后丢进 channel
//!        ↓ mpsc
//! worker 线程                    串行执行流程（可能是几十秒的 UI 操作）
//!        ↓
//! 运行历史（runs.jsonl / runs 内存）
//! ```
//!
//! 回调里**绝不能**直接跑流程：AX 调用卡 1 秒就会被系统判定 tap 超时并停掉，
//! 表现是"按了几次之后热键突然全失效"。
//!
//! ## 并发策略：单 worker + 丢弃排队
//!
//! 一条流程正在跑的时候又按了热键，本服务**不排队也不并发**：
//! 排队的触发一律丢弃并计数（界面显示"已忽略 N 次"）。
//! RPA 流程会真的点真实按钮，并发跑两条同一流程大概率互相踩；
//! 而排队会让"按了三下"变成三分钟后才执行完的三次点击，比丢弃更难理解。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use macrpa_ax::{EventTap, RawEvent};
use macrpa_core::flow::{Flow, Trigger};
use macrpa_core::hotkey::{Hotkeys, Request};
use serde::Serialize;

use crate::state::RunCtx;

/// 最近触发记录保留条数（界面只显示这些）。
const LOG_KEEP: usize = 20;

/// 一次触发的结果，给界面看。
#[derive(Debug, Clone, Serialize)]
pub struct Fire {
    /// `HH:MM:SS`
    pub at: String,
    pub flow_id: String,
    pub flow_name: String,
    pub ok: bool,
    /// 人话摘要："成功 · 4 步 · 820 ms" / 错误原因
    pub summary: String,
    /// 这次触发时被丢弃的排队次数
    pub skipped: u64,
}

#[derive(Default)]
struct Inner {
    tap: Option<EventTap>,
    worker: Option<JoinHandle<()>>,
    fired: u64,
    skipped: u64,
    last_error: Option<String>,
    log: VecDeque<Fire>,
}

pub struct HotkeyService {
    inner: Arc<Mutex<Inner>>,
    /// 是否有流程正在执行。
    ///
    /// 单 worker 的 channel 已经能挡住同一次会话内的并发，但 `reload()` 会
    /// 停掉旧 worker 再起新的 —— 旧的可能正跑到一半。用一个跨 worker 的原子标志
    /// 兜住这种情况，保证**任何时刻最多一条流程在跑**。
    busy: Arc<AtomicBool>,
}

impl HotkeyService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::default())),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.inner.lock().unwrap().tap.is_some()
    }

    /// 全部流程里的热键触发器 → 注册请求。
    ///
    /// `id` 用 `flow_id#index`：worker 靠它反查流程，界面靠它和触发器行对齐。
    pub fn requests(flows: &[Flow]) -> Vec<Request> {
        let mut out = Vec::new();
        for f in flows {
            for (i, t) in f.triggers.iter().enumerate() {
                if let Trigger::Hotkey { combo } = t {
                    out.push(Request {
                        id: format!("{}#{}", f.id, i),
                        combo: combo.clone(),
                    });
                }
            }
        }
        out
    }

    /// 启动监听。返回本次真正注册成功的数量。
    ///
    /// 已经在跑时返回 `Ok(0)`（幂等，界面连点两下不会挂两个 tap）。
    pub fn start(&self, ctx: RunCtx) -> Result<usize, String> {
        {
            let inner = self.inner.lock().unwrap();
            if inner.tap.is_some() {
                return Ok(0);
            }
        }

        let flows = ctx.flows.lock().unwrap().clone();
        let reqs = Self::requests(&flows);
        if reqs.is_empty() {
            return Err("没有任何热键触发器。先在下面给某个流程加一个「热键」触发器。".into());
        }

        let mut hotkeys = Hotkeys::build(&reqs);
        let active = hotkeys.registry().active().len();
        if active == 0 {
            let why = hotkeys
                .registry()
                .rejected()
                .first()
                .map(|r| r.reason.clone())
                .unwrap_or_else(|| "组合键不可用".into());
            return Err(format!("没有可用的热键：{why}"));
        }

        let (tx, rx) = channel::<String>();
        let shared = self.inner.clone();
        let busy = self.busy.clone();
        let worker_ctx = ctx.clone();
        let worker = std::thread::Builder::new()
            .name("macrpa-hotkey-worker".into())
            .spawn(move || {
                while let Ok(id) = rx.recv() {
                    // 只跑一条：排队里的触发直接丢弃并计数
                    let mut dropped = 0u64;
                    while rx.try_recv().is_ok() {
                        dropped += 1;
                    }
                    // 上一个还在跑（reload 之后新旧 worker 可能并存）→ 丢弃这次
                    if busy.swap(true, Ordering::SeqCst) {
                        record_skipped(&shared, dropped + 1);
                        continue;
                    }
                    let _guard = BusyGuard(&busy);
                    run_one(&worker_ctx, &shared, &id, dropped);
                }
            })
            .map_err(|e| format!("无法启动热键执行线程：{e}"))?;

        let tap = EventTap::start(move |ev| match ev {
            RawEvent::Key {
                keycode, flags, ..
            } => {
                if let Some(id) = hotkeys.key_down(keycode, flags) {
                    // 回调里只做 channel 投递，真正的执行在 worker 上
                    let _ = tx.send(id);
                }
            }
            RawEvent::KeyUp { keycode } => hotkeys.key_up(keycode),
            // tap 被系统禁用过，可能漏掉 keyup：清空"按住的键"，否则热键从此失灵
            RawEvent::Recovered => hotkeys.reset(),
            _ => {}
        });

        let mut inner = self.inner.lock().unwrap();
        match tap {
            Ok(t) => {
                inner.tap = Some(t);
                inner.worker = Some(worker);
                inner.last_error = None;
                Ok(active)
            }
            Err(e) => {
                // 权限没给 / 无法建 tap：把线程收掉，别留个空转的 worker
                drop(worker);
                inner.last_error = Some(e.clone());
                Err(e)
            }
        }
    }

    /// 停止监听。
    ///
    /// **不 join worker**：它可能正在跑一条几十秒的流程，等它跑完会把界面卡住。
    /// 这里只停 tap，channel 断开后 worker 自然退出；"停止"只保证
    /// "从这一刻起不再接受新的触发"。
    pub fn stop(&self) {
        let (tap, worker) = {
            let mut inner = self.inner.lock().unwrap();
            (inner.tap.take(), inner.worker.take())
        };
        if let Some(t) = tap {
            t.stop();
        }
        drop(worker);
    }

    /// 流程改过之后重建注册表（只影响新触发，正在跑的那条不受影响）。
    pub fn reload(&self, ctx: RunCtx) -> Result<usize, String> {
        let was_running = self.is_running();
        self.stop();
        if !was_running {
            return Ok(0);
        }
        self.start(ctx)
    }

    /// 状态快照：(运行中, 触发次数, 忽略次数, 最近错误, 最近记录)
    pub fn snapshot(&self) -> (bool, u64, u64, Option<String>, Vec<Fire>) {
        let inner = self.inner.lock().unwrap();
        (
            inner.tap.is_some(),
            inner.fired,
            inner.skipped,
            inner.last_error.clone(),
            inner.log.iter().cloned().collect(),
        )
    }
}

impl Default for HotkeyService {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------- 常驻偏好

fn pref_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("hotkeys.json")
}

/// 下次启动是否自动开始监听。
///
/// 默认关闭：热键服务要接管全局按键，属于"用户明确想要"的能力，
/// 不能因为某次点开过就在每次开应用时静默监听。
pub fn autostart(data_dir: &std::path::Path) -> bool {
    #[derive(serde::Deserialize)]
    struct Pref {
        #[serde(default)]
        autostart: bool,
    }
    let Ok(text) = std::fs::read_to_string(pref_path(data_dir)) else {
        return false;
    };
    serde_json::from_str::<Pref>(&text)
        .map(|p| p.autostart)
        .unwrap_or(false)
}

pub fn set_autostart(data_dir: &std::path::Path, enabled: bool) -> Result<(), String> {
    let path = pref_path(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(&serde_json::json!({ "autostart": enabled }))
        .map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入热键偏好失败：{e}"))
}

/// 执行一次触发并记账。运行失败不 panic、不弹窗，只写进记录。
fn run_one(ctx: &RunCtx, shared: &Arc<Mutex<Inner>>, id: &str, dropped: u64) {    let flow_id = id.split('#').next().unwrap_or_default().to_string();
    let flow_name = ctx
        .flow(&flow_id)
        .map(|f| f.name)
        .unwrap_or_else(|| flow_id.clone());

    let result = crate::execute_in(ctx, &flow_id);
    let (ok, summary) = match &result {
        Ok(report) => {
            let failed = report
                .steps
                .iter()
                .filter(|s| {
                    matches!(s.status, macrpa_core::engine::StepStatus::Failed)
                })
                .count();
            let text = match report.status {
                macrpa_core::engine::RunStatus::Completed => format!(
                    "成功 · {} 步 · {} ms",
                    report.steps.len(),
                    report.duration_ms
                ),
                macrpa_core::engine::RunStatus::Paused => format!(
                    "已暂停 · {} 步 · {} ms",
                    report.steps.len(),
                    report.duration_ms
                ),
                macrpa_core::engine::RunStatus::Failed => format!(
                    "失败 · {} 步中 {} 步出错 · {} ms",
                    report.steps.len(),
                    failed,
                    report.duration_ms
                ),
                // 热键触发的流程没人按停止，但引擎可能因为别的原因收到中止信号
                // （比如同一条流程被安排给了别的执行者）。文案要和"失败"分开。
                macrpa_core::engine::RunStatus::Cancelled => format!(
                    "已中止 · {} 步 · {} ms",
                    report.steps.len(),
                    report.duration_ms
                ),
            };
            (report.status == macrpa_core::engine::RunStatus::Completed, text)
        }
        Err(e) => (false, e.clone()),
    };

    let fire = Fire {
        at: chrono::Local::now().format("%H:%M:%S").to_string(),
        flow_id,
        flow_name,
        ok,
        summary,
        skipped: dropped,
    };

    let mut inner = shared.lock().unwrap();
    inner.fired += 1;
    inner.skipped += dropped;
    inner.log.push_front(fire);
    while inner.log.len() > LOG_KEEP {
        inner.log.pop_back();
    }
}

/// 只是"多发了一次触发，什么都没发生"的记账。
fn record_skipped(shared: &Arc<Mutex<Inner>>, n: u64) {
    let mut inner = shared.lock().unwrap();
    inner.skipped += n;
}

/// 保证 `busy` 一定被复位，即使 run 里 panic（AX 层是裸 FFI，不得不防）。
struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow_with(id: &str, combos: &[&str]) -> Flow {
        let mut f = Flow::new(id, id);
        f.triggers = combos
            .iter()
            .map(|c| Trigger::Hotkey {
                combo: (*c).to_string(),
            })
            .collect();
        f
    }

    #[test]
    fn requests_use_flow_id_and_index() {
        let flows = vec![flow_with("demo", &["cmd+shift+r", "cmd+alt+t"])];
        let reqs = HotkeyService::requests(&flows);
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].id, "demo#0");
        assert_eq!(reqs[1].combo, "cmd+alt+t");
    }

    #[test]
    fn requests_skip_non_hotkey_triggers() {
        let mut f = Flow::new("x", "x");
        f.triggers = vec![
            Trigger::Manual,
            Trigger::Schedule {
                cron: "0 9 * * *".into(),
            },
            Trigger::Hotkey { combo: "cmd+k".into() },
        ];
        let reqs = HotkeyService::requests(&[f]);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].id, "x#2");
    }

    #[test]
    fn start_without_triggers_fails_loudly() {
        let service = HotkeyService::new();
        let ctx = crate::state::RunCtx {
            ax: Arc::new(macrpa_ax::NativeAxEngine::new()),
            ocr: Arc::new(macrpa_platform::NativeOcr),
            flows: Arc::new(Mutex::new(vec![Flow::new("a", "a")])),
            runs: Arc::new(Mutex::new(Vec::new())),
            data_dir: std::env::temp_dir(),
            cancel: Arc::new(crate::cancel::CancelRegistry::default()),
            debug: Arc::new(crate::debug::DebugRegistry::default()),
            notify: None,
        };
        let err = service.start(ctx).unwrap_err();
        assert!(err.contains("没有任何热键触发器"), "{err}");
        assert!(!service.is_running());
    }

    #[test]
    fn stop_is_idempotent() {
        let service = HotkeyService::new();
        service.stop();
        assert!(!service.is_running());
        let (running, fired, skipped, err, log) = service.snapshot();
        assert!(!running);
        assert_eq!((fired, skipped, log.len()), (0, 0, 0));
        assert!(err.is_none());
    }

    #[test]
    fn autostart_defaults_off_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("macrpa-hk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!autostart(&dir), "默认不自动常驻");
        set_autostart(&dir, true).unwrap();
        assert!(autostart(&dir));
        set_autostart(&dir, false).unwrap();
        assert!(!autostart(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
