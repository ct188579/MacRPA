//! 系统信息读取：前台 App / 电池 / 磁盘 / 内存 / Wi-Fi / 屏幕。
//!
//! 与「系统控制」（`sys_control`，只能写）互补——这里**只读**，用来让流程
//! 「看情况办事」：电量低于 20% 就别跑重活、磁盘不足 1 GB 先清缓存、
//! 前台不是目标 App 就先切过去。
//!
//! 实现策略与全项目一致：**能读系统文件就不起进程，必须起就走系统自带 CLI**。
//! 所有解析都抽成纯函数（`parse_*`），单测用真机输出片段做样本——
//! 这类"解析别人输出"的代码最怕上游格式改版，必须有回归样本钉住。

use std::collections::BTreeMap;

use crate::error::{CoreError, CoreResult};
use crate::value::Value;

/// 可读取的项。`all` 会把能读到的都读一遍（读不到的跳过，不整体失败）。
pub const KINDS: [&str; 7] = ["all", "front_app", "battery", "disk", "memory", "wifi", "screen"];

/// 前台应用（由调用方从 `AxEngine::running_apps` 拿，避免这里再开一条权限路径）。
#[derive(Debug, Clone, Default)]
pub struct FrontApp {
    pub name: String,
    pub bundle_id: String,
    pub pid: i32,
}

/// 收集系统信息时用到的、**core 自己拿不到**的外部事实。
///
/// 这两项都要靠平台层：前台 App 走 AppKit 枚举，屏幕尺寸走 CoreGraphics。
/// core 不直接依赖平台层（否则单测要跑真机），所以由调用方填好传进来。
#[derive(Debug, Clone, Default)]
pub struct Env {
    pub front: Option<FrontApp>,
    /// 主显示器。`None` = 调用方没提供，`screen` 退回 AppleScript 兜底
    pub display: Option<crate::ports::DisplayInfo>,
}

/// 收集系统信息，返回一个键值对（可直接 `$sys.battery.percent` 取值）。
///
/// 单项失败**不**让整个节点失败：桌面 Mac 没有电池、没连 Wi-Fi 都是正常状态，
/// 记录成 `present=false` / `ssid=""` 比抛错有用。
pub fn collect(what: &str, env: Env) -> CoreResult<Value> {
    let what = what.trim().to_ascii_lowercase();
    let all = what.is_empty() || what == "all";
    if !all && !KINDS.contains(&what.as_str()) {
        return Err(CoreError::Other(format!(
            "不认识的系统信息项「{what}」，可用：{}",
            KINDS.join(" / ")
        )));
    }

    let mut out: BTreeMap<String, Value> = BTreeMap::new();

    if all || what == "front_app" {
        let mut m = BTreeMap::new();
        match env.front {
            Some(f) => {
                m.insert("name".into(), Value::Str(f.name));
                m.insert("bundle_id".into(), Value::Str(f.bundle_id));
                m.insert("pid".into(), Value::Int(f.pid as i64));
            }
            None => {
                // 读不到不是错误：可能所有 App 都退到后台了
                m.insert("name".into(), Value::Str(String::new()));
                m.insert("bundle_id".into(), Value::Str(String::new()));
                m.insert("pid".into(), Value::Int(0));
            }
        }
        out.insert("front_app".into(), Value::Map(m));
    }

    if all || what == "battery" {
        out.insert("battery".into(), battery()?);
    }
    if all || what == "disk" {
        out.insert("disk".into(), disk()?);
    }
    if all || what == "memory" {
        out.insert("memory".into(), memory()?);
    }
    if all || what == "wifi" {
        out.insert("wifi".into(), wifi()?);
    }
    if all || what == "screen" {
        out.insert("screen".into(), screen(env.display)?);
    }

    Ok(Value::Map(out))
}

