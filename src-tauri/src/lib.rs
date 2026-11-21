//! MacRPA 桌面应用入口。
//!
//! 分层：
//! - `state`    运行时状态（AX 引擎、流程库、运行历史）
//! - `commands` Tauri 命令（前端唯一入口）
//!
//! 业务逻辑一律放在 `macrpa-core` / `macrpa-ax` / `macrpa-platform`，
//! 这一层只做参数转换与错误映射。
//!
//! 同一个二进制有三种启动方式：
//! - 无参数 → 打开图形界面
//! - `--run-flow <id>` → 无窗口执行一条流程后退出（launchd 定时任务走这条）
//! - `--mcp <excel|word|pdf>` → 变成内置办公插件的 MCP 服务端，只走 stdin/stdout
//!
//! 第三种存在的理由：MCP 客户端是"起子进程、按行收发 JSON"。做成独立可执行
//! 文件就要进 Tauri 的 sidecar 打包流程，开发时还得先单独编一次；挂在这个
//! 二进制上，安装路径和签名都跟着主程序走。

mod cancel;
mod commands;
mod custom_nodes;
mod debug;
mod deeplink;
mod email;
mod globals;
mod hotkeys;
mod keychain;
mod login;
mod mcp;
mod menubar;
mod notification;
mod recorder;
mod settings;
mod snapshots;
mod speech;
mod android_mirror;
mod email_trigger;
mod state;
mod trigger;
mod webhook_server;
mod workspace;

use macrpa_core::engine::{Engine, RunOptions, RunReport, RunStatus, StepStatus};
use macrpa_core::flow::Flow;
use state::{AppState, RunCtx};

