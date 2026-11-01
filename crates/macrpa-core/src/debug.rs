//! 断点与单步。
//!
//! 引擎在**每个节点执行之前**调用 [`Debugger::hit`]：
//! 没命中断点就直接返回 `Continue`（零开销，只是读一次锁），
//! 命中了就**阻塞**在这个函数里，直到界面点「继续」「单步」或「停止」。
//!
//! 为什么是阻塞而不是"停下 + 重新从断点起跑"：
//!
//! - 重新起跑会把上游节点的副作用再做一遍（点过的按钮再点一次），
//!   而且上下文变量全丢——两者都让调试比不调试更危险。
//! - 引擎本来就跑在 `spawn_blocking` 的后台线程里，阻塞它不占界面线程。
//!   这和 §15 的中止是同一套思路：状态放在共享句柄里，引擎在**边界**读。
//!
//! 断点有四种形态（可以叠加，`log` 优先级最高）：
//! - 普通断点：到达就停；
//! - 条件断点（`condition`）：表达式为真才停——循环里只关心第 50 轮时，
//!   条件断点把"点到第 50 次继续"变成"自动跳过前 49 次"；
//! - 命中计数（`hit_target`）：第 N 次到达才停；
//! - 日志断点（`log`）：**不暂停**，只在运行日志里写一行——想看循环
//!   每一轮的变量又不想点一百次「继续」，就是它。
//!
//! 暂停期间界面可以改变量（`edit_var`）：改的值在**放行时**写回引擎的
//! 变量表——不是立刻写，因为引擎线程此刻还持着 `vars` 的读引用，
//! 放行瞬间由 `hit` 的返回值把修改带回去，借用关系自然理顺。
//!
//! 局限：断点粒度是"节点"，没法停在节点内部的某一次重试上。
//! 停下来时正在执行的那一次 `curl` / CDP 请求也不会被打断（见 `Engine::cancelled`）。

use std::collections::HashMap;
use std::fmt;
use std::sync::{Condvar, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::value::Value;

/// 一个断点的完整定义。`node_id` 是主键；其余留空 = 普通断点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breakpoint {
    pub node_id: String,
    /// 条件表达式（`$i >= 50`）。求值报错按"命中"处理——调试器宁可多停，
    /// 条件写错导致永远不停才是事故。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// 第 N 次到达才停；None = 每次都停
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_target: Option<u32>,
    /// 日志断点：到达时写这行进运行日志，**不停**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

impl Breakpoint {
    /// 旧数据（localStorage 里只是 id 数组）和前端快速打点用的最小构造。
    pub fn plain(node_id: &str) -> Self {
        Self {
            node_id: node_id.to_string(),
            condition: None,
            hit_target: None,
            log: None,
        }
    }
}

/// 命中断点后引擎该干什么。
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// 继续执行当前节点
    Continue,
    /// 日志断点：把这行写进运行日志，然后继续（不暂停）
    Log(String),
    /// 暂停结束（带着暂停期间用户改过的变量；没改就是空表）
    Paused(Vec<(String, Value)>),
    /// 用户按了停止
    Cancel,
}

#[derive(Default)]
struct State {
    /// 正卡在断点上等人
    waiting: bool,
    /// 单步：下一个节点边界也要停
    stepping: bool,
    /// 停在哪
    at: Option<String>,
    /// 停下来那一刻的变量快照
    vars: HashMap<String, Value>,
    /// 暂停期间用户按了停止
    cancelled: bool,
    /// 暂停期间用户改的变量。放行时由 hit 带回引擎（见 [`Decision::Paused`]）
    pending_edits: Vec<(String, Value)>,
    /// 每个断点的累计命中次数（键 = node_id）
    hits: HashMap<String, u32>,
}

/// 一次运行的调试控制面。
///
/// 由调用方用 `Arc` 持有：引擎读它，命令层（`debug_resume` / `debug_state`）写它。
pub struct Debugger {
    breakpoints: Vec<Breakpoint>,
    state: Mutex<State>,
    wake: Condvar,
}

impl fmt::Debug for Debugger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // RunOptions 派生了 Debug，这里不能把整个状态机打出来（还带用户变量）
        let st = self.lock();
        f.debug_struct("Debugger")
            .field("breakpoints", &self.breakpoints)
            .field("waiting", &st.waiting)
            .field("at", &st.at)
            .finish()
    }
}

