//! 数据库访问：走系统 CLI（`sqlite3` / `mysql` / `psql`）。
//!
//! 设计取舍（与邮件、HTTP 一脉相承——零新依赖、轻、可离线单测）：
//! - **不引 ORM / 驱动 crate**。macOS 自带 `sqlite3`，`mysql` / `psql` 由用户
//!   自装（Homebrew 一条命令）。CLI 输出按"行内字段分隔符 + 行分隔符"解析成
//!   `DataTable`，比猜驱动 API 稳。
//! - **密码绝不出现在 argv 里**（`ps` 对同机用户可读）。写进 `0600` 权限的临时
//!   配置文件，`mysql` 用 `--defaults-extra-file`，`psql` 用 `PGPASSWORD` 环境变量，
//!   `sqlite3` 无密码。
//! - **只读与写分两条动作**：`query` 返回表格，`exec` 返回影响行数。这样演练
//!   （dry_run）和"查询没副作用"的心智模型都清晰。
//!
//! 已知边界：结果单元格一律按字符串读入（和表格模块一致，避免手机号/订单号
//! 丢前导零）。多结果集、BLOB、大字段截断不在 v0 范围。

use std::io::Write;

use crate::error::{CoreError, CoreResult};
use crate::value::{Column, DataTable, Value};

/// 数据库类型。决定走哪个 CLI 与连接参数怎么拼。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DbKind {
    #[default]
    Sqlite,
    Mysql,
    Postgres,
    Mongo,
}

impl DbKind {
    pub fn label(self) -> &'static str {
        match self {
            DbKind::Sqlite => "SQLite",
            DbKind::Mysql => "MySQL",
            DbKind::Postgres => "PostgreSQL",
            DbKind::Mongo => "MongoDB",
        }
    }

    pub fn cli(self) -> &'static str {
        match self {
            DbKind::Sqlite => "sqlite3",
            DbKind::Mysql => "mysql",
            DbKind::Postgres => "psql",
            // mongosh 经 sh -c 启动（连接串走环境变量，见 build_cli_args）
            DbKind::Mongo => "mongosh",
        }
    }
}

/// 一次数据库操作的结果。`query` 得到表格，`exec` 得到影响行数。
#[derive(Debug, Clone)]
pub enum DbOutput {
    Table(DataTable),
    /// 影响行数（exec）。SQLite 的 `changes()` 只在有 WHERE 时可靠，
    /// 故这里用 `0` 表示"成功但行数未知"。
    RowsAffected(Option<u64>),
}

/// 执行一条 SQL。`kind` 决定 CLI；`conn` 的语义随 `kind` 不同：
/// - sqlite：`.db` 文件路径
/// - mysql / postgres：`host[:port]/database`，账号密码由 `user`/`password` 提供
///
/// 纯逻辑可单测的部分是"参数拼接"与"输出解析"，真正起进程的路径在
/// `run_query` / `run_exec` 里，测试用假 CLI 脚本替换。
pub struct DbConn {
    pub kind: DbKind,
    pub conn: String,
    pub user: Option<String>,
    pub password: Option<String>,
}

impl DbConn {
    pub fn sqlite(path: &str) -> Self {
        DbConn {
            kind: DbKind::Sqlite,
            conn: path.to_string(),
            user: None,
            password: None,
        }
    }
}

/// 把 CLI 一行输出切成字段。分隔符取 `\x1f`（ASCII 单元分隔符，字段值里几乎
/// 不可能出现），保证带逗号/制表符的数据不被切坏。
const FIELD_SEP: char = '\x1f';
const ROW_SEP: char = '\x1e';