pub fn run() {
    // 内置插件模式要最先判断：它绝不能碰 NSApplication，
    // 否则一个 stdio 服务会闪一下 Dock 图标，还可能卡在窗口初始化。
    match mcp_flavor() {
        Ok(Some(flavor)) => {
            std::process::exit(macrpa_office::serve(flavor));
        }
        Ok(None) => {}
        Err(e) => {
            eprintln!("[MacRPA] {e}");
            std::process::exit(2);
        }
    }

    init_tracing();

    // 定时任务由 launchd 拉起，此时不能创建窗口：NSApplication 一旦初始化，
    // 后台任务会闪一下 Dock 图标，无人值守环境里还可能卡在窗口初始化。
    if let Some(cli) = parse_cli() {
        let code = run_headless(&cli);
        // 池里的 MCP 子进程不会跟着主进程退出（npx 包一层的 node 会变孤儿）
        macrpa_core::mcp::shutdown_pool();
        std::process::exit(code);
    }

    let builder = tauri::Builder::default()
        .manage(AppState::new())
        // macrpa:// URL scheme：打包时把 scheme 写进 Info.plist，
        // 运行时把 Apple Events 转成统一入口（setup 里的 handle_url）
        .plugin(tauri_plugin_deep_link::init())
        // 在线热更新（见 tauri.conf.json 的 plugins.updater：公钥 + latest.json 地址）
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    // 通知插件只在打包环境注册：裸二进制没有 bundle id，UNUserNotificationCenter
    // 一碰就抛 NSException 把整个进程 abort 掉（热键闪退同款事故）。
    // 裸二进制里 notify 节点回落 osascript，插件就不注册了。
    let builder = if crate::notification::running_in_bundle() {
        builder.plugin(tauri_plugin_notification::init())
    } else {
        builder
    };
    builder
        // 菜单栏「MacRPA → 设置…」：原生菜单的点击到不了 React，转发成事件
        .on_menu_event(|app, event| {
            menubar::handle_event(app, event.id().as_ref());
        })
        // 点红叉只隐藏窗口，不销毁。窗口一旦销毁，Dock 图标点回来时
        // `get_webview_window("main")` 就是 None，只能看到一个没有窗口的进程。
        // 隐藏还有一个好处：热键 / 定时 / webhook 都在进程里，关窗口不该把它们带走。
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(|app| {
            // 上次开过热键服务的话，这里自动恢复监听。
            // 放线程里做：建 tap 失败（没权限）不该拦住窗口显示，
            // 错误会记进 last_error，界面上直接能看到。
            use tauri::Manager;
            use tauri::Emitter;
            use tauri_plugin_deep_link::DeepLinkExt;
            // 装菜单栏。语言先用中文，前端挂载后如果选了英文会再调一次重建。
            menubar::install(app.handle(), "zh");
            let state = app.state::<AppState>();
            // notify 节点走应用自己的通知权限（归属 MacRPA 而不是「脚本编辑器」）
            state.install_notifier(app.handle().clone());
            if hotkeys::autostart(&state.data_dir) {
                let svc = state.hotkeys.clone();
                let ctx = state.ctx();
                std::thread::spawn(move || {
                    if let Err(e) = svc.start(ctx) {
                        tracing::warn!("热键服务自动启动失败：{e}");
                    }
                });
            }

            // Webhook 触发服务：有声明触发器的流程才启动（端口被占不拦窗口，
            // 错误记进状态，设置页的状态卡能看到）。
            {
                let eps = webhook_server::endpoints(&state.flows.lock().unwrap());
                if !eps.is_empty() {
                    let port = settings::webhook_trigger_port(&state.data_dir);
                    let lan = settings::webhook_trigger_lan(&state.data_dir);
                    match webhook_server::WebhookServer::start(state.ctx(), port, lan) {
                        Ok(srv) => *state.webhook.lock().unwrap() = Some(srv),
                        Err(e) => {
                            *state.webhook_error.lock().unwrap() =
                                Some(format!("端口 {port} 启动失败：{e}"))
                        }
                    }
                }
            }

            // 邮件触发守护：同样只在有声明触发器的流程时启动。
            {
                let items = email_trigger::triggers(&state.flows.lock().unwrap());
                if !items.is_empty() {
                    match email_trigger::EmailTriggerService::start(state.ctx()) {
                        Ok(svc) => *state.email_trigger.lock().unwrap() = Some(svc),
                        Err(e) => tracing::warn!("邮件触发守护启动失败：{e}"),
                    }
                }
            }

            // macrpa:// 深链。冷启动时 URL 已经在 current() 里；
            // 应用已运行时走 on_open_url。两条路都汇到同一个地方：
            // 先入队（前端来取），再发一个不带载荷的 poke 事件。
            // 开发模式下系统里还没有注册 scheme，这里补注册一次。
            #[cfg(debug_assertions)]
            app.deep_link().register_all();

            let handle = app.handle().clone();
            let enqueue = move |url: tauri::Url| {
                let Some(action) = deeplink::parse(url.as_str()) else {
                    tracing::warn!("收到无法识别的深链：{url}");
                    return;
                };
                let state = handle.state::<AppState>();
                state.pending_url.lock().unwrap().push(action);
                if let Some(win) = handle.get_webview_window("main") {
                    let _ = win.emit("deep-link://pending", ());
                }
            };
            for url in app.deep_link().get_current().unwrap_or_default().unwrap_or_default() {
                enqueue(url);
            }
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    enqueue(url.clone());
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // 系统
            commands::system::permission_status,
            commands::system::request_permission,
            commands::system::permission_detail,
            commands::system::request_automation,
            commands::system::repair_permission,
            commands::system::restart_app,
            commands::system::open_privacy_pane,
            commands::system::list_apps,
            commands::system::list_installed_apps,
            commands::system::app_meta,
            commands::system::set_menu_language,
            commands::system::cursor_position,
            commands::system::android_devices,
            commands::system::open_external,
            // 语音输入（系统 Speech.framework）
            speech::speech_start,
            speech::speech_stop,
            // Android 屏幕镜像（scrcpy-server + 本地 H.264 解码）
            android_mirror::android_mirror_start,
            android_mirror::android_mirror_stop,
            android_mirror::android_mirror_tap,
            android_mirror::android_mirror_key,
            android_mirror::android_mirror_swipe,
            // 拾取器
            commands::inspector::snapshot_app,
            commands::inspector::snapshot_at,
            commands::inspector::pick,
            // 流程
            commands::flow::list_flows,
            commands::flow::get_flow,
            commands::flow::create_flow,
            commands::flow::export_flow,
            commands::flow::import_flow,
            commands::flow::save_flow,
            commands::flow::save_flow_layout,
            commands::flow::delete_flow,
            commands::flow::validate_flow,
            commands::flow::run_flow,
            commands::flow::list_runs,
            commands::flow::cancel_flow,
            // macrpa:// 深链（前端取走待办动作）
            commands::deeplink::take_pending_url_actions,
            // Webhook 触发服务
            commands::webhook_trigger::webhook_trigger_status,
            commands::webhook_trigger::webhook_trigger_set_lan,
            commands::webhook_trigger::webhook_trigger_restart,
            // 邮件触发守护
            commands::email_trigger::email_trigger_status,
            commands::email_trigger::email_trigger_restart,
            // 全局环境变量（跨流程共享的 $变量）
            commands::globals::get_global_vars,
            commands::globals::save_global_vars,
            // 调试：断点 / 单步 / 暂停时改变量
            commands::flow::debug_state,
            commands::flow::debug_resume,
            commands::flow::debug_set_var,
            // 运行进度（画布上"当前跑到哪个节点"）
            commands::flow::run_progress,
            // 版本快照
            commands::flow::list_snapshots,
            commands::flow::create_snapshot,
            commands::flow::restore_snapshot,
            // AI
            commands::ai::get_ai_settings,
            commands::ai::save_ai_settings,
            commands::ai::save_assistant_models,
            commands::ai::test_ai_connection,
            commands::ai::set_heal_with_ai,
            // 百度翻译（凭证 + 试译）
            commands::ai::get_baidu_settings,
            commands::ai::save_baidu_settings,
            commands::ai::test_baidu_translate,
            // 网络（系统代理开关）
            commands::network::get_network_settings,
            commands::network::save_network_settings,
            commands::network::refresh_system_proxy,
            // AI 小助手（对话 / 建流 / 修流 / 诊断）
            commands::assistant::assistant_chat,
            commands::assistant::assistant_chat_stream,
            commands::assistant::assistant_build_flow,
            commands::assistant::assistant_fix_flow,
            commands::assistant::assistant_diagnose,
            // 定时任务
            commands::schedule::list_schedules,
            commands::schedule::describe_cron,
            commands::schedule::preview_schedule,
            commands::schedule::install_schedule,
            commands::schedule::uninstall_schedule,
            commands::schedule::run_schedule_now,
            // 热键（应用常驻）
            commands::hotkey::hotkey_status,
            commands::hotkey::set_hotkeys_enabled,
            commands::hotkey::reload_hotkeys,
            commands::hotkey::describe_hotkey,
            // 登录项（让热键在重启后依然有效）
            commands::login::login_item_status,
            commands::login::set_login_item,
            // 邮件账号
            commands::email::email_accounts,
            commands::email::save_email_account,
            commands::email::remove_email_account,
            commands::email::test_email_account,
            commands::email::send_test_email,
            // 通知（Bark 推送）
            commands::notify::bark_view,
            commands::notify::save_bark,
            commands::notify::test_bark,
            commands::notify::open_notification_settings,
            commands::notify::webhooks_view,
            commands::notify::save_webhook,
            commands::notify::delete_webhook,
            // 失败自动告警（无人值守运行失败时推送）
            commands::notify::failure_notify_view,
            commands::notify::save_failure_notify,
            commands::notify::test_webhook,
            // 插件市场（MCP）
            commands::mcp::mcp_market,
            commands::mcp::install_mcp_server,
            commands::mcp::add_mcp_server,
            commands::mcp::remove_mcp_server,
            commands::mcp::set_mcp_enabled,
            commands::mcp::probe_mcp_server,
            commands::mcp::mcp_options,
            // 自定义节点（用户自己定义的节点，清单存在 custom-nodes.json）
            commands::custom_nodes::custom_nodes_view,
            commands::custom_nodes::custom_nodes_save,
            commands::custom_nodes::custom_nodes_test,
            // 录制器
            commands::recorder::recorder_status,
            commands::recorder::start_recording,
            commands::recorder::stop_recording,
            commands::recorder::commit_recording,
            // 模板库
            commands::templates::list_templates,
            commands::templates::create_from_template,
            commands::templates::save_flow_as_template,
            // 流程工作目录（左侧「文件」页签的目录树）
            commands::workspace::flow_tree,
            commands::workspace::create_folder,
            commands::workspace::delete_folder,
            commands::workspace::move_flow,
            commands::workspace::create_flow_in,
            commands::workspace::duplicate_flow,
            commands::workspace::rename_flow,
            commands::workspace::rename_folder,
            commands::workspace::set_workspace_root,
            commands::workspace::reveal_path,
            // 局域网共享：共享本身是流程节点（lan_share），这里只提供原生选择器
            commands::share::pick_share_paths,
            // 生图 / 视频等写文件的节点：选「保存到哪」的原生对话框
            commands::share::pick_save_path,
        ])
        .build(tauri::generate_context!())
        .expect("MacRPA 启动失败")
        .run(|app, event| match event {
            // 关掉最后一个窗口**不退出**：热键 / 定时 / webhook 都是常驻服务，
            // 进程一没它们全陪葬。热键 tap 是 ListenOnly 旁听不吞键，按 ⌘W 这类
            // "关窗口"快捷键时流程照跑、但系统同时把 MacRPA 自己的窗口关了
            // ——默认行为下进程跟着退出，用户看到的就是"一按热键就闪退"。
            // code = Some 的退出是显式退出（⌘Q / 更新重启 / 登出），照常放行。
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            // Dock 图标点击：窗口被红叉 / ⌘W 藏起来后从这里找回来。
            // 不看 has_visible_windows：窗口 hide 之后它可能仍被算作"存在"，
            // 无条件 show/focus 才不会出现"点了 Dock 还是没反应"。
            tauri::RunEvent::Reopen { .. } => {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            // 正常退出前把 MCP 服务进程收掉，别留一堆孤儿 node 进程
            tauri::RunEvent::Exit => {
                macrpa_core::mcp::shutdown_pool();
            }
            _ => {}
        });
}

/// `--mcp <flavor>` 解析。没给这个开关就返回 `Ok(None)`，继续走 GUI。
///
/// 出错时**不**回落到 GUI：用户明明要一个服务端，静默弹出一个窗口
/// 只会让 MCP 客户端那边看到一个永远不回包的进程。
fn mcp_flavor() -> Result<Option<macrpa_office::Flavor>, String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let raw = if a == "--mcp" {
            match args.next() {
                Some(v) => v,
                None => return Err("--mcp 后面要跟 excel / word / pdf".into()),
            }
        } else if let Some(v) = a.strip_prefix("--mcp=") {
            v.to_string()
        } else {
            continue;
        };
        return match macrpa_office::Flavor::parse(&raw) {
            Some(f) => Ok(Some(f)),
            None => Err(format!(
                "不认识的插件类型「{raw}」，可选：{}",
                macrpa_office::flavor_list()
            )),
        };
    }
    Ok(None)
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "macrpa=debug,info".into()),
        )
        .try_init();
}

