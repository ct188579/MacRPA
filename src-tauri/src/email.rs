//! 邮件账号的本机清单。
//!
//! 和插件市场同一套规矩：账号文件（`email-accounts.json`）权限 0600，
//! 界面永远只看得到「有没有密码」，看不到密码本身；密码只有一个去处 ——
//! 拼进临时 curl 配置文件或 stdin 交给 openssl，然后随临时文件一起删掉。
//!
//! 协议与 MIME 组装全在 `macrpa_core::email`：launchd 无头执行也要发信，
//! 那一层如果也实现一份，同一个 bug 要修两遍。

use std::path::{Path, PathBuf};
use std::time::Instant;

use macrpa_core::email::{self, Account, Security, ServerConfig};
use serde::{Deserialize, Serialize};

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("email-accounts.json")
}

pub fn load(data_dir: &Path) -> Vec<Account> {
    let Ok(text) = std::fs::read_to_string(file(data_dir)) else {
        return Vec::new();
    };
    // 单个账号坏掉不该让整页崩掉：能读出来的先用着
    serde_json::from_str::<Vec<Account>>(&text).unwrap_or_default()
}

/// 引擎用的账号表：钥匙串哨兵在这里解析成真值。
/// `load` 保持原文（哨兵不落地成明文），这条是唯一把明文交给外层的出口。
pub fn engine_config(data_dir: &Path) -> Vec<email::Account> {
    load(data_dir)
        .into_iter()
        .map(|mut a| {
            a.smtp.password = crate::keychain::resolve(&a.smtp.password, &format!("email.{}.smtp", a.id));
            if let Some(imap) = a.imap.as_mut() {
                imap.password =
                    crate::keychain::resolve(&imap.password, &format!("email.{}.imap", a.id));
            }
            a
        })
        .collect()
}

/// 秘密写钥匙串、字段落哨兵。密码为空 / 已是哨兵时不动。
fn seal_password(cfg_password: &mut String, key_id: &str) {
    if cfg_password.is_empty() || crate::keychain::is_sentinel(cfg_password) {
        return;
    }
    // 更新失败（钥匙串异常）时保留明文并交由 0600 文件权限兜底：
    // "存不上钥匙串就把密码丢了"比"降级保存"更不可接受
    if crate::keychain::store(key_id, cfg_password).is_ok() {
        *cfg_password = crate::keychain::SENTINEL.to_string();
    }
}

pub fn save(data_dir: &Path, accounts: &[Account]) -> Result<(), String> {
    let path = file(data_dir);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(accounts).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("写入邮箱清单失败：{e}"))?;

    // 里面有授权码/应用密码，等同密码
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

// ---------------------------------------------------------------- 输入 / 视图

