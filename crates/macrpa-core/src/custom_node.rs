//! 用户自定义节点：清单模型与校验。
//!
//! **为什么不给用户一个"随便写 type"的入口**：`NodeKind` 是编译期枚举
//! （`#[serde(tag = "type")]`），写错一个字母的后果是**整条流程反序列化失败**
//! ——不是"这个节点跑不了"，而是文件打不开、画布空白。所以自定义节点共用
//! 同一个 Rust 变体 [`crate::flow::NodeKind::Custom`]，差异全部落在清单里：
//!
//! ```json
//! {"id": "n7", "label": "查 ERP 库存", "type": "custom",
//!  "node": "erp_stock", "args": {"sku": "A1"}}
//! ```
//!
//! 清单（`custom-nodes.json`）只决定三件事：
//! 1. **面板上长什么样**——`label` / `category` / `icon` / `fields`；
//! 2. **跑起来做什么**——`exec`：`shell`（跑命令）/ `http`（打接口）/ `mcp`（调插件）；
//! 3. **哪些字段必填**——`fields[].required`。
//!
//! 前端把每条清单注册成"预设节点"（`flowType: "custom"` + `defaults.node = id`），
//! 于是节点面板、属性表单、文档生成全部复用现成那套，不需要为自定义节点
//! 再写一遍渲染逻辑。
//!
//! **不做的事**：不支持用户写 Rust/插件二进制来加"新原子能力"。那需要把
//! 枚举改成运行时多态，穷尽性检查随之消失，而且流程导出到别人机器上会因为
//! "没装这个插件"直接跑不了。真要新能力，走 MCP 插件——它本来就是干这个的。

use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{CoreError, CoreResult};

/// 清单里 `exec` 的三种形态。tag 是 `kind`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Exec {
    /// 跑一个命令。stdout 去掉首尾空白后写进 `into`。
    Shell {
        /// 可执行文件路径或命令名（`render_template` 支持 `$变量`）
        program: String,
        /// 参数，每项都支持 `$变量`
        #[serde(default)]
        args: Vec<String>,
        /// 工作目录，留空 = 继承当前进程
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// 超时。用户脚本最容易挂住，默认 60 秒后杀掉
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
        /// 结果存进哪个变量；留空 = 只打日志。支持 `$字段名`（见 [`crate::custom_node::into_name`]）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 打一个 HTTP 接口。响应体写进 `into`。
    Http {
        #[serde(default = "default_method")]
        method: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        /// 每行一个 `Name: Value`
        #[serde(default)]
        headers: Vec<String>,
        #[serde(default = "default_timeout")]
        timeout_secs: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
    /// 调一个已安装的 MCP 插件工具。
    Mcp {
        /// 服务 id（插件市场里的 `office-excel` 之类）
        server: String,
        tool: String,
        /// 参数对象；字符串叶子支持 `$变量`，表格变量会变成真数组
        #[serde(default)]
        args: Json,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
    },
}

fn default_timeout() -> u64 {
    60
}

fn default_method() -> String {
    "GET".into()
}

/// 属性面板里的一个字段。`kind` 与前端 [`FieldKind`] 同名，
/// 所以不需要翻译表——清单里写 `"kind": "textarea"`，面板就渲染成多行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    /// 存进 `args` 的键
    pub key: String,
    pub label: String,
    #[serde(default = "default_field_kind")]
    pub kind: String,
    /// 默认值。空 = 文本空串 / 数字 0 / 开关关
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub default: Json,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    /// `kind = "select"` 的选项，`value` 与 `label` 相同
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// 路径字段旁的「浏览…」按钮。取值与前端 `PathField` 一致：
    /// `save`（选保存位置）/ `open`（选文件）/ `dir`（选目录）；
    /// 其它值会被当成"选文件"处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picker: Option<String>,
}

