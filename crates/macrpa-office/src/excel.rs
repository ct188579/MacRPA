//! Excel / CSV 工具集。
//!
//! 三条写入路径，各有各的道理，别互相替代：
//! - **新建**（`excel_write`）：`rust_xlsxwriter`，快、干净，代价是**整本重写**
//!   ——公式、图表、条件格式、其他 sheet 全丢。
//! - **追加**（`excel_append`）：`umya-spreadsheet`，原文件读进来只改单元格，
//!   格式/公式/图表都留着。代价是慢（整个 xlsx 进内存）。
//! - **改指定单元格**（`excel_set_cells`）：同样走 umya，最小改动面。
//!
//! 读取统一走 `calamine`：大文件（几十万行）也能在秒级拿下来，
//! 而 umya 读同一个文件要好几秒。

use std::path::Path;

use calamine::{open_workbook_auto, Data, Reader};
use serde_json::{json, Map, Value as Json};

use crate::mcp::{Outcome, ToolSpec};
use crate::util::{
    arg_bool, arg_i64, arg_opt, arg_path, cell_text, column_widths, ensure_parent,
    parse_rows, pretty_path, to_markdown,
};

pub fn tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "excel_info",
            description: "看一个 .xlsx / .xls / .csv 里有哪些工作表、各自多少行多少列。改表之前先用它确认结构。",
            schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "工作簿路径，支持 ~ 开头" } },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: info,
        },
        ToolSpec {
            name: "excel_read",
            description: "读工作表内容：rows 是二维数组（含表头行），records 是 {列名:值} 对象数组（遍历节点用这个）。默认只读第一张表、最多 2000 行。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "工作簿路径，支持 ~ 开头" },
                    "sheet": { "type": "string", "description": "工作表名，留空取第一张" },
                    "max_rows": { "type": "integer", "description": "最多读多少行，默认 2000" }
                },
                "required": ["path"]
            }),
            read_only: true,
            destructive: false,
            idempotent: true,
            run: read,
        },
        ToolSpec {
            name: "excel_write",
            description: "把表格写成新的工作簿（整本覆盖）。写 .csv 结尾的路径就出 CSV。已有文件里的公式和格式会丢，要保留格式用 excel_append。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标路径，.xlsx 或 .csv" },
                    "sheet": { "type": "string", "description": "工作表名，默认 Sheet1" },
                    "rows": { "description": "二维数组 / 对象数组 / Markdown 表 / CSV 文本，都行" },
                    "bold_header": { "type": "boolean", "description": "首行加粗，默认 true" },
                    "autofit": { "type": "boolean", "description": "按内容估列宽，默认 true" }
                },
                "required": ["path", "rows"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: write,
        },
        ToolSpec {
            name: "excel_append",
            description: "往已有工作簿末尾追加行，保留原文件的格式、公式和其他工作表。文件不存在就新建。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标工作簿，.xlsx 或 .csv" },
                    "sheet": { "type": "string", "description": "工作表名，默认第一张" },
                    "rows": { "description": "要追加的行，形状同 excel_write" }
                },
                "required": ["path", "rows"]
            }),
            read_only: false,
            destructive: true,
            idempotent: false,
            run: append,
        },
        ToolSpec {
            name: "excel_set_cells",
            description: "改工作簿里指定的几个单元格，别的一律不动（格式、公式、图表都保留）。适合填模板。",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "目标工作簿，必须是 .xlsx" },
                    "sheet": { "type": "string", "description": "工作表名，默认第一张" },
                    "cells": {
                        "description": "{\"B2\": \"张三\", \"C2\": 100} 或 [{\"cell\":\"B2\",\"value\":\"张三\"}]",
                        "type": ["object", "array"]
                    }
                },
                "required": ["path", "cells"]
            }),
            read_only: false,
            destructive: true,
            idempotent: true,
            run: set_cells,
        },
    ]
}

// ================================================================ 读

