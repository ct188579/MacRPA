//! 免费聚合 API 节点。
//!
//! 一个节点覆盖 10 个免费接口（来源 free-api 文档，**2026-10-24 逐条实测**）：
//! 开发工具 / 信息查询 / 娱乐素材 / 爬虫。统一 GET 请求，JSON 响应进变量，
//! 图片响应（二维码 / Picsum）必须落盘。
//!
//! 全部接口**免鉴权**：需要 cn.apihz.cn 接口盒子 id/key 的 6 个
//! （短网址 / 天气 / 手机号归属地 / 双色球 / 百度财经 / 随机视频）
//! 已按要求移除——演示 key 无效，留着只会让用户跑一次失败一次。
//!
//! 唯一需要凭证的是 ALAPI 的「短视频聚合解析」（会员接口，token 从节点字段读，
//! 留空回落环境变量 `ALAPI_TOKEN`）。翻译不再走 ALAPI——换成百度翻译
//! （见 [`crate::baidu`]），凭证是 APPID + 密钥，放设置里而不是流程文件里。
//!
//! **2026-10-24 复测**（`spike freeapi`）：14 个接口里 6 个已失效，处理如下——
//! - `test.harumoe.cn`（图片转 base64、PING）整站不通 → base64 改为**本地节点**
//!   [`crate::flow::NodeKind::ImgBase64`]（顺带不再把用户图片传给第三方），
//!   PING 换到 xxapi 的 `/api/ping`
//! - `www.jshaman.com:4430`（JS 混淆）端口不通，且没有可信的免费替代 → 移除
//! - `api.lolimi.cn`（火车票）整站不通，12306 官方接口要 cookie + 反爬 → 移除
//! - `api.52vmy.cn`（大学信息、随机图片）整站 522 → 大学信息无替代，移除；
//!   随机图片换成 xxapi 的必应每日壁纸（同时解决与 Picsum 重名）
//!
//! 这类聚合接口的生命周期以月计，**怀疑失效就跑 `spike freeapi` 复测**，
//! 别靠猜。
//!
//! 文档勘误（实测）：
//! - 二维码生成：`frame`、`e`、`size` 实际均为必填（官方参数表只写了 text/size）
//! - ICP 备案查询（api-bz/temp.php）：该地址实测是「扒站爬虫」接口，ICP 专用地址已 404，接口不可用，未收录
//! - 火车票查询：参数表缺 `departure` / `arrival` / `date`，按请求示例补全（该接口已失效，仅留档）

use serde_json::Value as Json;

use crate::error::{CoreError, CoreResult};
use crate::http;

/// 单个免费 API 的静态定义。
pub struct FreeApiDef {
    /// 节点里 `api` 字段填的短标识（也是流程文件里存的值）
    pub key: &'static str,
    /// 界面上显示的中文名
    pub label: &'static str,
    /// 请求地址。`{name}` 是路径参数（从 params 取值后从 query 里剔除）
    pub url: &'static str,
    /// 请求方法：`GET` 走 query，`POST` 走 JSON body
    pub method: &'static str,
    /// 响应是否为二进制（图片），必须配 save_to 落盘
    pub binary: bool,
    /// 是否需要 token（ALAPI 系）。token 从节点字段或环境变量 ALAPI_TOKEN 取
    pub token: bool,
    /// 必填参数名（POST 时校验；GET 的路径参数本身会校验）
    pub required: &'static [&'static str],
    /// 默认参数（用户 params 里同名项会覆盖）
    pub defaults: &'static [(&'static str, &'static str)],
    /// 参数说明，展示在节点 hint / AI 目录里
    pub params_hint: &'static str,
    /// 该接口用 4xx/5xx 表示**业务正常**，只按状态码判断会误报失败。
    ///
    /// 实例：敏感词检测（api-mgc）在"没有敏感词"时回 **HTTP 500**，
    /// body 却是正常的 `{"code":200,"desc":"暂无敏感词"}`。这是接口实现问题，
    /// 但它确实还能用——只能按 body 判断。
    pub odd_status: bool,
    /// 业务码严格校验（ALAPI：code 不是 200 就算失败）
    pub strict_code: bool,
    /// 从响应 JSON 里按点分路径取结果存进 `into`；None = 存整个 body
    pub result_path: Option<&'static str>,
    /// 额外提取一个字段（如视频直链）存进 `url_into`
    pub extra_path: Option<&'static str>,
}

