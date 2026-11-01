//! 用户自定义节点的存取与校验。
//!
//! 单独一个文件 `custom-nodes.json`，不混进 `settings.json`：
//! 1. 这份清单会被用户**手工编辑**，也经常整份拷给别人（"我这个 ERP 节点送你"）；
//! 2. `settings.json` 里全是本机凭证，混在一起以后就没法分享了。
//!
//! 清单里**不放凭证**：命令要用的 token 走流程变量或环境变量。
//! 写进清单等于跟着导出、分享一起泄露——和 webhook 地址同一个道理。

use std::path::{Path, PathBuf};

use macrpa_core::custom_node::{self, CustomNode};
use serde::Serialize;

pub fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("custom-nodes.json")
}

/// 原始文本。编辑器要显示原文，所以不能只回解析后的结构——
/// 用户手写的缩进和注释顺序，回存时被重排一遍会让人以为文件被改坏了。
pub fn raw(data_dir: &Path) -> String {
    std::fs::read_to_string(file(data_dir)).unwrap_or_default()
}

pub fn load(data_dir: &Path) -> Result<Vec<CustomNode>, String> {
    custom_node::parse(&raw(data_dir)).map_err(|e| e.to_string())
}

/// 引擎用：读不出来就当空表。
///
/// **不在这里让流程失败**：清单坏了是"面板上少几个节点"，用户还能进设置修；
/// 让所有流程都跑不起来就没法自救了。真正跑的时候缺哪个 id，引擎会点名报错。
pub fn engine_config(data_dir: &Path) -> Vec<CustomNode> {
    load(data_dir).unwrap_or_default()
}

/// 保存前先解析一遍：坏清单不落盘。
///
/// 落盘之后再报错的代价是——用户重启后发现所有自定义节点都不见了，
/// 而文件里躺着他刚写坏的那一版。
pub fn save(data_dir: &Path, text: &str) -> Result<Vec<CustomNode>, String> {
    let list = custom_node::parse(text).map_err(|e| e.to_string())?;
    let path = file(data_dir);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("写入失败：{e}"))?;
    Ok(list)
}

/// 给界面的一份快照：结构 + 原文 + 解析错误。
///
/// `error` 单独给出来，而不是让整个命令失败：文件坏了也要能看到原文，
/// 否则用户在界面上连"哪里写错了"都看不到，只能去 Finder 里找文件。
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub nodes: Vec<CustomNode>,
    pub raw: String,
    pub error: Option<String>,
    /// 文件路径，界面上显示一行"存在哪"，方便备份和分享
    pub path: String,
}

pub fn view(data_dir: &Path) -> View {
    let raw = raw(data_dir);
    let (nodes, error) = match custom_node::parse(&raw) {
        Ok(n) => (n, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    View {
        nodes,
        raw,
        error,
        path: file(data_dir).to_string_lossy().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        // 用自增计数而不是时间戳：并行跑测试时时间戳可能撞（时钟粒度是微秒级），
        // 撞了就是"两个测试共用一个目录"，表现成随机失败
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "macrpa-custom-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_reads_as_empty() {
        let dir = tmp();
        assert!(load(&dir).unwrap().is_empty());
        assert_eq!(raw(&dir), "");
        assert!(engine_config(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tmp();
        let text = r#"[{"id":"a","label":"A","exec":{"kind":"shell","program":"ls"}}]"#;
        save(&dir, text).unwrap();
        assert_eq!(load(&dir).unwrap().len(), 1);
        assert_eq!(raw(&dir), text, "原文要原样保留");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_is_rejected_before_it_lands_on_disk() {
        let dir = tmp();
        let good = r#"[{"id":"a","label":"A","exec":{"kind":"shell","program":"ls"}}]"#;
        save(&dir, good).unwrap();
        // 写坏的清单不该覆盖掉好的那份
        assert!(save(&dir, r#"[{"id": "B", "label": "B"}]"#).is_err());
        assert_eq!(raw(&dir), good);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_reports_the_parse_error_but_still_shows_the_text() {
        let dir = tmp();
        std::fs::write(file(&dir), "{ 这不是 JSON }").unwrap();
        let v = view(&dir);
        assert!(v.nodes.is_empty());
        assert!(v.error.is_some(), "坏文件要能看出坏在哪");
        assert!(v.raw.contains("这不是 JSON"), "原文要留着，否则用户没法修");
        // 引擎侧则要静默降级，不能让整条流程起不来
        assert!(engine_config(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
