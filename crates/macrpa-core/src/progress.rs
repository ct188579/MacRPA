//! 运行进度：让界面"看见"流程走到哪了。
//!
//! 和 [`crate::debug::Debugger`] 分开是有意的：
//!
//! - 调试器是**阻塞**的——命中才停，停下就等人，语义是"停在哪等我"；
//! - 进度是**纯观测**的——每个节点进出各写一次，不改变执行，语义是"现在走到哪"。
//!
//! 混成一个东西会让"我不调试但想看跑到哪"变成"必须开调试才会停下"，
//! 那是反的。所以进度独立、永远开启，代价只是每个节点两次加锁。
//!
//! 写进去的只是节点 id：界面按 id 找到画布上的卡片高亮，
//! 引擎不需要知道界面长什么样，也不需要知道节点标题。

use std::fmt;
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;

/// 一次运行的可观测快照。字段名走 snake_case，前端 `RunProgress` 直接对上。
#[derive(Debug, Clone, Default, Serialize)]
pub struct ProgressView {
    /// 正在执行的节点 id。两个节点之间会短暂为 `None`
    pub current: Option<String>,
    /// 已经跑完的节点 id，按完成顺序。循环里同一个节点会出现多次
    pub done: Vec<String>,
    /// 失败的节点 id。`None` = 还没失败
    pub failed: Option<String>,
    /// 这次运行已经结束（成功 / 失败 / 中止都算）
    pub finished: bool,
}

#[derive(Default)]
struct State {
    current: Option<String>,
    done: Vec<String>,
    failed: Option<String>,
    finished: bool,
}

/// 一条流程一次运行共用的进度板。
///
/// 用互斥量而不是 channel：界面是**轮询**的（见 `run_progress` 命令），
/// 最新状态才有意义，中间那一串事件没人要。channel 还要考虑"没人收就堆积"。
pub struct Progress {
    state: Mutex<State>,
}

impl fmt::Debug for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // RunOptions 派生了 Debug，这里不能把整个 done 列表打出来
        let st = self.lock();
        f.debug_struct("Progress")
            .field("current", &st.current)
            .field("done", &st.done.len())
            .field("finished", &st.finished)
            .finish()
    }
}

impl Progress {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
        }
    }

    /// 锁中毒也要能用：进度板坏了不该让流程跑不下去。
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 开始执行某个节点。
    pub fn enter(&self, node_id: &str) {
        let mut st = self.lock();
        st.current = Some(node_id.to_string());
    }

    /// 某个节点执行结束。`ok = false` 时记成失败节点。
    pub fn leave(&self, node_id: &str, ok: bool) {
        let mut st = self.lock();
        // 只在还是自己时清空：循环回到同一个节点、或子流程结束时，
        // 别的节点的 `enter` 可能已经把它顶掉了
        if st.current.as_deref() == Some(node_id) {
            st.current = None;
        }
        if ok {
            st.done.push(node_id.to_string());
        } else if st.failed.is_none() {
            st.failed = Some(node_id.to_string());
        }
        // 500 步上限下最坏也就 500 条 id，不需要裁剪
    }

    /// 整条流程结束（成功 / 失败 / 中止）。
    pub fn finish(&self) {
        let mut st = self.lock();
        st.current = None;
        st.finished = true;
    }

    pub fn view(&self) -> ProgressView {
        let st = self.lock();
        ProgressView {
            current: st.current.clone(),
            done: st.done.clone(),
            failed: st.failed.clone(),
            finished: st.finished,
        }
    }
}

impl Default for Progress {
    fn default() -> Self {
        Self::new()
    }
}

/// 作用域结束时把进度板标成"已结束"。
///
/// 单独一个类型而不是在 `run()` 末尾写一行：`run()` 有多个提前返回分支，
/// 漏一个界面就会永远停在"运行中"——这种错只在特定失败路径上出现，
/// 手测很难覆盖。交给 Drop 就只有一处需要正确。
pub struct FinishOnDrop(Option<std::sync::Arc<Progress>>);

impl FinishOnDrop {
    pub fn new(p: Option<std::sync::Arc<Progress>>) -> Self {
        Self(p)
    }
}

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        if let Some(p) = self.0.as_ref() {
            p.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_and_leave_track_current() {
        let p = Progress::new();
        p.enter("a");
        assert_eq!(p.view().current.as_deref(), Some("a"));
        p.leave("a", true);
        let v = p.view();
        assert_eq!(v.current, None);
        assert_eq!(v.done, vec!["a".to_string()]);
        assert!(!v.finished);
    }

    #[test]
    fn failure_is_recorded_once() {
        let p = Progress::new();
        p.enter("a");
        p.leave("a", false);
        p.enter("b");
        p.leave("b", false);
        let v = p.view();
        assert_eq!(v.failed.as_deref(), Some("a"), "只记第一个失败点");
        assert!(v.done.is_empty(), "失败的不算跑完");
    }

    #[test]
    fn finish_clears_current() {
        let p = Progress::new();
        p.enter("a");
        p.finish();
        let v = p.view();
        assert_eq!(v.current, None);
        assert!(v.finished);
    }

    #[test]
    fn stale_leave_does_not_clear_newer_current() {
        let p = Progress::new();
        p.enter("a");
        // 子流程/循环里可能先 enter 了别的节点，再回来 leave 老的
        p.enter("b");
        p.leave("a", true);
        assert_eq!(p.view().current.as_deref(), Some("b"));
    }

    #[test]
    fn empty_view_is_neutral() {
        let v = Progress::new().view();
        assert_eq!(v.current, None);
        assert_eq!(v.failed, None);
        assert!(!v.finished);
        assert!(v.done.is_empty());
    }
}