impl Debugger {
    /// `pause_on_start` = 从第一个节点之前就停（界面上的「单步运行」）。
    pub fn new(breakpoints: Vec<Breakpoint>, pause_on_start: bool) -> Self {
        Self {
            breakpoints,
            state: Mutex::new(State {
                stepping: pause_on_start,
                ..Default::default()
            }),
            wake: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // 断点线程被 panic 打断时锁会中毒；中毒后仍然要能恢复运行，
        // 否则用户只能杀进程。这里直接取回内部值。
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn breakpoints(&self) -> &[Breakpoint] {
        &self.breakpoints
    }

    /// 到达节点边界。
    ///
    /// `eval` 由引擎提供：求条件表达式的真假（拿不到引擎时传 `|_| None`，
    /// 条件断点一律按"命中"处理）。`vars` 只在真的停下来时才被克隆。
    pub fn hit(
        &self,
        node_id: &str,
        vars: &HashMap<String, Value>,
        eval: &dyn Fn(&str) -> Option<bool>,
    ) -> Decision {
        let mut st = self.lock();
        if st.cancelled {
            return Decision::Cancel;
        }
        let bp = self.breakpoints.iter().find(|b| b.node_id == node_id);
        let is_bp = bp.is_some();
        if !st.stepping && !is_bp {
            return Decision::Continue;
        }

        if let Some(b) = bp {
            let hits = st.hits.entry(node_id.to_string()).or_insert(0);
            *hits += 1;
            let n = *hits;
            // 日志断点优先：不暂停，写日志走人
            if let Some(msg) = &b.log {
                return Decision::Log(msg.clone());
            }
            // 命中计数：没到第 N 次不停
            if let Some(target) = b.hit_target {
                if n < target {
                    return Decision::Continue;
                }
            }
            // 条件断点：表达式为假不停（求值报错按命中处理——宁可多停）
            if let Some(cond) = &b.condition {
                if eval(cond) == Some(false) {
                    return Decision::Continue;
                }
            }
        }

        // 单步只消费一次：重新执行当前节点。若不在这里清掉，
        // 用户点「继续」后还会在下一个节点停住（等于单步永远关不掉）。
        st.stepping = false;
        st.waiting = true;
        st.at = Some(node_id.to_string());
        st.vars = vars.clone();

        while st.waiting && !st.cancelled {
            st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        st.waiting = false;

        if st.cancelled {
            return Decision::Cancel;
        }
        Decision::Paused(std::mem::take(&mut st.pending_edits))
    }

    /// 界面点了「继续」（`step = false`）或「单步」（`step = true`）。
    ///
    /// 返回 `false` = 当前没有暂停中的运行（多半是刚跑完，或根本没开调试）。
    pub fn resume(&self, step: bool) -> bool {
        let mut st = self.lock();
        if !st.waiting {
            return false;
        }
        st.waiting = false;
        st.stepping = step;
        st.at = None;
        drop(st);
        self.wake.notify_all();
        true
    }

    /// 暂停期间改一个变量。下次放行时生效（见 [`Decision::Paused`]）。
    ///
    /// 返回 `false` = 当前没在暂停（界面按钮应该灰着，这是兜底）。
    pub fn edit_var(&self, name: &str, value: Value) -> bool {
        let mut st = self.lock();
        if !st.waiting {
            return false;
        }
        // 同名变量重复改：以后一次为准
        st.pending_edits.retain(|(k, _)| k != name);
        // 立刻反映到快照：界面的变量表是轮询快照的，改完马上要能看见
        st.vars.insert(name.to_string(), value.clone());
        st.pending_edits.push((name.to_string(), value));
        true
    }

    /// 暂停期间按了停止。返回 `true` = 确实有线程在等，已经被放走。
    pub fn cancel(&self) -> bool {
        let mut st = self.lock();
        let was_waiting = st.waiting;
        st.cancelled = true;
        st.waiting = false;
        drop(st);
        // 无条件唤醒：可能刚好在"设置 waiting 之前"进来，
        // 那一侧会在 `hit` 开头的 cancelled 检查里直接返回。
        self.wake.notify_all();
        was_waiting
    }

    pub fn is_paused(&self) -> bool {
        self.lock().waiting
    }

    pub fn paused_at(&self) -> Option<String> {
        let st = self.lock();
        if st.waiting {
            st.at.clone()
        } else {
            None
        }
    }

    /// 暂停时的变量快照。没暂停就返回空。
    pub fn variables(&self) -> HashMap<String, Value> {
        let st = self.lock();
        if st.waiting {
            st.vars.clone()
        } else {
            HashMap::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::Str(v.to_string())))
            .collect()
    }

    fn no_eval(_: &str) -> Option<bool> {
        None
    }

    /// 会在 hit() 里暂停的测试用：后台线程等到暂停就自动放行。
    /// hit 的 `Paused` 只有在有人 resume 之后才会返回——同步调用等
    /// Paused 等于等自己，必须有个旁路放行者。
    fn auto_resume(dbg: &Arc<Debugger>) {
        let d2 = dbg.clone();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !d2.is_paused() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            d2.resume(false);
        });
    }

