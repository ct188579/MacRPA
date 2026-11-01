//! SSH 远程执行（走系统 `ssh` CLI，零额外依赖）。
//!
//! 为什么用 CLI 而不是内嵌 SSH 库：`russh` 之类会把二进制撑大几 MB，
//! 而且要自己重新实现密钥加载、known_hosts、ProxyJump……系统 `ssh`
//! 天生全都有，用户的 `~/.ssh/config` 也直接继承。RPA 的 SSH 用途
//! 九成是"到服务器上跑一条命令拿输出"，CLI 完全够用。
//!
//! 密码认证走 OpenSSH 的 `SSH_ASKPASS` 机制：密码写在 **0600 权限**的
//! 临时脚本里，通过环境变量交给 ssh——**不进 argv**，`ps` 看不到；
//! 命令结束（含失败路径）立即删除脚本。要求 OpenSSH ≥ 8.4
//! （`SSH_ASKPASS_REQUIRE=force`，macOS 11+ 自带版本即满足）。
//! 密码留空则走本机密钥 / agent，不碰 askpass。

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{CoreError, CoreResult};

/// 一次 SSH 执行的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SshOutcome {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// 组装 ssh 参数（纯函数，便于测试）。
///
/// `StrictHostKeyChecking=accept-new`：首次连接自动记住指纹（免得
/// 每台新机器都要先手动 ssh 一次），指纹**冲突**仍然拒绝——那是
/// 中间人 / 换机器的信号，不能静默放过。
pub fn build_args(
    host: &str,
    port: u16,
    user: Option<&str>,
    command: &str,
    connect_timeout: u64,
) -> Vec<String> {
    let target = match user.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => format!("{u}@{host}"),
        None => host.to_string(),
    };
    vec![
        "-p".into(),
        port.to_string(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-o".into(),
        format!("ConnectTimeout={connect_timeout}"),
        // askpass 只提示一次：密码错了直接失败，不能挂住整个流程
        "-o".into(),
        "NumberOfPasswordPrompts=1".into(),
        // 不分配伪终端：RPA 要的是命令输出，不是交互式会话
        "-T".into(),
        target,
        "--".into(),
        command.into(),
    ]
}

/// 生成 askpass 脚本内容。单引号转义，防止密码里的 `'` 破坏 shell 引用。
pub fn askpass_script(password: &str) -> String {
    format!("#!/bin/sh\necho '{}'\n", password.replace('\'', "'\\''"))
}

/// 把 askpass 脚本写进临时目录，权限 0600，返回路径。
pub fn write_askpass(password: &str) -> CoreResult<std::path::PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "macrpa-askpass-{}-{nanos}",
        std::process::id()
    ));
    let mut f = std::fs::File::create(&path)
        .map_err(|e| CoreError::Other(format!("创建 askpass 临时脚本失败：{e}")))?;
    f.write_all(askpass_script(password).as_bytes())
        .map_err(|e| CoreError::Other(format!("写 askpass 脚本失败：{e}")))?;
    // 0600：只有当前用户能读写。密码脚本变成全局可读就是事故。
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| CoreError::Other(format!("收紧 askpass 脚本权限失败：{e}")))?;
    Ok(path)
}

/// 在远端执行一条命令。
///
/// `timeout_secs` 是**总预算**（连接 + 远端执行）：到点 kill 本地 ssh
/// 进程并报错。远端进程可能还在跑（kill 的是本地客户端），文档里要讲清。
pub fn ssh_exec(
    host: &str,
    port: u16,
    user: Option<&str>,
    password: Option<&str>,
    command: &str,
    timeout_secs: u64,
) -> CoreResult<SshOutcome> {
    let host = host.trim();
    if host.is_empty() {
        return Err(CoreError::Other("SSH 主机不能为空".into()));
    }
    if command.trim().is_empty() {
        return Err(CoreError::Other("SSH 要执行的命令不能为空".into()));
    }
    let port = if port == 0 { 22 } else { port };
    let connect_timeout = timeout_secs.clamp(1, 30);
    let args = build_args(host, port, user, command, connect_timeout);

    let mut cmd = Command::new("ssh");
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // 密码认证：askpass 脚本 + SSH_ASKPASS_REQUIRE=force（OpenSSH ≥ 8.4）。
    // DISPLAY 兜底：老版本 OpenSSH 只在"有 DISPLAY 且无 TTY"时才调 askpass。
    let askpass = match password.map(str::trim).filter(|p| !p.is_empty()) {
        Some(pw) => {
            let path = write_askpass(pw)?;
            cmd.env("SSH_ASKPASS", &path)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("DISPLAY", ":0");
            Some(path)
        }
        None => None,
    };

    let result = run_with_timeout(&mut cmd, timeout_secs);

    // 无论成败立刻删脚本——错误路径也不能把密码留在磁盘上
    if let Some(p) = &askpass {
        let _ = std::fs::remove_file(p);
    }

    let output = result?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let code = output.status.code().unwrap_or(-1);
    if code != 0 {
        let msg = stderr.trim();
        let msg = if msg.is_empty() { stdout.trim() } else { msg };
        return Err(CoreError::Other(format!(
            "SSH 命令退出码 {code}（{host}）：{msg}"
        )));
    }
    Ok(SshOutcome { stdout, stderr, exit_code: code })
}

