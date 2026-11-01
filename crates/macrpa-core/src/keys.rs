//! 按键：`combo` 字符串 ⇄ 键码 + 修饰键。
//!
//! 这是**录制器与引擎共同的语言**：
//! - 录制器把系统键码翻回 `combo` 字符串存进流程（`keys::combo_of`）
//! - 引擎把 `combo` 解析回键码去合成事件（`keys::parse_combo`）
//!
//! 键码表是 US ANSI 布局的虚拟键码（`Carbon/HIToolbox/Events.h`）。
//! 对字母与数字这是布局无关的（虚拟键码是固定的，`CGEventKeyboardGetUnicodeString`
//! 才负责按当前布局出字符），只有标点的位置可能随布局变化 —— 可接受。

use crate::error::{CoreError, CoreResult};

/// CGEventFlags
pub const FLAG_CMD: u64 = 0x0010_0000;
pub const FLAG_CTRL: u64 = 0x0004_0000;
pub const FLAG_ALT: u64 = 0x0008_0000;
pub const FLAG_SHIFT: u64 = 0x0002_0000;

/// 一次按键：虚拟键码 + 修饰键位掩码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyStroke {
    pub keycode: u16,
    pub flags: u64,
}

/// 解析 `combo`，如 `cmd+s`、`return`、`ctrl+alt+delete`、`⌘k`。
///
/// 修饰键可写全名或符号：`cmd`/`command`/`⌘`、`ctrl`/`control`/`⌃`、
/// `alt`/`option`/`opt`/`⌥`、`shift`/`⇧`，大小写不敏感。
/// 符号还允许**不加 `+` 连写**（`⌘k`、`⌘⌥esc`）—— 这是 Mac 用户最顺手的写法。
pub fn parse_combo(combo: &str) -> CoreResult<KeyStroke> {
    let mut flags = 0u64;
    let mut key: Option<u16> = None;

    // 开头的修饰键符号可以连写（⌘k）
    let mut rest = combo.trim();
    loop {
        let Some(first) = rest.chars().next() else { break };
        let f = match first {
            '⌘' => FLAG_CMD,
            '⌃' => FLAG_CTRL,
            '⌥' => FLAG_ALT,
            '⇧' => FLAG_SHIFT,
            _ => break,
        };
        flags |= f;
        rest = &rest[first.len_utf8()..];
    }

    for raw in rest.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "cmd" | "command" | "⌘" => flags |= FLAG_CMD,
            "ctrl" | "control" | "⌃" => flags |= FLAG_CTRL,
            "alt" | "option" | "opt" | "⌥" => flags |= FLAG_ALT,
            "shift" | "⇧" => flags |= FLAG_SHIFT,
            _ => {
                if key.is_some() {
                    return Err(CoreError::InvalidFlow(format!(
                        "按键 {combo:?} 只能有一个主键，多了 {token:?}"
                    )));
                }
                key = Some(keycode_of(&lower).ok_or_else(|| {
                    CoreError::InvalidFlow(format!("无法识别的按键名 {token:?}（{combo:?}）"))
                })?);
            }
        }
    }

    let keycode = key
        .ok_or_else(|| CoreError::InvalidFlow(format!("按键 {combo:?} 缺少主键")))?;
    Ok(KeyStroke { keycode, flags })
}

/// 录制侧：把系统键码翻回可被 [`parse_combo`] 解析的字符串。
///
/// 返回 `None` 表示这个键没有可读名字（F13+、Fn、Intl 键等），录制器会跳过并提示。
pub fn combo_of(keycode: u16, flags: u64) -> Option<String> {
    let name = name_of(keycode)?;
    let mut parts: Vec<&str> = Vec::new();
    if flags & FLAG_CMD != 0 {
        parts.push("cmd");
    }
    if flags & FLAG_CTRL != 0 {
        parts.push("ctrl");
    }
    if flags & FLAG_ALT != 0 {
        parts.push("alt");
    }
    if flags & FLAG_SHIFT != 0 {
        parts.push("shift");
    }
    parts.push(name);
    Some(parts.join("+"))
}

/// 录制器用：这个键要不要单独记成一个按键节点。
///
/// 只在**没有输入会话**时才这么记 —— 会话中按方向键属于输入的一部分，
/// 由 AX 值差集统一还原。
pub fn is_navigation_key(keycode: u16) -> bool {
    // left/right/up/down、home/end、pageup/pagedown、forwarddelete
    (123..=126).contains(&keycode) || matches!(keycode, 115 | 119 | 116 | 121 | 117)
}

