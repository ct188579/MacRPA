//! 浏览器自动化（CDP 协议）。
//!
//! 与 AI / OCR 同一套取舍：不引重型依赖、逻辑留在 core、平台细节隔离。
//! - 会话逻辑（导航等待、点击、输入、取文本）是**纯逻辑**，走 [`crate::ports::CdpTransport`]
//!   端口——测试里用假传输层回放 CDP 响应即可，不用真开浏览器。
//! - 真正的 WebSocket 传输在 `macrpa-platform`（tungstenite，阻塞式，与引擎线程模型一致）。
//!
//! 为什么走 CDP 而不是 AX 操作 Chrome：网页是 DOM 树，AX 树是它的有损投影，
//! 表单、iframe、阴影 DOM 在 AX 层面目全非。CDP 拿到的才是浏览器自己看到的页面。
//!
//! 会话生命周期由引擎持有：`BrowserOpen` 建立，后续浏览器节点复用，
//! 流程结束（成功、失败、panic 都算）时引擎释放——自己启动的浏览器随子进程退出。

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};

use crate::error::{CoreError, CoreResult};
use crate::ports::{BrowserDriver, CdpTransport};
use crate::value::Value;

/// 检查 `127.0.0.1:{port}` 是否有服务在监听。
///
/// 用于「附加模式」判断：端口上已经有浏览器（带调试端口启动的）就直接连，
/// 不再启动第二个实例——Chromium 同一个 user-data-dir 只允许一个实例，
/// 盲目启动会静默失败，只剩一个白屏窗口。
pub fn port_listening(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(400),
    )
    .is_ok()
}

/// 按名字找浏览器可执行文件。
///
/// `name` 规则：
/// - 空 / None → 按固定顺序找本机已装的内核（Chrome → Edge → Chromium → Brave）
/// - 含 `/` → 当作完整路径
/// - 其他 → 先对固定表，再试 `/Applications/{name}.app/Contents/MacOS/{name}`
pub fn find_browser_binary(name: Option<&str>) -> CoreResult<String> {
    const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
    const EDGE: &str = "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge";
    const CHROMIUM: &str = "/Applications/Chromium.app/Contents/MacOS/Chromium";
    const BRAVE: &str = "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser";

    let named = name.map(str::trim).filter(|s| !s.is_empty());
    let Some(name) = named else {
        return [CHROME, EDGE, CHROMIUM, BRAVE]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
            .map(str::to_string)
            .ok_or_else(|| {
                // 本机只装了 Safari 时，别让人去装 Chrome——Safari 也能自动化
                let safari_hint = if std::path::Path::new("/Applications/Safari.app").exists() {
                    "；本机有 Safari，可以把「浏览器」填成 safari 走 Safari 自动化"
                } else {
                    ""
                };
                CoreError::Other(format!(
                    "没有找到 Chrome / Edge / Chromium / Brave，请在节点里填写浏览器路径{safari_hint}"
                ))
            });
    };

    if name.contains('/') {
        if std::path::Path::new(name).exists() {
            return Ok(name.to_string());
        }
        return Err(CoreError::Other(format!("浏览器路径不存在：{name}")));
    }

    let table: &[(&str, &str)] = &[
        ("chrome", CHROME),
        ("google chrome", CHROME),
        ("edge", EDGE),
        ("microsoft edge", EDGE),
        ("chromium", CHROMIUM),
        ("brave", BRAVE),
    ];
    let lower = name.to_lowercase();
    if let Some((_, p)) = table.iter().find(|(k, _)| *k == lower) {
        if std::path::Path::new(p).exists() {
            return Ok((*p).to_string());
        }
        return Err(CoreError::Other(format!(
            "本机没有安装 {name}，请在节点里填写浏览器可执行文件的完整路径"
        )));
    }

    let guess = format!("/Applications/{name}.app/Contents/MacOS/{name}");
    if std::path::Path::new(&guess).exists() {
        return Ok(guess);
    }
    Err(CoreError::Other(format!(
        "找不到浏览器「{name}」：既不是 Chrome/Edge/Chromium 的别名，\
         也没有 /Applications/{name}.app"
    )))
}

/// `~` 开头的路径展开到用户主目录（用户写 `~/browsers/profile` 应该能用）。
fn expand_home(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return std::path::Path::new(&home)
                .join(rest)
                .to_string_lossy()
                .into_owned();
        }
    }
    path.to_string()
}

/// 启动一个浏览器实例的参数。
///
/// 用结构体而不是十个位置参数：参数一多，调用点就看不出哪个是哪个了。
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions<'a> {
    pub headless: bool,
    /// 0 = 自动挑一个空闲端口（多流程并行时避免撞车）
    pub port: u16,
    pub profile: Option<&'a str>,
    pub user_agent: Option<&'a str>,
    /// `1280x800` 或 `1280,800`
    pub viewport: Option<&'a str>,
    pub locale: Option<&'a str>,
    /// 形如 `http://127.0.0.1:7890`
    pub proxy: Option<&'a str>,
}