/// 命令行参数（无窗口模式）。
///
/// `--run-flow <id>` 跑流程库里的一条；`--flow <文件>` 直接跑一份 JSON，
/// 让自动化测试可以不进界面、也不依赖用户装了什么流程。
struct Cli {
    /// 流程 id 或 JSON 文件路径
    target: String,
    by_path: bool,
    /// `<格式>:<路径>` 重复出现即可导出多份
    reports: Vec<(String, String)>,
}

fn parse_cli() -> Option<Cli> {
    let mut target = None;
    let mut by_path = false;
    let mut reports = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--run-flow" {
            target = args.next();
            by_path = false;
        } else if let Some(v) = a.strip_prefix("--run-flow=") {
            target = Some(v.to_string());
            by_path = false;
        } else if a == "--flow" {
            target = args.next();
            by_path = true;
        } else if let Some(v) = a.strip_prefix("--flow=") {
            target = Some(v.to_string());
            by_path = true;
        } else if a == "--report" {
            if let Some(p) = args.next() {
                reports.push(("html".to_string(), p));
            }
        } else if a == "--junit" {
            if let Some(p) = args.next() {
                reports.push(("junit".to_string(), p));
            }
        }
    }
    target.map(|t| Cli {
        target: t,
        by_path,
        reports,
    })
}

