//! 定时任务：把流程触发器安装成 launchd LaunchAgent。
//!
//! 两条硬约束（写在 `macrpa-platform::scheduler` 里，这里只是执行）：
//! 1. 必须是 LaunchAgent（`~/Library/LaunchAgents`），Daemon 没有 GUI 会话，AX 调用必然失败。
//! 2. TCC 权限归因到二进制路径，所以 `ProgramArguments[0]` 用 `current_exe()`，
//!    分发时必须固定安装路径并原地替换，否则升级后定时任务会静默全部失败。

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::State;

use macrpa_core::engine::{Engine, RunOptions, RunStatus, StepStatus};
use macrpa_core::flow::Flow;
use macrpa_platform::scheduler::{CronSpec, LaunchdJob};

use crate::state::AppState;
use crate::trigger;

#[derive(Debug, Clone, Serialize)]
pub struct ScheduleInfo {
    pub flow_id: String,
    pub flow_name: String,
    pub index: usize,
    pub kind: String,
    pub summary: String,
    /// 同 `summary`，英文版；前端按界面语言二选一
    pub summary_en: String,
    pub schedulable: bool,
    /// 不支持的触发器给原因，前端直接显示
    pub reason: Option<String>,
    /// 同 `reason`，英文版
    pub reason_en: Option<String>,
    pub label: String,
    pub plist_path: String,
    pub plist_exists: bool,
    pub installed: bool,
}