fn default_field_kind() -> String {
    "text".into()
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Field {
    /// 清单没给默认值时，按 kind 给一个"空"。
    ///
    /// 不能一律用 `null`：开关拿到 `null` 会让面板渲染成三态，
    /// 数字拿到 `null` 会让输入框显示 `NaN`。
    pub fn empty_value(&self) -> Json {
        if !self.default.is_null() {
            return self.default.clone();
        }
        match self.kind.as_str() {
            "bool" => Json::Bool(false),
            "number" => Json::from(0),
            "lines" => Json::Array(Vec::new()),
            _ => Json::String(String::new()),
        }
    }
}

/// 一条自定义节点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomNode {
    /// 流程文件里 `node` 字段存的就是它。**必须稳定**——改了等于把
    /// 所有用到它的旧流程弄坏，所以保存时前端会拦住改名。
    pub id: String,
    pub label: String,
    /// 面板分类，默认 `ext`（扩展）
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 写操作：Agent 模式下需要人工审批，也让演练模式跳过
    #[serde(default, skip_serializing_if = "is_false")]
    pub destructive: bool,
    #[serde(default)]
    pub fields: Vec<Field>,
    pub exec: Exec,
}

fn default_category() -> String {
    "ext".into()
}

impl CustomNode {
    /// 面板上显示的说明，没有 description 时用 exec 的一句话概括。
    pub fn summary(&self) -> String {
        if !self.description.trim().is_empty() {
            return self.description.clone();
        }
        match &self.exec {
            Exec::Shell { program, args, .. } => {
                let mut s = format!("运行 {program}");
                if !args.is_empty() {
                    s.push(' ');
                    s.push_str(&args.join(" "));
                }
                s
            }
            Exec::Http { method, url, .. } => format!("{method} {url}"),
            Exec::Mcp { server, tool, .. } => format!("调用 {server}.{tool}"),
        }
    }

    /// 这个节点的执行会改变外部状态吗？Agent / 演练模式据此决定要不要放行。
    pub fn is_destructive(&self) -> bool {
        // 清单里标了就一定算；没标但跑命令 / 发非 GET 请求，也算——
        // 用户很容易忘记勾那个开关，而"忘记勾"的代价是演练时真的动了线上
        if self.destructive {
            return true;
        }
        match &self.exec {
            Exec::Shell { .. } => true,
            Exec::Http { method, .. } => !method.eq_ignore_ascii_case("get"),
            Exec::Mcp { .. } => false,
        }
    }

    /// 用户填的字段 + 清单默认值 → 一份完整的参数表。
    ///
    /// 缺必填项时把**所有**缺的键一起报出来：一次填完，而不是改一个跑一次。
    pub fn merge_args(&self, given: &JsonMap<String, Json>) -> CoreResult<JsonMap<String, Json>> {
        let mut out = JsonMap::new();
        let mut missing = Vec::new();
        for f in &self.fields {
            let v = given.get(&f.key).cloned().unwrap_or_else(|| f.empty_value());
            let blank = match &v {
                Json::Null => true,
                Json::String(s) => s.trim().is_empty(),
                _ => false,
            };
            if f.required && blank {
                missing.push(f.label.clone());
            }
            out.insert(f.key.clone(), v);
        }
        if !missing.is_empty() {
            return Err(CoreError::Other(format!(
                "自定义节点「{}」缺少必填项：{}",
                self.label,
                missing.join("、")
            )));
        }
        Ok(out)
    }
}

/// 把 `$字段名` 换成参数表里的值（其余原样保留）。
///
/// 只用于 `exec.into` 这种"要一个变量名"的位置。真正的文本模板
/// （命令参数、URL、请求体）走引擎的 `render_template`——那套还会查流程变量。
///
/// 找不到对应字段时**原样保留**，和 `render_template` 的行为一致：
/// 悄悄换成空串会让用户拿到一个叫 "" 的变量，比报错更难查。
pub fn into_name(raw: &str, args: &JsonMap<String, Json>) -> String {
    let s = raw.trim();
    let Some(key) = s.strip_prefix('$') else {
        return s.to_string();
    };
    match args.get(key) {
        Some(Json::String(v)) => v.trim().to_string(),
        Some(Json::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
        None => s.to_string(),
    }
}

/// 解析并校验清单文件。`text` 可以是数组，也可以是 `{"nodes": [...]}`。
///
/// 校验是**全量**的：一条不合法就整份不加载。半加载的后果是"面板上少了几个
/// 节点、旧流程里那几条报找不到"，用户会以为是自己手抖删的。
pub fn parse(text: &str) -> CoreResult<Vec<CustomNode>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let tree: Json = serde_json::from_str(text).map_err(|e| {
        CoreError::Other(format!("自定义节点清单不是合法 JSON：{e}"))
    })?;
    let list = match tree {
        Json::Array(items) => items,
        Json::Object(mut o) => o
            .remove("nodes")
            .and_then(|v| match v {
                Json::Array(items) => Some(items),
                _ => None,
            })
            .ok_or_else(|| {
                CoreError::Other(
                    "自定义节点清单要写成数组，或写成 {\"nodes\": [...]}".into(),
                )
            })?,
        _ => {
            return Err(CoreError::Other(
                "自定义节点清单要写成数组，或写成 {\"nodes\": [...]}".into(),
            ))
        }
    };

    let mut out: Vec<CustomNode> = Vec::new();
    let mut problems = Vec::new();
    for (i, item) in list.into_iter().enumerate() {
        let node: CustomNode = match serde_json::from_value(item) {
            Ok(n) => n,
            Err(e) => {
                problems.push(format!("第 {} 条：{e}", i + 1));
                continue;
            }
        };
        problems.extend(node.problems());
        if out.iter().any(|n| n.id == node.id) {
            problems.push(format!("id「{}」重复了", node.id));
        }
        out.push(node);
    }
    if !problems.is_empty() {
        return Err(CoreError::Other(format!(
            "自定义节点清单有 {} 处问题：\n  - {}",
            problems.len(),
            problems.join("\n  - ")
        )));
    }
    Ok(out)
}