/// 挑一个当前空闲的本机端口。
pub fn free_debug_port() -> CoreResult<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| CoreError::Other(format!("挑空闲端口失败：{e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CoreError::Other(format!("读端口号失败：{e}")))?
        .port();
    drop(listener);
    Ok(port)
}

/// 解析 `1280x800` / `1280,800` / `1280×800`。
pub fn parse_viewport(size: &str) -> Option<(u32, u32)> {
    let s = size.trim().replace('X', "x").replace('×', "x").replace(',', "x");
    let (w, h) = s.split_once('x')?;
    let w = w.trim().parse::<u32>().ok()?;
    let h = h.trim().parse::<u32>().ok()?;
    if w >= 200 && h >= 200 {
        Some((w, h))
    } else {
        None
    }
}

/// 启动一个带调试端口的浏览器，等到端口可连才返回子进程。
///
/// 用独立 user-data-dir（默认临时目录）而不是用户日常的配置：
/// 一是绕开「同 profile 只能一个实例」的坑，二是自动化不该碰用户的登录态。
pub fn spawn_browser(binary: &str, opts: &LaunchOptions<'_>) -> CoreResult<Child> {
    let port = opts.port;
    // 默认目录带上端口号：两条流程并行时各自一个 profile，
    // 否则 Chromium 会因为"同一用户目录已有实例"直接退出。
    let profile_dir = match opts.profile.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => expand_home(p),
        None => std::env::temp_dir()
            .join(format!("macrpa-browser-profile-{port}"))
            .to_string_lossy()
            .into_owned(),
    };

    let mut args = vec![
        format!("--remote-debugging-port={port}"),
        format!("--user-data-dir={profile_dir}"),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--window-size=1366,900".to_string(),
    ];
    if let Some(ua) = opts.user_agent.map(str::trim).filter(|s| !s.is_empty()) {
        args.push(format!("--user-agent={ua}"));
    }
    if let Some(size) = opts.viewport.map(str::trim).filter(|s| !s.is_empty()) {
        // 接受 1280x800 / 1280,800 两种写法
        let normalized = size.replace('x', ",").replace('X', ",");
        args.push(format!("--window-size={normalized}"));
    }
    if let Some(lang) = opts.locale.map(str::trim).filter(|s| !s.is_empty()) {
        args.push(format!("--lang={lang}"));
    }
    if let Some(proxy) = opts.proxy.map(str::trim).filter(|s| !s.is_empty()) {
        args.push(format!("--proxy-server={proxy}"));
    }
    if opts.headless {
        args.push("--headless=new".to_string());
        args.push("--disable-gpu".to_string());
    }

    let mut child = Command::new(binary)
        .args(&args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| CoreError::Other(format!("启动浏览器失败（{binary}）：{e}")))?;

    // 端口就绪才算启动成功。上限给足 15 秒：老机器 + 杀毒扫描首启可能很慢。
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if port_listening(port) {
            return Ok(child);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(CoreError::Other(format!(
                "浏览器启动后立刻退出了（退出码 {status:?}）。\
                 常见原因：调试端口 {port} 被占用，或用户数据目录损坏"
            )));
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            return Err(CoreError::Other(format!(
                "等了 15 秒，调试端口 {port} 仍没有就绪，已终止浏览器进程"
            )));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// 会话背后是哪套协议。
///
/// 两个浏览器的"能力集"不一样（Safari 没有网络抓包、请求拦截、iframe），
/// 少数节点要据此提前给出可读的错误，而不是等 CDP 调用撞墙后回一句
/// "不认识的命令"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    /// Chrome / Edge / Chromium / Brave：Chrome DevTools Protocol
    Cdp,
    /// Safari：W3C WebDriver（见 [`crate::webdriver`]）
    WebDriver,
}

/// 一个已连接的浏览器会话（绑定到某个页面标签）。
pub struct BrowserSession {
    transport: Box<dyn CdpTransport>,
    /// 调试端口。切换标签页要重新问一遍 `/json/list`，所以得记住它。
    port: u16,
    /// 切进 iframe 之后的执行上下文；None = 主文档。
    /// 所有 `Runtime.evaluate` 都带上它，于是点击/输入/读文本自动落到同一个框里。
    frame_ctx: Option<i64>,
    /// 请求拦截规则（`browser_route` 装上的）。为空时完全不碰 Fetch 域。
    routes: Vec<RouteRule>,
    kind: TransportKind,
}

impl BrowserSession {
    /// 连接到 `port` 上的浏览器，取第一个页面标签。
    pub fn attach(driver: &dyn BrowserDriver, port: u16) -> CoreResult<Self> {
        Ok(Self::attach_pick(driver, port, &TabPick::First)?.0)
    }

    /// 连上一个 Safari 会话（`safaridriver` 已经在该端口上跑着）。
    ///
    /// 与 CDP 的 [`Self::attach`] 是两条路：Safari 没有 `/json/list`，
    /// 标签页是 WebDriver 的"窗口句柄"，会话由 `POST /session` 创建。
    pub fn attach_webdriver(port: u16) -> CoreResult<Self> {
        let wd = crate::webdriver::WebDriverSession::open(port)?;
        Ok(Self {
            transport: Box::new(wd),
            port,
            frame_ctx: None,
            routes: Vec::new(),
            kind: TransportKind::WebDriver,
        })
    }

    pub fn kind(&self) -> TransportKind {
        self.kind
    }

    /// 当前会话是不是 Safari。
    pub fn is_safari(&self) -> bool {
        self.kind == TransportKind::WebDriver
    }

    /// 连接到 `port` 上的浏览器，按 `pick` 挑一个页面标签。
    ///
    /// 返回会话与它当前连接的那个标签——切完之后把标题打进日志，
    /// 用户才能确认"真的切对了"。
    pub fn attach_pick(
        driver: &dyn BrowserDriver,
        port: u16,
        pick: &TabPick,
    ) -> CoreResult<(Self, PageTarget)> {
        let pages = list_pages(port)?;
        // 浏览器刚起来时可能一个标签页都没有（--headless 下常见）→ 新建一个。
        // 这一步只在"完全没标签"时发生，填了匹配条件时不会凭空造出标签。
        let target = if pages.is_empty() {
            new_tab(port)?
        } else {
            pick.one(&pages, port)?
        };
        let transport = driver.connect_ws(&target.ws)?;
        Ok((
            Self {
                transport,
                port,
                frame_ctx: None,
                routes: Vec::new(),
                kind: TransportKind::Cdp,
            },
            target,
        ))
    }

    /// 测试注入假传输层用。
    #[cfg(test)]
    pub(crate) fn with_transport(transport: Box<dyn CdpTransport>) -> Self {
        Self {
            transport,
            port: 0,
            frame_ctx: None,
            routes: Vec::new(),
            kind: TransportKind::Cdp,
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// 切到另一个已打开的标签页。连不上/找不到时保持原标签不变。
    ///
    /// `driver` 只对 CDP 有用（切标签要新建一条 WebSocket）；Safari 的窗口
    /// 切换是同一个 HTTP 会话里的一个请求，传 `None` 也能切。
    pub fn switch_tab(
        &mut self,
        driver: Option<&dyn BrowserDriver>,
        pick: &TabPick,
    ) -> CoreResult<PageTarget> {
        if self.is_safari() {
            return self.wd_switch_tab(pick);
        }
        let driver = driver.ok_or_else(|| {
            CoreError::Unsupported("当前环境不支持浏览器自动化".into())
        })?;
        let pages = list_pages(self.port)?;
        let mut target = pick.one(&pages, self.port)?;
        // 先连新标签，连成功了才替换——否则一次失败的切换会把当前会话也搞坏
        let transport = driver.connect_ws(&target.ws)?;
        self.transport = transport;
        // /json/list 里的标题是快照；读一次真标题，日志才可信
        if let Ok(t) = self.title() {
            if !t.is_empty() {
                target.title = t;
            }
        }
        Ok(target)
    }

    /// 新建一个标签页，可选地直接打开某个网址。
    ///
    /// 分两步（先 `/json/new` 建空标签，再导航）：新版 Chrome 已经**忽略**
    /// `/json/new?url=` 这个参数——传了也只会得到 about:blank。
    /// 与其赌浏览器版本，不如自己导航一次，行为对所有版本一致。
    pub fn open_tab(
        &mut self,
        driver: Option<&dyn BrowserDriver>,
        url: Option<&str>,
    ) -> CoreResult<PageTarget> {
        if self.is_safari() {
            return self.wd_open_tab(url);
        }
        let driver = driver.ok_or_else(|| {
            CoreError::Unsupported("当前环境不支持浏览器自动化".into())
        })?;
        let mut target = new_tab(self.port)?;
        let transport = driver.connect_ws(&target.ws)?;
        self.transport = transport;

        match url.map(str::trim).filter(|u| !u.is_empty()) {
            Some(u) => {
                let title = self.navigate(u, 15_000)?;
                target.url = u.to_string();
                target.title = title;
            }
            None => {
                if let Ok(t) = self.title() {
                    target.title = t;
                }
            }
        }
        Ok(target)
    }

    // ---------------------------------------------------------------- Safari 标签页

    /// Safari 的标签页列表。
    ///
    /// WebDriver 的窗口句柄只给一串不透明字符串，标题和网址得挨个切过去问一次。
    /// 窗口通常只有几个，这点开销换来「按标题找标签页」在 Safari 下也能用。
    /// 读完会切回原来那个窗口——不能因为列个列表就把用户从当前页带走。
    fn wd_pages(&mut self) -> CoreResult<Vec<PageTarget>> {
        let (original, handles) = {
            let wd = self
                .transport
                .webdriver()
                .ok_or_else(|| CoreError::Other("当前会话不是 Safari".into()))?;
            (wd.current_window().ok(), wd.window_handles()?)
        };
        if handles.is_empty() {
            return Err(CoreError::Other(
                "Safari 里没有任何窗口。先用「打开浏览器」节点打开一个网址".into(),
            ));
        }
        let mut out = Vec::new();
        for handle in handles {
            let ok = {
                let wd = self.transport.webdriver().unwrap();
                wd.switch_window(&handle).is_ok()
            };
            if !ok {
                continue;
            }
            let title = self.title().unwrap_or_default();
            let url = self.current_url().unwrap_or_default();
            out.push(PageTarget {
                id: handle,
                title,
                url,
                // WebDriver 没有"调试地址"这一层
                ws: String::new(),
            });
        }
        if let Some(orig) = original {
            if let Some(wd) = self.transport.webdriver() {
                let _ = wd.switch_window(&orig);
            }
        }
        Ok(out)
    }

    fn wd_switch_tab(&mut self, pick: &TabPick) -> CoreResult<PageTarget> {
        let pages = self.wd_pages()?;
        let mut target = pick.one(&pages, self.port)?;
        {
            let wd = self
                .transport
                .webdriver()
                .ok_or_else(|| CoreError::Other("当前会话不是 Safari".into()))?;
            wd.switch_window(&target.id)?;
        }
        if let Ok(t) = self.title() {
            if !t.is_empty() {
                target.title = t;
            }
        }
        Ok(target)
    }

    fn wd_open_tab(&mut self, url: Option<&str>) -> CoreResult<PageTarget> {
        let handle = {
            let wd = self
                .transport
                .webdriver()
                .ok_or_else(|| CoreError::Other("当前会话不是 Safari".into()))?;
            wd.new_window()?
        };
        let mut target = PageTarget {
            id: handle,
            title: String::new(),
            url: url.unwrap_or("").to_string(),
            ws: String::new(),
        };
        match url.map(str::trim).filter(|u| !u.is_empty()) {
            Some(u) => target.title = self.navigate(u, 15_000)?,
            None => target.title = self.title().unwrap_or_default(),
        }
        Ok(target)
    }

    /// 当前标签页的标题。
    pub fn title(&mut self) -> CoreResult<String> {
        match self.eval("document.title")? {
            Value::Str(t) => Ok(t),
            _ => Ok(String::new()),
        }
    }

    /// 发一条 CDP 命令，返回 `result` 字段。
    pub fn call(&mut self, method: &str, params: &str) -> CoreResult<Json> {
        let raw = self.transport.call(method, params)?;
        // 请求拦截是"事件驱动"的：Fetch 暂停的请求必须在这里回话，
        // 否则导航/点击会一直卡住。所有命令都经过这里，所以挂这儿最稳。
        self.drain_paused();
        let v: Json = serde_json::from_str(&raw).map_err(|e| {
            CoreError::Other(format!("CDP 返回的不是合法 JSON：{e}（前 120 字：{}）", {
                let s: String = raw.chars().take(120).collect();
                s
            }))
        })?;
        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("未知错误");
            return Err(CoreError::Other(format!("浏览器拒绝 {method}：{msg}")));
        }
        Ok(v.get("result").cloned().unwrap_or(Json::Null))
    }

    /// 在页面里执行 JS，拿回按值序列化的结果。
    ///
    /// `awaitPromise: true` 让 `fetch(...)` 这类表达式也能直接写；
    /// `returnByValue: true` 拿到的是纯数据而不是远端对象句柄。
    pub fn eval(&mut self, expression: &str) -> CoreResult<Value> {
        let mut params = json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true,
        });
        // 切进 iframe 后，后续所有 JS 都跑在那个框的上下文里
        if let Some(id) = self.frame_ctx {
            params["contextId"] = json!(id);
        }
        let result = self.call("Runtime.evaluate", &params.to_string())?;

        if let Some(ex) = result.get("exceptionDetails") {
            let desc = ex
                .pointer("/exception/description")
                .or_else(|| ex.get("text"))
                .and_then(|s| s.as_str())
                .unwrap_or("未知 JS 错误");
            // 截掉 "Uncaught" 前缀，报错信息短一半
            let desc = desc.trim_start_matches("Uncaught ").trim();
            return Err(CoreError::Other(format!("页面里执行 JS 失败：{desc}")));
        }

        let remote = result
            .get("result")
            .ok_or_else(|| CoreError::Other("CDP 返回里缺少 result 字段".into()))?;
        // undefined / null 直接给 Value::Null，别让用户看到 "undefined" 字符串
        let r#type = remote.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if r#type == "undefined" {
            return Ok(Value::Null);
        }
        Ok(crate::ai::json_to_value(
            remote.get("value").unwrap_or(&Json::Null),
        ))
    }

    /// 打开网址并等加载完成，返回页面标题。
    ///
    /// 用 `document.readyState` 轮询而不是订阅 Page.loadEventFired 事件：
    /// 事件可能在我们连上之前就已经发过（缓存页），错过就要干等超时。
    pub fn navigate(&mut self, url: &str, timeout_ms: u64) -> CoreResult<String> {
        if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://"))
        {
            return Err(CoreError::Other(format!(
                "网址必须以 http:// / https:// / file:// 开头：{url}"
            )));
        }
        let params = json!({ "url": url });
        let result = self.call("Page.navigate", &params.to_string())?;
        if let Some(err) = result.get("errorText").and_then(|e| e.as_str()) {
            return Err(CoreError::Other(format!("打开 {url} 失败：{err}")));
        }

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        // 导航刚开始时执行上下文可能还没建好，`eval` 会短暂报错。
        // 那不是失败，等它就对了——超时时把最后一次错误带出去，才算给了线索。
        let mut last_err: Option<String> = None;
        loop {
            let state = match self.eval("document.readyState") {
                Ok(v) => v,
                Err(e) => {
                    last_err = Some(e.to_string());
                    Value::Null
                }
            };
            if state.as_str() == Some("complete") {
                break;
            }
            if Instant::now() > deadline {
                let detail = match &last_err {
                    Some(e) => format!("，最后一次检查失败：{e}"),
                    None => String::new(),
                };
                return Err(CoreError::Other(format!(
                    "等了 {} 毫秒页面还没加载完（{url}）。慢站点请调大「等待加载」{detail}",
                    timeout_ms
                )));
            }
            std::thread::sleep(Duration::from_millis(150));
        }

        match self.eval("document.title")? {
            Value::Str(t) => Ok(t),
            _ => Ok(String::new()),
        }
    }

    /// 把焦点移到元素上（配合 `press_key` 用：先聚焦再按键，才是人的顺序）。
    pub fn focus(&mut self, selector: &str) -> CoreResult<()> {
        let sel = js_str(selector);
        let js = page_js(&format!(
            "const el = __pick({sel});\
             if (!el) throw new Error(\"找不到元素: \" + {sel});\
             el.scrollIntoView({{block: \"center\"}});\
             el.focus();"
        ));
        self.eval(&js)?;
        Ok(())
    }

    /// 点击元素：先滚到可见，再触发 `.click()`。
    pub fn click(&mut self, selector: &str) -> CoreResult<()> {
        let sel = js_str(selector);
        let js = page_js(&format!(
            "const el = __pick({sel});\
             if (!el) throw new Error(\"找不到元素: \" + {sel});\
             el.scrollIntoView({{block: \"center\"}});\
             el.click();"
        ));
        self.eval(&js)?;
        Ok(())
    }

    /// 往输入框写文本：原生 value setter + input/change 事件。
    pub fn fill(&mut self, selector: &str, text: &str) -> CoreResult<()> {
        let sel = js_str(selector);
        let val = js_str(text);
        let js = page_js(&format!(
            r#"const el = __pick({sel});
if (!el) throw new Error("找不到元素: " + {sel});
el.focus();
if (el.isContentEditable) {{
  el.textContent = {val};
  el.dispatchEvent(new Event("input", {{bubbles: true}}));
}} else {{
  let setter = null;
  try {{ setter = Object.getOwnPropertyDescriptor(el.__proto__, "value").set; }} catch (e) {{}}
  if (setter) setter.call(el, {val}); else el.value = {val};
  el.dispatchEvent(new Event("input", {{bubbles: true}}));
  el.dispatchEvent(new Event("change", {{bubbles: true}}));
}}"#
        ));
        self.eval(&js)?;
        Ok(())
    }

    /// 读文本。`selector` 为空读整页正文。
    pub fn text(&mut self, selector: Option<&str>) -> CoreResult<String> {
        let js = match selector {
            Some(s) => {
                let sel = js_str(s);
                page_js(&format!(
                    "const el = __pick({sel});\
                     if (!el) throw new Error(\"找不到元素: \" + {sel});\
                     return el.innerText ?? el.textContent ?? \"\";"
                ))
            }
            None => "document.body ? document.body.innerText : ''".to_string(),
        };
        match self.eval(&js)? {
            Value::Str(t) => Ok(t),
            _ => Ok(String::new()),
        }
    }

    /// 截当前视口为 PNG 写入文件，返回字节数。
    pub fn screenshot(&mut self, path: &str) -> CoreResult<usize> {
        let result = self.call(
            "Page.captureScreenshot",
            &json!({ "format": "png" }).to_string(),
        )?;
        Self::save_png(&result, path)
    }

    /// 截单个元素（验证码图片 / canvas 等）为 PNG 写入文件，返回字节数。
    ///
    /// 先 `scrollIntoView` 再按元素盒模型算 clip：验证码经常长在视口外面，
    /// 只截视口会得到一张没有验证码的图。`scale: 2` 是给 OCR 放大字号用的。
    pub fn screenshot_element(&mut self, selector: &str, path: &str) -> CoreResult<usize> {
        let sel = js_str(selector);
        let js = page_js(&format!(
            r#"const el = __pick({sel});
if (!el) throw new Error("找不到元素: " + {sel});
el.scrollIntoView({{block: "center", inline: "center", behavior: "instant"}});
const r = el.getBoundingClientRect();
if (r.width < 2 || r.height < 2) throw new Error("元素没有尺寸（可能被隐藏）: " + {sel});
return JSON.stringify({{ x: r.left + window.scrollX, y: r.top + window.scrollY, width: r.width, height: r.height }});"#
        ));
        let raw = match self.eval(&js)? {
            Value::Str(s) => s,
            _ => return Err(CoreError::Other("读取元素位置失败：返回值不是字符串".into())),
        };
        let rect: Json = serde_json::from_str(&raw)
            .map_err(|e| CoreError::Other(format!("读取元素位置失败：{e}")))?;
        let num = |key: &str| {
            rect.get(key)
                .and_then(|v| v.as_f64())
                .ok_or_else(|| CoreError::Other(format!("元素位置缺少 {key}")))
        };

        let result = self.call(
            "Page.captureScreenshot",
            &json!({
                "format": "png",
                "captureBeyondViewport": true,
                "clip": {
                    "x": num("x")?,
                    "y": num("y")?,
                    "width": num("width")?,
                    "height": num("height")?,
                    "scale": 2.0
                }
            })
            .to_string(),
        )?;
        Self::save_png(&result, path)
    }

    /// 把 `Page.captureScreenshot` 返回的 base64 解成文件。
    fn save_png(result: &Json, path: &str) -> CoreResult<usize> {
        let data = result
            .get("data")
            .and_then(|d| d.as_str())
            .ok_or_else(|| CoreError::Other("CDP 截图返回里缺少 data 字段".into()))?;
        use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
        let bytes = B64
            .decode(data)
            .map_err(|e| CoreError::Other(format!("CDP 截图数据不是合法 base64：{e}")))?;

        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::Other(format!("创建目录失败：{e}")))?;
        }
        std::fs::write(path, &bytes)
            .map_err(|e| CoreError::Other(format!("写入截图失败：{e}")))?;
        Ok(bytes.len())
    }
    // ---------------------------------------------------------------- 登录态

    /// 导出 Cookie。`domain` 非空时只留匹配该域名的（含其子域）。
    ///
    /// 用 `Network.getAllCookies` 拿全量再在本地过滤，而不是 `Network.getCookies`
    /// 按 URL 取：后者要拼一个合法 URL（还得猜 http/https、端口、路径），
    /// 而用户心里想的就是"某个域名的 Cookie"，域名比较比 URL 拼装可靠。
    ///
    /// **返回值里有会话凭证**，调用方按密码级别处理。
    pub fn cookies(&mut self, domain: Option<&str>) -> CoreResult<Vec<Value>> {
        let result = self.call("Network.getAllCookies", "{}")?;
        let list = result
            .get("cookies")
            .and_then(|c| c.as_array())
            .ok_or_else(|| CoreError::Other("CDP 没有返回 cookies 字段".into()))?;

        let want = domain.map(|d| d.trim().trim_start_matches('.').to_ascii_lowercase());
        let mut out = Vec::new();
        for c in list {
            let cd = c.get("domain").and_then(|d| d.as_str()).unwrap_or("");
            if let Some(w) = &want {
                if !domain_matches(cd, w) {
                    continue;
                }
            }
            out.push(crate::ai::json_to_value(c));
        }
        Ok(out)
    }

    /// 把 Cookie 灌进浏览器（`cookies` 是 `cookies()` 的原样输出）。
    ///
    /// 只保留 CDP 认识的字段：`Network.setCookies` 遇到多余字段会直接报错，
    /// 而导出的 JSON 里常有 `size` / `session` / `priority` 这些只读字段。
    /// 返回成功写入的条数。
    pub fn set_cookies(&mut self, cookies: &Value) -> CoreResult<usize> {
        let items = match cookies {
            Value::List(l) => l.clone(),
            // 用户手写一条也行：单个对象当成只有一条
            Value::Map(_) => vec![cookies.clone()],
            Value::Str(s) => {
                let parsed: Json = serde_json::from_str(s)
                    .map_err(|e| CoreError::Other(format!("Cookie 变量不是合法 JSON：{e}")))?;
                match crate::ai::json_to_value(&parsed) {
                    Value::List(l) => l,
                    v @ Value::Map(_) => vec![v],
                    _ => {
                        return Err(CoreError::Other(
                            "Cookie 变量应是数组，或 `[{...}]` 形式的 JSON".into(),
                        ))
                    }
                }
            }
            Value::Null => Vec::new(),
            other => {
                return Err(CoreError::Other(format!(
                    "Cookie 变量类型不对：{}（应为数组）",
                    other.type_name()
                )))
            }
        };

        let mut clean = Vec::new();
        for it in &items {
            if let Some(j) = cookie_to_cdp(it) {
                clean.push(j);
            }
        }
        if clean.is_empty() {
            return Ok(0);
        }
        let n = clean.len();
        // 分批发：一次几百条大 Cookie 会让 CDP 消息超限，50 条一批稳
        for chunk in clean.chunks(50) {
            self.call(
                "Network.setCookies",
                &json!({ "cookies": chunk }).to_string(),
            )?;
        }
        Ok(n)
    }

    /// 清 Cookie。给了域名只清该域名（含子域），留空清掉整个浏览器。
    /// 返回清掉的条数（整浏览器清理时返回 0，因为 CDP 不回报数量）。
    pub fn clear_cookies(&mut self, domain: Option<&str>) -> CoreResult<usize> {
        let want = match domain.map(|d| d.trim().trim_start_matches('.').to_ascii_lowercase()) {
            Some(w) if !w.is_empty() => w,
            // 没指定域名：整浏览器清空，一条命令
            _ => {
                self.call("Network.clearBrowserCookies", "{}")?;
                return Ok(0);
            }
        };

        let list = self.call("Network.getAllCookies", "{}")?;
        let cookies = list
            .get("cookies")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        let mut n = 0usize;
        for c in &cookies {
            let cd = c.get("domain").and_then(|d| d.as_str()).unwrap_or("");
            if !domain_matches(cd, &want) {
                continue;
            }
            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
            // deleteCookies 要 name + domain + path 三样才精确定位；
            // 只给 name 会把同名但不同路径的一起删掉
            let mut params = json!({ "name": name, "domain": cd });
            if let Some(p) = c.get("path").and_then(|v| v.as_str()) {
                params["path"] = json!(p);
            }
            if self
                .call("Network.deleteCookies", &params.to_string())
                .is_ok()
            {
                n += 1;
            }
        }
        Ok(n)
    }

    // ---------------------------------------------------------------- 采集

    /// 取出自上次调用以来攒下的事件（网络抓包靠它）。
    pub fn take_events(&mut self) -> Vec<String> {
        self.transport.take_events()
    }

    /// 等元素出现 / 可见 / 消失；也支持 `idle`（网络空闲）与 `response`（等某个响应）。
    ///
    /// 为什么不用 `Page.loadEventFired` 之类的事件：事件可能在命令发出前就
    /// 已经发完，错过就只能干等超时。轮询 `querySelector` 反而是唯一稳的。
    pub fn wait_for(
        &mut self,
        selector: &str,
        state: &str,
        timeout_ms: u64,
        idle_ms: u64,
    ) -> CoreResult<String> {
        match state {
            "idle" | "networkidle" => return self.wait_network("idle", "", timeout_ms, idle_ms),
            "response" => return self.wait_network("response", selector, timeout_ms, 0),
            _ => {}
        }
        let sel = js_str(selector);
        // 返回 exists / visible / hidden 三态，一条 JS 判完，省一次往返
        let js = page_js(&format!(
            r#"const el = __pick({sel});
if (!el) return "gone";
const r = el.getBoundingClientRect();
const s = getComputedStyle(el);
return (r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none")
  ? "visible" : "hidden";"#
        ));

        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(100));
        let mut last_state = "gone".to_string();
        // 页面跳转期 eval 会报错；记下最后一次错误，超时时能给用户真正的线索
        let mut last_err: Option<String> = None;

        loop {
            // 页面正在跳转时 `Runtime.evaluate` 会短暂报"找不到上下文"，
            // 这种错误不该让等待直接失败——继续轮询到超时才是用户想要的。
            match self.eval(&js) {
                Ok(v) => {
                    last_state = match v {
                        Value::Str(s) => s,
                        other => other.display(),
                    };
                    let ok = match state {
                        "gone" | "hidden" => last_state == "gone" || last_state == "hidden",
                        "exists" => last_state != "gone",
                        _ => last_state == "visible",
                    };
                    if ok {
                        return Ok(last_state);
                    }
                }
                Err(e) => last_err = Some(e.to_string()),
            }

            if Instant::now() > deadline {
                let want = match state {
                    "gone" => "消失",
                    "hidden" => "不可见",
                    "exists" => "出现（存在即可）",
                    _ => "可见",
                };
                let detail = match &last_err {
                    Some(e) => format!("最后一次检查失败：{e}"),
                    None => format!(
                        "当前状态：{}",
                        match last_state.as_str() {
                            "gone" => "不存在",
                            "hidden" => "存在但不可见",
                            _ => "可见",
                        }
                    ),
                };
                return Err(CoreError::Other(format!(
                    "等了 {timeout_ms} 毫秒，元素还没{want}：{selector}（{detail}）"
                )));
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    }

    /// 按选择器批量抽取成表格。
    ///
    /// `columns` 每行一个 `列名: css @属性`；css 留空表示整行文本，
    /// `@href` / `@src` 取属性，`@html` 取内层 HTML。
    pub fn extract(&mut self, row: &str, columns: &str, limit: u32) -> CoreResult<crate::value::DataTable> {
        use crate::value::{Column, DataTable};

        let cols = parse_columns(columns)?;
        let limit = if limit == 0 { 5000 } else { limit.min(50_000) };

        let spec: Vec<Json> = cols
            .iter()
            .map(|c| json!({ "n": c.name, "s": c.selector, "a": c.attr }))
            .collect();
        let js = page_js(
            &EXTRACT_JS
                .replace("__ROW__", &js_str(row))
                .replace(
                    "__COLS__",
                    &serde_json::to_string(&spec).unwrap_or_else(|_| "[]".into()),
                )
                .replace("__LIMIT__", &limit.to_string()),
        );

        let got = self.eval(&js)?;
        let mut table = DataTable::new(cols.iter().map(|c| Column::new(c.name.clone())).collect());
        if let Value::Map(m) = &got {
            if let Some(Value::List(rows)) = m.get("rows") {
                for r in rows {
                    let cells = match r {
                        Value::List(c) => c.clone(),
                        _ => continue,
                    };
                    table.push_row(cells);
                }
            }
        }
        Ok(table)
    }

    /// 开始记录网络：只开 Network 域，真正的收集在 [`Self::net_read`]。
    pub fn net_start(&mut self) -> CoreResult<()> {
        self.call(
            "Network.enable",
            &json!({ "maxTotalBufferSize": 20_000_000, "maxResourceBufferSize": 4_000_000 })
                .to_string(),
        )?;
        // 上一次残留的事件先清掉，否则读数会混进上一段的请求
        self.transport.take_events();
        Ok(())
    }

    pub fn net_stop(&mut self) -> CoreResult<()> {
        let _ = self.call("Network.disable", "{}");
        Ok(())
    }

    /// 把这段时间攒下的响应收成表格。
    ///
    /// 事件是"搭便车"来的：CDP 的读循环只在发命令时跑，所以这里用一条
    /// 无副作用的 `eval("1")` 当泵，边泵边收，直到 `wait_ms` 用完。
    pub fn net_read(&mut self, wait_ms: u64, filter: &str) -> CoreResult<crate::value::DataTable> {
        use crate::value::{Column, DataTable};
        use std::collections::{HashMap, HashSet};

        let mut table = DataTable::new(vec![
            Column::new("方法"),
            Column::new("状态"),
            Column::new("类型"),
            Column::new("网址"),
            Column::new("响应"),
        ]);
        let mut methods: HashMap<String, String> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        let deadline = Instant::now() + Duration::from_millis(wait_ms.max(200));

        loop {
            // 泵一下，让传输层把 socket 里积压的事件读进缓冲
            let _ = self.eval("1");

            for raw in self.transport.take_events() {
                let Ok(v) = serde_json::from_str::<Json>(&raw) else {
                    continue;
                };
                match v.get("method").and_then(|m| m.as_str()).unwrap_or("") {
                    "Network.requestWillBeSent" => {
                        let id = v.pointer("/params/requestId").and_then(|x| x.as_str());
                        let method = v.pointer("/params/request/method").and_then(|x| x.as_str());
                        if let (Some(id), Some(m)) = (id, method) {
                            methods.insert(id.to_string(), m.to_string());
                        }
                    }
                    "Network.responseReceived" => {
                        let id = v
                            .pointer("/params/requestId")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let url = v
                            .pointer("/params/response/url")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        if id.is_empty() || !seen.insert(id.to_string()) {
                            continue;
                        }
                        if !filter.is_empty() && !url.contains(filter) {
                            continue;
                        }
                        let status = v
                            .pointer("/params/response/status")
                            .and_then(|x| x.as_i64())
                            .unwrap_or(0);
                        let mime = v
                            .pointer("/params/response/mimeType")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        // 图片/字体/流媒体的 body 拿不到也没人看，跳过省时间
                        let worth_body = mime.is_empty()
                            || mime.contains("json")
                            || mime.contains("text")
                            || mime.contains("xml")
                            || mime.contains("javascript");
                        let body = if worth_body {
                            self.response_body(id).unwrap_or_default()
                        } else {
                            String::new()
                        };
                        table.push_row(vec![
                            Value::Str(
                                methods.get(id).cloned().unwrap_or_else(|| "GET".into()),
                            ),
                            Value::Int(status),
                            Value::Str(mime.to_string()),
                            Value::Str(url.to_string()),
                            Value::Str(clip(&body, 20_000)),
                        ]);
                    }
                    _ => {}
                }
            }

            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        Ok(table)
    }

    fn response_body(&mut self, request_id: &str) -> CoreResult<String> {
        let result = self.call(
            "Network.getResponseBody",
            &json!({ "requestId": request_id }).to_string(),
        )?;
        let body = result.get("body").and_then(|b| b.as_str()).unwrap_or("");
        let encoded = result
            .get("base64Encoded")
            .and_then(|b| b.as_bool())
            .unwrap_or(false);
        if !encoded {
            return Ok(body.to_string());
        }
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(body.trim())
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .map_err(|_| CoreError::Other("响应体是 Base64 但解不开".into()))
    }

    /// 设置下载目录（不等待）。
    pub fn set_download_dir(&mut self, dir: &str) -> CoreResult<()> {
        std::fs::create_dir_all(dir)?;
        let params = json!({ "behavior": "allow", "downloadPath": dir, "eventsEnabled": false });
        // `Browser.*` 在部分版本上只能由浏览器级会话调用，退回 `Page.*`
        match self.call("Browser.setDownloadBehavior", &params.to_string()) {
            Ok(_) => Ok(()),
            Err(_) => self
                .call("Page.setDownloadBehavior", &params.to_string())
                .map(|_| ()),
        }
    }

    // ---------------------------------------------------------------- 表单细节

    /// 选下拉框：按 value 或可见文字匹配。
    pub fn select_option(&mut self, selector: &str, value: &str) -> CoreResult<String> {
        let js = page_js(&format!(
            r#"const el = __pick({sel});
if (!el) return "missing";
if (el.tagName !== "SELECT") return "not-select:" + el.tagName;
const want = {val};
let hit = null;
for (const o of el.options) {{
  if (o.value === want || (o.text || "").trim() === want) {{ hit = o; break; }}
}}
if (!hit) return "no-option:" + Array.from(el.options).map(o => (o.text||"").trim()).slice(0, 8).join(" / ");
el.value = hit.value;
el.dispatchEvent(new Event("input", {{ bubbles: true }}));
el.dispatchEvent(new Event("change", {{ bubbles: true }}));
return "ok:" + (hit.text || hit.value).trim();"#,
            sel = js_str(selector),
            val = js_str(value)
        ));
        let got = self.eval(&js)?;
        let s = got.display();
        if let Some(rest) = s.strip_prefix("ok:") {
            return Ok(rest.to_string());
        }
        Err(CoreError::Other(match s.as_str() {
            "missing" => format!("找不到下拉框：{selector}"),
            other if other.starts_with("not-select:") => format!(
                "{selector} 不是 <select>（是 {}）。自定义下拉请用「点击」节点",
                other.trim_start_matches("not-select:")
            ),
            other if other.starts_with("no-option:") => format!(
                "下拉框里没有「{value}」。现有选项：{}",
                other.trim_start_matches("no-option:")
            ),
            _ => format!("选择失败：{s}"),
        }))
    }

    /// 给 `<input type=file>` 塞文件（走 DOM.setFileInputFiles，和真人选文件等价）。
    pub fn upload_file(&mut self, selector: &str, path: &str) -> CoreResult<()> {
        if !std::path::Path::new(path).exists() {
            return Err(CoreError::Other(format!("要上传的文件不存在：{path}")));
        }
        // Safari 走 WebDriver 的 "send keys to element"：对文件输入框来说
        // 填的就是路径，语义和 CDP 的 setFileInputFiles 一致。
        if self.is_safari() {
            let wd = self
                .transport
                .webdriver()
                .ok_or_else(|| CoreError::Other("当前会话不是 Safari".into()))?;
            return wd.upload_file(selector, path);
        }
        let doc = self.call("DOM.getDocument", &json!({ "depth": 1 }).to_string())?;
        let root = doc
            .pointer("/root/nodeId")
            .and_then(|x| x.as_i64())
            .ok_or_else(|| CoreError::Other("拿不到页面 DOM 根节点".into()))?;
        let found = self.call(
            "DOM.querySelector",
            &json!({ "nodeId": root, "selector": selector }).to_string(),
        )?;
        let node = found.get("nodeId").and_then(|x| x.as_i64()).unwrap_or(0);
        if node == 0 {
            return Err(CoreError::Other(format!("找不到文件输入框：{selector}")));
        }
        self.call(
            "DOM.setFileInputFiles",
            &json!({ "files": [path], "nodeId": node }).to_string(),
        )?;
        Ok(())
    }

    /// 把鼠标移到元素中心（触发 hover 菜单、tooltip）。
    pub fn hover(&mut self, selector: &str) -> CoreResult<()> {
        let js = page_js(&format!(
            r#"const el = __pick({sel});
if (!el) return null;
const r = el.getBoundingClientRect();
if (r.width <= 0 || r.height <= 0) return null;
el.scrollIntoView({{ block: "center", inline: "center" }});
const r2 = el.getBoundingClientRect();
return [r2.left + r2.width / 2, r2.top + r2.height / 2];"#,
            sel = js_str(selector)
        ));
        let got = self.eval(&js)?;
        let (x, y) = match got {
            Value::List(l) if l.len() == 2 => (
                l[0].as_i64().unwrap_or(0) as f64,
                l[1].as_i64().unwrap_or(0) as f64,
            ),
            _ => {
                return Err(CoreError::Other(format!(
                    "找不到可悬停的元素（或它尺寸为 0）：{selector}"
                )))
            }
        };
        self.call(
            "Input.dispatchMouseEvent",
            &json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none" }).to_string(),
        )?;
        Ok(())
    }

    /// 切进 iframe：按网址片段或序号（从 1 开始）找。
    ///
    /// 用 `createIsolatedWorld` 而不是直接在主世界执行：隔离世界能看到同一个
    /// DOM，但不会污染页面自己的全局变量（也不会被页面上的同名变量干扰）。
    pub fn use_frame(&mut self, which: &str) -> CoreResult<String> {
        let tree = self.call("Page.getFrameTree", "{}")?;
        let mut frames: Vec<(String, String)> = Vec::new();
        if let Some(root) = tree.get("frameTree") {
            collect_frames(root, &mut frames);
        }
        // 第一个是主框架，用户说"第 1 个 iframe"通常指第一个子框
        let children: Vec<&(String, String)> = frames.iter().skip(1).collect();
        if children.is_empty() {
            return Err(CoreError::Other("当前页面没有 iframe".into()));
        }

        let want = which.trim();
        let picked = if let Ok(n) = want.parse::<usize>() {
            children.get(n.saturating_sub(1))
        } else if want.is_empty() {
            children.first()
        } else {
            children.iter().find(|(_, url)| url.contains(want))
        };

        let Some((id, url)) = picked else {
            let list: Vec<String> = children
                .iter()
                .take(5)
                .map(|(_, u)| clip(u, 80))
                .collect();
            return Err(CoreError::Other(format!(
                "没找到匹配「{want}」的 iframe。现有：{}",
                list.join("；")
            )));
        };

        let world = self.call(
            "Page.createIsolatedWorld",
            &json!({ "frameId": id, "worldName": "macrpa" }).to_string(),
        )?;
        let ctx = world
            .get("executionContextId")
            .and_then(|x| x.as_i64())
            .ok_or_else(|| CoreError::Other("拿不到 iframe 的执行上下文".into()))?;
        self.frame_ctx = Some(ctx);
        Ok(clip(url, 80))
    }

    /// 回到主文档。
    pub fn use_main_frame(&mut self) {
        self.frame_ctx = None;
    }

    // ---------------------------------------------------------------- 键盘

    /// 发送一个组合键：`Enter` / `Tab` / `Escape` / `Meta+A` / `Control+Shift+T`。
    pub fn press_key(&mut self, combo: &str) -> CoreResult<()> {
        let key = ParsedKey::parse(combo)?;
        self.dispatch_key("keyDown", &key, true)?;
        self.dispatch_key("keyUp", &key, false)?;
        Ok(())
    }

    /// 逐字输入：每个字符发真实的 keydown/keyup（比 `fill` 更接近真人）。
    ///
    /// 非 ASCII（中文等）走 `Input.insertText`——CDP 的 keyEvent 只带得了
    /// 单字节 `text`，直接塞中文会丢字。
    pub fn type_slow(&mut self, text: &str, delay_ms: u64) -> CoreResult<()> {
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                self.press_key("Enter")?;
            } else if ch.is_ascii() {
                let key = ParsedKey::from_char(ch);
                self.dispatch_key("keyDown", &key, true)?;
                self.dispatch_key("keyUp", &key, false)?;
            } else {
                self.call(
                    "Input.insertText",
                    &json!({ "text": ch.to_string() }).to_string(),
                )?;
            }
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms.min(1000)));
            }
        }
        Ok(())
    }

    fn dispatch_key(&mut self, kind: &str, key: &ParsedKey, with_text: bool) -> CoreResult<()> {
        let mut params = json!({
            "type": kind,
            "key": key.key,
            "code": key.code,
            "windowsVirtualKeyCode": key.vk,
            "nativeVirtualKeyCode": key.vk,
            "modifiers": key.modifiers,
        });
        if with_text && !key.text.is_empty() {
            params["text"] = json!(key.text);
            params["unmodifiedText"] = json!(key.text);
        }
        self.call("Input.dispatchKeyEvent", &params.to_string())?;
        Ok(())
    }

    // ---------------------------------------------------------------- 断言

    /// 断言页面状态。返回实际值与是否通过，失败文案由调用方组装。
    pub fn assert_check(
        &mut self,
        kind: &str,
        selector: &str,
        attr: &str,
        expect: &str,
        js: &str,
        contains: bool,
    ) -> CoreResult<AssertResult> {
        let kind = kind.trim().to_ascii_lowercase();
        let sel = js_str(selector);
        let got = match kind.as_str() {
            "count" => self.eval(&page_js(&format!(
                "return __pickAll({sel}).length;"
            )))?,
            "url" => self.eval("location.href")?,
            "title" => self.eval("document.title")?,
            "js" => {
                let script = js.trim();
                if script.is_empty() {
                    return Err(CoreError::Other("断言节点（js）没有填写表达式".into()));
                }
                self.eval(script)?
            }
            "attr" => {
                let a = js_str(attr.trim());
                self.eval(&page_js(&format!(
                    "const el = __pick({sel});\
                     if (!el) return null;\
                     return el.getAttribute({a});"
                )))?
            }
            "value" => self.eval(&page_js(&format!(
                "const el = __pick({sel});\
                 if (!el) return null;\
                 return el.value ?? \"\";"
            )))?,
            _ => self.eval(&page_js(&format!(
                "const el = __pick({sel});\
                 if (!el) return null;\
                 return el.innerText ?? el.textContent ?? \"\";"
            )))?,
        };

        let missing = matches!(got, Value::Null);
        let actual = if missing {
            "<元素不存在>".to_string()
        } else {
            got.display().trim().to_string()
        };
        let want = expect.trim();
        let ok = if matches!(kind.as_str(), "count" | "url" | "title" | "js") {
            if want.is_empty() || want == "*" {
                if kind == "count" {
                    actual.parse::<u64>().map(|n| n > 0).unwrap_or(false)
                } else {
                    !actual.is_empty()
                }
            } else if contains {
                actual.contains(want)
            } else {
                actual == want
            }
        } else if missing {
            false
        } else if want.is_empty() || want == "*" {
            true
        } else if contains {
            actual.contains(want)
        } else {
            actual == want
        };
        Ok(AssertResult { actual, ok })
    }

    // ---------------------------------------------------------------- 网络等待

    /// 等网络空闲（`idle`）或等某个响应（`response`，`contains` = 网址片段）。
    pub fn wait_network(
        &mut self,
        mode: &str,
        contains: &str,
        timeout_ms: u64,
        idle_ms: u64,
    ) -> CoreResult<String> {
        self.call("Network.enable", "{}")?;
        // 残留事件先清掉，否则上一段的请求会被算进"还没空闲"
        self.transport.take_events();

        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(200));
        let mut inflight: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut urls: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut finished = 0usize;
        let mut idle_since: Option<Instant> = None;
        // 响应可能在 Network.enable 之前就完成了（比如导航时就发出的 XHR），
        // 事件流里不会有它；用 Performance Resource Timing 兜底，按网址补一遍。
        let seen_probe = if mode == "response" && !contains.trim().is_empty() {
            Some(page_js(&format!(
                "const frag = {}; return performance.getEntriesByType('resource')\
                 .map(e => e.name).filter(n => n.includes(frag));",
                js_str(contains.trim())
            )))
        } else {
            None
        };

        loop {
            // 泵一下：CDP 的事件只在发命令时才会被读进缓冲
            let _ = self.eval("1");
            for raw in self.transport.take_events() {
                let Ok(v) = serde_json::from_str::<Json>(&raw) else {
                    continue;
                };
                let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
                let id = v
                    .pointer("/params/requestId")
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                match method {
                    "Network.requestWillBeSent" => {
                        if id.is_empty() {
                            continue;
                        }
                        inflight.insert(id.to_string());
                        if let Some(u) = v.pointer("/params/request/url").and_then(|x| x.as_str()) {
                            urls.insert(id.to_string(), u.to_string());
                        }
                    }
                    "Network.responseReceived" => {
                        let u = v
                            .pointer("/params/response/url")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        if !contains.trim().is_empty() && u.contains(contains.trim()) {
                            return Ok(u.to_string());
                        }
                    }
                    "Network.loadingFinished" | "Network.loadingFailed" => {
                        if !id.is_empty() && inflight.remove(id) {
                            finished += 1;
                        }
                    }
                    _ => {}
                }
            }

            if mode == "response" {
                if let Some(probe) = &seen_probe {
                    if let Ok(Value::List(items)) = self.eval(probe) {
                        if let Some(Value::Str(u)) = items.into_iter().next() {
                            return Ok(u);
                        }
                    }
                }
                if let Some((_, u)) = urls.iter().find(|(_, u)| {
                    !contains.trim().is_empty() && u.contains(contains.trim())
                }) {
                    return Ok(u.clone());
                }
            } else if inflight.is_empty() {
                let since = *idle_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(idle_ms) {
                    return Ok(format!("网络已空闲（累计完成 {finished} 个请求）"));
                }
            } else {
                idle_since = None;
            }

            if Instant::now() > deadline {
                return Err(CoreError::Other(if mode == "response" {
                    format!(
                        "等了 {timeout_ms} 毫秒，没等到网址含「{}」的响应",
                        contains.trim()
                    )
                } else {
                    format!(
                        "等了 {timeout_ms} 毫秒，网络还没空闲（还有 {} 个请求在跑）",
                        inflight.len()
                    )
                }));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    // ---------------------------------------------------------------- 翻页

    /// 点「下一页」并等列表变化。返回是否真的变了（下一页不可点/没有下一页时为 false）。
    pub fn click_and_wait_change(
        &mut self,
        next: &str,
        row: &str,
        timeout_ms: u64,
    ) -> CoreResult<bool> {
        let sel = js_str(row);
        // 指纹取「数量 + 头两条 + 尾两条」而不是只看第一行：
        // 有些站翻页后第一行仍是同一条（置顶/重复数据），只看第一行会误判「已到最后一页」。
        // 反过来，整页完全没变化时继续翻到上限也无害——max_pages 是硬闸。
        let probe = page_js(&format!(
            "const els = __pickAll({sel});\
             if (!els.length) return \"0\";\
             const txt = (e) => (e.innerText || e.textContent || \"\").trim();\
             return els.length + \"#\" + els.slice(0, 2).map(txt).join(\"|\") + \"#\" \
                 + els.slice(-2).map(txt).join(\"|\");"
        ));
        let before = self.eval(&probe)?.display();
        self.click(next)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(300));
        loop {
            if Instant::now() > deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(150));
            // 读失败（页面正在跳转、执行上下文失效）也算"还没变化"，继续等；
            // 超时判定放在最前面，避免连续失败把循环变成死等。
            let now = match self.eval(&probe) {
                Ok(v) => v.display(),
                Err(_) => continue,
            };
            if now != before {
                return Ok(true);
            }
        }
    }

    // ---------------------------------------------------------------- 请求拦截

    /// 装一条拦截规则（block = 直接失败，mock = 返回假响应）。
    pub fn install_route(&mut self, rule: RouteRule) -> CoreResult<()> {
        let duplicate = self
            .routes
            .iter()
            .any(|r| r.pattern == rule.pattern && r.action == rule.action);
        if !duplicate {
            self.routes.push(rule);
        }
        let patterns: Vec<Json> = self
            .routes
            .iter()
            .map(|r| json!({ "urlPattern": r.pattern, "requestStage": "Request" }))
            .collect();
        self.call(
            "Fetch.enable",
            &json!({ "patterns": patterns }).to_string(),
        )?;
        Ok(())
    }

    /// 撤掉全部拦截规则。
    pub fn clear_routes(&mut self) -> CoreResult<()> {
        self.routes.clear();
        let _ = self.call("Fetch.disable", "{}");
        Ok(())
    }

    /// 回应被 Fetch 暂停的请求。只处理 `Fetch.requestPaused`。
    fn drain_paused(&mut self) {
        if self.routes.is_empty() {
            return;
        }
        let events = self.transport.take_events();
        for raw in events {
            let Ok(v) = serde_json::from_str::<Json>(&raw) else {
                continue;
            };
            if v.get("method").and_then(|m| m.as_str()) != Some("Fetch.requestPaused") {
                continue;
            }
            let Some(id) = v.pointer("/params/requestId").and_then(|x| x.as_str()) else {
                continue;
            };
            let url = v
                .pointer("/params/request/url")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let rule = self
                .routes
                .iter()
                .find(|r| wildcard_match(&r.pattern, url))
                .or_else(|| self.routes.first())
                .cloned();
            let Some(rule) = rule else {
                continue;
            };
            if rule.action == "mock" {
                use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
                let body = B64.encode(rule.body.as_bytes());
                let _ = self.transport.call(
                    "Fetch.fulfillRequest",
                    &json!({
                        "requestId": id,
                        "responseCode": rule.status.max(200),
                        "responseHeaders": [
                            { "name": "Content-Type", "value": rule.content_type }
                        ],
                        "body": body,
                    })
                    .to_string(),
                );
            } else {
                let _ = self.transport.call(
                    "Fetch.failRequest",
                    &json!({ "requestId": id, "errorReason": "BlockedByClient" }).to_string(),
                );
            }
        }
    }

    // ---------------------------------------------------------------- 录制

    /// 开始录制页面操作（注入监听脚本，并让新文档也自动注入）。
    pub fn record_start(&mut self) -> CoreResult<()> {
        self.eval(RECORDER_JS)?;
        if self.is_safari() {
            // WebDriver 没有「给之后新建的文档预注入脚本」的能力。当前页照常录，
            // 只是页面一跳转就断——这比整条流程失败好，但调用方要能提醒用户。
            return Ok(());
        }
        self.call(
            "Page.addScriptToEvaluateOnNewDocument",
            &json!({ "source": RECORDER_JS }).to_string(),
        )?;
        Ok(())
    }

    /// 录制是不是只在当前页面有效（Safari 没有预注入能力）。
    pub fn record_is_page_scoped(&self) -> bool {
        self.is_safari()
    }

    /// 结束录制，返回录到的动作（click / fill / key）。
    pub fn record_stop(&mut self) -> CoreResult<Vec<Json>> {
        let got = self.eval("JSON.stringify(window.__macrpaRec || [])")?;
        let text = match got {
            Value::Str(s) => s,
            _ => "[]".to_string(),
        };
        let list: Json = serde_json::from_str(&text).unwrap_or(Json::Array(Vec::new()));
        let _ = self.eval("window.__macrpaRec = []");
        Ok(list.as_array().cloned().unwrap_or_default())
    }

    pub fn current_url(&mut self) -> CoreResult<String> {
        match self.eval("location.href")? {
            Value::Str(s) => Ok(s),
            _ => Ok(String::new()),
        }
    }

    pub fn in_frame(&self) -> bool {
        self.frame_ctx.is_some()
    }
}

