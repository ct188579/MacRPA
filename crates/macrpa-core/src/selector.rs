//! 选择器体系 —— 本产品的核心护城河。
//!
//! 流程稳定性 90% 由选择器决定。设计原则：
//!
//! 1. **多因子加权**：一个元素用 identifier / role / title / 结构路径 / 归一化几何 共同描述。
//! 2. **多候选**：一个目标存 3–5 个候选，按稳定性排序，执行时依次尝试。
//! 3. **宁可报错，不可点错**：分数不够或与次优差距过小时返回 `Ambiguous`，
//!    让用户确认。误点造成的后果（误删、误发）远大于"找不到"。
//! 4. **归一化几何**：用相对窗口的 0..1 坐标，抗分辨率与窗口尺寸变化。

use serde::{Deserialize, Serialize};

use crate::geom::{Point, Rect};

/// 选择器中的一个定位因子。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    /// AXIdentifier —— 开发者显式设置的 id，最稳定。
    Identifier,
    /// role + title/description —— 次稳定。
    RoleAndTitle,
    /// 父子层级路径 + 兄弟序号 —— 布局变化即失效。
    StructuralPath,
    /// 归一化几何位置 —— 抗分辨率，不抗布局。
    Geometry,
    /// 视觉模板 —— 最后兜底（v1 实现）。
    Template,
}