fn is_text_table(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()),
        Some(ref e) if e == "csv" || e == "tsv" || e == "txt"
    )
}

fn info(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(&path)));
    }
    let name = pretty_path(&path);

    if is_text_table(&path) {
        let rows = read_text_table(&path)?;
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        return Ok(Outcome::new(
            format!("{name}：文本表，{} 行 {} 列", rows.len(), cols),
            json!({
                "path": name, "kind": "text",
                "sheets": [path.file_stem().and_then(|s| s.to_str()).unwrap_or("Sheet1")],
                "row_count": rows.len(), "column_count": cols,
            }),
        ));
    }

    let mut wb = open_workbook_auto(&path).map_err(|e| format!("打不开 {}：{e}", name))?;
    let names = wb.sheet_names().to_vec();
    let mut sheets = Vec::new();
    for s in &names {
        let dims = wb
            .worksheet_range(s)
            .ok()
            .map(|r| (r.height(), r.width()))
            .unwrap_or((0, 0));
        sheets.push(json!({ "name": s, "rows": dims.0, "columns": dims.1 }));
    }
    let summary = sheets
        .iter()
        .map(|s| {
            format!(
                "{}（{} 行 × {} 列）",
                s["name"].as_str().unwrap_or("?"),
                s["rows"].as_i64().unwrap_or(0),
                s["columns"].as_i64().unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join("，");

    Ok(Outcome::new(
        format!("{name}：{} 张表 —— {summary}", names.len()),
        json!({ "path": name, "kind": "workbook", "sheets": sheets, "sheet_count": names.len() }),
    ))
}

fn read(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(&path)));
    }
    let max_rows = arg_i64(a, "max_rows").unwrap_or(2000).clamp(1, 200_000) as usize;
    let sheet_arg = arg_opt(a, "sheet");
    let name = pretty_path(&path);

    if is_text_table(&path) {
        let all = read_text_table(&path)?;
        let total = all.len();
        let rows: Vec<Vec<Json>> = all.into_iter().take(max_rows).collect();
        let sheet = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Sheet1")
            .to_string();
        let sheets = vec![sheet.clone()];
        return Ok(pack(name, sheet, sheets, rows, total, max_rows));
    }

    let mut wb = open_workbook_auto(&path).map_err(|e| format!("打不开 {}：{e}", name))?;
    let names = wb.sheet_names().to_vec();
    if names.is_empty() {
        return Err(format!("{name} 里一张表都没有"));
    }
    let sheet = match sheet_arg {
        Some(s) => {
            if !names.iter().any(|n| n == &s) {
                return Err(format!(
                    "{name} 里没有「{s}」这张表，现有：{}",
                    names.join("、")
                ));
            }
            s
        }
        None => names[0].clone(),
    };

    let range = wb
        .worksheet_range(&sheet)
        .map_err(|e| format!("读「{sheet}」失败：{e}"))?;
    let total = range.height();
    let rows: Vec<Vec<Json>> = range
        .rows()
        .take(max_rows)
        .map(|r| r.iter().map(data_to_json).collect())
        .collect();

    Ok(pack(name, sheet, names, rows, total, max_rows))
}

fn pack(
    path: String,
    sheet: String,
    sheets: Vec<String>,
    rows: Vec<Vec<Json>>,
    total: usize,
    max_rows: usize,
) -> Outcome {
    let truncated = total > max_rows;
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut text = format!("{path} · {sheet} · {total} 行 × {cols} 列");
    if truncated {
        text.push_str(&format!("（只返回前 {max_rows} 行）"));
    }
    text.push('\n');
    text.push_str(&to_markdown(&rows));
    let records = records_of(&rows);
    Outcome::new(
        text,
        json!({
            "path": path, "sheet": sheet, "sheets": sheets,
            "rows": rows, "row_count": rows.len(), "total_rows": total,
            "column_count": cols, "truncated": truncated,
            "records": records,
        }),
    )
}