// 会话本身不需要 Drop：**不关标签页**。
//
// 旧实现在 Drop 里发 `Page.close`，接管模式（连到用户自己开的浏览器）下
// 会把用户的标签页关掉——那里可能有没提交的表单。我们自己启动的浏览器
// 由 [`BrowserChild`] 整体回收，不需要逐个关标签。



// ---------------------------------------------------------------- 选择器与脚本

/// 统一选择器：在前面拼上 `__pick` / `__pickAll`，所有 DOM 操作共用一套语法。
///
/// 支持：
/// - 普通 CSS：`#id`、`.class`、`a[href]`
/// - `text=登录`：按可见文字（子串、不区分大小写）找
/// - `role=button[登录]` / `role=button:登录`：按 ARIA 角色 + 名称找
/// - `xpath=//button[contains(., "登录")]`
/// - `a >>> b`：穿透 shadow DOM
///
/// 每次都在 IIFE 里重新声明，避免同一执行上下文里 `const` 重复声明报错。
fn page_js(body: &str) -> String {
    format!("(() => {{\n{PICK_JS}\n{body}\n}})()")
}

const PICK_JS: &str = r##"
const __mw = (s) => (s == null ? "" : String(s));
const __vis = (el) => {
  if (!el || el.nodeType !== 1 || !el.isConnected) return false;
  const r = el.getBoundingClientRect();
  const s = getComputedStyle(el);
  return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none";
};
const __name = (el) => {
  const g = (k) => ((el.getAttribute && el.getAttribute(k)) || "");
  const al = g("aria-label");
  if (al.trim()) return al.trim();
  const lb = g("aria-labelledby");
  if (lb.trim()) {
    const doc = el.ownerDocument || document;
    const t = lb.split(/\s+/).map((id) => (doc.getElementById(id) || {}).innerText || "").join(" ").trim();
    if (t) return t;
  }
  const tag = (el.tagName || "").toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    const type = (el.type || "").toLowerCase();
    if (type === "submit" || type === "button" || type === "reset") return (el.value || "").trim();
    return (g("placeholder") || g("title") || "").trim();
  }
  if (tag === "IMG") return g("alt").trim();
  return (el.innerText || el.textContent || "").trim();
};
const __role = (el) => {
  const r = (el.getAttribute && el.getAttribute("role")) || "";
  if (r.trim()) return r.trim().toLowerCase();
  const tag = (el.tagName || "").toLowerCase();
  const type = el.getAttribute ? (el.getAttribute("type") || "") : "";
  if (tag === "button") return "button";
  if (tag === "a" && el.hasAttribute("href")) return "link";
  if (tag === "select") return "combobox";
  if (tag === "textarea") return "textbox";
  if (tag === "input") {
    if (type === "checkbox" || type === "radio") return type;
    if (type === "submit" || type === "button" || type === "reset") return "button";
    return "textbox";
  }
  if (/^h[1-6]$/.test(tag)) return "heading";
  if (tag === "img") return "img";
  if (tag === "ul" || tag === "ol") return "list";
  if (tag === "li") return "listitem";
  if (tag === "table") return "table";
  if (tag === "tr") return "row";
  if (tag === "td" || tag === "th") return "cell";
  return "";
};
const __parseRole = (spec) => {
  let rest = spec.trim();
  let name = "";
  const br = rest.indexOf("[");
  if (br >= 0 && rest.endsWith("]")) {
    let inner = rest.slice(br + 1, -1).trim();
    rest = rest.slice(0, br).trim();
    const eq = inner.indexOf("=");
    name = (eq >= 0 ? inner.slice(eq + 1) : inner).trim();
    name = name.replace(/^["']|["']$/g, "");
  } else {
    const co = rest.indexOf(":");
    if (co >= 0) { name = rest.slice(co + 1).trim(); rest = rest.slice(0, co).trim(); }
  }
  return [rest.toLowerCase(), name];
};
const __textHit = (want, root, all) => {
  const w = want.toLowerCase();
  const hits = Array.from((root || document).querySelectorAll("*")).filter(
    (el) => __vis(el) && __mw(el.innerText || el.textContent).trim().toLowerCase().includes(w)
  );
  if (all) return hits;
  return hits.find((el) => !hits.some((o) => o !== el && el.contains(o))) || hits[0] || null;
};
const __roleHit = (spec, root, all) => {
  const parsed = __parseRole(spec);
  const role = parsed[0];
  const name = parsed[1];
  const hits = Array.from((root || document).querySelectorAll("*")).filter((el) => {
    if (!__vis(el) || __role(el) !== role) return false;
    return !name || __name(el).toLowerCase().includes(name.toLowerCase());
  });
  return all ? hits : (hits[0] || null);
};
const __xpath = (xp, root, all) => {
  const r = root || document;
  const doc = r.ownerDocument || r;
  try {
    const res = doc.evaluate(xp, r, null,
      all ? XPathResult.ORDERED_NODE_SNAPSHOT_TYPE : XPathResult.FIRST_ORDERED_NODE_TYPE, null);
    if (!all) return res.singleNodeValue || null;
    const out = [];
    for (let i = 0; i < res.snapshotLength; i++) out.push(res.snapshotItem(i));
    return out;
  } catch (e) { return all ? [] : null; }
};
const __chain = (s) => s.split(">>>").map((p) => p.trim()).filter(Boolean);
const __pick = (sel, root) => {
  let s = __mw(sel).trim();
  const r = root || document;
  if (!s) return null;
  if (s.includes(">>>")) {
    let cur = r;
    let el = null;
    for (const part of __chain(s)) {
      el = __pick(part, cur);
      if (!el) return null;
      cur = el.shadowRoot || el;
    }
    return el;
  }
  if (s.startsWith("css=")) s = s.slice(4).trim();
  if (s.startsWith("text=")) return __textHit(s.slice(5).trim(), r, false);
  if (s.startsWith("role=")) return __roleHit(s.slice(5), r, false);
  if (s.startsWith("xpath=")) return __xpath(s.slice(6).trim(), r, false);
  try { return r.querySelector(s); } catch (e) { throw new Error("选择器写法不对：" + s); }
};
const __pickAll = (sel, root) => {
  let s = __mw(sel).trim();
  const r = root || document;
  if (!s) return [];
  if (s.includes(">>>")) {
    let cur = [r];
    for (const part of __chain(s)) {
      const next = [];
      for (const p of cur) next.push(...__pickAll(part, p.shadowRoot || p));
      cur = next;
      if (!cur.length) return [];
    }
    return cur;
  }
  if (s.startsWith("css=")) s = s.slice(4).trim();
  if (s.startsWith("text=")) return __textHit(s.slice(5).trim(), r, true);
  if (s.startsWith("role=")) return __roleHit(s.slice(5), r, true);
  if (s.startsWith("xpath=")) return __xpath(s.slice(6).trim(), r, true);
  try { return Array.from(r.querySelectorAll(s)); } catch (e) { throw new Error("选择器写法不对：" + s); }
};
"##;

/// 抽取表格的页面脚本。占位符在 Rust 侧替换，省去 format! 的一层花括号转义。
const EXTRACT_JS: &str = r##"const rows = __pickAll(__ROW__);
const cols = __COLS__;
const out = rows.slice(0, __LIMIT__).map(r => cols.map(c => {
  const el = c.s ? __pick(c.s, r) : r;
  if (!el) return "";
  if (c.a === "html") return el.innerHTML;
  if (!c.a || c.a === "text") return (el.innerText || el.textContent || "").trim();
  return el.getAttribute(c.a) ?? "";
}));
return { headers: cols.map(c => c.n), rows: out };"##;

/// 页面内录制脚本：记录点击 / 输入 / 下拉 / Enter，停止时回读。
const RECORDER_JS: &str = r##"
(() => {
  if (window.__macrpaRecOn) return;
  window.__macrpaRecOn = true;
  window.__macrpaRec = window.__macrpaRec || [];
  const css = (el) => {
    if (!el || el.nodeType !== 1) return "";
    if (el.id) return "#" + CSS.escape(el.id);
    const parts = [];
    let cur = el;
    while (cur && cur.nodeType === 1 && parts.length < 6) {
      let s = cur.tagName.toLowerCase();
      const cls = typeof cur.className === "string"
        ? cur.className.trim().split(/\s+/).filter(Boolean).slice(0, 2) : [];
      if (cls.length) s += "." + cls.map((c) => CSS.escape(c)).join(".");
      const p = cur.parentElement;
      if (p) {
        const same = Array.from(p.children).filter((x) => x.tagName === cur.tagName);
        if (same.length > 1) s += ":nth-of-type(" + (same.indexOf(cur) + 1) + ")";
      }
      parts.unshift(s);
      cur = p;
    }
    return parts.join(" > ");
  };
  const push = (a) => { try { window.__macrpaRec.push(a); } catch (e) {} };
  addEventListener("click", (e) => {
    const t = (e.target && e.target.closest
      && e.target.closest("a,button,input,select,textarea,label,[role=button],[onclick]")) || e.target;
    if (!t || t.nodeType !== 1) return;
    if (t.tagName === "INPUT" && /checkbox|radio|file/.test(t.type || "")) return;
    push({ t: "click", s: css(t), text: (t.innerText || t.value || "").trim().slice(0, 40) });
  }, true);
  addEventListener("change", (e) => {
    const t = e.target;
    if (!t || t.nodeType !== 1) return;
    if (t.tagName === "SELECT") { push({ t: "select", s: css(t), text: t.value || "" }); return; }
    push({ t: "fill", s: css(t), text: (t.value || "").slice(0, 200) });
  }, true);
  addEventListener("keydown", (e) => {
    if (e.key !== "Enter" && e.key !== "Tab" && e.key !== "Escape") return;
    push({ t: "key", combo: e.key });
  }, true);
})();
"##;

// ---------------------------------------------------------------- 键位解析

#[derive(Debug)]
struct ParsedKey {
    key: String,
    code: String,
    vk: i64,
    text: String,
    modifiers: i64,
}

impl ParsedKey {
    fn parse(combo: &str) -> CoreResult<Self> {
        let raw = combo.trim();
        if raw.is_empty() {
            return Err(CoreError::Other("按键节点没有填写按键".into()));
        }
        let mut parts: Vec<&str> = raw.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
        let base = parts.pop().unwrap_or("").to_string();
        if base.is_empty() {
            return Err(CoreError::Other(format!("按键写法不对：{raw}")));
        }
        let mut modifiers = 0i64;
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "meta" | "cmd" | "command" | "⌘" => modifiers |= 4,
                "ctrl" | "control" => modifiers |= 2,
                "shift" => modifiers |= 8,
                "alt" | "option" | "opt" => modifiers |= 1,
                other => {
                    return Err(CoreError::Other(format!(
                        "不认识的修饰键「{other}」：可用 Meta / Control / Shift / Alt"
                    )))
                }
            }
        }

        let mut key = if base.chars().count() == 1 {
            let ch = base.chars().next().unwrap();
            let shifted = modifiers & 8 != 0 && ch.is_ascii_alphabetic();
            let ch = if shifted { ch.to_ascii_uppercase() } else { ch };
            ParsedKey::from_char(ch)
        } else {
            ParsedKey::named(&base)?
        };
        key.modifiers = modifiers;
        // 带 Ctrl/Meta 的按键不该往输入框里塞字符（否则 Ctrl+A 会变成"输入 a"）
        if modifiers & (2 | 4) != 0 {
            key.text.clear();
        }
        Ok(key)
    }

    fn named(base: &str) -> CoreResult<Self> {
        let lower = base.to_ascii_lowercase();
        let (key, code, vk, text): (&str, &str, i64, &str) = match lower.as_str() {
            "enter" | "return" => ("Enter", "Enter", 13, "\r"),
            "tab" => ("Tab", "Tab", 9, ""),
            "escape" | "esc" => ("Escape", "Escape", 27, ""),
            "backspace" => ("Backspace", "Backspace", 8, ""),
            "delete" | "del" => ("Delete", "Delete", 46, ""),
            "space" => (" ", "Space", 32, " "),
            "arrowup" | "up" => ("ArrowUp", "ArrowUp", 38, ""),
            "arrowdown" | "down" => ("ArrowDown", "ArrowDown", 40, ""),
            "arrowleft" | "left" => ("ArrowLeft", "ArrowLeft", 37, ""),
            "arrowright" | "right" => ("ArrowRight", "ArrowRight", 39, ""),
            "home" => ("Home", "Home", 36, ""),
            "end" => ("End", "End", 35, ""),
            "pageup" => ("PageUp", "PageUp", 33, ""),
            "pagedown" => ("PageDown", "PageDown", 34, ""),
            "insert" => ("Insert", "Insert", 45, ""),
            other => {
                if let Some(n) = other.strip_prefix('f').and_then(|n| n.parse::<i64>().ok()) {
                    if (1..=12).contains(&n) {
                        let name = format!("F{n}");
                        return Ok(ParsedKey {
                            key: name.clone(),
                            code: name,
                            vk: 111 + n,
                            text: String::new(),
                            modifiers: 0,
                        });
                    }
                }
                return Err(CoreError::Other(format!(
                    "不认识的按键「{base}」：可用 Enter / Tab / Escape / Backspace / Delete / \
                     方向键 / Home / End / PageUp / PageDown / F1-F12，或单个字符"
                )));
            }
        };
        Ok(ParsedKey {
            key: key.to_string(),
            code: code.to_string(),
            vk,
            text: text.to_string(),
            modifiers: 0,
        })
    }

    fn from_char(ch: char) -> Self {
        let lower = ch.to_ascii_lowercase();
        let (key, code, vk) = if ch.is_ascii_alphabetic() {
            (
                lower.to_string(),
                format!("Key{}", lower.to_ascii_uppercase()),
                lower.to_ascii_uppercase() as i64,
            )
        } else if ch.is_ascii_digit() {
            (ch.to_string(), format!("Digit{ch}"), ch as i64)
        } else if ch == ' ' {
            (" ".to_string(), "Space".to_string(), 32)
        } else {
            (ch.to_string(), String::new(), 0)
        };
        Self {
            key,
            code,
            vk,
            text: ch.to_string(),
            modifiers: 0,
        }
    }
}

