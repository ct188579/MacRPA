//! 局域网文件共享：一个只读 HTTP 文件服务器 + 二维码。
//!
//! 场景：把几个文件 / 文件夹发给同一 Wi-Fi 下的手机、平板、另一台电脑。
//! 不想装传输工具、不想登录网盘——点「开始共享」，得到一个
//! `http://<本机局域网IP>:<端口>/s/<token>` 链接和二维码，对方浏览器打开
//! 就能浏览目录、点开图片/视频、下载文件。
//!
//! 安全设计：
//! - **只读**：只实现 GET / HEAD，没有任何写入口；
//! - **随机 token**：UUID，不知道 token 就 404，防止同网段的人扫端口撞进来；
//! - **路径穿越防护**：请求路径按段拼接后 `canonicalize`，必须仍在共享根目录内
//!   （符号链接也逃不出去）；
//! - **HTML 不当网页渲染**：.html 一律按 `text/plain` 返回，避免共享目录里的
//!   页面在本服务源下执行脚本（钓鱼/偷 token）。
//!
//! 实现：纯 `std::net`（为一个文件服务器引 HTTP 框架不值）。accept 线程只负责
//! 收连接，每个连接一个短线程（上限 32 个），大文件按 64 KB 分块流式发送。
//! 支持 Range（视频拖动进度条、断点续传）。

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::error::{CoreError, CoreResult};

/// 同时处理的连接数上限。局域网场景下 32 个足够（手机浏览器通常只开 6 条），
/// 再多的意义是防止某个客户端把线程吃光。
const MAX_CONNS: usize = 32;
/// 单个连接的读写超时。大文件慢速下载也可能超过它，所以只用于「卡死」判定。
const IO_TIMEOUT: Duration = Duration::from_secs(60);
const CHUNK: usize = 64 * 1024;

/// 共享页左上角 logo / favicon 用的应用图标（与 README 同源的圆角版）。
/// 构建期内嵌进二进制：LAN 页面零外部依赖，浏览器缓存一天。
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// 一次共享会话的对外信息。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub token: String,
    pub port: u16,
    /// `http://<lan_ip>:<port>/s/<token>`
    pub url: String,
    /// 本机局域网 IP（探测失败时是 127.0.0.1，此时只有本机能访问）
    pub ip: String,
}

/// 共享列表里的一项（前端展示用）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareItem {
    /// 在 URL 里的编号（0、1、2…）
    pub id: usize,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// 文件字节数；文件夹为 0（递归统计在超大目录上会卡住启动）
    pub size: u64,
    /// 文件夹的顶层条目数；文件为 1
    pub count: usize,
}

/// 一个共享根：文件或文件夹。
struct Root {
    id: usize,
    name: String,
    /// 展示用原路径
    path: PathBuf,
    /// canonicalize 之后的路径，所有子路径都必须以它为前缀
    canonical: PathBuf,
    is_dir: bool,
    size: u64,
    count: usize,
}

impl Root {
    fn item(&self) -> ShareItem {
        ShareItem {
            id: self.id,
            name: self.name.clone(),
            path: self.path.to_string_lossy().to_string(),
            is_dir: self.is_dir,
            size: self.size,
            count: self.count,
        }
    }
}

/// 正在运行的共享服务。
///
/// `drop` **不会**停线程——必须显式调 [`ShareServer::stop`]（命令层负责）。
pub struct ShareServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub info: ShareInfo,
    roots: Arc<Vec<Root>>,
    downloads: Arc<AtomicU64>,
}

impl ShareServer {
    /// 开始共享一组路径。绑定 `0.0.0.0` 上的随机端口。
    pub fn start(paths: &[PathBuf]) -> CoreResult<ShareServer> {
        if paths.is_empty() {
            return Err(CoreError::Other("至少要选一个文件或文件夹".into()));
        }

        let mut roots = Vec::new();
        for (id, p) in paths.iter().enumerate() {
            let canonical = p
                .canonicalize()
                .map_err(|e| CoreError::Other(format!("找不到「{}」：{e}", p.display())))?;
            let meta = fs::metadata(&canonical)
                .map_err(|e| CoreError::Other(format!("读取「{}」失败：{e}", p.display())))?;
            let is_dir = meta.is_dir();
            let name = canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| canonical.to_string_lossy().to_string());
            // 文件夹只数顶层条目：递归统计在「共享整个家目录」时会扫几分钟，
            // 用户点「开始共享」等不起
            let count = if is_dir {
                fs::read_dir(&canonical)
                    .map(|it| it.filter(|e| e.is_ok()).count())
                    .unwrap_or(0)
            } else {
                1
            };
            roots.push(Root {
                id,
                name,
                path: p.clone(),
                canonical,
                is_dir,
                size: if is_dir { 0 } else { meta.len() },
                count,
            });
        }

