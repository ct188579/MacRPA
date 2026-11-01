//! Agent 的「手」：把 AX 树变成模型能选的候选，再按语义寻址。
//!
//! ## 为什么不让模型输出坐标
//!
//! 这是这类产品最容易踩的坑：模型看得见的是文本，它没有"屏幕在哪"的可靠概念，
//! 坐标只能靠猜。猜错的表现是**点了别处却不报错**——比失败更糟。所以寻址被限制
//! 在语义层：模型说「点标题含『保存』的按钮」，坐标由引擎从 AX 树里读。
//!
//! 顺带解决了"视觉模型对 Retina 缩放和坐标原点理解不一致"的问题。
//!
//! ## 为什么不做「上一轮结果的编号」
//!
//! 编号引用要存状态，而界面会在两次工具调用之间变化（弹窗关掉、列表加载完），
//! 存下的编号可能已经指向另一个元素。这种错误**不会报错**，只会点错地方。
//! 所以每次动作都重新查一遍树，模型把 `ax_query` 看到的 role / title 原样抄过来。
//!
//! ## 唯一性
//!
//! 和 [`crate::selector`] 同一条铁律：命中多个就报错并把候选列出来，让模型补条件。
//! 绝不"取第一个"——`保存` 和 `保存并关闭` 差一个词，点错的代价是数据丢了。

use serde_json::Value as Json;

use crate::error::CoreResult;
use crate::geom::Rect;
use crate::ports::{ElementHandle, ElementSnapshot};

/// 一次最多给模型看多少个候选。
///
/// 40 个够覆盖一个对话框；再多的话观察文本会顶到 `OBSERVATION_CHARS` 被截断，
/// 模型反而看不到关键的那几个。
pub const MAX_CANDIDATES: usize = 40;

/// 抓树深度。
///
/// 太浅看不到 sheet / popover 里的元素（它们挂得比较深），
/// 太深的话 Electron 应用一次能返回几万个节点，光序列化就几百毫秒。
pub const SNAPSHOT_DEPTH: usize = 12;

/// 寻址条件。`ax_query` 与 `click` / `type_text` 共用同一套词表，
/// 模型从查询结果里抄字段即可，不需要理解两套参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// 角色，`AXButton` 和 `Button` 都认（大小写不敏感、`AX` 前缀可省）
    pub role: Option<String>,
    /// 标题，抹平空白/大小写/结尾省略号后比较
    pub title: Option<String>,
    /// 程序写死的标识符，精确匹配
    pub identifier: Option<String>,
    /// 最多返回几条
    pub limit: usize,
}

impl Default for Query {
    /// `limit` 必须是 [`MAX_CANDIDATES`] 而不是 0。
    ///
    /// 这里手写而不用 `#[derive(Default)]`：`usize` 的默认值是 0，
    /// 而 0 在下游会被 `truncate` 解释成"一条都不给"，表现为"查什么都没结果"。
    fn default() -> Self {
        Self {
            role: None,
            title: None,
            identifier: None,
            limit: MAX_CANDIDATES,
        }
    }
}

impl Query {
    pub fn from_args(args: &Json) -> CoreResult<Self> {
        let text = |key: &str| -> Option<String> {
            args.get(key)
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| (n as usize).clamp(1, MAX_CANDIDATES))
            .unwrap_or(MAX_CANDIDATES);
        // 不带任何条件是合法的（ax_query 就该能"列一下界面上有什么"），
        // 只有**执行动作**时才要求必须给条件，那道校验在 `resolve` 里。
        Ok(Query {
            role: text("role"),
            title: text("title"),
            identifier: text("identifier"),
            limit,
        })
    }

    /// 有没有给任何"元素特征"条件（limit 不算）。
    pub fn is_filtered(&self) -> bool {
        self.role.is_some() || self.title.is_some() || self.identifier.is_some()
    }
}

/// 一个可选中的元素。
#[derive(Debug, Clone)]
pub struct Candidate {
    pub handle: ElementHandle,
    pub role: String,
    pub title: Option<String>,
    pub identifier: Option<String>,
    pub value: Option<String>,
    pub rect: Option<Rect>,
    pub enabled: bool,
    pub actions: Vec<String>,
}

/// 角色比较：大小写不敏感，`AX` 前缀可省。
///
/// 模型经常把 `AXButton` 写成 `button`（它更习惯 web 的叫法），
/// 严格比较会让它反复失败却不知道为什么。先转小写再剥前缀——
/// 反过来的话 `axbutton` 剥不掉（`strip_prefix("AX")` 区分大小写）。
fn role_matches(want: &str, role: &str) -> bool {
    let norm = |s: &str| {
        let lower = s.trim().to_ascii_lowercase();
        match lower.strip_prefix("ax") {
            Some(rest) => rest.to_string(),
            None => lower,
        }
    };
    norm(want) == norm(role)
}

/// 纯容器：没有动作、也没文本，列出来只会把真正能点的元素淹掉。
fn is_container(role: &str) -> bool {
    role.starts_with("AXWindow")
        || matches!(
            role,
            "AXApplication" | "AXGroup" | "AXSplitter" | "AXLayoutArea" | "AXScrollArea"
        )
}