/// 一条请求拦截规则。
#[derive(Debug, Clone)]
pub struct RouteRule {
    /// CDP 的 urlPattern（`*` 通配），如 `*\/api\/user*`
    pub pattern: String,
    /// `block` = 直接失败；`mock` = 返回假响应
    pub action: String,
    pub status: u16,
    pub body: String,
    pub content_type: String,
}

/// 断言结果。
#[derive(Debug, Clone)]
pub struct AssertResult {
    pub actual: String,
    pub ok: bool,
}

/// 简化 glob：`*` 任意串、`?` 单字符；不含通配符时按"包含"处理。
fn wildcard_match(pattern: &str, url: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() {
        return true;
    }
    if !p.contains('*') && !p.contains('?') {
        return url.contains(p);
    }
    fn go(p: &[u8], s: &[u8]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some(b'*') => (0..=s.len()).any(|i| go(&p[1..], &s[i..])),
            Some(b'?') => !s.is_empty() && go(&p[1..], &s[1..]),
            Some(c) => !s.is_empty() && s[0] == *c && go(&p[1..], &s[1..]),
        }
    }
    go(p.as_bytes(), url.as_bytes())
}

/// 两张 PNG 的像素差异。
#[derive(Debug)]
pub struct ImageDiff {
    pub width: u32,
    pub height: u32,
    pub changed: u64,
    /// 变化像素占比（百分数，0~100）
    pub ratio: f64,
}