        let listener = TcpListener::bind(("0.0.0.0", 0))
            .map_err(|e| CoreError::Other(format!("共享服务绑定端口失败：{e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| CoreError::Other(format!("读取共享端口失败：{e}")))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| CoreError::Other(format!("设置共享服务非阻塞失败：{e}")))?;

        let token = uuid::Uuid::new_v4().simple().to_string();
        let ip = lan_ip();
        let url = format!("http://{ip}:{port}/s/{token}");

        let stop = Arc::new(AtomicBool::new(false));
        let roots = Arc::new(roots);
        let downloads = Arc::new(AtomicU64::new(0));

        let stop_t = stop.clone();
        let roots_t = roots.clone();
        let dl_t = downloads.clone();
        let token_t = token.clone();
        let thread = std::thread::Builder::new()
            .name("macrpa-fileshare".into())
            .spawn(move || accept_loop(listener, stop_t, roots_t, dl_t, token_t))
            .map_err(|e| CoreError::Other(format!("启动共享线程失败：{e}")))?;

        Ok(ShareServer {
            stop,
            thread: Some(thread),
            info: ShareInfo { token, port, url, ip },
            roots,
            downloads,
        })
    }

    /// 停止共享并等 accept 线程退出（最多 ~2 秒）。已在传输的连接会自然结束。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }

    pub fn is_running(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }

    pub fn items(&self) -> Vec<ShareItem> {
        self.roots.iter().map(Root::item).collect()
    }

    /// 本次共享累计完成的下载数（目录浏览不算）。
    pub fn downloads(&self) -> u64 {
        self.downloads.load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------- 全局会话
//
// 同一时间只允许一场共享：端口开多了既没用也难收场，而且"我刚共享的文件呢"
// 会变成一件说不清的事。会话放在进程级的静态变量里，流程节点与界面共用同一份——
// 节点 start 出来的链接，界面能看到；界面停掉的，节点也拿不到旧链接。

static CURRENT: std::sync::OnceLock<std::sync::Mutex<Option<ShareServer>>> =
    std::sync::OnceLock::new();

fn cell() -> &'static std::sync::Mutex<Option<ShareServer>> {
    CURRENT.get_or_init(|| std::sync::Mutex::new(None))
}

/// 开始共享（已在共享会先停掉上一场），返回本次的访问信息。
pub fn start_global(paths: &[PathBuf]) -> CoreResult<ShareInfo> {
    let mut guard = cell().lock().unwrap();
    if let Some(mut old) = guard.take() {
        old.stop();
    }
    let srv = ShareServer::start(paths)?;
    let info = srv.info.clone();
    *guard = Some(srv);
    Ok(info)
}

/// 停止共享并关掉端口。没有进行中的会话时是空操作。
pub fn stop_global() {
    let taken = cell().lock().unwrap().take();
    if let Some(mut srv) = taken {
        srv.stop();
    }
}

/// 当前会话的信息（没在共享就是 None）。
pub fn global_info() -> Option<ShareInfo> {
    cell().lock().unwrap().as_ref().map(|s| s.info.clone())
}

/// 当前会话的下载次数（没在共享就是 0）。
pub fn global_downloads() -> u64 {
    cell()
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| s.downloads())
        .unwrap_or(0)
}

/// 探测本机局域网 IP。
///
/// 先看真实网卡（`en0` 等），再退回路由源地址。**顺序不能反**：开了 Clash / Surge
/// 这类 TUN 代理后，默认路由指向 `utun` 虚拟网卡，路由源地址会是 198.18.x.x 的
/// fake-ip——本机能打开，同一 Wi-Fi 下的手机永远打不开。所以先按网卡名挑真实网卡。
///
/// 全都没命中时回退 127.0.0.1（此时二维码只有本机能扫通，前端会提示）。
pub fn lan_ip() -> String {
    if let Ok(out) = std::process::Command::new("/sbin/ifconfig").output() {
        if out.status.success() {
            if let Some(ip) = pick_lan_ip(&String::from_utf8_lossy(&out.stdout)) {
                return ip;
            }
        }
    }
    route_ip().unwrap_or_else(|| "127.0.0.1".into())
}

/// 从 `ifconfig` 文本里挑最像「局域网地址」的 IPv4。
///
/// 打分而不是「取第一个」：一台 Mac 上同时有 `en0`、`utun3`、`awdl0`、`bridge0`，
/// 顺序由系统决定，取第一个必然在某些机器上选到隧道地址。
fn pick_lan_ip(ifconfig: &str) -> Option<String> {
    let mut best: Option<(u8, String)> = None;
    let mut iface = String::new();

    for line in ifconfig.lines() {
        // 网卡名行顶格、以 ':' 结尾：`en0: flags=8863<...>`
        if !line.starts_with(char::is_whitespace) {
            iface = line.split(':').next().unwrap_or("").trim().to_string();
            continue;
        }
        let mut it = line.split_whitespace();
        if it.next() != Some("inet") {
            continue; // inet6 / ether / status … 都不看
        }
        let Some(ip) = it.next() else { continue };
        if !is_usable_lan_ip(ip) {
            continue;
        }
        let score = iface_rank(&iface);
        if score == u8::MAX {
            continue; // utun / awdl 之类，永远不选
        }
        if best.as_ref().map_or(true, |(s, _)| score < *s) {
            best = Some((score, ip.to_string()));
        }
    }
    best.map(|(_, ip)| ip)
}

/// 越小越优先。`u8::MAX` 表示这个网卡上的地址不能用。
fn iface_rank(name: &str) -> u8 {
    if name == "en0" {
        return 0;
    }
    if name.starts_with("en") {
        return 1;
    }
    if name.starts_with("eth") {
        return 2;
    }
    // 虚拟 / 点对点 / AirDrop / 桥接：都是「本机可达、别人不可达」的典型
    const VIRTUAL: [&str; 8] = ["lo", "utun", "awdl", "llw", "bridge", "gif", "stf", "ap"];
    if VIRTUAL.iter().any(|p| name.starts_with(p)) {
        return u8::MAX;
    }
    3
}

fn is_usable_lan_ip(ip: &str) -> bool {
    let mut parts = ip.split('.');
    let (Some(a), Some(b), Some(c), Some(d)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    let oct = |s: &str| s.parse::<u16>().ok().filter(|v| *v <= 255);
    let (Some(a), Some(b), Some(c), Some(d)) = (oct(a), oct(b), oct(c), oct(d)) else {
        return false;
    };
    if a == 127 || a == 0 {
        return false; // 环回 / 未配置
    }
    if a == 169 && b == 254 {
        return false; // 自分配地址：没连上任何网络
    }
    // 198.18.0.0/15 是 Clash / Surge 的 fake-ip 段，手机侧根本不存在这个地址
    if a == 198 && (b == 18 || b == 19) {
        return false;
    }
    let _ = (c, d);
    true
}

/// 路由源地址：UDP connect 不发包，只是让内核替我们选出口地址。
fn route_ip() -> Option<String> {
    let s = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    // 8.8.8.8 只是路由计算的目标，不真的发数据
    s.connect(("8.8.8.8", 80)).ok()?;
    let ip = s.local_addr().ok()?.ip().to_string();
    // 隧道地址宁可不用，让上层提示「没探测到局域网 IP」
    if is_usable_lan_ip(&ip) {
        Some(ip)
    } else {
        None
    }
}

/// 生成二维码 SVG（前端直接内嵌渲染）。
pub fn qr_svg(text: &str) -> CoreResult<String> {
    use qrcode::render::svg;
    use qrcode::QrCode;
    let code = QrCode::new(text.as_bytes())
        .map_err(|e| CoreError::Other(format!("生成二维码失败：{e}")))?;
    Ok(code
        .render::<svg::Color>()
        .dark_color(svg::Color("#111114"))
        .light_color(svg::Color("#ffffff"))
        .min_dimensions(220, 220)
        .build())
}

// ---------------------------------------------------------------- 服务循环

fn accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    roots: Arc<Vec<Root>>,
    downloads: Arc<AtomicU64>,
    token: String,
) {
    let active = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                // 连接数上限：超了就回一句 503，别把线程吃光
                if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    let msg = "服务器忙，请稍后重试".as_bytes();
                    let mut resp = format!(
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        msg.len()
                    )
                    .into_bytes();
                    resp.extend_from_slice(msg);
                    let _ = write_all(stream, &resp);
                    continue;
                }
                let roots_c = roots.clone();
                let dl_c = downloads.clone();
                let token_c = token.clone();
                let active_c = active.clone();
                std::thread::spawn(move || {
                    handle_conn(stream, &roots_c, &dl_c, &token_c);
                    active_c.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => break,
        }
    }
}

/// 一次性语义：读请求 → 回响应 → 关闭。
fn handle_conn(mut stream: TcpStream, roots: &[Root], downloads: &AtomicU64, token: &str) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let Some(req) = read_request(&mut stream) else {
        return;
    };
    let head = req.method == "HEAD";
    if req.method != "GET" && !head {
        let _ = send_text(&mut stream, "405 Method Not Allowed", "只支持 GET / HEAD", head);
        return;
    }

