//! 全局热键：解析、注册表、按键流匹配。
//!
//! 三件事必须分开，否则会混成一团：
//!
//! 1. [`parse`] —— `cmd+shift+r` 这种字符串 → 键码 + 修饰键（复用 [`crate::keys`]）
//! 2. [`Registry`] —— 一次把所有流程的热键收拢，**先判冲突再决定谁能注册**
//! 3. [`Hotkeys`] —— 把连续的 keydown / keyup 事件流变成"这一次按下算不算触发"
//!
//! ## 为什么必须有按键流状态机
//!
//! macOS 按住键会持续发 keydown（autorepeat，系统级，`CGEventTap` 也能收到）。
//! 没有去重的话，按住 `⌘⇧R` 两秒就等于触发了几十次流程 —— 每次都去点真实界面，
//! 后果比"没反应"严重得多。所以这里记住"哪些键还按着"，必须等 keyup 才重新武装。
//!
//! ## 为什么修饰键要精确匹配
//!
//! 用户注册了 `⌘K`，如果按 `⌘⇧K` 也触发，那么"⌘⇧K"这类系统/应用快捷键就会
//! 被我们的流程抢走语义（虽然只旁听、不吞事件，但流程照跑）。所以
//! `flags & MOD_MASK` 必须与注册值**完全相等**，多一个 ⇧ 都不算命中。

use std::collections::{HashMap, HashSet};

use crate::error::{CoreError, CoreResult};
use crate::keys::{self, KeyStroke, FLAG_ALT, FLAG_CMD, FLAG_CTRL, FLAG_SHIFT};

/// 只关心这四个修饰键。
///
/// CapsLock（0x10000）、Fn（0x800000）、小键盘（0x200000）等标志位必须屏蔽掉，
/// 否则"大写锁定开着"的时候所有热键都会静默失效。
pub const MOD_MASK: u64 = FLAG_CMD | FLAG_CTRL | FLAG_ALT | FLAG_SHIFT;

/// 解析并校验过的热键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    /// 规范化后的 combo（`cmd+shift+r`）。**存进流程文件的是它**，
    /// 这样用户写成 `⇧⌘R` 还是 `cmd+shift+r`，落盘结果都一样。
    pub combo: String,
    /// 给人看的写法（`⇧⌘R`）
    pub display: String,
    pub stroke: KeyStroke,
}

/// 解析 `combo` 并做全局热键层面的校验。
///
/// 比 [`crate::keys::parse_combo`] 多两条约束，都是"宁可报错"：
///
/// - **必须带 ⌘ / ⌃ / ⌥ 之一**。`k` 这种单键热键会在用户每次打字时触发流程。
/// - **不允许只有 ⇧**。`⇧A` 就是打一个大写 A，系统不会把它当快捷键，
///   注册了也收不到 —— 与其让用户以为坏了，不如当场拒绝。
pub fn parse(combo: &str) -> CoreResult<Hotkey> {
    let stroke = keys::parse_combo(combo)?;
    let mods = stroke.flags & MOD_MASK;

    if mods == 0 {
        return Err(CoreError::InvalidFlow(format!(
            "全局热键必须带 ⌘ / ⌃ / ⌥ 之一：{combo:?} 会在每次打字时触发流程"
        )));
    }
    if mods == FLAG_SHIFT {
        return Err(CoreError::InvalidFlow(format!(
            "只有 ⇧ 的组合等于普通大写输入，系统不会当成快捷键：{combo:?}"
        )));
    }

    let canonical = keys::combo_of(stroke.keycode, mods)
        .ok_or_else(|| CoreError::InvalidFlow(format!("无法识别的主键：{combo:?}")))?;

    Ok(Hotkey {
        combo: canonical,
        display: pretty(KeyStroke {
            keycode: stroke.keycode,
            flags: mods,
        }),
        stroke: KeyStroke {
            keycode: stroke.keycode,
            flags: mods,
        },
    })
}