/// 生成让 CLI 用 `FIELD_SEP` / `ROW_SEP` 分隔输出的参数。
fn separator_args(kind: DbKind) -> Vec<String> {
    match kind {
        DbKind::Sqlite => vec![
            "-separator".into(),
            FIELD_SEP.to_string(),
            "-nullvalue".into(),
            "\\N".into(),
        ],
        DbKind::Mysql => vec![
            "--batch".into(),
            "--raw".into(),
            "--column-separator".into(),
            FIELD_SEP.to_string(),
        ],
        DbKind::Postgres => vec![
            "--tuples-only".into(),
            "--no-align".into(),
            "--field-separator".into(),
            FIELD_SEP.to_string(),
            "--record-separator".into(),
            ROW_SEP.to_string(),
            "--pset".into(),
            "null=∅".into(),
        ],
        // Mongo 的参数在 build_mongo_script 里拼，不走这条路
        DbKind::Mongo => vec![],
    }
}

/// 把 `query` 的 CLI 输出解析成 `DataTable`。
///
/// 各 CLI 的行分隔差异较大，这里统一约定：
/// - 输出按行 `\n` 切（psql 已用 `ROW_SEP` 替换了默认换行，见 `separator_args`）
/// - 每行按 `FIELD_SEP` 切字段
/// - 第一行是列名（sqlite/mysql/psql 默认都吐表头，除非显式关掉）
///
/// `has_header` 表示第一行是否为列名。三家里 `-header`/表头行为不一致，
/// 为可靠起见一律强制开表头并让本函数剥离第一行。
pub fn parse_query_output(raw: &str) -> DataTable {
    let mut lines = raw.lines().filter(|l| !l.trim().is_empty());
    let Some(header) = lines.next() else {
        return DataTable::default();
    };
    let columns: Vec<Column> = header
        .split(FIELD_SEP)
        .map(|c| Column::new(c.trim().to_string()))
        .collect();
    let mut table = DataTable::new(columns);
    for line in lines {
        let cells: Vec<Value> = line
            .split(FIELD_SEP)
            .map(|c| {
                let c = c.trim();
                if c == "\\N" || c == "∅" || c.is_empty() {
                    Value::Null
                } else {
                    Value::Str(c.to_string())
                }
            })
            .collect();
        table.push_row(cells);
    }
    table
}

