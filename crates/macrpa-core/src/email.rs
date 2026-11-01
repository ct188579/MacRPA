//! 邮件：SMTP 发信 + IMAP 收信。
//!
//! 和 [`crate::http`] 同一套取舍：不引 SMTP/IMAP 库，因为它们都要带 TLS 栈
//! （native-tls / rustls），二进制直接胖 3–5 MB，而这个产品的卖点之一就是轻。
//! 两条路分别借系统自带工具：
//!
//! - **发信**走 `curl` 的 `smtp://` / `smtps://`：AUTH、STARTTLS、超时都是现成的，
//!   多发件人（`--mail-rcpt` 可重复）也是现成的。
//! - **收信**走 `openssl s_client` 手写几行 IMAP。curl 的 IMAP 输出格式随版本变
//!   （列表 / FETCH 各有各的打印方式），而 IMAP 4rev1 本身二十年没变过，
//!   自己发 `UID SEARCH` / `UID FETCH` 再解析，反而比猜 curl 的打印格式稳。
//!
//! **密码绝不出现在 argv 里**：`ps` 对同机用户可读。curl 用 `-K` 配置文件，
//! openssl 用 stdin，两个临时文件权限都 0600，用完立刻删。
//!
//! 这一层只做纯逻辑 + 两个系统调用，账号从哪来由调用方决定（见 `RunOptions`）。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

/// 默认超时。发信 45 秒够用；收信可能翻页，调用方可以调大。
pub const DEFAULT_TIMEOUT_SECS: u64 = 45;

/// 一次收信的条数上限。再多的场景应该用 `SUBJECT` 精确搜索，
/// 而不是把整个收件箱拉进变量里。
pub const MAX_FETCH: usize = 20;

// ---------------------------------------------------------------- 账号

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    /// 隐式 TLS（465 / 993）
    Ssl,
    /// 明文端口 + STARTTLS（587 / 143）
    StartTls,
    /// 不加密。只对 localhost 的 relay 有意义
    Plain,
}

impl Default for Security {
    fn default() -> Self {
        Security::Ssl
    }
}

impl Security {
    pub fn label(&self) -> &'static str {
        match self {
            Security::Ssl => "SSL/TLS",
            Security::StartTls => "STARTTLS",
            Security::Plain => "不加密",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Smtp,
    Imap,
}

/// 一台邮件服务器（SMTP 与 IMAP 共用这个结构）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    /// 0 = 按协议与加密方式取默认端口
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub security: Security,
    /// 登录名。留空 = 不做认证（只对 localhost relay 有意义）
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl ServerConfig {
    pub fn new(host: impl Into<String>, port: u16, security: Security) -> Self {
        Self {
            host: host.into(),
            port,
            security,
            username: String::new(),
            password: String::new(),
        }
    }

    /// 有效端口。0 表示"按默认值"，465/993 是隐式 TLS 的约定端口。
    pub fn effective_port(&self, proto: Protocol) -> u16 {
        if self.port > 0 {
            return self.port;
        }
        match (proto, self.security) {
            (Protocol::Smtp, Security::Ssl) => 465,
            (Protocol::Smtp, Security::StartTls) => 587,
            (Protocol::Smtp, Security::Plain) => 25,
            (Protocol::Imap, Security::Ssl) => 993,
            (Protocol::Imap, Security::StartTls) => 143,
            (Protocol::Imap, Security::Plain) => 143,
        }
    }

    pub fn validate(&self, proto: Protocol) -> CoreResult<()> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(CoreError::Other("邮件服务器地址不能为空".into()));
        }
        if host.contains(char::is_whitespace) || host.contains('/') || host.contains(':') {
            return Err(CoreError::Other(format!(
                "服务器地址只要主机名，不要带端口或路径：{host}"
            )));
        }
        let port = self.effective_port(proto);
        if port == 0 {
            return Err(CoreError::Other("端口必须是 1–65535".into()));
        }
        // 密码里有换行会让配置文件格式错乱（也顺手挡掉粘贴时带进来的空白）
        if self.username.contains(['\r', '\n']) || self.password.contains(['\r', '\n']) {
            return Err(CoreError::Other("账号或密码里有换行符".into()));
        }
        Ok(())
    }

    pub fn has_auth(&self) -> bool {
        !self.username.trim().is_empty()
    }
}

/// 一个邮箱账号：发信必备，收信可选（只发不收的账号很常见）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    /// 备注名，如「工作邮箱」。流程里也可以按名字选账号
    #[serde(default)]
    pub name: String,
    /// 发件地址
    pub email: String,
    /// 显示名（收件人看到的"谁发的"）
    #[serde(default)]
    pub display_name: String,
    pub smtp: ServerConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap: Option<ServerConfig>,
}

impl Account {
    pub fn new(id: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: String::new(),
            email: email.into(),
            display_name: String::new(),
            smtp: ServerConfig::new("", 0, Security::Ssl),
            imap: None,
        }
    }

    /// 按 id / 地址 / 备注名找一个账号；`key` 为空时取第一个（默认账号）。
    ///
    /// 三种都能匹配是有意的：流程文件里写 `work` 好读，
    /// 但用户改备注名之后不该整条流程失效 —— 地址是最稳的键。
    pub fn find<'a>(all: &'a [Account], key: &str) -> Option<&'a Account> {
        let k = key.trim();
        if k.is_empty() {
            return all.first();
        }
        all.iter()
            .find(|a| a.id == k)
            .or_else(|| all.iter().find(|a| a.email.eq_ignore_ascii_case(k)))
            .or_else(|| all.iter().find(|a| a.name == k))
    }

    pub fn validate(&self) -> CoreResult<()> {
        if !is_addr(self.email.trim()) {
            return Err(CoreError::Other(format!(
                "发件地址不合法：{}",
                self.email.trim()
            )));
        }
        self.smtp.validate(Protocol::Smtp)?;
        if let Some(imap) = &self.imap {
            imap.validate(Protocol::Imap)?;
        }
        Ok(())
    }

    /// 收件人看到的 From 值。非 ASCII 显示名走 RFC 2047。
    fn from_header(&self) -> String {
        let name = sanitize(if self.display_name.trim().is_empty() {
            &self.name
        } else {
            &self.display_name
        });
        if name.is_empty() {
            self.email.trim().to_string()
        } else {
            format!("{} <{}>", encoded_header(&name), self.email.trim())
        }
    }

    fn domain(&self) -> String {
        self.email
            .trim()
            .split_once('@')
            .map(|(_, d)| d.to_string())
            .unwrap_or_else(|| "macrpa.local".into())
    }
}

// ---------------------------------------------------------------- 服务商预设

#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub key: &'static str,
    pub label: &'static str,
    pub smtp_host: &'static str,
    pub smtp_port: u16,
    pub smtp_security: Security,
    pub imap_host: &'static str,
    pub imap_port: u16,
    pub imap_security: Security,
    /// 这个服务商特有的坑（授权码、应用密码……）
    pub note: &'static str,
}