/// 键码 + 修饰键 → macOS 习惯的符号写法。
///
/// 修饰键顺序固定为 `⌃⌥⇧⌘`（Apple 菜单里的写法），不按用户输入的顺序 ——
/// 否则同一个热键会有好几种显示形式，列表里看着像不同的东西。
pub fn pretty(stroke: KeyStroke) -> String {
    let mut s = String::new();
    if stroke.flags & FLAG_CTRL != 0 {
        s.push('⌃');
    }
    if stroke.flags & FLAG_ALT != 0 {
        s.push('⌥');
    }
    if stroke.flags & FLAG_SHIFT != 0 {
        s.push('⇧');
    }
    if stroke.flags & FLAG_CMD != 0 {
        s.push('⌘');
    }
    match keys::name_of(stroke.keycode) {
        Some(name) => s.push_str(display_name(name)),
        None => s.push('?'),
    }
    s
}

fn display_name(name: &str) -> &str {
    match name {
        // 单字符键（字母 / 数字 / 标点）统一大写，和系统菜单一致
        "a" => "A", "b" => "B", "c" => "C", "d" => "D", "e" => "E",
        "f" => "F", "g" => "G", "h" => "H", "i" => "I", "j" => "J",
        "k" => "K", "l" => "L", "m" => "M", "n" => "N", "o" => "O",
        "p" => "P", "q" => "Q", "r" => "R", "s" => "S", "t" => "T",
        "u" => "U", "v" => "V", "w" => "W", "x" => "X", "y" => "Y",
        "z" => "Z",
        other => named_key(other),
    }
}

fn named_key(name: &str) -> &str {
    match name {
        "return" => "↩",
        "tab" => "⇥",
        "space" => "␣",
        "delete" => "⌫",
        "escape" => "⎋",
        "forwarddelete" => "⌦",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "home" => "↖",
        "end" => "↘",
        "pageup" => "⇞",
        "pagedown" => "⇟",
        "f1" => "F1", "f2" => "F2", "f3" => "F3", "f4" => "F4",
        "f5" => "F5", "f6" => "F6", "f7" => "F7", "f8" => "F8",
        "f9" => "F9", "f10" => "F10", "f11" => "F11", "f12" => "F12",
        // 数字与标点：单字符，直接返回（借不到 String，逐个列出）
        "0" => "0", "1" => "1", "2" => "2", "3" => "3", "4" => "4",
        "5" => "5", "6" => "6", "7" => "7", "8" => "8", "9" => "9",
        "-" => "-", "=" => "=", "[" => "[", "]" => "]", "\\" => "\\",
        ";" => ";", "'" => "'", "," => ",", "." => ".", "/" => "/",
        "`" => "`",
        _ => "?",
    }
}

/// 一条待注册的热键。`id` 由调用方定义（这里是 `flow_id#index`），只用于回指。
#[derive(Debug, Clone)]
pub struct Request {
    pub id: String,
    pub combo: String,
}

/// 注册成功的条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub id: String,
    pub combo: String,
    pub display: String,
    pub stroke: KeyStroke,
}

/// 被拒绝的条目（组合键非法 / 与别的流程撞车）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub id: String,
    pub combo: String,
    pub reason: String,
}

/// 一次批量注册的结果。
#[derive(Debug, Default)]
pub struct Registry {
    entries: Vec<Resolved>,
    rejected: Vec<Rejected>,
    index: HashMap<(u16, u64), usize>,
}