/// 比对两张 PNG。尺寸不同直接报错（拉伸比对没有意义）。
pub fn compare_images(baseline: &str, current: &str) -> CoreResult<ImageDiff> {
    let a = image::open(baseline)
        .map_err(|e| CoreError::Other(format!("打不开基线截图 {baseline}：{e}")))?
        .to_rgba8();
    let b = image::open(current)
        .map_err(|e| CoreError::Other(format!("打不开当前截图 {current}：{e}")))?
        .to_rgba8();
    if a.dimensions() != b.dimensions() {
        return Err(CoreError::Other(format!(
            "两张截图尺寸不同（{}×{} vs {}×{}），请固定窗口大小后重跑",
            a.width(),
            a.height(),
            b.width(),
            b.height()
        )));
    }
    let (w, h) = a.dimensions();
    let total = w as u64 * h as u64;
    let mut changed = 0u64;
    for (pa, pb) in a.pixels().zip(b.pixels()) {
        let diff = pa
            .0
            .iter()
            .zip(pb.0.iter())
            .any(|(x, y)| x.abs_diff(*y) > 8);
        if diff {
            changed += 1;
        }
    }
    Ok(ImageDiff {
        width: w,
        height: h,
        changed,
        ratio: if total == 0 {
            0.0
        } else {
            changed as f64 * 100.0 / total as f64
        },
    })
}