macro_rules! api {
    ($key:literal, $label:literal, $url:literal, $binary:literal, $defaults:expr, $hint:literal) => {
        api!($key, $label, $url, $binary, $defaults, $hint, false)
    };
    ($key:literal, $label:literal, $url:literal, $binary:literal, $defaults:expr, $hint:literal, $odd:literal) => {
        FreeApiDef {
            key: $key,
            label: $label,
            url: $url,
            method: "GET",
            binary: $binary,
            token: false,
            required: &[],
            defaults: $defaults,
            params_hint: $hint,
            odd_status: $odd,
            strict_code: false,
            result_path: None,
            extra_path: None,
        }
    };
}

/// ALAPI 系接口（POST JSON + token）。
macro_rules! alapi {
    ($key:literal, $label:literal, $url:literal, $defaults:expr, $required:expr, $hint:literal,
     $result:expr, $extra:expr) => {
        FreeApiDef {
            key: $key,
            label: $label,
            url: $url,
            method: "POST",
            binary: false,
            token: true,
            required: $required,
            defaults: $defaults,
            params_hint: $hint,
            odd_status: false,
            strict_code: true,
            result_path: $result,
            extra_path: $extra,
        }
    };
}

static NO_DEFAULTS: &[(&str, &str)] = &[];

/// 全部 11 个接口（10 个免鉴权 GET + 1 个 ALAPI token 接口）。
/// 顺序即前端下拉顺序。
pub static APIS: &[FreeApiDef] = &[
    api!("hash", "字符串加密", "https://v2.xxapi.cn/api/hash", false,
        &[("type", "md5")], "type(加密算法 md5/md4/sha1/sha256/sha512)、text(要加密的字符串)"),
    api!("captcha", "中文数字运算验证码", "https://v2.xxapi.cn/api/chineseCaptcha", false,
        NO_DEFAULTS, "无必填参数；返回 data.id 与 data.url(base64 图片)"),
    api!("qrcode", "二维码生成", "https://api.kuleu.com/api/qrcode", true,
        &[("frame", "1"), ("e", "L"), ("size", "300")],
        "text(二维码内容)；size(像素，实测必填)、e(容错 L/M/Q/H，实测必填)、frame 实测必填——默认已带全"),
    api!("password", "随机密码", "https://api.kuleu.com/api/suijimima", false,
        &[("ss_sz", "1")],
        "ss_sz(数字 1/0)、ss_xx(小写)、ss_dx(大写)、ss_fh(符号)、ss_cd(长度)、ss_sl(数量)、pc_fh(排除字符)"),
    api!("mock", "测试数据(Mock)", "https://jsonplaceholder.typicode.com/{resource}", false,
        &[("resource", "users")],
        "resource(users/posts/comments/photos/todos/albums)，路径参数"),
    api!("picsum", "随机图片", "https://picsum.photos/{width}/{height}", true,
        NO_DEFAULTS, "width/height(路径参数，像素)；grayscale(灰度)、blur(模糊 1-10)、random(防缓存随机数)；图片落盘需配 save_to"),
    api!("ping", "网站连通检测", "https://v2.xxapi.cn/api/ping", false,
        NO_DEFAULTS, "url(要检测的网址，如 https://www.baidu.com)；返回 ip / server / 耗时"),
    api!("mgc", "敏感词检测", "https://v.api.aa1.cn/api/api-mgc/index.php", false,
        NO_DEFAULTS, "msg(要检测的语句)；返回 num=1 表示存在敏感词，ci 为命中词", true),
    api!("bing", "必应每日壁纸", "https://v2.xxapi.cn/api/bing", false,
        NO_DEFAULTS, "无需参数；返回 data 为图片地址（下载图片用 HTTP 节点 + save_to）"),
    api!("bazhan", "扒站爬虫", "https://v.api.aa1.cn/api/api-bz/temp.php", false,
        NO_DEFAULTS, "url(要扒取的网站)；返回 downloadurl 打包下载地址。请遵守目标站 robots 协议与相关法规"),
    alapi!("video_parse", "短视频聚合解析（需会员）", "https://v3.alapi.cn/api/video/url",
        NO_DEFAULTS, &["url"],
        "url(短视频分享链接)；返回 data.title / data.video_url / data.cover_url / data.type(1 视频 2 图集) / data.pics。ALAPI 会员接口，入门会员 1000 次/天；Token 在 alapi.cn 控制台获取",
        None, Some("data.video_url")),
];

