//! Word（.docx）工具集。
//!
//! 只有 `docx-rs` 一个依赖：它既能解析也能生成，所以"读一份、改两处、存回去"
//! 这条链路不需要 Office、不需要 XML 手撕。
//!
//! 能力边界写在工具描述里，不藏着：
//! - `word_replace` 是**按 run 替换**。Word 会把一句话切成好几个 run
//!   （改过字体、拼写检查、修订记录都会切），跨 run 的短语匹配不上。
//!   这是 OOXML 的结构限制，不是实现偷懒。
//! - `word_write` 生成的是新文档，不支持套用已有模板的页眉页脚。

use std::path::Path;

use docx_rs::{
    Docx, DocumentChild, Paragraph, ParagraphChild, Run, RunChild, Style, StyleType, Table,
    TableCell, TableChild, TableRow, TableRowChild,
};
use serde_json::{json, Value as Json};

use crate::mcp::{Outcome, ToolSpec};
use crate::util::{arg_bool, arg_opt, arg_path, arg_str, ensure_parent, pretty_path, to_markdown};

pub fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "word_info",
            description: "看一份 .docx 的结构：多少段落、多少表格、多少标题、大概多少字。",
            schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": ".docx 路径，支持 ~ 开头" } },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: info,
        },
        ToolSpec {
            name: "word_read",
            description: "把 .docx 读成 Markdown（标题、列表、表格都还原）。交给 AI 节点读合同、读报告时用这个。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": ".docx 路径" },
                    "max_chars": { "type": "integer", "description": "最多返回多少字符，默认 40000" }
                },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: read,
        },
        ToolSpec {
            name: "word_write",
            description: "用 Markdown 生成一份新的 .docx：支持 # 标题、- 列表、**加粗**、| 表格 |。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "输出路径，.docx" },
                    "markdown": { "type": "string", "description": "文档内容（Markdown）" },
                    "title": { "type": "string", "description": "可选：首行大标题" }
                },
                "required": ["path", "markdown"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: write,
        },
        ToolSpec {
            name: "word_replace",
            description: "把 .docx 里的文字替换掉（填模板、换客户名）。按 run 匹配，跨格式断开的短语可能匹配不到；out 留空则原地改。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "源 .docx" },
                    "find": { "type": "string", "description": "要替换的文字" },
                    "replace": { "type": "string", "description": "替换成什么，留空等于删除" },
                    "out": { "type": "string", "description": "另存路径；留空直接改源文件" },
                    "all": { "type": "boolean", "description": "是否替换全部，默认 true" }
                },
                "required": ["path", "find"]
            }),
            read_only: false,
            destructive: true,
            idempotent: false,
            run: replace,
        },
    ]
}

// ================================================================ 读

fn load(path: &Path) -> Result<Docx, String> {
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(path)));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("读 {} 失败：{e}", pretty_path(path)))?;
    docx_rs::read_docx(&bytes).map_err(|e| format!("{} 不是合法的 .docx：{e:?}", pretty_path(path)))
}