/// 带总预算跑一个子进程：stdout/stderr 用线程读（避免管道写满死锁），
/// 主线程轮询退出状态，到点 kill。
fn run_with_timeout(
    cmd: &mut Command,
    timeout_secs: u64,
) -> CoreResult<std::process::Output> {
    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Other(format!("启动 ssh 失败（确认系统装有 ssh）：{e}")))?;

    let mut stdout_pipe = child.stdout.take().expect("stdout 已 piped");
    let mut stderr_pipe = child.stderr.take().expect("stderr 已 piped");
    let out_t = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout_pipe.read_to_string(&mut buf);
        buf.into_bytes()
    });
    let err_t = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stderr_pipe.read_to_string(&mut buf);
        buf.into_bytes()
    });

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(1));
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CoreError::Other(format!(
                        "SSH 在 {timeout_secs} 秒内没有执行完，已中止（远端进程可能仍在运行）"
                    )));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(CoreError::Other(format!("等待 ssh 退出失败：{e}"))),
        }
    };

    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    Ok(std::process::Output { status, stdout, stderr })
}

// `write_all` 只在 write_askpass 里用到
use std::io::Write as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_args_with_user_and_port() {
        let args = build_args("1.2.3.4", 2222, Some("root"), "uptime", 10);
        assert!(args.contains(&"-p".to_string()) && args.contains(&"2222".to_string()));
        assert!(args.contains(&"root@1.2.3.4".to_string()));
        assert!(args.contains(&"uptime".to_string()));
        assert!(args.iter().any(|a| a.contains("ConnectTimeout=10")));
        // 密码绝不能出现在参数里
        assert!(args.iter().all(|a| !a.contains("secret")));
    }

    #[test]
    fn build_args_blank_user_uses_current() {
        let args = build_args("h", 22, Some("  "), "ls", 5);
        assert!(args.contains(&"h".to_string()));
        assert!(!args.iter().any(|a| a.contains('@')));
    }

    #[test]
    fn askpass_escapes_single_quotes() {
        let s = askpass_script("it's");
        // 单引号被替换成 '\''，脚本本身仍是合法 sh
        assert!(s.contains("'\\''"), "{s}");
        assert!(!s.contains("it's"), "{s}");
    }

    #[test]
    fn askpass_file_is_written_0600_and_removed() {
        let p = write_askpass("pw").expect("写入成功");
        let meta = std::fs::metadata(&p).expect("文件存在");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        let content = std::fs::read_to_string(&p).unwrap();
        assert!(content.starts_with("#!/bin/sh"));
        std::fs::remove_file(&p).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn ssh_exec_validates_input() {
        let e = ssh_exec("", 22, None, None, "ls", 5).unwrap_err().to_string();
        assert!(e.contains("主机"), "{e}");
        let e = ssh_exec("h", 22, None, None, "  ", 5)
            .unwrap_err()
            .to_string();
        assert!(e.contains("命令"), "{e}");
    }

    #[test]
    fn ssh_exec_connection_refused_fails_fast_and_cleans_askpass() {
        // 连一个肯定拒绝的端口：命令应该快速失败而不是挂住，
        // 且 askpass 临时文件被清掉（temp 目录里不能残留 macrpa-askpass-*）
        let started = Instant::now();
        let err = ssh_exec("127.0.0.1", 1, Some("u"), Some("pw"), "ls", 10)
            .unwrap_err()
            .to_string();
        assert!(started.elapsed() < Duration::from_secs(8), "{err}");
        let leaked: Vec<_> = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("macrpa-askpass-"))
            .collect();
        assert!(leaked.is_empty(), "askpass 脚本残留：{leaked:?}");
    }
}