pub fn api_def(key: &str) -> Option<&'static FreeApiDef> {
    APIS.iter().find(|d| d.key == key)
}

/// 百分号编码（RFC 3986 保留字符 + 空格）。字符集故意收窄，
/// 中文按 UTF-8 字节逐个转义，`&`/`=`/`+` 等必须转义否则破坏 query 结构。
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 解析用户填的 `name=value` 行：跳过空行，同名取最后一条。
pub fn parse_params(params: &[String]) -> CoreResult<Vec<(String, String)>> {
    let mut map: Vec<(String, String)> = Vec::new();
    for line in params {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(CoreError::Other(format!(
                "参数行格式应为 name=value：「{line}」"
            )));
        };
        let k = k.trim().to_string();
        let v = v.trim().to_string();
        if let Some(slot) = map.iter_mut().find(|(ek, _)| *ek == k) {
            slot.1 = v;
        } else {
            map.push((k, v));
        }
    }
    Ok(map)
}

/// 组装最终请求 URL。
///
/// - `{name}` 路径参数：从 params 里取值替换，**不**进 query
/// - 其余 params：`name=value` 逐条 urlencode 后拼 query
/// - defaults 先填底，用户 params 同名覆盖
pub fn build_url(def: &FreeApiDef, params: &[String]) -> CoreResult<String> {
    let mut map = parse_params(params)?;

    let mut url = def.url.to_string();
    // 路径参数替换：消费掉的参数名记下来，defaults 填底时跳过（不重复进 query）
    let mut consumed: Vec<String> = Vec::new();
    while let Some(start) = url.find('{') {
        let Some(end) = url[start..].find('}') else {
            return Err(CoreError::Other(format!("URL 模板异常：{url}")));
        };
        let name = &url[start + 1..start + end];
        let val = map
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .or_else(|| {
                def.defaults
                    .iter()
                    .find(|(dk, _)| *dk == name)
                    .map(|(_, dv)| dv.to_string())
            })
            .ok_or_else(|| CoreError::Other(format!("「{}」缺少路径参数 {name}", def.label)))?;
        map.retain(|(k, _)| k != name);
        consumed.push(name.to_string());
        url = format!("{}{}{}", &url[..start], urlencode(&val), &url[start + end + 1..]);
    }

    // defaults 填底（用户同名覆盖；已作路径参数消费的不重复）
    for (dk, dv) in def.defaults {
        if consumed.iter().any(|c| c == dk) {
            continue;
        }
        if !map.iter().any(|(k, _)| k == dk) {
            map.push((dk.to_string(), dv.to_string()));
        }
    }

    if map.is_empty() {
        return Ok(url);
    }
    let query: Vec<String> = map
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect();
    Ok(format!("{url}?{}", query.join("&")))
}

/// 一次调用的完整描述：URL / 方法 / body / 请求头 / 可打印的形状（token 已打码）。
#[derive(Debug, Clone)]
pub struct FreeApiCall {
    pub url: String,
    pub method: &'static str,
    pub body: Option<String>,
    pub headers: Vec<String>,
    /// 日志/演练里展示的版本（token 替换成 `***`）
    pub masked: String,
}

