//! AI 语义自愈：规则自愈（`heal.rs` 的四条规则）救不回来时，让多模态模型
//! 从候选列表里认出"用户原本想点的是哪个"。
//!
//! **为什么默认关闭**：规则自愈是本地的、毫秒级、可解释；AI 自愈是网络调用
//! （慢、花钱、结果不可复现），而且界面自动化失败时宁可快失败——所以它
//! 只在「设置 → AI → AI 自愈」显式打开后，且确实配了模型时才介入。
//!
//! **为什么不是"AI 重选选择器"**：AI 只做一道选择题——"这个目标最像列表里
//! 哪一项？"命中必须落在真实快照的下标上，越界 / 乱答一律按"AI 也找不到"
//! 处理，落到既有的失败诊断。AI 永远不发明元素，只认领元素。

use crate::ai::{ChatRequest, AiConfig};
use crate::error::CoreResult;
use crate::selector::ElementView;
use serde_json::Value as Json;

/// 候选清单上限。窗口里几百个元素全发给模型既慢又贵，
/// 而且选择器匹配的候选本来就该在目标附近。
const MAX_CANDIDATES: usize = 40;

/// 一次 AI 自愈请求的提示词（纯函数，单测钉住形状）。
pub fn build_prompt(target_desc: &str, selector_desc: &str, views: &[ElementView]) -> String {
    let mut out = String::new();
    out.push_str("你在帮一个 macOS 自动化工具做「元素认领」。\n");
    out.push_str(&format!(
        "流程想操作的目标是：{target_desc}（选择器条件：{selector_desc}），\
         但按条件精确匹配和规则自愈都没找到。下面是当前窗口里的元素清单，\
         每行格式：`编号 | 角色 | 标题 | 说明 | 标识符`。\n\n"
    ));
    for (i, v) in views.iter().take(MAX_CANDIDATES).enumerate() {
        out.push_str(&format!(
            "{} | {} | {} | {} | {}\n",
            i,
            v.role,
            v.title.as_deref().unwrap_or(""),
            v.description.as_deref().unwrap_or(""),
            v.identifier.as_deref().unwrap_or(""),
        ));
    }
    out.push_str(
        "\n从清单里挑出最像目标的一项，只回一个 JSON 对象：\n\
         {\"index\": 编号, \"reason\": \"一句中文理由\"}\n\
         没有一项像就回 {\"index\": -1, \"reason\": \"理由\"}。不要输出别的。",
    );
    out
}

/// 解析模型回复：`{"index": N}`。越界 / 非数字 / 没有字段都算"没找到"。
pub fn parse_reply(text: &str, views_len: usize) -> Option<usize> {
    let json = extract_json(text)?;
    let idx = json.get("index")?.as_i64()?;
    if idx < 0 {
        return None; // 模型明确说没有
    }
    let idx = idx as usize;
    if idx >= views_len.min(MAX_CANDIDATES) {
        return None; // 越界 = 乱答，宁可不认领
    }
    Some(idx)
}

/// 从回复里抠出第一个 JSON 对象（模型偶尔会带 ```json 围栏）。
fn extract_json(text: &str) -> Option<Json> {
    let trimmed = text.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str(&trimmed[start..=end]).ok()
}

/// 完整的一次 AI 自愈：构建提示 → 调模型 → 解析 → 返回候选下标。
///
/// 模型没配（`ai.api_key` 为空）返回 Ok(None)——调用方不必为此单独判断。
pub fn suggest(
    cfg: &AiConfig,
    target_desc: &str,
    selector_desc: &str,
    views: &[ElementView],
) -> CoreResult<Option<usize>> {
    if cfg.api_key.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Ok(None);
    }
    let prompt = build_prompt(target_desc, selector_desc, views);
    let req = ChatRequest {
        system: None,
        user: &prompt,
        history: Vec::new(),
        json_mode: true,
        model: None,
        temperature: Some(0.0),
        max_tokens: Some(200),
        images: Vec::new(),
        extra: None,
    };
    let reply = crate::ai::chat(cfg, &req)?;
    Ok(parse_reply(&reply.text, views.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Point, Rect, Size};

    fn view(role: &str, title: &str) -> ElementView {
        ElementView {
            role: role.into(),
            title: Some(title.into()),
            rect: Some(Rect {
                origin: Point::new(0.0, 0.0),
                size: Size::new(10.0, 10.0),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn prompt_lists_candidates_with_indices() {
        let views = vec![view("AXButton", "登录"), view("AXButton", "取消")];
        let p = build_prompt("「登录」按钮", "title = 登录", &views);
        assert!(p.contains("0 | AXButton | 登录"));
        assert!(p.contains("1 | AXButton | 取消"));
        assert!(p.contains("\"index\""));
    }

    #[test]
    fn prompt_caps_the_candidate_list() {
        let views: Vec<ElementView> = (0..100)
            .map(|i| view("AXButton", &format!("按钮{i}")))
            .collect();
        let p = build_prompt("x", "y", &views);
        assert!(!p.contains("按钮99"), "超过上限的候选不进提示词");
        assert!(p.contains("按钮39"));
    }

    #[test]
    fn parses_plain_and_fenced_replies() {
        let views = vec![view("AXButton", "登录")];
        assert_eq!(parse_reply("{\"index\": 0}", views.len()), Some(0));
        assert_eq!(
            parse_reply("```json\n{\"index\": 0, \"reason\": \"标题一致\"}\n```", views.len()),
            Some(0)
        );
        assert_eq!(parse_reply("{\"index\": -1}", views.len()), None, "模型说没有");
        assert_eq!(parse_reply("{\"index\": 5}", 1), None, "越界按没找到");
        assert_eq!(parse_reply("这不是 JSON", 1), None);
        assert_eq!(parse_reply("{\"nope\": 1}", 1), None);
    }

    #[test]
    fn suggest_without_key_is_a_no() {
        let views = vec![view("AXButton", "登录")];
        let cfg = AiConfig::default();
        assert_eq!(suggest(&cfg, "x", "y", &views).unwrap(), None);
    }
}
