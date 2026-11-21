//! 官方流程模板。
//!
//! 模板就是**一条完整的流程 JSON**，和用户自己保存的流程同构——不发明第二种
//! 格式。这样「从模板新建」等价于「导入一份 JSON」，导入链路（校验、快照、
//! id 冲突处理）全都能复用，也不会出现"模板能表达但流程文件表达不了"的字段。
//!
//! JSON 放在 `templates/` 目录而不是内联字符串：既能被 `include_str!` 编进
//! 二进制（用户拿不到散落文件也不影响），又能直接打开改——改完跑一次
//! `cargo test -p macrpa-core templates` 就知道有没有写错字段名。
//!
//! **为什么必须有测试**：这些 JSON 是手写的，字段名抄错一个字母 serde 就整体
//! 失败，而用户点「用这个模板」时才发现。测试把每个模板都反序列化 + `validate()`
//! 一遍，等于把错误挡在提交前。

use std::sync::OnceLock;

use crate::error::{CoreError, CoreResult};
use crate::flow::Flow;

/// 一个模板的登记项。名称 / 描述 / 节点数都从 JSON 里读，这里只放
/// **JSON 里没有的东西**（分类、需要哪些权限），避免两处各写一份名字然后对不上。
struct Entry {
    /// `templates/<file>.json`
    file: &'static str,
    category: &'static str,
    /// 需要用户授权的系统能力；空 = 开箱即用
    needs: &'static [&'static str],
}

const ENTRIES: &[Entry] = &[
    Entry {
        file: "tpl-web-table",
        category: "网页",
        needs: &["辅助功能"],
    },
    Entry {
        file: "tpl-api-field",
        category: "监控",
        needs: &[],
    },
    Entry {
        file: "tpl-disk-guard",
        category: "系统",
        needs: &[],
    },
    Entry {
        file: "tpl-screenshot-ocr",
        category: "文字",
        needs: &["屏幕录制"],
    },
    Entry {
        file: "tpl-vision-click",
        category: "AI",
        needs: &["屏幕录制", "辅助功能", "AI 模型（需支持图片）"],
    },
    Entry {
        file: "tpl-window-arrange",
        category: "系统",
        needs: &["辅助功能"],
    },
    Entry {
        file: "tpl-wait-file",
        category: "文件",
        needs: &[],
    },
    Entry {
        file: "tpl-folder-backup",
        category: "文件",
        needs: &[],
    },
    Entry {
        file: "tpl-kb-qa",
        category: "AI",
        needs: &["AI 模型（对话；向量可选）"],
    },
    Entry {
        file: "tpl-desktop-form",
        category: "桌面",
        needs: &["辅助功能"],
    },
    Entry {
        file: "tpl-web-login",
        category: "网页",
        needs: &["Chrome / Edge / Chromium"],
    },
    Entry {
        file: "tpl-table-pipeline",
        category: "数据",
        needs: &["Excel 插件（office-excel）"],
    },
    Entry {
        file: "tpl-ai-table",
        category: "数据",
        needs: &["Excel 插件（office-excel）", "AI 模型（对话）"],
    },
    Entry {
        file: "tpl-price-watch",
        category: "监控",
        needs: &["Chrome / Edge / Chromium"],
    },
    Entry {
        file: "tpl-human-approve",
        category: "协作",
        needs: &[],
    },
    Entry {
        file: "tpl-ssh-check",
        category: "系统",
        needs: &["SSH 主机"],
    },
    Entry {
        file: "tpl-android-checkin",
        category: "手机",
        needs: &["Android Platform-Tools", "USB 调试授权"],
    },
];

/// 模板对外的样子（前端列表用）。
///
/// 字段用 `String` 而不是 `&'static str`：用户自己「另存为模板」的那部分
/// 是运行时从磁盘读的，生命周期不是 'static。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TemplateMeta {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub node_count: usize,
    pub needs: Vec<String>,
}

struct Loaded {
    meta: TemplateMeta,
    flow: Flow,
}

fn loaded() -> &'static [Loaded] {
    static CACHE: OnceLock<Vec<Loaded>> = OnceLock::new();
    CACHE.get_or_init(|| {
        ENTRIES
            .iter()
            .filter_map(|e| {
                let raw = raw_json(e.file)?;
                let flow: Flow = serde_json::from_str(raw).ok()?;
                Some(Loaded {
                    meta: TemplateMeta {
                        id: flow.id.clone(),
                        name: flow.name.clone(),
                        category: e.category.to_string(),
                        description: flow.description.clone(),
                        node_count: flow.nodes.len(),
                        needs: e.needs.iter().map(|s| s.to_string()).collect(),
                    },
                    flow,
                })
            })
            .collect()
    })
}

