//! Safari 适配：把 CDP 语义翻译成 W3C WebDriver（`safaridriver`）。
//!
//! Safari 没有 CDP——Apple 不提供，`--remote-debugging-port` 对它完全无效。
//! 但它随系统自带 `safaridriver`，说的是 W3C WebDriver：一套纯 HTTP + JSON 的协议。
//!
//! ## 为什么是"翻译"而不是"另写一套会话"
//!
//! 引擎里有 19 个浏览器节点，全都建立在 [`crate::browser::BrowserSession`] 之上。
//! 而它们九成的动作最终落在同一个原语上——**在页面里跑一段 JS**。所以这里
//! 实现 [`CdpTransport`]，把 `Runtime.evaluate` 这类 CDP 调用翻译成 WebDriver
//! 的 HTTP 请求，再把响应翻译回 CDP 的形状。于是点击 / 输入 / 读文本 / 抽取 /
//! 断言 / 截图 / 翻页**一行都不用改**就同时支持两个浏览器。
//!
//! 翻译不了的（网络抓包、请求拦截、iframe、下载目录）一律返回明确的错误并
//! 指路 Chrome——静默降级比报错更难查，用户会以为"跑成功了但结果不对"。
//!
//! ## 两条前置条件（本模块只负责说清楚，不负责替用户开权限）
//!
//! 1. Safari 的「允许远程自动化」默认关闭，需要一次 `sudo safaridriver --enable`；
//! 2. Safari 同时只允许一个自动化会话，端口上已有会话时无法接管。

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};

use crate::error::{CoreError, CoreResult};
use crate::ports::CdpTransport;

/// 系统自带的 WebDriver 服务端。macOS 上一定有；没有说明系统被改过。
pub const SAFARIDRIVER: &str = "/usr/bin/safaridriver";

/// W3C 的元素引用键。协议把它写死成这个 UUID 字符串。
const ELEMENT_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";

/// 节点字段「浏览器」填的是不是 Safari。
///
/// 认三种写法：`safari` / `Safari.app` / `/Applications/Safari.app/Contents/MacOS/Safari`。
/// **不认** Safari Technology Preview——`safaridriver` 驱动不了它，
/// 让它走进启动分支只会得到一句莫名其妙的"浏览器启动后立刻退出"。
pub fn is_safari(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty() {
        return false;
    }
    n == "safari" || n.ends_with("/safari") || n.contains("safari.app")
}

