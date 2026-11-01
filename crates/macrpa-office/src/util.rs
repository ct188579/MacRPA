//! 参数解析、路径展开、表格形状归一。
//!
//! 三个插件共用这一层，是因为"用户到底会怎么把表格传进来"这件事只有一个答案：
//! 可能是二维数组、可能是对象数组、可能是从上一个节点里 `$rows` 插值出来的
//! Markdown 表、也可能是一段直接粘贴的 CSV。全都得认。

use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

// ================================================================ 参数

pub fn arg_str(a: &Json, k: &str) -> Result<String, String> {
    a.get(k)
        .and_then(Json::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("缺少参数 {k}"))
}

pub fn arg_opt(a: &Json, k: &str) -> Option<String> {
    a.get(k)
        .and_then(Json::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn arg_i64(a: &Json, k: &str) -> Option<i64> {
    a.get(k).and_then(|v| match v {
        Json::Number(n) => n.as_i64(),
        Json::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    })
}

pub fn arg_bool(a: &Json, k: &str, def: bool) -> bool {
    match a.get(k) {
        Some(Json::Bool(b)) => *b,
        Some(Json::String(s)) => matches!(s.trim(), "1" | "true" | "yes" | "on"),
        Some(Json::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => def,
    }
}

// ================================================================ 路径

/// 展开 `~` / `$HOME`。Finder 启动的进程工作目录是 `/`，
/// 不展开的话 `~/Downloads/a.xlsx` 会被解析成 `./~/Downloads/a.xlsx`。
pub fn expand(p: &str) -> PathBuf {
    let p = p.trim();
    let home = std::env::var("HOME").unwrap_or_default();
    let rest = p
        .strip_prefix("~/")
        .map(|r| r.to_string())
        .or_else(|| p.strip_prefix("$HOME/").map(|r| r.to_string()));
    match rest {
        Some(r) => PathBuf::from(home).join(r),
        None if p == "~" || p == "$HOME" => PathBuf::from(home),
        None => PathBuf::from(p),
    }
}

pub fn arg_path(a: &Json, k: &str) -> Result<PathBuf, String> {
    Ok(expand(&arg_str(a, k)?))
}

pub fn ensure_parent(p: &Path) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        if !dir.as_os_str().is_empty() && !dir.exists() {
            std::fs::create_dir_all(dir).map_err(|e| format!("建目录失败 {}：{e}", dir.display()))?;
        }
    }
    Ok(())
}

/// 给人看的路径：主目录部分换成 `~`，日志和返回值里短一些。
pub fn pretty_path(p: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let s = p.display().to_string();
    if !home.is_empty() {
        if let Some(rest) = s.strip_prefix(&format!("{home}/")) {
            return format!("~/{rest}");
        }
    }
    s
}

// ================================================================ 表格

/// 把"用户可能传的任何表格形状"归一成 `Vec<Vec<Json>>`。
///
/// 认四种：
/// 1. `[[1,2],[3,4]]` —— 二维数组；
/// 2. `[{"姓名":"张三","金额":100}]` —— 对象数组（键按首次出现顺序当表头）；
/// 3. Markdown 表（`| a | b |` 加分隔行）—— 上一个节点 `$rows` 插值出来的就是它；
/// 4. CSV / TSV 文本 —— 直接粘过来的最常见。
///
/// 纯数字单元格会被还原成数字，但**前导零不还原**（`007` 是编号，不是 7）。
pub fn parse_rows(v: &Json) -> Result<Vec<Vec<Json>>, String> {
    match v {
        Json::Array(items) if items.is_empty() => Ok(Vec::new()),
        Json::Array(items) => {
            if items.iter().all(|i| i.is_array()) {
                return Ok(items
                    .iter()
                    .map(|row| {
                        row.as_array()
                            .map(|cells| cells.iter().map(coerce).collect())
                            .unwrap_or_default()
                    })
                    .collect());
            }
            if items.iter().all(|i| i.is_object()) {
                return Ok(objects_to_rows(items));
            }
            Err("rows 是数组，但里面既不是数组也不是对象".into())
        }
        Json::String(text) => {
            let t = text.trim();
            if t.is_empty() {
                return Ok(Vec::new());
            }
            if t.starts_with('[') {
                if let Ok(parsed) = serde_json::from_str::<Json>(t) {
                    return parse_rows(&parsed);
                }
            }
            if t.starts_with('|') || t.contains("\n|") {
                return Ok(parse_markdown(t));
            }
            let delim = if t.contains('\t') { '\t' } else { ',' };
            Ok(parse_delimited(t, delim))
        }
        Json::Object(_) => Ok(objects_to_rows(std::slice::from_ref(v))),
        _ => Err("rows 必须是数组、Markdown 表或 CSV 文本".into()),
    }
}

fn objects_to_rows(items: &[Json]) -> Vec<Vec<Json>> {
    // 表头 = 所有对象出现过的键的并集。
    // 注意：serde_json 默认的 Map 是 BTreeMap，**键是按字典序来的**，不是原顺序
    // （要保留顺序得开 preserve_order，那会给整个工作区加一个 indexmap 依赖）。
    // 所以列顺序是字母序——确定、可预期，但不是"你写 JSON 时的顺序"。
    let mut keys: Vec<String> = Vec::new();
    for it in items {
        if let Some(obj) = it.as_object() {
            for k in obj.keys() {
                if !keys.iter().any(|x| x == k) {
                    keys.push(k.clone());
                }
            }
        }
    }
    let mut rows: Vec<Vec<Json>> = Vec::with_capacity(items.len() + 1);
    rows.push(keys.iter().map(|k| Json::String(k.clone())).collect());
    for it in items {
        let obj = it.as_object();
        rows.push(
            keys.iter()
                .map(|k| obj.and_then(|o| o.get(k)).map(coerce).unwrap_or(Json::Null))
                .collect(),
        );
    }
    rows
}

/// Markdown 表 → 行。`|---|:--:|` 这种分隔行直接丢掉。
fn parse_markdown(text: &str) -> Vec<Vec<Json>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let inner = line.trim_matches('|');
        if inner
            .chars()
            .all(|c| matches!(c, '-' | ':' | '|' | ' '))
        {
            continue;
        }
        let cells = inner
            .split('|')
            .map(|c| coerce(&Json::String(c.trim().to_string())))
            .collect();
        out.push(cells);
    }
    out
}

