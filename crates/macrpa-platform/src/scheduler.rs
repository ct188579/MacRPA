//! launchd 调度封装。
//!
//! **为什么用 LaunchAgent 而不是 LaunchDaemon**：
//! Daemon 运行在系统域，没有 GUI 会话，无法做 UI 自动化（AX 调用会失败）。
//! RPA 的定时任务必须在用户登录会话内运行，因此只能用 `~/Library/LaunchAgents`。
//!
//! **TCC 归因坑（上线后最容易被骂的问题）**：
//! LaunchAgent 拉起的进程，其隐私权限归因到 **该二进制路径**。
//! 如果更新时安装到带版本号的目录（如 `MacRPA-1.2.0.app`），权限会静默失效，
//! 用户升级后所有定时任务全部失败。
//! → 分发时必须固定安装路径（`/Applications/MacRPA.app`），更新时原地替换。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ScheduleError {
    #[error("cron 表达式非法：{0}")]
    InvalidCron(String),
    #[error("写入 plist 失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("launchctl 调用失败：{0}")]
    Launchctl(String),
}

pub type Result<T> = std::result::Result<T, ScheduleError>;

/// 5 段 cron 表达式：`分 时 日 月 周`。
///
/// 支持 `*`、单值、逗号列表、范围 `1-5`、步长 `*/5` / `1-30/2`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronSpec {
    pub minutes: Vec<u32>,
    pub hours: Vec<u32>,
    pub days: Vec<u32>,
    pub months: Vec<u32>,
    pub weekdays: Vec<u32>,
}

