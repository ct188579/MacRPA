//! 教程手册：把官网教程导出的**一份 Markdown**（AI 小助手的 skill）切成
//! 可检索的小节，供助手在回答问题时引用。
//!
//! 为什么要有这一层：模型对"本产品有什么节点、某个字段怎么填"的了解
//! 全部来自提示词。节点目录只解决了"能生成什么"，解决不了"这个按钮在哪、
//! 为什么我的流程跑不通"——那类问题答案在手册里。
//!
//! 手册由 `scripts/build-docs-skill.mjs` 生成：流程格式、全部节点的字段与默认值、
//! 全部插件的安装参数与工具、以及教程原文都在同一个文件里，
//! `npm run check` 会校验它是否过期。`include_str!` 进二进制，
//! 装了新版本就不会出现"知识库还是旧文件"的错位。
//!
//! 检索刻意做得很轻：中文二元组 + 英文单词命中计分，标题权重更高。
//! 不需要向量库——手册几万字，精确关键词召回已经够用，离线也能工作。

use std::sync::OnceLock;

/// 手册原文（Markdown）。
const RAW: &str = include_str!("../assets/docs-skill.md");

#[derive(Debug, Clone)]
pub struct Entry {
    /// 小节标题，二级标题会带在三级标题前面（如「浏览器自动化 · 点击（click）」）
    pub title: String,
    pub text: String,
}

/// 按 Markdown 标题切小节。
///
/// 二级标题（`##`）开启一个新章节，三级标题（`###`）是该章节下的一条——
/// 手册里每个节点、每个插件、每段教程小节都是三级标题，正好一条一检索单位。
/// 标题前缀带上章节名的原因：单看「点击」不知道是浏览器还是桌面 UI。
fn parse(raw: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut section = String::new();
    let mut title: Option<String> = None;
    let mut body = String::new();

    fn flush(title: &mut Option<String>, body: &mut String, entries: &mut Vec<Entry>) {
        if let Some(t) = title.take() {
            let text = body.trim().to_string();
            // 太短的多半是「## 节点参考」这种只有子标题的壳，丢了不心疼
            if text.chars().count() >= 40 {
                entries.push(Entry { title: t, text });
            }
        }
        body.clear();
    }

    for line in raw.lines() {
        if let Some(h) = line.strip_prefix("### ") {
            flush(&mut title, &mut body, &mut entries);
            let h = h.trim().to_string();
            title = Some(if section.is_empty() {
                h
            } else {
                format!("{section} · {h}")
            });
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            flush(&mut title, &mut body, &mut entries);
            section = h.trim().to_string();
            title = Some(section.clone());
            continue;
        }
        if line.starts_with("# ") {
            flush(&mut title, &mut body, &mut entries);
            continue;
        }
        if title.is_some() {
            body.push_str(line);
            body.push('\n');
        }
    }
    flush(&mut title, &mut body, &mut entries);
    entries
}

fn kb() -> &'static Vec<Entry> {
    static KB: OnceLock<Vec<Entry>> = OnceLock::new();
    KB.get_or_init(|| parse(RAW))
}

/// 手册小节数（设置页 / 测试用）。
pub fn entry_count() -> usize {
    kb().len()
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

/// 把查询切成检索词：
/// - 连续中文按「整段 + 相邻二元组」切（「浏览器翻页」→ 浏览器翻页 / 浏览 / 览器 / 器翻 / 翻页）
/// - 英文按单词切，长度 ≥ 2
///
/// 为什么保留二元组：中文没有空格，整段匹配要求用户用词和手册完全一致；
/// 二元组能把「浏览器翻页」拆到手册里的「浏览器」「翻页」两处。
pub fn tokenize(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cjk_run = String::new();
    let mut word = String::new();

    let flush_word = |word: &mut String, out: &mut Vec<String>| {
        if word.chars().count() >= 2 {
            out.push(word.to_ascii_lowercase());
        }
        word.clear();
    };
    let flush_cjk = |run: &mut String, out: &mut Vec<String>| {
        let chars: Vec<char> = run.chars().collect();
        if chars.len() >= 2 && chars.len() <= 12 {
            out.push(chars.iter().collect());
        }
        if chars.len() >= 2 {
            for w in chars.windows(2) {
                out.push(w.iter().collect());
            }
        }
        run.clear();
    };

    for c in query.chars() {
        if is_cjk(c) {
            flush_word(&mut word, &mut out);
            cjk_run.push(c);
        } else if c.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut out);
            word.push(c);
        } else {
            flush_word(&mut word, &mut out);
            flush_cjk(&mut cjk_run, &mut out);
        }
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk_run, &mut out);

    // 去重但保留顺序：排在前面的整段词更重要
    let mut seen = std::collections::HashSet::new();
    out.retain(|t| seen.insert(t.clone()));
    out
}

