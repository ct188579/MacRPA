//! 运行中止登记表。
//!
//! 引擎只认一个 `Arc<AtomicBool>`（见 `RunOptions::cancel`），但界面需要回答两个
//! 问题："这条流程现在在跑吗？"和"点了停止到底有没有人在听？"。所以这里维护
//! `flow_id → 中止标志` 的映射：
//!
//! - `begin()` 登记一次运行，**同一流程并发第二次直接拒绝**。两条流程同时操作同一批
//!   窗口，结果一定是互相抢焦点、各点一半——比报错难查得多。
//! - `end()` 由 [`RunGuard`] 的 `Drop` 负责。漏掉 `end()` 会让该流程永远"正在运行"，
//!   所以不提供裸接口。
//! - `cancel()` 只置标志，不等线程结束：引擎在下一个节点边界才会退出（协作式中止）。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct CancelRegistry {
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl CancelRegistry {
    /// 登记一次运行。同一流程已在跑时返回错误（含"在跑"这件事本身）。
    pub fn begin(self: &Arc<Self>, flow_id: &str) -> Result<RunGuard, String> {
        let mut map = self.running.lock().unwrap();
        if map.contains_key(flow_id) {
            return Err("这条流程已经在运行，等它结束或先点停止".into());
        }
        let flag = Arc::new(AtomicBool::new(false));
        map.insert(flow_id.to_string(), flag.clone());
        Ok(RunGuard {
            reg: self.clone(),
            flow_id: flow_id.to_string(),
            flag,
        })
    }

    /// 请求中止。返回 false = 没有这条流程的运行记录（可能已经跑完了）。
    ///
    /// 已经结束的运行会先被 `Drop` 摘掉，所以"点了停止没反应"和"点晚了"在这里
    /// 能区分开：前者返回 false，界面可以提示"已经结束了"。
    pub fn cancel(&self, flow_id: &str) -> bool {
        match self.running.lock().unwrap().get(flow_id) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// 正在跑的流程 id。前端刷新时用得上（比如重开窗口后仍显示"运行中"）。
    pub fn running(&self) -> Vec<String> {
        self.running.lock().unwrap().keys().cloned().collect()
    }
}

/// 一次运行的登记凭证。析构即注销。
pub struct RunGuard {
    reg: Arc<CancelRegistry>,
    flow_id: String,
    flag: Arc<AtomicBool>,
}

impl RunGuard {
    /// 传给 `RunOptions::cancel`。
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        // 只摘自己那一条：万一（理论上不会）有别的运行顶替了同 id 的记录，
        // 直接 remove(flow_id) 会把别人的标志也摘掉。
        let mut map = self.reg.running.lock().unwrap();
        if let Some(cur) = map.get(&self.flow_id) {
            if Arc::ptr_eq(cur, &self.flag) {
                map.remove(&self.flow_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_run_of_same_flow_is_rejected() {
        let reg = Arc::new(CancelRegistry::default());
        let guard = reg.begin("f1").unwrap();
        let err = match reg.begin("f1") {
            Ok(_) => panic!("同一条流程不该能并发跑第二次"),
            Err(e) => e,
        };
        assert!(err.contains("已经在运行"), "{err}");
        // 别的流程不受影响
        assert!(reg.begin("f2").is_ok());
        drop(guard);
    }

    #[test]
    fn cancel_sets_the_flag_and_reports_whether_it_hit() {
        let reg = Arc::new(CancelRegistry::default());
        let guard = reg.begin("f1").unwrap();
        assert!(reg.cancel("f1"));
        assert!(guard.flag().load(Ordering::Relaxed));
        assert!(!reg.cancel("没这条"));
    }

    #[test]
    fn guard_drop_unregisters() {
        let reg = Arc::new(CancelRegistry::default());
        {
            let _g = reg.begin("f1").unwrap();
            assert_eq!(reg.running(), vec!["f1".to_string()]);
        }
        assert!(reg.running().is_empty());
        // 注销后可以重新跑
        assert!(reg.begin("f1").is_ok());
    }
}
