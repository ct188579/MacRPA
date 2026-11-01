//! HLS（m3u8）下载：解析播放列表 → 并发拉分片 → AES-128 解密 → 拼成单个文件。
//!
//! 为什么自己实现而不调第三方解析服务：m3u8 是个纯文本清单，规范小且稳定，
//! 解析 + 下载的分片都是标准的 HTTP GET。走自己的实现没有接口失效风险，
//! 也不会把用户的地址和 cookie 交给别人的服务器。
//!
//! **不支持**：DRM（SAMPLE-AES / FairPlay / Widevine）、直播追播。
//! 这两类要么需要密钥服务器鉴权，要么需要一个常驻的追流进程，都不属于"节点跑完就结束"的语义。

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aes::Aes128;
use cbc::cipher::block_padding::NoPadding;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use cbc::Decryptor;

use crate::error::{CoreError, CoreResult};
use crate::http;

/// 单片最多试几次。HLS 分片偶发 5xx / 连接重置很常见，一次失败不该拖垮整条流程。
const SEGMENT_RETRIES: u32 = 3;
/// 同时下载的分片数上限。再高对单个源站没有收益，反而更容易被限流。
const MAX_CONCURRENCY: u32 = 16;

/// master 播放列表里的一路清晰度。
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub bandwidth: u64,
    /// 形如 `1280x720`；只有音频流时为空
    pub resolution: String,
    pub uri: String,
}

/// 分片加密参数。方法只支持 `AES-128`；其他值（SAMPLE-AES 等）视为 DRM。
#[derive(Debug, Clone, PartialEq)]
pub struct KeyInfo {
    pub method: String,
    pub uri: String,
    /// `0x` 开头的十六进制 IV；缺省时按媒体序号生成
    pub iv: Option<String>,
}

/// 一个分片：地址、所属媒体序号（决定默认 IV）、加密参数。
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub url: String,
    pub seq: u64,
    pub key: Option<KeyInfo>,
}

/// 媒体播放列表解析结果。
#[derive(Debug, Clone, Default)]
pub struct Media {
    pub segments: Vec<Segment>,
    /// `#EXT-X-MAP` 的初始化段（fMP4 才有）
    pub init: Option<String>,
    /// 所有 `#EXTINF` 之和
    pub duration_secs: f64,
    /// 没有 `#EXT-X-ENDLIST` = 直播/事件流
    pub live: bool,
}

/// 下载参数。
pub struct DownloadOpts<'a> {
    pub url: &'a str,
    pub output: &'a str,
    /// `best` / `smallest`；也接受 `720p` 这类分辨率偏好
    pub quality: &'a str,
    pub concurrency: u32,
    pub headers: Vec<String>,
    pub timeout_secs: u64,
    /// 下完用本机 ffmpeg 无损转封装成 mp4
    pub remux: bool,
    pub cancel: Option<Arc<AtomicBool>>,
}

/// 下载结果，交给节点写进日志 / 变量。
#[derive(Debug, Clone)]
pub struct DownloadSummary {
    pub path: String,
    pub segments: usize,
    pub bytes: u64,
    pub duration_secs: f64,
    /// 实际选中的清晰度（`1280x720` 或 `仅音频`）；没有 master 时为空
    pub quality: String,
}

// ---------------------------------------------------------------- 解析

