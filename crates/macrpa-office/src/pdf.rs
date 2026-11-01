//! PDF 工具集。
//!
//! 三个库各管一段，不重叠：
//! - `lopdf`：结构层面的事——页数、页面尺寸、删页、拼合。它只认 PDF 对象，
//!   不懂"文字"，所以不负责提取。
//! - `pdf-extract`：把内容流里的字形按 ToUnicode 映射回文字，处理字体编码/CMap。
//!   扫描件（整页是图）它也没办法——那种得先 OCR。
//! - `printpdf`：从零生成 PDF。中文靠嵌入系统里的 `Arial Unicode.ttf`
//!   （macOS 自带，覆盖 CJK），不然 Helvetica 只能画拉丁字母。

use std::io::BufWriter;
use std::path::{Path, PathBuf};

use lopdf::{dictionary, Document, Object, ObjectId};
use printpdf::Mm;
use serde_json::{json, Value as Json};

use crate::mcp::{Outcome, ToolSpec};
use crate::util::{arg_i64, arg_opt, arg_path, arg_str, ensure_parent, pretty_path};

pub fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "pdf_info",
            description: "看一份 PDF 有几页、页面多大、有没有加密、标题作者是谁。",
            schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "PDF 路径，支持 ~ 开头" } },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: info,
        },
        ToolSpec {
            name: "pdf_extract",
            description: "提取 PDF 里的文字（按页返回）。扫描件没有文字层，会返回空——那种要先 OCR。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "PDF 路径" },
                    "pages": { "type": "string", "description": "页码范围，如 1-3,5；留空等于全部" },
                    "max_chars": { "type": "integer", "description": "最多返回多少字符，默认 40000" }
                },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: extract,
        },
        ToolSpec {
            name: "pdf_merge",
            description: "把多份 PDF 按顺序拼成一份。",
            schema: json!({
                "type": "object",
                "properties": {
                    "inputs": { "type": "array", "items": { "type": "string" }, "description": "要拼的 PDF，按顺序" },
                    "output": { "type": "string", "description": "输出路径" }
                },
                "required": ["inputs", "output"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: merge,
        },
        ToolSpec {
            name: "pdf_split",
            description: "从一份 PDF 里挑出几页另存。pages 写 1-3,5 这种，留空 = 全部页；each 为 true 时每页各存一个文件。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "源 PDF" },
                    "pages": { "type": "string", "description": "要保留的页，如 1-3,5；留空 = 全部页" },
                    "output": { "type": "string", "description": "输出路径；each 为 true 时当成目录" },
                    "each": { "type": "boolean", "description": "每页单独一个文件，默认 false" }
                },
                "required": ["path", "output"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: split,
        },
        ToolSpec {
            name: "pdf_create",
            description: "用 Markdown 生成 PDF：支持 # 标题、- 列表、段落自动折行。中文靠嵌入系统字体，不需要装 LaTeX。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "输出路径，.pdf" },
                    "markdown": { "type": "string", "description": "正文内容" },
                    "title": { "type": "string", "description": "可选：首页大标题" },
                    "font": { "type": "string", "description": "可选：字体文件路径（.ttf），留空自动找系统里的中文字体" },
                    "font_size": { "type": "number", "description": "正文字号（pt），默认 11" }
                },
                "required": ["path", "markdown"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: create,
        },
    ]
}

// ================================================================ 读

fn load(path: &Path) -> Result<Document, String> {
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(path)));
    }
    Document::load(path).map_err(|e| {
        format!(
            "打不开 {}：{e}（有密码保护的 PDF 需要先解密）",
            pretty_path(path)
        )
    })
}