fn run(program: &str, args: &[&str]) -> CoreResult<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| CoreError::Other(format!("无法执行 {program}：{e}")))?;
    if !out.status.success() {
        return Err(CoreError::Other(format!(
            "{program} 执行失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn m(pairs: Vec<(&str, Value)>) -> Value {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        map.insert(k.to_string(), v);
    }
    Value::Map(map)
}

// ---------------------------------------------------------------- 电池

fn battery() -> CoreResult<Value> {
    let raw = run("pmset", &["-g", "batt"]).unwrap_or_default();
    Ok(parse_battery(&raw))
}

/// 解析 `pmset -g batt`。
///
/// 样本（笔记本）：
/// ```text
/// Now drawing from 'Battery Power'
///  -InternalBattery-0 (id=4653155)	85%; discharging; 4:12 remaining present: true
/// ```
/// 台式机只有第一行，此时 `present=false`。
pub fn parse_battery(raw: &str) -> Value {
    let mut percent = 0i64;
    let mut charging = false;
    let mut present = false;
    let mut remaining = String::new();
    let mut source = String::new();

    for line in raw.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Now drawing from ") {
            source = rest.trim_matches('\'').to_string();
            continue;
        }
        if !line.contains("InternalBattery") && !line.contains("Battery") {
            continue;
        }
        present = true;
        // 85%; discharging; 4:12 remaining present: true
        if let Some(p) = line.find('%') {
            let digits: String = line[..p]
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            percent = digits.parse().unwrap_or(0);
        }
        let lower = line.to_ascii_lowercase();
        // "charging" 与 "discharging" 都含 charging，先判 discharging
        charging = lower.contains("charging") && !lower.contains("discharging");
        if let Some(pos) = line.find(" remaining") {
            let head = &line[..pos];
            if let Some(start) = head.rfind(';') {
                remaining = head[start + 1..].trim().to_string();
            }
        }
    }

    m(vec![
        ("present", Value::Bool(present)),
        ("percent", Value::Int(percent)),
        ("charging", Value::Bool(charging)),
        ("remaining", Value::Str(remaining)),
        ("source", Value::Str(source)),
    ])
}

// ---------------------------------------------------------------- 磁盘

fn disk() -> CoreResult<Value> {
    let raw = run("df", &["-k", "/"])?;
    parse_df(&raw).ok_or_else(|| CoreError::Other("df 的输出里没有可用的容量字段".into()))
}

/// 解析 `df -k /`：取最后一行的 总量 / 可用，已用与使用率自己算。
///
/// **不能直接信 df 的 Used 列**：APFS 上 `/` 是只读的系统卷快照，
/// 它的 Used 只算这个卷自己的数据（本机实测 10.5 GB），而 Available 是整个
/// 容器的剩余空间。照抄会得到「总 460 / 已用 10 / 可用 121」这种自相矛盾的
/// 数字。用户问的「还剩多少」= 总量 - 可用，和 Finder 一致。
pub fn parse_df(raw: &str) -> Option<Value> {
    let line = raw.lines().rev().find(|l| l.split_whitespace().count() >= 4)?;
    let f: Vec<&str> = line.split_whitespace().collect();
    let kb = |s: &str| s.parse::<f64>().ok();
    let total = kb(f.get(1)?)?;
    let avail = kb(f.get(3)?)?;
    let used = (total - avail).max(0.0);
    let pct = if total > 0.0 {
        (used / total * 100.0).round() as i64
    } else {
        0
    };
    let gb = |k: f64| (k / 1024.0 / 1024.0 * 10.0).round() / 10.0;
    Some(m(vec![
        ("total_gb", Value::Float(gb(total))),
        ("free_gb", Value::Float(gb(avail))),
        ("used_gb", Value::Float(gb(used))),
        ("used_percent", Value::Int(pct)),
    ]))
}

// ---------------------------------------------------------------- 内存

fn memory() -> CoreResult<Value> {
    let total: u64 = run("sysctl", &["-n", "hw.memsize"])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let raw = run("vm_stat", &[]).unwrap_or_default();
    Ok(parse_vm_stat(&raw, total))
}