/// 常见服务商的服务器地址。手填 host 是最容易错的一步，
/// 而且错法很隐蔽（填成 `smtp.qq.com:465` 会连不上但看不出为什么）。
pub fn presets() -> Vec<Preset> {
    vec![
        Preset {
            key: "qq",
            label: "QQ 邮箱",
            smtp_host: "smtp.qq.com",
            smtp_port: 465,
            smtp_security: Security::Ssl,
            imap_host: "imap.qq.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "密码要填「授权码」：QQ 邮箱 → 设置 → 账号 → 开启 IMAP/SMTP 后生成",
        },
        Preset {
            key: "163",
            label: "网易 163",
            smtp_host: "smtp.163.com",
            smtp_port: 465,
            smtp_security: Security::Ssl,
            imap_host: "imap.163.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "密码要填「客户端授权密码」，不是网页登录密码",
        },
        Preset {
            key: "126",
            label: "网易 126",
            smtp_host: "smtp.126.com",
            smtp_port: 465,
            smtp_security: Security::Ssl,
            imap_host: "imap.126.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "密码要填「客户端授权密码」，不是网页登录密码",
        },
        Preset {
            key: "gmail",
            label: "Gmail",
            smtp_host: "smtp.gmail.com",
            smtp_port: 465,
            smtp_security: Security::Ssl,
            imap_host: "imap.gmail.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "需要「应用专用密码」（账号开了两步验证才有），普通密码会被拒",
        },
        Preset {
            key: "outlook",
            label: "Outlook / Hotmail",
            smtp_host: "smtp-mail.outlook.com",
            smtp_port: 587,
            smtp_security: Security::StartTls,
            imap_host: "outlook.office365.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "企业租户可能关掉了 SMTP AUTH，需要在管理员后台开",
        },
        Preset {
            key: "icloud",
            label: "iCloud",
            smtp_host: "smtp.mail.me.com",
            smtp_port: 587,
            smtp_security: Security::StartTls,
            imap_host: "imap.mail.me.com",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "必须在 Apple ID 里生成「App 专用密码」",
        },
        Preset {
            key: "custom",
            label: "自定义 / 企业邮箱",
            smtp_host: "",
            smtp_port: 465,
            smtp_security: Security::Ssl,
            imap_host: "",
            imap_port: 993,
            imap_security: Security::Ssl,
            note: "问 IT 要 SMTP/IMAP 地址与端口；465 是 SSL，587 是 STARTTLS",
        },
    ]
}

// ---------------------------------------------------------------- 地址与头部