/// 无窗口执行一条流程，返回进程退出码（0 成功）。
fn run_headless(cli: &Cli) -> i32 {
    let state = AppState::new();
    let report = if cli.by_path {
        match std::fs::read_to_string(&cli.target)
            .map_err(|e| format!("读流程文件失败：{e}"))
            .and_then(|text| {
                serde_json::from_str::<macrpa_core::flow::Flow>(&text)
                    .map_err(|e| format!("流程文件不是合法 JSON：{e}"))
            }) {
            Ok(flow) => execute_flow(&state.ctx(), &flow),
            Err(e) => Err(e),
        }
    } else {
        execute_once(&state, &cli.target)
    };

    match report {
        Ok(report) => {
            print_report(&report);
            // 报告写失败不影响退出码：流程本身的结果才是 CI 关心的
            for (fmt, path) in &cli.reports {
                match macrpa_core::report::write(&report, path, fmt) {
                    Ok(()) => println!("[MacRPA] {fmt} 报告 → {path}"),
                    Err(e) => eprintln!("[MacRPA] 写报告失败（{fmt}）：{e}"),
                }
            }
            if report.status == RunStatus::Completed {
                0
            } else {
                1
            }
        }
        Err(e) => {
            eprintln!("[MacRPA] {e}");
            2
        }
    }
}