/// 组装请求。GET 只拼 query；POST 把参数（含 token）序列化成 JSON body。
///
/// token 来源优先级：节点字段 → 环境变量 `ALAPI_TOKEN`。
pub fn build_call(
    def: &FreeApiDef,
    params: &[String],
    token: Option<&str>,
) -> CoreResult<FreeApiCall> {
    let token = token.map(str::trim).filter(|t| !t.is_empty());
    if def.token && token.is_none() {
        return Err(CoreError::Other(format!(
            "「{}」需要 ALAPI Token：在节点里填 Token，或设置环境变量 ALAPI_TOKEN",
            def.label
        )));
    }

    if def.method != "POST" {
        let url = build_url(def, params)?;
        return Ok(FreeApiCall {
            masked: url.clone(),
            url,
            method: "GET",
            body: None,
            headers: Vec::new(),
        });
    }

    let mut map = parse_params(params)?;
    for name in def.required {
        let ok = map.iter().any(|(k, v)| k == name && !v.trim().is_empty());
        if !ok {
            return Err(CoreError::Other(format!(
                "「{}」缺少必填参数 {name}。参数说明：{}",
                def.label, def.params_hint
            )));
        }
    }
    for (dk, dv) in def.defaults {
        if !map.iter().any(|(k, _)| k == dk) {
            map.push((dk.to_string(), dv.to_string()));
        }
    }
    if let Some(t) = token {
        // token 放 body 里（ALAPI 文档写法），同时带上 Token 头方便走另一种鉴权
        if !map.iter().any(|(k, _)| k == "token") {
            map.insert(0, ("token".to_string(), t.to_string()));
        }
    }

    let mut obj = serde_json::Map::new();
    for (k, v) in &map {
        obj.insert(k.clone(), Json::String(v.clone()));
    }
    let body = serde_json::to_string(&Json::Object(obj))
        .map_err(|e| CoreError::Other(format!("请求体序列化失败：{e}")))?;
    let masked = match token {
        Some(t) if t.len() >= 4 => body.replace(t, "***"),
        _ => body.clone(),
    };
    let headers = token
        .map(|t| vec![format!("Token: {t}")])
        .unwrap_or_default();

    Ok(FreeApiCall {
        url: def.url.to_string(),
        method: "POST",
        body: Some(body),
        headers,
        masked,
    })
}

/// 执行结果：JSON 文本或落盘路径。
#[derive(Debug)]
pub enum FreeApiOutput {
    Text(String),
    Saved(String),
}

/// 发请求拿结果。binary 接口必须给 save_to。
pub fn execute(
    def: &FreeApiDef,
    call: &FreeApiCall,
    save_to: Option<&str>,
    timeout_secs: u64,
) -> CoreResult<FreeApiOutput> {
    let timeout_secs = if timeout_secs == 0 { 30 } else { timeout_secs };
    if def.binary {
        let path = save_to.ok_or_else(|| {
            CoreError::Other(format!(
                "「{}」返回图片，必须填「保存到」路径（如 /tmp/qr.png）",
                def.label
            ))
        })?;
        let resp = http::request_raw("GET", &call.url, None, &[], timeout_secs)?;
        // 落盘前必须确认拿回来的真是图片。接口挂掉时最常见的形态是
        // HTTP 200 + 一页 HTML（"维护中" / Cloudflare 挑战页），
        // 直接写盘等于把一个网页存成 .png，报错被埋进图片里。
        crate::imgbytes::ensure_image(&resp.bytes, def.label)?;
        std::fs::write(path, &resp.bytes).map_err(|e| {
            CoreError::Other(format!("写入 {path} 失败：{e}"))
        })?;
        return Ok(FreeApiOutput::Saved(path.to_string()));
    }

    // 文本接口：状态码与 body 一起看。
    // 用 `request_raw_full` 而不是 `request`，是为了处理 `odd_status` 这类
    // 「用 5xx 表示业务正常」的接口——它们 body 是好的，只有状态码离谱。
    let (status, _, bytes) = http::request_raw_full(
        call.method,
        &call.url,
        call.body.as_deref(),
        &call.headers,
        timeout_secs,
    )?;
    let body = String::from_utf8_lossy(&bytes).into_owned();

    if status >= 400 {
        let parsed = serde_json::from_str::<Json>(&body).ok();
        let tolerable = def.odd_status && parsed.is_some();
        if !tolerable {
            let preview: String = body.chars().take(200).collect();
            return Err(CoreError::Other(format!("HTTP {status}：{preview}")));
        }
    }

    check_business_code(def, &body)?;
    Ok(FreeApiOutput::Text(body))
}