    #[test]
    fn no_breakpoint_never_blocks() {
        let dbg = Debugger::new(vec![], false);
        assert_eq!(dbg.hit("a", &vars(&[]), &no_eval), Decision::Continue);
        assert!(!dbg.is_paused());
    }

    #[test]
    fn breakpoint_blocks_until_resume() {
        let dbg = Arc::new(Debugger::new(vec![Breakpoint::plain("n2")], false));
        let worker = {
            let dbg = dbg.clone();
            std::thread::spawn(move || dbg.hit("n2", &vars(&[("x", "1")]), &no_eval))
        };

        // 等它真的停下来（最多 1 秒）
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !dbg.is_paused() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(dbg.is_paused(), "断点没有停住");
        assert_eq!(dbg.paused_at().as_deref(), Some("n2"));
        assert_eq!(
            dbg.variables().get("x"),
            Some(&Value::Str("1".into())),
            "暂停时应能读到变量快照"
        );

        assert!(dbg.resume(false));
        assert_eq!(worker.join().unwrap(), Decision::Paused(vec![]));
        assert!(!dbg.is_paused());
    }

    #[test]
    fn resume_with_step_stops_again_on_next_node() {
        let dbg = Arc::new(Debugger::new(vec![Breakpoint::plain("n1")], false));
        let worker = {
            let dbg = dbg.clone();
            std::thread::spawn(move || {
                let first = dbg.hit("n1", &vars(&[]), &no_eval);
                let second = dbg.hit("n2", &vars(&[]), &no_eval);
                (first, second)
            })
        };

        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !dbg.is_paused() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(dbg.resume(true), "单步应当唤醒");
        // 单步后应当停在下一个节点
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while dbg.paused_at().as_deref() != Some("n2") && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dbg.paused_at().as_deref(), Some("n2"));
        assert!(dbg.resume(false));

