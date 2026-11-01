// Release 构建下隐藏终端窗口（macOS 本身无影响，保留以便未来跨平台）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    macrpa_app_lib::run()
}
