//! 元素找不到时的「为什么」。
//!
//! `ElementNotFound` 只说"没找到"，用户看到的是一句无法行动的报错。
//! 但 AX 快照里其实有足够信息把"没找到"拆成五种完全不同的情况：
//!
//! | 现象 | 真实原因 | 用户该做什么 |
//! |---|---|---|
//! | 窗口里一个元素都没有 | 窗口还没画出来 / 没授权 | 加「等待元素」，或去授权 |
//! | 没有同 role 的元素 | 界面结构换了 | 重新拾取 |
//! | 同 role 存在但尺寸为 0 | 折叠菜单 / 未激活的标签页 | 先展开或切页 |
//! | 同 role 存在但都在窗口外 | 滚出视口 | 先滚动到可见区域 |
//! | 同 role 存在、可见，但标题不同 | 文案改版 | 看实际标题，改选择器 |
//!
//! 最后一种最有价值：直接告诉用户"它现在叫「提交订单」"，比自愈失败后
//! 一句"找不到"有用得多。
//!
//! 边界：诊断**只读快照**，不产生任何副作用，也不代替自愈做决定
//! （自愈在 `heal.rs` 里先跑，跑不通才轮到诊断解释原因）。

use crate::selector::{ElementView, Selector};

/// 最多列出几个实际标题。超过就加"等 N 个"，避免报错把运行面板撑爆。
const MAX_TITLES: usize = 3;

/// 单个标题最多显示多少字。
const MAX_TITLE_CHARS: usize = 16;

/// 为「找不到」生成一句可行动的诊断。
///
/// 返回 `None` 表示没什么可补充的（极少数情况），调用方应退回原始报错。
pub fn diagnose(selector: &Selector, views: &[ElementView]) -> Option<String> {
    // 快照的根是应用/窗口本身，它会出现在 views 里。把它算进"窗口里有元素"
    // 会让"窗口还没画出来"这种最常见的失败被误报成"没有某个 role 的元素"。
    let content: Vec<&ElementView> = views.iter().filter(|v| !is_container_role(&v.role)).collect();

    if content.is_empty() {
        return Some(
            "目标窗口里没有任何可访问元素：窗口可能还没画出来（先加一个「等待元素」），\
             或者应用没有获得辅助功能权限"
                .into(),
        );
    }

    let roles = target_roles(selector);
    let same_role: Vec<&ElementView> = if roles.is_empty() {
        // 选择器里根本没提 role（比如只有几何候选），那就没法按 role 过滤
        content.clone()
    } else {
        content
            .iter()
            .copied()
            .filter(|v| roles.iter().any(|r| r == &v.role))
            .collect()
    };

    if same_role.is_empty() {
        let role_text = if roles.is_empty() {
            "任何".to_string()
        } else {
            format!(" role={} ", roles.join("/"))
        };
        return Some(format!(
            "当前窗口里没有{role_text}元素（窗口内共 {} 个可访问元素）",
            content.len()
        ));
    }

    let visible: Vec<&ElementView> = same_role.iter().copied().filter(|v| is_visible(v)).collect();

    if visible.is_empty() {
        return Some(format!(
            "找到 {} 个同 role 元素，但尺寸都为 0 或读不到位置：\
             通常需要先展开菜单 / 切到对应标签页 / 滚动到可见区域",
            same_role.len()
        ));
    }

    let on_screen: Vec<&ElementView> = visible.iter().copied().filter(|v| in_window(v)).collect();

    if on_screen.is_empty() {
        return Some(format!(
            "找到 {} 个同 role 元素且可见，但都在窗口可视范围之外：先滚动到可见区域",
            same_role.len()
        ));
    }

    // 走到这里说明：元素存在、可见、就在窗口里 —— 唯一对不上的只有文案/标识符。
    let titles = collect_titles(&on_screen);
    let hint = if titles.is_empty() {
        "这些元素都没有标题：目标可能是个纯图标控件，建议用「相对位置」选择器定位".to_string()
    } else {
        format!(
            "实际标题是 {}：文案可能改版了，重新拾取一次最省事",
            titles.join("、")
        )
    };

    Some(format!(
        "找到 {} 个同 role 且可见的元素，但没有一个匹配得上。{hint}",
        on_screen.len()
    ))
}