impl CronSpec {
    pub fn parse(expr: &str) -> Result<Self> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(ScheduleError::InvalidCron(format!(
                "需要 5 个字段（分 时 日 月 周），实际 {} 个",
                fields.len()
            )));
        }
        Ok(Self {
            minutes: parse_field(fields[0], 0, 59, "分")?,
            hours: parse_field(fields[1], 0, 23, "时")?,
            days: parse_field(fields[2], 1, 31, "日")?,
            months: parse_field(fields[3], 1, 12, "月")?,
            weekdays: parse_field(fields[4], 0, 6, "周")?,
        })
    }

    /// 人类可读描述，用于 UI。
    ///
    /// 目标是让用户在输入 cron 后立刻看懂"这到底什么时候跑"，
    /// 所以常见形态（每分钟 / 每小时 / 每天 / 每周 / 每月）都单独翻译，
    /// 翻译不了才退回字段罗列。
    pub fn describe(&self) -> String {
        let all_days = self.days.len() == 31;
        let all_months = self.months.len() == 12;
        let all_weekdays = self.weekdays.len() == 7;
        let every_hour = self.hours.len() == 24;

        if self.minutes.len() == 60 && every_hour && all_days && all_months && all_weekdays {
            return "每分钟".into();
        }

        if every_hour && all_days && all_months && all_weekdays {
            if self.minutes.len() == 60 {
                return "每分钟".into();
            }
            // `*/N` 这类等距序列直接说"每 N 分钟"，比罗列 12 个数字好读
            if let Some(step) = uniform_step(&self.minutes) {
                if self.minutes[0] == 0 && step > 1 {
                    return format!("每 {step} 分钟");
                }
            }
            if self.minutes.len() <= 6 {
                return format!("每小时第 {} 分", join_nums(&self.minutes));
            }
        }

        // 具体时刻：分 × 时 的笛卡尔积
        if self.minutes.len() <= 6 && self.hours.len() <= 6 {
            let mut times = Vec::new();
            for h in &self.hours {
                for m in &self.minutes {
                    times.push(format!("{h:02}:{m:02}"));
                }
            }
            let times = times.join("、");

            if all_days && all_months && all_weekdays {
                return format!("每天 {times}");
            }
            if all_days && all_months {
                return format!("{} {times}", weekday_phrase(&self.weekdays));
            }
            if all_days && all_weekdays {
                return format!("每月 {} 日 {times}", join_nums(&self.days));
            }
            if all_months && all_weekdays {
                return format!("每月 {} 日 {times}", join_nums(&self.days));
            }
            return format!(
                "{}月 {} 日 {times}",
                join_nums(&self.months),
                join_nums(&self.days)
            );
        }

        format!(
            "分{:?} 时{:?} 日{:?} 月{:?} 周{:?}",
            self.minutes, self.hours, self.days, self.months, self.weekdays
        )
    }

    /// 英文版人类可读描述。
    ///
    /// 和 `describe()` 是同一套判定、同一套形态，只是措辞换成英文——
    /// 没有把语言做成参数，因为两边调用点一个要中文（launchd 日志、CLI）
    /// 一个要界面语言，各取所需比到处传 `lang` 清爽。
    pub fn describe_en(&self) -> String {
        let all_days = self.days.len() == 31;
        let all_months = self.months.len() == 12;
        let all_weekdays = self.weekdays.len() == 7;
        let every_hour = self.hours.len() == 24;

        if self.minutes.len() == 60 && every_hour && all_days && all_months && all_weekdays {
            return "Every minute".into();
        }

        if every_hour && all_days && all_months && all_weekdays {
            if self.minutes.len() == 60 {
                return "Every minute".into();
            }
            if let Some(step) = uniform_step(&self.minutes) {
                if self.minutes[0] == 0 && step > 1 {
                    return format!("Every {step} min");
                }
            }
            if self.minutes.len() <= 6 {
                return format!("At minute {} of every hour", join_nums_en(&self.minutes));
            }
        }

        if self.minutes.len() <= 6 && self.hours.len() <= 6 {
            let mut times = Vec::new();
            for h in &self.hours {
                for m in &self.minutes {
                    times.push(format!("{h:02}:{m:02}"));
                }
            }
            let times = times.join(", ");

            if all_days && all_months && all_weekdays {
                return format!("Daily {times}");
            }
            if all_days && all_months {
                return format!("{} {times}", weekday_phrase_en(&self.weekdays));
            }
            if all_days && all_weekdays {
                return format!("Day {} of every month {times}", join_nums_en(&self.days));
            }
            if all_months && all_weekdays {
                return format!("Day {} of every month {times}", join_nums_en(&self.days));
            }
            return format!(
                "{}/{} {times}",
                join_nums_en(&self.months),
                join_nums_en(&self.days)
            );
        }

        format!(
            "min {:?} hour {:?} day {:?} month {:?} weekday {:?}",
            self.minutes, self.hours, self.days, self.months, self.weekdays
        )
    }
}

fn join_nums(v: &[u32]) -> String {
    v.iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("、")
}

/// 等差数列的公共步长（至少两个元素），否则 None。
fn uniform_step(v: &[u32]) -> Option<u32> {
    if v.len() < 2 {
        return None;
    }
    let step = v[1].checked_sub(v[0])?;
    if step == 0 {
        return None;
    }
    v.windows(2).all(|w| w[1] - w[0] == step).then_some(step)
}

fn join_nums_en(v: &[u32]) -> String {
    v.iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn weekday_en(w: u32) -> &'static str {
    match w {
        0 | 7 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        _ => "Sat",
    }
}

/// 英文版周字段整体说法，对应 `weekday_phrase`。
fn weekday_phrase_en(w: &[u32]) -> String {
    let mut v = w.to_vec();
    v.sort_unstable();
    v.dedup();
    match v.as_slice() {
        [1, 2, 3, 4, 5] => return "Weekdays".into(),
        [0, 6] => return "Weekends".into(),
        _ => {}
    }
    v.iter()
        .map(|d| weekday_en(*d))
        .collect::<Vec<_>>()
        .join(", ")
}

fn weekday_cn(w: u32) -> &'static str {
    match w {
        0 | 7 => "周日",
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        _ => "周六",
    }
}

