//! 流程工作目录：把「我的模板」做成真正的文件目录。
//!
//! 以前流程一律扁平落在 `数据目录/flows/` 下，文件名是 `flow-xxxxxxxx.json`，
//! 界面上只能看到一个平铺列表。用户提出"想像代码编辑器那样按文件夹组织、
//! 放在我自己指定的目录里"——那就让**磁盘结构成为唯一真相**：
//!
//! - 界面上的树 = `root` 下的真实目录，不另存一份索引；
//! - 每个流程就是一个 `.json` 文件，文件名跟随流程名（改名时同步重命名）；
//! - 换目录时**复制**过去而不是移动，原文件保留，选错了还能回去。
//!
//! 为什么不用「流程里加一个 folder 字段」：那样目录只是界面上的假象，
//! 用户在访达里看到的还是一堆平铺文件，备份 / git / 手动改名都对不上。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use macrpa_core::flow::Flow;
use macrpa_core::paths;
use serde::{Deserialize, Serialize};

/// 递归扫描的最大深度。
///
/// 用户可能误把 `~/Documents` 整个选成工作目录，那里躺着几千个嵌套文件夹；
/// 没有上限的话打开界面就会卡住。
const MAX_DEPTH: usize = 12;

/// 最多扫多少项。目录树每渲染一次就扫一遍，误选了大目录时这个上限
/// 保证最坏情况也只是"显示不全"，而不是整个界面卡死。
const MAX_ENTRIES: usize = 4000;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Config {
    root: Option<String>,
}

/// 扫描到的一项（目录或流程文件）。`rel` 是相对 `root` 的路径，用 `/` 分隔。
#[derive(Debug, Clone)]
pub struct Entry {
    pub rel: String,
    pub is_dir: bool,
}

pub struct Workspace {
    root: Mutex<PathBuf>,
    /// 流程 id → 文件绝对路径。加载时填，保存 / 移动时维护。
    ///
    /// 没有它就只能"按 id 猜文件名"，而文件名现在是用户可见的流程名。
    paths: Mutex<HashMap<String, PathBuf>>,
    config_path: PathBuf,
    /// 数据目录下的默认位置，用于「恢复默认目录」。
    default_root: PathBuf,
}