impl Registry {
    /// 全量注册。**撞车的整组都会被拒绝**，不做"先注册的先赢"——
    /// 谁先谁后取决于流程文件的读取顺序，静默让某一个生效等于埋一颗雷。
    pub fn build(reqs: &[Request]) -> Self {
        let mut parsed: Vec<(String, String, Hotkey)> = Vec::new();
        let mut rejected = Vec::new();

        for r in reqs {
            match parse(&r.combo) {
                Ok(h) => parsed.push((r.id.clone(), r.combo.clone(), h)),
                Err(e) => rejected.push(Rejected {
                    id: r.id.clone(),
                    combo: r.combo.clone(),
                    reason: e.to_string(),
                }),
            }
        }

        // 按"键码 + 修饰键"分组，数一数谁撞车
        let mut groups: HashMap<(u16, u64), Vec<usize>> = HashMap::new();
        for (i, (_, _, h)) in parsed.iter().enumerate() {
            groups
                .entry((h.stroke.keycode, h.stroke.flags))
                .or_default()
                .push(i);
        }

        let ids: Vec<String> = parsed.iter().map(|(id, _, _)| id.clone()).collect();
        let mut entries = Vec::new();
        let mut index = HashMap::new();
        for i in 0..parsed.len() {
            let (id, combo, h) = parsed[i].clone();
            let key = (h.stroke.keycode, h.stroke.flags);
            let group = &groups[&key];
            if group.len() > 1 {
                let others: Vec<&str> = group
                    .iter()
                    .filter(|&&j| j != i)
                    .map(|&j| ids[j].as_str())
                    .collect();
                rejected.push(Rejected {
                    id,
                    combo,
                    reason: format!("和 {} 撞了同一个组合键，全部不注册", others.join("、")),
                });
                continue;
            }
            index.insert(key, entries.len());
            entries.push(Resolved {
                id,
                combo: h.combo,
                display: h.display,
                stroke: h.stroke,
            });
        }

        Self {
            entries,
            rejected,
            index,
        }
    }

    pub fn active(&self) -> &[Resolved] {
        &self.entries
    }

    pub fn rejected(&self) -> &[Rejected] {
        &self.rejected
    }

    /// 精确匹配（修饰键必须完全相等）。
    pub fn lookup(&self, keycode: u16, flags: u64) -> Option<&Resolved> {
        self.index
            .get(&(keycode, flags & MOD_MASK))
            .map(|&i| &self.entries[i])
    }
}

/// 按键流状态机：事件进来，返回"这次按下要触发哪个 id"。
#[derive(Debug, Default)]
pub struct Hotkeys {
    registry: Registry,
    held: HashSet<u16>,
}

