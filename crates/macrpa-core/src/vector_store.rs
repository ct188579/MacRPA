//! 本地向量知识库。
//!
//! 一个库 = 一个 JSON 文件（`<dir>/<名字>.json`），里面是
//! `{ model, entries: [{ text, vector }] }`。没有索引、没有分片——
//! 这是给 RPA 流程用的知识库，几百条是常态、几千条是极限，
//! 暴力余弦一遍完全够快，不值得为此引入向量数据库依赖。
//!
//! 文件里记录 `model`：换向量模型后新旧向量不可比（维度都可能不一样），
//! 检索时如果对不上会在结果里提示。写入不阻止——用户有权利分批补录。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::ai::cosine;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VecEntry {
    pub text: String,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Kb {
    /// 生成这些向量用的模型名；换模型后新旧向量不可比
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub entries: Vec<VecEntry>,
}

pub struct Hit {
    pub text: String,
    pub score: f32,
}

/// 库名只允许中文、字母、数字、`_-`，其余（含 `/` `..`）一律换成 `_`。
/// 库名会拼进文件路径，不能让 `$HOME` 之类的输入变成路径穿越。
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_').to_string();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

fn kb_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.json", sanitize_name(name)))
}

pub fn load(dir: &Path, name: &str) -> Kb {
    let Ok(text) = std::fs::read_to_string(kb_path(dir, name)) else {
        return Kb::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(dir: &Path, name: &str, kb: &Kb) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("创建知识库目录失败：{e}"))?;
    let path = kb_path(dir, name);
    let text = serde_json::to_string_pretty(kb).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入知识库失败：{e}"))
}

/// 追加一条并落盘，返回库里的总条数。
pub fn add(dir: &Path, name: &str, model: &str, text: &str, vector: Vec<f32>) -> Result<usize, String> {
    add_entry(dir, name, model, text, vector)
}

/// 只存文本、不算向量：向量接口不可用（没配 / 服务商不支持 `/embeddings`）时的兜底。
///
/// 知识库的价值在于"检索得到"，而不是"必须用余弦"——几百条资料用关键词
/// 也能排得不错，总好过整个流程在第二个节点就 404。
pub fn add_plain(dir: &Path, name: &str, text: &str) -> Result<usize, String> {
    add_entry(dir, name, KEYWORD_MODEL, text, Vec::new())
}

/// 标记这类条目没有向量，换上向量模型后也不会拿空向量去算余弦
pub const KEYWORD_MODEL: &str = "keyword";

fn add_entry(dir: &Path, name: &str, model: &str, text: &str, vector: Vec<f32>) -> Result<usize, String> {
    let mut kb = load(dir, name);
    if !vector.is_empty() || kb.entries.iter().any(|e| !e.vector.is_empty()) {
        kb.model = model.to_string();
    }
    kb.entries.push(VecEntry {
        text: text.to_string(),
        vector,
    });
    let n = kb.entries.len();
    save(dir, name, &kb)?;
    Ok(n)
}

/// 字符二元组（中文按两字一组，英文先小写再切）。
///
/// 中文没有空格，按词切需要额外词典；二元组足够近似"哪些片段重叠"，
/// 对"退款政策" vs "退款流程"这类只差一字的问法比整句包含更宽容。
fn bigrams(s: &str) -> Vec<String> {
    let lower = s.to_lowercase();
    let chars: Vec<char> = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 2 {
        return chars.iter().map(|c| c.to_string()).collect();
    }
    chars
        .windows(2)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

fn lexical_score(query: &[String], text: &str) -> f32 {
    if query.is_empty() {
        return 0.0;
    }
    let target = bigrams(text);
    if target.is_empty() {
        return 0.0;
    }
    let hit = query.iter().filter(|g| target.contains(g)).count();
    (hit as f32) / (query.len() as f32)
}

/// 检索：有向量的条目走余弦，没向量的条目按关键词打分。
///
/// 混合而不是二选一：用户可能先没配向量模型写了几条，后来配上了，
/// 老条目不该从此永远检索不到。
pub fn query(
    dir: &Path,
    name: &str,
    vector: &[f32],
    text: &str,
    top_k: usize,
) -> Result<Vec<Hit>, String> {
    let kb = load(dir, name);
    if kb.entries.is_empty() {
        return Ok(Vec::new());
    }
    let grams = bigrams(text);
    let mut scored: Vec<Hit> = kb
        .entries
        .iter()
        .map(|e| Hit {
            text: e.text.clone(),
            // 任一边没有向量就没法算余弦，退回关键词
            score: if vector.is_empty() || e.vector.is_empty() {
                lexical_score(&grams, &e.text)
            } else {
                cosine(vector, &e.vector)
            },
        })
        .collect();
    scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let k = top_k.clamp(1, kb.entries.len());
    scored.truncate(k);
    Ok(scored)
}

/// 完全没有向量可用时的纯关键词检索。
pub fn query_text(dir: &Path, name: &str, text: &str, top_k: usize) -> Result<Vec<Hit>, String> {
    query(dir, name, &[], text, top_k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-kb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn name_traversal_is_defused() {
        assert_eq!(sanitize_name("../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_name("  产品手册 v2 "), "产品手册_v2");
        assert_eq!(sanitize_name("///"), "default");
        assert_eq!(sanitize_name(""), "default");
    }

    #[test]
    fn add_then_query_roundtrips() {
        let dir = tmp();
        add(&dir, "手册", "m1", "第一条", vec![1.0, 0.0, 0.0]).unwrap();
        add(&dir, "手册", "m1", "第二条", vec![0.0, 1.0, 0.0]).unwrap();
        add(&dir, "手册", "m1", "第三条", vec![0.9, 0.1, 0.0]).unwrap();

        let hits = query(&dir, "手册", &[0.95, 0.05, 0.0], "第一条", 2).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].text, "第一条"); // 与 [1,0,0] 最接近
        assert!(hits[0].score > 0.99);

        // 库文件真的在磁盘上，且名字被清洗过
        assert!(dir.join("手册.json").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn query_on_missing_kb_is_empty_not_error() {
        let dir = tmp();
        let hits = query(&dir, "没有的库", &[1.0], "", 3).unwrap();
        assert!(hits.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn keyword_mode_finds_by_text_without_vectors() {
        let dir = tmp();
        add_plain(&dir, "手册", "退款政策：7 天内无理由退款").unwrap();
        add_plain(&dir, "手册", "配送：工作日 48 小时内发出").unwrap();

        // 没有向量模型时，问句仍要能命中——否则模板在第二个节点就 404
        let hits = query_text(&dir, "手册", "退款要多久？", 2).unwrap();
        assert_eq!(hits[0].text, "退款政策：7 天内无理由退款");
        assert!(hits[0].score > 0.0);

        // 之后配了向量模型检索，老的关键词条目也不能被漏掉
        let mixed = query(&dir, "手册", &[0.1, 0.2, 0.3], "配送多久", 2).unwrap();
        assert_eq!(mixed[0].text, "配送：工作日 48 小时内发出");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cosine_zero_vector_is_zero_not_nan() {
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
        assert_eq!(cosine(&[], &[]), 0.0);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn top_k_is_clamped() {
        let dir = tmp();
        for i in 0..3 {
            add(&dir, "k", "m", &format!("t{i}"), vec![i as f32]).unwrap();
        }
        assert_eq!(query(&dir, "k", &[1.0], "", 99).unwrap().len(), 3);
        assert_eq!(query(&dir, "k", &[1.0], "", 0).unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