/// 解析 `vm_stat` + `hw.memsize`。
///
/// macOS 的"可用内存"不是 `Pages free`：压缩、缓存、可回收的 inactive
/// 都算。这里取 free + inactive + speculative，与活动监视器的"已用内存"
/// 口径接近（不追求逐字节一致，够判断"内存吃紧"就行）。
pub fn parse_vm_stat(raw: &str, total_bytes: u64) -> Value {
    let mut page_size: u64 = 4096;
    let pages = |name: &str| -> u64 {
        raw.lines()
            .find(|l| l.trim_start().starts_with(name))
            .and_then(|l| l.split(':').nth(1))
            .map(|v| v.trim().trim_end_matches('.').replace('.', ""))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    if let Some(line) = raw.lines().find(|l| l.contains("page size of")) {
        if let Some(start) = line.find("page size of ") {
            let rest = &line[start + "page size of ".len()..];
            page_size = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4096);
        }
    }
    let free_pages = pages("Pages free") + pages("Pages inactive") + pages("Pages speculative");
    let free_bytes = free_pages * page_size;
    let used_percent = if total_bytes > 0 {
        (((total_bytes.saturating_sub(free_bytes)) as f64 / total_bytes as f64) * 100.0).round() as i64
    } else {
        0
    };
    let gb = |b: u64| (b as f64 / 1024.0 / 1024.0 / 1024.0 * 10.0).round() / 10.0;
    m(vec![
        ("total_gb", Value::Float(gb(total_bytes))),
        ("free_gb", Value::Float(gb(free_bytes))),
        ("used_percent", Value::Int(used_percent)),
    ])
}

// ---------------------------------------------------------------- Wi-Fi

fn wifi() -> CoreResult<Value> {
    // en0 是绝大多数 Mac 的 Wi-Fi 口；拿不到就换 en1（部分老机型）
    for iface in ["en0", "en1"] {
        if let Ok(raw) = run("networksetup", &["-getairportnetwork", iface]) {
            let v = parse_airport(&raw, iface);
            let has = matches!(&v, Value::Map(map) if !matches!(map.get("ssid"), Some(Value::Str(s)) if s.is_empty()));
            if has {
                return Ok(v);
            }
        }
        // Sonoma 之后 `networksetup -getairportnetwork` 常年只回
        // "You are not associated with an AirPort network."（已废弃），
        // 即使连着 Wi-Fi。改从 `ipconfig getsummary` 里找 SSID。
        if let Ok(raw) = run("ipconfig", &["getsummary", iface]) {
            if let Some(v) = parse_ipconfig_summary(&raw, iface) {
                return Ok(v);
            }
        }
    }
    Ok(m(vec![
        ("ssid", Value::Str(String::new())),
        ("interface", Value::Str("en0".into())),
        // 为什么是空的，得让用户看得见：新版 macOS 读 SSID 要「定位」权限，
        // 没权限时系统直接把值写成 <redacted>，不是我们解析错了
        (
            "note",
            Value::Str("读不到 SSID（macOS 需要「定位服务」权限；已连上但被系统隐去）".into()),
        ),
    ]))
}

/// 解析 `ipconfig getsummary en0` 里的 `SSID : xxx`。
///
/// 没有 `SSID` 行、或者值是 `<redacted>`（系统隐去）都返回 `None`——
/// 把 `<redacted>` 当成 Wi-Fi 名字写进变量，比读不到更糟。
pub fn parse_ipconfig_summary(raw: &str, iface: &str) -> Option<Value> {
    let ssid = raw.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim().eq_ignore_ascii_case("SSID")).then(|| v.trim().to_string())
    })?;
    if ssid.is_empty() || ssid.starts_with('<') {
        return None;
    }
    Some(m(vec![
        ("ssid", Value::Str(ssid)),
        ("interface", Value::Str(iface.to_string())),
    ]))
}

/// 解析 `networksetup -getairportnetwork en0`：
/// `Current Wi-Fi Network: MyWiFi` / `You are not associated with an AirPort network.`
pub fn parse_airport(raw: &str, iface: &str) -> Value {
    let ssid = raw
        .split_once(':')
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty() && !v.starts_with("You are not"))
        .unwrap_or_default();
    m(vec![
        ("ssid", Value::Str(ssid)),
        ("interface", Value::Str(iface.to_string())),
    ])
}

// ---------------------------------------------------------------- 屏幕