/// 键码 → 名字（[`parse_combo`] 能解析的那种）。
pub fn name_of(keycode: u16) -> Option<&'static str> {
    Some(match keycode {
        // 字母
        0 => "a", 1 => "s", 2 => "d", 3 => "f", 4 => "h", 5 => "g", 6 => "z",
        7 => "x", 8 => "c", 9 => "v", 11 => "b", 12 => "q", 13 => "w", 14 => "e",
        15 => "r", 16 => "y", 17 => "t", 31 => "o", 32 => "u", 34 => "i",
        35 => "p", 37 => "l", 38 => "j", 40 => "k", 45 => "n", 46 => "m",
        // 数字（注意 macOS 键盘的乱序）
        18 => "1", 19 => "2", 20 => "3", 21 => "4", 22 => "6", 23 => "5",
        25 => "9", 26 => "7", 28 => "8", 29 => "0",
        // 标点（US ANSI）
        27 => "-", 24 => "=", 33 => "[", 30 => "]", 42 => "\\", 41 => ";",
        39 => "'", 43 => ",", 47 => ".", 44 => "/", 50 => "`",
        // 命名键
        36 => "return", 48 => "tab", 49 => "space", 51 => "delete",
        53 => "escape", 117 => "forwarddelete",
        123 => "left", 124 => "right", 125 => "down", 126 => "up",
        115 => "home", 119 => "end", 116 => "pageup", 121 => "pagedown",
        // 功能键
        122 => "f1", 120 => "f2", 99 => "f3", 118 => "f4", 96 => "f5",
        97 => "f6", 98 => "f7", 100 => "f8", 101 => "f9", 109 => "f10",
        103 => "f11", 111 => "f12",
        _ => return None,
    })
}

fn keycode_of(name: &str) -> Option<u16> {
    Some(match name {
        "a" => 0, "s" => 1, "d" => 2, "f" => 3, "h" => 4, "g" => 5, "z" => 6,
        "x" => 7, "c" => 8, "v" => 9, "b" => 11, "q" => 12, "w" => 13, "e" => 14,
        "r" => 15, "y" => 16, "t" => 17, "o" => 31, "u" => 32, "i" => 34,
        "p" => 35, "l" => 37, "j" => 38, "k" => 40, "n" => 45, "m" => 46,
        "1" => 18, "2" => 19, "3" => 20, "4" => 21, "6" => 22, "5" => 23,
        "9" => 25, "7" => 26, "8" => 28, "0" => 29,
        "-" => 27, "=" => 24, "[" => 33, "]" => 30, "\\" => 42, ";" => 41,
        "'" => 39, "," => 43, "." => 47, "/" => 44, "`" => 50,
        "return" | "enter" => 36,
        "tab" => 48,
        "space" => 49,
        "delete" | "backspace" | "back" => 51,
        "escape" | "esc" => 53,
        "forwarddelete" | "del" => 117,
        "left" => 123, "right" => 124, "down" => 125, "up" => 126,
        "home" => 115, "end" => 119, "pageup" => 116, "pagedown" => 121,
        "f1" => 122, "f2" => 120, "f3" => 99, "f4" => 118, "f5" => 96,
        "f6" => 97, "f7" => 98, "f8" => 100, "f9" => 101, "f10" => 109,
        "f11" => 103, "f12" => 111,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_named_keys() {
        assert_eq!(
            parse_combo("return").unwrap(),
            KeyStroke { keycode: 36, flags: 0 }
        );
        assert_eq!(
            parse_combo("down").unwrap(),
            KeyStroke { keycode: 125, flags: 0 }
        );
    }

    #[test]
    fn parse_modifier_combos() {
        let s = parse_combo("cmd+s").unwrap();
        assert_eq!(s.keycode, 1); // s
        assert_eq!(s.flags, FLAG_CMD);

        let s = parse_combo("Ctrl+Alt+ForwardDelete").unwrap();
        assert_eq!(s.keycode, 117);
        assert_eq!(s.flags, FLAG_CTRL | FLAG_ALT);

        // macOS 的 "delete" 是退格（51），向前删除叫 forwarddelete
        assert_eq!(parse_combo("delete").unwrap().keycode, 51);

        // 符号写法：⌘k 连写，⌘ + k 分写
        assert_eq!(parse_combo("⌘k").unwrap().flags, FLAG_CMD);
        assert_eq!(parse_combo("⌘+k").unwrap().flags, FLAG_CMD);
        assert_eq!(parse_combo("⌘⌥esc").unwrap().keycode, 53);
        assert_eq!(parse_combo("shift+tab").unwrap().keycode, 48);
    }

    #[test]
    fn roundtrip_through_recording() {
        // 录制得到的 combo 必须能被引擎解析回同一个键
        for keycode in [0u16, 1, 29, 36, 48, 117, 125, 126, 122] {
            for flags in [0u64, FLAG_CMD, FLAG_CMD | FLAG_SHIFT, FLAG_CTRL] {
                let combo = combo_of(keycode, flags).unwrap();
                let parsed = parse_combo(&combo).unwrap();
                assert_eq!(parsed.keycode, keycode, "combo {combo}");
                assert_eq!(parsed.flags, flags, "combo {combo}");
            }
        }
    }

    #[test]
    fn reject_bad_combos() {
        assert!(parse_combo("").is_err());
        assert!(parse_combo("cmd").is_err(), "只有修饰键没有主键");
        assert!(parse_combo("cmd+s+d").is_err(), "两个主键");
        assert!(parse_combo("foo").is_err(), "未知键名");
    }

    #[test]
    fn unnamed_keycodes_are_skipped_by_recorder() {
        // F13 / Fn 等没有名字，录制器应跳过而不是存一个解析不了的字符串
        assert_eq!(name_of(105), None);
        assert_eq!(combo_of(105, FLAG_CMD), None);
    }
}