fn info(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let doc = load(&path)?;
    let pages = doc.get_pages();
    let count = pages.len();

    let (width, height) = pages
        .values()
        .next()
        .and_then(|id| page_size(&doc, *id))
        .unwrap_or((0.0, 0.0));

    let meta = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .and_then(|id| doc.get_dictionary(id).ok());
    let field = |k: &[u8]| -> Option<String> {
        meta.and_then(|d| d.get(k).ok())
            .and_then(|o| o.as_str().ok())
            .map(|s| String::from_utf8_lossy(s).trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let name = pretty_path(&path);
    let size_kb = bytes as f64 / 1024.0;
    Ok(Outcome::new(
        format!(
            "{name}：{count} 页，首面 {:.0}×{:.0} pt，{size_kb:.0} KB{}",
            width,
            height,
            if doc.is_encrypted() { "，已加密" } else { "" }
        ),
        json!({
            "path": name, "pages": count,
            "page_width_pt": width, "page_height_pt": height,
            "encrypted": doc.is_encrypted(), "bytes": bytes,
            "title": field(b"Title"), "author": field(b"Author"),
            "producer": field(b"Producer"),
        }),
    ))
}

fn page_size(doc: &Document, page_id: ObjectId) -> Option<(f64, f64)> {
    let dict = doc.get_dictionary(page_id).ok()?;
    let mb = dict.get(b"MediaBox").ok()?;
    let mb = match mb {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    let arr = mb.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let num = |o: &Object| -> f64 {
        let o = match o {
            Object::Reference(id) => doc.get_object(*id).unwrap_or(o),
            other => other,
        };
        o.as_float().map(|f| f as f64).unwrap_or(0.0)
    };
    let (x0, y0, x1, y1) = (num(&arr[0]), num(&arr[1]), num(&arr[2]), num(&arr[3]));
    Some(((x1 - x0).abs(), (y1 - y0).abs()))
}

fn extract(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let max_chars = arg_i64(a, "max_chars").unwrap_or(40_000).clamp(500, 2_000_000) as usize;
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(&path)));
    }

    let pages: Vec<String> = pdf_extract::extract_text_by_pages(&path)
        .map_err(|e| format!("提取 {} 的文字失败：{e}", pretty_path(&path)))?;

    let total = pages.len();
    let keep = match arg_opt(a, "pages") {
        Some(spec) => parse_pages(&spec, total)?,
        None => (1..=total).collect(),
    };

    let mut out = String::new();
    let mut blocks: Vec<Json> = Vec::new();
    let mut chars = 0usize;
    let mut empty_pages = 0usize;
    let mut truncated = false;

    for n in keep {
        let text = pages.get(n - 1).cloned().unwrap_or_default();
        let text = text.trim();
        if text.is_empty() {
            empty_pages += 1;
            continue;
        }
        if chars + text.chars().count() > max_chars {
            truncated = true;
            break;
        }
        chars += text.chars().count();
        out.push_str(&format!("--- 第 {n} 页 ---\n{text}\n\n"));
        blocks.push(json!({ "page": n, "text": text }));
    }

    let name = pretty_path(&path);
    let mut summary = format!("{name}：{total} 页，取到 {} 页有文字的内容，共 {chars} 字", blocks.len());
    if empty_pages > 0 {
        summary.push_str(&format!("（{empty_pages} 页没有文字层，可能是扫描件）"));
    }
    if truncated {
        summary.push_str("（已达字符上限，后面没读）");
    }
    if blocks.is_empty() {
        return Err(format!(
            "{name} 里没提取到任何文字。扫描件/图片版 PDF 需要先用 OCR 节点识别"
        ));
    }

    Ok(Outcome::new(
        format!("{summary}\n\n{out}"),
        json!({
            "path": name, "total_pages": total, "pages": blocks,
            "text": out, "chars": chars, "empty_pages": empty_pages, "truncated": truncated,
        }),
    ))
}

