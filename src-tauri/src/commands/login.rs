//! 登录项命令：状态 / 开关。
//!
//! 与热键开关**分开**：热键是"现在开始监听"，登录项是"下次登录自动打开应用"。
//! 合成一个开关会让用户以为"打开热键 = 以后一定会常驻"，而实际上
//! 他还得把应用放进登录项，否则重启就失效。

use crate::login::{self, LoginStatus};

#[tauri::command]
pub fn login_item_status() -> LoginStatus {
    login::status()
}

#[tauri::command]
pub fn set_login_item(enabled: bool) -> Result<LoginStatus, String> {
    login::set_enabled(enabled)
}
