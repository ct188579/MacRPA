//! 应用枚举与启动。
//!
//! 运行中应用：v0 通过 `osascript` + System Events（约 150–300ms）。
//! 已安装应用：直接扫 `.app` bundle 读 `Contents/Info.plist`（纯 Rust 解析，
//! 不依赖 Spotlight，所以没建索引的盘也能扫到）。
//! 启动应用：`open -b <bundle_id>`，与 `screencapture` / `launchctl` 同一套
//! "先用系统 CLI，v1 再换原生 API"的策略。
//!
//! TODO(v1): 换成 `NSWorkspace.runningApplications`（objc2-app-kit），
//! 顺带拿到图标，并让启动变成 `NSWorkspace.openApplication` 以拿到 NSRunningApplication。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use macrpa_core::ports::{AppInfo, InstalledApp};

const SCRIPT: &str = r#"
tell application "System Events"
    set res to {}
    repeat with p in (every process whose background only is false)
        try
            set bid to bundle identifier of p
        on error
            set bid to ""
        end try
        set end of res to ((name of p) & tab & (unix id of p as string) & tab & bid & tab & ((frontmost of p) as string))
    end repeat
    set AppleScript's text item delimiters to linefeed
    return res as string
end tell
"#;

/// 列出当前有 GUI 的前台应用。
///
/// 优先走 AppKit（不需要权限、不起子进程）；拿不到才退回 osascript。
/// 旧的 osascript 路径要「自动化」权限，没授权时会静默返回空列表 ——
/// 这正是之前目标应用下拉框经常是空的原因。
pub fn running_apps() -> Vec<AppInfo> {
    if let Some(apps) = crate::objc::running_apps() {
        return apps;
    }
    running_apps_via_osascript()
}

/// 兼容路径：System Events。保留它是因为 AppleScript 能拿到一些 AppKit
/// 不给的信息（比如窗口标题），而且万一 AppKit 链接出问题还有条退路。
fn running_apps_via_osascript() -> Vec<AppInfo> {
    let out = match Command::new("osascript").arg("-e").arg(SCRIPT).output() {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };

    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<AppInfo> {
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() < 4 {
        return None;
    }
    let name = parts[0].trim();
    if name.is_empty() {
        return None;
    }
    let pid = parts[1].trim().parse::<i32>().ok()?;
    let bundle_id = {
        let b = parts[2].trim();
        if b.is_empty() {
            None
        } else {
            Some(b.to_string())
        }
    };
    Some(AppInfo {
        pid,
        name: name.to_string(),
        bundle_id,
        is_frontmost: parts[3].trim().eq_ignore_ascii_case("true"),
    })
}

/// 让指定 App 激活到前台。
///
/// 注意：激活后不能立即操作，必须等 AXFocused 变化（见引擎的等待策略）。
pub fn activate_app(pid: i32) -> bool {
    let script = format!(
        "tell application \"System Events\" to set frontmost of (first process whose unix id is {pid}) to true"
    );
    Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 按 bundle id 查运行中的进程。找不到返回 `None`（App 没开）。
///
/// 复用 `running_apps()` 而不是新写一条 AppleScript：
/// 少一处字符串拼接，就少一个注入面。
pub fn pid_of_bundle(bundle_id: &str) -> Option<i32> {
    if bundle_id.is_empty() {
        return None;
    }
    if let Some(pid) = crate::objc::pid_of_bundle(bundle_id) {
        return Some(pid);
    }
    // AppKit 说没在跑 —— 再用 osascript 兜一次（可能 AppKit 没加载）
    running_apps_via_osascript()
        .into_iter()
        .find(|a| a.bundle_id.as_deref() == Some(bundle_id))
        .map(|a| a.pid)
}

// ---------------------------------------------------------------- 已安装应用

/// 扫描根目录。只往下一层（`/Applications/Adobe X/Ps.app` 这类分组目录很常见），
/// 再深就会把 App 内部的 Helper.app 当成独立应用。
fn scan_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots
}

/// 列出本机已安装的 App（按名称排序、按 bundle id 去重）。
///
/// 不读 Spotlight 索引：`mdfind` 依赖索引状态，外接盘/新装系统上经常是空的。
/// 直接扫目录慢一点（约 20–60ms / 200 个 App），但结果确定。
pub fn installed_apps() -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = Vec::new();
    for root in scan_roots() {
        scan_dir(&root, 0, &mut out);
    }

    // 去重：同一 bundle id 只保留第一个（/Applications 优先于 ~/Applications）
    let mut seen: HashSet<String> = HashSet::new();
    out.retain(|a| seen.insert(a.bundle_id.clone()));

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<InstalledApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if name.ends_with(".app") {
            if let Some(app) = read_bundle(&path) {
                out.push(app);
            }
        } else if depth < 1 && path.is_dir() {
            scan_dir(&path, depth + 1, out);
        }
    }
}

