//! 规则版选择器自愈。
//!
//! 背景：选择器是"录制那一刻的界面"的快照。界面一改版（按钮加了个后缀、
//! 文案换成中文、控件往下挪了 8px），原候选就匹配不上，流程直接报
//! `ElementNotFound`。用户能做的只有重新拾取一遍——这是 RPA 产品掉口碑最快的地方。
//!
//! 这里做的是**规则版**自愈：在原选择器彻底失配之后，换几种"宽容一点"的
//! 匹配方式再试一次。不引入任何模型，纯字符串与几何运算，可单测。
//!
//! 铁律仍然是 [`crate::selector`] 里那条：**宁可报错，不可点错**。
//! 所以每条规则命中后都要求**唯一**——出现并列就整条放弃（返回 `None`），
//! 宁可让用户重新拾取，也不能在"保存"和"保存并关闭"之间瞎猜。
//!
//! 规则按"可信度从高到低"依次尝试，第一条命中的即返回：
//!
//! | 规则 | 场景 | 可信度 |
//! |---|---|---|
//! | 标题归一化 | `保存 ` / `保存…` / `保存 (2)` 与原标题 | 0.90 |
//! | 标题包含 | `保存` ⊂ `保存并关闭` | 0.75 |
//! | 同角色就近 | 按钮文案换了，但还在原来那个位置 | 0.60 |
//! | 路径漂移 | 层级没变，兄弟序号挪了一位 | 0.50 |