/// 首行当表头，其余行转成 `{"列名": 值}` 对象数组。
///
/// 为什么要多这一份：流程里的「遍历」节点绑定 `$row` 之后，`$row.姓名` 只有在
/// `$row` 是对象时才有意义；`rows` 是二维数组，`$row` 会是一整行数组。
/// 所以读出来同时给两种形状，谁用哪种各取所需。
fn records_of(rows: &[Vec<Json>]) -> Option<Vec<Json>> {
    let header = rows.first()?;
    if header.iter().all(Json::is_null) {
        return None;
    }
    let names: Vec<String> = header.iter().map(cell_text).collect();
    if names.iter().all(|n| n.trim().is_empty()) {
        return None;
    }
    let mut out = Vec::with_capacity(rows.len().saturating_sub(1));
    for row in &rows[1..] {
        let mut obj = Map::new();
        for (i, name) in names.iter().enumerate() {
            if name.trim().is_empty() {
                continue;
            }
            obj.insert(name.clone(), row.get(i).cloned().unwrap_or(Json::Null));
        }
        out.push(Json::Object(obj));
    }
    Some(out)
}

fn data_to_json(d: &Data) -> Json {
    match d {
        Data::Int(i) => json!(i),
        Data::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 9e15 {
                json!(*f as i64)
            } else {
                json!(f)
            }
        }
        Data::String(s) => Json::String(s.clone()),
        Data::Bool(b) => json!(b),
        Data::DateTimeIso(s) | Data::DurationIso(s) => Json::String(s.clone()),
        Data::DateTime(dt) => Json::String(dt.as_f64().to_string()),
        Data::Error(e) => Json::String(format!("#ERR:{e:?}")),
        _ => Json::Null,
    }
}

fn read_text_table(p: &Path) -> Result<Vec<Vec<Json>>, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("读 {} 失败：{e}", pretty_path(p)))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let delim = if p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("tsv"))
        .unwrap_or(false)
        || (text.contains('\t') && !text.contains(','))
    {
        '\t'
    } else {
        ','
    };
    Ok(crate::util::parse_delimited(text, delim))
}

// ================================================================ 写

fn write(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let rows = parse_rows(a.get("rows").unwrap_or(&Json::Null))?;
    if rows.is_empty() {
        return Err("rows 是空的，没东西可写".into());
    }
    ensure_parent(&path)?;
    let bold = arg_bool(a, "bold_header", true);
    let autofit = arg_bool(a, "autofit", true);

    if is_text_table(&path) {
        let delim = if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("tsv"))
            .unwrap_or(false)
        {
            '\t'
        } else {
            ','
        };
        write_text_table(&path, &rows, delim)?;
        return Ok(saved(&path, &rows, "文本表"));
    }

    let sheet = arg_opt(a, "sheet").unwrap_or_else(|| "Sheet1".to_string());
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name(&sheet).map_err(|e| e.to_string())?;

    let header = rust_xlsxwriter::Format::new().set_bold();
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let (r, c) = (r as u32, c as u16);
            if r == 0 && bold {
                match cell {
                    Json::Null => {}
                    Json::Number(n) => {
                        let _ = ws.write_number_with_format(r, c, n.as_f64().unwrap_or(0.0), &header);
                    }
                    Json::Bool(b) => {
                        let _ = ws.write_boolean_with_format(r, c, *b, &header);
                    }
                    other => {
                        let _ = ws.write_string_with_format(r, c, cell_text(other), &header);
                    }
                }
                continue;
            }
            write_cell_xlsx(ws, r, c, cell);
        }
    }

    if autofit {
        for (c, w) in column_widths(&rows).into_iter().enumerate() {
            // 上限 60：一列塞了整段文本时，别把窗口顶到屏幕外
            let _ = ws.set_column_width(c as u16, (w + 2.0).min(60.0));
        }
    }
    wb.save(&path).map_err(|e| format!("写 {} 失败：{e}", pretty_path(&path)))?;
    Ok(saved(&path, &rows, &format!("工作表「{sheet}」")))
}