/// CSV / TSV → 行。支持双引号包裹与 `""` 转义（RFC 4180）。
pub fn parse_delimited(text: &str, delim: char) -> Vec<Vec<Json>> {
    let mut rows = Vec::new();
    let mut row: Vec<Json> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                cell.push(c);
            }
            continue;
        }
        match c {
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            c if c == delim => {
                row.push(coerce(&Json::String(std::mem::take(&mut cell))));
            }
            '\r' => {}
            '\n' => {
                row.push(coerce(&Json::String(std::mem::take(&mut cell))));
                rows.push(std::mem::take(&mut row));
            }
            _ => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(coerce(&Json::String(cell)));
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !matches!(c, Json::Null)));
    rows
}

/// 单元格归一：能当数字的就当数字，前导零/千分位/科学计数法一律留文本。
fn coerce(v: &Json) -> Json {
    let Json::String(s) = v else {
        return v.clone();
    };
    let t = s.trim();
    if t.is_empty() {
        return Json::Null;
    }
    let looks_numeric = t
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
        && t.chars().any(|c| c.is_ascii_digit());
    if !looks_numeric {
        return Json::String(t.to_string());
    }
    // `007` / `+1` / `1e5` 都别动：前导零是编号，`+` 和指数是用户原样想要的
    if t.starts_with('0') && t.len() > 1 && !t.starts_with("0.") {
        return Json::String(t.to_string());
    }
    if t.starts_with('+') || t.contains(['e', 'E']) {
        return Json::String(t.to_string());
    }
    if let Ok(i) = t.parse::<i64>() {
        return json!(i);
    }
    if let Ok(f) = t.parse::<f64>() {
        if f.is_finite() {
            return json!(f);
        }
    }
    Json::String(t.to_string())
}

/// 单元格 → 文本（写 CSV、拼 Markdown 用）。
pub fn cell_text(v: &Json) -> String {
    match v {
        Json::Null => String::new(),
        Json::String(s) => s.clone(),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                // 浮点尾巴上的 .0 没必要显示（金额 100.0 → 100）
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{}", f as i64)
                } else {
                    format!("{f}")
                }
            }
        }
        other => other.to_string(),
    }
}

/// Markdown 表。给 AI 节点读，也给人在节点面板里扫一眼。
pub fn to_markdown(rows: &[Vec<Json>]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..width {
            let cell = row.get(c).map(cell_text).unwrap_or_default();
            out.push(' ');
            out.push_str(&cell.replace('|', "\\|").replace('\n', " "));
            out.push_str(" |");
        }
        out.push('\n');
        if i == 0 {
            out.push('|');
            for _ in 0..width {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out
}

/// 估算列宽（字符数），CJK 按 2 个宽度算。写 xlsx 时用。
pub fn column_widths(rows: &[Vec<Json>]) -> Vec<f64> {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = vec![0.0f64; width];
    for row in rows {
        for (c, cell) in row.iter().enumerate() {
            let w = display_width(&cell_text(cell)) as f64;
            if w > out[c] {
                out[c] = w;
            }
        }
    }
    out
}

fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let cp = c as u32;
            let wide = matches!(cp,
                0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 |
                0xF900..=0xFAFF | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 |
                0x20000..=0x3FFFD);
            if wide {
                2
            } else {
                1
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coerce_keeps_leading_zero() {
        assert_eq!(coerce(&json!("007")), json!("007"));
        assert_eq!(coerce(&json!("0.5")), json!(0.5));
        assert_eq!(coerce(&json!("100")), json!(100));
        assert_eq!(coerce(&json!("  ")), Json::Null);
    }

    #[test]
    fn parse_markdown_table() {
        let rows = parse_rows(&json!("| 姓名 | 金额 |\n| --- | --- |\n| 张三 | 100 |")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], json!("姓名"));
        assert_eq!(rows[1][1], json!(100));
    }

    #[test]
    fn parse_csv_with_quotes() {
        let rows = parse_rows(&json!("a,b\n\"x,y\",2\n")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][0], json!("x,y"));
        assert_eq!(rows[1][1], json!(2));
    }

    #[test]
    fn objects_become_header_plus_rows() {
        let rows = parse_rows(&json!([{"b": 1, "a": 2}, {"a": 3}])).unwrap();
        // 键按字典序，所以是 a、b
        assert_eq!(rows[0], vec![json!("a"), json!("b")]);
        assert_eq!(rows[1], vec![json!(2), json!(1)]);
        assert_eq!(rows[2], vec![json!(3), Json::Null]);
    }
}