/// 启动 `safaridriver`，等端口可连才返回子进程。
///
/// 与 [`crate::browser::spawn_browser`] 同一套约定：子进程交给
/// [`crate::browser::BrowserChild`] 回收，`keep_open` 时不杀。
pub fn spawn_safaridriver(port: u16) -> CoreResult<Child> {
    if !std::path::Path::new(SAFARIDRIVER).exists() {
        return Err(CoreError::Other(format!(
            "本机没有 {SAFARIDRIVER}。它随 macOS 一起提供，缺失说明系统被改动过——\
             请改用 Chrome 跑这条流程"
        )));
    }
    let mut child = Command::new(SAFARIDRIVER)
        .arg("-p")
        .arg(port.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| CoreError::Other(format!("启动 safaridriver 失败：{e}")))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if crate::browser::port_listening(port) {
            return Ok(child);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(CoreError::Other(format!(
                "safaridriver 启动后立刻退出（退出码 {status:?}）。\
                 常见原因：端口 {port} 被占用，或 Safari 的「允许远程自动化」没开启\
                 （执行一次 `sudo safaridriver --enable`）"
            )));
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            return Err(CoreError::Other(format!(
                "等了 10 秒，safaridriver 的端口 {port} 仍没有就绪，已终止它"
            )));
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// 一个 Safari 自动化会话。
///
/// 对外表现为 [`CdpTransport`]：`call("Runtime.evaluate", …)` 会变成
/// `POST /session/{id}/execute/sync`，回来的 `{"value": …}` 再包成 CDP 的
/// `{"result":{"result":{…}}}`。上层完全看不出差别。
#[derive(Debug)]
pub struct WebDriverSession {
    base: String,
    session_id: String,
}

impl WebDriverSession {
    /// 在 `port` 上创建会话（Safari 会被 safaridriver 拉起来）。
    pub fn open(port: u16) -> CoreResult<Self> {
        let base = format!("http://127.0.0.1:{port}");
        let body = json!({ "capabilities": { "alwaysMatch": { "browserName": "safari" } } });
        let (status, text) = http("POST", &format!("{base}/session"), Some(&body.to_string()), 90)?;
        if status >= 400 {
            return Err(create_error(&text));
        }
        let v: Json = serde_json::from_str(&text).map_err(|e| {
            CoreError::Other(format!(
                "safaridriver 返回的不是合法 JSON：{e}（前 200 字：{}）",
                clip(&text, 200)
            ))
        })?;
        let sid = v
            .pointer("/value/sessionId")
            .and_then(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CoreError::Other(format!(
                    "safaridriver 没有返回会话 id（前 200 字：{}）",
                    clip(&text, 200)
                ))
            })?;
        Ok(Self {
            base,
            session_id: sid.to_string(),
        })
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// 发一条 WebDriver 请求，返回 `value` 字段。4xx/5xx 一律转成可读错误。
    fn send(&mut self, method: &str, path: &str, body: Option<Json>, timeout: u64) -> CoreResult<Json> {
        let url = format!("{}/session/{}{}", self.base, self.session_id, path);
        let text_body = body.map(|b| b.to_string());
        let (status, text) = http(method, &url, text_body.as_deref(), timeout)?;
        let v: Json = serde_json::from_str(&text).unwrap_or(Json::Null);
        if status >= 400 {
            let msg = wd_error_message(&text).unwrap_or_else(|| clip(&text, 200));
            return Err(CoreError::Other(format!("Safari 拒绝 {method} {path}：{msg}")));
        }
        Ok(v.get("value").cloned().unwrap_or(Json::Null))
    }

    // ------------------------------------------------------------ 窗口（标签页）

    pub fn window_handles(&mut self) -> CoreResult<Vec<String>> {
        let v = self.send("GET", "/window/handles", None, 30)?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|h| h.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn current_window(&mut self) -> CoreResult<String> {
        let v = self.send("GET", "/window", None, 30)?;
        Ok(v.as_str().unwrap_or("").to_string())
    }

    pub fn switch_window(&mut self, handle: &str) -> CoreResult<()> {
        self.send("POST", "/window", Some(json!({ "handle": handle })), 30)?;
        Ok(())
    }

    /// 新建标签页，返回它的 handle。
    pub fn new_window(&mut self) -> CoreResult<String> {
        let v = self.send("POST", "/window/new", Some(json!({ "type": "tab" })), 60)?;
        v.get("handle")
            .and_then(|h| h.as_str())
            .map(str::to_string)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| {
                CoreError::Other(
                    "Safari 新建标签页后没有返回窗口句柄。\
                     如果这一步反复失败，请在「打开浏览器」节点里直接填要打开的网址"
                        .into(),
                )
            })
    }

    pub fn close_window(&mut self) -> CoreResult<()> {
        self.send("DELETE", "/window", None, 30)?;
        Ok(())
    }

    // ------------------------------------------------------------ 元素

    /// 按 CSS 选择器找元素，返回 W3C 的元素引用。找不到返回 `None`。
    fn find_element(&mut self, selector: &str) -> CoreResult<Option<Json>> {
        let body = json!({ "using": "css selector", "value": selector });
        let url = format!("{}/session/{}/element", self.base, self.session_id);
        let (status, text) = http("POST", &url, Some(&body.to_string()), 30)?;
        if status >= 400 {
            // no such element 是"没找到"，不是"出错了"
            let err = wd_error_name(&text).unwrap_or_default();
            if err == "no such element" {
                return Ok(None);
            }
            let msg = wd_error_message(&text).unwrap_or_else(|| clip(&text, 200));
            return Err(CoreError::Other(format!(
                "Safari 找不到元素 {selector}：{msg}"
            )));
        }
        let v: Json = serde_json::from_str(&text).unwrap_or(Json::Null);
        Ok(v.pointer(&format!("/value/{ELEMENT_KEY}"))
            .cloned()
            .filter(|e| !e.is_null()))
    }

    /// 给 `<input type=file>` 塞文件：WebDriver 的 "send keys to element" 对
    /// 文件输入框就是"填路径"，与真人点选文件等价。
    pub fn upload_file(&mut self, selector: &str, path: &str) -> CoreResult<()> {
        let el = self.find_element(selector)?.ok_or_else(|| {
            CoreError::Other(format!("找不到文件输入框：{selector}"))
        })?;
        let id = el.as_str().unwrap_or("");
        let body = json!({ "text": path });
        self.send(
            "POST",
            &format!("/element/{id}/value"),
            Some(body),
            60,
        )?;
        Ok(())
    }
}

// ---------------------------------------------------------------- 传输层实现

impl CdpTransport for WebDriverSession {
    fn call(&mut self, method: &str, params: &str) -> CoreResult<String> {
        let params: Json = serde_json::from_str(params).unwrap_or(Json::Null);
        let plan = plan(&self.session_id, method, &params)?;

        // 一条 CDP 调用可能对应多条 WebDriver 请求（比如批量写 Cookie）
        let mut last = (200u16, String::from("{}"));
        for req in plan {
            let url = format!("{}{}", self.base, req.path);
            let body = req.body.as_ref().map(|b| b.to_string());
            // 导航是唯一"会等页面"的命令，给它更宽的预算；
            // 其余都是毫秒级操作，60 秒已经是异常值
            let timeout = if method == "Page.navigate" { 120 } else { 60 };
            last = http(req.method, &url, body.as_deref(), timeout)?;
        }
        translate(method, last.0, &last.1)
    }

    fn webdriver(&mut self) -> Option<&mut WebDriverSession> {
        Some(self)
    }
}

/// 一条 WebDriver 请求。
#[derive(Debug)]
struct WdRequest {
    method: &'static str,
    /// 相对 `/session/{id}` 的路径
    path: String,
    body: Option<Json>,
}

fn req(method: &'static str, path: String, body: Option<Json>) -> WdRequest {
    WdRequest { method, path, body }
}

/// CDP 方法 → WebDriver 请求序列。**纯函数**，测试直接断言映射结果。
fn plan(sid: &str, method: &str, params: &Json) -> CoreResult<Vec<WdRequest>> {
    let s = format!("/session/{sid}");
    let one = |r: WdRequest| -> CoreResult<Vec<WdRequest>> { Ok(vec![r]) };

    match method {
        "Runtime.evaluate" => {
            let expr = params
                .get("expression")
                .and_then(|e| e.as_str())
                .unwrap_or("");
            let (script, asynchronous) = wrap_eval(expr);
            let endpoint = if asynchronous { "async" } else { "sync" };
            one(req(
                "POST",
                format!("{s}/execute/{endpoint}"),
                Some(json!({ "script": script, "args": [] })),
            ))
        }
        "Page.navigate" => {
            let url = params.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if url.is_empty() {
                return Err(CoreError::Other("导航没有给网址".into()));
            }
            one(req("POST", format!("{s}/url"), Some(json!({ "url": url }))))
        }
        "Page.captureScreenshot" => one(req("GET", format!("{s}/screenshot"), None)),

        "Network.getAllCookies" => one(req("GET", format!("{s}/cookie"), None)),
        "Network.clearBrowserCookies" => one(req("DELETE", format!("{s}/cookie"), None)),
        "Network.setCookies" => {
            let list = params
                .get("cookies")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();
            let mut out = Vec::new();
            for c in &list {
                if let Some(cookie) = to_wd_cookie(c) {
                    out.push(req(
                        "POST",
                        format!("{s}/cookie"),
                        Some(json!({ "cookie": cookie })),
                    ));
                }
            }
            if out.is_empty() {
                // 一条都不合法：发一条空请求会报错，直接返回空计划
                out.push(req("GET", format!("{s}/cookie"), None));
            }
            Ok(out)
        }
        "Network.deleteCookies" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.is_empty() {
                return Err(CoreError::Other(
                    "删 Cookie 需要 name（Safari 只能按名字删）".into(),
                ));
            }
            one(req("DELETE", format!("{s}/cookie/{name}"), None))
        }

        "Input.dispatchKeyEvent" => one(req(
            "POST",
            format!("{s}/actions"),
            Some(key_actions(params)),
        )),
        "Input.insertText" => {
            let text = params.get("text").and_then(|t| t.as_str()).unwrap_or("");
            let mut acts = Vec::new();
            for ch in text.chars() {
                let v = ch.to_string();
                acts.push(json!({ "type": "keyDown", "value": v }));
                acts.push(json!({ "type": "keyUp", "value": v }));
            }
            if acts.is_empty() {
                return Ok(Vec::new());
            }
            one(req(
                "POST",
                format!("{s}/actions"),
                Some(actions_payload(json!({
                    "type": "key", "id": "keyboard", "actions": acts,
                }))),
            ))
        }
        "Input.dispatchMouseEvent" => {
            let kind = params.get("type").and_then(|t| t.as_str()).unwrap_or("");
            // 只映射了「移动鼠标」。按下/抬起必须走元素点击——用坐标点会点偏且不报错
            if kind != "mouseMoved" {
                return Err(CoreError::Other(format!(
                    "Safari 适配层只映射了鼠标移动（悬停），{kind} 请改用「网页点击」节点"
                )));
            }
            let x = params.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = params.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
            one(req(
                "POST",
                format!("{s}/actions"),
                Some(actions_payload(json!({
                    "type": "pointer", "id": "mouse",
                    "parameters": { "pointerType": "mouse" },
                    "actions": [{ "type": "pointerMove", "x": x, "y": y, "duration": 0, "origin": "viewport" }],
                }))),
            ))
        }

        // ---- 明确做不到的：报清楚，别让用户以为跑成功了
        "Fetch.enable" | "Fetch.disable" | "Fetch.fulfillRequest" | "Fetch.failRequest" => Err(
            CoreError::Other(
                "Safari 不支持请求拦截（「拦截请求」节点）。\
                 WebDriver 协议没有提供暂停/改写请求的能力，需要拦包请把「打开浏览器」\
                 节点里的浏览器改成 Chrome"
                    .into(),
            ),
        ),
        "Network.enable" | "Network.disable" | "Network.getResponseBody" => Err(CoreError::Other(
            "Safari 不支持网络抓包 / 等网络空闲（WebDriver 没有事件流）。\
             需要抓包请改用 Chrome，或把「等待」节点的状态改成「元素出现」".into(),
        )),
        "Page.getFrameTree" | "Page.createIsolatedWorld" => Err(CoreError::Other(
            "Safari 不支持切进 iframe（WebDriver 拿不到 frame 树）。\
             如果 iframe 里的内容必须操作，请改用 Chrome".into(),
        )),
        "Browser.setDownloadBehavior" | "Page.setDownloadBehavior" => Err(CoreError::Other(
            "Safari 不支持指定下载目录，文件会落到 Safari 的默认下载位置（通常是 ~/Downloads）。\
             需要控制下载目录请改用 Chrome".into(),
        )),
        "Page.addScriptToEvaluateOnNewDocument" => Err(CoreError::Other(
            "Safari 不支持给「之后新建的文档」预注入脚本。".into(),
        )),
        "Emulation.setDeviceMetricsOverride" | "Emulation.setLocaleOverride"
        | "Network.setUserAgentOverride" => Err(CoreError::Other(
            "Safari 不支持改视口 / 语言 / User-Agent（这些是 CDP 的 Emulation 能力）".into(),
        )),
        "DOM.getDocument" | "DOM.querySelector" | "DOM.setFileInputFiles" => Err(CoreError::Other(
            "Safari 不支持直接操作 DOM 节点（上传文件已单独适配，其他场景请用 JS）".into(),
        )),

        other => Err(CoreError::Other(format!(
            "Safari 适配层不认识这条 CDP 调用：{other}（WebDriver 协议里没有对应能力）"
        ))),
    }
}

/// WebDriver 响应 → CDP 信封。**纯函数**。
///
/// 返回的是**整个信封**（`{"result": …}` 或 `{"error": …}`），因为
/// [`crate::browser::BrowserSession::call`] 就是这么读的。
fn translate(method: &str, status: u16, body: &str) -> CoreResult<String> {
    let v: Json = serde_json::from_str(body).unwrap_or(Json::Null);

    // JS 执行失败走 exceptionDetails：上层会把它翻译成"页面里执行 JS 失败：…"，
    // 与 Chrome 下的观感一致。别的错误走 error 信封。
    if method == "Runtime.evaluate" {
        if status >= 400 {
            let msg = wd_error_message(body)
                .unwrap_or_else(|| clip(body, 200))
                .trim_start_matches("javascript error: ")
                .trim_start_matches("javascript error")
                .trim()
                .to_string();
            return Ok(json!({
                "result": { "exceptionDetails": { "exception": { "description": msg } } }
            })
            .to_string());
        }
        let value = v.get("value").cloned().unwrap_or(Json::Null);
        // 异步脚本用 __macrpa_error 把 Promise 的失败带回来
        if let Some(err) = value.get("__macrpa_error").and_then(|e| e.as_str()) {
            return Ok(json!({
                "result": { "exceptionDetails": { "exception": { "description": err } } }
            })
            .to_string());
        }
        return Ok(json!({ "result": { "result": typed(&value) } }).to_string());
    }

    if status >= 400 {
        let msg = wd_error_message(body).unwrap_or_else(|| clip(body, 200));
        // 导航失败：BrowserSession 会读 errorText 拼出「打开 {url} 失败：…」
        if method == "Page.navigate" {
            return Ok(json!({ "result": { "errorText": msg } }).to_string());
        }
        return Ok(json!({ "error": { "message": msg } }).to_string());
    }

    let value = v.get("value").cloned().unwrap_or(Json::Null);
    let result = match method {
        "Page.captureScreenshot" => json!({ "data": value }),
        "Network.getAllCookies" => {
            let cookies: Vec<Json> = value
                .as_array()
                .map(|a| a.iter().map(from_wd_cookie).collect())
                .unwrap_or_default();
            json!({ "cookies": cookies })
        }
        _ => json!({}),
    };
    Ok(json!({ "result": result }).to_string())
}

/// 给 CDP 的 `Runtime.evaluate` 补一个 `type` 字段。
///
/// CDP 的远端对象带类型；WebDriver 只回裸 JSON。上层只区分 `undefined`
/// 和"有值"，所以这里按 JSON 种类反推即可。
fn typed(v: &Json) -> Json {
    let t = match v {
        Json::Null => "null",
        Json::Bool(_) => "boolean",
        Json::Number(_) => "number",
        Json::String(_) => "string",
        Json::Array(_) | Json::Object(_) => "object",
    };
    json!({ "type": t, "value": v })
}

fn actions_payload(source: Json) -> Json {
    json!({ "actions": [source] })
}

/// 把表达式包装成 `execute/sync` 的函数体。
///
/// 三种写法，按用户实际会写的样子分：
/// - `document.title` → `return (document.title);`（最常见）
/// - `a(); b()` → `return eval("a(); b()");`（多语句：CDP 下取的是完成值）
/// - 已经写了 `return …` → 原样（用户在 CDP 下写不出这种，但 WebDriver 下正好）
///
/// 含 `await` / `fetch(` 的走 `execute/async`：CDP 的 `awaitPromise` 会自动等，
/// 而 WebDriver 的 sync 会把 Promise 序列化成 `{}`——那是最糟的"看起来成功了"。
fn wrap_eval(expr: &str) -> (String, bool) {
    let t = expr.trim();
    let asynchronous = t.contains("await ")
        || t.contains("await(")
        || t.contains("new Promise")
        || t.contains("fetch(")
        || t.contains("Promise.");
    if asynchronous {
        // 失败必须自己带回来：execute/async 里抛异常不会传到 HTTP 响应
        let script = format!(
            "const done = arguments[arguments.length - 1];\n\
             (async () => {{ done(await ({t})); }})()\n\
             .catch((e) => done({{ __macrpa_error: String((e && e.stack) || e) }}));"
        );
        return (script, true);
    }
    let trimmed = t.trim_end_matches(';').trim_end();
    if trimmed.starts_with("return") {
        (t.to_string(), false)
    } else if trimmed.contains(';') || t.contains('\n') {
        (format!("return eval({});", crate::browser::js_str(t)), false)
    } else {
        (format!("return ({trimmed});"), false)
    }
}

// ---------------------------------------------------------------- 键位与 Cookie

/// CDP 的按键参数 → W3C actions。
///
/// CDP 把一次按键拆成 `keyDown` / `keyUp` 两条调用，WebDriver 的 actions
/// 也支持"按下状态跨请求保持"，所以两边能对齐：keyDown 时把修饰键一起按下，
/// keyUp 时先抬键再抬修饰键。
fn key_actions(params: &Json) -> Json {
    let kind = params.get("type").and_then(|t| t.as_str()).unwrap_or("keyDown");
    let key = params.get("key").and_then(|k| k.as_str()).unwrap_or("");
    let text = params.get("text").and_then(|t| t.as_str()).unwrap_or("");
    let modifiers = params
        .get("modifiers")
        .and_then(|m| m.as_i64())
        .unwrap_or(0);

    let value = wd_key(key, text).unwrap_or_else(|| key.to_string());
    let mut mods = Vec::new();
    if modifiers & 1 != 0 {
        mods.push("\u{e00a}"); // Alt
    }
    if modifiers & 2 != 0 {
        mods.push("\u{e009}"); // Control
    }
    if modifiers & 4 != 0 {
        mods.push("\u{e03d}"); // Meta / Command
    }
    if modifiers & 8 != 0 {
        mods.push("\u{e008}"); // Shift
    }

    let mut acts: Vec<Json> = Vec::new();
    if kind == "keyUp" {
        acts.push(json!({ "type": "keyUp", "value": value }));
        for m in mods {
            acts.push(json!({ "type": "keyUp", "value": m }));
        }
    } else {
        for m in mods {
            acts.push(json!({ "type": "keyDown", "value": m }));
        }
        acts.push(json!({ "type": "keyDown", "value": value }));
    }
    actions_payload(json!({ "type": "key", "id": "keyboard", "actions": acts }))
}

/// 按键名 → WebDriver 的 Unicode 码位。
///
/// 功能键与修饰键在 WebDriver 里是 PUA 段（`\uE000` 起），普通字符原样。
fn wd_key(key: &str, text: &str) -> Option<String> {
    let named = match key {
        "Enter" => "\u{e007}",
        "Tab" => "\u{e004}",
        "Escape" => "\u{e00c}",
        "Backspace" => "\u{e003}",
        "Delete" => "\u{e017}",
        " " => "\u{e00d}",
        "ArrowLeft" => "\u{e012}",
        "ArrowUp" => "\u{e013}",
        "ArrowRight" => "\u{e014}",
        "ArrowDown" => "\u{e015}",
        "Home" => "\u{e011}",
        "End" => "\u{e010}",
        "PageUp" => "\u{e00e}",
        "PageDown" => "\u{e00f}",
        "Insert" => "\u{e016}",
        other => {
            // F1–F12 连续排布
            if let Some(n) = other.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                if (1..=12).contains(&n) {
                    let cp = 0xe031 + (n - 1);
                    return char::from_u32(cp).map(|c| c.to_string());
                }
            }
            if key.chars().count() == 1 {
                return Some(key.to_string());
            }
            return if text.chars().count() == 1 {
                Some(text.to_string())
            } else {
                None
            };
        }
    };
    Some(named.to_string())
}

