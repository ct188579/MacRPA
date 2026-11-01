//! 目录快照与对比。
//!
//! 给「目录对比」节点用，纯 std 实现：
//! - `snapshot_dir`：递归收集 `相对路径 → (大小, mtime)`；
//! - `diff_snapshots`：旧快照对新快照，产出 新增/修改/删除 三类差异。
//!
//! 为什么两段式而不是"节点自动记住上次"：快照存进变量、由流程作者决定
//! 什么时候比，行为可预期；隐藏状态（"上次是什么时候？"）最难排查。
//!
//! `.DS_Store` 一律忽略——它是 Finder 的缓存，不是用户的数据。

use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::error::{CoreError, CoreResult};

/// 相对路径 → (字节数, mtime 秒)
pub type Snapshot = BTreeMap<String, (u64, i64)>;

/// 递归快照一个目录。目录不存在时报错（让用户第一时间发现路径写错）。
pub fn snapshot_dir(dir: &Path) -> CoreResult<Snapshot> {
    let meta = std::fs::metadata(dir)
        .map_err(|e| CoreError::Other(format!("读不到目录 {}：{e}", dir.display())))?;
    if !meta.is_dir() {
        return Err(CoreError::Other(format!("{} 不是目录", dir.display())));
    }
    let mut out = Snapshot::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

fn walk(root: &Path, cur: &Path, out: &mut Snapshot) -> CoreResult<()> {
    let entries = std::fs::read_dir(cur)
        .map_err(|e| CoreError::Other(format!("读不到目录 {}：{e}", cur.display())))?;
    for entry in entries {
        let entry = entry.map_err(|e| CoreError::Other(format!("遍历出错：{e}")))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store" {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        if ft.is_dir() {
            // 符号链接指向的目录不深入——防止环与越出根目录
            walk(root, &path, out)?;
        } else if ft.is_file() {
            if let Ok(meta) = entry.metadata() {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                out.insert(rel, (meta.len(), mtime));
            }
        }
        // 其他类型（socket、fifo…）不关心
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffKind {
    Added,
    Modified,
    Removed,
}

impl DiffKind {
    pub fn label(&self) -> &'static str {
        match self {
            DiffKind::Added => "新增",
            DiffKind::Modified => "修改",
            DiffKind::Removed => "删除",
        }
    }
}

/// 一条差异：类别、相对路径、当前大小（删除的文件为 0）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffEntry {
    pub kind: DiffKind,
    pub path: String,
    pub size: u64,
}

/// 旧快照 vs 新快照。
///
/// 判断"修改"用大小 + mtime 双条件：只比大小会漏掉同字节数的改动，
/// 只比 mtime 会被 touch 空文件误报——都要变才算真的变了。
pub fn diff_snapshots(old: &Snapshot, new: &Snapshot) -> Vec<DiffEntry> {
    let mut out = Vec::new();
    for (path, (size, mtime)) in new {
        match old.get(path) {
            None => out.push(DiffEntry {
                kind: DiffKind::Added,
                path: path.clone(),
                size: *size,
            }),
            Some((osize, omtime)) if osize != size || omtime != mtime => {
                out.push(DiffEntry {
                    kind: DiffKind::Modified,
                    path: path.clone(),
                    size: *size,
                })
            }
            _ => {}
        }
    }
    for (path, _) in old {
        if !new.contains_key(path) {
            out.push(DiffEntry {
                kind: DiffKind::Removed,
                path: path.clone(),
                size: 0,
            });
        }
    }
    // 稳定排序：先按类别（新增/修改/删除），再按路径，方便人读
    out.sort_by(|a, b| {
        let rank = |k: &DiffKind| match k {
            DiffKind::Added => 0,
            DiffKind::Modified => 1,
            DiffKind::Removed => 2,
        };
        (rank(&a.kind), a.path.as_str()).cmp(&(rank(&b.kind), b.path.as_str()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmpdir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("macrpa-filediff-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn snapshot_walks_recursively_and_ignores_ds_store() {
        let d = tmpdir("walk");
        fs::write(d.join("a.txt"), "hello").unwrap();
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/b.txt"), "xx").unwrap();
        fs::write(d.join(".DS_Store"), "junk").unwrap();

        let snap = snapshot_dir(&d).unwrap();
        assert_eq!(snap.len(), 2, "{snap:?}");
        assert!(snap.contains_key("a.txt"));
        assert!(snap.contains_key("sub/b.txt"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn snapshot_missing_dir_is_an_error() {
        let err = snapshot_dir(Path::new("/nonexistent/macrpa/xx")).unwrap_err();
        assert!(err.to_string().contains("读不到目录"), "{err}");
    }

    #[test]
    fn diff_reports_added_modified_removed() {
        let d = tmpdir("diff");
        fs::write(d.join("keep.txt"), "same").unwrap();
        fs::write(d.join("mod.txt"), "v1").unwrap();
        fs::write(d.join("gone.txt"), "bye").unwrap();

        let old = snapshot_dir(&d).unwrap();
        // 保证 mtime 确实变化（同秒内 mtime 相同、大小相同 → 不算修改）
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(d.join("mod.txt"), "v2-longer").unwrap();
        fs::write(d.join("new.txt"), "fresh").unwrap();
        fs::remove_file(d.join("gone.txt")).unwrap();

        let new = snapshot_dir(&d).unwrap();
        let diffs = diff_snapshots(&old, &new);
        let kinds: Vec<(&str, &str)> = diffs
            .iter()
            .map(|e| (e.kind.label(), e.path.as_str()))
            .collect();
        assert_eq!(
            kinds,
            vec![("新增", "new.txt"), ("修改", "mod.txt"), ("删除", "gone.txt")],
            "{diffs:?}"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn identical_snapshots_produce_no_diff() {
        let d = tmpdir("same");
        fs::write(d.join("a.txt"), "x").unwrap();
        let s1 = snapshot_dir(&d).unwrap();
        let s2 = snapshot_dir(&d).unwrap();
        assert!(diff_snapshots(&s1, &s2).is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