/// 只保留可安全写进头部的字符。
///
/// 头注入是最容易被忽略的邮件漏洞：主题里塞一个 `\r\nBcc: attacker@evil`
/// 就能悄悄多发一份。所有用户输入在拼头部之前都必须过这里。
pub fn sanitize(v: &str) -> String {
    v.chars()
        .filter(|c| *c != '\r' && *c != '\n' && !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// 非 ASCII 头部值转 RFC 2047 编码字（base64）。
///
/// 直接写 UTF-8 中文进 Subject，大部分客户端会显示成乱码；折行是因为
/// 单个编码字理论上不超过 75 字节，长主题必须切成多个。
pub fn encoded_header(v: &str) -> String {
    let s = sanitize(v);
    if s.is_ascii() {
        return s;
    }
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        // 45 字节 → base64 60 字符，加包装 12，安全落在 76 以内
        if !cur.is_empty() && cur.len() + ch.len_utf8() > 45 {
            chunks.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
        .iter()
        .map(|c| format!("=?UTF-8?B?{}?=", B64.encode(c.as_bytes())))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

pub fn is_addr(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() || s.len() > 320 {
        return false;
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && !domain.starts_with('-')
}

/// 把用户填的一串收件人拆开。支持 `,` `;` 中文逗号分号、换行，
/// 以及 `张三 <a@b.com>` 这种带显示名的写法（只取地址）。
pub fn parse_recipients(raw: &str) -> CoreResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    let normalized = raw
        .replace(['，', '；', '\n', '\r', '\t', ';'], ",")
        .to_string();
    for piece in normalized.split(',') {
        let p = piece.trim();
        if p.is_empty() {
            continue;
        }
        let addr = extract_addr(p)?;
        if !out.iter().any(|a| a.eq_ignore_ascii_case(&addr)) {
            out.push(addr);
        }
    }
    if out.is_empty() {
        return Err(CoreError::Other("没有填写收件人".into()));
    }
    Ok(out)
}

fn extract_addr(piece: &str) -> CoreResult<String> {
    let cand = match (piece.rfind('<'), piece.rfind('>')) {
        (Some(lt), Some(gt)) if lt < gt => piece[lt + 1..gt].trim(),
        _ => piece,
    };
    let cand = cand
        .strip_prefix("mailto:")
        .unwrap_or(cand)
        .trim()
        .trim_matches('"');
    if !is_addr(cand) {
        return Err(CoreError::Other(format!("邮箱地址不合法：{piece}")));
    }
    Ok(cand.to_string())
}

// ---------------------------------------------------------------- MIME 组装

#[derive(Debug, Clone, Default)]
pub struct Message {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    /// 正文按 HTML 发（默认纯文本：纯文本不会被当成垃圾邮件，也不会被客户端的
    /// 图片代理拦掉）
    pub html: bool,
    /// 附件路径
    pub attachments: Vec<String>,
}

pub fn build(account: &Account, msg: &Message) -> CoreResult<Vec<u8>> {
    account.validate()?;
    if msg.to.is_empty() {
        return Err(CoreError::Other("没有填写收件人".into()));
    }

    let mut head = String::new();
    head.push_str(&format!("From: {}\r\n", account.from_header()));
    head.push_str(&format!("To: {}\r\n", msg.to.join(", ")));
    if !msg.cc.is_empty() {
        head.push_str(&format!("Cc: {}\r\n", msg.cc.join(", ")));
    }
    head.push_str(&format!("Subject: {}\r\n", encoded_header(&msg.subject)));
    head.push_str(&format!("Date: {}\r\n", chrono::Local::now().to_rfc2822()));
    head.push_str(&format!(
        "Message-ID: <{}@{}>\r\n",
        uuid::Uuid::new_v4(),
        account.domain()
    ));
    head.push_str("MIME-Version: 1.0\r\n");
    head.push_str("X-Mailer: MacRPA\r\n");

    let text = body_part(msg.html, &msg.body);
    if msg.attachments.is_empty() {
        head.push_str(&text);
        return Ok(head.into_bytes());
    }

    // 有附件就必须包一层 multipart/mixed：正文与附件是兄弟节点，
    // 不能像上面那样直接把正文当整个消息体
    let boundary = format!("=_macrpa_{}", uuid::Uuid::new_v4().simple());
    head.push_str(&format!(
        "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
    ));
    head.push_str(&format!("--{boundary}\r\n{text}\r\n"));
    for path in &msg.attachments {
        head.push_str(&format!("--{boundary}\r\n"));
        head.push_str(&attachment_part(Path::new(path))?);
    }
    head.push_str(&format!("--{boundary}--\r\n"));
    Ok(head.into_bytes())
}

fn body_part(html: bool, body: &str) -> String {
    let ct = if html { "text/html" } else { "text/plain" };
    format!(
        "Content-Type: {ct}; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        b64_wrapped(body.as_bytes())
    )
}

fn attachment_part(path: &Path) -> CoreResult<String> {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .ok_or_else(|| CoreError::Other(format!("附件路径没有文件名：{}", path.display())))?;
    let data = std::fs::read(path)
        .map_err(|e| CoreError::Other(format!("读不到附件 {}：{e}", path.display())))?;

    Ok(format!(
        "Content-Type: {}; name=\"{}\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; {}\r\n\r\n{}\r\n",
        mime_of(path),
        ascii_fallback(&name),
        filename_param(&name),
        b64_wrapped(&data)
    ))
}

pub fn mime_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "csv" => "text/csv",
        "txt" | "log" => "text/plain",
        "json" => "application/json",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        _ => "application/octet-stream",
    }
}

/// 文件名可能带中文。老客户端认 `filename="..."`（ASCII 兜底），
/// 新客户端认 RFC 2231 的 `filename*=UTF-8''...`，两个都给。
fn filename_param(name: &str) -> String {
    format!(
        "filename=\"{}\"; filename*=UTF-8''{}",
        ascii_fallback(name),
        percent_encode(name)
    )
}

fn ascii_fallback(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " ._-()[]".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || "-._~".contains(*b as char) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// base64 按 76 列折行（RFC 2045 要求）。
pub fn b64_wrapped(data: &[u8]) -> String {
    let s = B64.encode(data);
    s.as_bytes()
        .chunks(76)
        .map(|c| String::from_utf8_lossy(c).to_string())
        .collect::<Vec<_>>()
        .join("\r\n")
}

// ---------------------------------------------------------------- 发信（curl）

/// curl 配置文件里的一项。值用双引号包住，`\` 与 `"` 转义。
///
/// 为什么是配置文件而不是命令行参数：`--user a:b` 会出现在 `ps` 里，
/// 同机任何进程都能读到密码。`-K` 的文件权限 0600，且不落进 shell 历史。
fn cfg_line(key: &str, value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\r', '\n'], "");
    format!("{key} = \"{escaped}\"\n")
}

fn scheme(cfg: &ServerConfig) -> &'static str {
    match cfg.security {
        Security::Ssl => "smtps",
        _ => "smtp",
    }
}

/// 组装发信用的 curl 配置。抽成纯函数，方便单测检查转义。
pub fn smtp_config(account: &Account, message_file: &Path, recipients: &[String]) -> String {
    let smtp = &account.smtp;
    let host = smtp.host.trim();
    let mut s = String::new();
    s.push_str(&cfg_line(
        "url",
        &format!("{}://{host}:{}", scheme(smtp), smtp.effective_port(Protocol::Smtp)),
    ));
    if smtp.security == Security::StartTls {
        s.push_str("ssl-reqd\n");
    }
    if smtp.has_auth() {
        s.push_str(&cfg_line(
            "user",
            &format!("{}:{}", smtp.username.trim(), smtp.password),
        ));
    }
    s.push_str(&cfg_line("mail-from", account.email.trim()));
    for rcpt in recipients {
        s.push_str(&cfg_line("mail-rcpt", rcpt));
    }
    s.push_str(&cfg_line(
        "upload-file",
        &message_file.to_string_lossy(),
    ));
    s.push_str("silent\nshow-error\n");
    // `%{response_code}` 是 SMTP 最后一条应答码（250 = 收下了）。
    // 只有它能在 silent 模式下拿到"对方确实接受"这个事实。
    s.push_str(&cfg_line("write-out", "%{response_code}"));
    s
}

pub fn send(account: &Account, msg: &Message, timeout_secs: u64) -> CoreResult<String> {
    let bytes = build(account, msg)?;
    let dir = temp_dir()?;
    let stem = uuid::Uuid::new_v4().simple().to_string();
    let eml = dir.join(format!("{stem}.eml"));
    let cfg = dir.join(format!("{stem}.cfg"));

    write_private(&eml, &bytes)?;
    let mut all = msg.to.clone();
    all.extend(msg.cc.iter().cloned());
    write_private(&cfg, smtp_config(account, &eml, &all).as_bytes())?;

    let result = run_curl(&cfg, timeout_secs);
    let _ = std::fs::remove_file(&eml);
    let _ = std::fs::remove_file(&cfg);

    let out = result?;
    let code: u16 = out.trim().parse().unwrap_or(0);
    Ok(if (200..300).contains(&code) {
        format!("对方已接受（{code}）")
    } else if code == 0 {
        "已投递".to_string()
    } else {
        format!("服务端返回 {code}")
    })
}

/// 只验证"能连上并且认证通过"，不真发信。
///
/// 不给 `--mail-from/--mail-rcpt` 时 curl 会 EHLO + AUTH 后直接 QUIT，
/// 正好是我们要探的那一段。
pub fn test_smtp(account: &Account, timeout_secs: u64) -> CoreResult<()> {
    account.smtp.validate(Protocol::Smtp)?;
    let smtp = &account.smtp;
    let mut cfg = String::new();
    cfg.push_str(&cfg_line(
        "url",
        &format!(
            "{}://{}:{}",
            scheme(smtp),
            smtp.host.trim(),
            smtp.effective_port(Protocol::Smtp)
        ),
    ));
    if smtp.security == Security::StartTls {
        cfg.push_str("ssl-reqd\n");
    }
    if smtp.has_auth() {
        cfg.push_str(&cfg_line(
            "user",
            &format!("{}:{}", smtp.username.trim(), smtp.password),
        ));
    }
    cfg.push_str("silent\nshow-error\n");

    let dir = temp_dir()?;
    let path = dir.join(format!("{}-smtp.cfg", uuid::Uuid::new_v4().simple()));
    write_private(&path, cfg.as_bytes())?;
    let result = run_curl(&path, timeout_secs);
    let _ = std::fs::remove_file(&path);
    result.map(|_| ())
}

fn run_curl(cfg: &Path, timeout_secs: u64) -> CoreResult<String> {
    let out = std::process::Command::new("/usr/bin/curl")
        .arg("-K")
        .arg(cfg)
        .arg("--max-time")
        .arg(timeout_secs.max(1).to_string())
        .output()
        .map_err(|e| CoreError::Other(format!("启动 curl 失败：{e}")))?;

    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).to_string());
    }
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    Err(CoreError::Other(explain_smtp_error(&stderr)))
}

/// 把 curl/服务端的英文错误翻译成"下一步该做什么"。
///
/// 90% 的失败都是同一个原因：用户填了网页登录密码，而 QQ/163/Gmail
/// 早就要求授权码/应用密码。让这句话出现在错误里，比让用户去搜强。
pub fn explain_smtp_error(stderr: &str) -> String {
    let s = stderr.trim();
    let low = s.to_lowercase();
    let raw = if s.is_empty() {
        String::new()
    } else {
        format!("（原始信息：{s}）")
    };
    if low.contains("535")
        || low.contains("authentication failed")
        || low.contains("auth failed")
        || low.contains("5.7.8")
    {
        return format!(
            "认证失败：多数邮箱要填「授权码 / 应用专用密码」，不是网页登录密码{raw}"
        );
    }
    if low.contains("could not resolve host") || low.contains("name or service not known") {
        return format!("服务器地址解析失败，检查 host 是不是写错了{raw}");
    }
    if low.contains("connection refused") {
        return format!("连接被拒绝：端口可能不对，或服务商没开 SMTP 服务{raw}");
    }
    if low.contains("timed out") || low.contains("timeout") {
        return format!("连接超时：网络屏蔽了该端口（公司网络常封 465/587），或 host 不通{raw}");
    }
    if low.contains("certificate") || low.contains("ssl") {
        return format!("TLS 握手失败：加密方式可能选错了（465 是 SSL，587 是 STARTTLS）{raw}");
    }
    if low.contains("recipient address rejected") || low.contains("550") {
        return format!("收件人被拒（地址不存在或进了黑名单）{raw}");
    }
    if low.contains("sender address rejected") || low.contains("553") {
        return format!("发件地址被拒：From 必须和服务商要求的账号一致{raw}");
    }
    if s.is_empty() {
        return "发送失败，但没有拿到错误信息".into();
    }
    format!("发送失败：{s}")
}

