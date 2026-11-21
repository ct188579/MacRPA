//! Android 控制的轻量 ADB 适配层。
//!
//! 不依赖 Android SDK crate 或常驻服务：通过系统安装的 `adb` 调用设备命令。

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::{CoreError, CoreResult};

const UI_XML: &str = "/sdcard/macrpa-window.xml";

/// 打包后的 App 从 Finder 启动时 PATH 很短（通常只有 /usr/bin:/bin:/usr/sbin:/sbin），
/// 用户即使装了 Platform-Tools 也会「找不到 adb」。这里按常见安装位置补一遍。
/// 屏幕镜像模块要自己拼 `adb push` / `adb forward`，需要同一个 adb 路径。
pub fn adb_path() -> PathBuf {
    adb_bin()
}

fn adb_bin() -> PathBuf {
    if let Ok(p) = std::env::var("ADB") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    let mut candidates = Vec::new();
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(root) = std::env::var(var) {
            candidates.push(PathBuf::from(root).join("platform-tools/adb"));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join("Library/Android/sdk/platform-tools/adb"));
    }
    for p in ["/opt/homebrew/bin/adb", "/usr/local/bin/adb", "/opt/local/bin/adb"] {
        candidates.push(PathBuf::from(p));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("adb"))
}

#[derive(Debug, Clone, Serialize)]
pub struct AndroidDevice {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub product: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum SelectorBy {
    Text,
    ResourceId,
    ContentDescription,
}

#[derive(Debug, Clone)]
pub struct UiNode {
    pub text: String,
    pub resource_id: String,
    pub content_description: String,
    pub bounds: Option<(i32, i32, i32, i32)>,
}

pub fn list_devices() -> CoreResult<Vec<AndroidDevice>> {
    let output = adb_output(None, &["devices", "-l"])?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(stdout
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?.to_string();
            let state = fields.next()?.to_string();
            if serial.starts_with('*') || serial.starts_with("List") {
                return None;
            }
            let mut model = None;
            let mut product = None;
            for field in fields {
                if let Some(v) = field.strip_prefix("model:") {
                    model = Some(v.replace('_', " "));
                } else if let Some(v) = field.strip_prefix("product:") {
                    product = Some(v.to_string());
                }
            }
            Some(AndroidDevice {
                serial,
                state,
                model,
                product,
            })
        })
        .collect())
}

pub fn launch(serial: &str, package: &str) -> CoreResult<()> {
    if !valid_package(package) {
        return Err(CoreError::Other(format!(
            "Android 包名格式无效：{package}"
        )));
    }
    run(serial, &["shell", "monkey", "-p", package, "1"])?;
    Ok(())
}

pub fn tap(serial: &str, x: i32, y: i32) -> CoreResult<()> {
    run(serial, &["shell", "input", "tap", &x.to_string(), &y.to_string()])?;
    Ok(())
}

pub fn tap_selector(
    serial: &str,
    by: SelectorBy,
    selector: &str,
    timeout_ms: u64,
) -> CoreResult<UiNode> {
    let node = find_node(serial, by, selector, timeout_ms)?;
    let (x1, y1, x2, y2) = node
        .bounds
        .ok_or_else(|| CoreError::Other(format!("控件「{selector}」没有可点击的屏幕范围")))?;
    tap(serial, x1 + (x2 - x1) / 2, y1 + (y2 - y1) / 2)?;
    Ok(node)
}

pub fn type_text(serial: &str, text: &str) -> CoreResult<()> {
    let encoded = encode_input_text(text);
    run(serial, &["shell", "input", "text", &encoded])?;
    Ok(())
}

