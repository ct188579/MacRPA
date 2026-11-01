//! 路径小工具。
//!
//! 节点属性面板里几乎所有路径输入框的占位符都写着 `~/Downloads/...`，
//! 但 `std::fs` 不认 `~`——不展开的话会在**当前工作目录**下建一个字面量叫
//! `~` 的文件夹，用户以为存到下载目录了，其实存到了 `dist/~/Downloads`。
//!
//! 之前只有 `mac_util` / 浏览器 / shell 几个节点各自写了展开逻辑，
//! 其余节点（表格、文件、截图、OCR、PDF、AI 产物）都没展开。这里收成一份。

/// 把开头的 `~` 换成家目录。
///
/// 只处理两种写法：`~` 和 `~/xxx`。`~user/xxx` 不支持——macOS 上没人这么用，
/// 认错了反而危险。拿不到 `HOME` 时原样返回（宁可报"路径不存在"，
/// 也不要瞎猜一个目录写进去）。
pub fn expand_tilde(path: &str) -> String {
    let p = path.trim();
    let rest = if p == "~" {
        ""
    } else if let Some(r) = p.strip_prefix("~/") {
        r
    } else {
        return path.to_string();
    };
    match std::env::var_os("HOME") {
        Some(home) => {
            let home = std::path::PathBuf::from(home);
            if rest.is_empty() {
                home.to_string_lossy().to_string()
            } else {
                home.join(rest).to_string_lossy().to_string()
            }
        }
        None => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_home_prefix() {
        let home = std::env::var("HOME").expect("测试机上应该有 HOME");
        assert_eq!(expand_tilde("~/Downloads/a.csv"), format!("{home}/Downloads/a.csv"));
        assert_eq!(expand_tilde("~"), home);
    }

    #[test]
    fn leaves_other_paths_alone() {
        // 绝对路径、相对路径、以及"中间带波浪号"的都不动
        assert_eq!(expand_tilde("/tmp/a.txt"), "/tmp/a.txt");
        assert_eq!(expand_tilde("a/b.txt"), "a/b.txt");
        assert_eq!(expand_tilde("/tmp/~backup/a"), "/tmp/~backup/a");
        // `~user` 不支持：认不出来就别动
        assert_eq!(expand_tilde("~root/x"), "~root/x");
    }
}