/// 执行一次并落盘运行历史。定时任务、热键、「立刻跑一次」共用同一条路径。
///
/// 三种触发方式走同一份实现，是为了保证"手动能跑通、无人值守也一定能跑通"。
pub fn execute_once(state: &AppState, flow_id: &str) -> Result<RunReport, String> {
    execute_in(&state.ctx(), flow_id)
}

/// 后台线程（热键 worker）用的版本：只需要 [`RunCtx`]，不需要整个 AppState。
pub fn execute_in(ctx: &RunCtx, flow_id: &str) -> Result<RunReport, String> {
    let flow = ctx
        .flow(flow_id)
        .ok_or_else(|| format!("流程 {flow_id} 不存在"))?;
    execute_flow(ctx, &flow)
}

/// 执行一份已经拿到的流程快照。
///
/// 单独拆出来是给「跑一个 JSON 文件」用的：那条路径绕开流程库，
/// 但执行语义（AI 配置、子流程、中止、运行历史）必须和界面里完全一致。
pub fn execute_flow(ctx: &RunCtx, flow: &Flow) -> Result<RunReport, String> {
    execute_flow_with(ctx, flow, Default::default())
}

/// 带流程入参覆盖的执行（webhook 触发用）。覆盖只认声明过的名字（引擎侧再拦一次）。
pub fn execute_flow_with(
    ctx: &RunCtx,
    flow: &Flow,
    param_overrides: std::collections::HashMap<String, macrpa_core::value::Value>,
) -> Result<RunReport, String> {
    execute_flow_full(ctx, flow, param_overrides, Default::default())
}