use crate::selector::{ElementView, PathSegment, Selector, SelectorCandidate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealRule {
    NormalizedTitle,
    PartialTitle,
    NearestSameRole,
    PathDrift,
}

impl HealRule {
    pub fn label(&self) -> &'static str {
        match self {
            HealRule::NormalizedTitle => "标题归一化",
            HealRule::PartialTitle => "标题包含",
            HealRule::NearestSameRole => "同角色就近",
            HealRule::PathDrift => "路径漂移",
        }
    }

    /// 可信度。低于 0.5 的规则不该存在——那种"大概就是它吧"的猜测，
    /// 在自动化里等于埋雷。
    pub fn confidence(&self) -> f32 {
        match self {
            HealRule::NormalizedTitle => 0.90,
            HealRule::PartialTitle => 0.75,
            HealRule::NearestSameRole => 0.60,
            HealRule::PathDrift => 0.50,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HealHit {
    /// 命中元素在 `views` 里的下标
    pub index: usize,
    pub rule: HealRule,
    /// 给人看的说明，会写进运行日志
    pub detail: String,
}

/// 尝试自愈。返回 `None` 表示"没有把握"，调用方应继续报 `ElementNotFound`。
pub fn heal(selector: &Selector, views: &[ElementView]) -> Option<HealHit> {
    for cand in &selector.candidates {
        if let Some(hit) = normalized_title(cand, views) {
            return Some(hit);
        }
        if let Some(hit) = partial_title(cand, views) {
            return Some(hit);
        }
        if let Some(hit) = nearest_same_role(cand, views) {
            return Some(hit);
        }
        if let Some(hit) = path_drift(cand, views) {
            return Some(hit);
        }
    }
    None
}

// ---------------------------------------------------------------- 规则

fn normalized_title(cand: &SelectorCandidate, views: &[ElementView]) -> Option<HealHit> {
    let want = cand.title.as_deref().map(normalize_title)?;
    if want.is_empty() {
        return None;
    }
    let hits: Vec<usize> = views
        .iter()
        .enumerate()
        .filter(|(_, v)| role_ok(cand, v))
        .filter(|(_, v)| v.title.as_deref().map(normalize_title).as_deref() == Some(want.as_str()))
        .map(|(i, _)| i)
        .collect();

    unique(hits).map(|index| HealHit {
        index,
        rule: HealRule::NormalizedTitle,
        detail: format!("「{}」归一化后与候选标题一致", views[index].title.clone().unwrap_or_default()),
    })
}

fn partial_title(cand: &SelectorCandidate, views: &[ElementView]) -> Option<HealHit> {
    let want = cand.title.as_deref().map(normalize_title).filter(|s| s.chars().count() >= 2)?;
    let hits: Vec<usize> = views
        .iter()
        .enumerate()
        .filter(|(_, v)| role_ok(cand, v))
        .filter(|(_, v)| {
            let Some(t) = v.title.as_deref().map(normalize_title) else {
                return false;
            };
            // 短的一侧至少两个字，避免「确」⊂「确定」这种把整屏按钮都捞上来的匹配
            t.chars().count() >= 2 && (t.contains(&want) || want.contains(&t))
        })
        .map(|(i, _)| i)
        .collect();

    unique(hits).map(|index| HealHit {
        index,
        rule: HealRule::PartialTitle,
        detail: format!("标题包含「{want}」"),
    })
}

fn nearest_same_role(cand: &SelectorCandidate, views: &[ElementView]) -> Option<HealHit> {
    let anchor = cand.geometry?;
    let center = anchor.center();

    let mut scored: Vec<(usize, f32)> = views
        .iter()
        .enumerate()
        .filter(|(_, v)| role_ok(cand, v))
        .filter_map(|(i, v)| {
            let rect = v.rect?;
            let win = v.window_rect?;
            let actual = crate::selector::NormalizedGeometry::from_rect(rect, win);
            let c = actual.center();
            let d = (((center.x - c.x).powi(2) + (center.y - c.y).powi(2)) as f32).sqrt();
            Some((i, d))
        })
        .collect();

    if scored.is_empty() {
        return None;
    }
    scored.sort_by(|a, b| a.1.total_cmp(&b.1));

    let (best, best_d) = scored[0];
    // 超过窗口 6% 的距离就不算"同一个位置"了
    if best_d > 0.06 {
        return None;
    }
    // 第二名必须明显更远，否则说明附近还有别的同角色元素，不能赌
    if let Some((_, second)) = scored.get(1) {
        if *second - best_d < 0.02 {
            return None;
        }
    }

    Some(HealHit {
        index: best,
        rule: HealRule::NearestSameRole,
        detail: format!("同角色元素中位置最接近（偏移 {:.1}% 窗口）", best_d * 100.0),
    })
}

fn path_drift(cand: &SelectorCandidate, views: &[ElementView]) -> Option<HealHit> {
    if cand.path.len() < 2 {
        // 只有最后一段的话"漂移"就等于乱猜
        return None;
    }
    let want_role = cand.path.last()?.role.as_str();
    let want_idx = cand.path.last()?.index;

    let hits: Vec<usize> = views
        .iter()
        .enumerate()
        .filter(|(_, v)| v.role == want_role)
        .filter(|(_, v)| {
            v.path
                .last()
                .map(|s| s.index.abs_diff(want_idx) <= 1)
                .unwrap_or(false)
        })
        .filter(|(_, v)| tail_matches(&cand.path, &v.path))
        .map(|(i, _)| i)
        .collect();

    unique(hits).map(|index| HealHit {
        index,
        rule: HealRule::PathDrift,
        detail: format!("同层级下序号 ±1 内唯一匹配（{want_role}#{want_idx}）"),
    })
}

// ---------------------------------------------------------------- 辅助

/// 标题归一化：大小写、空白、结尾省略号、结尾括号编号全部抹平。
///
/// `pub(crate)` 是因为 Agent 的工具寻址（[`crate::agent_ui`]）要用同一套规则：
/// 模型抄过来的标题和界面上的标题必须按同一种方式比较，否则
/// 「保存 」和「保存」在自愈里算相等、在 Agent 里算不同，两处行为打架。
pub(crate) fn normalize_title(s: &str) -> String {
    let mut out: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();

    // 结尾的 `…` / `...` / `(2)` / `（2）` 是界面常见的"截断"与"去重"后缀
    loop {
        let before = out.clone();
        for suffix in ["…", "..."] {
            if let Some(stripped) = out.strip_suffix(suffix) {
                out = stripped.to_string();
            }
        }
        for (open, close) in [('(', ')'), ('（', '）')] {
            // 用 strip_suffix 而不是按字节切：`（` 是 3 字节，
            // 直接 pos + 1 会切在字符中间 panic。
            if let Some(head) = out.strip_suffix(close) {
                if let Some(pos) = head.rfind(open) {
                    let inner = &head[pos + open.len_utf8()..];
                    if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
                        out = head[..pos].to_string();
                    }
                }
            }
        }
        if out == before {
            break;
        }
    }
    out
}

fn role_ok(cand: &SelectorCandidate, view: &ElementView) -> bool {
    match &cand.role {
        Some(role) => view.role.eq_ignore_ascii_case(role),
        // 候选没写角色时不做角色过滤，但后面要求"唯一"兜住了风险
        None => true,
    }
}

/// 只允许一个命中。
fn unique(mut hits: Vec<usize>) -> Option<usize> {
    hits.sort_unstable();
    hits.dedup();
    if hits.len() == 1 {
        Some(hits[0])
    } else {
        None
    }
}

/// 路径尾部比较：忽略最后一段的序号，其余必须完全一致。
fn tail_matches(cand: &[PathSegment], actual: &[PathSegment]) -> bool {
    if cand.len() < 2 || actual.len() < 2 {
        return false;
    }
    let n = (cand.len() - 1).min(actual.len() - 1);
    if n == 0 {
        return false;
    }
    cand[cand.len() - 1 - n..cand.len() - 1]
        .iter()
        .zip(actual[actual.len() - 1 - n..actual.len() - 1].iter())
        .all(|(a, b)| a.role == b.role && a.index == b.index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selector::{CandidateKind, NormalizedGeometry};

    fn view(role: &str, title: &str) -> ElementView {
        ElementView {
            role: role.into(),
            title: Some(title.into()),
            ..Default::default()
        }
    }

    fn at(role: &str, title: &str, x: f32, y: f32) -> ElementView {
        ElementView {
            role: role.into(),
            title: Some(title.into()),
            rect: Some(crate::geom::Rect::new(
                (x * 1000.0) as f64,
                (y * 600.0) as f64,
                40.0,
                20.0,
            )),
            window_rect: Some(crate::geom::Rect::new(0.0, 0.0, 1000.0, 600.0)),
            ..Default::default()
        }
    }

    fn cand(kind: CandidateKind, role: &str, title: &str) -> SelectorCandidate {
        SelectorCandidate {
            kind,
            role: Some(role.into()),
            subrole: None,
            title: Some(title.into()),
            description: None,
            identifier: None,
            path: vec![],
            geometry: None,
            weight: 1.0,
        }
    }

    fn sel(c: SelectorCandidate) -> Selector {
        Selector {
            candidates: vec![c],
            min_score: 0.75,
            min_margin: 0.15,
        }
    }

    #[test]
    fn trailing_ellipsis_and_spaces_heal() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "保存"));
        let views = vec![view("AXButton", "  保存… ")];
        let hit = heal(&s, &views).expect("应当自愈");
        assert_eq!(hit.rule, HealRule::NormalizedTitle);
        assert_eq!(hit.index, 0);
    }

    #[test]
    fn duplicate_suffix_heal() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "导出"));
        let views = vec![view("AXButton", "导出 (2)")];
        assert!(heal(&s, &views).is_some());
    }

    #[test]
    fn containing_title_heals() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "保存"));
        let views = vec![view("AXButton", "保存并关闭")];
        let hit = heal(&s, &views).expect("应当自愈");
        assert_eq!(hit.rule, HealRule::PartialTitle);
    }

    #[test]
    fn ambiguous_containing_titles_are_rejected() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "保存"));
        let views = vec![view("AXButton", "保存并关闭"), view("AXButton", "保存草稿")];
        // 两个都包含「保存」→ 不许猜
        assert!(heal(&s, &views).is_none());
    }

    #[test]
    fn role_must_match() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "保存"));
        let views = vec![view("AXStaticText", "保存")];
        assert!(heal(&s, &views).is_none());
    }

    #[test]
    fn nearest_same_role_heals_renamed_button() {
        let mut c = cand(CandidateKind::Geometry, "AXButton", "提交");
        c.geometry = Some(NormalizedGeometry {
            x: 0.5,
            y: 0.5,
            width: 0.04,
            height: 0.03,
        });
        let s = sel(c);
        // 文案彻底换了（不含「提交」二字），但位置几乎没动
        let views = vec![at("AXButton", "好的", 0.5, 0.5)];
        let hit = heal(&s, &views).expect("应当自愈");
        assert_eq!(hit.rule, HealRule::NearestSameRole);
    }

    #[test]
    fn nearest_rejects_when_far_away() {
        let mut c = cand(CandidateKind::Geometry, "AXButton", "提交");
        c.geometry = Some(NormalizedGeometry {
            x: 0.1,
            y: 0.1,
            width: 0.04,
            height: 0.03,
        });
        let s = sel(c);
        let views = vec![at("AXButton", "完全不同的按钮", 0.9, 0.9)];
        assert!(heal(&s, &views).is_none());
    }

    #[test]
    fn nearest_rejects_two_equally_close() {
        let mut c = cand(CandidateKind::Geometry, "AXButton", "提交");
        c.geometry = Some(NormalizedGeometry {
            x: 0.5,
            y: 0.5,
            width: 0.04,
            height: 0.03,
        });
        let s = sel(c);
        let views = vec![
            at("AXButton", "按钮甲", 0.5, 0.5),
            at("AXButton", "按钮乙", 0.5, 0.505),
        ];
        assert!(heal(&s, &views).is_none());
    }

    #[test]
    fn path_drift_tolerates_one_index_shift() {
        let mut c = cand(CandidateKind::StructuralPath, "AXButton", "第三项");
        c.path = vec![
            PathSegment {
                role: "AXWindow".into(),
                index: 0,
            },
            PathSegment {
                role: "AXGroup".into(),
                index: 1,
            },
            PathSegment {
                role: "AXButton".into(),
                index: 2,
            },
        ];
        let s = sel(c);
        let views = vec![ElementView {
            role: "AXButton".into(),
            title: Some("条目甲".into()),
            path: vec![
                PathSegment {
                    role: "AXWindow".into(),
                    index: 0,
                },
                PathSegment {
                    role: "AXGroup".into(),
                    index: 1,
                },
                PathSegment {
                    role: "AXButton".into(),
                    index: 3,
                },
            ],
            ..Default::default()
        }];
        let hit = heal(&s, &views).expect("应当自愈");
        assert_eq!(hit.rule, HealRule::PathDrift);
    }

    #[test]
    fn empty_views_never_heal() {
        let s = sel(cand(CandidateKind::RoleAndTitle, "AXButton", "保存"));
        assert!(heal(&s, &[]).is_none());
    }

    #[test]
    fn normalize_strips_common_noise() {
        assert_eq!(normalize_title(" 保存 …"), "保存");
        assert_eq!(normalize_title("Save (2)"), "save");
        assert_eq!(normalize_title("导出（3）"), "导出");
        // 括号里不是数字就不动
        assert_eq!(normalize_title("打印(PDF)"), "打印(pdf)");
    }
}
