//! 登录时自动启动 —— 热键常驻的前提。
//!
//! 热键监听靠的是"应用正在运行"：CGEventTap 只在进程活着时存在。
//! 用户关掉窗口、退出应用之后，热键自然失效；而用户期望的是
//! "设一次，以后按 ⌘⇧R 就能跑"。这个模块负责把应用挂到登录项上。
//!
//! ## 为什么是 LaunchAgent 而不是 SMAppService
//!
//! `SMAppService` 是 macOS 13 起的"正道"，但它要求应用在 LaunchServices 里
//! 正常注册、通常还需要有效签名；本项目不签名分发，那条路在用户机器上
//! 会以 `requiresApproval` 或直接报错收场，且失败信息非常含糊。
//!
//! `~/Library/LaunchAgents/*.plist` + `RunAtLoad` 是同一件事的老写法：
//! 不依赖签名、失败原因清楚（`launchctl` 的 stderr 能直接转给用户）。
//! 代价是它出现在「系统设置 → 通用 → 登录项与扩展 → 允许在后台」，
//! 而不是"登录时打开"列表里——功能一样，位置不同。
//!
//! ## 打包版与开发版的分叉
//!
//! - **打包版**：`ProgramArguments` 用 `/usr/bin/open -a /Applications/MacRPA.app`。
//!   走 LaunchServices 启动，进程是"真正的 App"，TCC（辅助功能）按 bundle 归因；
//!   而且 `open` 对已在运行的实例只是激活窗口，天然不会起第二个实例。
//! - **开发版**：可执行文件不在 `.app` 里，只能直接指向 `target/debug/macrpa-app`。
//!   能用，但辅助功能权限归因到这个二进制路径，删掉 target 就失效，
//!   所以状态里标 `dev: true`，界面上会提醒用户。

use std::path::{Path, PathBuf};

use macrpa_platform::scheduler::{LaunchdJob, ScheduleKind};
use serde::Serialize;

/// 与定时任务的 label 区分开：同一个 label 会互相 bootout。
pub const LABEL: &str = "com.macrpa.app.login";

#[derive(Debug, Clone, Serialize)]
pub struct LoginStatus {
    /// 已写入 plist 且 launchd 已加载
    pub enabled: bool,
    /// plist 文件路径（界面上给"手动删"用）
    pub plist: String,
    /// 登录时实际会执行什么（`open -a ...` 或二进制路径）
    pub target: String,
    /// 开发构建（不在 .app 包里）
    pub dev: bool,
    /// 读状态时遇到的问题（比如 launchctl 不可用）
    pub error: Option<String>,
}