/// 目录里现有的文件名（用于"点完之后多了哪个文件"的判断）。
pub fn snapshot_files(dir: &std::path::Path) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Some(name) = e.file_name().to_str() {
                out.insert(name.to_string());
            }
        }
    }
    out
}

/// 等一个新文件落盘，返回它的完整路径。
///
/// 判断"下完了"的土办法：文件存在，且扩展名不是 `.crdownload` / `.part` /
/// `.download`（Chrome 和 Safari 的临时后缀）。比订阅 `Browser.downloadProgress`
/// 事件稳——事件可能在我们开始等之前就发完了。
pub fn wait_new_file(
    dir: &std::path::Path,
    before: &std::collections::HashSet<String>,
    timeout_ms: u64,
) -> CoreResult<std::path::PathBuf> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1000));
    let mut last_partial: Option<String> = None;
    loop {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = match e.file_name().to_str() {
                    Some(n) => n.to_string(),
                    None => continue,
                };
                if before.contains(&name) || name.starts_with('.') {
                    continue;
                }
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".crdownload")
                    || lower.ends_with(".part")
                    || lower.ends_with(".download")
                {
                    last_partial = Some(name);
                    continue;
                }
                // 刚出现时可能还在写，等它大小稳定一帧再认
                let path = e.path();
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                std::thread::sleep(Duration::from_millis(120));
                let size2 = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                if size == size2 && size > 0 {
                    return Ok(path);
                }
            }
        }
        if Instant::now() > deadline {
            return Err(CoreError::Other(match last_partial {
                Some(p) => format!(
                    "等了 {timeout_ms} 毫秒下载还没完成（{} 仍在下载）",
                    p
                ),
                None => format!(
                    "等了 {timeout_ms} 毫秒，目录里没有出现新文件：{}",
                    dir.display()
                ),
            }));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

// ---------------------------------------------------------------- 采集用的小工具

/// 把字符串变成可以嵌进 JS 的字面量（引号、换行、反斜杠都交给 serde_json）。
pub(crate) fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("…（已截断）");
    out
}

