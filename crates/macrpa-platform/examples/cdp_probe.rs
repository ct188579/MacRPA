//! CDP 真机冒烟验证（不属于测试套件，手动跑）：
//!
//! ```sh
//! # 先起 Chrome 调试实例 + 本地测试页：
//! /Applications/Google\ Chrome.app/Contents/MacOS/Google\ Chrome \
//!   --remote-debugging-port=9333 --user-data-dir=/tmp/macrpa-tab-profile \
//!   --no-first-run "http://127.0.0.1:8791/page.html" &
//! python3 /tmp/macrpa-verify/api.py &   # 静态页 + /api/data 假接口
//! cargo run -p macrpa-platform --example cdp_probe
//! ```
//!
//! 依次验证：表格抽取、网络抓包（start → 点按钮 → read）、
//! 下拉选择、进入 iframe 读文字、等待元素超时报错文案。

use macrpa_core::browser::{BrowserSession, TabPick};
use macrpa_platform::browser::WsBrowserDriver;

fn main() {
    let driver = WsBrowserDriver;
    let (mut s, target) =
        BrowserSession::attach_pick(&driver, 9333, &TabPick::UrlContains("page.html".into()))
            .expect("附加失败");
    println!("✓ 附加：{}", target.title);

    // 标签页可能停在旧状态，强制回到测试页再开跑
    s.eval("location.href='http://127.0.0.1:8791/page.html'").ok();
    std::thread::sleep(std::time::Duration::from_millis(800));

    // 1) 表格抽取
    let table = s
        .extract(
            "#goods .row",
            "名称: .name\n价格: .price\n链接: a @href",
            0,
        )
        .expect("抽取失败");
    println!("✓ 抽取 {} 行 × {} 列", table.len(), table.columns.len());
    for r in table.rows.iter().take(2) {
        println!("   {:?}", r);
    }

    // 2) 网络抓包：start → 点按钮触发 fetch → read
    s.net_start().expect("net_start 失败");
    s.eval("document.querySelector('#fetch-btn').click()").expect("点击失败");
    let net = s.net_read(3000, "api/data").expect("net_read 失败");
    println!("✓ 抓包 {} 条", net.len());
    for r in net.rows.iter() {
        println!("   {:?}", r);
    }

    // 3) 下拉选择
    let msg = s.select_option("#city", "sh").expect("选择失败");
    println!("✓ select: {msg}");

    // 4) iframe：进去读文字，再回主框架
    let which = s.use_frame("inner.html").expect("进 iframe 失败");
    println!("✓ 进入 {which}");
    let inner = s.eval("document.querySelector('#inner-msg').textContent").expect("读 iframe 失败");
    println!("   iframe 内容: {inner:?}");
    s.use_main_frame();
    let main = s.eval("document.title").expect("读主框架失败");
    println!("✓ 回主框架，title: {main:?}");

    // 5) wait_for 超时报错文案
    match s.wait_for("#不存在的选择器", "visible", 500, 500) {
        Ok(_) => println!("✗ 不该等到"),
        Err(e) => println!("✓ 超时报错：{e}"),
    }

    println!("全部通过");
}
