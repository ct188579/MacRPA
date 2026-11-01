//! macOS 菜单栏。
//!
//! 只做一件事：在系统菜单栏的「MacRPA」菜单里插一项「设置…」（快捷键 ⌘,）。
//!
//! 为什么不自己拼一整条菜单？因为 macOS 上的 ⌘C / ⌘V / ⌘A / ⌘Z 全部由
//! 菜单里的对应项触发的——菜单被替换成只有一项的结构，输入框里的复制粘贴
//! 就全废了。所以这里**从 Tauri 的默认菜单出发**，只往 App 菜单里插一项，
//! Edit / Window 那些原封不动。

use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// 菜单项 id。点它的时候 `on_menu_event` 收到这个字符串。
pub const SETTINGS_ID: &str = "macrpa.settings";

/// 前端监听的事件名。菜单是原生菜单，点击不经过 React，只能靠事件转发。
pub const OPEN_SETTINGS_EVENT: &str = "menu://open-settings";

/// 当前菜单用的是哪种语言。
///
/// 记住它是为了**少重建**：启动时菜单已经按中文装好了，前端挂载后又会把
/// 自己的语言报过来——如果还是中文就没必要把整条菜单拆了重装。重建只在
/// 用户真的切语言时发生一次。
static CURRENT_LANG: Mutex<Option<String>> = Mutex::new(None);

fn label(lang: &str) -> &'static str {
    if lang == "en" {
        "Settings…"
    } else {
        "设置…"
    }
}

/// 按语言造一条完整菜单（默认菜单 + 一个「设置…」）。
pub fn build<R: Runtime>(app: &AppHandle<R>, lang: &str) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;
    let settings = MenuItem::with_id(app, SETTINGS_ID, label(lang), true, Some("CmdOrCtrl+,"))?;
    let sep = PredefinedMenuItem::separator(app)?;

    // 插在 App 菜单的「关于」下面（index 0 是 About）：这是 macOS 的惯例位置，
    // 用户找设置时手会往那儿放。
    if let Some(tauri::menu::MenuItemKind::Submenu(app_menu)) = menu.items()?.first() {
        app_menu.insert_items(&[&settings, &sep], 1)?;
    }
    Ok(menu)
}

/// 装到应用上。失败只记日志，不拦住启动——没有菜单栏入口，右上角齿轮还能用。
pub fn install<R: Runtime>(app: &AppHandle<R>, lang: &str) {
    if CURRENT_LANG.lock().map(|c| c.as_deref() == Some(lang)).unwrap_or(false) {
        tracing::debug!("菜单栏已经是 {lang}，跳过安装");
        return;
    }
    match build(app, lang) {
        Ok(menu) => {
            // 一行结构日志：菜单是原生对象，界面上点不到时只能靠它确认
            // "设置项到底插进去了没有"。
            let has_settings = menu
                .items()
                .ok()
                .and_then(|items| {
                    items.into_iter().find_map(|it| match it {
                        tauri::menu::MenuItemKind::Submenu(sm) => Some(sm),
                        _ => None,
                    })
                })
                .and_then(|app_menu| app_menu.items().ok())
                .map(|kids| {
                    kids.iter().any(|k| match k {
                        tauri::menu::MenuItemKind::MenuItem(m) => m.id().as_ref() == SETTINGS_ID,
                        _ => false,
                    })
                })
                .unwrap_or(false);
            tracing::info!("菜单栏已装载（lang={lang}，设置项={has_settings}）");

            if let Err(e) = app.set_menu(menu) {
                tracing::warn!("菜单栏安装失败：{e}");
                return;
            }
            // 只有真装上了才记账：装失败时不能把语言记成"已完成"，
            // 否则前端下一次同步会被当成重复请求跳过，菜单永远停在旧语言。
            if let Ok(mut cur) = CURRENT_LANG.lock() {
                *cur = Some(lang.to_string());
            }
        }
        Err(e) => tracing::warn!("菜单栏构建失败：{e}"),
    }
}

/// 按语言重建菜单（用户切语言时走这里）。
///
/// 与 [`install`] 的区别只在返回值：前端点完语言需要知道"到底成没成"。
/// 语言没变时立刻返回 `Ok`——`set_menu` 会把旧菜单整条换掉，白换一次
/// 会让菜单栏闪一下。
pub fn set_language<R: Runtime>(app: &AppHandle<R>, lang: &str) -> Result<(), String> {
    if let Ok(cur) = CURRENT_LANG.lock() {
        if cur.as_deref() == Some(lang) {
            tracing::debug!("菜单栏已经是 {lang}，无需重建");
            return Ok(());
        }
    }

    let menu = build(app, lang).map_err(|e| {
        tracing::warn!("重建菜单失败：{e}");
        e.to_string()
    })?;
    app.set_menu(menu).map_err(|e| {
        tracing::warn!("装载菜单失败：{e}");
        e.to_string()
    })?;

    if let Ok(mut cur) = CURRENT_LANG.lock() {
        *cur = Some(lang.to_string());
    }
    tracing::info!("菜单栏语言已切换为 {lang}");
    Ok(())
}

/// 菜单点击 → 事件。前端收到后打开设置面板。
pub fn handle_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    if id != SETTINGS_ID {
        return;
    }
    // 窗口可能被关到后台或最小化了：先捞回来，再发事件——
    // 否则设置面板会在一个用户看不见的窗口里打开，看起来像"点了没反应"
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
    if let Err(e) = app.emit(OPEN_SETTINGS_EVENT, ()) {
        tracing::warn!("转发设置事件失败：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_switches_with_lang() {
        assert_eq!(label("en"), "Settings…");
        assert_eq!(label("zh"), "设置…");
        assert_eq!(label("fr"), "设置…", "未知语言回落中文");
    }
}