#[derive(Debug, Clone, Deserialize)]
pub struct ServerInput {
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    #[serde(default)]
    pub username: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AccountInput {
    /// `Some` = 编辑已有账号；`None` = 新建
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub display_name: String,
    pub smtp: ServerInput,
    /// 留空 = 不修改（编辑时）或留空（新建）
    #[serde(default)]
    pub smtp_password: Option<String>,
    #[serde(default)]
    pub imap: Option<ServerInput>,
    #[serde(default)]
    pub imap_password: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerView {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub security_label: String,
    pub username: String,
    pub has_password: bool,
    /// 生效端口（端口填 0 时由后端算），界面上直接显示
    pub effective_port: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub id: String,
    pub name: String,
    pub email: String,
    pub display_name: String,
    pub smtp: ServerView,
    pub imap: Option<ServerView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EmailView {
    pub accounts: Vec<AccountView>,
    pub presets: Vec<email::Preset>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SideResult {
    pub ok: bool,
    pub ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TestResult {
    /// SMTP 通 = 能发信
    pub smtp: SideResult,
    /// 没配 IMAP 时为空
    pub imap: Option<SideResult>,
}

pub fn view(data_dir: &Path) -> EmailView {
    EmailView {
        accounts: load(data_dir).iter().map(account_view).collect(),
        presets: email::presets(),
    }
}

fn account_view(a: &Account) -> AccountView {
    AccountView {
        id: a.id.clone(),
        name: a.name.clone(),
        email: a.email.clone(),
        display_name: a.display_name.clone(),
        smtp: server_view(&a.smtp, email::Protocol::Smtp),
        imap: a
            .imap
            .as_ref()
            .map(|i| server_view(i, email::Protocol::Imap)),
    }
}

fn server_view(s: &ServerConfig, proto: email::Protocol) -> ServerView {
    ServerView {
        host: s.host.trim().to_string(),
        port: s.port,
        security: s.security,
        security_label: s.security.label().to_string(),
        username: s.username.clone(),
        has_password: !s.password.is_empty(),
        effective_port: s.effective_port(proto),
    }
}

// ---------------------------------------------------------------- 增删改

/// 名字 → id。id 会进流程文件，必须稳定、可读、不含空格。
fn slug(email_addr: &str) -> String {
    let mut out = String::new();
    for ch in email_addr.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if (ch == '@' || ch == '.' || ch == '-' || ch == '_' || ch == '+') && !out.ends_with('-')
        {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "mail".into()
    } else {
        trimmed
    }
}

fn unique_id(accounts: &[Account], base: &str) -> String {
    if !accounts.iter().any(|a| a.id == base) {
        return base.to_string();
    }
    for n in 2..100 {
        let candidate = format!("{base}-{n}");
        if !accounts.iter().any(|a| a.id == candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", accounts.len() + 1)
}

/// 把输入合并成一个完整账号。
///
/// 密码单独传：**空字符串 = 保留原值**。用户打开编辑面板、什么都不改就保存，
/// 不能因为密码框是空的就把已存好的授权码清掉。
pub fn upsert(data_dir: &Path, input: AccountInput) -> Result<Account, String> {
    let mut accounts = load(data_dir);
    let existing = input
        .id
        .as_deref()
        .and_then(|id| accounts.iter().find(|a| a.id == id).cloned());

    let mut acct = Account::new("", input.email.trim());
    acct.name = input.name.trim().to_string();
    acct.display_name = input.display_name.trim().to_string();
    acct.smtp = merge_server(
        &input.smtp,
        input.smtp_password.as_deref(),
        existing.as_ref().map(|a| &a.smtp),
        &acct.email,
        email::Protocol::Smtp,
    )?;
    acct.imap = match &input.imap {
        Some(i) => Some(merge_server(
            i,
            input.imap_password.as_deref(),
            existing.as_ref().and_then(|a| a.imap.as_ref()),
            &acct.email,
            email::Protocol::Imap,
        )?),
        None => None,
    };

    acct.validate().map_err(|e| e.to_string())?;

    acct.id = match existing {
        Some(old) => old.id,
        None => unique_id(&accounts, &slug(&acct.email)),
    };

    // 同一个邮箱地址只能有一个账号：两个账号指向同一个邮箱时，
    // 流程里的「默认账号」到底是谁会变成掷骰子
    if let Some(dup) = accounts
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(&acct.email) && a.id != acct.id)
    {
        return Err(format!("邮箱 {} 已经有账号「{}」了", acct.email, dup.id));
    }

    // 密码进钥匙串、文件落哨兵（在 id 定下来之后：钥匙串账号名要带它）
    seal_password(&mut acct.smtp.password, &format!("email.{}.smtp", acct.id));
    if let Some(imap) = acct.imap.as_mut() {
        seal_password(&mut imap.password, &format!("email.{}.imap", acct.id));
    }

    match accounts.iter().position(|a| a.id == acct.id) {
        Some(i) => accounts[i] = acct.clone(),
        None => accounts.push(acct.clone()),
    }
    save(data_dir, &accounts)?;
    Ok(acct)
}

fn merge_server(
    input: &ServerInput,
    password: Option<&str>,
    existing: Option<&ServerConfig>,
    email_addr: &str,
    proto: email::Protocol,
) -> Result<ServerConfig, String> {
    let host = input.host.trim().to_string();
    // 只填了 host 的常见场景：用户名默认就是邮箱地址
    let username = if input.username.trim().is_empty() {
        email_addr.trim().to_string()
    } else {
        input.username.trim().to_string()
    };

    let mut cfg = ServerConfig {
        host,
        port: input.port,
        security: input.security,
        username,
        password: String::new(),
    };

    let provided = password.unwrap_or("").to_string();
    cfg.password = if !provided.is_empty() {
        provided
    } else {
        existing.map(|e| e.password.clone()).unwrap_or_default()
    };

    cfg.validate(proto).map_err(|e| e.to_string())?;
    if cfg.password.is_empty() {
        return Err(format!(
            "{} 的密码/授权码不能为空",
            match proto {
                email::Protocol::Smtp => "SMTP",
                email::Protocol::Imap => "IMAP",
            }
        ));
    }
    Ok(cfg)
}

pub fn remove(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut accounts = load(data_dir);
    let before = accounts.len();
    // 钥匙串条目跟着账号走：留着就是孤儿秘密
    crate::keychain::delete(&format!("email.{id}.smtp"));
    crate::keychain::delete(&format!("email.{id}.imap"));
    accounts.retain(|a| a.id != id);
    if accounts.len() == before {
        return Err(format!("没有 id 为 {id} 的账号"));
    }
    save(data_dir, &accounts)
}

// ---------------------------------------------------------------- 连接测试

/// 分别探 SMTP / IMAP。两边独立报告：只配了发信的账号，
/// IMAP 那一格就该是"没配置"，而不是整条测试失败。
pub fn test(data_dir: &Path, id: &str) -> Result<TestResult, String> {
    let acct = load(data_dir)
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("没有 id 为 {id} 的账号"))?;

    let t0 = Instant::now();
    let smtp = match email::test_smtp(&acct, 20) {
        Ok(()) => SideResult {
            ok: true,
            ms: t0.elapsed().as_millis() as u64,
            message: format!(
                "已连上 {}:{} 并完成登录",
                acct.smtp.host.trim(),
                acct.smtp.effective_port(email::Protocol::Smtp)
            ),
        },
        Err(e) => SideResult {
            ok: false,
            ms: t0.elapsed().as_millis() as u64,
            message: e.to_string(),
        },
    };

    let imap = acct.imap.as_ref().map(|cfg| {
        let t = Instant::now();
        match email::test_imap(&acct, 20) {
            Ok(()) => SideResult {
                ok: true,
                ms: t.elapsed().as_millis() as u64,
                message: format!(
                    "已连上 {}:{} 并打开收件箱",
                    cfg.host.trim(),
                    cfg.effective_port(email::Protocol::Imap)
                ),
            },
            Err(e) => SideResult {
                ok: false,
                ms: t.elapsed().as_millis() as u64,
                message: e.to_string(),
            },
        }
    });

    Ok(TestResult { smtp, imap })
}

/// 真发一封测试信。连接测试只能证明"登录成功"，
/// 真正容易翻车的是 From 与服务商要求不一致、被判垃圾邮件这些，
/// 只有发出去才看得见。
pub fn send_test(data_dir: &Path, id: &str, to: &str) -> Result<String, String> {
    // 测试连接要真的发信：必须用解析过钥匙串哨兵的那份
    let acct = engine_config(data_dir)
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("没有 id 为 {id} 的账号"))?;
    let to: Vec<String> = if to.trim().is_empty() {
        vec![acct.email.clone()]
    } else {
        email::parse_recipients(to).map_err(|e| e.to_string())?
    };

    let msg = email::Message {
        to,
        cc: Vec::new(),
        subject: "MacRPA 测试邮件".into(),
        body: format!(
            "这是一封来自 MacRPA 的测试邮件。\n\n发件账号：{}\n发信时间：{}\n\n收到这封邮件说明 SMTP 配置可用。",
            acct.email,
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
        ),
        html: false,
        attachments: Vec::new(),
    };
    email::send(&acct, &msg, 30).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-mail-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn input(email_addr: &str) -> AccountInput {
        AccountInput {
            id: None,
            name: "工作".into(),
            email: email_addr.into(),
            display_name: "张三".into(),
            smtp: ServerInput {
                host: "smtp.qq.com".into(),
                port: 465,
                security: Security::Ssl,
                username: String::new(),
            },
            smtp_password: Some("auth-code".into()),
            imap: Some(ServerInput {
                host: "imap.qq.com".into(),
                port: 993,
                security: Security::Ssl,
                username: String::new(),
            }),
            imap_password: Some("auth-code".into()),
        }
    }

    #[test]
    fn create_fills_username_from_email() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        let a = upsert(&dir, input("me@qq.com")).unwrap();
        assert_eq!(a.smtp.username, "me@qq.com");
        assert_eq!(a.imap.unwrap().username, "me@qq.com");
        assert_eq!(a.id, "me-qq-com");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn blank_password_keeps_the_stored_one() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        let a = upsert(&dir, input("me@qq.com")).unwrap();
        let mut edit = input("me@qq.com");
        edit.id = Some(a.id.clone());
        edit.smtp_password = Some(String::new());
        edit.imap_password = None;
        let b = upsert(&dir, edit).unwrap();
        // 文件里是钥匙串哨兵；引擎侧解析后仍是原值
        assert_eq!(b.smtp.password, crate::keychain::SENTINEL);
        assert_eq!(b.imap.as_ref().unwrap().password, crate::keychain::SENTINEL);
        let resolved = engine_config(&dir)
            .into_iter()
            .find(|x| x.id == b.id)
            .expect("刚存的账号必须找得到");
        assert_eq!(resolved.smtp.password, "auth-code");
        assert_eq!(resolved.imap.unwrap().password, "auth-code");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn view_never_exposes_passwords() {
        let dir = tmp();
        upsert(&dir, input("me@qq.com")).unwrap();
        let json = serde_json::to_string(&view(&dir)).unwrap();
        assert!(!json.contains("auth-code"), "视图里不能有密码：{json}");
        assert!(json.contains("\"has_password\":true"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn duplicate_address_is_rejected() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        upsert(&dir, input("me@qq.com")).unwrap();
        let mut again = input("ME@QQ.COM");
        again.smtp_password = Some("x".into());
        again.imap_password = Some("x".into());
        let err = upsert(&dir, again).unwrap_err();
        assert!(err.contains("已经有账号"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn second_account_gets_a_unique_id() {
        let dir = tmp();
        // 同名邮箱不同地址：id 前缀会撞上
        let a = upsert(&dir, input("me@qq.com")).unwrap();
        let mut b = input("me@163.com");
        b.smtp_password = Some("x".into());
        b.imap_password = Some("x".into());
        let c = upsert(&dir, b).unwrap();
        assert_ne!(a.id, c.id);
        assert_eq!(load(&dir).len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn imap_is_optional() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        let mut i = input("me@qq.com");
        i.imap = None;
        let a = upsert(&dir, i).unwrap();
        assert!(a.imap.is_none());
        assert!(view(&dir).accounts[0].imap.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn host_with_port_is_rejected_with_a_clear_message() {
        let dir = tmp();
        let mut i = input("me@qq.com");
        i.smtp.host = "smtp.qq.com:465".into();
        let err = upsert(&dir, i).unwrap_err();
        assert!(err.contains("不要带端口"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_password_is_an_error_on_create() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        let mut i = input("me@qq.com");
        i.smtp_password = None;
        let err = upsert(&dir, i).unwrap_err();
        assert!(err.contains("SMTP"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn accounts_file_is_private() {
        let _kc = crate::keychain::test_lock();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tmp();
            upsert(&dir, input("me@qq.com")).unwrap();
            let mode = std::fs::metadata(file(&dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn remove_reports_missing_id() {
        let _kc = crate::keychain::test_lock();
        let dir = tmp();
        assert!(remove(&dir, "nope").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