/// CDP 形状的 Cookie → WebDriver 形状。字段名不同（`expires` vs `expiry`），
/// 多出来的 `size` / `session` / `priority` 会让 WebDriver 直接报错，必须剔掉。
fn to_wd_cookie(c: &Json) -> Option<Json> {
    let name = c.get("name").and_then(|v| v.as_str())?;
    let value = c.get("value").and_then(|v| v.as_str()).unwrap_or("");
    let mut out = json!({ "name": name, "value": value });
    if let Some(p) = c.get("path").and_then(|v| v.as_str()) {
        out["path"] = json!(p);
    }
    if let Some(d) = c.get("domain").and_then(|v| v.as_str()) {
        // WebDriver 要的是裸域名，前导点会被 Safari 拒
        out["domain"] = json!(d.trim_start_matches('.'));
    }
    if let Some(s) = c.get("secure").and_then(|v| v.as_bool()) {
        out["secure"] = json!(s);
    }
    if let Some(h) = c.get("httpOnly").and_then(|v| v.as_bool()) {
        out["httpOnly"] = json!(h);
    }
    if let Some(e) = c.get("expires").and_then(|v| v.as_f64()) {
        if e > 0.0 {
            out["expiry"] = json!(e as i64);
        }
    }
    if let Some(s) = c.get("sameSite").and_then(|v| v.as_str()) {
        out["sameSite"] = json!(s.to_ascii_lowercase());
    }
    Some(out)
}