/// cron 表达式 → 人话，供输入框实时提示。
#[tauri::command]
pub fn describe_cron(expr: String) -> Result<String, String> {
    CronSpec::parse(&expr)
        .map(|c| c.describe())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_schedules(state: State<'_, AppState>) -> Vec<ScheduleInfo> {
    let exe = current_exe();
    let logs = state.data_dir.join("logs");
    let flows = state.flows.lock().unwrap().clone();
    let mut out = Vec::new();

    for flow in &flows {
        for (i, t) in flow.triggers.iter().enumerate() {
            let schedulable = trigger::is_schedulable(t);
            let reason = trigger::to_schedule_kind(t).err();
            let reason_en = reason.as_ref().map(|_| trigger::reason_en(t));

            let (label, plist_path, plist_exists, installed) = if schedulable {
                match job_for(&exe, &logs, flow, i) {
                    Ok(job) => {
                        let p = job.plist_path();
                        let exists = p.exists();
                        // `is_loaded` 要 spawn 一次 `launchctl print`；没有 plist 时
                        // 必然没加载，省掉这次子进程，列表刷新才不至于卡顿。
                        let loaded = exists && job.is_loaded();
                        (
                            job.label.clone(),
                            p.to_string_lossy().to_string(),
                            exists,
                            loaded,
                        )
                    }
                    Err(_) => (String::new(), String::new(), false, false),
                }
            } else {
                (String::new(), String::new(), false, false)
            };

            out.push(ScheduleInfo {
                flow_id: flow.id.clone(),
                flow_name: flow.name.clone(),
                index: i,
                kind: trigger::kind(t).to_string(),
                summary: trigger::summary(t),
                summary_en: trigger::summary_en(t),
                schedulable,
                reason,
                reason_en,
                label,
                plist_path,
                plist_exists,
                installed,
            });
        }
    }
    out
}

#[tauri::command]
pub fn preview_schedule(
    state: State<'_, AppState>,
    flow_id: String,
    index: usize,
) -> Result<String, String> {
    let flow = find_flow(&state, &flow_id)?;
    let job = job_for(&current_exe(), &state.data_dir.join("logs"), &flow, index)?;
    Ok(job.render())
}

#[tauri::command]
pub fn install_schedule(
    state: State<'_, AppState>,
    flow_id: String,
    index: usize,
) -> Result<ScheduleInfo, String> {
    let flow = find_flow(&state, &flow_id)?;
    let job = job_for(&current_exe(), &state.data_dir.join("logs"), &flow, index)?;
    let path = job.install().map_err(|e| e.to_string())?;

    Ok(ScheduleInfo {
        flow_id: flow.id.clone(),
        flow_name: flow.name.clone(),
        index,
        kind: trigger::kind(&flow.triggers[index]).to_string(),
        summary: trigger::summary(&flow.triggers[index]),
        summary_en: trigger::summary_en(&flow.triggers[index]),
        schedulable: true,
        reason: None,
        reason_en: None,
        label: job.label.clone(),
        plist_path: path.to_string_lossy().to_string(),
        plist_exists: true,
        installed: job.is_loaded(),
    })
}

#[tauri::command]
pub fn uninstall_schedule(
    state: State<'_, AppState>,
    flow_id: String,
    index: usize,
) -> Result<(), String> {
    let flow = find_flow(&state, &flow_id)?;
    let job = job_for(&current_exe(), &state.data_dir.join("logs"), &flow, index)?;
    job.uninstall().map_err(|e| e.to_string())
}

/// 立刻按"定时任务的方式"跑一次，验证真的能跑通（不用等到点上）。
///
/// 走的是和 launchd 触发完全相同的执行路径，只是不落 plist；
/// 区别仅在于这里复用当前进程的 AppState，跑完立刻能在界面看到历史。
#[tauri::command]
pub async fn run_schedule_now(
    state: State<'_, AppState>,
    flow_id: String,
) -> Result<String, String> {
    let flow = find_flow(&state, &flow_id)?;
    let ax = state.ax.clone();
    let ocr = state.ocr.clone();
    let ai = crate::settings::ai_config(&state.data_dir);
    let mcp = crate::mcp::engine_config(&state.data_dir);
    let mail = crate::email::engine_config(&state.data_dir);
    let bark = crate::settings::bark_config(&state.data_dir);
    let webhooks = crate::settings::webhook_channels(&state.data_dir);
    // 百度翻译凭证：定时跑的流程里可能有翻译节点
    let baidu = crate::settings::baidu_config(&state.data_dir);
    // 自定义节点同样从数据目录读：定时跑的流程里也可能有用户自定义的节点
    let custom_nodes = crate::custom_nodes::engine_config(&state.data_dir);
    // 定时跑的流程也可能调子流程，同样要带上整个流程库
    let subs = state.flows.lock().unwrap().clone();
    // 同一条流程不允许两处同时跑（手动跑着又点"立刻跑一次"）
    let guard = state.cancel.begin(&flow_id)?;
    let cancel = guard.flag();
    // 定时任务同样带全局变量：无人值守时更依赖它（账号、目录都在这里）
    let globals = crate::globals::values(&state.data_dir);

    let report = tauri::async_runtime::spawn_blocking(move || {
        let engine = Engine::new(
            ax.as_ref(),
            RunOptions {
                ai,
                mcp,
                email: mail,
                bark,
                webhooks,
                baidu,
                custom_nodes,
                sub_flows: subs,
                cancel: Some(cancel),
                ..Default::default()
            },
        )
        .with_ocr(ocr.as_ref())
        .with_browser(&macrpa_platform::WsBrowserDriver)
        .with_capture(&macrpa_platform::NativeCapturer)
        .with_vars(globals);
        engine.run(&flow)
    })
    .await
    .map_err(|e| format!("执行线程异常: {e}"))?;

    let failed = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .count();
    let summary = format!(
        "{} · {} 步（失败 {}）· {} ms",
        match report.status {
            RunStatus::Completed => "成功",
            RunStatus::Failed => "失败",
            RunStatus::Paused => "已暂停",
            RunStatus::Cancelled => "已中止",
        },
        report.steps.len(),
        failed,
        report.duration_ms
    );
    state.record_run(report);
    Ok(summary)
}

// ---------------------------------------------------------------- 内部

fn find_flow(state: &State<'_, AppState>, id: &str) -> Result<Flow, String> {
    state
        .flows
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.id == id)
        .cloned()
        .ok_or_else(|| format!("流程 {id} 不存在"))
}

fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("/Applications/MacRPA.app/Contents/MacOS/MacRPA"))
}

fn job_for(
    exe: &Path,
    logs_dir: &Path,
    flow: &Flow,
    index: usize,
) -> Result<LaunchdJob, String> {
    let t = flow
        .triggers
        .get(index)
        .ok_or_else(|| format!("流程 {} 没有第 {} 个触发器", flow.id, index))?;

    let schedule = trigger::to_schedule_kind(t)?;
    let label = if index == 0 {
        format!("com.macrpa.flow.{}", flow.id)
    } else {
        format!("com.macrpa.flow.{}.{}", flow.id, index)
    };

    let mut job = LaunchdJob::new(label, exe, schedule);
    job.args = vec!["--run-flow".into(), flow.id.clone()];
    job.env.insert("MACRPA_HEADLESS".into(), "1".into());
    job.stdout_path = Some(logs_dir.join(format!("{}.out.log", flow.id)));
    job.stderr_path = Some(logs_dir.join(format!("{}.err.log", flow.id)));
    Ok(job)
}