/// 一列抽取规则。
struct ColSpec {
    name: String,
    selector: String,
    attr: String,
}

/// 解析 `标题: .title` / `链接: a @href` / `备注:` 这种多行配置。
fn parse_columns(text: &str) -> CoreResult<Vec<ColSpec>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // 全角冒号也认：中文输入法下很难记得切半角
        let (name, rest) = match line.find([':', '：']) {
            Some(i) => (line[..i].trim(), line[i + 1..].trim()),
            None => (line, ""),
        };
        if name.is_empty() {
            return Err(CoreError::Other(format!(
                "抽取规则的列名不能为空：{line}"
            )));
        }
        // `css @attr`：@ 后面是属性名
        let (selector, attr) = match rest.rsplit_once('@') {
            Some((s, a)) => (s.trim(), a.trim()),
            None => (rest, ""),
        };
        out.push(ColSpec {
            name: name.to_string(),
            selector: selector.to_string(),
            attr: attr.to_string(),
        });
    }
    if out.is_empty() {
        return Err(CoreError::Other(
            "抽取规则是空的：每行写一个「列名: css」，例如「标题: h2.title」".into(),
        ));
    }
    Ok(out)
}

/// 保存前的离线校验：列规则能不能解析（运行前就该报错，别等跑一遍）。
pub fn check_columns(text: &str) -> CoreResult<usize> {
    Ok(parse_columns(text)?.len())
}

/// Cookie 的域名匹配。
///
/// Cookie 里的域名带前导点（`.example.com`）表示"含子域"，也有的不带。
/// 用户填 `example.com` 时应当同时命中 `example.com`、`.example.com`
/// 和 `www.example.com` —— 他心里想的是"这个网站的 Cookie"。
fn domain_matches(cookie_domain: &str, want: &str) -> bool {
    let cd = cookie_domain.trim().trim_start_matches('.').to_ascii_lowercase();
    cd == want || cd.ends_with(&format!(".{want}"))
}

/// 把变量里的一个 Cookie 对象转成 `Network.setCookies` 认的形状。
///
/// 导出的 JSON 里常有 `size` / `session` / `priority` / `sourcePort` 这类
/// 只读字段，CDP 见到不认识的键会整条拒绝，所以这里逐字段白名单搬运。
fn cookie_to_cdp(v: &Value) -> Option<Json> {
    let m = match v {
        Value::Map(m) => m,
        _ => return None,
    };
    let s = |k: &str| -> Option<String> {
        m.get(k).and_then(|v| v.as_str().map(|s| s.to_string()))
    };
    let name = s("name")?;
    let domain = s("domain")?;
    if name.is_empty() || domain.is_empty() {
        return None;
    }
    let mut out = json!({
        "name": name,
        "value": s("value").unwrap_or_default(),
        "domain": domain,
        "path": s("path").unwrap_or_else(|| "/".to_string()),
    });
    // expires 用秒（浮点）。0 / 负数 / 缺失都表示会话 Cookie，不带这个字段
    if let Some(e) = m.get("expires").and_then(|v| match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }) {
        if e > 0.0 {
            out["expires"] = json!(e);
        }
    }
    for (key, field) in [
        ("httpOnly", "httpOnly"),
        ("secure", "secure"),
    ] {
        if let Some(b) = m.get(key).and_then(|v| v.as_bool()) {
            out[field] = json!(b);
        }
    }
    // sameSite 在 CDP 里只认 Strict / Lax / None 三个值
    if let Some(ss) = s("sameSite") {
        let norm = ss.trim().to_ascii_lowercase();
        let v = match norm.as_str() {
            "strict" => "Strict",
            "lax" => "Lax",
            "none" | "no_restriction" => "None",
            _ => "",
        };
        if !v.is_empty() {
            out["sameSite"] = json!(v);
        }
    }
    Some(out)
}

/// 递归摊平 frame 树。
fn collect_frames(node: &Json, out: &mut Vec<(String, String)>) {
    let frame = match node.get("frame") {
        Some(f) => f,
        None => return,
    };
    let id = frame
        .get("id")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let url = frame
        .get("url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if !id.is_empty() {
        out.push((id, url));
    }
    if let Some(children) = node.get("childFrames").and_then(|c| c.as_array()) {
        for child in children {
            collect_frames(child, out);
        }
    }
}

/// `/json/list` 里的一个页面标签。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageTarget {
    pub id: String,
    pub title: String,
    pub url: String,
    /// 这个标签的 WebSocket 调试地址
    pub ws: String,
}

/// 挑哪个标签页。
///
/// 关于顺序（实测 Chrome 141）：`/json/list` 是**按创建时间倒序**返回的——
/// 最近打开/新建的标签排在最前面，最早的在最后。这与标签栏的左右顺序无关，
/// 所以这里叫 [`TabPick::First`] / [`TabPick::Last`] 而不是"第一个/最后一个标签"，
/// 界面上写的是"最近打开的 / 最早打开的"。
///
/// 要精确指定，用标题或网址里的一段文字，别依赖顺序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabPick {
    /// 调试列表的第一个 = 最近创建的
    First,
    /// 调试列表的最后一个 = 最早创建的
    Last,
    /// 从 0 开始的下标（解析时已把用户输入的 1 减掉）
    Index(usize),
    TitleContains(String),
    UrlContains(String),
    /// 新建一个标签页，可选带初始网址
    New(Option<String>),
}

impl TabPick {
    /// `by` 来自节点字段；`value` 的用途随 `by` 变化。
    pub fn parse(by: &str, value: &str) -> CoreResult<Self> {
        let v = value.trim();
        match by.trim().to_ascii_lowercase().as_str() {
            // 留空按 first：刚弹出的标签排在列表最前面，这是最常见的意图
            "" | "first" => Ok(TabPick::First),
            "last" => Ok(TabPick::Last),
            "index" => {
                let n: usize = v.parse().map_err(|_| {
                    CoreError::Other(format!("标签页序号要填数字（从 1 开始）：{v}"))
                })?;
                if n == 0 {
                    return Err(CoreError::Other("标签页序号从 1 开始，没有第 0 个".into()));
                }
                Ok(TabPick::Index(n - 1))
            }
            "title" => {
                if v.is_empty() {
                    return Err(CoreError::Other(
                        "按标题找标签页时，「标题里的一段文字」不能为空".into(),
                    ));
                }
                Ok(TabPick::TitleContains(v.to_string()))
            }
            "url" => {
                if v.is_empty() {
                    return Err(CoreError::Other(
                        "按网址找标签页时，「网址里的一段文字」不能为空".into(),
                    ));
                }
                Ok(TabPick::UrlContains(v.to_string()))
            }
            "new" => Ok(TabPick::New((!v.is_empty()).then(|| v.to_string()))),
            other => Err(CoreError::Other(format!(
                "不认识的标签页定位方式：{other}（可用 first / last / index / title / url / new）"
            ))),
        }
    }

    /// 日志里怎么描述这次定位。
    pub fn label(&self) -> String {
        match self {
            TabPick::First => "最近打开的标签页".into(),
            TabPick::Last => "最早打开的标签页".into(),
            TabPick::Index(i) => format!("调试列表里第 {} 个标签页", i + 1),
            TabPick::TitleContains(s) => format!("标题含「{s}」的标签页"),
            TabPick::UrlContains(s) => format!("网址含「{s}」的标签页"),
            TabPick::New(Some(u)) => format!("新建的标签页（{u}）"),
            TabPick::New(None) => "新建的标签页".into(),
        }
    }

    /// 在候选里挑一个。挑不到就报错，并把**现有标签列出来**——
    /// 让用户当场看清"该填什么"，而不是改完再跑一遍才发现。
    fn one(&self, pages: &[PageTarget], port: u16) -> CoreResult<PageTarget> {
        if pages.is_empty() {
            return Err(CoreError::Other(format!(
                "端口 {port} 上没有任何页面标签。先用「打开浏览器」节点打开一个网址"
            )));
        }
        let hit = match self {
            // 新建走 `open_tab`，不在这里挑
            TabPick::New(_) => {
                return Err(CoreError::Other("新建标签页不该走「挑一个」这条路".into()))
            }
            TabPick::First => pages.first(),
            TabPick::Last => pages.last(),
            TabPick::Index(i) => pages.get(*i),
            TabPick::TitleContains(s) => {
                let needle = s.to_lowercase();
                pages.iter().find(|p| p.title.to_lowercase().contains(&needle))
            }
            TabPick::UrlContains(s) => {
                let needle = s.to_lowercase();
                pages.iter().find(|p| p.url.to_lowercase().contains(&needle))
            }
        };
        match hit {
            Some(t) => Ok(t.clone()),
            None => Err(CoreError::Other(format!(
                "没有找到{}。当前 {} 个标签：{}",
                self.label(),
                pages.len(),
                describe_pages(pages)
            ))),
        }
    }
}

/// 错误信息里的候选列表：最多 5 条，网址截断到 80 字符（长 URL 会淹掉标题）。
fn describe_pages(pages: &[PageTarget]) -> String {
    let mut out = Vec::new();
    for (i, p) in pages.iter().take(5).enumerate() {
        let title = if p.title.trim().is_empty() {
            "（无标题）"
        } else {
            p.title.trim()
        };
        let url: String = p.url.chars().take(80).collect();
        out.push(format!("[{}] {title} — {url}", i + 1));
    }
    if pages.len() > 5 {
        out.push(format!("…还有 {} 个", pages.len() - 5));
    }
    out.join("；")
}

/// 列出 `port` 上所有可调试的页面标签。
///
/// 过滤掉没有 `webSocketDebuggerUrl` 的条目和 DevTools 窗口：
/// 它们连上了也执行不了页面脚本，出现在候选里只会误导用户。
pub fn list_pages(port: u16) -> CoreResult<Vec<PageTarget>> {
    let base = format!("http://127.0.0.1:{port}");
    let body = crate::http::request("GET", &format!("{base}/json/list"), None, &[], 5)
        .map_err(|e| {
            CoreError::Other(format!(
                "读不到端口 {port} 的标签页列表：{e}。浏览器还在运行吗？\
                 （用「打开浏览器」节点先连上它）"
            ))
        })?
        .body;

    let list: Json = serde_json::from_str(&body).map_err(|e| {
        CoreError::Other(format!(
            "端口 {port} 返回的不是浏览器调试列表：{e}（前 120 字：{}）",
            body.chars().take(120).collect::<String>()
        ))
    })?;
    let arr = list
        .as_array()
        .ok_or_else(|| CoreError::Other(format!("端口 {port} 的 /json/list 不是数组")))?;
    Ok(parse_pages(arr))
}

fn parse_pages(list: &[Json]) -> Vec<PageTarget> {
    list.iter()
        .filter_map(|t| {
            if t.get("type").and_then(|x| x.as_str()) != Some("page") {
                return None;
            }
            let ws = t.get("webSocketDebuggerUrl").and_then(|x| x.as_str())?;
            if ws.is_empty() {
                return None;
            }
            let url = t.get("url").and_then(|x| x.as_str()).unwrap_or("");
            // DevTools 窗口本身也是 page，但它没有可执行脚本的文档
            if url.starts_with("devtools://") {
                return None;
            }
            Some(PageTarget {
                id: t.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                title: t
                    .get("title")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                url: url.to_string(),
                ws: ws.to_string(),
            })
        })
        .collect()
}

