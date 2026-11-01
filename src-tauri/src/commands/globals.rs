//! 全局环境变量命令。
//!
//! 只有两个动作：读全表、写全表。不做「单条增删」——
//! 界面上本来就是一次编辑一整张表再保存，按条提交反而会出现
//! 「删了一行还没保存，别的页面又读到了旧值」这种半成品状态。

use std::collections::BTreeMap;

use tauri::State;

use crate::globals::{self, GlobalVars};
use crate::state::AppState;

#[tauri::command]
pub fn get_global_vars(state: State<'_, AppState>) -> GlobalVars {
    globals::load(&state.data_dir)
}

#[tauri::command]
pub fn save_global_vars(
    state: State<'_, AppState>,
    vars: BTreeMap<String, String>,
) -> Result<GlobalVars, String> {
    globals::save(&state.data_dir, &vars)
}