impl CustomNode {
    /// 单条清单的问题清单（空 = 没问题）。
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !is_ident(&self.id) {
            out.push(format!(
                "id「{}」只能用小写字母、数字、下划线，且不能以数字开头（它会写进流程文件）",
                self.id
            ));
        }
        if crate::flow::NodeKind::BUILTIN_TYPE_NAMES.contains(&self.id.as_str()) {
            out.push(format!(
                "id「{}」和内置节点重名，面板会拒绝注册它（清单显示已生效、节点却找不到），换一个名字",
                self.id
            ));
        }
        if self.label.trim().is_empty() {
            out.push(format!("id「{}」没有填名字", self.id));
        }
        if !CATEGORIES.contains(&self.category.as_str()) {
            out.push(format!(
                "id「{}」的分类「{}」不认识，可选：{}",
                self.id,
                self.category,
                CATEGORIES.join(" / ")
            ));
        }
        let mut seen = Vec::new();
        for f in &self.fields {
            if RESERVED_KEYS.contains(&f.key.as_str()) {
                // 字段是平铺在节点上的，撞上这些名字就会被节点自己的字段吃掉，
                // 表现是"面板里填了值，跑起来却是空的"
                out.push(format!(
                    "id「{}」的字段 key「{}」和节点自带字段重名，换一个名字",
                    self.id, f.key
                ));
                continue;
            }
            if f.key.trim().is_empty() {
                out.push(format!("id「{}」有字段没填 key", self.id));
            } else if !is_ident(&f.key) {
                out.push(format!(
                    "id「{}」的字段 key「{}」只能用字母数字下划线",
                    self.id, f.key
                ));
            } else if seen.contains(&f.key) {
                out.push(format!("id「{}」的字段 key「{}」重复了", self.id, f.key));
            } else {
                seen.push(f.key.clone());
            }
            if !FIELD_KINDS.contains(&f.kind.as_str()) {
                out.push(format!(
                    "id「{}」的字段「{}」类型「{}」不认识，可选：{}",
                    self.id,
                    f.key,
                    f.kind,
                    FIELD_KINDS.join(" / ")
                ));
            }
        }
        match &self.exec {
            Exec::Shell { program, .. } if program.trim().is_empty() => {
                out.push(format!("id「{}」没有填要运行的命令", self.id))
            }
            Exec::Http { url, method, .. } => {
                if url.trim().is_empty() {
                    out.push(format!("id「{}」没有填接口地址", self.id));
                }
                if !method.trim().is_empty()
                    && !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"]
                        .contains(&method.to_ascii_uppercase().as_str())
                {
                    out.push(format!("id「{}」的请求方法「{}」不支持", self.id, method));
                }
            }
            Exec::Mcp { server, tool, .. } => {
                if server.trim().is_empty() || tool.trim().is_empty() {
                    out.push(format!("id「{}」要填 MCP 服务 id 和工具名", self.id));
                }
            }
            _ => {}
        }
        out
    }
}