pub fn swipe(
    serial: &str,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> CoreResult<()> {
    run(
        serial,
        &[
            "shell",
            "input",
            "swipe",
            &x1.to_string(),
            &y1.to_string(),
            &x2.to_string(),
            &y2.to_string(),
            &duration_ms.to_string(),
        ],
    )?;
    Ok(())
}

pub fn key(serial: &str, keycode: &str) -> CoreResult<()> {
    const ALLOWED: &[&str] = &[
        "HOME",
        "BACK",
        "ENTER",
        "TAB",
        "DEL",
        "FORWARD_DEL",
        "ESCAPE",
        "DPAD_UP",
        "DPAD_DOWN",
        "DPAD_LEFT",
        "DPAD_RIGHT",
        "PAGE_UP",
        "PAGE_DOWN",
        "MOVE_HOME",
        "MOVE_END",
        "APP_SWITCH",
    ];
    let keycode = keycode.trim().to_ascii_uppercase();
    if !ALLOWED.contains(&keycode.as_str()) {
        return Err(CoreError::Other(format!(
            "不支持的 Android 按键：{keycode}"
        )));
    }
    run(serial, &["shell", "input", "keyevent", &format!("KEYCODE_{keycode}")])?;
    Ok(())
}

pub fn read_text(
    serial: &str,
    by: Option<SelectorBy>,
    selector: Option<&str>,
    timeout_ms: u64,
) -> CoreResult<String> {
    match (by, selector.filter(|s| !s.trim().is_empty())) {
        (Some(by), Some(selector)) => {
            let selector = selector.trim();
            dump_ui_until(serial, timeout_ms, |nodes| {
                collect_text(nodes, Some(by), Some(selector))
            })
        }
        _ => collect_text(&dump_ui(serial)?, None, None),
    }
}

fn collect_text(
    nodes: &[UiNode],
    by: Option<SelectorBy>,
    selector: Option<&str>,
) -> CoreResult<String> {
    let visible: Vec<&UiNode> = nodes
        .iter()
        .filter(|node| match (by, selector) {
            (Some(by), Some(selector)) => matches_selector(node, by, selector),
            _ => true,
        })
        .filter(|node| !node.text.trim().is_empty())
        .collect();
    if let (Some(by), Some(selector)) = (by, selector) {
        if visible.is_empty() {
            return Err(selector_error(selector, by, nodes));
        }
    }
    Ok(visible
        .into_iter()
        .map(|node| node.text.trim())
        .collect::<Vec<_>>()
        .join("\n"))
}

pub fn screenshot(serial: &str) -> CoreResult<Vec<u8>> {
    let output = adb_output(Some(serial), &["exec-out", "screencap", "-p"])?;
    if output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(output.stdout)
    } else {
        Err(CoreError::Other("ADB 没有返回有效的 PNG 截图".into()))
    }
}

pub fn find_node(
    serial: &str,
    by: SelectorBy,
    selector: &str,
    timeout_ms: u64,
) -> CoreResult<UiNode> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err(CoreError::Other("Android 控件定位内容不能为空".into()));
    }
    dump_ui_until(serial, timeout_ms, |nodes| {
        nodes
            .iter()
            .find(|node| matches_selector(node, by, selector))
            .cloned()
            .ok_or_else(|| selector_error(selector, by, nodes))
    })
}

/// 反复抓控件树，直到 `pick` 成功或超时。
///
/// 界面在加载中时 `uiautomator dump` 可能只返回半棵树，直接报「找不到控件」
/// 会让用户以为定位写错了。超时 0 表示只抓一次（保持原来的行为）。
fn dump_ui_until<T>(
    serial: &str,
    timeout_ms: u64,
    mut pick: impl FnMut(&[UiNode]) -> CoreResult<T>,
) -> CoreResult<T> {
    const POLL: Duration = Duration::from_millis(400);
    let timeout = Duration::from_millis(timeout_ms.min(600_000));
    let deadline = Instant::now() + timeout;
    loop {
        let picked = match dump_ui(serial) {
            Ok(nodes) => pick(&nodes),
            Err(e) => Err(e),
        };
        match picked {
            Ok(value) => return Ok(value),
            Err(e) => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(e);
                }
                std::thread::sleep((deadline - now).min(POLL));
            }
        }
    }
}