/// 周字段的整体说法：`1-5` 说"每个工作日"，`0,6` 说"每个周末"，
/// 其余按"每周一、周三"罗列。比逐个罗列五个"周X"好读得多。
fn weekday_phrase(w: &[u32]) -> String {
    let mut v = w.to_vec();
    v.sort_unstable();
    v.dedup();
    match v.as_slice() {
        [1, 2, 3, 4, 5] => return "每个工作日".into(),
        [0, 6] => return "每个周末".into(),
        _ => {}
    }
    let days = v
        .iter()
        .map(|d| weekday_cn(*d))
        .collect::<Vec<_>>()
        .join("、");
    format!("每{days}")
}

fn parse_field(field: &str, min: u32, max: u32, name: &str) -> Result<Vec<u32>> {
    if field == "*" {
        return Ok((min..=max).collect());
    }
    let mut out = Vec::new();
    for part in field.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }

        // 先拆步长：`*/5`、`1-30/2`、`10/5`
        let (range, step) = match p.split_once('/') {
            Some((r, s)) => {
                let step: u32 = s
                    .trim()
                    .parse()
                    .map_err(|_| ScheduleError::InvalidCron(format!("{name} 字段步长非法 {p}")))?;
                if step == 0 {
                    return Err(ScheduleError::InvalidCron(format!("{name} 字段步长不能为 0")));
                }
                (r.trim(), step)
            }
            None => (p, 1),
        };

        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            let a: u32 = a
                .trim()
                .parse()
                .map_err(|_| ScheduleError::InvalidCron(format!("{name} 字段范围非法 {p}")))?;
            let b: u32 = b
                .trim()
                .parse()
                .map_err(|_| ScheduleError::InvalidCron(format!("{name} 字段范围非法 {p}")))?;
            if a > b {
                return Err(ScheduleError::InvalidCron(format!(
                    "{name} 字段范围 {a}-{b} 起点大于终点"
                )));
            }
            (a, b)
        } else {
            let v: u32 = range
                .parse()
                .map_err(|_| ScheduleError::InvalidCron(format!("{name} 字段含非法值 {range}")))?;
            // `10/5` 这种写法表示"从 10 开始每 5 个"
            if step > 1 {
                (v, max)
            } else {
                (v, v)
            }
        };

        if lo < min || hi > max {
            return Err(ScheduleError::InvalidCron(format!(
                "{name} 字段 {p} 超出范围 {min}..{max}"
            )));
        }

        let mut v = lo;
        while v <= hi {
            out.push(v);
            v += step;
        }
    }
    if out.is_empty() {
        return Err(ScheduleError::InvalidCron(format!("{name} 字段为空")));
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleKind {
    /// 日历式：在指定时刻触发（睡眠错过会在唤醒后补跑一次）
    Calendar(CronSpec),
    /// 间隔式：每 N 秒
    Interval(u64),
    /// 登录时
    AtLogin,
    /// 文件变化（WatchPaths 只监听目录本身，不递归；递归需 FSEvents）
    WatchPaths(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
pub struct LaunchdJob {
    /// 反向域名标签，如 `com.macrpa.flow.<flow_id>`
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub schedule: ScheduleKind,
    pub env: BTreeMap<String, String>,
    pub stdout_path: Option<PathBuf>,
    pub stderr_path: Option<PathBuf>,
    /// 仅在有图形会话时运行（LaunchAgent 默认如此，显式写出便于排查）
    pub limit_load_to_session_type: Option<String>,
}

impl LaunchdJob {
    pub fn new(label: impl Into<String>, program: impl Into<PathBuf>, schedule: ScheduleKind) -> Self {
        Self {
            label: label.into(),
            program: program.into(),
            args: Vec::new(),
            schedule,
            env: BTreeMap::new(),
            stdout_path: None,
            stderr_path: None,
            limit_load_to_session_type: Some("Aqua".into()),
        }
    }

    pub fn plist_path(&self) -> PathBuf {
        launch_agents_dir().join(format!("{}.plist", self.label))
    }

    /// 生成 plist XML。
    pub fn render(&self) -> String {
        let mut s = String::new();
        s.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
        s.push('\n');
        s.push_str(r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#);
        s.push('\n');
        s.push_str("<plist version=\"1.0\">\n<dict>\n");

        s.push_str(&kv_string("Label", &self.label));

        s.push_str("  <key>ProgramArguments</key>\n  <array>\n");
        s.push_str(&format!(
            "    <string>{}</string>\n",
            xml_escape(&self.program.to_string_lossy())
        ));
        for a in &self.args {
            s.push_str(&format!("    <string>{}</string>\n", xml_escape(a)));
        }
        s.push_str("  </array>\n");

        match &self.schedule {
            ScheduleKind::Calendar(cron) => {
                s.push_str("  <key>StartCalendarInterval</key>\n  <array>\n");
                for m in &cron.minutes {
                    for h in &cron.hours {
                        s.push_str("    <dict>\n");
                        s.push_str(&format!("      <key>Minute</key><integer>{m}</integer>\n"));
                        s.push_str(&format!("      <key>Hour</key><integer>{h}</integer>\n"));
                        // 日/月/周仅在非全量时写出
                        if cron.days.len() != 31 {
                            for d in &cron.days {
                                s.push_str(&format!(
                                    "      <key>Day</key><integer>{d}</integer>\n"
                                ));
                            }
                        }
                        if cron.months.len() != 12 {
                            for mo in &cron.months {
                                s.push_str(&format!(
                                    "      <key>Month</key><integer>{mo}</integer>\n"
                                ));
                            }
                        }
                        if cron.weekdays.len() != 7 {
                            for w in &cron.weekdays {
                                s.push_str(&format!(
                                    "      <key>Weekday</key><integer>{w}</integer>\n"
                                ));
                            }
                        }
                        s.push_str("    </dict>\n");
                    }
                }
                s.push_str("  </array>\n");
            }
            ScheduleKind::Interval(secs) => {
                s.push_str(&format!(
                    "  <key>StartInterval</key>\n  <integer>{secs}</integer>\n"
                ));
            }
            ScheduleKind::AtLogin => {
                s.push_str("  <key>RunAtLoad</key>\n  <true/>\n");
            }
            ScheduleKind::WatchPaths(paths) => {
                s.push_str("  <key>WatchPaths</key>\n  <array>\n");
                for p in paths {
                    s.push_str(&format!(
                        "    <string>{}</string>\n",
                        xml_escape(&p.to_string_lossy())
                    ));
                }
                s.push_str("  </array>\n");
            }
        }

        if let Some(t) = &self.limit_load_to_session_type {
            s.push_str(&kv_string("LimitLoadToSessionType", t));
        }

        if !self.env.is_empty() {
            s.push_str("  <key>EnvironmentVariables</key>\n  <dict>\n");
            for (k, v) in &self.env {
                s.push_str(&format!(
                    "    <key>{}</key><string>{}</string>\n",
                    xml_escape(k),
                    xml_escape(v)
                ));
            }
            s.push_str("  </dict>\n");
        }

        if let Some(p) = &self.stdout_path {
            s.push_str(&kv_string("StandardOutPath", &p.to_string_lossy()));
        }
        if let Some(p) = &self.stderr_path {
            s.push_str(&kv_string("StandardErrorPath", &p.to_string_lossy()));
        }

        s.push_str("</dict>\n</plist>\n");
        s
    }

    /// 写入 `~/Library/LaunchAgents` 并 bootstrap。
    pub fn install(&self) -> Result<PathBuf> {
        let dir = launch_agents_dir();
        std::fs::create_dir_all(&dir)?;
        let path = self.plist_path();
        std::fs::write(&path, self.render())?;

        // 先 bootout 旧任务，避免 "already loaded"
        let _ = self.bootout();

        let uid = current_uid();
        let domain_target = format!("gui/{uid}");
        let out = Command::new("launchctl")
            .args(["bootstrap", &domain_target])
            .arg(&path)
            .output()?;

        if !out.status.success() {
            // 老系统回退到 load -w
            let fallback = Command::new("launchctl")
                .arg("load")
                .arg("-w")
                .arg(&path)
                .output()?;
            if !fallback.status.success() {
                return Err(ScheduleError::Launchctl(format!(
                    "bootstrap: {} / load: {}",
                    String::from_utf8_lossy(&out.stderr).trim(),
                    String::from_utf8_lossy(&fallback.stderr).trim()
                )));
            }
        }
        Ok(path)
    }

    pub fn bootout(&self) -> Result<()> {
        let uid = current_uid();
        let out = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{}", self.label)])
            .output()?;
        if !out.status.success() {
            let _ = Command::new("launchctl")
                .arg("unload")
                .arg("-w")
                .arg(self.plist_path())
                .output();
        }
        Ok(())
    }

    pub fn uninstall(&self) -> Result<()> {
        let _ = self.bootout();
        let p = self.plist_path();
        if p.exists() {
            std::fs::remove_file(p)?;
        }
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        let uid = current_uid();
        Command::new("launchctl")
            .args(["print", &format!("gui/{uid}/{}", self.label)])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
}

fn launch_agents_dir() -> PathBuf {
    dirs_home().join("Library").join("LaunchAgents")
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn current_uid() -> u32 {
    // SAFETY: getuid 是无副作用的系统调用
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

fn kv_string(key: &str, value: &str) -> String {
    format!(
        "  <key>{}</key>\n  <string>{}</string>\n",
        xml_escape(key),
        xml_escape(value)
    )
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 判断当前是否处于锁屏状态。
///
/// 锁屏时 GUI 自动化必然失败，调度器需要据此延后执行而不是记一次失败。
pub fn is_screen_locked() -> bool {
    // v0：通过 CGSessionCopyCurrentDictionary 的 CGSSessionScreenIsLocked 判断，
    // 这里用更简单的 ioreg 探测，避免引入 CoreGraphics FFI。
    let out = Command::new("ioreg")
        .args(["-n", "Root", "-d1"])
        .output()
        .ok();
    if let Some(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        return s.contains("\"IOConsoleLocked\" = Yes");
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_en_common_shapes() {
        let d = |e: &str| CronSpec::parse(e).unwrap().describe_en();
        assert_eq!(d("* * * * *"), "Every minute");
        assert_eq!(d("*/15 * * * *"), "Every 15 min");
        assert_eq!(d("15 * * * *"), "At minute 15 of every hour");
        assert_eq!(d("0 9 * * *"), "Daily 09:00");
        assert_eq!(d("30 8 * * 1-5"), "Weekdays 08:30");
        assert_eq!(d("0 10 * * 0,6"), "Weekends 10:00");
        assert_eq!(d("0 9 * * 1,3,5"), "Mon, Wed, Fri 09:00");
        assert_eq!(d("0 9 1,15 * *"), "Day 1, 15 of every month 09:00");
        assert_eq!(d("0,30 9,18 * * *"), "Daily 09:00, 09:30, 18:00, 18:30");
    }

    #[test]
    fn parse_daily_cron() {
        let c = CronSpec::parse("0 9 * * *").unwrap();
        assert_eq!(c.minutes, vec![0]);
        assert_eq!(c.hours, vec![9]);
        assert_eq!(c.days.len(), 31);
        assert_eq!(c.weekdays.len(), 7);
        assert_eq!(c.describe(), "每天 09:00");
    }

    #[test]
    fn parse_list_field() {
        let c = CronSpec::parse("0,30 9,18 * * *").unwrap();
        assert_eq!(c.minutes, vec![0, 30]);
        assert_eq!(c.hours, vec![9, 18]);
        assert_eq!(c.describe(), "每天 09:00、09:30、18:00、18:30");
    }

    #[test]
    fn describe_common_shapes() {
        assert_eq!(CronSpec::parse("* * * * *").unwrap().describe(), "每分钟");
        assert_eq!(
            CronSpec::parse("15 * * * *").unwrap().describe(),
            "每小时第 15 分"
        );
        assert_eq!(
            CronSpec::parse("0 9 * * 1,3,5").unwrap().describe(),
            "每周一、周三、周五 09:00"
        );
        assert_eq!(
            CronSpec::parse("30 8 1,15 * *").unwrap().describe(),
            "每月 1、15 日 08:30"
        );
    }

    #[test]
    fn parse_ranges_and_steps() {
        let c = CronSpec::parse("*/15 * * * *").unwrap();
        assert_eq!(c.minutes, vec![0, 15, 30, 45]);
        assert_eq!(c.describe(), "每 15 分钟");

        let workday = CronSpec::parse("30 8 * * 1-5").unwrap();
        assert_eq!(workday.weekdays, vec![1, 2, 3, 4, 5]);
        assert_eq!(workday.describe(), "每个工作日 08:30");

        // 周末与工作日是特例，不逐个罗列
        assert_eq!(
            CronSpec::parse("0 10 * * 0,6").unwrap().describe(),
            "每个周末 10:00"
        );

        let odd = CronSpec::parse("0 9 1-31/2 * *").unwrap();
        assert_eq!(odd.days.len(), 16);
        assert_eq!(odd.days[1], 3);

        assert!(CronSpec::parse("*/0 * * * *").is_err());
        assert!(CronSpec::parse("5-1 * * * *").is_err());
    }

    #[test]
    fn reject_bad_cron() {
        assert!(CronSpec::parse("0 9 * *").is_err());
        assert!(CronSpec::parse("0 25 * * *").is_err());
        assert!(CronSpec::parse("abc 9 * * *").is_err());
    }

    #[test]
    fn plist_contains_expected_keys() {
        let mut job = LaunchdJob::new(
            "com.macrpa.flow.demo",
            "/Applications/MacRPA.app/Contents/MacOS/MacRPA",
            ScheduleKind::Calendar(CronSpec::parse("30 8 * * *").unwrap()),
        );
        job.args = vec!["--run-flow".into(), "demo".into()];
        job.env.insert("MACRPA_HOME".into(), "/tmp/a&b".into());
        let xml = job.render();

        assert!(xml.contains("<key>Label</key>"));
        assert!(xml.contains("com.macrpa.flow.demo"));
        assert!(xml.contains("<key>StartCalendarInterval</key>"));
        assert!(xml.contains("<key>Minute</key><integer>30</integer>"));
        assert!(xml.contains("<key>Hour</key><integer>8</integer>"));
        assert!(xml.contains("--run-flow"));
        // 特殊字符必须被转义
        assert!(xml.contains("/tmp/a&amp;b"));
        assert!(xml.contains("<key>LimitLoadToSessionType</key>"));
        assert!(xml.contains("Aqua"));
    }

    #[test]
    fn interval_schedule_renders() {
        let job = LaunchdJob::new("l", "/bin/echo", ScheduleKind::Interval(600));
        assert!(job.render().contains("<key>StartInterval</key>\n  <integer>600</integer>"));
    }

    #[test]
    fn watch_paths_render() {
        let job = LaunchdJob::new(
            "l",
            "/bin/echo",
            ScheduleKind::WatchPaths(vec![PathBuf::from("/Users/x/Downloads")]),
        );
        let xml = job.render();
        assert!(xml.contains("<key>WatchPaths</key>"));
        assert!(xml.contains("/Users/x/Downloads"));
    }

    #[test]
    fn xml_escape_works() {
        assert_eq!(xml_escape("a<b>&\"'"), "a&lt;b&gt;&amp;&quot;&apos;");
    }
}