/// 这个元素值不值得让模型看见。
///
/// AX 树里大半是 `AXGroup` / `AXSplitter` 这种容器，全列出来会把真正能点的
/// 元素淹掉。判定标准是"有没有可行动作，或者有没有文本"。
fn interesting(node: &ElementSnapshot) -> bool {
    if is_container(&node.role) {
        return false;
    }
    if !node.actions.is_empty() {
        return true;
    }
    node.title.as_deref().is_some_and(|s| !s.trim().is_empty())
        || node
            .value
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || node.identifier.is_some()
}

fn to_candidate(node: &ElementSnapshot) -> Candidate {
    Candidate {
        handle: node.handle,
        role: node.role.clone(),
        title: node.title.clone().filter(|s| !s.trim().is_empty()),
        identifier: node.identifier.clone(),
        value: node.value.clone(),
        rect: node.rect(),
        enabled: node.enabled,
        actions: node.actions.clone(),
    }
}

/// 按条件查树。
///
/// 有 `title` 时做两级匹配：先要求归一化后**相等**，一个都没有才退回**包含**。
/// 这一层是必要的——`保存` 和 `保存并关闭` 都在界面上时，包含匹配会命中两个，
/// 而模型真正想点的通常就是那个精确相等的。
pub fn query(snapshot: &ElementSnapshot, q: &Query) -> Vec<Candidate> {
    let all = snapshot.flatten();

    let mut hit: Vec<Candidate> = all
        .iter()
        .filter(|n| {
            if let Some(role) = &q.role {
                if !role_matches(role, &n.role) {
                    return false;
                }
            }
            if let Some(id) = &q.identifier {
                if n.identifier.as_deref() != Some(id.as_str()) {
                    return false;
                }
            }
            if let Some(title) = &q.title {
                let want = crate::heal::normalize_title(title);
                let got = n
                    .title
                    .as_deref()
                    .or(n.description.as_deref())
                    .map(crate::heal::normalize_title)
                    .unwrap_or_default();
                if !got.contains(&want) {
                    return false;
                }
            } else if !q.is_filtered() && !interesting(n) {
                return false;
            }
            true
        })
        .map(|n| to_candidate(n))
        .collect();

    // 精确相等优先：给了标题条件时，把"归一化后完全相等"的那批挑出来
    if let Some(title) = &q.title {
        let want = crate::heal::normalize_title(title);
        let exact: Vec<Candidate> = hit
            .iter()
            .filter(|c| {
                c.title
                    .as_deref()
                    .or(Some(""))
                    .map(crate::heal::normalize_title)
                    .as_deref()
                    == Some(want.as_str())
            })
            .cloned()
            .collect();
        if !exact.is_empty() {
            hit = exact;
        }
    }

    hit.truncate(q.limit.max(1));
    hit
}

/// 单个候选的一句话描述，用于日志和工具结果（`AXButton「保存」`）。
pub fn describe(c: &Candidate) -> String {
    match &c.title {
        Some(t) => format!("{}「{}」", c.role, t),
        None => match &c.identifier {
            Some(id) => format!("{} id={}", c.role, id),
            None => c.role.clone(),
        },
    }
}

/// 把候选渲染成给模型看的文本。
///
/// 刻意**不编号**：一旦给了 `#3` 这种引用，模型就会开始用它，而编号只在
/// 这一次快照里有效。让它抄 role/title 是唯一不会过期的做法。
pub fn render(app: &str, cands: &[Candidate], node_count: usize) -> String {
    if cands.is_empty() {
        return format!(
            "{app} 里没有匹配的元素（整棵树 {node_count} 个节点）。\
             可能窗口还没出来，或者用 ax_query 不带条件先看看有什么。"
        );
    }

    let mut out = format!("{app} 里匹配到 {} 个元素：\n", cands.len());
    for c in cands {
        out.push_str("- ");
        out.push_str(&c.role);
        if let Some(t) = &c.title {
            out.push_str(&format!(" 「{t}」"));
        }
        if let Some(id) = &c.identifier {
            out.push_str(&format!(" id={id}"));
        }
        if let Some(v) = &c.value {
            let v: String = v.chars().take(40).collect();
            if !v.trim().is_empty() {
                out.push_str(&format!(" 值=「{v}」"));
            }
        }
        if !c.enabled {
            out.push_str("（已禁用）");
        }
        if c.actions.is_empty() {
            out.push_str("（无动作）");
        }
        out.push('\n');
    }
    out.push_str(
        "用 click / type_text 时把上面的 role、title（或 id）原样填进参数即可，坐标不用管。",
    );
    out
}