/// 完整版：`extra_vars` 是**不经入参声明**直接注入的变量（邮件触发的
/// `$email_*`）。它与全局变量同层：流程入参 > extra_vars/全局 > 默认。
pub fn execute_flow_full(
    ctx: &RunCtx,
    flow: &Flow,
    param_overrides: std::collections::HashMap<String, macrpa_core::value::Value>,
    extra_vars: std::collections::HashMap<String, macrpa_core::value::Value>,
) -> Result<RunReport, String> {
    flow.validate().map_err(|e| e.to_string())?;

    // 定时任务也读同一份 AI 设置：无人值守时更应该和手动跑的结果一致
    // 登记中止标志：热键触发的运行也要占位，避免和手动运行抢同一批窗口
    let guard = ctx.cancel.begin(&flow.id)?;

    // 锁屏是无人值守的第一大敌：会话锁着时窗口不可见、AX 调用必然失败，
    // 而"失败"的表现毫无规律。半夜的定时任务多半撞上锁屏，所以这里先等
    // 解锁再跑（上限 30 分钟，5 秒查一次）。等不到就把这次运行记成失败——
    // 失败告警会把原因送出去，比静默少跑一次强得多。
    // 测不出锁没锁（SSH / 预登录）时检测函数按"没锁"处理，无头环境不受影响。
    let wait_started = std::time::Instant::now();
    let unlocked = wait_until_unlocked(
        macrpa_platform::session::screen_locked,
        guard.flag().as_ref(),
        LOCK_WAIT_SECS,
        LOCK_POLL,
    );
    if !unlocked {
        let cancelled = guard.flag().load(std::sync::atomic::Ordering::SeqCst);
        let report = RunReport {
            flow_id: flow.id.clone(),
            flow_name: flow.name.clone(),
            status: if cancelled {
                RunStatus::Cancelled
            } else {
                RunStatus::Failed
            },
            steps: vec![],
            duration_ms: wait_started.elapsed().as_millis() as u64,
            error: if cancelled {
                None
            } else {
                Some(format!(
                    "屏幕处于锁定状态，等待 {} 分钟仍未解锁。AX 自动化在锁屏下必然失败，所以这次没有开始跑",
                    LOCK_WAIT_SECS / 60
                ))
            },
            variables: Default::default(),
        };
        ctx.record_run(report.clone());
        return Ok(report);
    }

    let opts = RunOptions {
        param_overrides,
        ai_heal: settings::ai_heal_enabled(&ctx.data_dir),
        ai: settings::ai_config(&ctx.data_dir),
        // 生图 / 视频 / 向量各自独立档，留空的档在设置层回落对话配置
        ai_image: settings::image_config(&ctx.data_dir),
        ai_video: settings::video_config(&ctx.data_dir),
        // 验证码模型：没配就是 None，引擎回落到本机 OCR
        ai_ocr: settings::ocr_config(&ctx.data_dir),
        ai_embed: settings::embed_config(&ctx.data_dir),
        // 百度翻译凭证：热键/定时/深链触发的流程也一样要能翻译
        baidu: settings::baidu_config(&ctx.data_dir),
        vector_dir: Some(ctx.data_dir.join("vector_store")),
        // 插件配置同理：热键/定时触发的流程，用的一定是用户装好的那套
        mcp: mcp::engine_config(&ctx.data_dir),
        // 邮箱账号同理：无人值守执行时发信只能用用户配好的那一个
        email: email::engine_config(&ctx.data_dir),
        // Bark 默认值：热键/定时触发的流程也得推到同一台手机
        bark: settings::bark_config(&ctx.data_dir),
        // 系统通知：打包环境走应用自己的权限（归属 MacRPA），裸二进制回落 osascript
        notify: ctx.notify.clone(),
        // 群机器人通道同理：地址是凭证，只能从设置来
        webhooks: settings::webhook_channels(&ctx.data_dir),
        custom_nodes: custom_nodes::engine_config(&ctx.data_dir),
        // 子流程：热键触发的流程也可能调别人，同样要带上整个流程库
        sub_flows: ctx.flows.lock().unwrap().clone(),
        cancel: Some(guard.flag()),
        ..Default::default()
    };
    let mut init_vars = globals::values(&ctx.data_dir);
    for (k, v) in extra_vars {
        init_vars.insert(k, v);
    }
    let engine = Engine::new(ctx.ax.as_ref(), opts)
        .with_vars(init_vars)
        .with_ocr(ctx.ocr.as_ref())
        .with_browser(&macrpa_platform::WsBrowserDriver)
        .with_capture(&macrpa_platform::NativeCapturer);
    let report = engine.run(flow);
    // 无人值守的失败要有人知道（设置 → 通知 → 失败告警）。手动运行不走这里：
    // 用户正看着屏幕，多一条推送反而吵。
    if report.status == RunStatus::Failed {
        notify_failure(&ctx.data_dir, &flow.name, &report);
    }
    ctx.record_run(report.clone());
    Ok(report)
}