/// 解析属性列表（`BANDWIDTH=1280000,RESOLUTION=1280x720`）。
///
/// 不能无脑按逗号切：`CODECS="avc1.4d401f,mp4a.40.2"` 这种引号里就带逗号，
/// 一刀切会把一个值拆成两个属性。
fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut key = String::new();
    let mut val = String::new();
    let mut in_key = true;
    let mut quoted = false;
    let mut has_val = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                // 引号本身不进值
            }
            ',' if !quoted => {
                if !key.trim().is_empty() {
                    out.push((key.trim().to_ascii_uppercase(), val.trim().to_string()));
                }
                key.clear();
                val.clear();
                in_key = true;
                has_val = false;
            }
            '=' if !quoted && in_key => {
                in_key = false;
                has_val = true;
            }
            _ => {
                if in_key {
                    key.push(c);
                } else {
                    val.push(c);
                }
            }
        }
    }
    if has_val && !key.trim().is_empty() {
        out.push((key.trim().to_ascii_uppercase(), val.trim().to_string()));
    }
    out
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// 是不是 master 播放列表（有多路清晰度可选）。
pub fn is_master(text: &str) -> bool {
    text.lines()
        .any(|l| l.trim_start().starts_with("#EXT-X-STREAM-INF:"))
}

/// 解析 master 播放列表，按出现顺序返回各路清晰度。
pub fn parse_master(text: &str) -> Vec<Variant> {
    let mut out = Vec::new();
    let mut pending: Option<(u64, String)> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attrs = parse_attrs(rest);
            let bandwidth = attr(&attrs, "BANDWIDTH")
                .and_then(|b| b.parse::<u64>().ok())
                .unwrap_or(0);
            let resolution = attr(&attrs, "RESOLUTION").unwrap_or("").to_string();
            pending = Some((bandwidth, resolution));
        } else if !line.starts_with('#') {
            if let Some((bandwidth, resolution)) = pending.take() {
                out.push(Variant {
                    bandwidth,
                    resolution,
                    uri: line.to_string(),
                });
            }
        }
    }
    out
}

/// 解析媒体播放列表。地址按 `base` 解析成绝对地址。
pub fn parse_media(text: &str, base: &str) -> Media {
    let mut media = Media::default();
    let mut seq: u64 = 0;
    let mut key: Option<KeyInfo> = None;
    let mut duration: f64 = 0.0;
    let mut has_endlist = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = rest.trim().parse::<u64>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attrs(rest);
            let method = attr(&attrs, "METHOD").unwrap_or("NONE").to_ascii_uppercase();
            if method == "NONE" {
                key = None;
            } else {
                key = Some(KeyInfo {
                    method,
                    uri: attr(&attrs, "URI")
                        .map(|u| resolve_url(base, u))
                        .unwrap_or_default(),
                    iv: attr(&attrs, "IV").map(|v| v.to_string()),
                });
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(uri) = attr(&parse_attrs(rest), "URI") {
                media.init = Some(resolve_url(base, uri));
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            // `#EXTINF:9.009,` — 逗号后是标题，可以忽略
            let num = rest.split(',').next().unwrap_or("").trim();
            duration += num.parse::<f64>().unwrap_or(0.0);
        } else if line == "#EXT-X-ENDLIST" {
            has_endlist = true;
        } else if !line.starts_with('#') {
            media.segments.push(Segment {
                url: resolve_url(base, line),
                seq,
                key: key.clone(),
            });
            // 媒体序号随分片递增：没显式 IV 时它决定每个分片的 IV
            seq += 1;
        }
    }

    media.duration_secs = duration;
    media.live = !has_endlist;
    media
}

/// 把清单里的相对地址解析成绝对地址。
///
/// 只覆盖 HLS 实际会出现的三种写法：绝对地址、协议相对（`//host/...`）、
/// 以 `/` 开头的站点根路径、以及相对于清单所在目录的路径。
pub fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    let (scheme, rest) = match base.split_once("://") {
        Some((s, r)) => (s, r),
        None => ("https", base),
    };
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .to_string();
    if let Some(proto_rel) = rel.strip_prefix("//") {
        return format!("{scheme}://{proto_rel}");
    }
    if rel.starts_with('/') {
        return format!("{scheme}://{authority}{rel}");
    }
    // 相对路径：丢掉清单文件自己的文件名，再接上相对段。
    // 注意要从 `rest` 里去掉 authority 再找 `/`，否则目录段会带上域名、
    // 拼出来变成 `hosthost/path`。
    let path_part = &rest[authority.len()..];
    let path_only = path_part.split(['?', '#']).next().unwrap_or(path_part);
    let dir = match path_only.rfind('/') {
        Some(i) => &path_only[..=i],
        None => "/",
    };
    format!("{scheme}://{authority}{dir}{rel}")
}