/// 聚合接口的通用套路：失败时 HTTP 仍是 200，靠 body 的 code 识别。
///
/// - 普通接口只认 `code=400`
/// - ALAPI（`strict_code`）要求 `code=200`，其他一律失败，并翻译成用户能懂的话
fn check_business_code(def: &FreeApiDef, body: &str) -> CoreResult<()> {
    let Ok(v) = serde_json::from_str::<Json>(body) else {
        return Ok(());
    };
    let Some(code) = v.get("code").and_then(|c| c.as_i64()) else {
        return Ok(());
    };
    if code == 200 {
        return Ok(());
    }
    if !def.strict_code && code != 400 {
        return Ok(());
    }
    let msg = v
        .get("msg")
        .or_else(|| v.get("message"))
        .and_then(|m| m.as_str())
        .unwrap_or("请求被接口拒绝");
    let hint = alapi_hint(code);
    Err(CoreError::Other(if hint.is_empty() {
        format!("{}：{msg}（code={code}）", def.label)
    } else {
        format!("{}：{msg}（code={code}，{hint}）", def.label)
    }))
}

/// ALAPI 错误码 → 用户能直接照做的提示。
fn alapi_hint(code: i64) -> &'static str {
    match code {
        10001 | 10002 => "Token 无效或未传，请检查 ALAPI 控制台的 token",
        10004 => "尚未申请该接口，请到 ALAPI 控制台申请",
        10006 => "IP 不在白名单，请到 ALAPI 控制台添加或关闭白名单",
        10010 => "当日调用次数已用完，次日恢复或升级套餐",
        10012 => "这是会员接口，需要升级 ALAPI 会员",
        _ => "",
    }
}

/// 从响应 body 里取节点结果。
///
/// 返回 `(into 的值, 可选 extra 值)`：
/// - `result_path` 为 None 时把整个 body 存进 `into`（下游可继续用 HTTP 节点解析）
/// - `extra_path` 用于给下游直接可用的字段（如视频直链）
pub fn extract_result(def: &FreeApiDef, body: &str) -> CoreResult<(String, Option<String>)> {
    if def.result_path.is_none() && def.extra_path.is_none() {
        return Ok((body.to_string(), None));
    }
    let v: Json = serde_json::from_str(body).map_err(|_| {
        let preview: String = body.chars().take(200).collect();
        CoreError::Other(format!("「{}」返回的不是 JSON：{preview}", def.label))
    })?;

    let main = match def.result_path {
        Some(path) => json_path(&v, path)
            .ok_or_else(|| {
                CoreError::Other(format!(
                    "「{}」响应里没有 {path}：{}",
                    def.label,
                    body.chars().take(200).collect::<String>()
                ))
            })?
            .clone(),
        None => v.clone(),
    };
    // 字符串原样存；对象/数组序列化回 JSON 文本，保证变量仍是可插值的字符串
    let main = match main {
        Json::String(s) => s,
        other => other.to_string(),
    };

    let extra = def
        .extra_path
        .and_then(|p| json_path(&v, p))
        .map(|x| match x {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        });

    Ok((main, extra))
}