impl CandidateKind {
    /// 稳定性基础分，用于候选排序与 UI 展示。
    pub fn stability(&self) -> f32 {
        match self {
            CandidateKind::Identifier => 0.95,
            CandidateKind::RoleAndTitle => 0.80,
            CandidateKind::StructuralPath => 0.45,
            CandidateKind::Geometry => 0.40,
            CandidateKind::Template => 0.50,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            CandidateKind::Identifier => "标识符",
            CandidateKind::RoleAndTitle => "角色+标题",
            CandidateKind::StructuralPath => "结构路径",
            CandidateKind::Geometry => "相对位置",
            CandidateKind::Template => "视觉模板",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathSegment {
    pub role: String,
    pub index: usize,
}

/// 相对窗口的归一化矩形（0..1）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedGeometry {
    pub fn center(&self) -> Point {
        Point::new(
            (self.x + self.width / 2.0) as f64,
            (self.y + self.height / 2.0) as f64,
        )
    }

    pub fn from_rect(rect: Rect, window: Rect) -> Self {
        if window.size.width <= 0.0 || window.size.height <= 0.0 {
            return Self {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            };
        }
        Self {
            x: ((rect.origin.x - window.origin.x) / window.size.width) as f32,
            y: ((rect.origin.y - window.origin.y) / window.size.height) as f32,
            width: (rect.size.width / window.size.width) as f32,
            height: (rect.size.height / window.size.height) as f32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectorCandidate {
    pub kind: CandidateKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subrole: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<PathSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<NormalizedGeometry>,
    #[serde(default = "default_weight")]
    pub weight: f32,
}

fn default_weight() -> f32 {
    1.0
}

/// 用于匹配的元素视图（不含系统句柄，可自由跨线程传递）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ElementView {
    pub role: String,
    pub subrole: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub identifier: Option<String>,
    pub value: Option<String>,
    pub rect: Option<Rect>,
    pub window_rect: Option<Rect>,
    pub path: Vec<PathSegment>,
}

impl SelectorCandidate {
    /// 对单个元素打分（0.0–1.0）。
    ///
    /// 规则：
    /// - identifier 明确存在且不相等 → 直接 0 分（硬不匹配）
    /// - 其余因子按权重累加，未匹配的因子贡献 0
    /// - 得分 = 命中权重 / 总权重
    pub fn score(&self, view: &ElementView) -> f32 {
        if let (Some(a), Some(b)) = (&self.identifier, &view.identifier) {
            if !a.is_empty() && a != b {
                return 0.0;
            }
        }

        let mut total = 0.0f32;
        let mut hit = 0.0f32;

        // identifier
        if let Some(id) = &self.identifier {
            if !id.is_empty() {
                total += 40.0;
                if view.identifier.as_deref() == Some(id.as_str()) {
                    hit += 40.0;
                }
            }
        }

        // role / subrole
        if let Some(role) = &self.role {
            total += 15.0;
            if view.role.eq_ignore_ascii_case(role) {
                hit += 15.0;
            }
        }
        if let Some(sub) = &self.subrole {
            total += 5.0;
            if view.subrole.as_deref() == Some(sub.as_str()) {
                hit += 5.0;
            }
        }

        // title / description
        if let Some(t) = &self.title {
            total += 15.0;
            if view.title.as_deref() == Some(t.as_str()) {
                hit += 15.0;
            }
        }
        if let Some(d) = &self.description {
            total += 8.0;
            if view.description.as_deref() == Some(d.as_str()) {
                hit += 8.0;
            }
        }

        // 结构路径
        if !self.path.is_empty() {
            total += 10.0;
            if self.path_matches(&view.path) {
                hit += 10.0;
            }
        }

        // 归一化几何
        if let (Some(g), Some(rect), Some(win)) = (self.geometry, view.rect, view.window_rect) {
            total += 7.0;
            let actual = NormalizedGeometry::from_rect(rect, win);
            let d = ((g.center().x - actual.center().x).powi(2)
                + (g.center().y - actual.center().y).powi(2))
            .sqrt();
            // 中心点距离 0 → 满分；距离 ≥ 0.15（相对窗口）→ 0 分
            let sim = (1.0 - (d / 0.15)).clamp(0.0, 1.0) as f32;
            hit += 7.0 * sim;
        }

        if total <= 0.0 {
            return 0.0;
        }
        (hit / total).clamp(0.0, 1.0)
    }

    fn path_matches(&self, actual: &[PathSegment]) -> bool {
        // 只比较末尾 N 段（越靠近目标越重要）
        let n = self.path.len().min(actual.len());
        if n == 0 {
            return false;
        }
        self.path[self.path.len() - n..]
            .iter()
            .zip(actual[actual.len() - n..].iter())
            .all(|(a, b)| a.role == b.role && a.index == b.index)
    }
}

/// 匹配结果。
#[derive(Debug, Clone, PartialEq)]
pub enum MatchOutcome {
    /// 唯一命中，返回索引与分数。
    Found { index: usize, score: f32 },
    /// 分数不足或差距过小，需要用户确认。
    Ambiguous { candidates: Vec<(usize, f32)> },
    NotFound,
}

impl MatchOutcome {
    pub fn is_found(&self) -> bool {
        matches!(self, MatchOutcome::Found { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selector {
    pub candidates: Vec<SelectorCandidate>,
    #[serde(default = "default_min_score")]
    pub min_score: f32,
    /// 最高分与次高分的差值下限，低于此值视为歧义。
    #[serde(default = "default_min_margin")]
    pub min_margin: f32,
}

fn default_min_score() -> f32 {
    0.75
}

fn default_min_margin() -> f32 {
    0.15
}

impl Default for Selector {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            min_score: default_min_score(),
            min_margin: default_min_margin(),
        }
    }
}

impl Selector {
    pub fn new(candidates: Vec<SelectorCandidate>) -> Self {
        let mut s = Self {
            candidates,
            ..Default::default()
        };
        s.sort_candidates();
        s
    }

    pub fn sort_candidates(&mut self) {
        self.candidates
            .sort_by(|a, b| b.kind.stability().total_cmp(&a.kind.stability()));
    }

    /// 对候选集合打分，按候选顺序依次尝试，返回第一个确定命中的结果。
    pub fn match_against(&self, views: &[ElementView]) -> MatchOutcome {
        for cand in &self.candidates {
            let mut scored: Vec<(usize, f32)> = views
                .iter()
                .enumerate()
                .map(|(i, v)| (i, cand.score(v)))
                .filter(|(_, s)| *s > 0.0)
                .collect();

            if scored.is_empty() {
                continue;
            }
            scored.sort_by(|a, b| b.1.total_cmp(&a.1));

            let (best_idx, best) = scored[0];
            let second = scored.get(1).map(|(_, s)| *s).unwrap_or(0.0);

            if best >= self.min_score {
                if scored.len() > 1 && (best - second) < self.min_margin {
                    // 多个元素得分接近 —— 交给用户确认，不瞎点
                    let top: Vec<(usize, f32)> = scored.into_iter().take(5).collect();
                    return MatchOutcome::Ambiguous { candidates: top };
                }
                return MatchOutcome::Found {
                    index: best_idx,
                    score: best,
                };
            }
        }
        MatchOutcome::NotFound
    }

    /// 从元素视图生成候选选择器（拾取器的核心逻辑）。
    pub fn generate(view: &ElementView) -> Selector {
        let mut candidates = Vec::new();

        // 1. identifier
        if let Some(id) = &view.identifier {
            if !id.is_empty() {
                candidates.push(SelectorCandidate {
                    kind: CandidateKind::Identifier,
                    role: None,
                    subrole: None,
                    title: None,
                    description: None,
                    identifier: Some(id.clone()),
                    path: Vec::new(),
                    geometry: None,
                    weight: 1.0,
                });
            }
        }

        // 2. role + title（title 为空时退化为 description）
        let label = view
            .title
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| view.description.clone().filter(|s| !s.is_empty()));

        if label.is_some() {
            candidates.push(SelectorCandidate {
                kind: CandidateKind::RoleAndTitle,
                role: Some(view.role.clone()),
                subrole: view.subrole.clone(),
                title: view.title.clone().filter(|s| !s.is_empty()),
                description: if view.title.as_deref().unwrap_or("").is_empty() {
                    view.description.clone().filter(|s| !s.is_empty())
                } else {
                    None
                },
                identifier: None,
                path: Vec::new(),
                geometry: None,
                weight: 1.0,
            });
        }

        // 3. 结构路径
        if !view.path.is_empty() {
            candidates.push(SelectorCandidate {
                kind: CandidateKind::StructuralPath,
                role: Some(view.role.clone()),
                subrole: None,
                title: None,
                description: None,
                identifier: None,
                path: view.path.clone(),
                geometry: None,
                weight: 1.0,
            });
        }

        // 4. 归一化几何
        if let (Some(rect), Some(win)) = (view.rect, view.window_rect) {
            if !win.is_empty() {
                candidates.push(SelectorCandidate {
                    kind: CandidateKind::Geometry,
                    role: Some(view.role.clone()),
                    subrole: None,
                    title: None,
                    description: None,
                    identifier: None,
                    path: Vec::new(),
                    geometry: Some(NormalizedGeometry::from_rect(rect, win)),
                    weight: 1.0,
                });
            }
        }

        Selector::new(candidates)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: Option<&str>, title: &str) -> ElementView {
        ElementView {
            role: "AXButton".into(),
            subrole: None,
            title: Some(title.into()),
            description: None,
            identifier: id.map(|s| s.to_string()),
            value: None,
            rect: Some(Rect::new(100.0, 100.0, 80.0, 24.0)),
            window_rect: Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            path: vec![
                PathSegment {
                    role: "AXWindow".into(),
                    index: 0,
                },
                PathSegment {
                    role: "AXButton".into(),
                    index: 2,
                },
            ],
        }
    }

    #[test]
    fn identifier_wins_over_title() {
        let s = Selector::generate(&view(Some("login-btn"), "登录"));
        assert_eq!(s.candidates[0].kind, CandidateKind::Identifier);
        let outcome = s.match_against(&[view(Some("login-btn"), "登录")]);
        assert!(outcome.is_found());
    }

    #[test]
    fn identifier_mismatch_scores_zero() {
        let s = Selector::generate(&view(Some("login-btn"), "登录"));
        let other = view(Some("cancel-btn"), "登录");
        // identifier 候选不匹配，但 title 候选应命中
        let outcome = s.match_against(&[other]);
        assert!(outcome.is_found(), "title 候选应兜底命中");
    }

    #[test]
    fn ambiguous_when_two_identical_buttons() {
        let mut s = Selector::generate(&view(None, "确定"));
        // 只保留 role+title 候选，模拟两个同名按钮
        s.candidates.retain(|c| c.kind == CandidateKind::RoleAndTitle);
        let a = view(None, "确定");
        let b = view(None, "确定");
        let outcome = s.match_against(&[a, b]);
        assert!(matches!(outcome, MatchOutcome::Ambiguous { .. }));
    }

    #[test]
    fn not_found_when_nothing_matches() {
        let s = Selector::generate(&view(Some("x"), "登录"));
        let other = ElementView {
            role: "AXStaticText".into(),
            title: Some("完全不相关".into()),
            ..Default::default()
        };
        assert_eq!(s.match_against(&[other]), MatchOutcome::NotFound);
    }

    #[test]
    fn geometry_normalized_relative_to_window() {
        let g = NormalizedGeometry::from_rect(
            Rect::new(400.0, 300.0, 80.0, 20.0),
            Rect::new(0.0, 0.0, 800.0, 600.0),
        );
        assert!((g.x - 0.5).abs() < 1e-6);
        assert!((g.y - 0.5).abs() < 1e-6);
    }
}