/// 按偏好挑一路清晰度。
///
/// 支持 `best` / `smallest`，以及 `720p`、`1080p` 这类"要在这个高度以下取最高"的写法。
pub fn pick_variant(variants: &[Variant], quality: &str) -> CoreResult<usize> {
    if variants.is_empty() {
        return Err(CoreError::Other("master 播放列表里没有任何清晰度".into()));
    }
    let q = quality.trim().to_ascii_lowercase();
    if q.is_empty() || q == "best" || q == "auto" {
        return Ok(variants
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| (v.bandwidth, height_of(&v.resolution)))
            .map(|(i, _)| i)
            .unwrap_or(0));
    }
    if q == "smallest" || q == "lowest" {
        return Ok(variants
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| (v.bandwidth, height_of(&v.resolution)))
            .map(|(i, _)| i)
            .unwrap_or(0));
    }
    let want = q
        .trim_end_matches('p')
        .parse::<u32>()
        .map_err(|_| CoreError::Other(format!("清晰度「{quality}」不认识（可用 best / smallest / 720p）")))?;
    // 不超过目标高度的最高一路；全都超过时取最低的一路
    let under: Vec<usize> = variants
        .iter()
        .enumerate()
        .filter(|(_, v)| {
            let h = height_of(&v.resolution);
            h > 0 && h <= want
        })
        .map(|(i, _)| i)
        .collect();
    if let Some(i) = under
        .iter()
        .copied()
        .max_by_key(|i| (variants[*i].bandwidth, height_of(&variants[*i].resolution)))
    {
        return Ok(i);
    }
    Ok(variants
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| height_of(&v.resolution).max(1))
        .map(|(i, _)| i)
        .unwrap_or(0))
}

fn height_of(resolution: &str) -> u32 {
    resolution
        .split('x')
        .nth(1)
        .and_then(|h| h.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------- 解密

/// 解一个 AES-128-CBC 加密的分片。
///
/// 按规范解完要去掉 PKCS7 填充；少数编码器不给分片补填充（密文正好整块），
/// 这时解出来不去填充反而更接近原始数据，所以解填充失败就退回裸解结果——
/// 宁可多留几个字节，也不要让整条下载在最后一步失败。
fn decrypt_segment(key: &[u8], iv: &[u8], data: &[u8]) -> CoreResult<Vec<u8>> {
    if key.len() != 16 || iv.len() != 16 {
        return Err(CoreError::Other(format!(
            "AES 密钥/IV 长度不对（key {} 字节，iv {} 字节，都需要 16）",
            key.len(),
            iv.len()
        )));
    }
    if data.is_empty() {
        return Ok(Vec::new());
    }
    // CBC 要求整块，截掉尾巴上多余的不完整块
    let usable = data.len() - data.len() % 16;
    let dec = Decryptor::<Aes128>::new_from_slices(key, iv)
        .map_err(|e| CoreError::Other(format!("初始化 AES 解密失败：{e}")))?;
    let plain = dec
        .decrypt_padded_vec_mut::<NoPadding>(&data[..usable])
        .map_err(|e| CoreError::Other(format!("AES 解密失败：{e}")))?;
    Ok(strip_pkcs7(plain))
}

/// 去掉 PKCS7 填充。
///
/// 用 NoPadding 解密、自己剥填充，而不是让 crate 解填充：解填充失败时
/// 密文已经不可再用，拿不回裸解结果；少数编码器本来就不给分片补填充，
/// 这时按"填充不合法就原样返回"处理，比整条下载在最后一步失败划算。
fn strip_pkcs7(mut v: Vec<u8>) -> Vec<u8> {
    let n = match v.last() {
        Some(n) if (1..=16).contains(n) => *n as usize,
        _ => return v,
    };
    if v.len() >= n && v[v.len() - n..].iter().all(|b| *b as usize == n) {
        v.truncate(v.len() - n);
    }
    v
}

/// 解析 IV：`0x` 十六进制串不足 32 位时左补零；没有就按媒体序号生成。
fn parse_iv(iv: Option<&str>, seq: u64) -> CoreResult<[u8; 16]> {
    match iv {
        Some(raw) => {
            let hex = raw.trim().trim_start_matches("0x").trim_start_matches("0X");
            if hex.is_empty() || hex.len() > 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(CoreError::Other(format!("IV 不是合法的十六进制：{raw}")));
            }
            let padded = format!("{:0>32}", hex);
            let mut out = [0u8; 16];
            for i in 0..16 {
                out[i] = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16)
                    .map_err(|e| CoreError::Other(format!("IV 解析失败：{e}")))?;
            }
            Ok(out)
        }
        None => {
            // 规范：没有 IV 时用媒体序号当 128 位大端整数
            let mut iv = [0u8; 16];
            iv[8..].copy_from_slice(&seq.to_be_bytes());
            Ok(iv)
        }
    }
}