/// `1-3,5` → `[1,2,3,5]`，越界的直接丢掉（不报错：用户写 1-99 是常态）。
fn parse_pages(spec: &str, total: usize) -> Result<Vec<usize>, String> {
    let mut out: Vec<usize> = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (from, to) = match part.split_once('-') {
            Some((a, b)) => (
                a.trim().parse::<usize>().map_err(|_| format!("页码范围看不懂：{part}"))?,
                b.trim().parse::<usize>().map_err(|_| format!("页码范围看不懂：{part}"))?,
            ),
            None => {
                let n = part
                    .parse::<usize>()
                    .map_err(|_| format!("页码范围看不懂：{part}"))?;
                (n, n)
            }
        };
        for n in from.min(to)..=from.max(to) {
            if n >= 1 && n <= total && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    if out.is_empty() {
        return Err(format!("按「{spec}」没选出任何页（共 {total} 页）"));
    }
    out.sort_unstable();
    Ok(out)
}

// ================================================================ 拼合 / 拆页

fn merge(a: &Json) -> Result<Outcome, String> {
    let inputs: Vec<PathBuf> = a
        .get("inputs")
        .and_then(Json::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(|s| crate::util::expand(s))
                .collect()
        })
        .unwrap_or_default();
    if inputs.len() < 2 {
        return Err("至少要给两份 PDF".into());
    }
    let output = arg_path(a, "output")?;
    ensure_parent(&output)?;

    let mut out = Document::new();
    let mut next_id: u32 = 1;
    let mut page_refs: Vec<Object> = Vec::new();
    let mut per_file: Vec<Json> = Vec::new();

    for p in &inputs {
        let mut d = load(p)?;
        if d.is_encrypted() {
            return Err(format!("{} 有密码保护，先解密再拼", pretty_path(p)));
        }
        let pages = d.get_pages();
        let count = pages.len();
        d.renumber_objects_with(next_id);
        next_id = d.max_id + 1;

        // renumber 之后页对象 id 变了，得重新取一次
        let pages = d.get_pages();
        for id in pages.values() {
            page_refs.push(Object::Reference(*id));
        }
        for (id, obj) in std::mem::take(&mut d.objects) {
            out.objects.insert(id, obj);
        }
        per_file.push(json!({ "path": pretty_path(p), "pages": count }));
    }

    let total = page_refs.len();
    let pages_id = next_object(&mut out, &mut next_id);
    out.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => Object::Array(page_refs.clone()),
            "Count" => total as i64,
        }),
    );
    // 每页的 Parent 改成新的 Pages 节点，旧的页树留在 objects 里没人引用，不影响打开
    for r in &page_refs {
        if let Ok(id) = r.as_reference() {
            if let Ok(dict) = out.get_dictionary_mut(id) {
                dict.set("Parent", Object::Reference(pages_id));
            }
        }
    }
    let catalog_id = next_object(&mut out, &mut next_id);
    out.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! { "Type" => "Catalog", "Pages" => pages_id }),
    );
    out.trailer.set("Root", Object::Reference(catalog_id));
    out.save(&output)
        .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&output)))?;

    let name = pretty_path(&output);
    Ok(Outcome::new(
        format!("已拼合 {total} 页 → {name}"),
        json!({ "path": name, "pages": total, "inputs": per_file, "ok": true }),
    ))
}

fn next_object(doc: &mut Document, next_id: &mut u32) -> ObjectId {
    let id = (*next_id, 0u16);
    *next_id += 1;
    let _ = doc;
    id
}

fn split(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let output = arg_path(a, "output")?;
    let each = crate::util::arg_bool(a, "each", false);
    let doc = load(&path)?;
    let total = doc.get_pages().len();
    // pages 留空 = 全部页。「每页拆一个文件」是最常见的用法，逼用户先数页数没道理。
    let spec = crate::util::arg_opt(a, "pages")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("1-{total}"));
    let keep = parse_pages(&spec, total)?;

    if each {
        std::fs::create_dir_all(&output)
            .map_err(|e| format!("建目录失败 {}：{e}", pretty_path(&output)))?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("page")
            .to_string();
        let mut files = Vec::new();
        for n in &keep {
            let mut d = load(&path)?;
            let drop: Vec<u32> = (1..=total as u32).filter(|x| *x != *n as u32).collect();
            d.delete_pages(&drop);
            let target = output.join(format!("{stem}-{n}.pdf"));
            d.save(&target)
                .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&target)))?;
            files.push(pretty_path(&target));
        }
        return Ok(Outcome::new(
            format!("拆出 {} 个文件到 {}", files.len(), pretty_path(&output)),
            json!({ "output_dir": pretty_path(&output), "files": files, "ok": true }),
        ));
    }

    ensure_parent(&output)?;
    let mut d = load(&path)?;
    let drop: Vec<u32> = (1..=total as u32)
        .filter(|x| !keep.contains(&(*x as usize)))
        .collect();
    d.delete_pages(&drop);
    d.save(&output)
        .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&output)))?;

    let name = pretty_path(&output);
    Ok(Outcome::new(
        format!("已从 {} 抽出 {} 页 → {name}", pretty_path(&path), keep.len()),
        json!({ "path": name, "pages": keep, "ok": true }),
    ))
}

// ================================================================ 生成

/// 能嵌进 PDF 的中文字体。`.ttc` 是字体集合，printpdf 只吃单字体，所以只列 `.ttf`。
const FONTS: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/Library/Fonts/Arial Unicode.ttf",
    "/System/Library/Fonts/Supplemental/STHeiti Light.ttf",
];