impl Hotkeys {
    pub fn build(reqs: &[Request]) -> Self {
        Self {
            registry: Registry::build(reqs),
            held: HashSet::new(),
        }
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// 一次 keydown。返回 `Some(id)` 表示这次是**新按下**且命中热键。
    ///
    /// 按住不放产生的 repeat 事件返回 `None`。
    pub fn key_down(&mut self, keycode: u16, flags: u64) -> Option<String> {
        if !self.held.insert(keycode) {
            return None;
        }
        self.registry
            .lookup(keycode, flags)
            .map(|r| r.id.clone())
    }

    pub fn key_up(&mut self, keycode: u16) {
        self.held.remove(&keycode);
    }

    /// tap 被系统禁用过（`DisabledByTimeout` 等），此时可能漏掉 keyup。
    /// 不清空的话，那些键会永远"按着"，热键从此失灵。
    pub fn reset(&mut self) {
        self.held.clear();
    }

    /// 当前按住的键数量（诊断用）。
    pub fn held_count(&self) -> usize {
        self.held.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str, combo: &str) -> Request {
        Request {
            id: id.into(),
            combo: combo.into(),
        }
    }

    #[test]
    fn parse_canonicalizes_and_displays() {
        let h = parse("⇧⌘R").unwrap();
        assert_eq!(h.combo, "cmd+shift+r");
        assert_eq!(h.display, "⇧⌘R");

        let h = parse("cmd + shift + r").unwrap();
        assert_eq!(h.combo, "cmd+shift+r", "空格和大小写不该影响落盘结果");

        let h = parse("ctrl+alt+delete").unwrap();
        assert_eq!(h.display, "⌃⌥⌫");

        let h = parse("cmd+f5").unwrap();
        assert_eq!(h.display, "⌘F5");
    }

    #[test]
    fn reject_hotkeys_without_real_modifier() {
        assert!(parse("k").is_err(), "单键热键会在每次打字时触发");
        assert!(parse("f5").is_err());
        assert!(parse("shift+a").is_err(), "只有 ⇧ 等于大写输入");
        assert!(parse("").is_err());
        assert!(parse("cmd+shift").is_err(), "只有修饰键没有主键");
    }

    #[test]
    fn registry_rejects_all_parties_of_a_conflict() {
        let r = Registry::build(&[
            req("a", "cmd+shift+r"),
            req("b", "⇧⌘R"),
            req("c", "cmd+shift+s"),
        ]);
        assert_eq!(r.active().len(), 1, "只有不撞车的那条能注册");
        assert_eq!(r.active()[0].id, "c");
        assert_eq!(r.rejected().len(), 2);
        assert!(r.rejected().iter().all(|x| x.reason.contains("组合键")));
    }

    #[test]
    fn registry_reports_invalid_combos_without_killing_the_rest() {
        let r = Registry::build(&[req("bad", "k"), req("ok", "cmd+k")]);
        assert_eq!(r.active().len(), 1);
        assert_eq!(r.rejected().len(), 1);
        assert!(r.lookup(40, FLAG_CMD).is_some());
    }

    #[test]
    fn modifier_match_must_be_exact() {
        let mut h = Hotkeys::build(&[req("k", "cmd+k")]);
        assert_eq!(h.key_down(40, FLAG_CMD).as_deref(), Some("k"));
        h.key_up(40);
        // ⌘⇧K 不是 ⌘K：多一个 ⇧ 就不算
        assert_eq!(h.key_down(40, FLAG_CMD | FLAG_SHIFT), None);
    }

    #[test]
    fn caps_lock_and_fn_are_ignored() {
        let mut h = Hotkeys::build(&[req("k", "cmd+k")]);
        // CapsLock(0x10000) + Fn(0x800000) 开着也必须能命中
        assert_eq!(
            h.key_down(40, FLAG_CMD | 0x0001_0000 | 0x0080_0000).as_deref(),
            Some("k")
        );
    }

    #[test]
    fn autorepeat_fires_only_once_until_keyup() {
        let mut h = Hotkeys::build(&[req("k", "cmd+k")]);
        assert_eq!(h.key_down(40, FLAG_CMD).as_deref(), Some("k"));
        for _ in 0..5 {
            assert_eq!(h.key_down(40, FLAG_CMD), None, "按住不放不能反复触发");
        }
        h.key_up(40);
        assert_eq!(h.key_down(40, FLAG_CMD).as_deref(), Some("k"), "松开后重新武装");
    }

    #[test]
    fn reset_clears_stuck_keys() {
        let mut h = Hotkeys::build(&[req("k", "cmd+k")]);
        assert!(h.key_down(40, FLAG_CMD).is_some());
        assert_eq!(h.held_count(), 1);
        // 模拟 tap 被禁用后漏掉了 keyup
        h.reset();
        assert_eq!(h.held_count(), 0);
        assert!(h.key_down(40, FLAG_CMD).is_some(), "重置后必须还能触发");
    }

    #[test]
    fn non_hotkey_keystrokes_are_ignored() {
        let mut h = Hotkeys::build(&[req("k", "cmd+k")]);
        assert_eq!(h.key_down(0, 0), None, "普通字母不触发");
        assert_eq!(h.key_down(36, FLAG_CMD), None, "没注册的 ⌘↩ 不触发");
    }

    #[test]
    fn empty_registry_never_fires() {
        let mut h = Hotkeys::build(&[]);
        assert_eq!(h.key_down(40, FLAG_CMD), None);
        assert_eq!(h.registry().active().len(), 0);
    }
}