/// 按 `a.b.c` 取 JSON 字段（数组先不支持，够用且报错清楚）。
fn json_path<'a>(v: &'a Json, path: &str) -> Option<&'a Json> {
    let mut cur = v;
    for seg in path.split('.') {
        if seg.is_empty() {
            return None;
        }
        cur = cur.get(seg)?;
    }
    Some(cur)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn get_call(url: &str) -> FreeApiCall {
        FreeApiCall {
            url: url.to_string(),
            method: "GET",
            body: None,
            headers: Vec::new(),
            masked: url.to_string(),
        }
    }

    #[test]
    fn catalog_has_unique_keys_and_no_placeholder() {
        let mut keys: Vec<&str> = APIS.iter().map(|d| d.key).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n, "api key 重复");
        assert_eq!(n, 11, "应为 11 个接口（10 免鉴权 + 1 ALAPI）");
        // 按要求不再收录需要鉴权的 apihz 系接口
        assert!(api_def("dwz").is_none() && api_def("weather").is_none() && api_def("ssq").is_none());
        // 翻译已整体换成百度翻译（crate::baidu），这里不该再有 ai_translate
        assert!(api_def("ai_translate").is_none(), "翻译已迁到百度翻译节点");
        // 2026-10-24 实测失效的接口：留着只会让用户跑一次失败一次
        for dead in ["img2base64", "js_obfuscate", "train", "daxue", "girl_img"] {
            assert!(api_def(dead).is_none(), "{dead} 已失效，不该还在目录里");
        }
    }

    #[test]
    fn hash_built_url_matches_documented_example() {
        let def = api_def("hash").unwrap();
        let url = build_url(def, &params(&["type=md5", "text=123456"])).unwrap();
        assert_eq!(url, "https://v2.xxapi.cn/api/hash?type=md5&text=123456");
    }

    #[test]
    fn qrcode_defaults_fill_frame_e_size() {
        let def = api_def("qrcode").unwrap();
        let url = build_url(def, &params(&["text=hello"])).unwrap();
        assert!(
            url.contains("frame=1") && url.contains("e=L") && url.contains("size=300") && url.contains("text=hello"),
            "{url}"
        );
    }

    #[test]
    fn path_params_go_into_path_not_query() {
        let def = api_def("picsum").unwrap();
        let url = build_url(def, &params(&["width=200", "height=300", "grayscale="])).unwrap();
        assert!(url.starts_with("https://picsum.photos/200/300"), "{url}");
        assert!(url.contains("grayscale"), "{url}");
    }

    #[test]
    fn missing_path_param_is_an_error() {
        let def = api_def("picsum").unwrap();
        let err = build_url(def, &params(&["width=200"])).unwrap_err().to_string();
        assert!(err.contains("height"), "{err}");
    }

    #[test]
    fn user_param_overrides_default() {
        let def = api_def("qrcode").unwrap();
        let url = build_url(def, &params(&["text=x", "size=99"])).unwrap();
        assert!(url.contains("size=99"), "{url}");
        assert!(!url.contains("size=300"), "{url}");
    }

    #[test]
    fn chinese_and_special_chars_are_encoded() {
        let def = api_def("mgc").unwrap();
        let url = build_url(def, &params(&["msg=测试&hello=1"])).unwrap();
        assert!(url.contains("msg=%E6%B5%8B%E8%AF%95%26hello%3D1"), "{url}");
    }

    #[test]
    fn ping_takes_a_url_not_ip_port() {
        // 换源之后参数名变了：老流程里写 ip=/port= 会原样拼进 query，
        // 接口回"缺少参数"——这里把新形状钉住，至少单测层面不会写错
        let def = api_def("ping").unwrap();
        let url = build_url(def, &params(&["url=https://www.baidu.com"])).unwrap();
        assert_eq!(url, "https://v2.xxapi.cn/api/ping?url=https%3A%2F%2Fwww.baidu.com");
    }

    #[test]
    fn bad_param_line_reports_readable_error() {
        let def = api_def("hash").unwrap();
        let err = build_url(def, &params(&["justtext"])).unwrap_err().to_string();
        assert!(err.contains("name=value"), "{err}");
    }

    #[test]
    fn mock_resource_fills_path() {
        let def = api_def("mock").unwrap();
        let url = build_url(def, &[]).unwrap();
        assert_eq!(url, "https://jsonplaceholder.typicode.com/users");
        let url = build_url(def, &params(&["resource=posts"])).unwrap();
        assert_eq!(url, "https://jsonplaceholder.typicode.com/posts");
    }

    #[test]
    fn all_apis_build_urls() {
        for def in APIS {
            // 只要默认/无参形态能构造出 URL 即可（必填路径参数的接口已单独测）
            if def.url.contains('{') {
                continue;
            }
            let url = build_url(def, &[]).unwrap();
            assert!(url.starts_with("https://"), "{} → {url}", def.key);
        }
    }

    // ---- execute 的状态码处理（本地假端点）----

    /// 起一个只回一次的 HTTP 服务，返回端口与线程句柄。
    fn serve_once(status: u16, body: &'static str) -> (u16, std::thread::JoinHandle<()>) {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim_end().is_empty() {
                    break;
                }
            }
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        });
        (port, handle)
    }

    #[test]
    fn execute_surfaces_code_400_body() {
        let (port, server) = serve_once(200, r#"{"code":400,"msg":"通讯秘钥不正确！"}"#);
        let def = api_def("hash").unwrap();
        let err = execute(def, &get_call(&format!("http://127.0.0.1:{port}/x")), None, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("通讯秘钥不正确"), "{err}");
        server.join().unwrap();
    }

    #[test]
    fn plain_5xx_is_still_an_error() {
        let (port, server) = serve_once(502, "Bad Gateway");
        let def = api_def("hash").unwrap();
        let err = execute(def, &get_call(&format!("http://127.0.0.1:{port}/x")), None, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("502"), "{err}");
        server.join().unwrap();
    }

    #[test]
    fn odd_status_api_accepts_5xx_with_json_body() {
        // 敏感词检测"没有敏感词"时回 HTTP 500 + {"code":200,...}。
        // 按状态码判断会把正常结果当失败——这是真实存在的行为，钉住它。
        let (port, server) = serve_once(500, r#"{"code":200,"desc":"暂无敏感词"}"#);
        let def = api_def("mgc").unwrap();
        let out = execute(def, &get_call(&format!("http://127.0.0.1:{port}/x")), None, 5).unwrap();
        match out {
            FreeApiOutput::Text(body) => assert!(body.contains("暂无敏感词"), "{body}"),
            other => panic!("应为文本结果，实际 {other:?}"),
        }
        server.join().unwrap();
    }

    #[test]
    fn odd_status_api_still_rejects_5xx_without_json() {
        // 容忍 5xx 不等于什么都信：body 都不是 JSON 了，说明真挂了
        let (port, server) = serve_once(522, "<html>Connection timed out</html>");
        let def = api_def("mgc").unwrap();
        let err = execute(def, &get_call(&format!("http://127.0.0.1:{port}/x")), None, 5)
            .unwrap_err()
            .to_string();
        assert!(err.contains("522"), "{err}");
        server.join().unwrap();
    }

    // ---- ALAPI 系（POST + token）----

    #[test]
    fn video_parse_builds_post_json_with_token() {
        let def = api_def("video_parse").unwrap();
        assert_eq!(def.method, "POST");
        let call = build_call(def, &params(&["url=https://v.douyin.com/x"]), Some("tok-123")).unwrap();
        assert_eq!(call.url, "https://v3.alapi.cn/api/video/url");
        let body: Json = serde_json::from_str(call.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body.get("url").and_then(|v| v.as_str()),
            Some("https://v.douyin.com/x")
        );
        assert_eq!(body.get("token").and_then(|v| v.as_str()), Some("tok-123"));
        // 演练/日志里不能出现明文 token
        assert!(!call.masked.contains("tok-123"), "{}", call.masked);
        assert!(call.masked.contains("***"), "{}", call.masked);
        assert!(call.headers.iter().any(|h| h.contains("Token: tok-123")));
    }

    #[test]
    fn token_api_without_token_is_an_error() {
        let def = api_def("video_parse").unwrap();
        let err = build_call(def, &params(&["url=https://v.douyin.com/x"]), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("ALAPI_TOKEN"), "{err}");
    }

    #[test]
    fn post_api_rejects_missing_required_param() {
        let def = api_def("video_parse").unwrap();
        let err = build_call(def, &params(&["title=x"]), Some("tok-123"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("url"), "{err}");
    }

    #[test]
    fn video_extracts_direct_url_and_keeps_raw_json() {
        let def = api_def("video_parse").unwrap();
        let body = r#"{"code":200,"msg":"success","data":{"title":"t","video_url":"https://cdn/x.mp4","type":1}}"#;
        let (main, extra) = extract_result(def, body).unwrap();
        assert!(main.contains("video_url"), "{main}");
        assert_eq!(extra.as_deref(), Some("https://cdn/x.mp4"));
    }

    #[test]
    fn alapi_error_code_gets_actionable_hint() {
        let (port, server) = serve_once(200, r#"{"code":10012,"msg":"会员接口"}"#);
        let def = api_def("video_parse").unwrap();
        let call = FreeApiCall {
            url: format!("http://127.0.0.1:{port}/x"),
            method: "POST",
            body: Some(r#"{"token":"x","url":"https://v.douyin.com/x"}"#.into()),
            headers: Vec::new(),
            masked: String::new(),
        };
        let err = execute(def, &call, None, 5).unwrap_err().to_string();
        assert!(err.contains("10012") && err.contains("会员"), "{err}");
        server.join().unwrap();
    }
}
