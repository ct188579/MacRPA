//! S1 / S2 技术验证工具（文档 §14 Spike List）。
//!
//! 用法：
//! ```text
//! spike status                  查看权限状态
//! spike apps                    列出有 GUI 的应用
//! spike tree <pid> [depth]      打印某应用的 UI 树摘要
//! spike at <x> <y>              坐标 hit-test + 生成候选选择器
//! spike bench                   对当前所有 GUI 应用跑读取基准（S1）
//! spike actions <pid>           统计 AXPress 可用比例（S2）
//! spike freeapi                 逐个真打免费 API 接口，打印可用性
//! ```
//!
//! 判定标准（来自可行性文档）：
//! - S1：读树成功率 > 95%，节点数 > 0 的应用占比 > 90%
//! - S2：AXPress 可用比例 < 50% 时，必须依赖 CGEvent 兜底（即浏览器重灾区）

use std::collections::HashMap;
use std::process::ExitCode;

use macrpa_ax::NativeAxEngine;
use macrpa_core::geom::Point;
use macrpa_core::ports::{AxEngine, ElementSnapshot, WindowOp};
use macrpa_core::selector::Selector;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("status");
    let engine = NativeAxEngine::new();

    match cmd {
        "status" => {
            print_status(&engine);
            ExitCode::SUCCESS
        }
        "apps" => {
            print_apps(&engine);
            ExitCode::SUCCESS
        }
        "tree" => {
            let pid = args.get(1).and_then(|s| s.parse::<i32>().ok());
            let depth = args.get(2).and_then(|s| s.parse::<usize>().ok()).unwrap_or(4);
            match pid {
                Some(pid) => {
                    print_tree(&engine, pid, depth);
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("用法: spike tree <pid> [depth]");
                    ExitCode::FAILURE
                }
            }
        }
        "at" => {
            let x = args.get(1).and_then(|s| s.parse::<f64>().ok());
            let y = args.get(2).and_then(|s| s.parse::<f64>().ok());
            match (x, y) {
                (Some(x), Some(y)) => {
                    pick_at(&engine, Point::new(x, y));
                    ExitCode::SUCCESS
                }
                _ => {
                    eprintln!("用法: spike at <x> <y>");
                    ExitCode::FAILURE
                }
            }
        }
        "bench" => bench(&engine),
        "sysinfo" => {
            let what = args.get(1).map(|s| s.as_str()).unwrap_or("all");
            // 前台应用要靠 AppKit 枚举（不需要辅助功能权限），
            // 引擎里这一步由 `ax.running_apps()` 提供，这里照抄同样的做法
            let front = engine.running_apps().ok().and_then(|apps| {
                apps.into_iter()
                    .find(|a| a.is_frontmost)
                    .map(|a| macrpa_core::sysinfo::FrontApp {
                        name: a.name,
                        bundle_id: a.bundle_id.unwrap_or_default(),
                        pid: a.pid,
                    })
            });
            match macrpa_core::sysinfo::collect(
                what,
                macrpa_core::sysinfo::Env {
                    front,
                    display: macrpa_platform::display_info(),
                },
            ) {
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("读取失败: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "proxy" => {
            // 真机验证「走系统代理」：打印解析结果，再可选地真打一次请求。
            // 解析对不对、代理通不通是两件事——单测只能覆盖前者。
            let sys = macrpa_platform::system_proxy();
            println!(
                "{}",
                serde_json::to_string_pretty(&sys).unwrap_or_default()
            );
            if let Some(url) = args.get(1) {
                macrpa_core::http::set_proxy(Some(macrpa_core::http::ProxySpec {
                    http: sys.http.clone(),
                    https: sys.https.clone(),
                    socks5: sys.socks5.clone(),
                    exceptions: sys.exceptions.clone(),
                }));
                match macrpa_core::http::request("GET", url, None, &[], 15) {
                    Ok(r) => println!("GET {url} → {} ({} 字节)", r.status, r.body.len()),
                    Err(e) => println!("GET {url} → 失败：{e}"),
                }
            } else {
                println!("（加一个 URL 可以顺带验一次真实请求，例如：spike proxy https://example.com）");
            }
            ExitCode::SUCCESS
        }
        "find" => {
            // 真机验证模板匹配：单测用的是合成图，真截图上还有缩放、色彩配置、
            // 窗口阴影这些现实因素。`spike find` 就是拿来跑这一层的。
            let hay = args.get(1).map(|s| s.as_str()).unwrap_or("");
            let tpl = args.get(2).map(|s| s.as_str()).unwrap_or("");
            let threshold: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.88);
            if hay.is_empty() || tpl.is_empty() {
                eprintln!("用法: spike find <截图.png> <模板.png> [阈值 0-1]");
                return ExitCode::FAILURE;
            }
            let a = match macrpa_core::image_match::Gray::load(std::path::Path::new(hay)) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("读截图失败：{e}");
                    return ExitCode::FAILURE;
                }
            };
            let b = match macrpa_core::image_match::Gray::load(std::path::Path::new(tpl)) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("读模板失败：{e}");
                    return ExitCode::FAILURE;
                }
            };
            println!("截图 {}×{}　模板 {}×{}", a.w, a.h, b.w, b.h);
            let started = std::time::Instant::now();
            match macrpa_core::image_match::find(&a, &b, threshold) {
                Some(f) => {
                    println!(
                        "命中 @ ({}, {})　相似度 {:.1}%　用时 {}ms",
                        f.x,
                        f.y,
                        f.score * 100.0,
                        started.elapsed().as_millis()
                    );
                    println!("中心点（像素）= ({:.0}, {:.0})", f.x as f64 + b.w as f64 / 2.0, f.y as f64 + b.h as f64 / 2.0);
                    ExitCode::SUCCESS
                }
                None => {
                    println!(
                        "没找到（阈值 {:.0}%，用时 {}ms）",
                        threshold * 100.0,
                        started.elapsed().as_millis()
                    );
                    ExitCode::FAILURE
                }
            }
        }
        "window" => {
            let pid = args.get(1).and_then(|s| s.parse::<i32>().ok());
            let op = args.get(2).map(|s| s.as_str()).unwrap_or("info");
            match pid {
                Some(pid) => window_cmd(&engine, pid, op, &args),
                None => {
                    eprintln!(
                        "用法: spike window <pid> \
                         [info|activate|raise|move X Y|resize W H|move_resize X Y W H|\
                         maximize|fullscreen on|off|minimize|close]"
                    );
                    ExitCode::FAILURE
                }
            }
        }
        "actions" => {
            let pid = args.get(1).and_then(|s| s.parse::<i32>().ok());
            match pid {
                Some(pid) => action_stats(&engine, pid),
                None => {
                    eprintln!("用法: spike actions <pid>");
                    ExitCode::FAILURE
                }
            }
        }
        "freeapi" => freeapi_check(),
        "help" | "-h" | "--help" => {
            print_help();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("未知命令: {other}");
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    println!("MacRPA spike —— AX 可行性验证工具");
    println!();
    println!("  spike status              查看权限状态");
    println!("  spike apps                列出有 GUI 的应用");
    println!("  spike tree <pid> [depth]  打印 UI 树摘要");
    println!("  spike at <x> <y>          坐标 hit-test + 生成候选选择器");
    println!("  spike bench               对所有 GUI 应用跑读取基准（S1）");
    println!("  spike actions <pid>       统计 AXPress 可用比例（S2）");
    println!("  spike window <pid> [op]   窗口读写：info / activate / move X Y / resize W H /");
    println!("                            move_resize X Y W H / maximize / fullscreen on|off /");
    println!("                            minimize / close");
    println!("  spike sysinfo [kind]      打印系统信息节点会拿到的 JSON（all / battery / disk / …）");
    println!("  spike freeapi             逐个真打免费 API 目录里的接口，打印可用性");
    println!("  spike find <图> <模板>    真截图上的模板匹配（阈值可选，默认 0.88）");
}