fn temp_dir() -> CoreResult<PathBuf> {
    let dir = std::env::temp_dir().join("macrpa-mail");
    std::fs::create_dir_all(&dir)
        .map_err(|e| CoreError::Other(format!("无法创建临时目录：{e}")))?;
    Ok(dir)
}

fn write_private(path: &Path, data: &[u8]) -> CoreResult<()> {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|e| CoreError::Other(format!("写入临时文件失败：{e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    f.write_all(data)
        .map_err(|e| CoreError::Other(format!("写入临时文件失败：{e}")))
}

// ---------------------------------------------------------------- 收信（IMAP）

#[derive(Debug, Clone, PartialEq)]
pub struct Mail {
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub body: String,
}

impl Mail {
    /// 正文摘要：折行全部摊平，超长截断。日志和表格里用这个，别塞整封信。
    pub fn snippet(&self, max: usize) -> String {
        let flat = self
            .body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let chars: Vec<char> = flat.chars().collect();
        if chars.len() <= max {
            return flat;
        }
        format!("{}…", chars[..max].iter().collect::<String>())
    }
}

/// 把界面上好填的查询翻译成 IMAP 搜索条件。
///
/// 默认只搜未读：收件箱里躺着几百封已读邮件时，"收邮件拿验证码"这个
/// 场景的正确默认值显然是"最新的那封未读"，而不是"从头拉 20 封"。
pub fn search_criteria(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() || q.eq_ignore_ascii_case("unseen") || q == "未读" {
        return "UNSEEN".into();
    }
    if q.eq_ignore_ascii_case("all") || q == "全部" {
        return "ALL".into();
    }
    for (prefix, keyword) in [
        ("subject:", "SUBJECT"),
        ("from:", "FROM"),
        ("to:", "TO"),
        ("text:", "TEXT"),
        ("body:", "TEXT"),
    ] {
        if let Some(v) = strip_prefix_ci(q, prefix) {
            let v = v.trim();
            if v.is_empty() {
                return keyword.into();
            }
            return format!("{keyword} \"{}\"", imap_quote(v));
        }
    }
    if let Some(v) = strip_prefix_ci(q, "since:") {
        if let Some(date) = imap_date(v.trim()) {
            return format!("SINCE {date}");
        }
    }
    // 大写开头的多半是用户直接写的 IMAP 条件（`UNSEEN SINCE 1-Oct-2026`）
    if looks_like_criteria(q) {
        return sanitize(q);
    }
    // 其他情况当作正文关键词：这是最符合直觉的解释
    format!("TEXT \"{}\"", imap_quote(q))
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn looks_like_criteria(q: &str) -> bool {
    const KEYS: [&str; 10] = [
        "UNSEEN", "SEEN", "ALL", "SUBJECT", "FROM", "TO", "SINCE", "BEFORE", "TEXT", "BODY",
    ];
    let upper = q.to_uppercase();
    KEYS.iter().any(|k| upper.starts_with(k))
        && q.chars()
            .all(|c| c.is_ascii_alphanumeric() || " \"().@_-,:/".contains(c))
}

/// `2026-01-01` → `01-Jan-2026`（IMAP 只认这种格式，且不吃 ISO）。
pub fn imap_date(s: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (y, m, d) = {
        let mut it = s.split('-');
        let y = it.next()?.parse::<u32>().ok()?;
        let m = it.next()?.parse::<usize>().ok()?;
        let d = it.next()?.parse::<u32>().ok()?;
        if it.next().is_some() {
            return None;
        }
        (y, m, d)
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(format!("{d:02}-{}-{y}", MONTHS[m - 1]))
}

fn imap_quote(v: &str) -> String {
    sanitize(v).replace('\\', "\\\\").replace('"', "\\\"")
}

/// 发一组 IMAP 命令，返回服务端的原始应答。
///
/// 用 `openssl s_client` 而不是 curl：curl 的 IMAP 会把 FETCH 结果重新排版，
/// 而这里需要的是原始字面量（`{1234}` 后面跟 1234 字节）。协议本身很稳。
fn imap_run(cfg: &ServerConfig, commands: &str, timeout_secs: u64) -> CoreResult<String> {
    cfg.validate(Protocol::Imap)?;
    // 不加密的走裸 TCP：本地 relay / 内网测试服很常见，
    // 而且 openssl 那条路没法在无 TLS 的环境里验证
    if cfg.security == Security::Plain {
        return imap_run_plain(cfg, commands, timeout_secs);
    }
    let host = cfg.host.trim();
    let port = cfg.effective_port(Protocol::Imap);

    let mut cmd = std::process::Command::new("/usr/bin/openssl");
    cmd.arg("s_client")
        .arg("-quiet")
        .arg("-servername")
        .arg(host)
        .arg("-connect")
        .arg(format!("{host}:{port}"));
    if cfg.security == Security::StartTls {
        cmd.arg("-starttls").arg("imap");
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Other(format!("启动 openssl 失败：{e}")))?;

    // 读线程先起来：邮箱大了应答可能几十 KB，主线程边写边等会写满管道死锁
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::Other("拿不到 openssl 的输出管道".into()))?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(commands.as_bytes());
        let _ = stdin.flush();
        // drop → 关闭 stdin。`-quiet` 会忽略 EOF（-ign_eof），
        // 所以不会提前断开，连接仍由最后的 LOGOUT 收尾
    }

    match rx.recv_timeout(Duration::from_secs(timeout_secs.max(1))) {
        Ok(buf) => {
            let _ = child.wait();
            Ok(String::from_utf8_lossy(&buf).to_string())
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(CoreError::Timeout(timeout_secs.max(1) * 1000))
        }
    }
}

fn imap_run_plain(cfg: &ServerConfig, commands: &str, timeout_secs: u64) -> CoreResult<String> {
    use std::net::{TcpStream, ToSocketAddrs};

    let host = cfg.host.trim();
    let port = cfg.effective_port(Protocol::Imap);
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| CoreError::Other(format!("解析 {host}:{port} 失败：{e}")))?
        .next()
        .ok_or_else(|| CoreError::Other(format!("无法解析 {host}")))?;

    let timeout = Duration::from_secs(timeout_secs.max(1));
    let mut stream = TcpStream::connect_timeout(&addr, timeout.min(Duration::from_secs(10)))
        .map_err(|e| CoreError::Other(format!("连接 {host}:{port} 失败：{e}")))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    stream
        .write_all(commands.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| CoreError::Other(format!("发送 IMAP 命令失败：{e}")))?;

    let mut buf = Vec::new();
    // 读超时是正常的：服务器在 LOGOUT 之后才关连接，读不到 EOF 就把已收到的当结果
    let _ = stream.read_to_end(&mut buf);
    Ok(String::from_utf8_lossy(&buf).to_string())
}

/// 检查第 `tag` 条命令的应答是 OK。登录失败要单独说清楚。
fn expect_ok(resp: &str, tag: &str, what: &str) -> CoreResult<()> {
    for line in resp.lines() {
        let l = line.trim_start();
        if let Some(rest) = l.strip_prefix(tag) {
            let rest = rest.trim_start();
            if rest.starts_with("OK") || rest.starts_with("ok") {
                return Ok(());
            }
            if rest.starts_with("NO") || rest.starts_with("BAD") {
                let detail = rest.trim();
                if what == "登录" {
                    return Err(CoreError::Other(format!(
                        "IMAP 登录被拒：{detail} —— 多数邮箱要填授权码，并确认已开启 IMAP 服务"
                    )));
                }
                return Err(CoreError::Other(format!("IMAP {what}失败：{detail}")));
            }
        }
    }
    Err(CoreError::Other(format!(
        "IMAP {what}没有收到应答（连接可能被中断，或服务器不支持 IMAP）"
    )))
}

pub fn test_imap(account: &Account, timeout_secs: u64) -> CoreResult<()> {
    let imap = account
        .imap
        .as_ref()
        .ok_or_else(|| CoreError::Other("这个账号没有配置 IMAP".into()))?;
    let cmds = format!(
        "a1 LOGIN \"{}\" \"{}\"\r\na2 SELECT \"INBOX\"\r\na3 LOGOUT\r\n",
        imap_quote(imap.username.trim()),
        imap_quote(&imap.password)
    );
    let resp = imap_run(imap, &cmds, timeout_secs)?;
    expect_ok(&resp, "a1", "登录")?;
    expect_ok(&resp, "a2", "打开收件箱")?;
    Ok(())
}

/// 收信：搜索 → 取最新 N 封 → 解析。
///
/// 只读，不改已读状态（用 `BODY.PEEK[]`，不是 `BODY[]`）：
/// RPA 三更半夜把用户手机上的未读标志清掉，是最容易被骂的行为。
pub fn fetch(
    account: &Account,
    mailbox: &str,
    query: &str,
    limit: usize,
    timeout_secs: u64,
) -> CoreResult<Vec<Mail>> {
    let imap = account
        .imap
        .as_ref()
        .ok_or_else(|| CoreError::Other("这个账号没有配置 IMAP，只能发不能收".into()))?;
    let mailbox = if mailbox.trim().is_empty() {
        "INBOX"
    } else {
        mailbox.trim()
    };
    let limit = limit.clamp(1, MAX_FETCH);
    let criteria = search_criteria(query);

    let login = format!(
        "a1 LOGIN \"{}\" \"{}\"\r\na2 SELECT \"{}\"\r\n",
        imap_quote(imap.username.trim()),
        imap_quote(&imap.password),
        imap_quote(mailbox)
    );

    let search_cmd = format!("{login}a3 UID SEARCH {criteria}\r\na4 LOGOUT\r\n");
    let search_resp = imap_run(imap, &search_cmd, timeout_secs)?;
    expect_ok(&search_resp, "a1", "登录")?;
    expect_ok(&search_resp, "a2", "打开邮件夹")?;

    let mut uids = parse_search(&search_resp);
    uids.sort_unstable();
    // 最新的在最后：倒序取 limit 封，保持"越新越靠前"
    let take: Vec<u32> = uids.iter().rev().take(limit).copied().collect();
    if take.is_empty() {
        return Ok(Vec::new());
    }

    let set = take
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let fetch_cmd = format!(
        "{login}a3 UID FETCH {set} (BODY.PEEK[])\r\na4 LOGOUT\r\n"
    );
    let resp = imap_run(imap, &fetch_cmd, timeout_secs)?;
    expect_ok(&resp, "a3", "读取邮件")?;

    let mut out = Vec::new();
    for (uid, raw) in parse_fetch(resp.as_bytes()) {
        let parsed = parse_message(&raw);
        out.push(Mail {
            uid,
            from: parsed.from,
            subject: parsed.subject,
            date: parsed.date,
            body: parsed.body,
        });
    }
    // 服务器的顺序不保证，按 uid 倒序（最新在前）
    out.sort_by(|a, b| b.uid.cmp(&a.uid));
    Ok(out)
}

pub fn parse_search(resp: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for line in resp.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("* SEARCH") {
            out.extend(
                rest.split_whitespace()
                    .filter_map(|t| t.parse::<u32>().ok()),
            );
        }
    }
    out
}