/// 容器类 role：窗口、应用本体、面板外壳。
///
/// 它们总是存在，不能用来判断"界面到底画出来了没有"。
fn is_container_role(role: &str) -> bool {
    role == "AXApplication" || role.starts_with("AXWindow")
}

/// 选择器里出现过的所有 role（去重、排序，保证报错文案稳定）。
fn target_roles(selector: &Selector) -> Vec<String> {
    let mut roles: Vec<String> = selector
        .candidates
        .iter()
        .filter_map(|c| c.role.as_deref())
        .filter(|r| !r.is_empty())
        .map(|r| r.to_string())
        .collect();
    roles.sort();
    roles.dedup();
    roles
}

/// 尺寸为 0 或读不到 rect 都算不可见。
///
/// 注意：`rect == None` 不一定是"隐藏"，也可能是这个元素本来就不参与布局
/// （容器类）。但在这个上下文里，"看不到也点不到"就是用户需要知道的结论。
fn is_visible(v: &ElementView) -> bool {
    match v.rect {
        Some(r) => r.size.width > 0.0 && r.size.height > 0.0,
        None => false,
    }
}

/// 与窗口矩形有交集即视为在窗口内。
///
/// 没有 window_rect 时保守地返回 true —— 宁可少报一种原因，也不要误报
/// "滚出视口了"让用户去滚一个根本不需要滚的界面。
fn in_window(v: &ElementView) -> bool {
    let (Some(r), Some(w)) = (v.rect, v.window_rect) else {
        return true;
    };
    r.origin.x < w.origin.x + w.size.width
        && r.origin.x + r.size.width > w.origin.x
        && r.origin.y < w.origin.y + w.size.height
        && r.origin.y + r.size.height > w.origin.y
}

/// 收集实际标题，去重、截断、限量。
fn collect_titles(items: &[&ElementView]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in items {
        let Some(t) = v.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
            continue;
        };
        let t = truncate_chars(t, MAX_TITLE_CHARS);
        if !out.iter().any(|x| x == &t) {
            out.push(t);
        }
        if out.len() > MAX_TITLES {
            break;
        }
    }
    if out.len() > MAX_TITLES {
        let extra = items.len() - MAX_TITLES;
        out.truncate(MAX_TITLES);
        out.push(format!("等 {extra} 个"));
    }
    out.into_iter().map(|t| format!("「{t}」")).collect()
}