/// 每个接口跑一次真请求要用的示例参数。
///
/// 必填项都得给上：路径参数（picsum 的 width/height）缺了连 URL 都拼不出来，
/// 查询参数（hash 的 text）缺了接口回"缺少参数"——那样测出来的"失败"
/// 是参数没给，不是接口挂了，会误导判断。
fn sample_params(key: &str) -> Vec<String> {
    let list: &[&str] = match key {
        "hash" => &["type=md5", "text=macrpa"],
        "qrcode" => &["text=https://example.com"],
        "picsum" => &["width=64", "height=64"],
        "ping" => &["url=https://www.baidu.com"],
        "mgc" => &["msg=这是一句正常的话"],
        "bazhan" => &["url=https://example.com"],
        _ => &[],
    };
    list.iter().map(|s| s.to_string()).collect()
}

/// 一行预览：压掉换行和多余空格，截到 90 字符。
fn brief(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(90).collect()
}

/// 批量复测免费 API 目录。
///
/// 聚合免费接口的生命周期以月计——文档写着"可用"不代表今天可用。
/// 单测只能验 URL 怎么拼，验不了对面还活着；这个子命令就是拿来跑这一层的。
/// 退出码非 0 表示有接口挂了，可以直接挂进 CI / 定时任务当哨兵。
fn freeapi_check() -> ExitCode {
    let mut ok = 0usize;
    let mut bad: Vec<&str> = Vec::new();
    println!("免费 API 复测（{} 个）", macrpa_core::freeapi::APIS.len());
    println!();

    for def in macrpa_core::freeapi::APIS {
        let params = sample_params(def.key);
        let url = match macrpa_core::freeapi::build_url(def, &params) {
            Ok(u) => u,
            Err(e) => {
                bad.push(def.key);
                println!("✗ {:<9} {:<12} URL 组装失败：{e}", def.key, def.label);
                continue;
            }
        };
        let started = std::time::Instant::now();
        // 二进制接口除了状态码还要验文件头：接口挂了最常见的形态是
        // HTTP 200 回一页 HTML，只看状态码会误判成"可用"
        let res = if def.binary {
            match macrpa_core::http::request_raw("GET", &url, None, &[], 20) {
                Ok(r) => macrpa_core::imgbytes::ensure_image(&r.bytes, def.label)
                    .map(|f| format!("{} {} KB", f.ext, r.bytes.len() / 1024)),
                Err(e) => Err(e),
            }
        } else {
            match macrpa_core::http::request("GET", &url, None, &[], 20) {
                Ok(r) => Ok(brief(&r.body)),
                Err(e) => Err(e),
            }
        };
        let ms = started.elapsed().as_millis();
        match res {
            Ok(note) => {
                ok += 1;
                println!("✓ {:<9} {:<12} {ms:>5}ms  {note}", def.key, def.label);
            }
            Err(e) => {
                bad.push(def.key);
                println!("✗ {:<9} {:<12} {ms:>5}ms  {e}", def.key, def.label);
            }
        }
    }

    println!();
    if bad.is_empty() {
        println!("全部 {ok} 个接口可用");
        ExitCode::SUCCESS
    } else {
        println!("{ok} 个可用，{} 个失败：{}", bad.len(), bad.join(" / "));
        println!("失效的从 `freeapi::APIS` 里删掉或换源——留着只会让用户跑一次失败一次。");
        ExitCode::FAILURE
    }
}