/// 写一份 `0600` 权限的临时文件，返回其路径。用于承载密码（MySQL 的
/// `--defaults-extra-file`），用完由调用方删除。
fn write_secret_file(contents: &str) -> CoreResult<std::path::PathBuf> {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("macrpa-db-{}.cnf", std::process::id()));
    let mut f = std::fs::File::create(&path)
        .map_err(|e| CoreError::Other(format!("创建临时配置失败：{e}")))?;
    f.write_all(contents.as_bytes())
        .map_err(|e| CoreError::Other(format!("写临时配置失败：{e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

/// 组装命令行参数（不含 `sql` 本身）。抽成纯函数方便单测检查密码不进 argv。
///
/// Mongo 特殊：返回的最后一个元素是给 `sh -c` 的**脚本**，里面用
/// `$MACRPA_MONGO_URI` 引用连接串——真正的 URI（含密码）由调用方放进
/// 环境变量。`ps` 只能看到 argv，环境变量不进 argv，密码就藏住了。
pub fn build_cli_args(conn: &DbConn, query_mode: bool) -> CoreResult<Vec<String>> {
    let mut args: Vec<String> = vec![];
    match conn.kind {
        DbKind::Sqlite => {
            args.extend(separator_args(DbKind::Sqlite));
            args.extend(["-header".into()]);
            args.push(conn.conn.clone());
        }
        DbKind::Mysql => {
            args.extend(separator_args(DbKind::Mysql));
            args.push("-N".into()); // 不要列名，我们自己无从可靠判断；解析时不剥表头
            if let Some(u) = &conn.user {
                args.push("-u".into());
                args.push(u.clone());
            }
            // 密码进配置文件，不进 argv
            if let Some(p) = &conn.password {
                let cfg = format!("[client]\npassword=\"{}\"\n", p.replace('\\', "\\\\").replace('"', "\\\""));
                let path = write_secret_file(&cfg)?;
                args.push(format!("--defaults-extra-file={}", path.display()));
            }
            // conn 形如 host[:port]/database
            if let Some((host, db)) = conn.conn.rsplit_once('/') {
                if !db.is_empty() {
                    args.push(db.to_string());
                }
                if !host.is_empty() {
                    args.push("-h".into());
                    args.push(host.to_string());
                }
            }
        }
        DbKind::Postgres => {
            args.extend(separator_args(DbKind::Postgres));
            if let Some(u) = &conn.user {
                args.push("-U".into());
                args.push(u.clone());
            }
            if let Some((host, db)) = conn.conn.rsplit_once('/') {
                if !db.is_empty() {
                    args.push("-d".into());
                    args.push(db.to_string());
                }
                if !host.is_empty() {
                    args.push("-h".into());
                    args.push(host.to_string());
                }
            }
        }
        DbKind::Mongo => {
            // 占位：真正拼 URI 在 build_mongo_script 里（要拿到 sql）
            args.push("__MONGO_SCRIPT__".into());
        }
    }
    // query_mode 目前仅用于语义标注；未来可加 -c / 只读事务等
    let _ = query_mode;
    Ok(args)
}

/// MongoDB 的连接串：`mongodb://[user:pass@]host[:port]/db`。
/// 端口缺省 27017；密码里的 `@` `:` `/` 做百分号转义，不然 URI 解析会切错。
pub fn build_mongo_uri(conn: &DbConn) -> String {
    let (host_part, db) = match conn.conn.rsplit_once('/') {
        Some((h, d)) => (h.to_string(), d.to_string()),
        None => (conn.conn.clone(), String::new()),
    };
    let host_part = if host_part.contains(':') {
        host_part
    } else {
        format!("{host_part}:27017")
    };
    let auth = match (&conn.user, &conn.password) {
        (Some(u), Some(p)) => format!(
            "{}:{}@",
            urlencode(u),
            urlencode(p)
        ),
        (Some(u), None) => format!("{}@", urlencode(u)),
        _ => String::new(),
    };
    if db.is_empty() {
        format!("mongodb://{auth}{host_part}")
    } else {
        format!("mongodb://{auth}{host_part}/{db}")
    }
}

/// URI 保留字符百分号转义（只处理会切坏 URI 解析的那几个，别的不动——
/// 密码通常是可打印字符，全量转义反而在日志里没法肉眼核对）。
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ':' | '@' | '/' | '?' | '#' | '[' | ']' | '%' => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            _ => out.push(c),
        }
    }
    out
}

/// 拼给 `sh -c` 的 mongosh 脚本。连接串经 `$MACRPA_MONGO_URI` 环境变量进来
/// （mongosh 没有独立的密码通道，直接放 argv 会被 `ps` 看见），
/// 所以这里不需要 conn——调用方负责把 URI 放进环境变量。
pub fn build_mongo_script(expr: &str, query_mode: bool) -> CoreResult<String> {
    if expr.contains('\u{0}') {
        return Err(CoreError::Other("Mongo 表达式含非法字符".into()));
    }
    // quiet：去掉 banner；eval：执行表达式。
    // query 模式包一层：游标（find()）先 toArray，结果统一 EJSON 一行输出，
    // 方便按 JSON 解析；exec 模式原样执行（mongosh 会打印结果，成功失败看退出码）。
    let inner = if query_mode {
        format!(
            "const __r = ({expr});\nconst __o = (typeof __r?.toArray === 'function') ? await __r.toArray() : __r;\nconsole.log(EJSON.stringify(__o));"
        )
    } else {
        expr.to_string()
    };
    Ok(format!(
        "exec mongosh \"$MACRPA_MONGO_URI\" --quiet --eval {}",
        sh_quote(&inner)
    ))
}