fn from_wd_cookie(c: &Json) -> Json {
    let mut out = json!({
        "name": c.get("name").cloned().unwrap_or(Json::Null),
        "value": c.get("value").cloned().unwrap_or(Json::Null),
        "domain": c.get("domain").cloned().unwrap_or_else(|| json!("")),
        "path": c.get("path").cloned().unwrap_or_else(|| json!("/")),
        "secure": c.get("secure").cloned().unwrap_or_else(|| json!(false)),
        "httpOnly": c.get("httpOnly").cloned().unwrap_or_else(|| json!(false)),
        "session": c.get("expiry").is_none(),
    });
    if let Some(e) = c.get("expiry").and_then(|v| v.as_i64()) {
        out["expires"] = json!(e as f64);
    }
    if let Some(s) = c.get("sameSite").and_then(|v| v.as_str()) {
        let mut chars = s.chars();
        let cap = match chars.next() {
            Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        };
        out["sameSite"] = json!(cap);
    }
    out
}

// ---------------------------------------------------------------- 小工具

fn http(method: &str, url: &str, body: Option<&str>, timeout_secs: u64) -> CoreResult<(u16, String)> {
    let r = crate::http::request_full(method, url, body, &[], timeout_secs).map_err(|e| {
        CoreError::Other(format!(
            "连不上 safaridriver（{url}）：{e}。它还在运行吗？\
             用「打开浏览器」节点重新打开一次"
        ))
    })?;
    Ok((r.status, r.body))
}

