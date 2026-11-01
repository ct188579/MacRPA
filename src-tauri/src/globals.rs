//! 全局环境变量：跨流程共享的 `$变量`。
//!
//! 为什么需要它：同一条 API Key、同一个下载目录、同一个「当前月份」，
//! 往往被十几条流程引用。以前只能在每条流程里各放一个 `set_var`，
//! 改一次要挨个流程改；现在存一份，所有流程启动时就带上。
//!
//! 存储与 AI Key 同一套规矩：
//! - 放 `data_dir/globals.json`，权限 0600（值里经常是 token / 账号）；
//! - **不进流程文件**，分享 / 导出流程不会把它带出去；
//! - 流程里的 `set_var` 可以覆盖同名变量——全局只是初值，不是常量。
//!
//! 命名限制与表达式引擎保持一致：字母 / 数字 / 下划线（含中文），
//! 因为 `$name` 会被词法分析成标识符；带 `-`、`.`、空格的变量名在流程里根本取不到。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use macrpa_core::value::Value;
use serde::{Deserialize, Serialize};

/// 一条流程最多能带多少个全局变量。给个上限是为了防手滑粘贴一万行，
/// 而不是真的有人会用到这么多。
const MAX_VARS: usize = 200;
const MAX_NAME_LEN: usize = 64;
const MAX_VALUE_LEN: usize = 20_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GlobalVars {
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("globals.json")
}

/// 读全局变量。文件不存在 / 内容坏了都返回空表——
/// 一个坏掉的配置文件不该让所有流程都跑不起来。
pub fn load(data_dir: &Path) -> GlobalVars {
    let Ok(text) = std::fs::read_to_string(file(data_dir)) else {
        return GlobalVars::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 校验并落盘。返回清洗后的结果（去掉了空行、trim 了名字），
/// 界面直接用返回值刷新，避免"存了但显示的还是旧值"。
pub fn save(data_dir: &Path, vars: &BTreeMap<String, String>) -> Result<GlobalVars, String> {
    let clean = sanitize(vars)?;
    let path = file(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(&GlobalVars { vars: clean.clone() })
        .map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入全局变量失败：{e}"))?;

    // 值里常放 token：不给同机其他用户读
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(GlobalVars { vars: clean })
}

/// 给引擎的初值。空名 / 非法名在保存时已经挡掉，这里再跳过一次做兜底。
pub fn values(data_dir: &Path) -> HashMap<String, Value> {
    load(data_dir)
        .vars
        .into_iter()
        .filter(|(k, _)| !k.trim().is_empty())
        .map(|(k, v)| (k, Value::Str(v)))
        .collect()
}

/// 清洗 + 校验。空名字的行直接丢掉（界面上新增一行还没填名字是常态），
/// 重名 / 非法字符则明确报错——静默覆盖会让用户以为值丢了。
fn sanitize(vars: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (raw_name, raw_value) in vars {
        let name = raw_name.trim();
        if name.is_empty() {
            continue;
        }
        if name.chars().count() > MAX_NAME_LEN {
            return Err(format!("变量名太长（上限 {MAX_NAME_LEN} 字符）：{}", short(name)));
        }
        if !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            return Err(format!(
                "变量名「{}」只能用字母、数字、下划线（中文也可以）；\
                 `$变量` 里出现 - . 空格 等符号会取不到值",
                short(name)
            ));
        }
        if name.chars().next().is_some_and(|c| c.is_numeric()) {
            return Err(format!("变量名「{}」不能以数字开头", short(name)));
        }
        if raw_value.chars().count() > MAX_VALUE_LEN {
            return Err(format!("变量「{name}」的值太长（上限 {MAX_VALUE_LEN} 字符）"));
        }
        if out.insert(name.to_string(), raw_value.clone()).is_some() {
            return Err(format!("变量名「{name}」重复了"));
        }
    }
    if out.len() > MAX_VARS {
        return Err(format!("全局变量最多 {MAX_VARS} 个，当前 {}", out.len()));
    }
    Ok(out)
}

fn short(s: &str) -> String {
    if s.chars().count() > 24 {
        format!("{}…", s.chars().take(24).collect::<String>())
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-globals-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn roundtrip_keeps_values() {
        let dir = tmp();
        save(&dir, &map(&[("API_KEY", "sk-1"), ("下载目录", "/tmp/out")])).unwrap();
        let g = load(&dir);
        assert_eq!(g.vars.get("API_KEY").map(String::as_str), Some("sk-1"));
        assert_eq!(g.vars.get("下载目录").map(String::as_str), Some("/tmp/out"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn values_are_strings_for_the_engine() {
        let dir = tmp();
        save(&dir, &map(&[("月份", "2026-10")])).unwrap();
        let v = values(&dir);
        assert_eq!(v.get("月份"), Some(&Value::Str("2026-10".into())));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn blank_names_are_dropped_not_errors() {
        let dir = tmp();
        let saved = save(&dir, &map(&[("", "x"), ("  ", "y"), ("ok", "1")])).unwrap();
        assert_eq!(saved.vars.len(), 1);
        assert!(saved.vars.contains_key("ok"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn names_are_trimmed() {
        let dir = tmp();
        let saved = save(&dir, &map(&[("  token  ", "abc")])).unwrap();
        assert!(saved.vars.contains_key("token"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn invalid_names_are_rejected() {
        let dir = tmp();
        for bad in ["a-b", "a.b", "a b", "1abc", "$x"] {
            let err = save(&dir, &map(&[(bad, "v")])).unwrap_err();
            assert!(err.contains("变量名"), "{bad} 应该被拒绝：{err}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn duplicate_after_trim_is_rejected() {
        let dir = tmp();
        let err = save(&dir, &map(&[("token", "1"), (" token ", "2")])).unwrap_err();
        assert!(err.contains("重复"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_file_falls_back_to_empty() {
        let dir = tmp();
        std::fs::write(file(&dir), "{ not json").unwrap();
        assert!(load(&dir).vars.is_empty());
        assert!(values(&dir).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_is_not_world_readable() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tmp();
            save(&dir, &map(&[("token", "secret")])).unwrap();
            let mode = std::fs::metadata(file(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "值里可能有 token，必须是 0600");
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}