/// 新建一个空白标签页，返回它。
///
/// Chrome 111+ 只认 `PUT /json/new`；更老的版本认 `GET`，所以 PUT 优先、GET 兜底。
/// **不带 url 参数**：新版 Chrome 会静默忽略它，见 [`BrowserSession::open_tab`]。
fn new_tab(port: u16) -> CoreResult<PageTarget> {
    let url = format!("http://127.0.0.1:{port}/json/new");

    let mut last_err = String::new();
    for method in ["PUT", "GET"] {
        match crate::http::request(method, &url, None, &[], 5) {
            Ok(r) => {
                if let Ok(v) = serde_json::from_str::<Json>(&r.body) {
                    if let Some(t) = parse_pages(&[v]).into_iter().next() {
                        return Ok(t);
                    }
                }
                last_err = format!(
                    "新建标签页的响应里没有调试地址：{}",
                    r.body.chars().take(120).collect::<String>()
                );
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(CoreError::Other(format!(
        "在端口 {port} 上新建标签页失败：{last_err}"
    )))
}


/// 引擎持有的浏览器子进程。
///
/// Drop 里负责收尾：非 keep_open 时杀掉进程。放在独立类型里而不是给 Engine
/// 实现 Drop——Engine 的其他字段清理不需要碰进程，放一起容易漏。
pub struct BrowserChild {
    child: Child,
    keep_open: bool,
}

impl BrowserChild {
    pub fn new(child: Child, keep_open: bool) -> Self {
        Self { child, keep_open }
    }
}

impl Drop for BrowserChild {
    fn drop(&mut self) {
        if self.keep_open {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_listening_rejects_free_port() {
        // 端口 1 一般没人监听；就算有，这个断言也只会在极特殊环境下误报
        assert!(!port_listening(1));
    }

    #[test]
    fn browser_binary_by_alias() {
        // 本机装了 Chrome（macOS 构建环境），按别名应能找到
        let path = find_browser_binary(Some("chrome")).unwrap();
        assert!(path.contains("Google Chrome"), "{path}");
    }

    #[test]
    fn browser_binary_unknown_name_gives_clear_error() {
        let err = find_browser_binary(Some("不存在的浏览器")).unwrap_err();
        assert!(err.to_string().contains("不存在的浏览器"), "{err}");
    }

    #[test]
    fn expand_home_uses_home_env() {
        std::env::set_var("HOME", "/Users/test");
        assert_eq!(expand_home("~/p"), "/Users/test/p");
        assert_eq!(expand_home("/abs/p"), "/abs/p");
    }

    // ------------------------------------------------------------ 多标签页

    fn pages() -> Vec<PageTarget> {
        vec![
            PageTarget {
                id: "a".into(),
                title: "工作台 - 内部系统".into(),
                url: "https://ops.example.com/dashboard".into(),
                ws: "ws://127.0.0.1:9222/devtools/page/a".into(),
            },
            PageTarget {
                id: "b".into(),
                title: "订单 #1024".into(),
                url: "https://shop.example.com/order/1024".into(),
                ws: "ws://127.0.0.1:9222/devtools/page/b".into(),
            },
            PageTarget {
                id: "c".into(),
                title: "新标签页".into(),
                url: "about:blank".into(),
                ws: "ws://127.0.0.1:9222/devtools/page/c".into(),
            },
        ]
    }

    #[test]
    fn tab_pick_parses_every_strategy() {
        // 留空与 first 等价：最近打开的那个
        assert_eq!(TabPick::parse("", "").unwrap(), TabPick::First);
        assert_eq!(TabPick::parse("first", "忽略").unwrap(), TabPick::First);
        assert_eq!(TabPick::parse("last", "").unwrap(), TabPick::Last);
        // 用户填 1 = 调试列表第 1 个
        assert_eq!(TabPick::parse("index", "3").unwrap(), TabPick::Index(2));
        assert_eq!(
            TabPick::parse("title", " 订单 ").unwrap(),
            TabPick::TitleContains("订单".into())
        );
        assert_eq!(
            TabPick::parse("URL", "shop.example").unwrap(),
            TabPick::UrlContains("shop.example".into())
        );
        // 大小写混写也认（用户在字段里手打）
        assert_eq!(TabPick::parse("First", "").unwrap(), TabPick::First);
        // 新建：value 是可选的初始网址
        assert_eq!(TabPick::parse("new", "  ").unwrap(), TabPick::New(None));
        assert_eq!(
            TabPick::parse("new", " https://a.test ").unwrap(),
            TabPick::New(Some("https://a.test".into()))
        );
    }

    #[test]
    fn tab_pick_rejects_bad_input_with_actionable_message() {
        let e = TabPick::parse("index", "0").unwrap_err().to_string();
        assert!(e.contains("从 1 开始"), "{e}");
        let e = TabPick::parse("index", "第二个").unwrap_err().to_string();
        assert!(e.contains("要填数字"), "{e}");
        let e = TabPick::parse("title", "   ").unwrap_err().to_string();
        assert!(e.contains("不能为空"), "{e}");
        let e = TabPick::parse("颜色", "x").unwrap_err().to_string();
        assert!(e.contains("first / last / index / title / url"), "{e}");
    }

    #[test]
    fn tab_pick_selects_by_title_url_and_position() {
        let pages = pages();

        assert_eq!(TabPick::First.one(&pages, 9222).unwrap().id, "a");
        assert_eq!(TabPick::Last.one(&pages, 9222).unwrap().id, "c");
        assert_eq!(TabPick::Index(1).one(&pages, 9222).unwrap().id, "b");

        // 标题匹配不分大小写；中文照常
        let p = TabPick::TitleContains("订单".into()).one(&pages, 9222).unwrap();
        assert_eq!(p.id, "b");
        let p = TabPick::UrlContains("OPS.EXAMPLE".into())
            .one(&pages, 9222)
            .unwrap();
        assert_eq!(p.id, "a");
    }

    #[test]
    fn tab_pick_miss_lists_available_tabs() {
        let err = TabPick::TitleContains("不存在的标题".into())
            .one(&pages(), 9222)
            .unwrap_err()
            .to_string();
        // 报错要能直接告诉用户"现在有哪些标签"，否则只能瞎试
        assert!(err.contains("当前 3 个标签"), "{err}");
        assert!(err.contains("订单 #1024"), "{err}");
        assert!(err.contains("shop.example.com/order/1024"), "{err}");

        // 序号越界同样列出候选（这里不是"没找到"而是"没有第 9 个"）
        let err = TabPick::Index(8).one(&pages(), 9222).unwrap_err().to_string();
        assert!(err.contains("第 9 个标签页"), "{err}");
    }

    #[test]
    fn tab_pick_on_empty_browser_explains_next_step() {
        let err = TabPick::First.one(&[], 9222).unwrap_err().to_string();
        assert!(err.contains("没有任何页面标签"), "{err}");
        assert!(err.contains("打开浏览器"), "{err}");
    }

    #[test]
    fn parse_pages_filters_devtools_and_entries_without_ws() {
        let list: Vec<Json> = serde_json::from_str(
            r#"[
              {"type":"page","id":"1","title":"A","url":"https://a.test","webSocketDebuggerUrl":"ws://x/1"},
              {"type":"page","id":"2","title":"DevTools","url":"devtools://devtools/bundled/inspector.html","webSocketDebuggerUrl":"ws://x/2"},
              {"type":"page","id":"3","title":"无调试地址","url":"https://b.test"},
              {"type":"service_worker","id":"4","title":"SW","url":"https://a.test/sw.js","webSocketDebuggerUrl":"ws://x/4"},
              {"type":"page","id":"5","title":"B","url":"https://b.test","webSocketDebuggerUrl":"ws://x/5"}
            ]"#,
        )
        .unwrap();
        let out = parse_pages(&list);
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0].id, "1");
        assert_eq!(out[1].id, "5");
    }

    #[test]
    fn describe_pages_caps_at_five_and_marks_untitled() {
        let mut many: Vec<PageTarget> = (0..7)
            .map(|i| PageTarget {
                id: i.to_string(),
                title: String::new(),
                url: format!("https://example.com/{i}"),
                ws: String::new(),
            })
            .collect();
        many[0].title = "有标题".into();
        let text = describe_pages(&many);
        assert!(text.contains("（无标题）"), "{text}");
        assert!(text.contains("…还有 2 个"), "{text}");
        // 只列 5 条 + 一句"还有"
        assert_eq!(text.matches('；').count(), 5, "{text}");
    }

    // ------------------------------------------------------------ 选择器语法

    #[test]
    fn selector_helpers_are_always_injected() {
        // 每个 DOM 操作都要能用扩展语法，所以前导脚本必须一起带上
        for js in [
            page_js("return 1;"),
            page_js("const el = __pick('#a');"),
        ] {
            assert!(js.contains("const __pick ="), "缺 __pick：{js}");
            assert!(js.contains("const __pickAll ="), "缺 __pickAll：{js}");
            assert!(js.contains("text="), "缺 text= 分支");
            assert!(js.contains("role="), "缺 role= 分支");
            assert!(js.contains("xpath="), "缺 xpath= 分支");
            // 穿透 shadow DOM
            assert!(js.contains("shadowRoot"), "缺 >>> 分支");
        }
    }

    #[test]
    fn extract_js_uses_shared_picker() {
        // 列选择器也要吃 text= / role= 这些语法，不能退回 querySelector
        assert!(EXTRACT_JS.contains("__pick(c.s, r)"), "{EXTRACT_JS}");
        assert!(EXTRACT_JS.contains("__pickAll(__ROW__)"), "{EXTRACT_JS}");
    }

    // ------------------------------------------------------------ 键位

    #[test]
    fn key_parse_handles_named_keys_and_modifiers() {
        let k = ParsedKey::parse("Enter").unwrap();
        assert_eq!(k.key, "Enter");
        assert_eq!(k.vk, 13);
        assert_eq!(k.text, "\r");

        let k = ParsedKey::parse(" Meta + Shift + a ").unwrap();
        assert_eq!(k.key, "a");
        assert_eq!(k.code, "KeyA");
        assert_eq!(k.modifiers, 4 | 8);
        // 带修饰键不能再往输入框塞字符，否则 Ctrl+A 变成"输入 a"
        assert!(k.text.is_empty());

        let k = ParsedKey::parse("Control+Enter").unwrap();
        assert_eq!(k.vk, 13);
        assert_eq!(k.modifiers, 2);
        assert!(k.text.is_empty());

        let k = ParsedKey::parse("F5").unwrap();
        assert_eq!(k.key, "F5");
        assert_eq!(k.vk, 116);
    }

    #[test]
    fn key_parse_rejects_bad_input_with_hint() {
        let e = ParsedKey::parse("").unwrap_err().to_string();
        assert!(e.contains("没有填写按键"), "{e}");
        let e = ParsedKey::parse("Hyper+X").unwrap_err().to_string();
        assert!(e.contains("修饰键"), "{e}");
        let e = ParsedKey::parse("Launch").unwrap_err().to_string();
        assert!(e.contains("Enter / Tab"), "{e}");
        let e = ParsedKey::parse("F13").unwrap_err().to_string();
        assert!(e.contains("Enter / Tab"), "{e}");
    }

    // ------------------------------------------------------------ 请求拦截

    #[test]
    fn wildcard_match_supports_globs_and_substrings() {
        assert!(wildcard_match("*/api/user*", "https://a.test/api/user?id=1"));
        assert!(!wildcard_match("*/api/user*", "https://a.test/api/order"));
        assert!(wildcard_match("", "任意"));
        // 不含通配符 → 按包含匹配（用户少打两个 * 也能用）
        assert!(wildcard_match("api/user", "https://a.test/api/user?id=1"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("a?c", "ac"));
    }

    // ------------------------------------------------------------ 视觉回归

    fn write_png(path: &std::path::Path, color: [u8; 4]) {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba(color));
        img.save(path).unwrap();
    }

    #[test]
    fn compare_images_counts_changed_pixels() {
        let dir = std::env::temp_dir().join(format!("macrpa-diff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        write_png(&a, [255, 255, 255, 255]);
        write_png(&b, [255, 255, 255, 255]);
        let same = compare_images(a.to_string_lossy().as_ref(), b.to_string_lossy().as_ref())
            .unwrap();
        assert_eq!(same.changed, 0);
        assert_eq!(same.ratio, 0.0);
        assert_eq!((same.width, same.height), (4, 4));

        // 只有一部分像素不同：比例按总像素算
        let mut img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 0, 255]));
        let c = dir.join("c.png");
        img.save(&c).unwrap();
        let diff = compare_images(a.to_string_lossy().as_ref(), c.to_string_lossy().as_ref())
            .unwrap();
        assert_eq!(diff.changed, 2);
        assert!((diff.ratio - 12.5).abs() < 1e-6, "{}", diff.ratio);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compare_images_rejects_size_mismatch() {
        let dir = std::env::temp_dir().join(format!("macrpa-diff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        let b = dir.join("b.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]))
            .save(&a)
            .unwrap();
        image::RgbaImage::from_pixel(5, 4, image::Rgba([0, 0, 0, 255]))
            .save(&b)
            .unwrap();
        let err = compare_images(a.to_string_lossy().as_ref(), b.to_string_lossy().as_ref())
            .unwrap_err()
            .to_string();
        assert!(err.contains("尺寸不同"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn viewport_accepts_common_separators() {
        assert_eq!(parse_viewport("1280x800"), Some((1280, 800)));
        assert_eq!(parse_viewport("1280,800"), Some((1280, 800)));
        assert_eq!(parse_viewport(" 1280 × 800 "), Some((1280, 800)));
        assert_eq!(parse_viewport("100x100"), None);
        assert_eq!(parse_viewport("abc"), None);
    }

    // ------------------------------------------------------------ 录制脚本

    #[test]
    fn recorder_script_marks_itself_to_avoid_double_binding() {
        assert!(RECORDER_JS.contains("__macrpaRecOn"), "{RECORDER_JS}");
        // 四类动作都要录，否则生成的流程缺步
        for t in ["push({ t: \"click\"", "push({ t: \"fill\"", "push({ t: \"select\"", "push({ t: \"key\""]
        {
            assert!(RECORDER_JS.contains(t), "缺 {t}");
        }
    }
}