fn print_status(engine: &NativeAxEngine) {
    let st = engine.permission();
    println!("权限状态");
    println!("  辅助功能 Accessibility : {}", yes_no(st.accessibility));
    println!("  屏幕录制 Screen Capture: {}", yes_no(st.screen_recording));
    println!("  自动化 Automation      : {}", yes_no(st.automation));
    if !st.accessibility {
        println!();
        println!("⚠️  未授予辅助功能权限，所有 AX 调用都会返回 kAXErrorAPIDisabled。");
        println!("   系统设置 → 隐私与安全性 → 辅助功能 → 添加你的终端/App。");
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "✅ 已授权"
    } else {
        "❌ 未授权"
    }
}

/// 窗口读写验证。
///
/// 引擎里的 `window` 节点只能靠 MockAx 做单元测试（坐标有没有正确转发、
/// 未知动作有没有列选项），**真正写进 AX 的那一步验证不了**——所以留这条命令：
/// 拿真应用跑一次，肉眼确认窗口真的动了。
fn window_cmd(engine: &NativeAxEngine, pid: i32, op: &str, args: &[String]) -> ExitCode {
    let num = |i: usize, name: &str| -> Result<f64, String> {
        args.get(i)
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or_else(|| format!("{op} 缺少参数 {name}（第 {i} 个）"))
    };

    let op = match op {
        "info" => WindowOp::Info,
        "activate" => WindowOp::Activate,
        "raise" => WindowOp::Raise,
        "move" => match (num(3, "X"), num(4, "Y")) {
            (Ok(x), Ok(y)) => WindowOp::Move { x, y },
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        "resize" => match (num(3, "宽"), num(4, "高")) {
            (Ok(w), Ok(h)) => WindowOp::Resize { w, h },
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        "move_resize" => match (num(3, "X"), num(4, "Y"), num(5, "宽"), num(6, "高")) {
            (Ok(x), Ok(y), Ok(w), Ok(h)) => WindowOp::MoveResize { x, y, w, h },
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), _) | (_, _, _, Err(e)) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        "maximize" => WindowOp::Maximize,
        "minimize" => WindowOp::Minimize,
        "close" => WindowOp::Close,
        "fullscreen" => match args.get(3).map(|s| s.as_str()) {
            Some("on") | Some("1") | None => WindowOp::Fullscreen(true),
            Some("off") | Some("0") => WindowOp::Fullscreen(false),
            Some(other) => {
                eprintln!("fullscreen 只认 on / off，得到「{other}」");
                return ExitCode::FAILURE;
            }
        },
        other => {
            eprintln!("未知窗口操作「{other}」");
            return ExitCode::FAILURE;
        }
    };

    let before = engine.window(pid, None, &WindowOp::Info);
    match engine.window(pid, None, &op) {
        Ok(info) => {
            if let Ok(b) = &before {
                println!("改动前: x={:.0} y={:.0} w={:.0} h={:.0}", b.x, b.y, b.w, b.h);
            }
            println!(
                "改动后: x={:.0} y={:.0} w={:.0} h={:.0}  全屏={}  标题={}",
                info.x, info.y, info.w, info.h, info.fullscreen, info.title
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("窗口操作失败: {e}");
            ExitCode::FAILURE
        }
    }
}


fn print_apps(engine: &NativeAxEngine) {
    match engine.running_apps() {
        Ok(apps) => {
            println!("{:<28} {:>8}  {:<36} {}", "应用", "PID", "Bundle ID", "前台");
            println!("{}", "-".repeat(88));
            for a in apps {
                println!(
                    "{:<28} {:>8}  {:<36} {}",
                    truncate(&a.name, 28),
                    a.pid,
                    a.bundle_id.as_deref().unwrap_or("-"),
                    if a.is_frontmost { "●" } else { "" }
                );
            }
        }
        Err(e) => eprintln!("枚举应用失败: {e}"),
    }
}

fn print_tree(engine: &NativeAxEngine, pid: i32, depth: usize) {
    match engine.snapshot_app(pid, depth) {
        Ok(root) => {
            println!(
                "pid {pid} 共 {} 个节点（深度上限 {depth}）",
                root.node_count()
            );
            println!("{}", "-".repeat(80));
            print_node(&root, 0, depth);
        }
        Err(e) => eprintln!("读取失败: {e}"),
    }
}

fn print_node(node: &ElementSnapshot, indent: usize, max_depth: usize) {
    if indent > max_depth {
        return;
    }
    let pad = "  ".repeat(indent);
    let title = node
        .title
        .as_deref()
        .or(node.description.as_deref())
        .or(node.value.as_deref())
        .unwrap_or("");
    let id = node.identifier.as_deref().unwrap_or("");
    let actions = if node.actions.is_empty() {
        String::new()
    } else {
        format!("  [{}]", node.actions.join(","))
    };
    println!(
        "{pad}{}{}{}{}",
        node.role,
        if title.is_empty() {
            String::new()
        } else {
            format!("  \"{}\"", truncate(title, 40))
        },
        if id.is_empty() {
            String::new()
        } else {
            format!("  #{id}")
        },
        actions
    );
    for c in &node.children {
        print_node(c, indent + 1, max_depth);
    }
}

fn pick_at(engine: &NativeAxEngine, point: Point) {
    println!("hit-test @ ({:.0}, {:.0})", point.x, point.y);
    match engine.snapshot_at(point) {
        Ok(el) => {
            println!("  角色     : {}", el.role);
            println!("  标题     : {}", el.title.as_deref().unwrap_or("-"));
            println!("  描述     : {}", el.description.as_deref().unwrap_or("-"));
            println!("  标识符   : {}", el.identifier.as_deref().unwrap_or("-"));
            println!("  值       : {}", el.value.as_deref().unwrap_or("-"));
            println!(
                "  位置尺寸 : {}",
                match el.rect() {
                    Some(r) => format!(
                        "({:.0},{:.0}) {:.0}×{:.0}",
                        r.origin.x, r.origin.y, r.size.width, r.size.height
                    ),
                    None => "-".into(),
                }
            );
            println!("  可用动作 : {}", el.actions.join(", "));

            let view = el.to_view(el.rect());
            let sel = Selector::generate(&view);
            println!();
            println!("生成候选选择器（{} 个，按稳定性排序）：", sel.candidates.len());
            for (i, c) in sel.candidates.iter().enumerate() {
                println!(
                    "  {}. {:<10} 稳定性 {:.2}  {}",
                    i + 1,
                    c.kind.label(),
                    c.kind.stability(),
                    describe_candidate(c)
                );
            }
        }
        Err(e) => eprintln!("拾取失败: {e}"),
    }
}

fn describe_candidate(c: &macrpa_core::selector::SelectorCandidate) -> String {
    let mut parts = Vec::new();
    if let Some(id) = &c.identifier {
        parts.push(format!("#{id}"));
    }
    if let Some(r) = &c.role {
        parts.push(r.clone());
    }
    if let Some(t) = &c.title {
        parts.push(format!("\"{t}\""));
    }
    if !c.path.is_empty() {
        parts.push(format!("path({} 段)", c.path.len()));
    }
    if let Some(g) = &c.geometry {
        parts.push(format!("geo({:.2},{:.2})", g.x, g.y));
    }
    parts.join(" ")
}

/// S1：对当前所有 GUI 应用跑读取基准。
fn bench(engine: &NativeAxEngine) -> ExitCode {
    let apps = match engine.running_apps() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("枚举应用失败: {e}");
            return ExitCode::FAILURE;
        }
    };
    if apps.is_empty() {
        eprintln!("没有可测试的应用（可能缺少辅助功能权限）");
        return ExitCode::FAILURE;
    }

    println!("S1 读取基准 —— {} 个 GUI 应用\n", apps.len());
    println!(
        "{:<26} {:>8} {:>9} {:>9} {:>8}  {}",
        "应用", "PID", "节点数", "可交互", "耗时ms", "结果"
    );
    println!("{}", "-".repeat(88));

    let mut ok = 0;
    let mut total = 0;
    let mut total_nodes = 0usize;
    let mut total_ms = 0u128;

    for app in &apps {
        total += 1;
        let start = std::time::Instant::now();
        let result = engine.snapshot_app(app.pid, 12);
        let ms = start.elapsed().as_millis();

        match result {
            Ok(root) => {
                let nodes = root.node_count();
                let interactive = root
                    .flatten()
                    .iter()
                    .filter(|n| !n.actions.is_empty())
                    .count();
                if nodes > 0 {
                    ok += 1;
                }
                total_nodes += nodes;
                total_ms += ms;
                println!(
                    "{:<26} {:>8} {:>9} {:>9} {:>8}  {}",
                    truncate(&app.name, 26),
                    app.pid,
                    nodes,
                    interactive,
                    ms,
                    if nodes > 0 { "ok" } else { "空树" }
                );
            }
            Err(e) => {
                println!(
                    "{:<26} {:>8} {:>9} {:>9} {:>8}  {}",
                    truncate(&app.name, 26),
                    app.pid,
                    "-",
                    "-",
                    ms,
                    format!("失败: {e}")
                );
            }
        }
    }

    let rate = if total > 0 {
        ok as f64 / total as f64 * 100.0
    } else {
        0.0
    };

    println!("{}", "-".repeat(88));
    println!("读取成功：{ok}/{total}（{rate:.1}%）");
    println!("总节点数：{total_nodes}");
    println!(
        "平均耗时：{:.0} ms/应用",
        if total > 0 {
            total_ms as f64 / total as f64
        } else {
            0.0
        }
    );
    println!();
    if rate >= 90.0 {
        println!("✅ S1 通过（阈值 90%）—— AX 方案可用");
        ExitCode::SUCCESS
    } else {
        println!("❌ S1 未通过（阈值 90%）—— 需排查权限或改用视觉方案");
        ExitCode::FAILURE
    }
}