/// 面板分类白名单（与前端 `Category` 一致）。
pub const CATEGORIES: [&str; 9] = [
    "ui", "data", "control", "system", "tool", "human", "ai", "browser", "ext",
];

/// 字段类型白名单（与前端 `FieldKind` 一致）。
pub const FIELD_KINDS: [&str; 6] = ["text", "textarea", "number", "bool", "select", "lines"];

/// 节点自带的字段名。用户字段是**平铺**在节点 JSON 上的，撞名会被吞掉。
pub const RESERVED_KEYS: [&str; 8] = [
    "type", "id", "label", "position", "retry", "on_error", "node", "disabled",
];

/// `[a-z_][a-z0-9_]*`
fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// 把 `$字段名` 换成用户填的值。
///
/// 两处细节：
/// 1. **整串就是一个引用**时保留原始类型。`"$rows"` 必须变成真数组，
///    变成 `"[表格 3 行]"` 这种字符串的话下游节点根本用不了；
/// 2. 句中替换按**最长标识符**匹配。否则字段 `sku` 会把 `$sku_code`
///    啃成 `A1_code`——这种"改了一半"的值不会报错，只会悄悄算错。
pub fn fill_fields(tree: &Json, args: &JsonMap<String, Json>) -> Json {
    match tree {
        Json::String(s) => {
            if let Some(v) = whole_ref(s, args) {
                return v.clone();
            }
            Json::String(subst_tokens(s, args))
        }
        Json::Array(items) => Json::Array(items.iter().map(|x| fill_fields(x, args)).collect()),
        Json::Object(map) => Json::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), fill_fields(v, args)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn whole_ref<'a>(s: &str, args: &'a JsonMap<String, Json>) -> Option<&'a Json> {
    let name = s.trim().strip_prefix('$')?;
    if !is_ident(name) {
        return None;
    }
    args.get(name)
}