fn info(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let doc = load(&path)?;

    let mut paragraphs = 0usize;
    let mut tables = 0usize;
    let mut headings = 0usize;
    let mut chars = 0usize;
    for child in &doc.document.children {
        match child {
            DocumentChild::Paragraph(p) => {
                paragraphs += 1;
                if heading_level(p).is_some() {
                    headings += 1;
                }
                chars += paragraph_text(p).chars().count();
            }
            DocumentChild::Table(t) => {
                tables += 1;
                for row in &t.rows {
                    let TableChild::TableRow(r) = row;
                    for cell in &r.cells {
                        let TableRowChild::TableCell(c) = cell;
                        for content in &c.children {
                            if let docx_rs::TableCellContent::Paragraph(p) = content {
                                chars += paragraph_text(p).chars().count();
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let name = pretty_path(&path);
    Ok(Outcome::new(
        format!("{name}：{paragraphs} 段（{headings} 个标题）、{tables} 张表、约 {chars} 字"),
        json!({
            "path": name, "paragraphs": paragraphs, "headings": headings,
            "tables": tables, "chars": chars,
        }),
    ))
}

fn read(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let max_chars = a
        .get("max_chars")
        .and_then(Json::as_i64)
        .unwrap_or(40_000)
        .clamp(500, 2_000_000) as usize;
    let doc = load(&path)?;

    let mut md = String::new();
    for child in &doc.document.children {
        match child {
            DocumentChild::Paragraph(p) => {
                let text = paragraph_text(p);
                if text.trim().is_empty() {
                    md.push('\n');
                    continue;
                }
                match heading_level(p) {
                    Some(level) => {
                        md.push_str(&"#".repeat(level.min(6)));
                        md.push(' ');
                        md.push_str(text.trim());
                    }
                    None => {
                        let trimmed = text.trim_start();
                        if trimmed.starts_with('•') || trimmed.starts_with("- ") {
                            md.push_str(trimmed);
                        } else {
                            md.push_str(&text);
                        }
                    }
                }
                md.push('\n');
            }
            DocumentChild::Table(t) => {
                let mut rows: Vec<Vec<Json>> = Vec::new();
                for row in &t.rows {
                    let TableChild::TableRow(r) = row;
                    let mut cells = Vec::new();
                    for cell in &r.cells {
                        let TableRowChild::TableCell(c) = cell;
                        let text = c
                            .children
                            .iter()
                            .filter_map(|x| match x {
                                docx_rs::TableCellContent::Paragraph(p) => Some(paragraph_text(p)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        cells.push(Json::String(text.trim().to_string()));
                    }
                    rows.push(cells);
                }
                md.push('\n');
                md.push_str(&to_markdown(&rows));
                md.push('\n');
            }
            _ => {}
        }
    }

    let full_len = md.chars().count();
    let truncated = full_len > max_chars;
    if truncated {
        md = md.chars().take(max_chars).collect();
        md.push_str("\n\n…（内容过长，已截断）");
    }

    let name = pretty_path(&path);
    Ok(Outcome::new(
        format!("{name}：{full_len} 字{}", if truncated { "（已截断）" } else { "" })
            + "\n\n"
            + &md,
        json!({
            "path": name, "markdown": md, "chars": full_len, "truncated": truncated,
        }),
    ))
}

fn paragraph_text(p: &Paragraph) -> String {
    let mut out = String::new();
    for child in &p.children {
        match child {
            ParagraphChild::Run(run) => {
                for rc in &run.children {
                    match rc {
                        RunChild::Text(t) => out.push_str(&t.text),
                        RunChild::Tab(_) => out.push('\t'),
                        RunChild::Break(_) | RunChild::CarriageReturn(_) => out.push('\n'),
                        RunChild::InstrTextString(s) => out.push_str(s),
                        _ => {}
                    }
                }
            }
            ParagraphChild::Hyperlink(h) => {
                for rc in &h.children {
                    if let ParagraphChild::Run(run) = rc {
                        for c in &run.children {
                            if let RunChild::Text(t) = c {
                                out.push_str(&t.text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// `Heading1` / `heading 1` / `1` 都算标题。中文 Word 导出的样式名常是 `1`、`2`。
fn heading_level(p: &Paragraph) -> Option<usize> {
    let style = p.property.style.as_ref()?;
    let val = style.val.trim();
    if val.is_empty() {
        return None;
    }
    let lower = val.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("heading") {
        let n = rest.trim().parse::<usize>().ok()?;
        return Some(n.clamp(1, 6));
    }
    if lower.starts_with("title") {
        return Some(1);
    }
    // 中文版 Word 的「标题 1」在文件里就存成 "1"
    if let Ok(n) = val.parse::<usize>() {
        if (1..=9).contains(&n) {
            return Some(n.min(6));
        }
    }
    None
}

// ================================================================ 写

fn write(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let markdown = arg_str(a, "markdown")?;
    ensure_parent(&path)?;

    let mut doc = Docx::new();
    // docx-rs 不自带内置样式表，Heading1..3 得自己声明。
    // 只给 run 加粗是不够的：Word 的导航窗格和自动目录认的是**段落样式**，
    // 光加粗的段落在大纲里是平的一层，用户翻长文档会很难受。
    for (level, size) in [(1usize, 36usize), (2, 32), (3, 28)] {
        doc = doc.add_style(
            Style::new(format!("Heading{level}"), StyleType::Paragraph)
                .name(format!("heading {level}"))
                .bold()
                .size(size)
                .outline_lvl(level),
        );
    }

    if let Some(title) = arg_opt(a, "title") {
        doc = doc.add_paragraph(
            Paragraph::new()
                .style("Heading1")
                .add_run(Run::new().add_text(title).bold().size(36)),
        );
    }

    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;
    let mut paragraphs = 0usize;
    let mut tables = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // 表格块：连续以 | 开头的行算一张表
        if trimmed.starts_with('|') {
            let mut block: Vec<&str> = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                block.push(lines[i].trim());
                i += 1;
            }
            if let Some(t) = build_table(&block) {
                doc = doc.add_table(t);
                tables += 1;
            }
            continue;
        }
        i += 1;

        if trimmed.is_empty() {
            continue;
        }
        if let Some((level, text)) = split_heading(trimmed) {
            let size = match level {
                1 => 36,
                2 => 32,
                3 => 28,
                _ => 24,
            };
            // 样式给大纲层级，直接格式给字号：两边都要，缺一个都不像"标题"
            let style = format!("Heading{}", level.min(3));
            doc = doc.add_paragraph(
                Paragraph::new()
                    .style(&style)
                    .add_run(Run::new().add_text(text).bold().size(size)),
            );
            paragraphs += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_text("• ")).add_run(rich(rest)));
            paragraphs += 1;
            continue;
        }
        doc = doc.add_paragraph(Paragraph::new().add_run(rich(trimmed)));
        paragraphs += 1;
    }

    let buf = pack(doc)?;
    std::fs::write(&path, &buf).map_err(|e| format!("写 {} 失败：{e}", pretty_path(&path)))?;

    let name = pretty_path(&path);
    Ok(Outcome::new(
        format!("已生成 {name}：{paragraphs} 段、{tables} 张表"),
        json!({
            "path": name, "paragraphs": paragraphs, "tables": tables,
            "bytes": buf.len(), "ok": true,
        }),
    ))
}

/// 打包成 .docx 字节。`pack` 要 `Write + Seek`，所以先写进 `Cursor` 再取出来。
fn pack(doc: Docx) -> Result<Vec<u8>, String> {
    let mut cur = std::io::Cursor::new(Vec::new());
    doc.build()
        .pack(&mut cur)
        .map_err(|e| format!("生成 .docx 失败：{e}"))?;
    Ok(cur.into_inner())
}

fn split_heading(line: &str) -> Option<(usize, String)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line[hashes..].trim_start();
    if rest.is_empty() {
        return None;
    }
    Some((hashes, rest.to_string()))
}

/// 行内 `**加粗**` → 多个 run。不做斜体/链接，Word 里再手工调更省事。
fn rich(text: &str) -> Run {
    let mut run = Run::new();
    let mut bold = false;
    for (i, piece) in text.split("**").enumerate() {
        if i > 0 {
            bold = !bold;
        }
        if piece.is_empty() {
            continue;
        }
        run = if bold {
            run.add_text(piece).bold()
        } else {
            run.add_text(piece)
        };
    }
    run
}

fn build_table(block: &[&str]) -> Option<Table> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in block {
        let inner = line.trim_matches('|');
        if inner.chars().all(|c| matches!(c, '-' | ':' | '|' | ' ')) {
            continue;
        }
        rows.push(inner.split('|').map(|c| c.trim().to_string()).collect());
    }
    if rows.is_empty() {
        return None;
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let table_rows: Vec<TableRow> = rows
        .iter()
        .map(|row| {
            let cells: Vec<TableCell> = (0..cols)
                .map(|c| {
                    let text = row.get(c).cloned().unwrap_or_default();
                    TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text(text)))
                })
                .collect();
            TableRow::new(cells)
        })
        .collect();
    Some(Table::new(table_rows))
}

// ================================================================ 替换

fn replace(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let find = arg_str(a, "find")?;
    let with = arg_opt(a, "replace").unwrap_or_default();
    let all = arg_bool(a, "all", true);
    let out = arg_opt(a, "out").map(|s| crate::util::expand(&s));

    let mut doc = load(&path)?;
    let mut hits = 0usize;
    walk_replace(&mut doc.document.children, &find, &with, all, &mut hits);

    if hits == 0 {
        return Err(format!(
            "没找到「{find}」。Word 常把一句话切成多段文字，跨段落的短语替换不了"
        ));
    }

    let target = out.clone().unwrap_or_else(|| path.clone());
    ensure_parent(&target)?;
    let buf = pack(doc)?;
    std::fs::write(&target, &buf).map_err(|e| format!("写 {} 失败：{e}", pretty_path(&target)))?;

    let name = pretty_path(&target);
    Ok(Outcome::new(
        format!("{name}：替换 {hits} 处「{find}」"),
        json!({ "path": name, "replaced": hits, "ok": true }),
    ))
}

fn walk_replace(
    children: &mut [DocumentChild],
    find: &str,
    with: &str,
    all: bool,
    hits: &mut usize,
) {
    for child in children.iter_mut() {
        match child {
            DocumentChild::Paragraph(p) => {
                for pc in p.children.iter_mut() {
                    replace_in_paragraph_child(pc, find, with, all, hits);
                }
            }
            DocumentChild::Table(t) => {
                for row in t.rows.iter_mut() {
                    let TableChild::TableRow(r) = row;
                    for cell in r.cells.iter_mut() {
                        let TableRowChild::TableCell(c) = cell;
                        for content in c.children.iter_mut() {
                            if let docx_rs::TableCellContent::Paragraph(p) = content {
                                for pc in p.children.iter_mut() {
                                    replace_in_paragraph_child(pc, find, with, all, hits);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn replace_in_paragraph_child(
    child: &mut ParagraphChild,
    find: &str,
    with: &str,
    all: bool,
    hits: &mut usize,
) {
    let ParagraphChild::Run(run) = child else {
        return;
    };
    for rc in run.children.iter_mut() {
        let RunChild::Text(t) = rc else {
            continue;
        };
        if !t.text.contains(find) {
            continue;
        }
        if all {
            *hits += t.text.matches(find).count();
            t.text = t.text.replace(find, with);
        } else {
            *hits += 1;
            t.text = t.text.replacen(find, with, 1);
        }
    }
}