impl Workspace {
    pub fn new(data_dir: &Path) -> Self {
        let config_path = data_dir.join("workspace.json");
        let default_root = data_dir.join("flows");
        let root = read_config(&config_path)
            .and_then(|c| c.root)
            .map(PathBuf::from)
            // 目录被删掉 / 移动走了就退回默认：否则界面会永远空着，
            // 用户根本不知道是"配置指向了一个不存在的地方"
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| default_root.clone());
        let _ = std::fs::create_dir_all(&root);
        Self {
            root: Mutex::new(root),
            paths: Mutex::new(HashMap::new()),
            config_path,
            default_root,
        }
    }

    pub fn root(&self) -> PathBuf {
        self.root.lock().unwrap().clone()
    }

    pub fn default_root(&self) -> PathBuf {
        self.default_root.clone()
    }

    /// id → 绝对路径的快照。目录树要用它把文件对回流程。
    pub fn paths(&self) -> HashMap<String, PathBuf> {
        self.paths.lock().unwrap().clone()
    }

    // ------------------------------------------------------------ 扫描 / 加载

    pub fn scan(&self) -> Vec<Entry> {
        walk(&self.root(), "", 0)
    }

    /// 读回全部流程并登记它们的文件路径。
    ///
    /// 解析失败的文件不报错、直接跳过：用户完全可能在目录里放一个自制的
    /// 备份或半成品 JSON，一条坏文件不该让整个流程库打不开。
    pub fn load(&self) -> Vec<Flow> {
        let root = self.root();
        let mut out: Vec<Flow> = Vec::new();
        let mut paths = HashMap::new();

        for e in self.scan() {
            if e.is_dir {
                continue;
            }
            let path = root.join(&e.rel);
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            match serde_json::from_str::<Flow>(&text) {
                Ok(f) => {
                    // 同一个流程被复制进两个文件夹时，只认第一个：
                    // 两份同名同 id 的流程会让保存 / 运行指向随机的一个
                    if paths.contains_key(&f.id) {
                        tracing::warn!("流程 id {} 重复出现，已跳过 {:?}", f.id, path);
                        continue;
                    }
                    paths.insert(f.id.clone(), path);
                    out.push(f);
                }
                Err(err) => tracing::warn!("流程文件 {:?} 解析失败: {err}", path),
            }
        }

        *self.paths.lock().unwrap() = paths;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    // ------------------------------------------------------------ 写

    /// 落盘。已有文件就原地写；流程改名时顺手把文件也改名。
    pub fn save(&self, flow: &Flow) -> Result<PathBuf, String> {
        let json = serde_json::to_string_pretty(flow).map_err(|e| e.to_string())?;
        let current = self.paths.lock().unwrap().get(&flow.id).cloned();

        let path = match current {
            Some(p) => {
                let desired = p.with_file_name(format!("{}.json", sanitize_file_name(&flow.name)));
                // 只在目标名空着时才改名：同目录下已有同名文件就保持原样，
                // 免得把另一条流程的文件覆盖掉
                if desired != p && !desired.exists() && std::fs::rename(&p, &desired).is_ok() {
                    self.bind(&flow.id, &desired);
                    desired
                } else {
                    p
                }
            }
            None => {
                let path = unique_path(&self.root(), &sanitize_file_name(&flow.name));
                self.bind(&flow.id, &path);
                path
            }
        };

        std::fs::write(&path, json).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
        Ok(path)
    }

    /// 在指定文件夹里存一条**新**流程（id 还没登记过）。
    ///
    /// 和 `save` 分开：`save` 只认识已登记的流程，新流程一律落在根目录；
    /// 「在这个文件夹里新建工作流」需要落到底。
    pub fn save_new_in(&self, flow: &Flow, dir_rel: &str) -> Result<PathBuf, String> {
        let dir = self.root().join(dir_rel);
        if !dir.is_dir() {
            return Err(format!("目标文件夹不存在：{dir_rel}"));
        }
        let path = unique_path(&dir, &sanitize_file_name(&flow.name));
        let json = serde_json::to_string_pretty(flow).map_err(|e| e.to_string())?;
        self.bind(&flow.id, &path);
        std::fs::write(&path, json).map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
        Ok(path)
    }

    /// AI 生成的流程落到工作目录里。
    ///
    /// `hint` 是模型给的位置提示（可能来自用户原话，也可能是它自己编的
    /// `~/Desktop/xxx.json`）。规则只有一条：**文件一定落在工作目录内**。
    /// 左侧目录树就是 `root` 的真实结构，写到外面用户根本看不见，
    /// 就会变成"AI 说建好了，其实哪儿都没有"。
    ///
    /// 所以 `hint` 只用来决定**子文件夹**：
    /// - 相对路径（`报表/日报.json`）→ `root/报表/`
    /// - 工作目录内的绝对路径 → 按相对路径算
    /// - 工作目录外的绝对路径 → 丢掉目录、落到根，并在返回值里说明改写
    ///
    /// 文件名始终跟随流程名（与 [`save_new_in`](Self::save_new_in) 一致，
    /// 改名时文件跟着改名）。返回 `(实际路径, 改写说明)`，第二个值只有
    /// 发生了改写才有内容。
    pub fn save_ai_flow(
        &self,
        flow: &Flow,
        hint: Option<&str>,
    ) -> Result<(PathBuf, Option<String>), String> {
        let root = self.root();
        let root_str = root.to_string_lossy().trim_end_matches('/').to_string();
        let mut note = None;

        let mut dir_rel = String::new();
        if let Some(raw) = hint.map(str::trim).filter(|h| !h.is_empty()) {
            let expanded = paths::expand_tilde(raw);
            let rel = if expanded.starts_with('/') {
                // 前缀比对必须带上分隔符，否则 `flows2/` 会被当成 `flows/`
                match expanded.strip_prefix(root_str.as_str()) {
                    Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                        rest.trim_start_matches('/').to_string()
                    }
                    _ => {
                        note = Some(format!("「{raw}」不在工作目录内，已改存到工作目录里"));
                        String::new()
                    }
                }
            } else {
                expanded.trim_start_matches("./").to_string()
            };

            // 最后一段带扩展名 = 文件名，只取它前面的目录；
            // 不带扩展名说明模型给的是文件夹（"放到报表里"），整段都算目录
            let rel = rel.trim_end_matches('/');
            let last = rel.rsplit('/').next().unwrap_or("");
            let dir_part = if !last.contains('.') {
                rel
            } else {
                rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
            };
            dir_rel = dir_part
                .split('/')
                .filter(|s| !s.is_empty() && *s != "." && *s != "..")
                .collect::<Vec<_>>()
                .join("/");
        }

        // 模型说"放到 报表 里"时那层目录通常还不存在，顺手建出来
        if !dir_rel.is_empty() {
            std::fs::create_dir_all(root.join(&dir_rel))
                .map_err(|e| format!("建文件夹「{dir_rel}」失败：{e}"))?;
        }
        let path = self.save_new_in(flow, &dir_rel)?;
        Ok((path, note))
    }

    /// 只改文件名，不动内容。
    ///
    /// 目标同名时**报错**而不是像 `save` 那样默默保留原名：用户明确点了
    /// 「重命名」，悄悄没改会让人以为操作丢了。
    pub fn rename_file(&self, id: &str, new_name: &str) -> Result<PathBuf, String> {
        let current = self
            .paths
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("找不到流程 {id} 对应的文件"))?;
        let stem = sanitize_file_name(new_name);
        let desired = current.with_file_name(format!("{stem}.json"));
        if desired == current {
            return Ok(current);
        }
        if desired.exists() {
            return Err(format!("已经有叫「{stem}」的流程了"));
        }
        std::fs::rename(&current, &desired).map_err(|e| format!("重命名失败：{e}"))?;
        self.bind(id, &desired);
        Ok(desired)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let path = self.paths.lock().unwrap().remove(id);
        if let Some(p) = path {
            if p.exists() {
                std::fs::remove_file(&p)
                    .map_err(|e| format!("删除 {} 失败：{e}", p.display()))?;
            }
        }
        Ok(())
    }

    pub fn bind(&self, id: &str, path: &Path) {
        self.paths
            .lock()
            .unwrap()
            .insert(id.to_string(), path.to_path_buf());
    }

    // ------------------------------------------------------------ 目录操作

    /// 把流程移进某个子目录。`dir_rel` 为空串 = 移到根目录。
    pub fn move_to(&self, id: &str, dir_rel: &str) -> Result<PathBuf, String> {
        let src = self
            .paths
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("找不到流程 {id} 对应的文件"))?;

        let dir = self.root().join(dir_rel);
        if !dir.is_dir() {
            return Err(format!("目标文件夹不存在：{dir_rel}"));
        }

        let file = src
            .file_name()
            .ok_or_else(|| "源文件路径不合法".to_string())?
            .to_os_string();
        let mut dest = dir.join(&file);
        // 目标里已有同名文件就加序号，**绝不覆盖**
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("flow")
            .to_string();
        let mut n = 2;
        while dest.exists() && dest != src {
            dest = dir.join(format!("{stem}-{n}.json"));
            n += 1;
        }

        if dest != src {
            std::fs::rename(&src, &dest).map_err(|e| format!("移动失败：{e}"))?;
        }
        self.bind(id, &dest);
        Ok(dest)
    }

    /// 新建文件夹，返回它的相对路径。
    pub fn create_dir(&self, parent_rel: &str, name: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("文件夹名不能为空".into());
        }
        if name.contains('/') || name.contains(':') || name.starts_with('.') {
            return Err("文件夹名里不能有 / : 或以 . 开头".into());
        }
        let rel = if parent_rel.is_empty() {
            name.to_string()
        } else {
            format!("{parent_rel}/{name}")
        };
        let path = self.root().join(&rel);
        if path.exists() {
            return Err(format!("「{name}」已经存在"));
        }
        std::fs::create_dir_all(&path).map_err(|e| format!("创建文件夹失败：{e}"))?;
        Ok(rel)
    }

    /// 重命名文件夹，返回新的相对路径。
    ///
    /// 登记表里落在旧目录下的文件要一起改路径——否则保存时会以为文件在
    /// 一个已经不存在的目录里。
    pub fn rename_dir(&self, rel: &str, new_name: &str) -> Result<String, String> {
        let new_name = new_name.trim();
        if rel.is_empty() {
            return Err("不能重命名工作目录本身".into());
        }
        if new_name.is_empty() {
            return Err("文件夹名不能为空".into());
        }
        if new_name.contains('/') || new_name.contains(':') || new_name.starts_with('.') {
            return Err("文件夹名里不能有 / : 或以 . 开头".into());
        }

        let parent = rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        let new_rel = if parent.is_empty() {
            new_name.to_string()
        } else {
            format!("{parent}/{new_name}")
        };
        if new_rel == rel {
            return Ok(new_rel);
        }

        let src = self.root().join(rel);
        let dst = self.root().join(&new_rel);
        if !src.is_dir() {
            return Err(format!("文件夹不存在：{rel}"));
        }
        if dst.exists() {
            return Err(format!("「{new_name}」已经存在"));
        }
        std::fs::rename(&src, &dst).map_err(|e| format!("重命名失败：{e}"))?;

        let mut paths = self.paths.lock().unwrap();
        for p in paths.values_mut() {
            // 先取成拥有权的相对路径再赋值：临时借用会活到 if let 结束
            let rest = p.strip_prefix(&src).map(|r| r.to_path_buf());
            if let Ok(rest) = rest {
                *p = dst.join(rest);
            }
        }
        drop(paths);
        Ok(new_rel)
    }

    /// 删除文件夹。非空且没要求递归时**明确报错**，不替用户做决定。
    pub fn remove_dir(&self, rel: &str, recursive: bool) -> Result<usize, String> {
        if rel.is_empty() {
            return Err("不能删除工作目录本身".into());
        }
        let path = self.root().join(rel);
        if !path.is_dir() {
            return Err(format!("文件夹不存在：{rel}"));
        }
        let prefix = format!("{rel}/");
        let inside: Vec<Entry> = self
            .scan()
            .into_iter()
            .filter(|e| !e.is_dir && e.rel.starts_with(&prefix))
            .collect();

        if !inside.is_empty() && !recursive {
            return Err(format!("「{rel}」里还有 {} 条流程", inside.len()));
        }

        // 先按路径反查 id 再删文件：否则内存里会留下指向已删文件的流程
        let paths = self.paths.lock().unwrap().clone();
        let mut removed = 0;
        for (id, p) in &paths {
            if inside.iter().any(|e| &self.root().join(&e.rel) == p) {
                self.paths.lock().unwrap().remove(id);
                let _ = std::fs::remove_file(p);
                removed += 1;
            }
        }
        std::fs::remove_dir_all(&path).map_err(|e| format!("删除文件夹失败：{e}"))?;
        Ok(removed)
    }

    // ------------------------------------------------------------ 根目录

    /// 切换工作目录。返回 (复制过去的流程数, 跳过数)。
    ///
    /// 用复制而不是移动：选错目录是最容易发生的事，一旦移动走了，
    /// 用户得自己去访达里翻回来。原文件保留，代价只是多占几十 KB。
    /// 复制时保留原来的文件夹层级，否则"整理好的分类"换台机器就散了。
    pub fn set_root(&self, new_root: &Path) -> Result<(usize, usize), String> {
        let new_root = absolute(new_root);
        std::fs::create_dir_all(&new_root).map_err(|e| format!("创建目录失败：{e}"))?;

        let old_root = self.root();
        let existing_ids = ids_under(&new_root);
        let current = self.paths.lock().unwrap().clone();
        let mut copied = 0;
        let mut skipped = 0;

        for (id, src) in &current {
            if src.starts_with(&new_root) {
                continue; // 已经在目标目录里
            }
            if existing_ids.contains(id) {
                skipped += 1;
                continue;
            }

            // 能算出相对路径就按原样重建子目录；算不出来（文件在别处）就放根下
            let dest = match src.strip_prefix(&old_root).ok() {
                Some(rel) => {
                    let dest = new_root.join(rel);
                    if let Some(dir) = dest.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    if dest.exists() {
                        let stem = src
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("flow");
                        unique_path(dest.parent().unwrap_or(&new_root), stem)
                    } else {
                        dest
                    }
                }
                None => {
                    let stem = src
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("flow-{id}"));
                    unique_path(&new_root, &stem)
                }
            };

            match std::fs::copy(src, &dest) {
                Ok(_) => copied += 1,
                Err(e) => tracing::warn!("复制 {:?} 失败: {e}", src),
            }
        }

        *self.root.lock().unwrap() = new_root.clone();
        self.write_config(&new_root);
        Ok((copied, skipped))
    }

    fn write_config(&self, root: &Path) {
        let cfg = Config {
            root: Some(root.to_string_lossy().to_string()),
        };
        if let Ok(text) = serde_json::to_string_pretty(&cfg) {
            if let Some(dir) = self.config_path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&self.config_path, text) {
                tracing::warn!("写入工作目录配置失败: {e}");
            }
        }
    }
}

