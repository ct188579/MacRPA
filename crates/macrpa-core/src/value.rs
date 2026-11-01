//! 值类型与数据表。
//!
//! `DataTable` 是 RPA 的核心数据结构——国内用户约 60% 的场景是"搬表格"，
//! 没有它，产品就只是个鼠标点击器。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Table(DataTable),
    /// 键值对象。循环遍历表格时，每一行绑定成一个 Map，
    /// 于是 `$row.姓名` 这种写法才有意义。
    Map(BTreeMap<String, Value>),
}

impl Default for Value {
    fn default() -> Self {
        Value::Null
    }
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(i) => Some(*i != 0),
            Value::Str(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "y" => Some(true),
                "false" | "0" | "no" | "n" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::List(_) => "list",
            Value::Table(_) => "table",
            Value::Map(_) => "map",
        }
    }

    /// 按 `a.b.c` 路径取值：Map 按键取，List 按数字下标取。
    pub fn get_path(&self, path: &str) -> Option<&Value> {
        let mut cur = self;
        for seg in path.split('.') {
            if seg.is_empty() {
                return None;
            }
            match cur {
                Value::Map(m) => cur = m.get(seg)?,
                // `$kb_hits.0.text`：知识库检索结果是数组，
                // 只支持 Map 的话用户永远取不到第一条的正文
                Value::List(l) => cur = l.get(seg.parse::<usize>().ok()?)?,
                _ => return None,
            }
        }
        Some(cur)
    }

    /// 转成给人看的文本（用于 `$var` 插值）。
    pub fn display(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Str(s) => s.clone(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::List(l) => l.iter().map(Value::display).collect::<Vec<_>>().join(","),
            Value::Table(t) => format!("[表格 {} 行]", t.len()),
            Value::Map(_) => "[对象]".into(),
        }
    }

    /// 转成 JSON。给「把变量塞进 MCP 参数」这类场景用：
    /// 表格必须变成真正的数组，不能是 `[表格 12 行]` 这种给人看的占位符。
    ///
    /// 表格转出来**带表头行**（`columns` 非空时）。不带的话，
    /// 一个「标题 / 链接」两列的表写进 Excel 就只剩数据、列名丢了。
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as Json;
        match self {
            Value::Null => Json::Null,
            Value::Bool(b) => Json::Bool(*b),
            Value::Int(i) => Json::Number((*i).into()),
            Value::Float(f) => serde_json::Number::from_f64(*f)
                .map(Json::Number)
                .unwrap_or(Json::Null),
            Value::Str(s) => Json::String(s.clone()),
            Value::List(l) => Json::Array(l.iter().map(Value::to_json).collect()),
            Value::Map(m) => Json::Object(
                m.iter()
                    .map(|(k, v)| (k.clone(), v.to_json()))
                    .collect(),
            ),
            Value::Table(t) => {
                let mut rows: Vec<Json> = Vec::with_capacity(t.rows.len() + 1);
                if !t.columns.is_empty() {
                    rows.push(Json::Array(
                        t.columns
                            .iter()
                            .map(|c| Json::String(c.name.clone()))
                            .collect(),
                    ));
                }
                rows.extend(
                    t.rows
                        .iter()
                        .map(|row| Json::Array(row.iter().map(Value::to_json).collect())),
                );
                Json::Array(rows)
            }
        }
    }

    /// 发给模型看的文本：结构化值必须**展开**。
    ///
    /// `display()` 里 `[对象]` / `[表格 N 行]` 是给人看日志用的占位符，
    /// 直接塞进提示词，模型只会看到一堆占位符，等于什么都没给——
    /// 这正是"知识库节点和 AI 节点各自独立、接不起来"的根因。
    /// 这里把列表拼成多行、表格拼成竖线分隔的表、`{text, score}`
    /// 只取正文（score 只会干扰模型）。
    pub fn to_prompt_text(&self) -> String {
        match self {
            Value::List(l) => l
                .iter()
                .map(Value::to_prompt_text)
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Table(t) => {
                if t.rows.is_empty() {
                    return String::new();
                }
                let mut out = t
                    .columns
                    .iter()
                    .map(|c| c.name.clone())
                    .collect::<Vec<_>>()
                    .join(" | ");
                for row in &t.rows {
                    out.push('\n');
                    out.push_str(
                        &row.iter()
                            .map(Value::to_prompt_text)
                            .collect::<Vec<_>>()
                            .join(" | "),
                    );
                }
                out
            }
            Value::Map(m) => {
                if let Some(Value::Str(text)) = m.get("text") {
                    return text.clone();
                }
                m.iter()
                    .map(|(k, v)| format!("{k}: {}", v.to_prompt_text()))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            other => other.display(),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Number,
    Date,
    Bool,
    Any,
}

impl Default for ColumnKind {
    fn default() -> Self {
        ColumnKind::Any
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    #[serde(default)]
    pub kind: ColumnKind,
}

impl Column {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ColumnKind::Any,
        }
    }
}

/// 列式友好的表格结构（行用 Vec 存储，列定义单独维护）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DataTable {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

impl DataTable {
    pub fn new(columns: Vec<Column>) -> Self {
        Self {
            columns,
            rows: Vec::new(),
        }
    }

    pub fn with_headers(headers: &[&str]) -> Self {
        Self::new(headers.iter().map(|h| Column::new(*h)).collect())
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// 追加一行；列数不足时补 Null，超出时截断。
    pub fn push_row(&mut self, mut row: Vec<Value>) {
        row.resize(self.columns.len(), Value::Null);
        row.truncate(self.columns.len());
        self.rows.push(row);
    }

    pub fn get(&self, row: usize, col: usize) -> Option<&Value> {
        self.rows.get(row).and_then(|r| r.get(col))
    }

    pub fn get_by_name(&self, row: usize, name: &str) -> Option<&Value> {
        let idx = self.column_index(name)?;
        self.get(row, idx)
    }

    /// 按列去重，保留首次出现。
    pub fn dedup_by_column(&self, name: &str) -> DataTable {
        let mut out = Self::new(self.columns.clone());
        let Some(idx) = self.column_index(name) else {
            return self.clone();
        };
        let mut seen = std::collections::HashSet::new();
        for row in &self.rows {
            let key = format!("{:?}", row.get(idx));
            if seen.insert(key) {
                out.rows.push(row.clone());
            }
        }
        out
    }

    /// 按列排序（仅支持可比较的标量，其他视为相等）。
    pub fn sort_by_column(&self, name: &str, ascending: bool) -> DataTable {
        let mut out = self.clone();
        let Some(idx) = self.column_index(name) else {
            return out;
        };
        out.rows.sort_by(|a, b| {
            let av = a.get(idx).unwrap_or(&Value::Null);
            let bv = b.get(idx).unwrap_or(&Value::Null);
            let ord = match (av, bv) {
                (Value::Int(x), Value::Int(y)) => x.cmp(y),
                (Value::Float(x), Value::Float(y)) => {
                    x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal)
                }
                (Value::Int(x), Value::Float(y)) => (*x as f64)
                    .partial_cmp(y)
                    .unwrap_or(std::cmp::Ordering::Equal),
                (Value::Float(x), Value::Int(y)) => x
                    .partial_cmp(&(*y as f64))
                    .unwrap_or(std::cmp::Ordering::Equal),
                // 表格读回来的数字都是文本：按字符串比 "80" > "320"，
                // 必须两边都能解析成数字时按数值比，否则才退回字典序
                _ => match (av.as_str(), bv.as_str()) {
                    (Some(x), Some(y)) => {
                        match (x.trim().parse::<f64>(), y.trim().parse::<f64>()) {
                            (Ok(nx), Ok(ny)) => {
                                nx.partial_cmp(&ny).unwrap_or(std::cmp::Ordering::Equal)
                            }
                            _ => x.cmp(y),
                        }
                    }
                    _ => av.display().cmp(&bv.display()),
                },
            };
            if ascending {
                ord
            } else {
                ord.reverse()
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DataTable {
        let mut t = DataTable::with_headers(&["name", "amount"]);
        t.push_row(vec![Value::from("a"), Value::from(3i64)]);
        t.push_row(vec![Value::from("b"), Value::from(1i64)]);
        t.push_row(vec![Value::from("a"), Value::from(2i64)]);
        t
    }

    /// 表格转 JSON 必须带表头行：MCP 参数里拿到的是给 Excel 写的数据，
    /// 没有表头就等于把列名丢了。这一点和 `display()` 的 `[表格 N 行]` 完全不同。
    #[test]
    fn table_to_json_includes_header() {
        let t = sample();
        let j = Value::Table(t).to_json();
        assert_eq!(j[0][0], serde_json::json!("name"));
        assert_eq!(j[0][1], serde_json::json!("amount"));
        assert_eq!(j[1][0], serde_json::json!("a"));
        assert_eq!(j[1][1], serde_json::json!(3));
        assert_eq!(j.as_array().unwrap().len(), 4);
    }

    /// 没有列定义的表不该凭空多出一行空表头
    #[test]
    fn table_to_json_without_columns_has_no_header_row() {
        let mut t = DataTable::new(Vec::new());
        t.rows.push(vec![Value::from("x")]);
        let j = Value::Table(t).to_json();
        assert_eq!(j.as_array().unwrap().len(), 1);
    }

    #[test]
    fn push_row_pads_short_rows() {
        let mut t = DataTable::with_headers(&["a", "b", "c"]);
        t.push_row(vec![Value::from("x")]);
        assert_eq!(t.rows[0].len(), 3);
        assert_eq!(t.rows[0][1], Value::Null);
    }

    #[test]
    fn dedup_keeps_first() {
        let t = sample();
        let d = t.dedup_by_column("name");
        assert_eq!(d.len(), 2);
        assert_eq!(d.get_by_name(0, "amount"), Some(&Value::Int(3)));
    }

    #[test]
    fn sort_desc_by_amount() {
        let t = sample();
        let s = t.sort_by_column("amount", false);
        assert_eq!(s.get_by_name(0, "amount"), Some(&Value::Int(3)));
        assert_eq!(s.get_by_name(2, "amount"), Some(&Value::Int(1)));
    }

    /// CSV / Excel 读回来的数字是文本，排序必须按数值而不是字典序
    #[test]
    fn sort_text_numbers_numerically() {
        let mut t = DataTable::with_headers(&["金额"]);
        for v in ["80", "320", "50"] {
            t.push_row(vec![Value::from(v)]);
        }
        let s = t.sort_by_column("金额", false);
        assert_eq!(s.get_by_name(0, "金额"), Some(&Value::from("320")));
        assert_eq!(s.get_by_name(2, "金额"), Some(&Value::from("50")));
    }

    #[test]
    fn value_coercion() {
        assert_eq!(Value::from("42").as_i64(), Some(42));
        assert_eq!(Value::from("true").as_bool(), Some(true));
        assert_eq!(Value::from("n").as_bool(), Some(false));
    }
}