    let prefix = format!("/s/{token}");
    let path = req.path.as_str();
    if path != prefix && path != format!("{prefix}/") && !path.starts_with(&format!("{prefix}/")) {
        let _ = send_text(&mut stream, "404 Not Found", "链接无效或已停止共享", head);
        return;
    }
    let rest = path.strip_prefix(&prefix).unwrap_or("").trim_start_matches('/');

    if rest.is_empty() {
        let body = render_index(roots, token, downloads.load(Ordering::Relaxed));
        let _ = send_bytes(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            body.as_bytes(),
            head,
            &[],
        );
        return;
    }

    // 应用图标：页内 logo 和 favicon 都指向它（token 前缀已在上一步校验）
    if rest == "icon.png" {
        let _ = send_bytes(
            &mut stream,
            "200 OK",
            "image/png",
            ICON_PNG,
            head,
            &[("Cache-Control", "public, max-age=86400".to_string())],
        );
        return;
    }

    // /f/<id>/<相对路径> 下载；/d/<id>/<相对路径> 浏览目录
    let mut it = rest.splitn(3, '/');
    let kind = it.next().unwrap_or("");
    let id: usize = match it.next().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => {
            let _ = send_text(&mut stream, "404 Not Found", "链接无效", head);
            return;
        }
    };
    let rel = it.next().unwrap_or("");
    let Some(root) = roots.iter().find(|r| r.id == id) else {
        let _ = send_text(&mut stream, "404 Not Found", "共享项不存在", head);
        return;
    };
    let Some(decoded) = percent_decode(rel) else {
        let _ = send_text(&mut stream, "400 Bad Request", "路径编码有误", head);
        return;
    };
    let Some(target) = resolve(root, &decoded) else {
        let _ = send_text(&mut stream, "404 Not Found", "文件不存在", head);
        return;
    };

    match kind {
        "f" => {
            if target.is_dir() {
                let _ = send_text(&mut stream, "404 Not Found", "这是一个文件夹", head);
                return;
            }
            serve_file(&mut stream, &target, &req, head);
            if !head {
                downloads.fetch_add(1, Ordering::Relaxed);
            }
        }
        "d" => {
            if !target.is_dir() {
                let _ = send_text(&mut stream, "404 Not Found", "这不是一个文件夹", head);
                return;
            }
            let body = render_dir(root, &decoded, &target, token);
            let _ = send_bytes(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                body.as_bytes(),
                head,
                &[],
            );
        }
        _ => {
            let _ = send_text(&mut stream, "404 Not Found", "链接无效", head);
        }
    }
}