fn write_cell_xlsx(ws: &mut rust_xlsxwriter::Worksheet, r: u32, c: u16, cell: &Json) {
    match cell {
        Json::Null => {}
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                let _ = ws.write_number(r, c, i as f64);
            } else if let Some(f) = n.as_f64() {
                let _ = ws.write_number(r, c, f);
            }
        }
        Json::Bool(b) => {
            let _ = ws.write_boolean(r, c, *b);
        }
        other => {
            let _ = ws.write_string(r, c, cell_text(other));
        }
    }
}

fn saved(path: &Path, rows: &[Vec<Json>], what: &str) -> Outcome {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let name = pretty_path(path);
    Outcome::new(
        format!("已写入 {name}（{what}，{} 行 × {cols} 列）", rows.len()),
        json!({
            "path": name, "rows_written": rows.len(), "columns": cols, "ok": true,
        }),
    )
}

fn write_text_table(path: &Path, rows: &[Vec<Json>], delim: char) -> Result<(), String> {
    let mut out = String::from('\u{feff}'); // BOM：Excel 打开中文 CSV 不乱码
    for row in rows {
        let line = row
            .iter()
            .map(|c| {
                let t = cell_text(c);
                if t.contains(delim) || t.contains('"') || t.contains('\n') {
                    format!("\"{}\"", t.replace('"', "\"\""))
                } else {
                    t
                }
            })
            .collect::<Vec<_>>()
            .join(&delim.to_string());
        out.push_str(&line);
        out.push('\n');
    }
    std::fs::write(path, out).map_err(|e| format!("写 {} 失败：{e}", pretty_path(path)))
}

// ================================================================ 追加 / 改单元格

fn append(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    let rows = parse_rows(a.get("rows").unwrap_or(&Json::Null))?;
    if rows.is_empty() {
        return Err("rows 是空的，没东西可追加".into());
    }
    ensure_parent(&path)?;

    if is_text_table(&path) || !path.exists() {
        // 文本表（和"文件还不存在"）没有格式可保，直接走新建那条路
        let mut all = if path.exists() {
            read_text_table(&path)?
        } else {
            Vec::new()
        };
        all.extend(rows.iter().cloned());
        if is_text_table(&path) {
            let delim = if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("tsv"))
                .unwrap_or(false)
            {
                '\t'
            } else {
                ','
            };
            write_text_table(&path, &all, delim)?;
        } else {
            return write(&json!({ "path": a["path"], "rows": all }));
        }
        return Ok(saved(&path, &all, "追加"));
    }

    // 先算出末尾行号（calamine 快），再让 umya 去写
    let sheet = arg_opt(a, "sheet");
    let mut book = umya_spreadsheet::reader::xlsx::read(&path)
        .map_err(|e| format!("打不开 {}：{e}", pretty_path(&path)))?;

    let sheet_name = resolve_sheet(&book, sheet.as_deref())?;
    let start = existing_rows(&path, &sheet_name)? as u32 + 1;

    let ws = book
        .get_sheet_by_name_mut(&sheet_name)
        .ok_or_else(|| format!("找不到工作表「{sheet_name}」"))?;
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            set_umya_cell(ws, (c + 1) as u32, start + r as u32, cell);
        }
    }

    umya_spreadsheet::writer::xlsx::write(&book, &path)
        .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&path)))?;
    Ok(saved(&path, &rows, &format!("追加到「{sheet_name}」第 {start} 行起")))
}

fn existing_rows(path: &Path, sheet: &str) -> Result<usize, String> {
    let mut wb = open_workbook_auto(path).map_err(|e| format!("打不开 {}：{e}", pretty_path(path)))?;
    let range = wb
        .worksheet_range(sheet)
        .map_err(|e| format!("读「{sheet}」失败：{e}"))?;
    Ok(range.height())
}