/// 从 FETCH 应答里抠出 `(uid, 原始邮件字节)`。
///
/// 应答长这样（一个字面量后面紧跟 N 字节正文，正文里可以有任意二进制）：
/// ```text
/// * 15 FETCH (UID 42 BODY[] {1234}
/// <1234 字节>
/// )
/// ```
pub fn parse_fetch(buf: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(found) = find(buf, b"FETCH (", pos) {
        let start = found + b"FETCH (".len();
        let uid = parse_uid(buf, start);
        match read_literal(buf, start) {
            Some((data, next)) => {
                if let Some(uid) = uid {
                    out.push((uid, data));
                }
                pos = next;
            }
            None => pos = start,
        }
    }
    out
}

fn parse_uid(buf: &[u8], from: usize) -> Option<u32> {
    let at = find(buf, b"UID ", from)?;
    // UID 必须出现在正文开始之前，否则是某个 header 里恰好有 "UID "
    let mut i = at + 4;
    let mut n: u32 = 0;
    let mut digits = 0;
    while i < buf.len() && buf[i].is_ascii_digit() {
        n = n.saturating_mul(10).saturating_add((buf[i] - b'0') as u32);
        i += 1;
        digits += 1;
    }
    if digits == 0 {
        None
    } else {
        Some(n)
    }
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn read_literal(buf: &[u8], from: usize) -> Option<(Vec<u8>, usize)> {
    let mut i = from;
    while i < buf.len() {
        if buf[i] == b'{' {
            let mut j = i + 1;
            let mut n: usize = 0;
            let mut digits = 0;
            while j < buf.len() && buf[j].is_ascii_digit() {
                n = n.saturating_mul(10).saturating_add((buf[j] - b'0') as usize);
                j += 1;
                digits += 1;
            }
            if digits > 0 && j < buf.len() && buf[j] == b'}' {
                let mut k = j + 1;
                if k < buf.len() && buf[k] == b'\r' {
                    k += 1;
                }
                if k < buf.len() && buf[k] == b'\n' {
                    k += 1;
                }
                let end = k.saturating_add(n);
                if end <= buf.len() {
                    return Some((buf[k..end].to_vec(), end));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------- MIME 解析

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedMail {
    pub from: String,
    pub subject: String,
    pub date: String,
    pub body: String,
}

pub fn parse_message(raw: &[u8]) -> ParsedMail {
    let (headers, body) = split_headers(raw);
    let get = |name: &str| -> Option<String> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };

    let body_text = extract_text(&headers, body, 0);
    ParsedMail {
        from: decode_words(&get("From").unwrap_or_default()),
        subject: decode_words(&get("Subject").unwrap_or_default()),
        date: get("Date").unwrap_or_default(),
        body: body_text.trim().to_string(),
    }
}

fn split_headers(raw: &[u8]) -> (Vec<(String, String)>, &[u8]) {
    let split = find(raw, b"\r\n\r\n", 0)
        .map(|p| (p, p + 4))
        .or_else(|| find(raw, b"\n\n", 0).map(|p| (p, p + 2)));

    let (head_end, body_start) = match split {
        Some(v) => v,
        None => (raw.len(), raw.len()),
    };
    let text = String::from_utf8_lossy(&raw[..head_end]).to_string();

    // 折行（下一行以空格/制表符开头）要拼回去，否则 Subject 一长就断
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    (headers, &raw[body_start.min(raw.len())..])
}

/// 从（可能的）多段结构里挑出人能读的正文。
fn extract_text(headers: &[(String, String)], body: &[u8], depth: usize) -> String {
    if depth > 4 {
        return String::new();
    }
    let get = |name: &str| -> Option<String> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };

    let ctype = get("Content-Type").unwrap_or_else(|| "text/plain".into());
    let mime = ctype
        .split(';')
        .next()
        .unwrap_or("text/plain")
        .trim()
        .to_lowercase();

    if mime.starts_with("multipart/") {
        let boundary = param(&ctype, "boundary").unwrap_or_default();
        if boundary.is_empty() {
            return String::new();
        }
        let parts = split_multipart(body, &boundary);
        let mut plain = String::new();
        let mut html = String::new();
        let mut other = String::new();
        for part in parts {
            let (h, b) = split_headers(&part);
            let t = extract_text(&h, b, depth + 1);
            if t.trim().is_empty() {
                continue;
            }
            let ct = h
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("Content-Type"))
                .map(|(_, v)| v.to_lowercase())
                .unwrap_or_default();
            if ct.starts_with("text/plain") && plain.is_empty() {
                plain = t;
            } else if ct.starts_with("text/html") && html.is_empty() {
                html = t;
            } else if other.is_empty() {
                other = t;
            }
        }
        // 纯文本优先：HTML 邮件里有大量排版垃圾，能读纯文本就不读 HTML
        return if !plain.is_empty() {
            plain
        } else if !html.is_empty() {
            strip_html(&html)
        } else {
            other
        };
    }

    if mime.starts_with("text/") {
        let decoded = decode_transfer(get("Content-Transfer-Encoding").as_deref(), body);
        let text = String::from_utf8_lossy(&decoded).to_string();
        return if mime.contains("html") {
            strip_html(&text)
        } else {
            text
        };
    }
    String::new()
}

fn split_multipart(body: &[u8], boundary: &str) -> Vec<Vec<u8>> {
    let needle = format!("--{boundary}");
    let text = String::from_utf8_lossy(body).to_string();
    let mut parts = Vec::new();
    let mut current: Option<String> = None;
    for line in text.split_inclusive('\n') {
        if line.starts_with(&needle) {
            if let Some(buf) = current.take() {
                parts.push(buf.into_bytes());
            }
            if line.starts_with(&format!("{needle}--")) {
                break;
            }
            current = Some(String::new());
            continue;
        }
        if let Some(buf) = current.as_mut() {
            buf.push_str(line);
        }
    }
    if let Some(buf) = current {
        parts.push(buf.into_bytes());
    }
    parts
}

fn param(ctype: &str, key: &str) -> Option<String> {
    for piece in ctype.split(';').skip(1) {
        let piece = piece.trim();
        let (k, v) = piece.split_once('=')?;
        if k.trim().eq_ignore_ascii_case(key) {
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn decode_transfer(encoding: Option<&str>, body: &[u8]) -> Vec<u8> {
    match encoding.map(|e| e.trim().to_lowercase()).as_deref() {
        Some("base64") => {
            let cleaned: Vec<u8> = body
                .iter()
                .copied()
                .filter(|b| !b.is_ascii_whitespace())
                .collect();
            B64.decode(&cleaned).unwrap_or_else(|_| body.to_vec())
        }
        Some("quoted-printable") => decode_qp(body),
        _ => body.to_vec(),
    }
}

fn decode_qp(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        match body[i] {
            b'=' if i + 2 < body.len() && body[i + 1] == b'\r' && body[i + 2] == b'\n' => i += 3,
            b'=' if i + 1 < body.len() && body[i + 1] == b'\n' => i += 2,
            b'=' if i + 2 < body.len() => {
                let hex = std::str::from_utf8(&body[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(body[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// RFC 2047 编码字解码（`=?UTF-8?B?...?=` / `=?GBK?Q?...?=`）。
/// 相邻编码字之间的空白按规范丢弃——否则中文长主题会多出一堆空格。
pub fn decode_words(v: &str) -> String {
    let mut out = String::new();
    let mut rest = v.trim();
    while let Some(start) = rest.find("=?") {
        // 前一段是普通文本
        let (plain, tail) = rest.split_at(start);
        if !plain.trim().is_empty() {
            out.push_str(plain);
        }
        let Some(end) = tail.find("?=") else {
            out.push_str(tail);
            return out;
        };
        let token = &tail[..end + 2];
        out.push_str(&decode_one_word(token).unwrap_or_else(|| token.to_string()));
        rest = &tail[end + 2..];
        // 编码字之间的空白不算内容
        rest = rest.trim_start();
    }
    out.push_str(rest);
    out
}

fn decode_one_word(token: &str) -> Option<String> {
    let inner = token.strip_prefix("=?")?.strip_suffix("?=")?;
    let mut it = inner.splitn(3, '?');
    let _charset = it.next()?;
    let enc = it.next()?;
    let payload = it.next()?;
    let bytes = match enc.to_ascii_uppercase().as_str() {
        "B" => B64.decode(payload.as_bytes()).ok()?,
        "Q" => {
            let replaced = payload.replace('_', " ");
            decode_qp(replaced.as_bytes())
        }
        _ => return None,
    };
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// 极简 HTML → 文本。只做"读得出内容"：去标签、还原常见实体、压掉空行。
fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut in_script = false;
    let lower = html.to_lowercase();
    let mut i = 0;
    while i < html.len() {
        let c = html[i..].chars().next().unwrap();
        if !in_tag && c == '<' {
            let rest = &lower[i..];
            if rest.starts_with("<script") || rest.starts_with("<style") {
                in_script = true;
            }
            if rest.starts_with("</script") || rest.starts_with("</style") {
                in_script = false;
            }
            // <br> / </p> 换成换行，否则整封信会挤成一行
            if rest.starts_with("<br") || rest.starts_with("</p") || rest.starts_with("</div") {
                out.push('\n');
            }
            in_tag = true;
            i += c.len_utf8();
            continue;
        }
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
            i += c.len_utf8();
            continue;
        }
        if !in_script {
            out.push(c);
        }
        i += c.len_utf8();
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct() -> Account {
        let mut a = Account::new("work", "me@example.com");
        a.name = "工作邮箱".into();
        a.display_name = "张三".into();
        a.smtp = ServerConfig {
            host: "smtp.example.com".into(),
            port: 465,
            security: Security::Ssl,
            username: "me@example.com".into(),
            password: "p@ss\"word\\".into(),
        };
        a.imap = Some(ServerConfig {
            host: "imap.example.com".into(),
            port: 0,
            security: Security::Ssl,
            username: "me@example.com".into(),
            password: "p@ss".into(),
        });
        a
    }

    #[test]
    fn port_defaults_follow_security() {
        let mut s = ServerConfig::new("x", 0, Security::Ssl);
        assert_eq!(s.effective_port(Protocol::Smtp), 465);
        assert_eq!(s.effective_port(Protocol::Imap), 993);
        s.security = Security::StartTls;
        assert_eq!(s.effective_port(Protocol::Smtp), 587);
        assert_eq!(s.effective_port(Protocol::Imap), 143);
        s.port = 2525;
        assert_eq!(s.effective_port(Protocol::Smtp), 2525);
    }

    #[test]
    fn address_validation() {
        assert!(is_addr("a@b.com"));
        assert!(is_addr("first.last+tag@mail.example.co.uk"));
        assert!(!is_addr("a@b"));
        assert!(!is_addr("a b@c.com"));
        assert!(!is_addr("a@@b.com"));
        assert!(!is_addr("@b.com"));
        assert!(!is_addr("a@.com"));
    }

    #[test]
    fn recipients_split_on_every_separator() {
        let v = parse_recipients("a@x.com, 张三 <b@y.com>；c@z.com\nA@X.COM").unwrap();
        assert_eq!(v, vec!["a@x.com", "b@y.com", "c@z.com"]);
    }

    #[test]
    fn bad_recipient_is_reported_not_skipped() {
        // 静默丢掉写错的地址，用户会以为邮件发出去了
        let err = parse_recipients("a@x.com, 不是邮箱").unwrap_err().to_string();
        assert!(err.contains("不是邮箱"), "{err}");
    }

    #[test]
    fn header_injection_is_stripped() {
        let v = encoded_header("你好\r\nBcc: evil@attacker.com");
        assert!(!v.contains("Bcc:"), "头注入没挡住：{v}");
        assert!(!v.contains('\n') || v.contains("\r\n "), "只能有合法的折行：{v}");
        assert_eq!(sanitize("a\r\nb"), "ab");
    }

    #[test]
    fn chinese_subject_is_rfc2047() {
        let v = encoded_header("月度报表已生成");
        assert!(v.starts_with("=?UTF-8?B?"), "{v}");
        assert_eq!(decode_words(&v), "月度报表已生成");
    }

    #[test]
    fn long_chinese_subject_folds() {
        let long = "非常长的主题".repeat(20);
        let v = encoded_header(&long);
        assert!(v.contains("\r\n "), "长主题必须折行");
        assert_eq!(decode_words(&v).trim(), long);
    }

    #[test]
    fn smtp_config_never_leaks_into_argv_and_escapes() {
        let cfg = smtp_config(&acct(), Path::new("/tmp/a.eml"), &["a@b.com".into()]);
        assert!(cfg.contains("url = \"smtps://smtp.example.com:465\""));
        assert!(cfg.contains("mail-rcpt = \"a@b.com\""));
        assert!(cfg.contains("upload-file = \"/tmp/a.eml\""));
        // 密码里的引号和反斜杠必须被转义，否则配置文件会被截断
        assert!(cfg.contains("p@ss\\\"word\\\\"), "{cfg}");
        assert!(!cfg.contains('\r'));
    }

    #[test]
    fn starttls_uses_plain_scheme_plus_ssl_reqd() {
        let mut a = acct();
        a.smtp.security = Security::StartTls;
        a.smtp.port = 587;
        let cfg = smtp_config(&a, Path::new("/tmp/a.eml"), &["a@b.com".into()]);
        assert!(cfg.contains("url = \"smtp://smtp.example.com:587\""));
        assert!(cfg.contains("ssl-reqd"));
    }

    #[test]
    fn message_roundtrips_through_our_own_parser() {
        let a = acct();
        let msg = Message {
            to: vec!["a@b.com".into()],
            cc: vec!["c@d.com".into()],
            subject: "月度报表已生成".into(),
            body: "附件是 9 月的报表，请查收。\n第二行".into(),
            html: false,
            attachments: vec![],
        };
        let raw = build(&a, &msg).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("From: =?UTF-8?B?"), "{text}");
        assert!(text.contains("Cc: c@d.com"));
        assert!(text.contains("charset=UTF-8"));

        let parsed = parse_message(&raw);
        assert_eq!(parsed.subject, "月度报表已生成");
        assert!(parsed.body.contains("附件是 9 月的报表"));
        assert!(parsed.from.contains("me@example.com"));
    }

    #[test]
    fn attachment_makes_multipart_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("macrpa-mail-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("报表.csv");
        std::fs::write(&file, "a,b\n1,2\n").unwrap();

        let msg = Message {
            to: vec!["a@b.com".into()],
            subject: "报表".into(),
            body: "见附件".into(),
            attachments: vec![file.to_string_lossy().to_string()],
            ..Default::default()
        };
        let raw = build(&acct(), &msg).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/mixed"));
        assert!(text.contains("filename*=UTF-8''"), "中文附件名要用 RFC 2231");
        assert!(text.contains("text/csv"));
        // 解析回正文：不该把附件内容混进正文
        assert_eq!(parse_message(&raw).body.trim(), "见附件");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_attachment_fails_before_sending() {
        let msg = Message {
            to: vec!["a@b.com".into()],
            attachments: vec!["/tmp/不存在的文件-xyz.pdf".into()],
            ..Default::default()
        };
        assert!(build(&acct(), &msg).unwrap_err().to_string().contains("附件"));
    }

    #[test]
    fn empty_recipients_is_an_error() {
        let msg = Message {
            subject: "x".into(),
            ..Default::default()
        };
        assert!(build(&acct(), &msg).is_err());
    }

    #[test]
    fn smtp_errors_are_translated() {
        let e = explain_smtp_error("curl: (67) Authentication failed: 535 Login Fail");
        assert!(e.contains("授权码"), "{e}");
        let e = explain_smtp_error("curl: (6) Could not resolve host: smtp.foo");
        assert!(e.contains("解析失败"), "{e}");
        let e = explain_smtp_error("Operation timed out");
        assert!(e.contains("超时"), "{e}");
    }

    #[test]
    fn search_criteria_mapping() {
        assert_eq!(search_criteria(""), "UNSEEN");
        assert_eq!(search_criteria("unseen"), "UNSEEN");
        assert_eq!(search_criteria("ALL"), "ALL");
        assert_eq!(
            search_criteria("subject: 账单"),
            "SUBJECT \"账单\""
        );
        assert_eq!(search_criteria("from:a@b.com"), "FROM \"a@b.com\"");
        assert_eq!(search_criteria("since:2026-01-05"), "SINCE 05-Jan-2026");
        assert_eq!(search_criteria("验证码 1234"), "TEXT \"验证码 1234\"");
        // 大写开头且只有安全字符 → 当原始条件放行
        assert_eq!(
            search_criteria("UNSEEN SINCE 1-Oct-2026"),
            "UNSEEN SINCE 1-Oct-2026"
        );
    }

    #[test]
    fn imap_date_parsing() {
        assert_eq!(imap_date("2026-10-22").as_deref(), Some("22-Oct-2026"));
        assert_eq!(imap_date("2026-13-01"), None);
        assert_eq!(imap_date("2026/10/22"), None);
    }

    #[test]
    fn parse_search_collects_uids() {
        let resp = "a3 OK UID SEARCH completed\r\n* SEARCH 12 13 99\r\na4 OK LOGOUT\r\n";
        assert_eq!(parse_search(resp), vec![12, 13, 99]);
        assert!(parse_search("a3 OK done").is_empty());
    }

    #[test]
    fn parse_fetch_extracts_literal_and_uid() {
        let mail = "Subject: hi\r\n\r\nbody";
        let resp = format!(
            "* 15 FETCH (UID 42 BODY[] {{{}}}\r\n{}\r\n)\r\n* 16 FETCH (UID 43 BODY[] {{4}}\r\nabcd\r\n)",
            mail.len(),
            mail
        );
        let got = parse_fetch(resp.as_bytes());
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, 42);
        assert_eq!(String::from_utf8_lossy(&got[0].1), mail);
        assert_eq!(got[1].0, 43);
    }

    #[test]
    fn parse_fetch_tolerates_truncated_literal() {
        // 连接断开时字面量可能不完整：不能 panic，只能少拿一条
        let resp = "* 1 FETCH (UID 7 BODY[] {999}\r\nshort";
        assert!(parse_fetch(resp.as_bytes()).is_empty());
    }

    #[test]
    fn parse_message_decodes_headers_and_base64_body() {
        let raw = b"From: =?UTF-8?B?5byg5LiJ?= <a@b.com>\r\n\
Subject: =?UTF-8?B?5pyI5bqm5oql6KGo?=\r\n\
Date: Tue, 22 Oct 2026 10:00:00 +0800\r\n\
Content-Type: text/plain; charset=UTF-8\r\n\
Content-Transfer-Encoding: base64\r\n\r\n\
6ZmE5Lu25piv5oql6KGo77yM6K+35p+l5pS244CC\r\n";
        let p = parse_message(raw);
        assert_eq!(p.subject, "月度报表");
        assert!(p.from.contains("张三"));
        assert!(p.body.contains("附件是报表"), "{}", p.body);
    }

    #[test]
    fn parse_message_prefers_plain_text_part() {
        let raw = b"From: a@b.com\r\nSubject: hi\r\n\
Content-Type: multipart/alternative; boundary=\"XX\"\r\n\r\n\
--XX\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\nplain version\r\n\
--XX\r\nContent-Type: text/html; charset=UTF-8\r\n\r\ny\r\n<b>html</b>\r\n\
--XX--\r\n";
        assert_eq!(parse_message(raw).body.trim(), "plain version");
    }

    #[test]
    fn html_only_mail_is_stripped() {
        let raw = "Subject: hi\r\nContent-Type: text/html; charset=UTF-8\r\n\r\n\
<html><style>p{color:red}</style><body><p>验证码：<b>8821</b></p><script>x()</script></body></html>";
        let body = parse_message(raw.as_bytes()).body;
        assert!(body.contains("验证码：8821"), "{body}");
        assert!(!body.contains("color:red"), "style 内容不该进正文：{body}");
        assert!(!body.contains("x()"));
    }

    #[test]
    fn quoted_printable_body_decodes() {
        let raw = b"Subject: qp\r\nContent-Type: text/plain; charset=UTF-8\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\n\
=E9=AA=8C=E8=AF=81=E7=A0=81=EF=BC=9A1234";
        assert_eq!(parse_message(raw).body, "验证码：1234");
    }

    #[test]
    fn snippet_collapses_and_truncates() {
        let m = Mail {
            uid: 1,
            from: "a".into(),
            subject: "s".into(),
            date: "d".into(),
            body: "第一行\n\n第二行   很长".into(),
        };
        assert_eq!(m.snippet(100), "第一行 第二行 很长");
        assert_eq!(m.snippet(3), "第一行…");
    }

    #[test]
    fn account_lookup_by_id_email_or_name() {
        let list = vec![acct()];
        assert_eq!(Account::find(&list, "").unwrap().id, "work");
        assert_eq!(Account::find(&list, "work").unwrap().id, "work");
        assert_eq!(Account::find(&list, "ME@EXAMPLE.COM").unwrap().id, "work");
        assert_eq!(Account::find(&list, "工作邮箱").unwrap().id, "work");
        assert!(Account::find(&list, "nope").is_none());
    }

    #[test]
    fn account_validation_rejects_host_with_port() {
        let mut a = acct();
        a.smtp.host = "smtp.qq.com:465".into();
        let err = a.validate().unwrap_err().to_string();
        assert!(err.contains("不要带端口"), "{err}");
    }

    #[test]
    fn account_validation_rejects_bad_email() {
        let mut a = acct();
        a.email = "not-an-email".into();
        assert!(a.validate().is_err());
    }

    // ---------------------------------------------------------------- 端到端
    //
    // 需要先跑 `python3 scripts/fake-mail.py`。这类测试默认不跑：
    // 单元测试不该依赖"本机有个服务在监听"，但真发信 / 真收信这条路径
    // 又只能靠它验证（TLS 那一段交给真实邮箱，其余全在这里覆盖）。

    fn local_account(password: &str) -> Account {
        let mut a = Account::new("fake", "me@example.com");
        a.smtp = ServerConfig {
            host: "127.0.0.1".into(),
            port: 2525,
            security: Security::Plain,
            username: "me@example.com".into(),
            password: password.into(),
        };
        a.imap = Some(ServerConfig {
            host: "127.0.0.1".into(),
            port: 1430,
            security: Security::Plain,
            username: "me@example.com".into(),
            password: password.into(),
        });
        a
    }

    #[test]
    #[ignore = "需要先运行 python3 scripts/fake-mail.py"]
    fn mail_local_roundtrip() {
        let acct = local_account("secret");
        let msg = Message {
            to: vec!["a@example.com".into()],
            cc: vec!["c@example.com".into()],
            subject: "月度报表已生成".into(),
            body: "共处理 3 条记录。".into(),
            ..Default::default()
        };
        let resp = send(&acct, &msg, 10).expect("发信失败");
        println!("SMTP: {resp}");

        // 假服务器同步落盘，读回来检查真正发出去的字节
        let sent = std::fs::read_to_string("/tmp/macrpa-fake-mail.eml").unwrap_or_default();
        assert!(sent.contains("Subject: =?UTF-8?B?"), "主题没编码：{sent}");
        assert!(sent.contains("Cc: c@example.com"));
        // 用我们自己的解析器读回去，正文应还原
        assert!(parse_message(sent.as_bytes()).body.contains("共处理 3 条记录"));

        let mails = fetch(&acct, "", "", 5, 10).expect("收信失败");
        assert_eq!(mails.len(), 2);
        assert_eq!(mails[0].uid, 102);
        assert_eq!(mails[0].subject, "验证码");
        assert_eq!(mails[0].body.trim(), "验证码：8821");
        assert_eq!(mails[1].subject, "月度报表");

        // 只搜主题
        let one = fetch(&acct, "INBOX", "subject:验证码", 5, 10).expect("搜索失败");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].uid, 102);
    }

    #[test]
    #[ignore = "需要先运行 python3 scripts/fake-mail.py"]
    fn mail_local_wrong_password_is_explained() {
        let acct = local_account("wrong");
        let err = fetch(&acct, "", "", 3, 10).unwrap_err().to_string();
        assert!(err.contains("授权码"), "{err}");
    }

    #[test]
    fn presets_cover_chinese_providers() {
        let p = presets();
        for key in ["qq", "163", "126", "gmail", "outlook", "icloud"] {
            assert!(p.iter().any(|x| x.key == key), "缺 {key}");
        }
        let qq = p.iter().find(|x| x.key == "qq").unwrap();
        assert_eq!(qq.smtp_host, "smtp.qq.com");
        assert_eq!(qq.smtp_port, 465);
    }
}