struct Request {
    method: String,
    /// 已去掉 query string 的路径
    path: String,
    range: Option<String>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf = [0u8; 2048];
    let mut head = Vec::new();
    loop {
        if head.len() > 16 * 1024 {
            return None;
        }
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
        if find(&head, b"\r\n\r\n").is_some() {
            break;
        }
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let raw_path = first.next()?.split('?').next()?.to_string();
    let mut range = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("range") {
                range = Some(v.trim().to_string());
            }
        }
    }
    Some(Request {
        method,
        path: raw_path,
        range,
    })
}

fn serve_file(stream: &mut TcpStream, path: &Path, req: &Request, head: bool) {
    let Ok(mut file) = fs::File::open(path) else {
        let _ = send_text(stream, "404 Not Found", "文件不存在", head);
        return;
    };
    let Ok(meta) = file.metadata() else {
        let _ = send_text(stream, "500 Internal Server Error", "读取文件失败", head);
        return;
    };
    let len = meta.len();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".into());
    let mime = mime_of(&name);
    // 只对浏览器能安全内联展示的类型用 inline；其余一律下载
    let inline = mime.starts_with("image/")
        || mime.starts_with("video/")
        || mime.starts_with("audio/")
        || mime == "application/pdf"
        || mime == "text/plain; charset=utf-8";

    let disposition = format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        ascii_filename(&name),
        url_encode(&name)
    );

    let mut extra = vec![
        ("Accept-Ranges", "bytes".to_string()),
        ("Content-Disposition", disposition),
    ];

    // Range：视频拖进度条 / 断点续传都靠它
    if let Some((start, end)) = req.range.as_deref().and_then(|r| parse_range(r, len)) {
        if start > end || start >= len {
            extra.push(("Content-Range", format!("bytes */{len}")));
            let _ = send_bytes(
                stream,
                "416 Range Not Satisfiable",
                "text/plain; charset=utf-8",
                b"",
                head,
                &extra,
            );
            return;
        }
        let count = end - start + 1;
        extra.push(("Content-Range", format!("bytes {start}-{end}/{len}")));
        if !head && file.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let _ = send_head(stream, "206 Partial Content", mime, count, &extra);
        if !head {
            let _ = copy_n(stream, &mut file, count);
        }
        return;
    }

    let _ = send_head(stream, "200 OK", mime, len, &extra);
    if !head {
        let _ = copy_n(stream, &mut file, len);
    }
}