/// S2：统计某应用中 AXPress 可用的元素比例。
fn action_stats(engine: &NativeAxEngine, pid: i32) -> ExitCode {
    let root = match engine.snapshot_app(pid, 40) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("读取失败: {e}");
            return ExitCode::FAILURE;
        }
    };

    let flat = root.flatten();
    let mut by_role: HashMap<String, (usize, usize)> = HashMap::new();
    let mut pressable = 0;
    let mut interactive = 0;

    for n in &flat {
        if n.actions.is_empty() {
            continue;
        }
        interactive += 1;
        let has_press = n.actions.iter().any(|a| a == "AXPress");
        if has_press {
            pressable += 1;
        }
        let e = by_role.entry(n.role.clone()).or_insert((0, 0));
        e.0 += 1;
        if has_press {
            e.1 += 1;
        }
    }

    println!("pid {pid} AXPress 可用性统计\n");
    println!("{:<28} {:>10} {:>10} {:>8}", "角色", "可交互", "可 AXPress", "比例");
    println!("{}", "-".repeat(62));
    let mut rows: Vec<_> = by_role.into_iter().collect();
    rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for (role, (total, press)) in rows.iter().take(20) {
        println!(
            "{:<28} {:>10} {:>10} {:>7.0}%",
            truncate(role, 28),
            total,
            press,
            if *total > 0 {
                *press as f64 / *total as f64 * 100.0
            } else {
                0.0
            }
        );
    }

    println!("{}", "-".repeat(62));
    println!(
        "合计：可交互 {interactive}，其中可 AXPress {pressable}（{:.0}%）",
        if interactive > 0 {
            pressable as f64 / interactive as f64 * 100.0
        } else {
            0.0
        }
    );
    println!();
    if interactive == 0 {
        println!("⚠️  该应用没有暴露任何可交互元素（可能是自绘 UI，需要视觉兜底）");
    } else if pressable * 2 < interactive {
        println!("⚠️  AXPress 覆盖率不足 50% —— 该应用属于「写路径重灾区」，必须依赖 CGEvent 兜底");
    } else {
        println!("✅ AXPress 覆盖良好");
    }
    ExitCode::SUCCESS
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}