/// WebDriver 错误响应里的 `value.message`。
fn wd_error_message(body: &str) -> Option<String> {
    let v: Json = serde_json::from_str(body).ok()?;
    v.pointer("/value/message")
        .and_then(|m| m.as_str())
        .map(str::to_string)
        .or_else(|| v.get("value").and_then(|m| m.as_str()).map(str::to_string))
}

/// WebDriver 错误响应里的 `value.error`（`no such element` 之类）。
fn wd_error_name(body: &str) -> Option<String> {
    let v: Json = serde_json::from_str(body).ok()?;
    v.pointer("/value/error")
        .and_then(|m| m.as_str())
        .map(str::to_string)
}

/// 创建会话失败时，把 safaridriver 那句笼统的错误翻译成"下一步做什么"。
fn create_error(body: &str) -> CoreError {
    let Some(msg) = wd_error_message(body) else {
        // 端口上有东西在监听，但它说的不是 WebDriver——最常见的是用户把端口
        // 指到了一个 Chrome 的调试端口上。
        return CoreError::Other(format!(
            "端口上的服务不是 safaridriver（响应里没有 WebDriver 的 value.error 字段）。\
             如果这个端口被别的浏览器或程序占着，把「调试端口」改成 0 让 MacRPA 自己挑一个。\n\
             原始响应：{}",
            clip(body, 200)
        ));
    };
    let lower = msg.to_lowercase();

    if lower.contains("remote automation") || lower.contains("not allowed") || lower.contains("not enabled") {
        return CoreError::Other(format!(
            "Safari 没有开启「允许远程自动化」，这是它默认的状态。最省事的做法是先执行一次\
             （会要求管理员密码）：\n  sudo safaridriver --enable\n\
             也可以手动开：Safari → 设置 → 高级 → 勾选「显示网页开发者功能」，\
             再回到「设置 → 开发」勾选「允许远程自动化」。然后重新运行。\n\
             原始错误：{msg}"
        ));
    }
    if lower.contains("session") && (lower.contains("already") || lower.contains("in use")) {
        return CoreError::Other(format!(
            "这个端口上已经有一个 Safari 自动化会话在跑（Safari 同时只允许一个）。\
             先关掉它：结束那个自动化窗口，或执行 `killall safaridriver`；\
             也可以把「调试端口」改成 0，让 MacRPA 另起一个。原始错误：{msg}"
        ));
    }
    CoreError::Other(format!("safaridriver 拒绝创建会话：{msg}"))
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect::<String>() + "…"
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------ 名称识别

    #[test]
    fn safari_names_are_recognized() {
        assert!(is_safari("safari"));
        assert!(is_safari(" Safari "));
        assert!(is_safari("Safari.app"));
        assert!(is_safari("/Applications/Safari.app/Contents/MacOS/Safari"));
        // Chrome 不能被误判——误判的后果是拿 Chrome 去连 safaridriver
        assert!(!is_safari("chrome"));
        assert!(!is_safari("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"));
        assert!(!is_safari(""));
    }

    #[test]
    fn safari_technology_preview_is_not_safari() {
        // safaridriver 驱动不了 STP，让它走启动分支只会得到一句莫名其妙的报错
        assert!(!is_safari("Safari Technology Preview"));
    }

    // ------------------------------------------------------------ 表达式包装

    #[test]
    fn plain_expression_becomes_return() {
        let (s, async_) = wrap_eval("document.title");
        assert_eq!(s, "return (document.title);");
        assert!(!async_);
    }

    #[test]
    fn statement_script_falls_back_to_eval() {
        let (s, _) = wrap_eval("document.querySelector('#a').click(); document.title");
        assert!(s.starts_with("return eval("), "{s}");
        // 原文必须完整保留在字面量里
        assert!(s.contains("querySelector"));
    }

    #[test]
    fn script_that_already_returns_is_left_alone() {
        let (s, _) = wrap_eval("return document.title;");
        assert_eq!(s, "return document.title;");
    }

    #[test]
    fn await_switches_to_async_execute() {
        // CDP 的 awaitPromise 会自动等；WebDriver 的 sync 只会把 Promise 序列化成 {}
        let (s, async_) = wrap_eval("await fetch('/api').then(r => r.json())");
        assert!(async_);
        assert!(s.contains("arguments[arguments.length - 1]"), "{s}");
        // 失败必须自己带回响应里
        assert!(s.contains("__macrpa_error"), "{s}");
    }

    #[test]
    fn fetch_is_treated_as_async() {
        let (_, async_) = wrap_eval("fetch('/x').then(r => r.text())");
        assert!(async_);
    }

    // ------------------------------------------------------------ 请求映射

    fn p(v: Json) -> Json {
        v
    }

    #[test]
    fn evaluate_maps_to_execute_sync() {
        let reqs = plan("S1", "Runtime.evaluate", &p(json!({"expression": "1+1"}))).unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].path, "/session/S1/execute/sync");
        let body = reqs[0].body.as_ref().unwrap();
        assert_eq!(body["script"], json!("return (1+1);"));
        assert_eq!(body["args"], json!([]));
    }

    #[test]
    fn navigate_maps_to_url_endpoint() {
        let reqs = plan("S1", "Page.navigate", &p(json!({"url": "https://a.test"}))).unwrap();
        assert_eq!(reqs[0].path, "/session/S1/url");
        assert_eq!(reqs[0].body.as_ref().unwrap()["url"], json!("https://a.test"));
    }

    #[test]
    fn unsupported_cdp_methods_say_what_to_do() {
        let err = plan("S1", "Fetch.enable", &p(json!({}))).unwrap_err().to_string();
        assert!(err.contains("Safari 不支持"), "{err}");
        // 光说"不支持"没用，得指路
        assert!(err.contains("Chrome"), "{err}");

        let err = plan("S1", "Network.enable", &p(json!({}))).unwrap_err().to_string();
        assert!(err.contains("抓包") || err.contains("网络"), "{err}");
    }

    #[test]
    fn unknown_method_is_reported_not_ignored() {
        let err = plan("S1", "Page.dance", &p(json!({}))).unwrap_err().to_string();
        assert!(err.contains("Page.dance"), "{err}");
    }

    #[test]
    fn delete_cookie_needs_a_name() {
        let err = plan("S1", "Network.deleteCookies", &p(json!({}))).unwrap_err().to_string();
        assert!(err.contains("name"), "{err}");
    }

    // ------------------------------------------------------------ 响应翻译

    #[test]
    fn evaluate_result_is_wrapped_in_cdp_shape() {
        let out = translate("Runtime.evaluate", 200, r#"{"value":"标题"}"#).unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        assert_eq!(v["result"]["result"]["type"], json!("string"));
        assert_eq!(v["result"]["result"]["value"], json!("标题"));
    }

    #[test]
    fn evaluate_js_error_becomes_exception_details() {
        // 上层靠 exceptionDetails 拼出「页面里执行 JS 失败：…」
        let body = r#"{"value":{"error":"javascript error","message":"javascript error: SyntaxError: unexpected token"}}"#;
        let out = translate("Runtime.evaluate", 500, body).unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        let desc = v
            .pointer("/result/exceptionDetails/exception/description")
            .and_then(|d| d.as_str())
            .unwrap();
        assert!(desc.contains("SyntaxError"), "{desc}");
        // 前缀要剥掉，别让用户看到 "javascript error: javascript error:"
        assert!(!desc.starts_with("javascript error"), "{desc}");
    }

    #[test]
    fn async_rejection_is_surfaced_as_exception() {
        let out = translate(
            "Runtime.evaluate",
            200,
            r#"{"value":{"__macrpa_error":"TypeError: boom"}}"#,
        )
        .unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        let desc = v
            .pointer("/result/exceptionDetails/exception/description")
            .and_then(|d| d.as_str())
            .unwrap();
        assert_eq!(desc, "TypeError: boom");
    }

    #[test]
    fn navigate_error_uses_errortext_channel() {
        // navigate 读的是 result.errorText，不是 error 信封
        let body = r#"{"value":{"error":"invalid argument","message":"bad url"}}"#;
        let out = translate("Page.navigate", 400, body).unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        assert_eq!(v["result"]["errorText"], json!("bad url"));
    }

    #[test]
    fn other_errors_use_the_error_envelope() {
        let body = r#"{"value":{"error":"no such window","message":"window gone"}}"#;
        let out = translate("Page.captureScreenshot", 404, body).unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"]["message"], json!("window gone"));
    }

    #[test]
    fn screenshot_maps_value_to_data() {
        let out = translate("Page.captureScreenshot", 200, r#"{"value":"iVBORw0KGgo="}"#).unwrap();
        let v: Json = serde_json::from_str(&out).unwrap();
        assert_eq!(v["result"]["data"], json!("iVBORw0KGgo="));
    }

    // ------------------------------------------------------------ Cookie

    #[test]
    fn cookies_round_trip_through_both_shapes() {
        let cdp = json!({
            "name": "sid", "value": "abc", "domain": ".example.com", "path": "/",
            "expires": 1893456000.0, "httpOnly": true, "secure": true, "sameSite": "Lax",
            "size": 12, "session": false, "priority": "Medium"
        });
        let wd = to_wd_cookie(&cdp).unwrap();
        // 只读字段必须剔掉，否则 WebDriver 直接报错
        assert!(wd.get("size").is_none(), "{wd}");
        assert!(wd.get("priority").is_none(), "{wd}");
        // 域名去掉前导点
        assert_eq!(wd["domain"], json!("example.com"));
        // expires → expiry，且是整数秒
        assert_eq!(wd["expiry"], json!(1893456000i64));

        let back = from_wd_cookie(&wd);
        assert_eq!(back["name"], json!("sid"));
        assert_eq!(back["expires"], json!(1893456000.0));
        // sameSite 大写开头，与 CDP 一致
        assert_eq!(back["sameSite"], json!("Lax"));
    }

    #[test]
    fn session_cookie_has_no_expiry() {
        let wd = to_wd_cookie(&json!({"name": "a", "value": "b"})).unwrap();
        assert!(wd.get("expiry").is_none(), "{wd}");
        let back = from_wd_cookie(&wd);
        assert_eq!(back["session"], json!(true));
    }

    #[test]
    fn set_cookies_issues_one_request_per_cookie() {
        let params = json!({"cookies": [
            {"name": "a", "value": "1"},
            {"name": "b", "value": "2"},
            // 没有 name 的条目直接跳过，不能整批失败
            {"value": "x"}
        ]});
        let reqs = plan("S1", "Network.setCookies", &params).unwrap();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].path, "/session/S1/cookie");
        assert_eq!(reqs[0].body.as_ref().unwrap()["cookie"]["name"], json!("a"));
    }

    // ------------------------------------------------------------ 键位

    #[test]
    fn enter_maps_to_the_pua_code_point() {
        let acts = key_actions(&json!({"type": "keyDown", "key": "Enter", "modifiers": 0}));
        assert_eq!(acts["actions"][0]["actions"][0]["value"], json!("\u{e007}"));
    }

    #[test]
    fn meta_combo_presses_modifier_first() {
        let acts = key_actions(&json!({"type": "keyDown", "key": "a", "modifiers": 4}));
        let seq = acts["actions"][0]["actions"].as_array().unwrap();
        // ⌘ 先按下，再按 a——顺序反了就成了"输入 a 然后按 ⌘"
        assert_eq!(seq[0]["value"], json!("\u{e03d}"));
        assert_eq!(seq[1]["value"], json!("a"));
    }

    #[test]
    fn key_up_releases_the_key_before_the_modifier() {
        let acts = key_actions(&json!({"type": "keyUp", "key": "a", "modifiers": 4}));
        let seq = acts["actions"][0]["actions"].as_array().unwrap();
        assert_eq!(seq[0]["value"], json!("a"));
        assert_eq!(seq[1]["value"], json!("\u{e03d}"));
    }

    #[test]
    fn function_keys_are_contiguous() {
        assert_eq!(wd_key("F1", ""), Some("\u{e031}".to_string()));
        assert_eq!(wd_key("F12", ""), Some("\u{e03c}".to_string()));
        assert_eq!(wd_key("F13", ""), None);
    }

    #[test]
    fn insert_text_emits_one_pair_per_character() {
        let reqs = plan("S1", "Input.insertText", &p(json!({"text": "中a"}))).unwrap();
        let seq = reqs[0].body.as_ref().unwrap()["actions"][0]["actions"]
            .as_array()
            .unwrap();
        // 两个字符 → 4 条（每字一按一抬）
        assert_eq!(seq.len(), 4);
        assert_eq!(seq[0]["value"], json!("中"));
    }

    #[test]
    fn mouse_click_is_refused_so_it_cannot_land_in_the_wrong_place() {
        // 只映射了 hover。真让它按坐标点，会"点偏了还不报错"——比失败更糟
        let err = plan("S1", "Input.dispatchMouseEvent", &p(json!({"type": "mousePressed"})))
            .unwrap_err()
            .to_string();
        assert!(err.contains("网页点击"), "{err}");
    }

    #[test]
    fn hover_maps_to_a_pointer_move() {
        let reqs = plan(
            "S1",
            "Input.dispatchMouseEvent",
            &p(json!({"type": "mouseMoved", "x": 12.0, "y": 34.0})),
        )
        .unwrap();
        let act = &reqs[0].body.as_ref().unwrap()["actions"][0];
        assert_eq!(act["parameters"]["pointerType"], json!("mouse"));
        assert_eq!(act["actions"][0]["x"], json!(12.0));
        assert_eq!(act["actions"][0]["origin"], json!("viewport"));
    }

    // ------------------------------------------------------------ 真实 HTTP

    /// 起一个只说一句话的 HTTP 服务，模拟 safaridriver。
    ///
    /// 这是唯一能验证"URL 拼对了、会话 id 取对了、错误翻译对了"的办法——
    /// 纯函数测不到这三件事，而真跑 Safari 需要 `sudo safaridriver --enable`。
    fn fake_server(responses: Vec<(u16, &'static str)>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body) in responses {
                let (mut sock, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(_) => break,
                };
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).unwrap_or(0);
                seen.push(String::from_utf8_lossy(&buf[..n]).to_string());
                let reason = if code >= 400 { "Internal Server Error" } else { "OK" };
                let resp = format!(
                    "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes());
                let _ = sock.flush();
            }
            seen
        });
        (port, handle)
    }

    #[test]
    fn open_extracts_the_session_id() {
        let (port, server) = fake_server(vec![(
            200,
            r#"{"value":{"sessionId":"ABC-123","capabilities":{"browserName":"safari"}}}"#,
        )]);
        let s = WebDriverSession::open(port).unwrap();
        assert_eq!(s.session_id(), "ABC-123");

        // 后续请求必须把会话 id 拼进路径
        let (port2, server2) = fake_server(vec![(200, r#"{"value":"https://a.test/x"}"#)]);
        let mut s2 = WebDriverSession { base: format!("http://127.0.0.1:{port2}"), session_id: "S9".into() };
        let v = s2.send("GET", "/url", None, 5).unwrap();
        assert_eq!(v, json!("https://a.test/x"));
        let seen = server2.join().unwrap();
        assert!(seen[0].starts_with("GET /session/S9/url"), "{}", seen[0]);

        let _ = server.join().unwrap();
    }

    #[test]
    fn open_translates_the_remote_automation_error() {
        let (port, server) = fake_server(vec![(
            500,
            r#"{"value":{"error":"session not created","message":"Could not create a new session: Safari's 'Allow Remote Automation' is not enabled."}}"#,
        )]);
        let err = WebDriverSession::open(port).unwrap_err().to_string();
        assert!(err.contains("safaridriver --enable"), "{err}");
        assert!(err.contains("允许远程自动化"), "{err}");
        let _ = server.join().unwrap();
    }

    #[test]
    fn open_translates_the_session_in_use_error() {
        let (port, server) = fake_server(vec![(
            500,
            r#"{"value":{"error":"session not created","message":"Session is already started"}}"#,
        )]);
        let err = WebDriverSession::open(port).unwrap_err().to_string();
        assert!(err.contains("killall safaridriver"), "{err}");
        let _ = server.join().unwrap();
    }

    #[test]
    fn open_explains_when_the_port_is_not_safaridriver() {
        // 端口被别的程序占着（比如 Chrome 的调试端口）：不能只回一段 HTML
        let (port, server) = fake_server(vec![(404, "<html>Not Found</html>")]);
        let err = WebDriverSession::open(port).unwrap_err().to_string();
        assert!(err.contains("不是 safaridriver"), "{err}");
        assert!(err.contains("改成 0"), "{err}");
        let _ = server.join().unwrap();
    }

    #[test]
    fn call_sends_the_wrapped_script_and_returns_a_cdp_envelope() {
        let (port, server) = fake_server(vec![(200, r#"{"value":"页面标题"}"#)]);
        let mut s = WebDriverSession {
            base: format!("http://127.0.0.1:{port}"),
            session_id: "S1".into(),
        };
        let raw = s
            .call("Runtime.evaluate", r#"{"expression":"document.title"}"#)
            .unwrap();
        let v: Json = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["result"]["result"]["value"], json!("页面标题"));

        let seen = server.join().unwrap();
        assert!(seen[0].starts_with("POST /session/S1/execute/sync"), "{}", seen[0]);
        assert!(seen[0].contains("return (document.title);"), "{}", seen[0]);
    }

    #[test]
    fn find_element_returns_none_for_no_such_element() {
        let (port, server) = fake_server(vec![(
            404,
            r#"{"value":{"error":"no such element","message":"no element"}}"#,
        )]);
        let mut s = WebDriverSession {
            base: format!("http://127.0.0.1:{port}"),
            session_id: "S1".into(),
        };
        assert!(s.find_element("#nope").unwrap().is_none());
        let _ = server.join().unwrap();
    }
}