// ---------------------------------------------------------------- 自由函数

fn read_config(path: &Path) -> Option<Config> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// 递归收集目录下的目录与 `.json` 文件（相对 `dir`）。
fn walk(dir: &Path, prefix: &str, depth: usize) -> Vec<Entry> {
    let mut out = Vec::new();
    walk_into(dir, prefix, depth, &mut out);
    out
}

fn walk_into(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<Entry>) {
    if depth > MAX_DEPTH || out.len() >= MAX_ENTRIES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        // 跳过隐藏文件：.DS_Store 之类既不是流程也不该出现在树里
        if name.starts_with('.') {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let path = e.path();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            out.push(Entry {
                rel: rel.clone(),
                is_dir: true,
            });
            walk_into(&path, &rel, depth + 1, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
            out.push(Entry { rel, is_dir: false });
        }
    }
}

/// 某个目录里已经存在的流程 id（用于换目录时避免重复导入）。
fn ids_under(root: &Path) -> Vec<String> {
    walk(root, "", 0)
        .into_iter()
        .filter(|e| !e.is_dir)
        .filter_map(|e| std::fs::read_to_string(root.join(&e.rel)).ok())
        .filter_map(|t| serde_json::from_str::<Flow>(&t).ok())
        .map(|f| f.id)
        .collect()
}

