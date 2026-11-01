//! 流程版本快照。
//!
//! 刻意**不做 Git**：没有对象库、没有 diff 算法、没有冲突合并。
//! 每次内容变化就存一份完整 JSON，恢复就是整份覆盖。
//!
//! 为什么这样够用：流程是用户资产，他需要的是"回到一个已知能跑的状态"，
//! 而不是"把两个版本合并"。diff 算法的复杂度全在边界情况上（移动节点算改还是删+增？
//! 改字段顺序算不算变化？），收益却只有"少占几十 KB"。
//! **一个不会出错的东西，胜过一个小巧但偶尔出错的东西。**

use std::path::{Path, PathBuf};

use macrpa_core::flow::Flow;
use serde::{Deserialize, Serialize};

/// 每个流程保留多少份。超过就删最旧的。
///
/// 50 份按 20 KB 算也就 1 MB，对磁盘可以忽略；
/// 但足够覆盖"改坏了想往回退几步"的全部真实场景。
const KEEP: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotMeta {
    /// 文件名去掉 `.json`，也是时间戳，天然可排序
    pub id: String,
    /// 本地时间 `YYYY-MM-DD HH:MM:SS`
    pub at: String,
    pub node_count: usize,
    pub edge_count: usize,
    /// 与上一份相比的人话摘要
    pub summary: String,
    /// 触发原因（手动保存 / 恢复前自动存档 …）
    pub reason: Option<String>,
    pub bytes: u64,
}

/// 落盘格式。`flow` 内嵌而不是直接存 Flow，是为了将来加元信息时不用迁移旧文件。
#[derive(Debug, Serialize, Deserialize)]
struct SnapshotFile {
    at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    flow: Flow,
}

pub fn dir_of(data_dir: &Path, flow_id: &str) -> PathBuf {
    data_dir.join("snapshots").join(sanitize(flow_id))
}

/// flow_id 会进文件名，必须挡住 `../` 之类的东西。
///
/// 我们的 id 是 `flow-xxxxxxxx`，但导入的流程文件可能带任意 id。
fn sanitize(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".into()
    } else {
        cleaned
    }
}

/// 存一份快照。`reason` 会显示在列表里（例如"恢复前自动存档"）。
pub fn create(data_dir: &Path, flow: &Flow, reason: Option<&str>) -> Result<SnapshotMeta, String> {
    let dir = dir_of(data_dir, &flow.id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建快照目录失败：{e}"))?;

    let now = chrono::Local::now();
    // 毫秒级时间戳：连点两次"保存"也不会互相覆盖
    let id = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let at = now.format("%Y-%m-%d %H:%M:%S").to_string();

    let prev = latest_flow(&dir);
    let summary = summarize(prev.as_ref(), flow);

    let payload = SnapshotFile {
        at: at.clone(),
        reason: reason.map(|s| s.to_string()),
        flow: flow.clone(),
    };
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{id}.json"));
    std::fs::write(&path, &text).map_err(|e| format!("写入快照失败：{e}"))?;

    prune(&dir);

    Ok(SnapshotMeta {
        id,
        at,
        node_count: flow.nodes.len(),
        edge_count: flow.edges.len(),
        summary,
        reason: reason.map(|s| s.to_string()),
        bytes: text.len() as u64,
    })
}

/// 列出某个流程的全部快照，**新的在前**。
pub fn list(data_dir: &Path, flow_id: &str) -> Vec<SnapshotMeta> {
    let dir = dir_of(data_dir, flow_id);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            let id = p.file_stem()?.to_str()?.to_string();
            Some((id, p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0)); // 时间戳命名，字符串倒序即时间倒序

    let mut out = Vec::new();
    let mut prev: Option<Flow> = None;
    for (id, path) in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(snap) = serde_json::from_str::<SnapshotFile>(&text) else {
            tracing::warn!("快照 {:?} 解析失败，跳过", path);
            continue;
        };
        // 摘要按"这份相对它后面那份（更旧的）改了什么"来算，和 create 时一致
        let summary = summarize(prev.as_ref(), &snap.flow);
        out.push(SnapshotMeta {
            id,
            at: snap.at,
            node_count: snap.flow.nodes.len(),
            edge_count: snap.flow.edges.len(),
            summary,
            reason: snap.reason,
            bytes: text.len() as u64,
        });
        prev = Some(snap.flow);
    }
    out
}

/// 读一份快照里的流程。
pub fn load(data_dir: &Path, flow_id: &str, snapshot_id: &str) -> Result<Flow, String> {
    // snapshot_id 同样会拼进路径，先挡一遍
    if sanitize(snapshot_id) != snapshot_id {
        return Err("快照 ID 不合法".into());
    }
    let path = dir_of(data_dir, flow_id).join(format!("{snapshot_id}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("读取快照失败：{e}"))?;
    let snap: SnapshotFile =
        serde_json::from_str(&text).map_err(|e| format!("快照格式不对：{e}"))?;
    Ok(snap.flow)
}

/// 最新一份快照里的流程（用于算摘要）。
fn latest_flow(dir: &Path) -> Option<Flow> {
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            p.file_stem().and_then(|s| s.to_str()).map(str::to_string)
        })
        .collect();
    ids.sort();
    let last = ids.last()?;
    let text = std::fs::read_to_string(dir.join(format!("{last}.json"))).ok()?;
    serde_json::from_str::<SnapshotFile>(&text).ok().map(|s| s.flow)
}