fn screen(display: Option<crate::ports::DisplayInfo>) -> CoreResult<Value> {
    // 首选调用方给的 CoreGraphics 结果：不需要权限、微秒级。
    // 只有拿不到时才退回 AppleScript 问 Finder——那条路要「自动化」授权，
    // 没授权的机器上会返回 0（之前这里就静默给出 0×0）。
    if let Some(d) = display.filter(|d| d.is_sane()) {
        return Ok(screen_value(d.width, d.height, d.scale));
    }
    let raw = run(
        "osascript",
        &["-e", "tell application \"Finder\" to get bounds of window of desktop"],
    )
    .unwrap_or_default();
    Ok(parse_screen(&raw))
}

/// 直接给定宽高与缩放比（调用方已经知道真实值时的路径）。
pub fn screen_value(w: f64, h: f64, scale: f64) -> Value {
    m(vec![
        ("width", Value::Float(w)),
        ("height", Value::Float(h)),
        ("scale", Value::Float(scale)),
    ])
}

/// 解析 `0, 0, 1440, 900`。
pub fn parse_screen(raw: &str) -> Value {
    let nums: Vec<f64> = raw
        .split(',')
        .filter_map(|s| s.trim().parse::<f64>().ok())
        .collect();
    let (w, h) = if nums.len() == 4 {
        (nums[2], nums[3])
    } else {
        (0.0, 0.0)
    };
    m(vec![
        ("width", Value::Float(w)),
        ("height", Value::Float(h)),
        ("scale", Value::Float(scale_for_width(w))),
    ])
}