fn copy_n(stream: &mut TcpStream, file: &mut fs::File, mut remaining: u64) -> std::io::Result<()> {
    let mut buf = vec![0u8; CHUNK];
    while remaining > 0 {
        let want = remaining.min(CHUNK as u64) as usize;
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    stream.flush()
}

/// `bytes=0-99` / `bytes=100-` / `bytes=-500`（后缀）
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    if len == 0 {
        return None;
    }
    if a.is_empty() {
        let suffix: u64 = b.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = len.saturating_sub(suffix);
        return Some((start, len - 1));
    }
    let start: u64 = a.trim().parse().ok()?;
    let end = if b.trim().is_empty() {
        len - 1
    } else {
        b.trim().parse::<u64>().ok()?.min(len - 1)
    };
    Some((start, end))
}

fn send_head(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    len: u64,
    extra: &[(&str, String)],
) -> std::io::Result<()> {
    let mut headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\nConnection: close\r\n"
    );
    for (k, v) in extra {
        headers.push_str(&format!("{k}: {v}\r\n"));
    }
    headers.push_str("\r\n");
    stream.write_all(headers.as_bytes())
}

fn send_bytes(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    head: bool,
    extra: &[(&str, String)],
) -> std::io::Result<()> {
    send_head(stream, status, content_type, body.len() as u64, extra)?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn send_text(
    stream: &mut TcpStream,
    status: &str,
    body: &str,
    head: bool,
) -> std::io::Result<()> {
    send_bytes(
        stream,
        status,
        "text/plain; charset=utf-8",
        body.as_bytes(),
        head,
        &[],
    )
}

fn write_all(mut stream: TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

// ---------------------------------------------------------------- 路径

/// 把 URL 里的相对路径解析到共享根内。任何 `..` 或 canonicalize 后跑出根目录的
/// 结果都返回 `None`（符号链接也逃不出去）。
fn resolve(root: &Root, rel: &str) -> Option<PathBuf> {
    let mut p = root.canonical.clone();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        p.push(seg);
    }
    let c = p.canonicalize().ok()?;
    if c.starts_with(&root.canonical) {
        Some(c)
    } else {
        None
    }
}

/// 最小百分号解码（路径里的空格、中文）。非法转义返回 None。
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

// ---------------------------------------------------------------- 渲染

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Content-Disposition 的 ASCII 兜底名：非 ASCII 换成 `_`，引号转义。
fn ascii_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii() && c != '"' && c != '\\' && !c.is_control() {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        // .html 一律当纯文本：共享目录里的页面不能在本服务源下执行脚本
        "html" | "htm" | "xhtml" => "text/plain; charset=utf-8",
        "txt" | "md" | "log" | "csv" | "tsv" => "text/plain; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "css" | "js" | "mjs" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "dmg" => "application/x-apple-diskimage",
        _ => "application/octet-stream",
    }
}

const PAGE_CSS: &str = "body{font-family:-apple-system,BlinkMacSystemFont,'PingFang SC',sans-serif;\
margin:0;background:#f5f5f7;color:#1d1d1f;-webkit-font-smoothing:antialiased}\
.wrap{max-width:720px;margin:0 auto;padding:28px 18px 40px}\
.hero{display:flex;align-items:center;gap:10px;margin-bottom:4px}\
.logo{width:30px;height:30px;border-radius:9px;display:block}\
h1{font-size:19px;margin:0}\
.sub{color:#86868b;font-size:12.5px;margin:2px 0 18px}\
.card{background:#fff;border-radius:14px;box-shadow:0 1px 3px rgba(0,0,0,.07);overflow:hidden}\
.row{display:flex;align-items:center;gap:12px;padding:13px 16px;border-top:1px solid #f0f0f2;\
text-decoration:none;color:inherit}\
.row:first-child{border-top:none}\
.row:active{background:#f7f7f9}\
.ico{width:34px;height:34px;border-radius:9px;display:grid;place-items:center;font-size:17px;\
background:#f2f2f7;flex:0 0 34px}\
.ico.dir{background:#e8f0fe}\
.name{flex:1;min-width:0;font-size:14px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}\
.meta{color:#a1a1a6;font-size:11.5px;white-space:nowrap}\
.crumb{padding:12px 16px;border-bottom:1px solid #f0f0f2;font-size:12.5px;color:#86868b}\
.crumb a{color:#0a84ff;text-decoration:none}\
.empty{padding:36px 16px;text-align:center;color:#a1a1a6;font-size:13px}\
.foot{text-align:center;color:#b0b0b5;font-size:11.5px;margin-top:16px;line-height:1.7}\
.badge{display:inline-block;background:#f2f2f7;color:#6e6e73;border-radius:5px;\
font-size:10.5px;padding:1px 6px;margin-left:6px}";