/// 失败自动告警：把一次失败运行推到用户选的通道（Bark / 群机器人 / 邮件）。
///
/// **必须在独立线程里发**：`execute_flow` 的调用方有热键 worker（单飞，
/// 一次 curl 卡 10 秒就把下一次热键拖住）和 launchd 拉起的进程（跑完要退出），
/// 网络慢不能变成"下一条流程开始得晚"或"进程退不干净"。线程里失败只记日志，
/// 告警本身失败不该再触发告警，那是无限递归的起点。
fn notify_failure(data_dir: &std::path::Path, flow_name: &str, report: &RunReport) {
    let cfg = settings::failure_notify(data_dir);
    if !cfg.enabled {
        return;
    }
    let failed: Vec<&macrpa_core::engine::LogEntry> = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .collect();
    // 最后一个失败步骤最值得看：后面的失败多半是它的连锁反应
    let last_err = report
        .error
        .clone()
        .or_else(|| failed.last().map(|s| s.message.clone()))
        .unwrap_or_default();
    let title = format!("MacRPA：流程「{flow_name}」运行失败");
    let body = format!(
        "失败 {} 步 · {} ms\n{}",
        failed.len(),
        report.duration_ms,
        last_err.chars().take(500).collect::<String>()
    );

    let bark_cfg = settings::bark_config(data_dir);
    let want_bark = cfg.bark;
    let channels: Vec<macrpa_core::webhook::Channel> = {
        let all = settings::webhook_channels(data_dir);
        all.into_iter()
            .filter(|c| cfg.webhook_ids.iter().any(|id| id == &c.id))
            .collect()
    };
    let account = crate::email::engine_config(data_dir)
        .into_iter()
        .find(|a| a.id == cfg.email_account);
    let title = title.to_string();

    std::thread::spawn(move || {
        if want_bark {
            let msg = macrpa_core::bark::Message {
                title: Some("MacRPA"),
                body: &body,
                level: Some("timeSensitive"),
                ..Default::default()
            };
            if let Err(e) = macrpa_core::bark::send(&bark_cfg, &msg) {
                tracing::warn!("失败告警（Bark）发送失败：{e}");
            }
        }
        for ch in &channels {
            let msg = macrpa_core::webhook::Message {
                title: Some(&title),
                body: &body,
            };
            if let Err(e) = macrpa_core::webhook::send(ch, &msg) {
                tracing::warn!("失败告警（{}）发送失败：{e}", ch.display_name());
            }
        }
        if let Some(acc) = account {
            let msg = macrpa_core::email::Message {
                subject: title.clone(),
                body,
                ..Default::default()
            };
            if let Err(e) = macrpa_core::email::send(
                &acc,
                &msg,
                macrpa_core::email::DEFAULT_TIMEOUT_SECS,
            ) {
                tracing::warn!("失败告警（邮件）发送失败：{e}");
            }
        }
    });
}

/// 供前端「立刻按定时方式跑一次」使用。
pub fn run_headless_to_string(flow_id: &str) -> Result<String, String> {
    let state = AppState::new();
    let report = execute_once(&state, flow_id)?;
    let failed = report
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .count();
    Ok(format!(
        "{} · {} 步（失败 {}）· {} ms",
        status_text(report.status),
        report.steps.len(),
        failed,
        report.duration_ms
    ))
}