/// 从 `Contents/Info.plist` 读出应用信息。
///
/// plist 可能是 XML 也可能是二进制格式（系统自带 App 基本都是二进制），
/// `plist` crate 两种都吃——它本来就在 Tauri 的依赖树里，不增加体积。
fn read_bundle(app: &Path) -> Option<InstalledApp> {
    let info = app.join("Contents").join("Info.plist");
    let value = plist::Value::from_file(&info).ok()?;
    let dict = value.as_dictionary()?;

    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;

    let stem = app
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("未命名")
        .to_string();

    let name = dict
        .get("CFBundleDisplayName")
        .and_then(|v| v.as_string())
        .or_else(|| dict.get("CFBundleName").and_then(|v| v.as_string()))
        // 有些 App 的 CFBundleName 是 `$PRODUCT_NAME` 这类未展开的宏，退回文件名
        .filter(|s| !s.is_empty() && !s.starts_with('$'))
        .map(|s| s.to_string())
        .unwrap_or(stem);

    let version = dict
        .get("CFBundleShortVersionString")
        .and_then(|v| v.as_string())
        .map(|s| s.to_string());

    Some(InstalledApp {
        name,
        bundle_id,
        path: app.to_string_lossy().to_string(),
        version,
    })
}

// ---------------------------------------------------------------- 启动应用

