//! 网页操作录制 → 流程文件。
//!
//! 采集在浏览器里完成（`browser.rs` 注入的 `RECORDER_JS` 记录点击/输入/下拉），
//! 这里只做**纯逻辑**：把录到的 JSON 动作译成节点，装配成一条线性流程。
//! 和 app 层的 [`crate::record`]（点桌面应用）是两条独立通道：
//! 网页有 DOM 选择器，比 AX 定位稳得多，没必要复用那套启发式。

use serde_json::Value as Json;

use crate::error::{CoreError, CoreResult};
use crate::flow::{Edge, Flow, Node, NodeKind};

/// 把录到的动作装配成流程。
///
/// 返回 `(流程, 提示)`：提示里写清楚跳过了几个动作，免得用户以为"录漏了"。
pub fn build_flow(actions: &[Json], start_url: &str) -> CoreResult<(Flow, String)> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let id = format!("flow-rec-{stamp}");
    let mut flow = Flow::new(id, format!("网页录制 {stamp}"));

    let mut steps: Vec<(NodeKind, String)> = Vec::new();
    steps.push((
        NodeKind::BrowserOpen {
            browser: None,
            headless: false,
            // 0 = 自动挑空闲端口，录制回放不会撞上别的流程
            port: 0,
            profile: None,
            url: Some(start_url.to_string()).filter(|u| !u.trim().is_empty()),
            keep_open: false,
            user_agent: None,
            viewport: None,
            locale: None,
            proxy: None,
        },
        "打开浏览器".to_string(),
    ));

    let mut skipped = 0usize;
    for a in actions {
        let kind = a.get("t").and_then(|x| x.as_str()).unwrap_or("");
        let sel = a.get("s").and_then(|x| x.as_str()).unwrap_or("").trim();
        let text = a.get("text").and_then(|x| x.as_str()).unwrap_or("");
        if sel.is_empty() && kind != "key" {
            skipped += 1;
            continue;
        }
        match kind {
            "click" => steps.push((
                NodeKind::BrowserClick {
                    selector: sel.to_string(),
                },
                format!("点击 {}", hint(sel, text)),
            )),
            "fill" => steps.push((
                NodeKind::BrowserType {
                    selector: sel.to_string(),
                    text: text.to_string(),
                    captcha: None,
                },
                format!("输入到 {}", hint(sel, "")),
            )),
            "select" => steps.push((
                NodeKind::BrowserForm {
                    action: "select".to_string(),
                    selector: sel.to_string(),
                    value: text.to_string(),
                },
                format!("选择 {}", hint(sel, text)),
            )),
            "key" => {
                let combo = a.get("combo").and_then(|x| x.as_str()).unwrap_or("Enter");
                steps.push((
                    NodeKind::BrowserKey {
                        combo: combo.to_string(),
                        selector: None,
                        text: String::new(),
                        delay_ms: 0,
                    },
                    format!("按键 {combo}"),
                ))
            }
            _ => {
                skipped += 1;
            }
        }
    }

    let mut prev: Option<String> = None;
    for (i, (kind, label)) in steps.into_iter().enumerate() {
        let nid = format!("step{}", i + 1);
        let mut node = Node::new(nid.clone(), label, kind);
        node.position = Some((
            80.0 + (i % 4) as f32 * 272.0,
            70.0 + (i / 4) as f32 * 120.0,
        ));
        flow.add_node(node);
        if let Some(p) = prev.take() {
            flow.connect(Edge::new(p, nid.clone()));
        }
        prev = Some(nid);
    }

    flow.description = format!(
        "由网页录制器生成，共 {} 个节点{}。",
        flow.nodes.len(),
        if skipped > 0 {
            format!("（跳过 {skipped} 个没有选择器的动作）")
        } else {
            String::new()
        }
    );
    flow.validate()?;

    let note = if skipped > 0 {
        format!("；跳过 {skipped} 个无法定位的动作（没有选择器）")
    } else {
        String::new()
    };
    Ok((flow, note))
}

/// 把流程写成一个 JSON 文件（和流程库的文件格式一致）。
pub fn save_flow_file(flow: &Flow, path: &str) -> CoreResult<()> {
    let text = serde_json::to_string_pretty(flow)
        .map_err(|e| CoreError::Other(format!("流程序列化失败：{e}")))?;
    if let Some(dir) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
    }
    std::fs::write(path, text).map_err(|e| CoreError::Other(format!("写流程文件失败：{e}")))?;
    Ok(())
}

fn hint(sel: &str, text: &str) -> String {
    let s = if sel.chars().count() > 42 {
        let t: String = sel.chars().take(42).collect();
        format!("{t}…")
    } else {
        sel.to_string()
    };
    let t = text.trim();
    if t.is_empty() {
        s
    } else {
        let t = if t.chars().count() > 16 {
            format!("{}…", t.chars().take(16).collect::<String>())
        } else {
            t.to_string()
        };
        format!("{s}（{t}）")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_a_linear_flow_with_open_first() {
        let acts = vec![
            json!({ "t": "click", "s": "#go", "text": "开始" }),
            json!({ "t": "fill", "s": "#q", "text": "hello" }),
            json!({ "t": "select", "s": "#city", "text": "北京" }),
            json!({ "t": "key", "combo": "Enter" }),
        ];
        let (flow, note) = build_flow(&acts, "https://example.com").expect("应能装配");
        assert!(note.is_empty());
        assert_eq!(flow.nodes.len(), 5);
        assert_eq!(flow.nodes[0].label, "打开浏览器");
        assert!(matches!(flow.nodes[1].kind, NodeKind::BrowserClick { .. }));
        assert!(matches!(flow.nodes[2].kind, NodeKind::BrowserType { .. }));
        assert!(matches!(flow.nodes[3].kind, NodeKind::BrowserForm { .. }));
        assert!(matches!(flow.nodes[4].kind, NodeKind::BrowserKey { .. }));
        // 线性：4 条边，入口是第一个节点
        assert_eq!(flow.edges.len(), 4);
        assert_eq!(flow.entry, "step1");
        flow.validate().expect("生成的流程必须能通过校验");
    }

    #[test]
    fn skips_actions_without_selector_and_says_so() {
        let acts = vec![
            json!({ "t": "click", "s": "", "text": "x" }),
            json!({ "t": "mystery", "s": "#a" }),
            json!({ "t": "click", "s": "#a" }),
        ];
        let (flow, note) = build_flow(&acts, "").expect("应能装配");
        assert_eq!(flow.nodes.len(), 2);
        assert!(note.contains("跳过 2 个"), "{note}");
    }

    #[test]
    fn saved_flow_roundtrips_as_json() {
        let acts = vec![json!({ "t": "click", "s": "#a" })];
        let (flow, _) = build_flow(&acts, "https://example.com").expect("应能装配");
        let dir = std::env::temp_dir().join(format!("macrpa-rec-{}", uuid::Uuid::new_v4()));
        let path = dir.join("flow.json");
        save_flow_file(&flow, path.to_string_lossy().as_ref()).expect("写文件");
        let text = std::fs::read_to_string(&path).expect("读文件");
        let back: Flow = serde_json::from_str(&text).expect("应能解析");
        assert_eq!(back.nodes.len(), flow.nodes.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