/// 从可执行文件路径往上找 `.app` 包。
fn app_bundle(exe: &Path) -> Option<PathBuf> {
    for ancestor in exe.ancestors() {
        if ancestor.extension().and_then(|e| e.to_str()) == Some("app") {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// 组装登录项任务。`exe` 参数只为测试注入，生产走 `current_exe()`。
fn build_job_with(exe: &Path) -> LaunchdJob {
    let (program, args) = match app_bundle(exe) {
        Some(app) => (
            PathBuf::from("/usr/bin/open"),
            vec!["-a".to_string(), app.to_string_lossy().into_owned()],
        ),
        None => (exe.to_path_buf(), Vec::new()),
    };
    LaunchdJob {
        label: LABEL.to_string(),
        program,
        args,
        schedule: ScheduleKind::AtLogin,
        env: Default::default(),
        stdout_path: None,
        stderr_path: None,
        // 登录项必须在图形会话里跑：Aqua 之外的会话没有窗口服务器，
        // 拉起来也做不了 UI 自动化
        limit_load_to_session_type: Some("Aqua".to_string()),
    }
}

fn current_job() -> Result<LaunchdJob, String> {
    let exe = std::env::current_exe().map_err(|e| format!("拿不到当前可执行文件路径：{e}"))?;
    Ok(build_job_with(&exe))
}

pub fn status() -> LoginStatus {
    match current_job() {
        Ok(job) => {
            let plist = job.plist_path();
            // "文件在"不等于"生效"：用户可能用 launchctl bootout 停掉了它，
            // 只看文件会显示"已开启"，而实际登录后什么都不会发生
            let enabled = plist.exists() && job.is_loaded();
            LoginStatus {
                enabled,
                plist: plist.to_string_lossy().into_owned(),
                target: target_of(&job),
                dev: is_dev(),
                error: None,
            }
        }
        Err(e) => LoginStatus {
            enabled: false,
            plist: String::new(),
            target: String::new(),
            dev: true,
            error: Some(e),
        },
    }
}

pub fn set_enabled(on: bool) -> Result<LoginStatus, String> {
    let job = current_job()?;
    if on {
        job.install()
            .map_err(|e| format!("设置登录启动失败：{e}"))?;
    } else {
        job.uninstall()
            .map_err(|e| format!("取消登录启动失败：{e}"))?;
    }
    Ok(status())
}

fn target_of(job: &LaunchdJob) -> String {
    let mut s = job.program.to_string_lossy().into_owned();
    for a in &job.args {
        s.push(' ');
        s.push_str(a);
    }
    s
}

fn is_dev() -> bool {
    std::env::current_exe()
        .map(|exe| app_bundle(&exe).is_none())
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_app_uses_open_so_tcc_attributes_to_the_bundle() {
        let job = build_job_with(Path::new(
            "/Applications/MacRPA.app/Contents/MacOS/MacRPA",
        ));
        assert_eq!(job.program, PathBuf::from("/usr/bin/open"));
        assert_eq!(job.args, vec!["-a", "/Applications/MacRPA.app"]);
        assert!(!is_dev_for(&job));

        let xml = job.render();
        // 登录项的判定就靠这一个 key
        assert!(xml.contains("<key>RunAtLoad</key>\n  <true/>"), "{xml}");
        assert!(xml.contains("<key>Label</key>\n  <string>com.macrpa.app.login</string>"));
        assert!(xml.contains("<key>LimitLoadToSessionType</key>"), "{xml}");
        // 只靠 RunAtLoad，不要掺进定时字段
        assert!(!xml.contains("StartCalendarInterval"), "{xml}");
        assert!(!xml.contains("StartInterval"), "{xml}");
    }

    #[test]
    fn dev_binary_runs_directly_and_is_flagged() {
        let job = build_job_with(Path::new("/Users/me/mac_rpa/target/debug/macrpa-app"));
        assert_eq!(
            job.program,
            PathBuf::from("/Users/me/mac_rpa/target/debug/macrpa-app")
        );
        assert!(job.args.is_empty());
        assert!(is_dev_for(&job));
    }

    #[test]
    fn app_bundle_walks_up_to_the_dot_app() {
        assert_eq!(
            app_bundle(Path::new("/Applications/MacRPA.app/Contents/MacOS/MacRPA")),
            Some(PathBuf::from("/Applications/MacRPA.app"))
        );
        // 名字里带 .app 但不是目录层级 → 不算
        assert_eq!(app_bundle(Path::new("/tmp/my.app.backup/bin/x")), None);
        assert_eq!(app_bundle(Path::new("macrpa-app")), None);
    }

    #[test]
    fn rendered_plist_passes_plutil() {
        // 拼 XML 的错误（少个闭合标签、key 打错）只有 launchctl 会抱怨，
        // 而那时已经写进用户的 LaunchAgents 了。用系统自带的 plutil 先验一遍。
        let job = build_job_with(Path::new("/Applications/MacRPA.app/Contents/MacOS/MacRPA"));
        let dir = std::env::temp_dir().join(format!("macrpa-plist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("login.plist");
        std::fs::write(&path, job.render()).unwrap();

        let out = std::process::Command::new("plutil")
            .arg("-lint")
            .arg(&path)
            .output()
            .expect("plutil 是系统自带命令");
        assert!(
            out.status.success(),
            "plist 不合法：{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    fn is_dev_for(job: &LaunchdJob) -> bool {
        job.program != PathBuf::from("/usr/bin/open")
    }
}