fn shell(title: &str, token: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1,viewport-fit=cover\">\
<title>{}</title><link rel=\"icon\" type=\"image/png\" href=\"/s/{token}/icon.png\">\
<style>{PAGE_CSS}</style></head><body><div class=\"wrap\">\
<div class=\"hero\"><img class=\"logo\" src=\"/s/{token}/icon.png\" alt=\"MacRPA\"><h1>MacRPA 文件共享</h1></div>\
<div class=\"sub\">同一局域网内可直接打开 · 只读</div>{}</div></body></html>",
        esc(title),
        body
    )
}

fn render_index(roots: &[Root], token: &str, downloads: u64) -> String {
    let mut rows = String::new();
    for r in roots {
        let href = if r.is_dir {
            format!("/s/{token}/d/{}", r.id)
        } else {
            format!("/s/{token}/f/{}", r.id)
        };
        let meta = if r.is_dir {
            format!("文件夹 · {} 项", r.count)
        } else {
            human_size(r.size)
        };
        rows.push_str(&format!(
            "<a class=\"row\" href=\"{}\"><span class=\"ico{}\">{}</span>\
<span class=\"name\">{}</span><span class=\"meta\">{}</span></a>",
            href,
            if r.is_dir { " dir" } else { "" },
            if r.is_dir { "📁" } else { "📄" },
            esc(&r.name),
            meta
        ));
    }
    if rows.is_empty() {
        rows.push_str("<div class=\"empty\">还没有共享任何文件</div>");
    }
    let foot = if downloads > 0 {
        format!("已下载 {downloads} 次 · 由 MacRPA 在局域网内提供")
    } else {
        "由 MacRPA 在局域网内提供 · 关闭共享后链接立即失效".to_string()
    };
    shell(
        "文件共享",
        token,
        &format!(
            "<div class=\"card\">{rows}</div><div class=\"foot\">{foot}</div>"
        ),
    )
}