/// 单引号包一层 sh 安全传参（`'` 拆开转义）。
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 把 mongosh query 吐出的一行 EJSON/JSON 解析成 DataTable。
///
/// 形状约定：
/// - 对象数组：列 = 所有键的并集（按首现顺序），嵌套对象/数组序列化成 JSON 字符串
/// - 标量数组：单列 `value`
/// - 单个对象：一行；标量：一格
/// - 空输出 / 解析失败：空表（mongosh 有时在出错时往 stdout 写提示，
///   这里宁可给空表也不误报——失败主要由退出码判断）
pub fn json_to_table(raw: &str) -> DataTable {
    let raw = raw.trim();
    // mongosh 可能在 JSON 前后带提示行，取第一个 { 或 [ 开始的部分
    let json_part = match raw.find(['{', '[']) {
        Some(i) => &raw[i..],
        None => return DataTable::default(),
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json_part) else {
        return DataTable::default();
    };
    fn scalar_to_cell(v: &serde_json::Value) -> Value {
        match v {
            serde_json::Value::Null => Value::Null,
            serde_json::Value::String(s) => Value::Str(s.clone()),
            serde_json::Value::Bool(b) => Value::Str(b.to_string()),
            serde_json::Value::Number(n) => Value::Str(n.to_string()),
            other => Value::Str(other.to_string()),
        }
    }
    match v {
        serde_json::Value::Array(items) => {
            // 对象数组：收集列
            if items.iter().all(|i| i.is_object()) {
                let mut cols: Vec<String> = Vec::new();
                for it in &items {
                    if let Some(m) = it.as_object() {
                        for k in m.keys() {
                            if !cols.contains(k) {
                                cols.push(k.clone());
                            }
                        }
                    }
                }
                let table = DataTable::new(cols.iter().map(|c| Column::new(c.clone())).collect());
                let mut t = table;
                for it in &items {
                    let m = it.as_object().unwrap();
                    let row: Vec<Value> = cols
                        .iter()
                        .map(|c| m.get(c).map(scalar_to_cell).unwrap_or(Value::Null))
                        .collect();
                    t.push_row(row);
                }
                t
            } else {
                // 标量 / 混合数组
                let mut t = DataTable::new(vec![Column::new("value".to_string())]);
                for it in &items {
                    t.push_row(vec![scalar_to_cell(it)]);
                }
                t
            }
        }
        serde_json::Value::Object(m) => {
            let cols: Vec<Column> = m.keys().map(|k| Column::new(k.clone())).collect();
            let mut t = DataTable::new(cols);
            t.push_row(m.values().map(scalar_to_cell).collect());
            t
        }
        scalar => {
            let mut t = DataTable::new(vec![Column::new("value".to_string())]);
            t.push_row(vec![scalar_to_cell(&scalar)]);
            t
        }
    }
}

/// 跑一条 `query`（SELECT / find 等），返回表格。
///
/// `extra_env` 给 psql 传 `PGPASSWORD`。真正起进程的路径在此，测试用假脚本替换
/// PATH 或直接测 `parse_query_output` / `build_cli_args`。
/// Mongo 走 `sh -c`（连接串在环境变量里），结果按 EJSON → 表格解析。
pub fn run_query(conn: &DbConn, sql: &str) -> CoreResult<DataTable> {
    let mut cmd = build_command(conn, sql, true)?;
    let out = cmd
        .output()
        .map_err(|e| CoreError::Other(format!("无法执行 {}：{e}", conn.kind.cli())))?;
    let _ = cleanup_secret_files();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(CoreError::Other(format!(
            "数据库查询失败（{}）：{}",
            conn.kind.cli(),
            stderr.trim()
        )));
    }
    if conn.kind == DbKind::Mongo {
        return Ok(json_to_table(&String::from_utf8_lossy(&out.stdout)));
    }
    Ok(parse_query_output(&String::from_utf8_lossy(&out.stdout)))
}

/// 跑一条 `exec`（INSERT/UPDATE/DELETE/DDL 等），返回影响行数（CLI 不报错即成功，
/// 行数尽力而为，未知记 `None`）。
pub fn run_exec(conn: &DbConn, sql: &str) -> CoreResult<Option<u64>> {
    let mut cmd = build_command(conn, sql, false)?;
    let out = cmd
        .output()
        .map_err(|e| CoreError::Other(format!("无法执行 {}：{e}", conn.kind.cli())))?;
    cleanup_secret_files();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(CoreError::Other(format!(
            "数据库执行失败（{}）：{}",
            conn.kind.cli(),
            stderr.trim()
        )));
    }
    Ok(None)
}