/// 查树并断言唯一命中。返回可直接执行动作的元素。
///
/// 错误信息是给**模型**看的，所以要说清"下一步该干什么"，而不是只报失败。
pub fn resolve(snapshot: &ElementSnapshot, q: &Query, app: &str) -> Result<Candidate, String> {
    if !q.is_filtered() {
        return Err("需要指定 role、title 或 identifier 其中之一，否则不知道该操作哪个元素".into());
    }
    let hit = query(snapshot, q);
    match hit.len() {
        1 => Ok(hit.into_iter().next().expect("长度为 1")),
        0 => Err(format!(
            "{app} 里没有匹配的元素。先用 ax_query 看一眼现在界面上有什么\
             （条件：role={:?} title={:?} identifier={:?}）",
            q.role, q.title, q.identifier
        )),
        n => {
            let listed: Vec<String> = hit
                .iter()
                .take(8)
                .map(|c| {
                    format!(
                        "{}{}",
                        c.role,
                        c.title
                            .as_deref()
                            .map(|t| format!("「{t}」"))
                            .unwrap_or_default()
                    )
                })
                .collect();
            Err(format!(
                "命中 {n} 个元素，不能替你猜：{}。请补 identifier 或把 title 写得更完整",
                listed.join(" / ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::ElementHandle;

    fn node(role: &str, title: &str, id: Option<&str>, actions: &[&str]) -> ElementSnapshot {
        ElementSnapshot {
            handle: ElementHandle(0),
            role: role.into(),
            subrole: None,
            title: if title.is_empty() {
                None
            } else {
                Some(title.into())
            },
            description: None,
            identifier: id.map(|s| s.into()),
            value: None,
            enabled: true,
            position: None,
            size: None,
            actions: actions.iter().map(|s| s.to_string()).collect(),
            path: vec![],
            children: vec![],
        }
    }

    /// 窗口 → 两个按钮，其中一个标题是另一个的前缀
    fn dialog() -> ElementSnapshot {
        let mut root = node("AXWindow", "设置", None, &[]);
        root.handle = ElementHandle(1);
        let mut a = node("AXButton", "保存", Some("save-btn"), &["AXPress"]);
        a.handle = ElementHandle(2);
        let mut b = node("AXButton", "保存并关闭", None, &["AXPress"]);
        b.handle = ElementHandle(3);
        let mut c = node("AXGroup", "", None, &[]);
        c.handle = ElementHandle(4);
        root.children = vec![a, b, c];
        root
    }

    #[test]
    fn exact_title_beats_prefix_match() {
        // 「保存」既能精确命中，也能包含命中「保存并关闭」；必须只留精确的
        let q = Query {
            title: Some("保存".into()),
            ..Default::default()
        };
        let hit = query(&dialog(), &q);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].title.as_deref(), Some("保存"));
    }

    #[test]
    fn prefix_only_match_is_still_usable() {
        // 没有精确命中时，「保存」应该退回包含匹配拿到「保存并关闭」
        let q = Query {
            title: Some("保存并".into()),
            ..Default::default()
        };
        let hit = query(&dialog(), &q);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].title.as_deref(), Some("保存并关闭"));
    }

    #[test]
    fn role_prefix_ax_is_optional() {
        // 模型习惯写 button 而不是 AXButton，两种都要认
        for want in ["AXButton", "Button", "button", "axbutton"] {
            let q = Query {
                role: Some(want.into()),
                ..Default::default()
            };
            assert_eq!(query(&dialog(), &q).len(), 2, "role={want}");
        }
    }

    #[test]
    fn empty_query_hides_containers() {
        // 不带条件时，AXGroup 这种容器不该出现在候选里
        let q = Query::default();
        let hit = query(&dialog(), &q);
        assert!(hit.iter().all(|c| c.role != "AXGroup"));
        assert_eq!(hit.len(), 2);
    }

    #[test]
    fn resolve_refuses_to_guess_between_duplicates() {
        let q = Query {
            role: Some("AXButton".into()),
            ..Default::default()
        };
        let err = resolve(&dialog(), &q, "com.apple.TextEdit").unwrap_err();
        assert!(err.contains("命中 2 个"), "{err}");
        assert!(err.contains("identifier"), "要告诉模型怎么补条件：{err}");
    }

    #[test]
    fn resolve_reports_missing_with_next_step() {
        let q = Query {
            title: Some("不存在的按钮".into()),
            ..Default::default()
        };
        let err = resolve(&dialog(), &q, "com.apple.TextEdit").unwrap_err();
        assert!(err.contains("ax_query"), "要指路而不是只说没找到：{err}");
    }

    #[test]
    fn resolve_rejects_unfiltered_query() {
        // 没有条件就执行动作 = 随机点，必须拒绝
        let err = resolve(&dialog(), &Query::default(), "app").unwrap_err();
        assert!(err.contains("role"), "{err}");
    }

    #[test]
    fn identifier_is_exact() {
        let q = Query {
            identifier: Some("save-btn".into()),
            ..Default::default()
        };
        let hit = query(&dialog(), &q);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].handle, ElementHandle(2));
    }

    #[test]
    fn render_never_suggests_index_reference() {
        // 一旦输出 #1 这种编号，模型就会拿它当引用——编号只对本次快照有效
        let q = Query::default();
        let text = render("app", &query(&dialog(), &q), 4);
        assert!(!text.contains("#1"), "{text}");
        assert!(text.contains("role"), "{text}");
    }

    #[test]
    fn limit_caps_candidates() {
        let q = Query {
            limit: 1,
            ..Default::default()
        };
        assert_eq!(query(&dialog(), &q).len(), 1);
    }
}