fn resolve_sheet(
    book: &umya_spreadsheet::Spreadsheet,
    want: Option<&str>,
) -> Result<String, String> {
    let names: Vec<String> = (0..book.get_sheet_count())
        .filter_map(|i| book.get_sheet(&i).map(|s| s.get_name().to_string()))
        .collect();
    match want {
        Some(w) => {
            if names.iter().any(|n| n == w) {
                Ok(w.to_string())
            } else {
                Err(format!("找不到工作表「{w}」，现有：{}", names.join("、")))
            }
        }
        None => names
            .first()
            .cloned()
            .ok_or_else(|| "工作簿里一张表都没有".to_string()),
    }
}

fn set_umya_cell(ws: &mut umya_spreadsheet::Worksheet, col: u32, row: u32, cell: &Json) {
    let target = ws.get_cell_mut((col, row));
    match cell {
        Json::Null => {}
        Json::Number(n) => {
            target.set_value_number(n.as_f64().unwrap_or(0.0));
        }
        Json::Bool(b) => {
            target.set_value_bool(*b);
        }
        other => {
            target.set_value(cell_text(other));
        }
    }
}

fn set_cells(a: &Json) -> Result<Outcome, String> {
    let path = arg_path(a, "path")?;
    if !path.exists() {
        return Err(format!("找不到文件：{}", pretty_path(&path)));
    }
    if is_text_table(&path) {
        return Err("excel_set_cells 只支持 .xlsx；文本表请用 excel_append 重写".into());
    }

    // 两种写法都收：{"B2": "x"} 省事，[{"cell":"B2","value":"x"}] 方便拼变量
    let mut pairs: Vec<(String, Json)> = Vec::new();
    match a.get("cells") {
        Some(Json::Object(map)) => {
            for (k, v) in map {
                pairs.push((k.trim().to_uppercase(), v.clone()));
            }
        }
        Some(Json::Array(items)) => {
            for it in items {
                let addr = it
                    .get("cell")
                    .or_else(|| it.get("address"))
                    .and_then(Json::as_str)
                    .map(|s| s.trim().to_uppercase())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "cells 里有一项缺 cell 字段".to_string())?;
                pairs.push((addr, it.get("value").cloned().unwrap_or(Json::Null)));
            }
        }
        _ => return Err("cells 必须是对象或数组".into()),
    }
    if pairs.is_empty() {
        return Err("cells 是空的".into());
    }

    let mut book = umya_spreadsheet::reader::xlsx::read(&path)
        .map_err(|e| format!("打不开 {}：{e}", pretty_path(&path)))?;
    let sheet_name = resolve_sheet(&book, arg_opt(a, "sheet").as_deref())?;
    let ws = book
        .get_sheet_by_name_mut(&sheet_name)
        .ok_or_else(|| format!("找不到工作表「{sheet_name}」"))?;

    for (addr, value) in &pairs {
        let cell = ws.get_cell_mut(addr.as_str());
        match value {
            Json::Null => {
                cell.set_value("");
            }
            Json::Number(n) => {
                cell.set_value_number(n.as_f64().unwrap_or(0.0));
            }
            Json::Bool(b) => {
                cell.set_value_bool(*b);
            }
            other => {
                cell.set_value(cell_text(other));
            }
        }
    }

    umya_spreadsheet::writer::xlsx::write(&book, &path)
        .map_err(|e| format!("写 {} 失败：{e}", pretty_path(&path)))?;

    let list = pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", cell_text(v)))
        .collect::<Vec<_>>()
        .join("，");
    Ok(Outcome::new(
        format!(
            "已更新 {} 的「{sheet_name}」：{list}",
            pretty_path(&path)
        ),
        json!({
            "path": pretty_path(&path), "sheet": sheet_name,
            "updated": pairs.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(),
            "ok": true,
        }),
    ))
}
