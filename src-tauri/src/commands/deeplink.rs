//! 深链命令：前端取走 `macrpa://` 的待办动作。
//!
//! 只有「取」一个命令：解析与登记在 `crate::deeplink`，前端拿到动作后
//! 自己决定是运行还是打开——复用 `Flows` 里现成的运行链路（进度、历史、
//! 并发保护），后端不另起一套执行入口。

use tauri::State;

use crate::deeplink::UrlAction;
use crate::state::AppState;

/// 取走全部待办（取走即清空）。窗口刚挂载时调一次；
/// 之后每次收到 `deep-link://pending` 的 poke 再调一次。
#[tauri::command]
pub fn take_pending_url_actions(state: State<'_, AppState>) -> Vec<UrlAction> {
    std::mem::take(&mut *state.pending_url.lock().unwrap())
}