fn render_dir(root: &Root, rel: &str, dir: &Path, token: &str) -> String {
    // 面包屑：从共享根到当前目录，每级都可点
    let mut crumbs = format!(
        "<a href=\"/s/{token}/d/{}\">{}</a>",
        root.id,
        esc(&root.name)
    );
    let mut acc: Vec<String> = Vec::new();
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        acc.push(seg.to_string());
        crumbs.push_str(&format!(
            " / <a href=\"/s/{token}/d/{}/{}\">{}</a>",
            root.id,
            acc.iter()
                .map(|s| url_encode(s))
                .collect::<Vec<_>>()
                .join("/"),
            esc(seg)
        ));
    }

    let mut entries: Vec<(String, bool, u64)> = Vec::new();
    if let Ok(it) = fs::read_dir(dir) {
        for e in it.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name == ".DS_Store" || name.starts_with("._") {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            entries.push((name, m.is_dir(), m.len()));
        }
    }
    // 文件夹在前，同类按名字排（Finder 的习惯）
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));

    let mut rows = String::new();
    for (name, is_dir, size) in entries {
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let encoded = child_rel
            .split('/')
            .map(url_encode)
            .collect::<Vec<_>>()
            .join("/");
        let href = if is_dir {
            format!("/s/{token}/d/{}/{encoded}", root.id)
        } else {
            format!("/s/{token}/f/{}/{encoded}", root.id)
        };
        let meta = if is_dir {
            "文件夹".to_string()
        } else {
            human_size(size)
        };
        rows.push_str(&format!(
            "<a class=\"row\" href=\"{}\"><span class=\"ico{}\">{}</span>\
<span class=\"name\">{}</span><span class=\"meta\">{}</span></a>",
            href,
            if is_dir { " dir" } else { "" },
            if is_dir { "📁" } else { "📄" },
            esc(&name),
            meta
        ));
    }
    if rows.is_empty() {
        rows.push_str("<div class=\"empty\">这个文件夹是空的</div>");
    }
    shell(
        &root.name,
        token,
        &format!(
            "<div class=\"card\"><div class=\"crumb\">{crumbs}</div>{rows}</div>\
<div class=\"foot\">只读共享 · 点文件即可下载 / 预览</div>"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("macrpa-share-{}-{name}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    /// 发一个原始请求，返回 (状态码, 完整响应文本)
    fn get(port: u16, path: &str) -> (u16, String) {
        let (code, bytes) = raw(port, &format!("GET {path} HTTP/1.1\r\nHost: t\r\n\r\n"));
        (code, String::from_utf8_lossy(&bytes).to_string())
    }

    fn raw(port: u16, req: &str) -> (u16, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
        let code = String::from_utf8_lossy(&buf)
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        (code, buf)
    }

    fn body(bytes: &[u8]) -> &[u8] {
        let pos = find(bytes, b"\r\n\r\n").unwrap();
        &bytes[pos + 4..]
    }

    #[test]
    fn index_and_download_roundtrip() {
        let dir = tmp("index");
        fs::write(dir.join("报告.txt"), "hello 文件").unwrap();
        fs::write(dir.join("包.zip"), b"PK\x03\x04binary").unwrap();
        let mut srv = ShareServer::start(&[dir.join("报告.txt"), dir.join("包.zip")]).unwrap();
        let (port, token) = (srv.info.port, srv.info.token.clone());

        let (code, page) = get(port, &format!("/s/{token}"));
        assert_eq!(code, 200);
        assert!(page.contains("报告.txt"));
        assert!(page.contains("MacRPA 文件共享"));

        // 文本类 inline（浏览器直接看），二进制类 attachment（下载）
        let (code, res) = get(port, &format!("/s/{token}/f/0"));
        assert_eq!(code, 200);
        assert_eq!(body(res.as_bytes()), "hello 文件".as_bytes());
        assert!(res.contains("Content-Disposition: inline"), "{res}");
        let (code, res) = get(port, &format!("/s/{token}/f/1"));
        assert_eq!(code, 200);
        assert!(res.contains("Content-Disposition: attachment"), "{res}");
        assert_eq!(srv.downloads(), 2);

        // 错误 token / 其他路径
        let (code, res) = get(port, "/s/wrong");
        assert_eq!(code, 404);
        assert!(!res.contains("报告"));
        let (code, _) = get(port, "/");
        assert_eq!(code, 404);

        // POST 拒绝
        let (code, _) = raw(port, &format!("POST /s/{token} HTTP/1.1\r\nHost: t\r\n\r\n"));
        assert_eq!(code, 405);

        srv.stop();
        assert!(!srv.is_running());
        assert!(TcpStream::connect_timeout(
            &format!("127.0.0.1:{port}").parse().unwrap(),
            Duration::from_millis(400)
        )
        .is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn range_requests_slice_the_file() {
        let dir = tmp("range");
        let path = dir.join("data.bin");
        fs::write(&path, (0..100u8).collect::<Vec<_>>()).unwrap();
        let srv = ShareServer::start(&[path]).unwrap();
        let token = srv.info.token.clone();

        let (code, bytes) = raw(
            srv.info.port,
            &format!("GET /s/{token}/f/0 HTTP/1.1\r\nHost: t\r\nRange: bytes=10-19\r\n\r\n"),
        );
        assert_eq!(code, 206, "{}", String::from_utf8_lossy(&bytes));
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("Content-Range: bytes 10-19/100"), "{text}");
        assert_eq!(body(&bytes), &(10u8..20).collect::<Vec<_>>()[..]);

        // 后缀 Range
        let (code, bytes) = raw(
            srv.info.port,
            &format!("GET /s/{token}/f/0 HTTP/1.1\r\nHost: t\r\nRange: bytes=-5\r\n\r\n"),
        );
        assert_eq!(code, 206);
        assert_eq!(body(&bytes), &[95, 96, 97, 98, 99]);
    }

    #[test]
    fn traversal_and_symlink_escape_are_rejected() {
        let dir = tmp("trav");
        fs::create_dir_all(dir.join("pub")).unwrap();
        fs::write(dir.join("pub/ok.txt"), "ok").unwrap();
        fs::write(dir.join("secret.txt"), "SECRET").unwrap();
        let srv = ShareServer::start(&[dir.join("pub")]).unwrap();
        let token = srv.info.token.clone();

        for bad in [
            format!("/s/{token}/f/0/../secret.txt"),
            format!("/s/{token}/f/0/%2e%2e/secret.txt"),
            format!("/s/{token}/d/0/..%2f"),
        ] {
            let (code, text) = get(srv.info.port, &bad);
            assert_eq!(code, 404, "{bad} 应该被拒绝");
            assert!(!text.contains("SECRET"));
        }

        // 正常子路径仍然能下
        let (code, res) = get(srv.info.port, &format!("/s/{token}/f/0/ok.txt"));
        assert_eq!(code, 200);
        assert_eq!(body(res.as_bytes()), b"ok");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn directory_listing_and_nested_paths() {
        let dir = tmp("dir");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        fs::write(dir.join("sub/b.txt"), "b").unwrap();
        fs::write(dir.join(".DS_Store"), "x").unwrap();
        let srv = ShareServer::start(&[dir.clone()]).unwrap();
        let token = srv.info.token.clone();

        let (code, page) = get(srv.info.port, &format!("/s/{token}/d/0"));
        assert_eq!(code, 200);
        assert!(page.contains("a.txt") && page.contains("sub"));
        assert!(!page.contains(".DS_Store"), "隐藏文件不该出现");

        let (code, page) = get(srv.info.port, &format!("/s/{token}/d/0/sub"));
        assert_eq!(code, 200);
        assert!(page.contains("b.txt"));

        let (code, res) = get(srv.info.port, &format!("/s/{token}/f/0/sub/b.txt"));
        assert_eq!(code, 200);
        assert_eq!(body(res.as_bytes()), b"b");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn percent_decoding_and_html_escape() {
        assert_eq!(percent_decode("a%20b").as_deref(), Some("a b"));
        assert_eq!(
            percent_decode("%E6%8A%A5%E5%91%8A").as_deref(),
            Some("报告")
        );
        assert!(percent_decode("bad%2").is_none());
        assert!(percent_decode("bad%zz").is_none());

        let dir = tmp("escape");
        fs::write(dir.join("<script>.txt"), "x").unwrap();
        let srv = ShareServer::start(&[dir.clone()]).unwrap();
        let (code, page) = get(srv.info.port, &format!("/s/{}/d/0", srv.info.token));
        assert_eq!(code, 200);
        assert!(!page.contains("<script>.txt"));
        assert!(page.contains("&lt;script&gt;.txt"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn html_files_are_served_as_plain_text() {
        let dir = tmp("html");
        let p = dir.join("evil.html");
        fs::write(&p, "<script>alert(1)</script>").unwrap();
        let srv = ShareServer::start(&[p]).unwrap();
        let (code, res) = get(srv.info.port, &format!("/s/{}/f/0", srv.info.token));
        assert_eq!(code, 200);
        assert!(res.contains("Content-Type: text/plain"), "{res}");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn empty_selection_is_an_error() {
        assert!(ShareServer::start(&[]).is_err());
    }

    /// 「停止共享后链接立即失效」是界面上写死的承诺，必须真的做到：
    /// accept 线程退出 → listener 析构 → 端口关闭。
    #[test]
    fn stop_closes_the_port() {
        let dir = tmp("stop");
        fs::write(dir.join("a.txt"), "x").unwrap();
        let mut srv = ShareServer::start(&[dir.join("a.txt")]).unwrap();
        let (port, token) = (srv.info.port, srv.info.token.clone());
        assert_eq!(get(port, &format!("/s/{token}")).0, 200);

        srv.stop();
        assert!(!srv.is_running());
        assert!(
            TcpStream::connect(("127.0.0.1", port)).is_err(),
            "停止后端口 {port} 仍然接受连接"
        );
    }

    #[test]
    fn lan_ip_is_an_ip() {
        let ip = lan_ip();
        assert!(ip.parse::<std::net::IpAddr>().is_ok(), "{ip}");
    }

    /// 开了 TUN 代理的机器：默认路由在 utun 上，但手机要连的是 en0。
    const IFCONFIG_TUN: &str = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
gif0: flags=8010<POINTOPOINT,MULTICAST> mtu 1280
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tether a4:83:e7:11:22:33
\tinet6 fe80::1c2b:3f4d:5e6f:7081%en0 prefixlen 64 secured scopeid 0xb
\tinet 192.168.31.47 netmask 0xffffff00 broadcast 192.168.31.255
utun3: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1500
\tinet 198.18.0.1 --> 198.18.0.1 netmask 0xffffffff
awdl0: flags=8843<UP,BROADCAST,RUNNING,SIMPLEX,MULTICAST> mtu 1500
\tinet6 fe80::c0ff:ee11:2233:4455%awdl0 prefixlen 64 scopeid 0xd
";

    #[test]
    fn lan_ip_prefers_the_real_nic_over_the_tunnel() {
        assert_eq!(pick_lan_ip(IFCONFIG_TUN).as_deref(), Some("192.168.31.47"));
    }

    #[test]
    fn lan_ip_falls_back_when_only_a_tunnel_exists() {
        let only_tunnel = "\
lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
\tinet 127.0.0.1 netmask 0xff000000
utun3: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1500
\tinet 198.18.0.1 --> 198.18.0.1 netmask 0xffffffff
";
        // 没有可用地址时返回 None，交给上层提示「只有本机能访问」
        assert_eq!(pick_lan_ip(only_tunnel), None);
    }

    #[test]
    fn self_assigned_and_fake_ip_are_rejected() {
        assert!(!is_usable_lan_ip("169.254.10.9"));
        assert!(!is_usable_lan_ip("198.18.0.1"));
        assert!(!is_usable_lan_ip("198.19.255.254"));
        assert!(!is_usable_lan_ip("127.0.0.1"));
        assert!(!is_usable_lan_ip("0.0.0.0"));
        assert!(!is_usable_lan_ip("192.168.1"));
        assert!(!is_usable_lan_ip("300.1.1.1"));
        assert!(is_usable_lan_ip("192.168.31.47"));
        assert!(is_usable_lan_ip("10.0.0.7"));
        assert!(is_usable_lan_ip("198.20.0.1"));
    }

    #[test]
    fn qr_svg_is_svg() {
        let svg = qr_svg("http://192.168.1.5:40000/s/abc").unwrap();
        assert!(svg.contains("<svg"), "{svg:.120}");
        assert!(svg.contains("</svg>"));
    }
}