        let (first, second) = worker.join().unwrap();
        assert_eq!(first, Decision::Paused(vec![]));
        assert_eq!(second, Decision::Paused(vec![]));
    }

    #[test]
    fn pause_on_start_stops_before_the_first_node() {
        let dbg = Arc::new(Debugger::new(vec![], true));
        let worker = {
            let dbg = dbg.clone();
            std::thread::spawn(move || dbg.hit("entry", &vars(&[]), &no_eval))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !dbg.is_paused() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dbg.paused_at().as_deref(), Some("entry"));
        dbg.resume(false);
        assert_eq!(worker.join().unwrap(), Decision::Paused(vec![]));
        // 单步标志被消费掉了，下一个节点不再停
        assert_eq!(dbg.hit("next", &vars(&[]), &no_eval), Decision::Continue);
    }

    #[test]
    fn cancel_releases_a_paused_worker() {
        let dbg = Arc::new(Debugger::new(vec![Breakpoint::plain("n1")], false));
        let worker = {
            let dbg = dbg.clone();
            std::thread::spawn(move || dbg.hit("n1", &vars(&[]), &no_eval))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !dbg.is_paused() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(dbg.cancel(), "应当有线程在等");
        assert_eq!(worker.join().unwrap(), Decision::Cancel);
        // 取消之后继续跑也只会得到 Cancel，不会再停
        assert_eq!(dbg.hit("n2", &vars(&[]), &no_eval), Decision::Cancel);
    }

    #[test]
    fn resume_without_pause_is_a_noop() {
        let dbg = Debugger::new(vec![], false);
        assert!(!dbg.resume(false));
        assert!(!dbg.resume(true));
        assert!(!dbg.cancel());
        assert!(dbg.variables().is_empty());
    }

    // ---- 条件断点 ----

    #[test]
    fn conditional_breakpoint_skips_false_evaluations() {
        let dbg: Arc<Debugger> = Arc::new(Debugger::new(
            vec![Breakpoint {
                node_id: "n".into(),
                condition: Some("$i >= 3".into()),
                hit_target: None,
                log: None,
            }],
            false,
        ));
        let v = |i: &str| vars(&[("i", i)]);
        assert_eq!(
            dbg.hit("n", &v("1"), &|e| Some(e == "$i >= 3" && false)),
            Decision::Continue,
            "条件为假不停"
        );
        // 求值报错（None）按命中处理：调试器宁可多停
        auto_resume(&dbg);
        assert!(matches!(dbg.hit("n", &v("2"), &|_| None), Decision::Paused(_)));
    }

    #[test]
    fn conditional_breakpoint_pauses_on_true() {
        let dbg: Arc<Debugger> = Arc::new(Debugger::new(
            vec![Breakpoint {
                node_id: "n".into(),
                condition: Some("$i == 50".into()),
                hit_target: None,
                log: None,
            }],
            false,
        ));
        assert_eq!(
            dbg.hit("n", &vars(&[("i", "49")]), &|_| Some(false)),
            Decision::Continue
        );
        auto_resume(&dbg);
        assert!(matches!(dbg.hit("n", &vars(&[("i", "50")]), &|_| Some(true)), Decision::Paused(_)));
    }

    // ---- 命中计数 ----

    #[test]
    fn hit_target_only_pauses_on_the_nth_arrival() {
        let dbg: Arc<Debugger> = Arc::new(Debugger::new(
            vec![Breakpoint {
                node_id: "n".into(),
                condition: None,
                hit_target: Some(3),
                log: None,
            }],
            false,
        ));
        assert_eq!(dbg.hit("n", &vars(&[]), &no_eval), Decision::Continue);
        assert_eq!(dbg.hit("n", &vars(&[]), &no_eval), Decision::Continue);
        auto_resume(&dbg);
        assert!(matches!(dbg.hit("n", &vars(&[]), &no_eval), Decision::Paused(_)));
        // 第 4 次又开始照常停（每次都停，除非配条件）——这里验证的是计数不倒退
        auto_resume(&dbg);
        assert!(matches!(dbg.hit("n", &vars(&[]), &no_eval), Decision::Paused(_)));
    }

    // ---- 日志断点 ----

    #[test]
    fn log_breakpoint_emits_and_never_pauses() {
        let dbg = Debugger::new(
            vec![Breakpoint {
                node_id: "n".into(),
                condition: None,
                hit_target: None,
                log: Some("第 N 轮：$i".into()),
            }],
            false,
        );
        for _ in 0..3 {
            assert_eq!(
                dbg.hit("n", &vars(&[("i", "7")]), &no_eval),
                Decision::Log("第 N 轮：$i".into())
            );
        }
        assert!(!dbg.is_paused());
    }

    // ---- 暂停时改变量 ----

    #[test]
    fn paused_edits_flow_back_on_resume() {
        let dbg = Arc::new(Debugger::new(vec![Breakpoint::plain("n")], false));
        let worker = {
            let dbg = dbg.clone();
            std::thread::spawn(move || dbg.hit("n", &vars(&[("x", "old")]), &no_eval))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !dbg.is_paused() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // 改两次同名：以后一次为准；快照立即可见（界面轮询能读到新值）
        assert!(dbg.edit_var("x", Value::Str("mid".into())));
        assert_eq!(dbg.variables().get("x"), Some(&Value::Str("mid".into())));
        assert!(dbg.edit_var("x", Value::Int(42)));
        assert_eq!(dbg.variables().get("x"), Some(&Value::Int(42)));

        assert!(dbg.resume(false));
        let edits = match worker.join().unwrap() {
            Decision::Paused(edits) => edits,
            other => panic!("应当带修改回来：{other:?}"),
        };
        assert_eq!(edits, vec![("x".to_string(), Value::Int(42))]);
    }

    #[test]
    fn edit_var_without_pause_is_rejected() {
        let dbg = Debugger::new(vec![], false);
        assert!(!dbg.edit_var("x", Value::Int(1)));
    }
}