// ---------------------------------------------------------------- 下载

/// 下载一条 m3u8。`output` 可以是文件路径，也可以是已存在的目录（自动命名）。
pub fn download(opts: &DownloadOpts<'_>) -> CoreResult<DownloadSummary> {
    if opts.concurrency > MAX_CONCURRENCY {
        return Err(CoreError::Other(format!(
            "并发数最多 {MAX_CONCURRENCY}，填 {} 会被源站限流",
            opts.concurrency
        )));
    }
    let timeout = if opts.timeout_secs == 0 { 30 } else { opts.timeout_secs };
    let headers = opts.headers.clone();

    // 1. 拉清单。地址本身可能就是媒体列表，也可能是 master
    let first = http::request("GET", opts.url, None, &headers, timeout)?;
    let (media, quality) = if is_master(&first.body) {
        let variants = parse_master(&first.body);
        let idx = pick_variant(&variants, opts.quality)?;
        let chosen = &variants[idx];
        let url = resolve_url(opts.url, &chosen.uri);
        let text = http::request("GET", &url, None, &headers, timeout)?;
        if is_master(&text.body) {
            return Err(CoreError::Other("m3u8 嵌套了 master 播放列表，暂不支持".into()));
        }
        let q = if chosen.resolution.is_empty() {
            format!("{} kbps", chosen.bandwidth / 1000)
        } else {
            chosen.resolution.clone()
        };
        (parse_media(&text.body, &url), q)
    } else {
        (parse_media(&first.body, opts.url), String::new())
    };

    if media.segments.is_empty() {
        return Err(CoreError::Other(
            "播放列表里没有分片——可能地址指向的是 master 之外的页面，或流已经结束".into(),
        ));
    }
    // 分片加密只认 AES-128；其他方法（SAMPLE-AES / SAMPLE-AES-CTR）一律是 DRM
    for seg in &media.segments {
        if let Some(k) = &seg.key {
            if k.method != "AES-128" {
                return Err(CoreError::Other(format!(
                    "这是受保护流（{}），无法下载",
                    k.method
                )));
            }
            if k.uri.is_empty() {
                return Err(CoreError::Other("AES-128 加密但 #EXT-X-KEY 没给 URI".into()));
            }
        }
    }

    // 2. 定输出文件：给目录就自动按时间命名；转封装时强制 .mp4
    let path = resolve_output(opts.output, &media, opts.remux)?;

    // 3. 并发拉分片。按下标预占结果位，最后按顺序拼，保证不串片
    let n = media.segments.len();
    let workers = opts.concurrency.clamp(1, MAX_CONCURRENCY).min(n as u32) as usize;
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let keys: Mutex<std::collections::HashMap<String, Vec<u8>>> = Mutex::new(Default::default());
    let parts: Vec<Mutex<Option<Vec<u8>>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let err: Mutex<Option<String>> = Mutex::new(None);
    let cancel = opts.cancel.clone();
    // 工作线程里只用只读引用：`Option<&Arc<_>>` 是 Copy，闭包按复制捕获，不会被移走
    let cancel_ref = cancel.as_ref();

    let init_bytes = match &media.init {
        Some(u) => Some(fetch_with_retry(u, &headers, timeout, n, cancel_ref)?),
        None => None,
    };

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if failed.load(Ordering::Relaxed) {
                    return;
                }
                if cancel_ref.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
                    failed.store(true, Ordering::Relaxed);
                    *err.lock().unwrap() = Some("已中止".into());
                    return;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    return;
                }
                let seg = &media.segments[i];
                let mut body = match fetch_with_retry(&seg.url, &headers, timeout, n, cancel_ref) {
                    Ok(b) => b,
                    Err(e) => {
                        failed.store(true, Ordering::Relaxed);
                        *err.lock().unwrap() = Some(format!("第 {} 片下载失败：{e}", i + 1));
                        return;
                    }
                };
                if let Some(k) = &seg.key {
                    // 同一个密钥 URL 只拉一次：长视频可能有几百个分片共用一把钥匙
                    let key_bytes = {
                        let mut cache = keys.lock().unwrap();
                        match cache.get(&k.uri) {
                            Some(b) => b.clone(),
                            None => match http::request_raw("GET", &k.uri, None, &headers, timeout) {
                                Ok(r) if r.bytes.len() == 16 => {
                                    cache.insert(k.uri.clone(), r.bytes.clone());
                                    r.bytes
                                }
                                Ok(r) => {
                                    failed.store(true, Ordering::Relaxed);
                                    *err.lock().unwrap() = Some(format!(
                                        "密钥长度不对（{} 字节，AES-128 需要 16）",
                                        r.bytes.len()
                                    ));
                                    return;
                                }
                                Err(e) => {
                                    failed.store(true, Ordering::Relaxed);
                                    *err.lock().unwrap() =
                                        Some(format!("拉取解密密钥失败：{e}"));
                                    return;
                                }
                            },
                        }
                    };
                    let iv = match parse_iv(k.iv.as_deref(), seg.seq) {
                        Ok(v) => v,
                        Err(e) => {
                            failed.store(true, Ordering::Relaxed);
                            *err.lock().unwrap() = Some(e.to_string());
                            return;
                        }
                    };
                    body = match decrypt_segment(&key_bytes, &iv, &body) {
                        Ok(b) => b,
                        Err(e) => {
                            failed.store(true, Ordering::Relaxed);
                            *err.lock().unwrap() = Some(format!("第 {} 片解密失败：{e}", i + 1));
                            return;
                        }
                    };
                }
                *parts[i].lock().unwrap() = Some(body);
            });
        }
    });

    if let Some(msg) = err.lock().unwrap().take() {
        if msg == "已中止" {
            return Err(CoreError::Other("m3u8 下载已中止".into()));
        }
        return Err(CoreError::Other(msg));
    }

    // 4. 顺序拼接写盘
    if let Some(dir) = Path::new(&path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
    }
    let mut file =
        std::fs::File::create(&path).map_err(|e| CoreError::Other(format!("创建文件失败：{e}")))?;
    let mut bytes: u64 = 0;
    if let Some(b) = &init_bytes {
        file.write_all(b)
            .map_err(|e| CoreError::Other(format!("写入初始化段失败：{e}")))?;
        bytes += b.len() as u64;
    }
    for (i, slot) in parts.iter().enumerate() {
        let data = slot.lock().unwrap().take().ok_or_else(|| {
            CoreError::Other(format!("第 {} 片没有下载到内容（内部错误）", i + 1))
        })?;
        file.write_all(&data)
            .map_err(|e| CoreError::Other(format!("写入第 {} 片失败：{e}", i + 1)))?;
        bytes += data.len() as u64;
    }
    file.flush()
        .map_err(|e| CoreError::Other(format!("写入文件失败：{e}")))?;

    // 5. 可选：本机 ffmpeg 无损转封装（TS/fMP4 → 标准 mp4，兼容更多播放器）
    let final_path = if opts.remux {
        remux_to_mp4(&path)?
    } else {
        path
    };

    Ok(DownloadSummary {
        path: final_path,
        segments: n,
        bytes,
        duration_secs: media.duration_secs,
        quality,
    })
}