fn subst_tokens(s: &str, args: &JsonMap<String, Json>) -> String {
    if !s.contains('$') || args.is_empty() {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 {
                let name: String = chars[i + 1..j].iter().collect();
                if let Some(v) = args.get(&name) {
                    out.push_str(&json_text(v));
                    i = j;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn json_text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 跑一个命令并等它结束，超时就杀掉。
///
/// **必须自己开线程读管道**：`wait()` 之前不读 stdout 的话，输出超过管道缓冲
/// （64 KB）子进程就会写阻塞、永远不退出——表现是"自定义节点卡死"，
/// 而用户看命令本身明明秒回。
pub fn run_with_timeout(
    mut cmd: std::process::Command,
    timeout_secs: u64,
) -> CoreResult<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Other(format!("启动命令失败：{e}")))?;
    let mut out_pipe = child.stdout.take().expect("上面设了 piped");
    let mut err_pipe = child.stderr.take().expect("上面设了 piped");
    let t_out = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        buf
    });
    let t_err = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_pipe.read_to_end(&mut buf);
        buf
    });

    let secs = timeout_secs.max(1);
    let deadline = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = t_out.join();
                    let _ = t_err.join();
                    return Err(CoreError::Other(format!(
                        "自定义节点执行超过 {secs} 秒，已结束该进程（超时可在清单里调大）"
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(CoreError::Other(format!("等待命令结束失败：{e}"))),
        }
    };
    Ok(std::process::Output {
        status,
        stdout: t_out.join().unwrap_or_default(),
        stderr: t_err.join().unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> &'static str {
        r#"[
          {"id": "erp_stock", "label": "查 ERP 库存", "category": "tool",
           "description": "按编码查库存",
           "fields": [
             {"key": "sku", "label": "商品编码", "required": true},
             {"key": "out", "label": "存到变量", "default": "stock"}
           ],
           "exec": {"kind": "shell", "program": "/usr/local/bin/erp-cli",
                    "args": ["stock", "$sku"], "into": "$out"}}
        ]"#
    }

    #[test]
    fn parses_a_minimal_manifest() {
        let list = parse(manifest()).unwrap();
        assert_eq!(list.len(), 1);
        let n = &list[0];
        assert_eq!(n.id, "erp_stock");
        assert_eq!(n.category, "tool");
        assert_eq!(n.fields.len(), 2);
        match &n.exec {
            Exec::Shell { program, args, timeout_secs, into, .. } => {
                assert_eq!(program, "/usr/local/bin/erp-cli");
                assert_eq!(args, &["stock", "$sku"]);
                assert_eq!(*timeout_secs, 60, "没写超时要有默认值");
                assert_eq!(into.as_deref(), Some("$out"));
            }
            other => panic!("exec 解析错了：{other:?}"),
        }
    }

    #[test]
    fn empty_file_is_an_empty_list() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("  \n ").unwrap().is_empty());
    }

    #[test]
    fn accepts_the_wrapped_shape() {
        let list = parse(&format!(r#"{{"nodes": {}}}"#, manifest())).unwrap();
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn rejects_a_duplicate_id() {
        let one = manifest().trim().trim_start_matches('[').trim_end_matches(']');
        let err = parse(&format!("[{one}, {one}]")).unwrap_err().to_string();
        assert!(err.contains("重复"), "{err}");
    }

    #[test]
    fn rejects_ids_that_cannot_live_in_a_flow_file() {
        for bad in ["ERP", "1abc", "erp-stock", "erp stock", ""] {
            let text = format!(
                r#"[{{"id": "{bad}", "label": "x", "exec": {{"kind": "shell", "program": "ls"}}}}]"#
            );
            assert!(parse(&text).is_err(), "「{bad}」不该通过");
        }
    }

    #[test]
    fn rejects_ids_that_shadow_builtin_nodes() {
        // 撞内置 type 名的前端表现是"面板里找不到"，所以必须在保存时就拦下；
        // "custom" 本身也在名单里（它撞的是隐藏的兜底条目）
        for id in ["http", "click", "loop", "custom"] {
            let text = format!(
                r#"[{{"id": "{id}", "label": "x", "exec": {{"kind": "shell", "program": "ls"}}}}]"#
            );
            let err = parse(&text).unwrap_err().to_string();
            assert!(err.contains("重名"), "「{id}」该被拦：{err}");
        }
        // 相邻但不相同的名字要放行
        let ok = r#"[{"id": "httpx", "label": "x", "exec": {"kind": "shell", "program": "ls"}}]"#;
        assert!(parse(ok).is_ok());
    }

    #[test]
    fn rejects_an_unknown_category_and_field_kind() {
        let text = r#"[{"id": "a", "label": "A", "category": "magic",
          "fields": [{"key": "x", "label": "X", "kind": "slider"}],
          "exec": {"kind": "shell", "program": "ls"}}]"#;
        let err = parse(text).unwrap_err().to_string();
        assert!(err.contains("magic"), "{err}");
        assert!(err.contains("slider"), "{err}");
    }

    #[test]
    fn rejects_an_unknown_exec_kind_with_a_readable_message() {
        let text = r#"[{"id": "a", "label": "A", "exec": {"kind": "quantum"}}]"#;
        let err = parse(text).unwrap_err().to_string();
        assert!(err.contains("quantum") || err.contains("unknown variant"), "{err}");
    }

    #[test]
    fn field_defaults_follow_the_kind() {
        let f = |kind: &str| Field {
            key: "k".into(),
            label: "K".into(),
            kind: kind.into(),
            default: Json::Null,
            hint: String::new(),
            options: vec![],
            required: false,
            picker: None,
        };
        assert_eq!(f("bool").empty_value(), json!(false));
        assert_eq!(f("number").empty_value(), json!(0));
        assert_eq!(f("lines").empty_value(), json!([]));
        assert_eq!(f("text").empty_value(), json!(""));
    }

    #[test]
    fn merge_args_reports_every_missing_field_at_once() {
        let n = parse(manifest()).unwrap().remove(0);
        let err = n.merge_args(&JsonMap::new()).unwrap_err().to_string();
        assert!(err.contains("商品编码"), "{err}");
        // 只缺必填的那个；「存到变量」有默认值，不该出现在错误里
        assert!(!err.contains("存到变量"), "{err}");
    }

    #[test]
    fn merge_args_fills_defaults() {
        let n = parse(manifest()).unwrap().remove(0);
        let mut given = JsonMap::new();
        given.insert("sku".into(), json!("A-1"));
        let args = n.merge_args(&given).unwrap();
        assert_eq!(args["sku"], json!("A-1"));
        assert_eq!(args["out"], json!("stock"), "默认值要补上");
    }

    #[test]
    fn into_name_resolves_a_field_reference() {
        let mut args = JsonMap::new();
        args.insert("out".into(), json!("stock"));
        assert_eq!(into_name("$out", &args), "stock");
        // 字面量原样用
        assert_eq!(into_name("result", &args), "result");
        // 找不到字段时原样保留，别悄悄变成空串
        assert_eq!(into_name("$nope", &args), "$nope");
    }

    #[test]
    fn fill_fields_keeps_types_for_whole_string_refs() {
        let mut args = JsonMap::new();
        args.insert("rows".into(), json!([["a", "b"], ["1", "2"]]));
        args.insert("n".into(), json!(3));
        // 整串引用：原样返回 JSON，数组还是数组
        assert_eq!(fill_fields(&json!("$rows"), &args), args["rows"]);
        assert_eq!(fill_fields(&json!("$n"), &args), json!(3));
        // 句中引用：变成文本
        assert_eq!(
            fill_fields(&json!("共 $n 行：$rows"), &args),
            json!("共 3 行：[[\"a\",\"b\"],[\"1\",\"2\"]]")
        );
        // 不认识的字段原样保留（和 render_template 一致）
        assert_eq!(fill_fields(&json!("$nope"), &args), json!("$nope"));
    }

    #[test]
    fn fill_fields_matches_whole_identifiers_only() {
        let mut args = JsonMap::new();
        args.insert("sku".into(), json!("A1"));
        // `$sku_code` 不该被 `sku` 啃掉一半——那种值不报错，只会算错
        assert_eq!(fill_fields(&json!("$sku_code"), &args), json!("$sku_code"));
        assert_eq!(fill_fields(&json!("x-$sku-y"), &args), json!("x-A1-y"));
    }

    #[test]
    fn run_with_timeout_returns_output() {
        let mut cmd = std::process::Command::new("/bin/echo");
        cmd.arg("hello");
        let out = run_with_timeout(cmd, 5).unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
    }

    #[test]
    fn run_with_timeout_kills_a_hung_command() {
        let mut cmd = std::process::Command::new("/bin/sleep");
        cmd.arg("30");
        let started = std::time::Instant::now();
        let err = run_with_timeout(cmd, 1).unwrap_err().to_string();
        assert!(err.contains("超过 1 秒"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "超时没生效");
    }

    #[test]
    fn shell_and_writes_count_as_destructive() {
        let mut n = parse(manifest()).unwrap().remove(0);
        assert!(n.is_destructive(), "跑命令默认算写操作");

        n.exec = Exec::Http {
            method: "get".into(),
            url: "https://a.test/x".into(),
            body: None,
            headers: vec![],
            timeout_secs: 10,
            into: None,
        };
        assert!(!n.is_destructive(), "GET 是只读的");

        n.exec = Exec::Http {
            method: "POST".into(),
            url: "https://a.test/x".into(),
            body: None,
            headers: vec![],
            timeout_secs: 10,
            into: None,
        };
        assert!(n.is_destructive(), "POST 会改远端状态");
    }
    #[test]
    fn rejects_field_keys_that_collide_with_node_fields() {
        let text = r#"[{"id": "a", "label": "A",
          "fields": [{"key": "label", "label": "会撞名的字段"}],
          "exec": {"kind": "shell", "program": "ls"}}]"#;
        let err = parse(text).unwrap_err().to_string();
        assert!(err.contains("重名"), "{err}");
    }

    #[test]
    fn custom_node_round_trips_through_a_flow_file() {
        // 字段是平铺的：`{"type":"custom","node":"a","sku":"A1"}`
        use crate::flow::{Node, NodeKind};
        let n = Node::new(
            "n1",
            "自定义",
            NodeKind::Custom {
                node: "a".into(),
                args: [("sku".to_string(), serde_json::json!("A1"))]
                    .into_iter()
                    .collect(),
            },
        );
        let text = serde_json::to_string(&n).unwrap();
        assert!(text.contains("\"type\":\"custom\""), "{text}");
        assert!(text.contains("\"sku\":\"A1\""), "字段要平铺，不能套 args：{text}");
        let back: Node = serde_json::from_str(&text).unwrap();
        match back.kind {
            NodeKind::Custom { node, args } => {
                assert_eq!(node, "a");
                assert_eq!(args["sku"], serde_json::json!("A1"));
            }
            other => panic!("解析回来不是自定义节点：{other:?}"),
        }
    }
}
