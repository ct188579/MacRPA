//! 调试登记表：`flow_id → Debugger`。
//!
//! 引擎只认一个 `Arc<Debugger>`（见 `RunOptions::debug`），而界面要能
//! **按流程 id** 问三件事：停在哪了、变量是什么、放它走。这里就是那张表。
//!
//! 和 [`crate::cancel`] 的区别：那里管"要不要停"，这里管"停下来之后怎么办"。
//! 两者都是"同一流程一份"，也都由 RAII guard 注销，避免流程跑完后界面还在轮询
//! 一个已经不存在的运行。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use macrpa_core::debug::Debugger;
use macrpa_core::value::Value;
use serde::Serialize;

#[derive(Default)]
pub struct DebugRegistry {
    runs: Mutex<HashMap<String, Arc<Debugger>>>,
}

impl DebugRegistry {
    /// 登记一次带调试的运行。
    ///
    /// 不在这里拒绝重复：并发控制已经由 `CancelRegistry` 做了一次，
    /// 两个表各自再判一次只会让错误信息互相打架。
    pub fn begin(
        self: &Arc<Self>,
        flow_id: &str,
        breakpoints: Vec<macrpa_core::debug::Breakpoint>,
        pause_on_start: bool,
    ) -> DebugHandle {
        let dbg = Arc::new(Debugger::new(breakpoints, pause_on_start));
        self.runs
            .lock()
            .unwrap()
            .insert(flow_id.to_string(), dbg.clone());
        DebugHandle {
            reg: self.clone(),
            flow_id: flow_id.to_string(),
            dbg,
        }
    }

    pub fn get(&self, flow_id: &str) -> Option<Arc<Debugger>> {
        self.runs.lock().unwrap().get(flow_id).cloned()
    }

    /// 当前暂停状态。没在跑 / 没暂停都返回 `paused: false`，
    /// 界面可以无脑每秒轮询，不需要先判断"有没有这条流程"。
    pub fn paused(&self, flow_id: &str) -> PausedView {
        match self.get(flow_id) {
            Some(dbg) => PausedView {
                paused: dbg.is_paused(),
                node_id: dbg.paused_at(),
                variables: dbg.variables(),
            },
            None => PausedView::default(),
        }
    }

    /// 放行。`step = true` 表示"单步"（下一个节点边界再停）。
    /// 返回 false = 现在没有暂停中的运行。
    pub fn resume(&self, flow_id: &str, step: bool) -> bool {
        self.get(flow_id).is_some_and(|d| d.resume(step))
    }

    /// 停止。`true` = 确实有一个线程正卡在断点上，已经被放走。
    pub fn cancel(&self, flow_id: &str) -> bool {
        self.get(flow_id).is_some_and(|d| d.cancel())
    }
}

/// 暂停快照。字段名直接给前端用，不额外套一层。
#[derive(Debug, Clone, Default, Serialize)]
pub struct PausedView {
    pub paused: bool,
    /// 停在哪个节点**之前**（该节点还没执行）
    pub node_id: Option<String>,
    /// 停下来那一刻的上下文变量
    pub variables: HashMap<String, Value>,
}

/// 一次调试运行的凭证。析构即注销。
pub struct DebugHandle {
    reg: Arc<DebugRegistry>,
    flow_id: String,
    dbg: Arc<Debugger>,
}

impl DebugHandle {
    /// 传给 `RunOptions::debug`。
    pub fn debugger(&self) -> Arc<Debugger> {
        self.dbg.clone()
    }
}

impl Drop for DebugHandle {
    fn drop(&mut self) {
        // 只摘自己那一条（同 CancelRegistry 的理由）
        let mut map = self.reg.runs.lock().unwrap();
        if let Some(cur) = map.get(&self.flow_id) {
            if Arc::ptr_eq(cur, &self.dbg) {
                map.remove(&self.flow_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_registers_and_unregisters() {
        let reg = Arc::new(DebugRegistry::default());
        {
            let h = reg.begin("f1", vec![macrpa_core::debug::Breakpoint::plain("n1")], false);
            assert!(reg.get("f1").is_some());
            assert!(!reg.paused("f1").paused);
            assert!(h
                .debugger()
                .breakpoints()
                .iter()
                .any(|b| b.node_id == "n1"));
        }
        assert!(reg.get("f1").is_none());
        // 流程跑完之后轮询不该报错，只是"没在暂停"
        assert!(!reg.paused("f1").paused);
        assert!(!reg.resume("f1", false));
    }

    #[test]
    fn resume_without_a_pause_returns_false() {
        let reg = Arc::new(DebugRegistry::default());
        let _h = reg.begin("f1", vec![macrpa_core::debug::Breakpoint::plain("n1")], false);
        assert!(!reg.resume("f1", false));
        assert!(!reg.cancel("f1"));
        assert!(!reg.resume("没这条", true));
    }
}