/// 组装最终要起的那条命令。统一入口，SQL 注入点只有表达式本身，
/// 密码类敏感信息全走环境变量 / 临时文件，不进 argv。
fn build_command(conn: &DbConn, sql: &str, query_mode: bool) -> CoreResult<std::process::Command> {
    if conn.kind == DbKind::Mongo {
        let script = build_mongo_script(sql, query_mode)?;
        let mut cmd = std::process::Command::new("sh");
        cmd.arg("-c").arg(script);
        cmd.env("MACRPA_MONGO_URI", build_mongo_uri(conn));
        return Ok(cmd);
    }
    let args = build_cli_args(conn, query_mode)?;
    let mut cmd = std::process::Command::new(conn.kind.cli());
    cmd.args(&args);
    if conn.kind == DbKind::Sqlite {
        cmd.arg(sql); // sqlite3 支持把 SQL 当位置参数
    } else {
        cmd.arg("-e").arg(sql); // mysql/psql 用 -e 执行 SQL
    }
    if let Some(p) = &conn.password {
        if conn.kind == DbKind::Postgres {
            cmd.env("PGPASSWORD", p);
        }
    }
    Ok(cmd)
}

/// 清理本进程产生的密码临时文件。MySQL 的 `--defaults-extra-file` 会由命令读取，
/// 命令结束后即可删除。
fn cleanup_secret_files() {
    let dir = std::env::temp_dir();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name();
            let s = name.to_string_lossy();
            if s.starts_with("macrpa-db-") && s.ends_with(".cnf") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn parse_query_output_splits_fields_and_rows() {
        let raw = format!("name{FIELD_SEP}price\n键盘{FIELD_SEP}299\n鼠标{FIELD_SEP}129\n");
        let t = parse_query_output(&raw);
        assert_eq!(t.columns.len(), 2);
        assert_eq!(t.columns[0].name, "name");
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.get_by_name(0, "price").and_then(|v| v.as_str()), Some("299"));
    }

    #[test]
    fn parse_query_output_maps_null_markers() {
        let raw = format!("a{FIELD_SEP}b\n1{FIELD_SEP}\\N\n∅{FIELD_SEP}2\n");
        let t = parse_query_output(&raw);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.get(0, 1), Some(&Value::Null));
        assert_eq!(t.get(1, 0), Some(&Value::Null));
    }

    #[test]
    fn parse_query_output_handles_empty() {
        assert!(parse_query_output("").is_empty());
        assert_eq!(parse_query_output("only_header\n").rows.len(), 0);
    }

    #[test]
    fn sqlite_args_keep_password_out_of_argv() {
        let conn = DbConn {
            kind: DbKind::Sqlite,
            conn: "/tmp/a.db".into(),
            user: None,
            password: None,
        };
        let args = build_cli_args(&conn, true).unwrap();
        assert!(args.contains(&"/tmp/a.db".to_string()));
        assert!(!args.iter().any(|a| a.contains("password")));
    }

    #[test]
    fn mysql_args_route_password_through_config_file() {
        let conn = DbConn {
            kind: DbKind::Mysql,
            conn: "127.0.0.1:3306/mydb".into(),
            user: Some("root".into()),
            password: Some("s3cret".into()),
        };
        let args = build_cli_args(&conn, false).unwrap();
        // 密码绝不直接出现在 args 里
        assert!(!args.iter().any(|a| a.contains("s3cret")));
        // 而是落到 --defaults-extra-file
        let cfg = args
            .iter()
            .find(|a| a.starts_with("--defaults-extra-file="))
            .expect("应有配置文件参数");
        let path = cfg.trim_start_matches("--defaults-extra-file=");
        assert!(Path::new(path).exists());
        // 配置内容含密码
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.contains("s3cret"));
        // 清理
        cleanup_secret_files();
    }

    #[test]
    fn postgres_uses_env_not_argv() {
        let conn = DbConn {
            kind: DbKind::Postgres,
            conn: "localhost/mydb".into(),
            user: Some("postgres".into()),
            password: Some("pw".into()),
        };
        let args = build_cli_args(&conn, true).unwrap();
        assert!(!args.iter().any(|a| a.contains("pw")));
        assert!(args.contains(&"-d".to_string()) && args.contains(&"mydb".to_string()));
    }

    // ---------- MongoDB ----------

    fn mongo_conn() -> DbConn {
        DbConn {
            kind: DbKind::Mongo,
            conn: "127.0.0.1:27017/shop".into(),
            user: Some("admin".into()),
            password: Some("p@ss:word".into()),
        }
    }

    #[test]
    fn mongo_uri_encodes_specials_and_defaults_port() {
        let uri = build_mongo_uri(&mongo_conn());
        assert_eq!(
            uri,
            "mongodb://admin:p%40ss%3Aword@127.0.0.1:27017/shop",
            "保留字符要转义"
        );
        // 没写端口 → 默认 27017
        let c = DbConn {
            kind: DbKind::Mongo,
            conn: "localhost/shop".into(),
            user: None,
            password: None,
        };
        assert_eq!(build_mongo_uri(&c), "mongodb://localhost:27017/shop");
        // 只写 host 不写库
        let c2 = DbConn { conn: "h1".into(), ..c };
        assert_eq!(build_mongo_uri(&c2), "mongodb://h1:27017");
    }

    #[test]
    fn mongo_password_never_reaches_argv() {
        let conn = mongo_conn();
        let script = build_mongo_script("db.users.find()", true).unwrap();
        // 脚本（会成为 sh -c 的 argv）里不能出现明文密码
        assert!(!script.contains("p@ss:word"), "{script}");
        assert!(script.contains("$MACRPA_MONGO_URI"), "{script}");
        assert!(script.contains("--quiet"), "{script}");
        // query 模式要包 toArray + EJSON
        assert!(script.contains("toArray"), "{script}");
        assert!(script.contains("EJSON.stringify"), "{script}");
        // exec 模式原样执行
        let exec_script = build_mongo_script("db.users.insertOne({a:1})", false).unwrap();
        assert!(!exec_script.contains("toArray"), "{exec_script}");
        assert!(exec_script.contains("insertOne"), "{exec_script}");
        // 真正的命令：argv（sh -c 脚本）里不能出现明文密码
        let cmd = build_command(&conn, "db.users.find()", true).unwrap();
        let argv: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert!(!argv.iter().any(|a| a.contains("p@ss:word")), "{argv:?}");
        assert!(cmd
            .get_envs()
            .any(|(k, _)| k.to_string_lossy() == "MACRPA_MONGO_URI"));
    }

    #[test]
    fn mongo_json_to_table_shapes() {
        // 对象数组：列 = 键并集
        let t = json_to_table(r#"[{"name":"键盘","price":299},{"name":"鼠标","price":null,"tag":"x"}]"#);
        assert_eq!(t.columns.len(), 3, "键并集：name/price/tag");
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.get_by_name(0, "price").and_then(|v| v.as_str()), Some("299"));
        assert_eq!(t.get_by_name(1, "tag").and_then(|v| v.as_str()), Some("x"));
        assert_eq!(t.get_by_name(0, "tag"), Some(&Value::Null));

        // 标量数组
        let t = json_to_table("[1,2,3]");
        assert_eq!(t.columns[0].name, "value");
        assert_eq!(t.rows.len(), 3);

        // 单对象
        let t = json_to_table(r#"{"acknowledged":true,"insertedId":"u1"}"#);
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.get_by_name(0, "insertedId").and_then(|v| v.as_str()), Some("u1"));

        // 嵌套对象序列化成 JSON 字符串
        let t = json_to_table(r#"[{"_id":{"$oid":"abc"},"n":1}]"#);
        assert_eq!(
            t.get_by_name(0, "_id").and_then(|v| v.as_str()),
            Some(r#"{"$oid":"abc"}"#)
        );

        // 非 JSON（mongosh 报错提示）→ 空表
        assert!(json_to_table("current session terminated").is_empty());
        // 带前缀提示行也能容错
        let t = json_to_table("some notice\n[{\"a\":1}]");
        assert_eq!(t.rows.len(), 1);
    }
}