/// `~/xxx` 这类用户输入要先展开，`set_root` 里 `create_dir_all` 才不会建出
/// 一个名字字面量是 `~` 的目录。
fn absolute(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    p.to_path_buf()
}

fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.json"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem}-{n}.json"));
        n += 1;
    }
    p
}

/// 文件名清洗：`/` `:` 这类字符在 Finder 里要么非法要么会被改写。
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t' => '-',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "flow".into()
    } else {
        // 太长的名字在访达里会被截断，也容易撞到 255 字节上限
        trimmed.chars().take(80).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn demo(id: &str, name: &str) -> Flow {
        let mut f = Flow::new(id, name);
        f.add_node(macrpa_core::flow::Node::new(
            "start",
            "开始",
            macrpa_core::flow::NodeKind::SetVar {
                name: "v".into(),
                value: macrpa_core::value::Value::from(""),
            },
        ));
        f
    }

    #[test]
    fn save_then_load_roundtrip() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "登录微信")).unwrap();

        let ws2 = Workspace::new(&dir);
        let flows = ws2.load();
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].name, "登录微信");
        // 文件名跟随流程名，用户打开访达能看懂
        assert!(ws2.root().join("登录微信.json").exists());
    }

    #[test]
    fn ai_flow_lands_in_workspace_subfolder() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        // 模型/用户只说"放到报表里"，那层文件夹还不存在
        let (path, note) = ws.save_ai_flow(&demo("ai", "月报汇总"), Some("报表")).unwrap();
        assert_eq!(path, ws.root().join("报表/月报汇总.json"));
        assert!(path.exists());
        assert!(note.is_none(), "在工作目录内不该有改写说明");
        assert_eq!(ws.paths()["ai"], path, "必须登记 id → 路径，树里才对得上号");
    }

    #[test]
    fn ai_flow_pulls_outside_path_back_into_workspace() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        // 模型编了一个桌面路径：文件不能被写到工作目录外面去，否则左侧树里没有
        let desktop = std::env::temp_dir().join("macrpa-desktop-a.json");
        let hint = desktop.to_string_lossy().to_string();
        let (path, note) = ws.save_ai_flow(&demo("ai", "外卖"), Some(&hint)).unwrap();

        assert_eq!(path, ws.root().join("外卖.json"));
        assert!(!desktop.exists(), "工作目录外的文件不能真的被写出来");
        assert!(note.unwrap().contains("不在工作目录内"));
    }

    #[test]
    fn ai_flow_cannot_escape_with_dotdot() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        let (path, _) = ws.save_ai_flow(&demo("ai", "越界"), Some("../evil/a.json")).unwrap();
        // `..` 段被丢掉，落点仍然在工作目录里面
        assert_eq!(path, ws.root().join("evil/越界.json"));
        assert!(path.starts_with(ws.root()), "不能写到工作目录外面");
    }


    #[test]
    fn rename_renames_file() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        let mut f = demo("a", "旧名字");
        ws.save(&f).unwrap();

        f.name = "新名字".into();
        ws.save(&f).unwrap();

        assert!(ws.root().join("新名字.json").exists());
        assert!(!ws.root().join("旧名字.json").exists());
        assert_eq!(Workspace::new(&dir).load().len(), 1);
    }

    #[test]
    fn folder_move_and_scan() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        let f = demo("a", "巡检");
        ws.save(&f).unwrap();
        let rel = ws.create_dir("", "运维").unwrap();
        assert_eq!(rel, "运维");

        ws.move_to("a", &rel).unwrap();
        assert!(ws.root().join("运维/巡检.json").exists());
        assert_eq!(ws.load().len(), 1);
        assert_eq!(ws.paths()["a"], ws.root().join("运维/巡检.json"));
    }

    #[test]
    fn move_never_overwrites() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "同名")).unwrap();
        ws.save(&demo("b", "同名")).unwrap();
        let rel = ws.create_dir("", "归档").unwrap();

        ws.move_to("a", &rel).unwrap();
        ws.move_to("b", &rel).unwrap();

        let files: Vec<_> = walk(&ws.root().join("归档"), "", 0)
            .into_iter()
            .map(|e| e.rel)
            .collect();
        assert_eq!(files.len(), 2, "同名的两条流程都要保留: {files:?}");
    }

    #[test]
    fn remove_dir_refuses_when_not_empty() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "x")).unwrap();
        let rel = ws.create_dir("", "F").unwrap();
        ws.move_to("a", &rel).unwrap();

        assert!(ws.remove_dir(&rel, false).is_err());
        assert_eq!(ws.remove_dir(&rel, true).unwrap(), 1);
        assert!(ws.load().is_empty());
        assert!(!ws.root().join(&rel).exists());
    }

    #[test]
    fn set_root_copies_and_keeps_originals() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "保留")).unwrap();
        let old = ws.root();

        let new = tmp().join("工作区");
        let (copied, skipped) = ws.set_root(&new).unwrap();
        assert_eq!((copied, skipped), (1, 0));
        assert!(old.join("保留.json").exists(), "原文件必须留着");
        assert!(new.join("保留.json").exists());
        assert_eq!(ws.load().len(), 1);
        // 配置能持久化，下次启动还在新目录
        assert_eq!(Workspace::new(&dir).root(), new);
    }

    #[test]
    fn set_root_keeps_folder_structure() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "巡检")).unwrap();
        let outer = ws.create_dir("", "运维").unwrap();
        let inner = ws.create_dir(&outer, "每日").unwrap();
        ws.move_to("a", &inner).unwrap();

        let new = tmp().join("新工作区");
        ws.set_root(&new).unwrap();
        assert!(
            new.join("运维/每日/巡检.json").exists(),
            "整理好的分类不该在换目录时被拍平"
        );
        assert_eq!(ws.load().len(), 1);
    }

    #[test]
    fn broken_json_is_skipped() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "好的")).unwrap();
        std::fs::write(ws.root().join("坏文件.json"), "{ not json").unwrap();
        assert_eq!(ws.load().len(), 1);
    }

    #[test]
    fn rename_file_moves_and_rebinds() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "旧名")).unwrap();

        ws.rename_file("a", "新名").unwrap();
        assert!(ws.root().join("新名.json").exists());
        assert!(!ws.root().join("旧名.json").exists());
        // 登记表跟着走，否则下次保存会写到已经不存在的位置
        assert_eq!(ws.paths()["a"], ws.root().join("新名.json"));
    }

    #[test]
    fn rename_file_refuses_duplicate() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "甲")).unwrap();
        ws.save(&demo("b", "乙")).unwrap();

        assert!(ws.rename_file("a", "乙").is_err());
        assert!(ws.root().join("甲.json").exists(), "失败时不能动原文件");
    }

    #[test]
    fn save_new_in_subfolder() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        let rel = ws.create_dir("", "运维").unwrap();
        let f = demo("n", "新建的");
        ws.save_new_in(&f, &rel).unwrap();

        assert!(ws.root().join("运维/新建的.json").exists());
        assert!(!ws.root().join("新建的.json").exists(), "不该同时落在根上");
        assert_eq!(ws.load().len(), 1);
    }

    #[test]
    fn rename_dir_rebinds_children() {
        let dir = tmp();
        let ws = Workspace::new(&dir);
        ws.save(&demo("a", "巡检")).unwrap();
        let rel = ws.create_dir("", "旧目录").unwrap();
        ws.move_to("a", &rel).unwrap();

        let new_rel = ws.rename_dir(&rel, "新目录").unwrap();
        assert_eq!(new_rel, "新目录");
        assert!(ws.root().join("新目录/巡检.json").exists());
        assert_eq!(ws.paths()["a"], ws.root().join("新目录/巡检.json"));
        // 改名后还能正常保存（路径没断）
        let mut f = ws.load().remove(0);
        f.description = "改一下".into();
        ws.save(&f).unwrap();
        assert!(ws.root().join("新目录/巡检.json").exists());
    }

    #[test]
    fn sanitize_strips_separators() {
        assert_eq!(sanitize_file_name("a/b:c"), "a-b-c");
        assert_eq!(sanitize_file_name("   "), "flow");
    }
}