fn dump_ui(serial: &str) -> CoreResult<Vec<UiNode>> {
    run(
        serial,
        &["shell", "uiautomator", "dump", "--compressed", UI_XML],
    )?;
    let xml = adb_output(Some(serial), &["exec-out", "cat", UI_XML])?;
    // 删除设备上的临时 XML。清理失败不影响本次读取。
    let _ = adb_output(Some(serial), &["shell", "rm", "-f", UI_XML]);
    let xml = String::from_utf8_lossy(&xml.stdout);
    let mut nodes = Vec::new();
    for tag in xml.match_indices("<node ").map(|(i, _)| i) {
        let Some(end) = xml[tag..].find('>') else { continue };
        let attrs = parse_attributes(&xml[tag..tag + end + 1]);
        let bounds = attrs.get("bounds").and_then(|s| parse_bounds(s));
        nodes.push(UiNode {
            text: attrs.get("text").cloned().unwrap_or_default(),
            resource_id: attrs.get("resource-id").cloned().unwrap_or_default(),
            content_description: attrs.get("content-desc").cloned().unwrap_or_default(),
            bounds,
        });
    }
    if nodes.is_empty() {
        return Err(CoreError::Other(
            "Android 没返回界面控件树；确认设备已解锁，且当前界面允许读取控件".into(),
        ));
    }
    Ok(nodes)
}

fn parse_attributes(tag: &str) -> std::collections::HashMap<String, String> {
    let bytes = tag.as_bytes();
    let mut attrs = std::collections::HashMap::new();
    let mut i = 5; // `<node`
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_') {
            i += 1;
        }
        if name_start == i {
            i += 1;
            continue;
        }
        let name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'"' {
            continue;
        }
        i += 1;
        let value_start = i;
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i <= bytes.len() {
            attrs.insert(name.to_string(), decode_xml(&tag[value_start..i]));
        }
        i = i.saturating_add(1);
    }
    attrs
}

fn decode_xml(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_bounds(s: &str) -> Option<(i32, i32, i32, i32)> {
    let nums = s
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|part| !part.is_empty())
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (nums.len() == 4).then(|| (nums[0], nums[1], nums[2], nums[3]))
}

fn matches_selector(node: &UiNode, by: SelectorBy, selector: &str) -> bool {
    match by {
        SelectorBy::Text => node.text == selector,
        SelectorBy::ResourceId => node.resource_id == selector,
        SelectorBy::ContentDescription => node.content_description == selector,
    }
}

fn selector_error(selector: &str, by: SelectorBy, nodes: &[UiNode]) -> CoreError {
    let kind = match by {
        SelectorBy::Text => "文本",
        SelectorBy::ResourceId => "资源 ID",
        SelectorBy::ContentDescription => "无障碍描述",
    };
    let hints = nodes
        .iter()
        .filter(|node| !node.text.trim().is_empty())
        .take(8)
        .map(|node| node.text.trim())
        .collect::<Vec<_>>();
    CoreError::Other(if hints.is_empty() {
        format!("界面上没有找到{kind}「{selector}」")
    } else {
        format!(
            "界面上没有找到{kind}「{selector}」。当前可见文本：{}",
            hints.join(" / ")
        )
    })
}

fn run(serial: &str, args: &[&str]) -> CoreResult<Output> {
    if serial.trim().is_empty() {
        return Err(CoreError::Other("请选择一个 Android 设备".into()));
    }
    adb_output(Some(serial), args)
}

fn adb_output(serial: Option<&str>, args: &[&str]) -> CoreResult<Output> {
    let mut command = Command::new(adb_bin());
    if let Some(serial) = serial {
        command.args(["-s", serial]);
    }
    let output = command.args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CoreError::Other(
                "找不到 adb。请安装 Android SDK Platform-Tools，并确保 adb 在 PATH 中".into(),
            )
        } else {
            CoreError::Other(format!("启动 adb 失败：{e}"))
        }
    })?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else {
            detail
        };
        return Err(CoreError::Other(format!(
            "ADB 命令失败{}：{}",
            serial.map(|s| format!("（设备 {s}）")).unwrap_or_default(),
            if detail.is_empty() { "设备无响应" } else { &detail }
        )));
    }
    Ok(output)
}

fn valid_package(package: &str) -> bool {
    let mut segments = package.split('.');
    let valid_segment = |s: &str| {
        !s.is_empty()
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    segments.clone().count() >= 2 && segments.all(valid_segment)
}

fn encode_input_text(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            ' ' => out.push_str("%s"),
            '\n' | '\r' | '\t' => out.push(' '),
            '\\' | '"' | '\'' | '`' | '$' | '&' | ';' | '|' | '<' | '>' | '(' | ')' | '*' | '?' | '#' | '%' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out
}