/// 启动 App。优先用 bundle id（`open -b`），拿不到再退回路径。
///
/// 不直接用 `open <path>` 是因为 App 可能被移动过、或者同名 App 有多个副本，
/// bundle id 是唯一且稳定的。
pub fn launch_app(bundle_id: &str, path: Option<&str>) -> Result<(), String> {
    if bundle_id.trim().is_empty() {
        return Err("没有指定 bundle id".into());
    }
    let mut cmd = Command::new("open");
    cmd.arg("-b").arg(bundle_id);
    if let Some(p) = path.filter(|p| !p.trim().is_empty()) {
        // `-b` 找不到时 `open` 不会自动用路径，这里只作为附加信息，不参与决策
        let _ = p;
    }

    let out = cmd
        .output()
        .map_err(|e| format!("无法执行 open：{e}"))?;
    if out.status.success() {
        return Ok(());
    }

    // `-b` 失败时退回路径启动（App 没注册到 LaunchServices 的常见情况）
    if let Some(p) = path.filter(|p| !p.trim().is_empty()) {
        let out2 = Command::new("open")
            .arg(p)
            .output()
            .map_err(|e| format!("无法执行 open：{e}"))?;
        if out2.status.success() {
            return Ok(());
        }
        return Err(format!(
            "打开失败：{}",
            String::from_utf8_lossy(&out2.stderr).trim()
        ));
    }

    Err(format!(
        "打开失败：{}",
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// 启动 App 并等它出现在进程列表里，返回 pid。
///
/// `wait_ms = 0` 表示不等待（只求启动命令成功，pid 拿不到就给 0）。
/// 等的是"进程出现"而不是"窗口就绪"——后者要 AX 观察者，v1 再做。
pub fn launch_app_and_wait(
    bundle_id: &str,
    path: Option<&str>,
    wait_ms: u64,
) -> Result<i32, String> {
    // 已经在跑的话 `open -b` 只是激活到前台，pid 立刻就有
    if let Some(pid) = pid_of_bundle(bundle_id) {
        launch_app(bundle_id, path)?;
        return Ok(pid);
    }

    launch_app(bundle_id, path)?;
    if wait_ms == 0 {
        return Ok(0);
    }

    let deadline = Instant::now() + Duration::from_millis(wait_ms);
    loop {
        if let Some(pid) = pid_of_bundle(bundle_id) {
            return Ok(pid);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "App 已启动，但 {wait_ms}ms 内没出现在进程列表里（可能启动很慢，或被系统拦下）"
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_line() {
        let a = parse_line("Safari\t1234\tcom.apple.Safari\ttrue").unwrap();
        assert_eq!(a.pid, 1234);
        assert_eq!(a.name, "Safari");
        assert_eq!(a.bundle_id.as_deref(), Some("com.apple.Safari"));
        assert!(a.is_frontmost);
    }

    #[test]
    fn parse_line_without_bundle_id() {
        let a = parse_line("MyTool\t99\t\tfalse").unwrap();
        assert_eq!(a.bundle_id, None);
        assert!(!a.is_frontmost);
    }

    #[test]
    fn reject_malformed_lines() {
        assert!(parse_line("").is_none());
        assert!(parse_line("only\tone").is_none());
        assert!(parse_line("Name\tabc\tbid\tfalse").is_none());
    }

    // ------------------------------------------------------------ 已安装应用

    /// 造一个临时 .app bundle，返回它的根目录（调用方负责删）。
    fn fake_app(root: &Path, dir: &str, name: &str, plist: &str) -> PathBuf {
        let app = root.join(dir);
        let contents = app.join("Contents");
        std::fs::create_dir_all(&contents).unwrap();
        std::fs::write(contents.join("Info.plist"), plist).unwrap();
        let _ = name;
        app
    }

    fn tmp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "macrpa-apps-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const XML_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.example.demo</string>
    <key>CFBundleName</key><string>演示</string>
    <key>CFBundleShortVersionString</key><string>1.2.3</string>
</dict>
</plist>"#;

    #[test]
    fn reads_app_from_info_plist() {
        let root = tmp_root("read");
        let app = fake_app(&root, "Demo.app", "Demo", XML_PLIST);
        let info = read_bundle(&app).expect("应当能读出 bundle 信息");
        assert_eq!(info.bundle_id, "com.example.demo");
        assert_eq!(info.name, "演示");
        assert_eq!(info.version.as_deref(), Some("1.2.3"));
        assert!(info.path.ends_with("Demo.app"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn skips_bundle_without_identifier() {
        let root = tmp_root("noid");
        let app = fake_app(
            &root,
            "Broken.app",
            "Broken",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>坏</string></dict></plist>"#,
        );
        assert!(read_bundle(&app).is_none(), "没有 bundle id 的 App 不能进列表");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_finds_nested_group_apps_and_ignores_noise() {
        let root = tmp_root("scan");
        fake_app(&root, "One.app", "One", XML_PLIST);
        // 分组目录里再放一个（/Applications/Adobe X/Ps.app 这种结构）
        fake_app(&root, "Group/Two.app", "Two", XML_PLIST);
        // 噪音：普通文件、隐藏目录
        std::fs::write(root.join("readme.txt"), "x").unwrap();
        std::fs::create_dir_all(root.join(".hidden/Three.app")).unwrap();

        let mut out = Vec::new();
        scan_dir(&root, 0, &mut out);
        // 两个 app 的 bundle id 相同，这里只看扫描数量（去重在上层）
        assert_eq!(out.len(), 2, "{out:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    /// 真机冒烟：`cargo test -p macrpa-platform -- --ignored --nocapture`
    /// 不放在默认测试里，是因为它依赖这台机器上装了什么。
    #[test]
    #[ignore]
    fn smoke_real_system() {
        let apps = installed_apps();
        println!("扫到 {} 个 App", apps.len());
        for a in apps.iter().take(5) {
            println!("  {} · {} · {:?}", a.name, a.bundle_id, a.version);
        }
        assert!(apps.len() > 5, "至少应该扫到几个 App");
        // 用 App Store 当样本：所有 Mac 都有，且在 /System/Applications 里
        assert!(apps.iter().any(|a| a.bundle_id == "com.apple.AppStore"));
        // Finder 不在扫描范围（它躺在 /System/Library/CoreServices），
        // 但 bundle id → pid 这条路要能查到它
        assert!(pid_of_bundle("com.apple.finder").is_some());
        // Finder 永远在跑，用它验证 bundle id → pid 这条路
        assert!(pid_of_bundle("com.apple.finder").is_some());
        assert!(pid_of_bundle("com.example.not-running").is_none());

        // 启动路径：Finder 本来就在跑，`open -b` 只是把它激活到前台，
        // 这样能验证整条链路又不会在你屏幕上多开一个窗口。
        let pid = launch_app_and_wait("com.apple.finder", None, 3000).expect("应当能打开 Finder");
        println!("Finder pid = {pid}");
        assert!(pid > 0);

        // 不存在的 bundle id 必须报错，不能静默成功
        assert!(launch_app_and_wait("com.example.definitely-not-installed", None, 800).is_err());
    }

    #[test]
    fn launch_requires_bundle_id() {
        assert!(launch_app("", None).is_err());
        assert!(launch_app("   ", None).is_err());
    }
}