/// 只留最新 KEEP 份。
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut ids: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            // 先把 id 拷成 String，再交出 p 的所有权：
            // 直接在 map 里同时用 p 的借用和移动，借用会活到闭包结束。
            let id = p.file_stem().and_then(|s| s.to_str())?.to_string();
            Some((id, p))
        })
        .collect();
    if ids.len() <= KEEP {
        return;
    }
    ids.sort_by(|a, b| b.0.cmp(&a.0)); // 新的在前
    for (_, path) in ids.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(path);
    }
}

/// 人话摘要：只说数量和名称的变化，不试图描述"改了哪个字段"。
///
/// 描述字段级变化需要 diff，而 diff 的边界情况比它的价值多。
/// 用户看"删除 2 个节点、新增 1 条连线"就足以判断"这份要不要恢复"。
fn summarize(prev: Option<&Flow>, cur: &Flow) -> String {
    let Some(prev) = prev else {
        return "初始快照".into();
    };

    let mut parts: Vec<String> = Vec::new();

    if prev.name != cur.name {
        parts.push(format!("改名「{}」→「{}」", prev.name, cur.name));
    }

    match cur.nodes.len().cmp(&prev.nodes.len()) {
        std::cmp::Ordering::Greater => parts.push(format!("新增 {} 个节点", cur.nodes.len() - prev.nodes.len())),
        std::cmp::Ordering::Less => parts.push(format!("删除 {} 个节点", prev.nodes.len() - cur.nodes.len())),
        std::cmp::Ordering::Equal => {}
    }

    match cur.edges.len().cmp(&prev.edges.len()) {
        std::cmp::Ordering::Greater => parts.push(format!("新增 {} 条连线", cur.edges.len() - prev.edges.len())),
        std::cmp::Ordering::Less => parts.push(format!("删除 {} 条连线", prev.edges.len() - cur.edges.len())),
        std::cmp::Ordering::Equal => {}
    }

    if parts.is_empty() {
        // 节点/连线数量没变，但内容变了 —— 多半是改了某个节点的参数
        if serde_json::to_string(prev).ok() == serde_json::to_string(cur).ok() {
            "无变化".into()
        } else {
            "修改了节点配置".into()
        }
    } else {
        parts.join("、")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use macrpa_core::flow::{Node, NodeKind};

    fn tmp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("macrpa-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn flow_with(n: usize) -> Flow {
        let mut f = Flow::new("flow-test", "测试流程");
        for i in 0..n {
            f.add_node(Node::new(
                format!("n{i}"),
                format!("节点{i}"),
                NodeKind::Placeholder { note: String::new() },
            ));
        }
        f
    }

    #[test]
    fn create_then_list_returns_it() {
        let dir = tmp();
        let f = flow_with(3);
        let meta = create(&dir, &f, Some("手动")).unwrap();
        assert_eq!(meta.node_count, 3);
        assert_eq!(meta.summary, "初始快照");

        let list = list(&dir, &f.id);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, meta.id);
        assert_eq!(list[0].reason.as_deref(), Some("手动"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn second_snapshot_summarizes_the_delta() {
        let dir = tmp();
        create(&dir, &flow_with(3), None).unwrap();
        let meta = create(&dir, &flow_with(5), None).unwrap();
        assert_eq!(meta.summary, "新增 2 个节点", "{}", meta.summary);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn same_shape_but_changed_config_is_reported() {
        let dir = tmp();
        let mut a = flow_with(2);
        create(&dir, &a, None).unwrap();
        a.name = "改过名字".into();
        let meta = create(&dir, &a, None).unwrap();
        assert!(meta.summary.contains("改名"), "{}", meta.summary);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_is_newest_first() {
        let dir = tmp();
        let f = flow_with(1);
        let first = create(&dir, &f, None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = create(&dir, &f, None).unwrap();
        let list = list(&dir, &f.id);
        assert_eq!(list[0].id, second.id);
        assert_eq!(list[1].id, first.id);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_returns_the_same_flow() {
        let dir = tmp();
        let f = flow_with(4);
        let meta = create(&dir, &f, None).unwrap();
        let back = load(&dir, &f.id, &meta.id).unwrap();
        assert_eq!(back.nodes.len(), 4);
        assert_eq!(back.name, f.name);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn path_traversal_in_ids_is_blocked() {
        let dir = tmp();
        let f = flow_with(1);
        assert!(load(&dir, &f.id, "../../etc/passwd").is_err());
        // 非法 id 会被规整，不会真的写到上级目录
        assert_eq!(sanitize("../../evil"), "______evil");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn prune_keeps_only_the_newest() {
        let dir = tmp();
        let f = flow_with(1);
        for _ in 0..(KEEP + 5) {
            create(&dir, &f, None).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(list(&dir, &f.id).len(), KEEP);
        std::fs::remove_dir_all(&dir).ok();
    }
}