/// 由逻辑宽度猜 Retina 缩放（像素 / 点）。
///
/// 1280 / 1440 / 1512 / 1728 这类宽度在 2x 屏上对应 2560 / 2880 / 3024 / 3456
/// 的物理分辨率；猜错只影响"把 AI 给的像素坐标换算回点"的精度，
/// 真正要用时以截图的实测宽度为准（见 `vision` 节点）。
/// AppleScript 兜底路径专用：只知道逻辑宽度、不知道像素宽度，
/// 所以**不猜**缩放比，一律报 1.0。以前这里对任何正数都返回 2.0，
/// 非 Retina 的机器上会给出错的信息——不知道就说不知道。
fn scale_for_width(logical: f64) -> f64 {
    let _ = logical;
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
        let mut cur = v;
        for p in path {
            match cur {
                Value::Map(m) => cur = m.get(*p)?,
                _ => return None,
            }
        }
        Some(cur)
    }

    #[test]
    fn battery_on_a_laptop() {
        let raw = "Now drawing from 'Battery Power'\n \
                   -InternalBattery-0 (id=4653155)\t85%; discharging; 4:12 remaining present: true\n";
        let v = parse_battery(raw);
        assert_eq!(get(&v, &["present"]), Some(&Value::Bool(true)));
        assert_eq!(get(&v, &["percent"]), Some(&Value::Int(85)));
        assert_eq!(get(&v, &["charging"]), Some(&Value::Bool(false)));
        assert_eq!(get(&v, &["remaining"]), Some(&Value::Str("4:12".into())));
        assert_eq!(get(&v, &["source"]), Some(&Value::Str("Battery Power".into())));
    }

    #[test]
    fn battery_charging_is_not_discharging() {
        let raw = "Now drawing from 'AC Power'\n \
                   -InternalBattery-0 (id=1)\t42%; charging; 0:55 remaining present: true\n";
        let v = parse_battery(raw);
        assert_eq!(get(&v, &["charging"]), Some(&Value::Bool(true)));
        assert_eq!(get(&v, &["percent"]), Some(&Value::Int(42)));
    }

    /// 台式机（Mac mini / Studio）没有电池：present=false，其余字段给默认值，
    /// 不能报错——否则同一个流程在两种机器上行为不一致。
    #[test]
    fn battery_absent_on_a_desktop() {
        let raw = "Now drawing from 'AC Power'\n";
        let v = parse_battery(raw);
        assert_eq!(get(&v, &["present"]), Some(&Value::Bool(false)));
        assert_eq!(get(&v, &["percent"]), Some(&Value::Int(0)));
        assert_eq!(get(&v, &["source"]), Some(&Value::Str("AC Power".into())));
    }

    #[test]
    fn df_parses_gigabytes_and_percent() {
        let raw = "Filesystem      1024-blocks      Used Available Capacity  Mounted on\n\
                   /dev/disk3s1s1    971350180  52428800 418934784    12%   /\n";
        let v = parse_df(raw).expect("应能解析");
        // 971350180 KB ≈ 926.4 GB（不写死到小数点后一位，上游换机型就崩）
        match get(&v, &["total_gb"]) {
            Some(Value::Float(g)) => assert!((g - 926.4).abs() < 1.0, "{g}"),
            other => panic!("{other:?}"),
        }
        // 418934784 KB ≈ 399.5 GB
        match get(&v, &["free_gb"]) {
            Some(Value::Float(g)) => assert!((g - 399.5).abs() < 1.0, "{g}"),
            other => panic!("{other:?}"),
        }
        // 已用 = 总量 - 可用，约 56.9% → 57（df 那列的 12% 只算系统卷，不能用）
        assert_eq!(get(&v, &["used_percent"]), Some(&Value::Int(57)));
    }

    /// APFS 的坑：`/` 是只读系统卷，df 的 Used 只算这个卷自己的数据，
    /// 照抄会出现「总 460 / 已用 10 / 可用 121」这种自相矛盾的输出。
    #[test]
    fn df_does_not_trust_the_used_column_on_apfs() {
        let raw = "Filesystem     1024-blocks    Used Available Capacity  Mounted on\n\
                   /dev/disk3s1s1   482797652 9576120 127045820     8%   /\n";
        let v = parse_df(raw).expect("应能解析");
        let total: f64 = 482797652.0 / 1024.0 / 1024.0;
        let avail: f64 = 127045820.0 / 1024.0 / 1024.0;
        let want = ((total - avail) * 10.0).round() / 10.0;
        assert_eq!(get(&v, &["used_gb"]), Some(&Value::Float(want)));
        // 8% 是 df 报的（只算系统卷），真实占用 = 355.8/460.4 ≈ 74%
        assert!(matches!(get(&v, &["used_percent"]), Some(Value::Int(p)) if (70..=80).contains(p)));
        // 三者自洽：已用 + 可用 ≈ 总量
        if let (Some(Value::Float(u)), Some(Value::Float(f)), Some(Value::Float(t))) = (
            get(&v, &["used_gb"]),
            get(&v, &["free_gb"]),
            get(&v, &["total_gb"]),
        ) {
            assert!((u + f - t).abs() < 0.3, "{u} + {f} != {t}");
        }
    }

    #[test]
    fn vm_stat_computes_free_from_free_inactive_speculative() {
        let raw = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                   Pages free:                               1000.\n\
                   Pages active:                            90000.\n\
                   Pages inactive:                           2000.\n\
                   Pages speculative:                         500.\n";
        let total = 16 * 1024 * 1024 * 1024u64;
        let v = parse_vm_stat(raw, total);
        // (1000+2000+500) * 16384 = 57,344,000 字节 ≈ 0.1 GB
        assert_eq!(get(&v, &["free_gb"]), Some(&Value::Float(0.1)));
        assert_eq!(get(&v, &["total_gb"]), Some(&Value::Float(16.0)));
        assert!(matches!(get(&v, &["used_percent"]), Some(Value::Int(p)) if *p >= 99));
    }

    #[test]
    fn airport_handles_connected_and_not() {
        let on = parse_airport("Current Wi-Fi Network: 家里的网\n", "en0");
        assert_eq!(get(&on, &["ssid"]), Some(&Value::Str("家里的网".into())));
        let off = parse_airport("You are not associated with an AirPort network.\n", "en0");
        assert_eq!(get(&off, &["ssid"]), Some(&Value::Str(String::new())));
    }

    /// 新版 macOS 上 `networksetup -getairportnetwork` 已废弃，改从
    /// `ipconfig getsummary` 里捞 SSID。
    #[test]
    fn ipconfig_summary_finds_the_ssid() {
        let raw = "  BSSID : aa:bb:cc:dd:ee:ff\n  SSID : 咖啡店的网\n  Security : WPA3\n";
        let v = parse_ipconfig_summary(raw, "en0").expect("应能解析出 SSID");
        assert_eq!(get(&v, &["ssid"]), Some(&Value::Str("咖啡店的网".into())));
        assert_eq!(get(&v, &["interface"]), Some(&Value::Str("en0".into())));
    }

    /// 系统把值隐去时（没给定位权限）必须当成"读不到"，
    /// 不能把 `<redacted>` 当成 Wi-Fi 名字写进变量。
    #[test]
    fn ipconfig_summary_rejects_redacted_and_missing() {
        let red = "  SSID : <redacted>\n";
        assert!(parse_ipconfig_summary(red, "en0").is_none());
        let empty = "  SSID : \n";
        assert!(parse_ipconfig_summary(empty, "en0").is_none());
        let none = "  BSSID : aa:bb\n";
        assert!(parse_ipconfig_summary(none, "en0").is_none());
    }

    #[test]
    fn screen_parses_bounds() {
        let v = parse_screen("0, 0, 1512, 982\n");
        assert_eq!(get(&v, &["width"]), Some(&Value::Float(1512.0)));
        assert_eq!(get(&v, &["height"]), Some(&Value::Float(982.0)));
        // 解析不出来时给 0，不 panic
        let bad = parse_screen("");
        assert_eq!(get(&bad, &["width"]), Some(&Value::Float(0.0)));
    }

    #[test]
    fn unknown_kind_lists_options() {
        let err = collect("cpu", Env::default()).unwrap_err().to_string();
        assert!(err.contains("front_app"), "{err}");
    }

    #[test]
    fn disk_really_works_on_this_machine() {
        // df 一定可用：验证"读真机 → 解析"这条链路没接错
        let v = collect("disk", Env::default()).expect("df 应该能跑");
        let total = get(&v, &["disk", "total_gb"]).and_then(|x| match x {
            Value::Float(f) => Some(*f),
            _ => None,
        });
        assert!(total.unwrap_or(0.0) > 0.0, "{v:?}");
    }

    #[test]
    fn front_app_is_reported_even_when_absent() {
        let v = collect("front_app", Env::default()).expect("空前台也要能返回");
        assert_eq!(
            get(&v, &["front_app", "name"]),
            Some(&Value::Str(String::new()))
        );
        let v = collect(
            "front_app",
            Env {
                front: Some(FrontApp {
                    name: "Safari".into(),
                    bundle_id: "com.apple.Safari".into(),
                    pid: 42,
                }),
                display: None,
            },
        )
        .unwrap();
        assert_eq!(get(&v, &["front_app", "pid"]), Some(&Value::Int(42)));
    }

    /// 平台层给了显示器信息时，`screen` 必须直接采信它，不再去问 AppleScript。
    /// 这条同时钉住"没权限也有屏幕尺寸"这个修复——之前返回 0×0，
    /// 下游 Retina 换算就按 1x 算，点哪儿都偏。
    #[test]
    fn screen_uses_display_info_when_provided() {
        let v = collect(
            "screen",
            Env {
                front: None,
                display: Some(crate::ports::DisplayInfo {
                    width: 1512.0,
                    height: 982.0,
                    scale: 2.0,
                }),
            },
        )
        .unwrap();
        assert_eq!(get(&v, &["screen", "width"]), Some(&Value::Float(1512.0)));
        assert_eq!(get(&v, &["screen", "height"]), Some(&Value::Float(982.0)));
        assert_eq!(get(&v, &["screen", "scale"]), Some(&Value::Float(2.0)));
    }

    /// 0×0 的 DisplayInfo 视为"没拿到"，不能被当成真实值传下去。
    #[test]
    fn zero_display_info_is_ignored() {
        let v = collect(
            "screen",
            Env {
                front: None,
                display: Some(crate::ports::DisplayInfo {
                    width: 0.0,
                    height: 0.0,
                    scale: 0.0,
                }),
            },
        )
        .unwrap();
        // 退回 AppleScript 路径；无论成功与否，绝不能是"由 0×0 得来的 2.0 缩放"
        assert!(matches!(get(&v, &["screen", "scale"]), Some(Value::Float(s)) if *s == 1.0));
    }
}
