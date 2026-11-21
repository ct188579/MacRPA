//! Android 屏幕镜像（方案 B：scrcpy-server + 本地解码）。
//!
//! 链路：
//! 1. 把内嵌的 `scrcpy-server`（v2.4，约 69 KB）推到手机，用 `app_process` 起服务；
//! 2. `adb forward tcp:<port> localabstract:scrcpy` 把手机的抽象 socket 映射到本机；
//! 3. 读 12 字节 codec meta（codec id / 宽 / 高），之后是 `[12 字节帧头 + H.264 负载]` 循环；
//! 4. 用 openh264 解码成 YUV，转 RGB、压成 JPEG，按 30fps 上限通过事件推给前端。
//!
//! 为什么不用系统 ffmpeg：它只是可选依赖，不能指望用户装；
//! 为什么不做视频层叠加：把 AVSampleBufferDisplayLayer 塞进 WKWebView 层级太脆，
//! 这里用「JPEG 帧 + <img>」虽然多一次编码，但完全跟着 WebView 的生命周期走。

use std::io::{ErrorKind, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use macrpa_core::android;

/// 事件名：分辨率（前端据此把点击坐标换算成设备坐标）
pub const EV_SIZE: &str = "android-mirror://size";
/// 事件名：一帧 JPEG，载荷是 base64（前端拼 data URI）
pub const EV_FRAME: &str = "android-mirror://frame";
/// 事件名：镜像结束，载荷是可选的错误文案
pub const EV_END: &str = "android-mirror://end";

/// 内嵌的 scrcpy 服务端。版本号必须与下面启动参数里的 `2.4` 一致，
/// 服务端会校验第一个参数是否等于自己的版本。
const SERVER_JAR: &[u8] = include_bytes!("../assets/scrcpy-server-v2.4");
const SERVER_VERSION: &str = "2.4";
const REMOTE_JAR: &str = "/data/local/tmp/macrpa-scrcpy-server.jar";

#[derive(Clone, Serialize)]
struct MirrorSize {
    width: u32,
    height: u32,
}

struct Session {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    child: Option<Child>,
    port: u16,
    serial: String,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn err_text<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// 先占一个空闲端口再释放：adb forward 需要具体端口号。
fn free_port() -> Result<u16, String> {
    let l = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("找不到空闲端口：{e}"))?;
    l.local_addr().map(|a| a.port()).map_err(|e| err_text(e))
}

fn adb(serial: &str, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(android::adb_path())
        .arg("-s")
        .arg(serial)
        .args(args)
        .output()
        .map_err(|e| format!("无法执行 adb：{e}"))
}

fn read_exact_timeout(
    sock: &mut TcpStream,
    buf: &mut [u8],
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let mut off = 0;
    while off < buf.len() {
        if stop.load(Ordering::Relaxed) {
            return Err(ErrorKind::Interrupted.into());
        }
        match sock.read(&mut buf[off..]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => off += n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// 解码线程：读流 → 解码 → 压 JPEG → 发事件。
fn pump(sock: TcpStream, app: AppHandle, stop: Arc<AtomicBool>) {
    let mut sock = sock;
    // 读超时也是「停止」的最坏延迟：短一点，关面板时能立刻退出来
    sock.set_read_timeout(Some(Duration::from_millis(400))).ok();

    let mut decoder = match Decoder::new() {
        Ok(d) => d,
        Err(e) => {
            let _ = app.emit(EV_END, format!("H.264 解码器初始化失败：{e}"));
            return;
        }
    };

    let mut header = [0u8; 12];
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut payload = Vec::new();

    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = read_exact_timeout(&mut sock, &mut header, &stop) {
            if e.kind() != ErrorKind::Interrupted {
                let _ = app.emit(EV_END, String::new());
            }
            break;
        }

        let size = u32::from_be_bytes(header[8..12].try_into().unwrap()) as usize;
        if size == 0 || size > 16 * 1024 * 1024 {
            let _ = app.emit(EV_END, "镜像流异常（帧长度不合法）".to_string());
            break;
        }
        payload.resize(size, 0);
        if let Err(e) = read_exact_timeout(&mut sock, &mut payload, &stop) {
            if e.kind() != ErrorKind::Interrupted {
                let _ = app.emit(EV_END, String::new());
            }
            break;
        }

        // 每个 scrcpy 包可能含多个 NAL（配置包就是 SPS + PPS），按起始码切开更稳。
        // 万一拿不到起始码（个别编码器给的是 length-prefixed），退回整包喂给解码器。
        let mut latest: Option<(usize, usize, Vec<u8>)> = None;
        let mut fed = false;
        for nal in openh264::nal_units(&payload) {
            fed = true;
            match decoder.decode(nal) {
                Ok(Some(y)) => {
                    let (w, h) = y.dimensions();
                    if w == 0 || h == 0 {
                        continue;
                    }
                    let mut rgb = vec![0u8; w * h * 3];
                    y.write_rgb8(&mut rgb);
                    latest = Some((w, h, rgb));
                }
                Ok(None) => {}
                Err(e) => tracing::debug!("android mirror decode: {e}"),
            }
        }
        if !fed {
            if let Ok(Some(y)) = decoder.decode(&payload) {
                let (w, h) = y.dimensions();
                if w > 0 && h > 0 {
                    let mut rgb = vec![0u8; w * h * 3];
                    y.write_rgb8(&mut rgb);
                    latest = Some((w, h, rgb));
                }
            }
        }

        let Some((w, h, rgb)) = latest else { continue };

        // 只限制「编码 + 传输」的频率；上面已经逐帧解码过了。
        if last_emit.elapsed() < Duration::from_millis(33) {
            continue;
        }
        last_emit = Instant::now();

        let mut jpeg = Vec::with_capacity(rgb.len() / 8);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 72);
        if enc
            .encode(
                &rgb,
                w as u32,
                h as u32,
                image::ExtendedColorType::Rgb8,
            )
            .is_err()
        {
            continue;
        }
        let _ = app.emit(EV_FRAME, B64.encode(&jpeg));
    }
}

/// 停止当前镜像（内部版本，命令与重复启动都走它）。
fn stop_inner() -> Result<(), String> {
    let Some(mut s) = SESSION.lock().unwrap().take() else {
        return Ok(());
    };
    s.stop.store(true, Ordering::Relaxed);

    // 杀掉 adb shell，再撤掉端口映射会让读线程立刻拿到 EOF
    if let Some(mut c) = s.child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    let _ = adb(&s.serial, &["forward", "--remove", &format!("tcp:{}", s.port)]);
    if let Some(t) = s.thread.take() {
        let _ = t.join();
    }
    Ok(())
}

#[tauri::command]
pub fn android_mirror_start(
    app: AppHandle,
    serial: String,
    max_size: Option<u32>,
) -> Result<(), String> {
    let serial = serial.trim().to_string();
    if serial.is_empty() {
        return Err("请先选择一台 Android 设备".into());
    }
    let _ = stop_inner();

    // 1) 推服务端 jar（每次覆盖，版本跟着 App 走）
    let tmp = std::env::temp_dir().join("macrpa-scrcpy-server.jar");
    std::fs::write(&tmp, SERVER_JAR).map_err(|e| format!("写入临时文件失败：{e}"))?;
    let out = adb(&serial, &["push", &tmp.display().to_string(), REMOTE_JAR])?;
    if !out.status.success() {
        return Err(format!(
            "推送 scrcpy-server 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    // 2) 端口映射。抽象 socket 名固定为 "scrcpy"（未指定 scid 时服务端用这个名字）
    let port = free_port()?;
    let out = adb(
        &serial,
        &[
            "forward",
            &format!("tcp:{port}"),
            "localabstract:scrcpy",
        ],
    )?;
    if !out.status.success() {
        return Err(format!(
            "adb forward 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    // 3) 起服务端。只开视频、不做控制通道；元数据只保留 codec meta，
    //    帧头保留（需要 config 标记来判断 SPS/PPS）。
    let max_size = max_size.unwrap_or(960).clamp(360, 1440);
    let shell = format!(
        "CLASSPATH={REMOTE_JAR} app_process / com.genymobile.scrcpy.Server \
         {SERVER_VERSION} scid=-1 log_level=error audio=false video=true \
         video_codec=h264 max_size={max_size} video_bit_rate=4000000 max_fps=30 \
         tunnel_forward=true control=false cleanup=true \
         send_device_meta=false send_dummy_byte=false send_codec_meta=true send_frame_meta=true"
    );
    let child = Command::new(android::adb_path())
        .arg("-s")
        .arg(&serial)
        .arg("shell")
        .arg(&shell)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动 scrcpy-server 失败：{e}"))?;

    // 4) 连上视频流（服务端启动要几百毫秒，重试到 8 秒）
    let addr: SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|e| err_text(e))?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut sock = loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(400)) {
            Ok(s) => break s,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => {
                let _ = adb(&serial, &["forward", "--remove", &format!("tcp:{port}")]);
                let mut child = child;
                let _ = child.kill();
                return Err(format!(
                    "连不上 scrcpy 服务（{e}）。确认手机已解锁、adb devices 显示 device，\
                     且系统版本 ≥ Android 5.0"
                ));
            }
        }
    };

    // 5) codec meta：12 字节，codec id / 宽 / 高
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut meta = [0u8; 12];
    if let Err(e) = sock.read_exact(&mut meta) {
        let _ = adb(&serial, &["forward", "--remove", &format!("tcp:{port}")]);
        let mut child = child;
        let _ = child.kill();
        return Err(format!("读取镜像元数据失败：{e}"));
    }
    let codec = u32::from_be_bytes(meta[0..4].try_into().unwrap());
    let width = u32::from_be_bytes(meta[4..8].try_into().unwrap());
    let height = u32::from_be_bytes(meta[8..12].try_into().unwrap());
    // 采集失败时服务端会用一个很小的 code 代替 codec id（0 = 只关了视频，1 = 配置错误）
    if codec <= 1 || width == 0 || height == 0 {
        let _ = adb(&serial, &["forward", "--remove", &format!("tcp:{port}")]);
        let mut child = child;
        let _ = child.kill();
        return Err("手机拒绝了画面采集（可能是锁屏或系统限制了录屏）".into());
    }
    if codec != 0x61766331 {
        tracing::warn!("android mirror: unexpected codec id {codec:#x}, still trying H.264");
    }
    let _ = app.emit(EV_SIZE, MirrorSize { width, height });

    let stop = Arc::new(AtomicBool::new(false));
    let app2 = app.clone();
    let stop2 = stop.clone();
    let handle = std::thread::spawn(move || {
        pump(sock, app2, stop2);
    });

    *SESSION.lock().unwrap() = Some(Session {
        stop,
        thread: Some(handle),
        child: Some(child),
        port,
        serial,
    });
    Ok(())
}

#[tauri::command]
pub fn android_mirror_stop() -> Result<(), String> {
    stop_inner()
}

/// 镜像画面上点击：坐标按设备像素传回来，直接走 adb input tap。
#[tauri::command]
pub fn android_mirror_tap(serial: String, x: i32, y: i32) -> Result<(), String> {
    android::tap(&serial, x, y).map_err(err_text)
}

/// 镜像面板上的返回 / Home / 最近任务。
#[tauri::command]
pub fn android_mirror_key(serial: String, keycode: String) -> Result<(), String> {
    android::key(&serial, &keycode).map_err(err_text)
}

/// 镜像画面上的拖拽（ swipe ）。
#[tauri::command]
pub fn android_mirror_swipe(
    serial: String,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    duration_ms: u64,
) -> Result<(), String> {
    android::swipe(&serial, x1, y1, x2, y2, duration_ms).map_err(err_text)
}