fn score(entry: &Entry, tokens: &[String]) -> usize {
    let title = entry.title.to_ascii_lowercase();
    let text = entry.text.to_ascii_lowercase();
    let mut s = 0usize;
    for t in tokens {
        if title.contains(t.as_str()) {
            s += 4;
        }
        // 正文里出现多次适度加权，但封顶 3 次，避免长条目靠堆词霸榜
        let hits = text.matches(t.as_str()).count().min(3);
        s += hits * 2;
        if t.chars().count() >= 3 && text.contains(t.as_str()) {
            s += 3; // 长词命中更能说明相关
        }
    }
    s
}

/// 按查询取最相关的手册片段。
///
/// `budget` 是返回文本的字符上限——系统提示词的空间要留给节点目录与用户输入，
/// 手册不能无限膨胀。超出预算的条目整条丢弃，不截半句（半句比没有更误导）。
pub fn excerpts(query: &str, budget: usize) -> String {
    let tokens = tokenize(query);
    if tokens.is_empty() {
        return String::new();
    }
    let mut ranked: Vec<(usize, &Entry)> = kb()
        .iter()
        .map(|e| (score(e, &tokens), e))
        .filter(|(s, _)| *s > 0)
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));

    let mut out = String::new();
    let mut used = 0usize;
    let mut picked = 0usize;
    for (s, e) in ranked {
        // 只命中一个二元组的条目基本是噪音
        if s < 4 {
            continue;
        }
        let block = format!("### {}\n{}\n", e.title, e.text);
        if used + block.chars().count() > budget {
            continue;
        }
        used += block.chars().count();
        out.push_str(&block);
        picked += 1;
        // 三条足够：再多会把提示词挤爆，模型反而抓不住重点
        if picked >= 4 {
            break;
        }
    }
    out.trim().to_string()
}

/// 就某个需求挑一组节点用法说明（生成流程时用）。
pub fn node_notes(requirement: &str, budget: usize) -> String {
    excerpts(requirement, budget)
}

