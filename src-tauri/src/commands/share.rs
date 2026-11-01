//! 局域网共享的界面侧支撑：只剩「用系统面板选文件 / 文件夹」。
//!
//! 共享本身是一个流程节点（`lan_share`），由引擎调用 core 的
//! `share::start_global` / `stop_global`——会话是进程级的，所以节点跑完之后
//! 链接依然有效，直到流程里再跑一个 stop 动作或退出应用。
//! 这里只留选择器：节点属性面板里点「选择文件」，比让用户手打绝对路径友好得多。

/// 用系统原生面板选文件 / 文件夹，返回 POSIX 绝对路径。
///
/// 为什么不用 `<input type=file>`：浏览器控件只给 File 对象，拿不到真实路径，
/// 而共享服务要按路径读盘。`osascript` 的 `choose file/folder` 是标准附加库，
/// 零依赖、不需要额外权限；用户取消（-128）时返回空列表而不是报错。
#[tauri::command]
pub fn pick_share_paths(kind: String) -> Result<Vec<String>, String> {
    let script = if kind == "folder" {
        "set f to choose folder with prompt \"选择文件夹\"\nreturn POSIX path of f"
    } else {
        "set fs to choose file with prompt \"选择文件\" with multiple selections allowed\n\
         set out to \"\"\n\
         repeat with f in fs\n\
           set out to out & (POSIX path of f) & linefeed\n\
         end repeat\n\
         return out"
    };

    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| format!("打开文件选择器失败：{e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // -128 = 用户点了取消。这不是错误，别弹红条
        if err.contains("-128") || err.contains("User canceled") || err.contains("用户已取消") {
            return Ok(Vec::new());
        }
        return Err(format!("选择文件失败：{}", err.trim()));
    }

    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// 用系统原生面板选「保存位置」（`choose file name`）：给生图 / 视频这类
/// 要**写出新文件**的节点挑目录和文件名，返回完整 POSIX 路径，取消返回 None。
///
/// 不复用 `pick_share_paths`：那是「选已存在的文件」（choose file），
/// 这里选的是还不存在的目标文件名（`default name` 预填到对话框）。
#[tauri::command]
pub fn pick_save_path(title: String, default_name: String) -> Result<Option<String>, String> {
    let title = if title.trim().is_empty() {
        "选择保存位置".to_string()
    } else {
        title
    };
    // AppleScript 字符串里的引号要转义；文件名本身允许为空（不预填）
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = if default_name.trim().is_empty() {
        format!("set f to choose file name with prompt \"{}\"\nreturn POSIX path of f", esc(&title))
    } else {
        format!(
            "set f to choose file name with prompt \"{}\" default name \"{}\"\nreturn POSIX path of f",
            esc(&title),
            esc(default_name.trim())
        )
    };

    let out = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| format!("打开保存对话框失败：{e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        // -128 = 用户点了取消，不算错误
        if err.contains("-128") || err.contains("User canceled") || err.contains("用户已取消") {
            return Ok(None);
        }
        return Err(format!("选择保存位置失败：{}", err.trim()));
    }

    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if path.is_empty() { None } else { Some(path) })
}