/// 按字符（不是字节）截断 —— 中文标题按字节切会切出半个字。
fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let head: String = s.chars().take(n).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::selector::{CandidateKind, SelectorCandidate};

    fn sel(role: &str) -> Selector {
        Selector {
            candidates: vec![SelectorCandidate {
                kind: CandidateKind::RoleAndTitle,
                role: Some(role.into()),
                subrole: None,
                title: Some("提交".into()),
                description: None,
                identifier: None,
                path: Vec::new(),
                geometry: None,
                weight: 1.0,
            }],
            min_score: 0.75,
            min_margin: 0.15,
        }
    }

    fn view(role: &str, title: Option<&str>, rect: Option<Rect>, window: Option<Rect>) -> ElementView {
        ElementView {
            role: role.into(),
            title: title.map(|t| t.to_string()),
            rect,
            window_rect: window,
            ..Default::default()
        }
    }

    fn visible_rect() -> Option<Rect> {
        Some(Rect::new(100.0, 100.0, 80.0, 24.0))
    }

    fn big_window() -> Option<Rect> {
        Some(Rect::new(0.0, 0.0, 1200.0, 800.0))
    }

    #[test]
    fn empty_tree_blames_window_or_permission() {
        let msg = diagnose(&sel("AXButton"), &[]).unwrap();
        assert!(msg.contains("没有任何可访问元素"), "{msg}");
        assert!(msg.contains("等待元素"), "要给出下一步动作：{msg}");
        assert!(msg.contains("辅助功能权限"), "{msg}");
    }

    /// 快照根节点是窗口本身。只有窗口、没有子元素 = 窗口还没画出来，
    /// 不能被报成"没有 role=AXButton 的元素"。
    #[test]
    fn window_without_children_counts_as_not_ready() {
        let views = vec![view("AXWindow", Some("主窗口"), None, None)];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("没有任何可访问元素"), "{msg}");
    }

    /// 但容器节点的数量不能算进"窗口内共 N 个元素"里。
    #[test]
    fn container_nodes_are_excluded_from_element_count() {
        let views = vec![
            view("AXWindow", Some("主窗口"), None, None),
            view("AXButton", Some("登录"), visible_rect(), big_window()),
        ];
        let msg = diagnose(&sel("AXTextField"), &views).unwrap();
        assert!(msg.contains("共 1 个"), "窗口本身不该被计数：{msg}");
    }

    #[test]
    fn no_same_role_reports_how_many_exist() {
        let views = vec![
            view("AXTextField", Some("搜索"), visible_rect(), big_window()),
            view("AXImage", None, visible_rect(), big_window()),
        ];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("没有 role=AXButton"), "{msg}");
        assert!(msg.contains("共 2 个"), "要报出窗口里有多少元素：{msg}");
    }

    #[test]
    fn zero_size_elements_suggest_expanding_menu() {
        let views = vec![
            view("AXButton", Some("提交"), Some(Rect::new(0.0, 0.0, 0.0, 0.0)), big_window()),
            view("AXButton", Some("取消"), None, big_window()),
        ];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("尺寸都为 0"), "{msg}");
        assert!(msg.contains("展开菜单"), "{msg}");
    }

    #[test]
    fn off_window_elements_suggest_scrolling() {
        let views = vec![view(
            "AXButton",
            Some("提交"),
            Some(Rect::new(0.0, 5000.0, 80.0, 24.0)),
            big_window(),
        )];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("可视范围之外"), "{msg}");
        assert!(msg.contains("滚动"), "{msg}");
    }

    #[test]
    fn visible_elements_with_other_titles_are_listed() {
        let views = vec![
            view("AXButton", Some("提交订单"), visible_rect(), big_window()),
            view("AXButton", Some("取消"), visible_rect(), big_window()),
        ];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("「提交订单」"), "要告诉用户它现在叫什么：{msg}");
        assert!(msg.contains("「取消」"), "{msg}");
        assert!(msg.contains("重新拾取"), "要给出下一步动作：{msg}");
    }

    #[test]
    fn duplicate_titles_are_collapsed() {
        let views: Vec<ElementView> = (0..4)
            .map(|_| view("AXButton", Some("好的"), visible_rect(), big_window()))
            .collect();
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert_eq!(msg.matches("「好的」").count(), 1, "重复标题只报一次：{msg}");
    }

    #[test]
    fn title_list_is_capped_with_remainder_hint() {
        let views: Vec<ElementView> = ["甲", "乙", "丙", "丁", "戊"]
            .iter()
            .map(|t| view("AXButton", Some(t), visible_rect(), big_window()))
            .collect();
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains("「甲」") && msg.contains("「丙」"), "{msg}");
        assert!(!msg.contains("「丁」"), "第 4 个不该列出：{msg}");
        assert!(msg.contains("等 2 个"), "要说明还有几个没列出：{msg}");
    }

    #[test]
    fn long_titles_are_truncated_by_char_not_byte() {
        let long = "这是一个特别特别长的中文按钮标题用来测试截断";
        let views = vec![view("AXButton", Some(long), visible_rect(), big_window())];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(msg.contains('…'), "{msg}");
        // 按字符截断后不应出现乱码替换符
        assert!(!msg.contains('\u{FFFD}'), "按字节切会切坏中文：{msg}");
    }

    #[test]
    fn selector_without_role_falls_back_to_all_views() {
        let s = Selector {
            candidates: vec![SelectorCandidate {
                kind: CandidateKind::Geometry,
                role: None,
                subrole: None,
                title: None,
                description: None,
                identifier: None,
                path: Vec::new(),
                geometry: None,
                weight: 1.0,
            }],
            min_score: 0.75,
            min_margin: 0.15,
        };
        let views = vec![view("AXImage", None, visible_rect(), big_window())];
        let msg = diagnose(&s, &views).unwrap();
        // 没有 role 可选时，无标题元素应提示改用相对位置
        assert!(msg.contains("没有标题") || msg.contains("任何"), "{msg}");
    }

    #[test]
    fn missing_window_rect_does_not_fake_offscreen() {
        let views = vec![view("AXButton", Some("提交"), visible_rect(), None)];
        let msg = diagnose(&sel("AXButton"), &views).unwrap();
        assert!(
            !msg.contains("可视范围之外"),
            "没有 window_rect 时不能臆断元素在窗口外：{msg}"
        );
    }
}