/// 编译期把 JSON 编进二进制。
fn raw_json(file: &str) -> Option<&'static str> {
    Some(match file {
        "tpl-web-table" => include_str!("../templates/tpl-web-table.json"),
        "tpl-api-field" => include_str!("../templates/tpl-api-field.json"),
        "tpl-disk-guard" => include_str!("../templates/tpl-disk-guard.json"),
        "tpl-screenshot-ocr" => include_str!("../templates/tpl-screenshot-ocr.json"),
        "tpl-vision-click" => include_str!("../templates/tpl-vision-click.json"),
        "tpl-window-arrange" => include_str!("../templates/tpl-window-arrange.json"),
        "tpl-wait-file" => include_str!("../templates/tpl-wait-file.json"),
        "tpl-folder-backup" => include_str!("../templates/tpl-folder-backup.json"),
        "tpl-kb-qa" => include_str!("../templates/tpl-kb-qa.json"),
        "tpl-desktop-form" => include_str!("../templates/tpl-desktop-form.json"),
        "tpl-web-login" => include_str!("../templates/tpl-web-login.json"),
        "tpl-table-pipeline" => include_str!("../templates/tpl-table-pipeline.json"),
        "tpl-ai-table" => include_str!("../templates/tpl-ai-table.json"),
        "tpl-price-watch" => include_str!("../templates/tpl-price-watch.json"),
        "tpl-human-approve" => include_str!("../templates/tpl-human-approve.json"),
        "tpl-ssh-check" => include_str!("../templates/tpl-ssh-check.json"),
        "tpl-android-checkin" => include_str!("../templates/tpl-android-checkin.json"),
        _ => return None,
    })
}

/// 全部模板（顺序即展示顺序）。
pub fn list() -> Vec<TemplateMeta> {
    loaded().iter().map(|l| l.meta.clone()).collect()
}

/// 取一个模板的流程副本。id 仍是模板 id——调用方负责换成新流程 id，
/// 否则会和上一次从同一模板建出来的流程撞车。
pub fn get(id: &str) -> CoreResult<Flow> {
    loaded()
        .iter()
        .find(|l| l.meta.id == id)
        .map(|l| l.flow.clone())
        .ok_or_else(|| CoreError::Other(format!("没有 id 为「{id}」的模板")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个模板都必须能反序列化并通过流程校验。
    ///
    /// 手写 JSON 最容易错的就是字段名和枚举值（`move_resize` 写成 `moveResize`），
    /// 而 serde 默认会忽略未知字段——**写错不会报错，只会静默丢掉那个字段**。
    /// 所以这里额外做一次「序列化回去再比一遍字段数」的粗检。
    #[test]
    fn every_template_parses_and_validates() {
        assert!(!ENTRIES.is_empty());
        for e in ENTRIES {
            let raw = raw_json(e.file).unwrap_or_else(|| panic!("{} 没登记进 raw_json", e.file));
            let flow: Flow = serde_json::from_str(raw)
                .unwrap_or_else(|err| panic!("{} 解析失败：{err}", e.file));
            flow.validate()
                .unwrap_or_else(|err| panic!("{} 结构不合法：{err}", e.file));
            assert!(!flow.name.trim().is_empty(), "{} 没有名字", e.file);
            assert!(!flow.description.trim().is_empty(), "{} 没有描述", e.file);
            assert!(!flow.nodes.is_empty(), "{} 没有节点", e.file);
            // 模板 id 必须和文件名一致，否则 get() 找不到
            assert_eq!(flow.id, e.file, "{} 里的 id 与文件名不一致", e.file);
        }
    }

    /// 未知字段会被 serde **静默忽略**：`moveResize` 写成驼峰不会报错，
    /// 只会让那个字段消失，运行时才表现为"动作是空的"。
    ///
    /// 所以逐个节点比对「原始 JSON 的键」与「解析后再序列化出来的键」，
    /// 少一个就说明这个字段名没被识别。
    #[test]
    fn template_fields_are_all_recognized() {
        for e in ENTRIES {
            let raw = raw_json(e.file).unwrap();
            let val: serde_json::Value = serde_json::from_str(raw).unwrap();
            let flow: Flow = serde_json::from_str(raw).unwrap();
            let nodes = val["nodes"].as_array().expect("nodes 必须是数组");
            assert_eq!(nodes.len(), flow.nodes.len());
            for (i, n) in nodes.iter().enumerate() {
                let back = serde_json::to_value(&flow.nodes[i]).unwrap();
                let obj = n.as_object().expect("节点必须是对象");
                for key in obj.keys() {
                    assert!(
                        back.get(key).is_some(),
                        "{} 第 {} 个节点的字段 `{key}` 没被识别（拼错了？）",
                        e.file,
                        i + 1
                    );
                }
            }
        }
    }

    #[test]
    fn list_and_get_agree() {
        let metas = list();
        assert_eq!(metas.len(), ENTRIES.len(), "有模板解析失败被跳过了");
        for m in &metas {
            let f = get(&m.id).expect("list 里的 id 必须能 get");
            assert_eq!(f.nodes.len(), m.node_count);
            assert_eq!(f.name, m.name);
        }
        assert!(get("不存在的模板").is_err());
    }

    /// 模板里出现的节点类型必须都是引擎认识的（防止写了 `browser_goto` 这种）。
    #[test]
    fn template_node_types_are_known() {
        for m in list() {
            let f = get(&m.id).unwrap();
            for n in &f.nodes {
                let t = n.kind.type_name();
                assert!(!t.is_empty(), "{} 里节点 {} 没有类型名", m.id, n.id);
            }
        }
    }
}