/// 输出路径：给了目录就按时间命名；要转封装就改成 `.mp4`。
fn resolve_output(output: &str, media: &Media, remux: bool) -> CoreResult<String> {
    let default_ext = if media.init.is_some() || remux { "mp4" } else { "ts" };
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Other("没有指定保存路径".into()));
    }
    let is_dir = trimmed.ends_with('/') || Path::new(trimmed).is_dir();
    let mut path = if is_dir {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        format!(
            "{}/m3u8-{stamp}.{default_ext}",
            trimmed.trim_end_matches('/')
        )
    } else {
        trimmed.to_string()
    };
    if remux {
        let p = Path::new(&path);
        if p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
            != Some("mp4".into())
        {
            path = p.with_extension("mp4").to_string_lossy().into_owned();
        }
    }
    Ok(path)
}

fn fetch_with_retry(
    url: &str,
    headers: &[String],
    timeout: u64,
    _total: usize,
    cancel: Option<&Arc<AtomicBool>>,
) -> CoreResult<Vec<u8>> {
    let mut last = String::new();
    for attempt in 0..SEGMENT_RETRIES {
        if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
            return Err(CoreError::Other("m3u8 下载已中止".into()));
        }
        match http::request_raw("GET", url, None, headers, timeout) {
            Ok(r) => return Ok(r.bytes),
            Err(e) => {
                last = e.to_string();
                // 404 重试没意义（分片真的不存在），其余错误等一下再试
                if last.contains("HTTP 404") {
                    break;
                }
                if attempt + 1 < SEGMENT_RETRIES {
                    std::thread::sleep(std::time::Duration::from_millis(300 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(CoreError::Other(last))
}

/// 用本机 ffmpeg 无损转封装成 mp4（`-c copy`，不重新编码）。
fn remux_to_mp4(input: &str) -> CoreResult<String> {
    let out = Path::new(input)
        .with_extension("remux.mp4")
        .to_string_lossy()
        .into_owned();
    let result = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i", input, "-c", "copy", "-movflags", "+faststart", &out])
        .output();
    let output = match result {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::Other(
                "没找到 ffmpeg：想转封装成 mp4 需要先 `brew install ffmpeg`，或把「转封装」关掉直接留 .ts"
                    .into(),
            ));
        }
        Err(e) => return Err(CoreError::Other(format!("调用 ffmpeg 失败：{e}"))),
    };
    if !output.status.success() {
        let msg = String::from_utf8_lossy(&output.stderr);
        let preview: String = msg.chars().take(300).collect();
        let _ = std::fs::remove_file(&out);
        return Err(CoreError::Other(format!("ffmpeg 转封装失败：{preview}")));
    }
    // 成功就删掉中间文件，只留 mp4
    let _ = std::fs::remove_file(input);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEDIA: &str = "#EXTM3U\n\
#EXT-X-VERSION:3\n\
#EXT-X-TARGETDURATION:10\n\
#EXT-X-MEDIA-SEQUENCE:7\n\
#EXTINF:9.0,\n\
seg-7.ts\n\
#EXTINF:8.5,\n\
seg-8.ts\n\
#EXT-X-ENDLIST\n";

    #[test]
    fn parses_media_playlist_with_relative_urls() {
        let m = parse_media(MEDIA, "https://cdn.example.com/vod/index.m3u8?token=1");
        assert_eq!(m.segments.len(), 2);
        assert_eq!(m.segments[0].url, "https://cdn.example.com/vod/seg-7.ts");
        assert_eq!(m.segments[0].seq, 7);
        assert_eq!(m.segments[1].seq, 8);
        assert!((m.duration_secs - 17.5).abs() < 1e-6);
        assert!(!m.live, "有 ENDLIST 就是点播");
    }

    #[test]
    fn live_playlist_without_endlist_is_flagged() {
        let text = MEDIA.replace("#EXT-X-ENDLIST\n", "");
        assert!(parse_media(&text, "https://a/b.m3u8").live);
    }

    #[test]
    fn master_picks_variant_by_quality() {
        let master = "#EXTM3U\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"\n\
low/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1280x720\n\
high/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080\n\
fhd/index.m3u8\n";
        assert!(is_master(master));
        let v = parse_master(master);
        assert_eq!(v.len(), 3, "引号里的逗号不能拆坏属性");
        assert_eq!(v[2].resolution, "1920x1080");
        assert_eq!(v[0].uri, "low/index.m3u8");
        assert_eq!(pick_variant(&v, "best").unwrap(), 2);
        assert_eq!(pick_variant(&v, "smallest").unwrap(), 0);
        assert_eq!(pick_variant(&v, "720p").unwrap(), 1, "不超过 720 的最高一路");
        assert!(pick_variant(&v, "屎").is_err());
    }

    #[test]
    fn key_and_iv_are_carried_per_segment() {
        let text = "#EXTM3U\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x102030405060708090A0B0C0D0E0F100\n\
#EXTINF:4,\n\
a.ts\n\
#EXT-X-KEY:METHOD=NONE\n\
#EXTINF:4,\n\
b.ts\n\
#EXT-X-ENDLIST\n";
        let m = parse_media(text, "https://x/y/p.m3u8");
        let k = m.segments[0].key.clone().unwrap();
        assert_eq!(k.uri, "https://x/y/key.bin");
        assert_eq!(k.method, "AES-128");
        assert!(m.segments[1].key.is_none(), "NONE 表示后面不再加密");
        let iv = parse_iv(Some("0x102030405060708090A0B0C0D0E0F100"), 0).unwrap();
        assert_eq!(iv[0], 0x10);
        assert_eq!(iv[15], 0x00);
        // 没给 IV 时用媒体序号，大端 16 字节
        let auto = parse_iv(None, 7).unwrap();
        assert_eq!(auto[15], 7);
        assert_eq!(auto[0], 0);
    }

    #[test]
    fn fmp4_init_segment_is_kept() {
        let text = "#EXTM3U\n\
#EXT-X-MAP:URI=\"init.mp4\"\n\
#EXTINF:4,\n\
s1.m4s\n\
#EXT-X-ENDLIST\n";
        let m = parse_media(text, "https://a/b/c.m3u8");
        assert_eq!(m.init.as_deref(), Some("https://a/b/init.mp4"));
    }

    #[test]
    fn resolve_url_handles_the_three_shapes() {
        let base = "https://h.example.com:8443/a/b/list.m3u8?x=1";
        assert_eq!(resolve_url(base, "s.ts"), "https://h.example.com:8443/a/b/s.ts");
        assert_eq!(resolve_url(base, "/root/s.ts"), "https://h.example.com:8443/root/s.ts");
        assert_eq!(resolve_url(base, "//other.com/s.ts"), "https://other.com/s.ts");
        assert_eq!(
            resolve_url(base, "https://cdn/s.ts"),
            "https://cdn/s.ts"
        );
    }

    #[test]
    fn decrypt_roundtrip_uses_pkcs7() {
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit as _};
        let key = [7u8; 16];
        let iv = [9u8; 16];
        let plain = b"hello hls segment".to_vec();
        let enc = cbc::Encryptor::<Aes128>::new_from_slices(&key, &iv)
            .unwrap()
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        let back = decrypt_segment(&key, &iv, &enc).unwrap();
        assert_eq!(back, plain);
    }

    #[test]
    fn decrypt_without_padding_keeps_full_blocks() {
        // 16 字节整块密文：解填充会失败，应退回裸解而不是报错
        let key = [1u8; 16];
        let iv = [2u8; 16];
        let enc: Vec<u8> = (0..16).map(|i| (i * 7) as u8).collect();
        let back = decrypt_segment(&key, &iv, &enc);
        assert!(back.is_ok());
        assert_eq!(back.unwrap().len(), 16);
    }

    #[test]
    fn output_defaults_to_ts_or_mp4_by_content() {
        let ts = Media::default();
        let p = resolve_output("/tmp/x/", &ts, false).unwrap();
        assert!(p.starts_with("/tmp/x/m3u8-") && p.ends_with(".ts"), "{p}");
        let mut fmp4 = Media::default();
        fmp4.init = Some("init".into());
        let p = resolve_output("/tmp/out/video.ts", &fmp4, true).unwrap();
        assert_eq!(p, "/tmp/out/video.mp4", "转封装统一用 mp4 后缀");
    }

    /// 起一个只会吐固定字节的本地 HTTP 服务，验证真实的下载链路。
    fn serve(routes: Vec<(String, Vec<u8>)>) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            // 请求数不定（分片并发 + 密钥缓存），按连接数收敛
            for stream in listener.incoming().take(40) {
                let mut s = match stream {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                let body = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, b)| b.clone())
                    .unwrap_or_else(|| b"not found".to_vec());
                let status = if routes.iter().any(|(p, _)| *p == path) {
                    "200 OK"
                } else {
                    "404 Not Found"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        (port, handle)
    }

    #[test]
    fn downloads_and_decrypts_a_real_playlist() {
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit as _};

        let key = [0x2bu8; 16];
        let iv: [u8; 16] = [
            0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0,
            0xf0, 0x00,
        ];
        let plains: Vec<Vec<u8>> = (0..3)
            .map(|i| format!("TS-SEGMENT-{i}-{}", "x".repeat(40)).into_bytes())
            .collect();
        let enc = |p: &[u8]| {
            cbc::Encryptor::<Aes128>::new_from_slices(&key, &iv)
                .unwrap()
                .encrypt_padded_vec_mut::<Pkcs7>(p)
        };
        let playlist = "#EXTM3U\n\
#EXT-X-MEDIA-SEQUENCE:0\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"/key.bin\",IV=0x102030405060708090A0B0C0D0E0F000\n\
#EXTINF:4,\n\
/seg0.ts\n\
#EXTINF:4,\n\
/seg1.ts\n\
#EXTINF:4,\n\
/seg2.ts\n\
#EXT-X-ENDLIST\n";
        let mut routes = vec![
            ("/index.m3u8".to_string(), playlist.as_bytes().to_vec()),
            ("/key.bin".to_string(), key.to_vec()),
        ];
        for (i, p) in plains.iter().enumerate() {
            routes.push((format!("/seg{i}.ts"), enc(p)));
        }
        let (port, server) = serve(routes);

        let dir = std::env::temp_dir().join(format!("macrpa-m3u8-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join("joined.ts");
        let url = format!("http://127.0.0.1:{port}/index.m3u8");
        let summary = download(&DownloadOpts {
            url: &url,
            output: &out.to_string_lossy(),
            quality: "best",
            concurrency: 3,
            headers: vec![],
            timeout_secs: 5,
            remux: false,
            cancel: None,
        })
        .expect("下载应成功");

        let got = std::fs::read(&out).unwrap();
        let want: Vec<u8> = plains.concat();
        assert_eq!(got, want, "分片要按顺序拼接且正确解密");
        assert_eq!(summary.segments, 3);
        assert_eq!(summary.bytes, want.len() as u64);
        assert!((summary.duration_secs - 12.0).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
        drop(server);
    }
}