pub(crate) fn status_text(s: RunStatus) -> &'static str {
    match s {
        RunStatus::Completed => "成功",
        RunStatus::Failed => "失败",
        RunStatus::Paused => "已暂停",
        RunStatus::Cancelled => "已中止",
    }
}

/// 定时任务的日志会进 `.out.log`，这里按人读的格式打。
fn print_report(report: &RunReport) {
    println!(
        "[MacRPA] 流程「{}」{}，{} 步，{} ms",
        report.flow_name,
        status_text(report.status),
        report.steps.len(),
        report.duration_ms
    );
    for s in &report.steps {
        println!(
            "  {:<7} {:<18} {}",
            match s.status {
                StepStatus::Ok => "ok",
                StepStatus::Failed => "FAILED",
                StepStatus::Paused => "paused",
                StepStatus::Skipped => "skipped",
            },
            s.label,
            s.message
        );
    }
    if let Some(e) = &report.error {
        eprintln!("[MacRPA] 错误：{e}");
    }
}

// ---------------------------------------------------------------- 锁屏等待

/// 锁屏等待上限。30 分钟覆盖"人临时走开、屏保锁了"的场景；
/// 真正整夜锁着的机器应该让 Mac 不睡眠或不锁屏（那是用户自己的选择）。
const LOCK_WAIT_SECS: u64 = 30 * 60;
/// 锁屏轮询间隔。解锁是分钟级事件，5 秒的延迟人无感，还省电。
const LOCK_POLL: std::time::Duration = std::time::Duration::from_secs(5);

/// 等到屏幕解锁（或超时 / 中止）。
///
/// 检测函数可注入：测试里用假的"锁状态序列"驱动，不用真锁屏幕。
/// 返回 `false` = 中止或超时（调用方据此记成失败 / 取消）。
fn wait_until_unlocked<F: Fn() -> bool>(
    locked: F,
    cancel: &std::sync::atomic::AtomicBool,
    max_secs: u64,
    poll: std::time::Duration,
) -> bool {
    use std::sync::atomic::Ordering;
    use std::time::Instant;
    let deadline = Instant::now() + std::time::Duration::from_secs(max_secs.max(1));
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        // 先查再睡：没锁（绝大多数情况）时这个函数零开销
        if !locked() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod lock_wait_tests {
    use super::wait_until_unlocked;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn unlocked_immediately_costs_one_check() {
        let cancel = AtomicBool::new(false);
        let checks = Arc::new(Mutex::new(0));
        let c2 = checks.clone();
        let ok = wait_until_unlocked(
            move || {
                *c2.lock().unwrap() += 1;
                false // 从来没锁过
            },
            &cancel,
            60,
            Duration::from_millis(1),
        );
        assert!(ok);
        assert_eq!(*checks.lock().unwrap(), 1, "没锁时只查一次");
    }

    #[test]
    fn unlocks_midway_after_some_polls() {
        let cancel = AtomicBool::new(false);
        let seq = Arc::new(Mutex::new(vec![true, true, false]));
        let s2 = seq.clone();
        let ok = wait_until_unlocked(
            move || s2.lock().unwrap().remove(0), // 锁两次后解锁
            &cancel,
            60,
            Duration::from_millis(1),
        );
        assert!(ok);
    }

    #[test]
    fn gives_up_after_the_deadline() {
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let ok = wait_until_unlocked(
            || true, // 永远锁着
            &cancel,
            1, // 1 秒上限（真实值是 30 分钟，测试里缩短）
            Duration::from_millis(20),
        );
        assert!(!ok, "超时要放弃");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancel_breaks_the_wait() {
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            c2.store(true, Ordering::SeqCst);
        });
        let ok = wait_until_unlocked(|| true, &cancel, 60, Duration::from_millis(10));
        assert!(!ok, "中止要立刻退出等待");
    }
}