fn pick_font(explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(f) = explicit {
        let p = crate::util::expand(f);
        if !p.exists() {
            return Err(format!("指定的字体不存在：{}", pretty_path(&p)));
        }
        return Ok(p);
    }
    for f in FONTS {
        let p = PathBuf::from(f);
        if p.exists() {
            return Ok(p);
        }
    }
    Err(
        "找不到可嵌入的中文字体。macOS 上一般是 /System/Library/Fonts/Supplemental/Arial Unicode.ttf；\
         如果被清理掉了，用 font 参数指定一个 .ttf"
            .into(),
    )
}

fn create(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let text = arg_str(a, "markdown")?;
    let size = a
        .get("font_size")
        .and_then(Json::as_f64)
        .unwrap_or(11.0)
        .clamp(6.0, 48.0) as f32;
    ensure_parent(&path)?;

    let font_path = pick_font(arg_opt(a, "font").as_deref())?;
    let font_bytes = std::fs::read(&font_path)
        .map_err(|e| format!("读字体 {} 失败：{e}", pretty_path(&font_path)))?;

    const PAGE_W: f32 = 210.0;
    const PAGE_H: f32 = 297.0;
    const MARGIN: f32 = 20.0;
    let max_width_pt = (PAGE_W - MARGIN * 2.0) * 72.0 / 25.4;

    let (doc, first_page, first_layer) =
        printpdf::PdfDocument::new("MacRPA", Mm(PAGE_W), Mm(PAGE_H), "Layer 1");
    let font = doc
        // 必须子集化：Arial Unicode 有 23 MB，整份嵌进去生成的 PDF 也是 23 MB，
        // 哪怕只有一行字。子集化后只保留用到的字形，通常降到几十 KB。
        .add_external_font_with_subsetting(std::io::Cursor::new(font_bytes), true)
        .map_err(|e| format!("字体解析失败（{}）：{e}", pretty_path(&font_path)))?;

    let mut page = first_page;
    let mut layer = first_layer;
    let mut y = PAGE_H - MARGIN;
    let mut lines_written = 0usize;

    macro_rules! emit {
        ($line:expr, $size:expr) => {{
            let lh = $size * 1.6 * 25.4 / 72.0;
            if y - lh < MARGIN {
                let (p, l) = doc.add_page(Mm(PAGE_W), Mm(PAGE_H), "Layer 1");
                page = p;
                layer = l;
                y = PAGE_H - MARGIN;
            }
            doc.get_page(page).get_layer(layer).use_text(
                $line,
                $size,
                Mm(MARGIN),
                Mm(y),
                &font,
            );
            y -= lh;
            lines_written += 1;
        }};
    }

    if let Some(title) = arg_opt(a, "title") {
        for line in wrap(&title, max_width_pt, size * 2.0) {
            emit!(line, size * 2.0);
        }
        y -= size * 0.8;
    }

    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            y -= size * 0.8 * 25.4 / 72.0;
            continue;
        }
        let (body, fs) = if let Some(rest) = trimmed.strip_prefix("### ") {
            (rest.to_string(), size * 1.15)
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            (rest.to_string(), size * 1.35)
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            (rest.to_string(), size * 1.7)
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            (format!("· {rest}"), size)
        } else {
            (trimmed.to_string(), size)
        };
        for line in wrap(&body, max_width_pt, fs) {
            emit!(line, fs);
        }
    }

    let file = std::fs::File::create(&path).map_err(|e| format!("建 {} 失败：{e}", pretty_path(&path)))?;
    doc.save(&mut BufWriter::new(file))
        .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&path)))?;

    let name = pretty_path(&path);
    Ok(Outcome::new(
        format!("已生成 {name}（{lines_written} 行，字体 {}）", pretty_path(&font_path)),
        json!({
            "path": name, "lines": lines_written,
            "font": pretty_path(&font_path), "ok": true,
        }),
    ))
}

/// 按估算宽度折行。CJK 一个字算 1 个字号宽，ASCII 算 0.5——够用，
/// 不做字距微调（真要精确排版该用 HTML→PDF，不是这里）。
fn wrap(text: &str, max_width_pt: f32, size: f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut width = 0.0f32;
    for ch in text.chars() {
        let w = if (ch as u32) < 0x2E80 { size * 0.52 } else { size };
        if width + w > max_width_pt && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            width = 0.0;
        }
        cur.push(ch);
        width += w;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}