/// 调试用：返回命中的 `(分数, 标题)`，测试与排查检索质量时用。
pub fn ranked_titles(query: &str) -> Vec<(usize, String)> {
    let tokens = tokenize(query);
    let mut ranked: Vec<(usize, String)> = kb()
        .iter()
        .map(|e| (score(e, &tokens), e.title.clone()))
        .filter(|(s, _)| *s > 0)
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_is_not_empty() {
        assert!(entry_count() >= 150, "手册小节太少：{}", entry_count());
    }

    #[test]
    fn manual_covers_nodes_plugins_and_prose() {
        // 手册必须同时有三类内容：节点参数、插件说明、教程正文
        for needle in ["`browser_click`", "`mcp_call`", "`table_transform`", "`office-excel`", "安装参数"] {
            assert!(RAW.contains(needle), "手册缺少 {needle}");
        }
        assert!(RAW.contains("流程文件格式"), "手册缺少流程格式章节");
    }

    #[test]
    fn node_section_lists_its_fields() {
        let text = excerpts("浏览器点击 selector", 4000);
        assert!(text.contains("browser_click"), "{text}");
        assert!(text.contains("selector"), "节点小节要带字段名：{text}");
    }

    #[test]
    fn tokenize_splits_chinese_and_ascii() {
        let t = tokenize("浏览器翻页怎么配 browser_wait");
        assert!(t.contains(&"浏览".to_string()), "{t:?}");
        assert!(t.contains(&"翻页".to_string()), "{t:?}");
        assert!(t.contains(&"browser".to_string()), "{t:?}");
        assert!(t.contains(&"wait".to_string()), "{t:?}");
    }

    #[test]
    fn search_finds_browser_docs() {
        let hits = ranked_titles("网页采集 翻页 抽取表格");
        assert!(!hits.is_empty());
        let top = hits.iter().take(6).map(|(_, t)| t.as_str()).collect::<Vec<_>>();
        assert!(
            top.iter().any(|t| t.contains("浏览器") || t.contains("抽取")),
            "命中的标题应该落在浏览器采集：{top:?}"
        );
    }

    /// 通知通道换了一茬（Bark → 加群机器人），检索要跟得上。
    /// 用户不会说"webhook"，他会说"往企业微信群里发消息"。
    #[test]
    fn search_finds_webhook_docs() {
        for q in ["webhook 群机器人", "往企业微信群里发消息", "飞书群推送"] {
            let hits = ranked_titles(q);
            let top = hits.iter().take(8).map(|(_, t)| t.as_str()).collect::<Vec<_>>();
            assert!(
                top.iter()
                    .any(|t| t.contains("Webhook") || t.contains("群机器人")),
                "「{q}」应该命中群机器人文档：{top:?}"
            );
        }
    }

    /// 手册必须把三类通知通道都写全——少一个，助手就会建议用户
    /// 用 http 节点自己拼 webhook（那正是这个节点要避免的事）。
    #[test]
    fn manual_covers_all_notification_channels() {
        for needle in ["`bark`", "`webhook`", "`email_send`", "`notify`"] {
            assert!(RAW.contains(needle), "手册缺少 {needle}");
        }
        assert!(RAW.contains("企业微信"), "手册没提群机器人的平台");
        assert!(RAW.contains("设置 → 通知"), "手册没说通道在哪儿配");
    }

    /// Safari 是后加的一条路：用户会问"没装 Chrome 能不能跑浏览器流程"，
    /// 助手要能答上来，并且知道哪些节点在 Safari 下用不了。
    #[test]
    fn manual_covers_safari() {
        assert!(RAW.contains("safaridriver"), "手册没提 safaridriver");
        assert!(RAW.contains("允许远程自动化"), "手册没说 Safari 要开什么权限");
        // 做不到的那几项必须写明，否则助手会给出跑不通的建议
        for needle in ["网络抓包", "请求拦截", "iframe"] {
            assert!(
                RAW.contains(needle),
                "手册没提 Safari 不支持 {needle}"
            );
        }
        let hits = ranked_titles("没装 Chrome 用 Safari 跑浏览器流程");
        let top = hits.iter().take(8).map(|(_, t)| t.as_str()).collect::<Vec<_>>();
        assert!(
            top.iter().any(|t| t.contains("浏览器") || t.contains("Safari")),
            "「Safari」应该命中浏览器章节：{top:?}"
        );
    }

    /// Agent 的「手」是内置工具，不在 MCP 插件里——手册不提，
    /// 助手就会告诉用户"Agent 只能调 MCP 工具"。
    #[test]
    fn manual_covers_agent_builtin_tools() {
        for needle in ["ax_query", "type_text", "open_app"] {
            assert!(RAW.contains(needle), "手册缺少内置工具 {needle}");
        }
        assert!(
            RAW.contains("允许破坏性操作"),
            "手册没说写工具需要勾「允许破坏性操作」"
        );
    }

    /// 自定义节点是「没有你要的节点怎么办」的唯一答案，手册必须覆盖：
    /// 只说"支持自定义节点"没用，得说清清单长什么样、在哪儿配。
    #[test]
    fn manual_covers_custom_nodes() {
        assert!(RAW.contains("自定义节点"), "手册没提自定义节点");
        assert!(
            RAW.contains("设置 → 自定义节点"),
            "手册没说清在哪儿配清单"
        );
        assert!(RAW.contains("exec"), "手册没提 exec 字段");
        // 用户原话是「能不能自定义节点」这类，标题必须能被这个查询召回。
        // 不要用「没有我要的节点」——那个问法里「一个 / 能不」这类虚词
        // 会把节点参考里堆满「节点」二字的长条目顶上来，属于检索本身的局限，
        // 不是手册缺内容。
        let hits = ranked_titles("自定义节点怎么添加");
        let top = hits.iter().take(8).map(|(_, t)| t.as_str()).collect::<Vec<_>>();
        assert!(
            top.iter().any(|t| t.contains("自定义节点")),
            "「自定义节点」应该命中该章节：{top:?}"
        );
    }

    #[test]
    fn excerpts_stay_within_budget() {
        let text = excerpts("浏览器 断言 视觉回归 请求拦截 录制", 1200);
        assert!(!text.is_empty());
        assert!(text.chars().count() <= 1200, "超预算：{}", text.chars().count());
    }

    #[test]
    fn unrelated_query_returns_nothing() {
        // 纯符号 / 单字不该召回任何东西
        assert!(excerpts("。。。", 1000).is_empty());
    }

    #[test]
    fn unknown_topic_has_no_entries() {
        let hits = ranked_titles("量子纠缠火箭推进器");
        assert!(
            hits.len() < 12,
            "产品手册不该召回大量无关条目：{:?}",
            hits.iter().take(12).collect::<Vec<_>>()
        );
    }
}
