//! 键名解析。
//!
//! 模型给出的键名是 X11 风格的多别名（`Control`、`CTRL`、`Ctrl_L`、
//! `Page_Up`、`KP_0` …）。别名清单取自 Sky 二进制里 1810 字节的无分隔符
//! 别名串，见 `doc/01-reference/sky-helper-internals.md` 的 10.1 节。
//!
//! 别名是**同一个键的多种写法**，不是 `keysym → VK` 的两列表——VK 码是
//! 整数常量，不进字符串池。

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_ADD, VK_APPS, VK_BACK, VK_CANCEL, VK_CAPITAL, VK_CLEAR, VK_CONTROL,
    VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_EXECUTE, VK_F1, VK_F10,
    VK_F11, VK_F12, VK_F13, VK_F14, VK_F15, VK_F16, VK_F17, VK_F18, VK_F19, VK_F2, VK_F20,
    VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HELP, VK_HOME, VK_INSERT, VK_LCONTROL,
    VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_MODECHANGE, VK_MULTIPLY, VK_NEXT,
    VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3, VK_NUMPAD4, VK_NUMPAD5,
    VK_NUMPAD6, VK_NUMPAD7, VK_NUMPAD8, VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4,
    VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS,
    VK_PAUSE, VK_PRINT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT,
    VK_RWIN, VK_SCROLL, VK_SELECT, VK_SEPARATOR, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT,
    VK_TAB, VK_UP,
};

use crate::error::{Error, Result};

/// 一次按键动作：修饰键 + 主键。
#[derive(Debug, Clone)]
pub struct Keystroke {
    pub modifiers: Vec<VIRTUAL_KEY>,
    pub key: VIRTUAL_KEY,
}

impl Keystroke {
    /// 送出这个组合键。
    pub fn press(&self) -> Result<()> {
        crate::win::input::chord(&self.modifiers, self.key)
    }
}

/// 单个键名 → 虚拟键码。
///
/// 返回 `None` 表示不认识这个名字。调用方应报 `unsupported key: <name>`，
/// 而不是猜一个键。
pub fn parse_key(name: &str) -> Option<VIRTUAL_KEY> {
    let normalized = normalize(name);
    if normalized.is_empty() {
        return None;
    }

    // 单字符：字母与数字直接取 ASCII 码。
    if normalized.len() == 1 {
        let ch = normalized.chars().next()?;
        if ch.is_ascii_alphabetic() {
            return Some(VIRTUAL_KEY(ch.to_ascii_uppercase() as u16));
        }
        if ch.is_ascii_digit() {
            return Some(VIRTUAL_KEY(ch as u16));
        }
    }

    // F1..F20
    if let Some(rest) = normalized.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u16>() {
            if (1..=20).contains(&n) {
                return Some(match n {
                    1 => VK_F1,
                    2 => VK_F2,
                    3 => VK_F3,
                    4 => VK_F4,
                    5 => VK_F5,
                    6 => VK_F6,
                    7 => VK_F7,
                    8 => VK_F8,
                    9 => VK_F9,
                    10 => VK_F10,
                    11 => VK_F11,
                    12 => VK_F12,
                    13 => VK_F13,
                    14 => VK_F14,
                    15 => VK_F15,
                    16 => VK_F16,
                    17 => VK_F17,
                    18 => VK_F18,
                    19 => VK_F19,
                    _ => VK_F20,
                });
            }
        }
    }

    // 小键盘数字：KP_0 / KP0 / NUMPAD_0 / NUM_0 …
    if let Some(digit) = numpad_digit(&normalized) {
        return Some(match digit {
            0 => VK_NUMPAD0,
            1 => VK_NUMPAD1,
            2 => VK_NUMPAD2,
            3 => VK_NUMPAD3,
            4 => VK_NUMPAD4,
            5 => VK_NUMPAD5,
            6 => VK_NUMPAD6,
            7 => VK_NUMPAD7,
            8 => VK_NUMPAD8,
            _ => VK_NUMPAD9,
        });
    }

    const TABLE: &[(&str, VIRTUAL_KEY)] = &[
        // 修饰键。左右未指定时用通用码，系统会自行分发。
        ("CONTROL", VK_CONTROL),
        ("CTRL", VK_CONTROL),
        ("CTRL_L", VK_LCONTROL),
        ("CONTROL_L", VK_LCONTROL),
        ("CTRL_R", VK_RCONTROL),
        ("CONTROL_R", VK_RCONTROL),
        ("SHIFT", VK_SHIFT),
        ("SHIFT_L", VK_LSHIFT),
        ("SHIFT_R", VK_RSHIFT),
        ("ALT", VK_MENU),
        ("OPTION", VK_MENU),
        ("ALT_L", VK_LMENU),
        ("OPTION_L", VK_LMENU),
        ("ALT_R", VK_RMENU),
        ("OPTION_R", VK_RMENU),
        ("WIN", VK_LWIN),
        ("WINDOWS", VK_LWIN),
        ("META", VK_LWIN),
        ("COMMAND", VK_LWIN),
        ("CMD", VK_LWIN),
        ("SUPER", VK_LWIN),
        ("OS", VK_LWIN),
        ("WIN_L", VK_LWIN),
        ("WINDOWS_L", VK_LWIN),
        ("META_L", VK_LWIN),
        ("COMMAND_L", VK_LWIN),
        ("CMD_L", VK_LWIN),
        ("SUPER_L", VK_LWIN),
        ("OS_L", VK_LWIN),
        ("WIN_R", VK_RWIN),
        ("WINDOWS_R", VK_RWIN),
        ("META_R", VK_RWIN),
        ("COMMAND_R", VK_RWIN),
        ("CMD_R", VK_RWIN),
        ("SUPER_R", VK_RWIN),
        ("OS_R", VK_RWIN),
        // 编辑与导航。
        ("ENTER", VK_RETURN),
        ("RETURN", VK_RETURN),
        ("LINE", VK_RETURN),
        ("FEED", VK_RETURN),
        ("KP_ENTER", VK_RETURN),
        ("NUMPAD_ENTER", VK_RETURN),
        ("NUMPADENTER", VK_RETURN),
        ("NUM_ENTER", VK_RETURN),
        ("NUMENTER", VK_RETURN),
        ("TAB", VK_TAB),
        ("CLEAR", VK_CLEAR),
        ("SPACE", VK_SPACE),
        ("ESC", VK_ESCAPE),
        ("ESCAPE", VK_ESCAPE),
        ("BACKSPACE", VK_BACK),
        ("DELETE", VK_DELETE),
        ("DEL", VK_DELETE),
        ("INSERT", VK_INSERT),
        ("HOME", VK_HOME),
        ("BEGIN", VK_CLEAR),
        ("END", VK_END),
        ("PRIOR", VK_PRIOR),
        ("PAGE_UP", VK_PRIOR),
        ("PAGEUP", VK_PRIOR),
        ("NEXT", VK_NEXT),
        ("PAGE_DOWN", VK_NEXT),
        ("PAGEDOWN", VK_NEXT),
        ("UP", VK_UP),
        ("ARROWUP", VK_UP),
        ("DOWN", VK_DOWN),
        ("ARROWDOWN", VK_DOWN),
        ("LEFT", VK_LEFT),
        ("ARROWLEFT", VK_LEFT),
        ("RIGHT", VK_RIGHT),
        ("ARROWRIGHT", VK_RIGHT),
        ("MENU", VK_APPS),
        ("HELP", VK_HELP),
        ("SELECT", VK_SELECT),
        ("PRINT", VK_PRINT),
        ("SYS_REQ", VK_SNAPSHOT),
        ("SYSREQ", VK_SNAPSHOT),
        ("EXECUTE", VK_EXECUTE),
        ("CANCEL", VK_CANCEL),
        ("BREAK", VK_CANCEL),
        ("MODE_SWITCH", VK_MODECHANGE),
        ("MODESWITCH", VK_MODECHANGE),
        ("SCRIPT_SWITCH", VK_MODECHANGE),
        ("PAUSE", VK_PAUSE),
        ("SCROLL_LOCK", VK_SCROLL),
        ("SCROLLLOCK", VK_SCROLL),
        ("NUM_LOCK", VK_NUMLOCK),
        ("NUMLOCK", VK_NUMLOCK),
        ("CAPS_LOCK", VK_CAPITAL),
        ("CAPSLOCK", VK_CAPITAL),
        ("SHIFT_LOCK", VK_CAPITAL),
        // 标点。名字按 US 布局。
        ("PLUS", VK_OEM_PLUS),
        ("EQUAL", VK_OEM_PLUS),
        ("EQUALS", VK_OEM_PLUS),
        ("MINUS", VK_OEM_MINUS),
        ("HYPHEN", VK_OEM_MINUS),
        ("UNDERSCORE", VK_OEM_MINUS),
        ("COMMA", VK_OEM_COMMA),
        ("LESS", VK_OEM_COMMA),
        ("PERIOD", VK_OEM_PERIOD),
        ("DOT", VK_OEM_PERIOD),
        ("FULL_STOP", VK_OEM_PERIOD),
        ("FULLSTOP", VK_OEM_PERIOD),
        ("GREATER", VK_OEM_PERIOD),
        ("SLASH", VK_OEM_2),
        ("FORWARD_SLASH", VK_OEM_2),
        ("FORWARDSLASH", VK_OEM_2),
        ("QUESTION", VK_OEM_2),
        ("SEMICOLON", VK_OEM_1),
        ("COLON", VK_OEM_1),
        ("APOSTROPHE", VK_OEM_7),
        ("QUOTE", VK_OEM_7),
        ("SINGLE_QUOTE", VK_OEM_7),
        ("SINGLEQUOTE", VK_OEM_7),
        ("DOUBLE_QUOTE", VK_OEM_7),
        ("DOUBLEQUOTE", VK_OEM_7),
        ("GRAVE", VK_OEM_3),
        ("BACKTICK", VK_OEM_3),
        ("TILDE", VK_OEM_3),
        ("BRACKETLEFT", VK_OEM_4),
        ("BRACKET_LEFT", VK_OEM_4),
        ("LEFTBRACKET", VK_OEM_4),
        ("LEFT_BRACKET", VK_OEM_4),
        ("BRACELEFT", VK_OEM_4),
        ("BRACE_LEFT", VK_OEM_4),
        ("LEFTBRACE", VK_OEM_4),
        ("LEFT_BRACE", VK_OEM_4),
        ("BRACKETRIGHT", VK_OEM_6),
        ("BRACKET_RIGHT", VK_OEM_6),
        ("RIGHTBRACKET", VK_OEM_6),
        ("RIGHT_BRACKET", VK_OEM_6),
        ("BRACERIGHT", VK_OEM_6),
        ("BRACE_RIGHT", VK_OEM_6),
        ("RIGHTBRACE", VK_OEM_6),
        ("RIGHT_BRACE", VK_OEM_6),
        ("BACKSLASH", VK_OEM_5),
        ("BACK_SLASH", VK_OEM_5),
        ("BAR", VK_OEM_5),
        ("PIPE", VK_OEM_5),
        // 小键盘符号。
        ("KP_EQUAL", VK_SEPARATOR),
        ("NUMPAD_EQUAL", VK_SEPARATOR),
        ("KP_SEPARATOR", VK_SEPARATOR),
        ("NUMPAD_SEPARATOR", VK_SEPARATOR),
        ("KP_MULTIPLY", VK_MULTIPLY),
        ("KP_STAR", VK_MULTIPLY),
        ("KP_ADD", VK_ADD),
        ("KP_PLUS", VK_ADD),
        ("KP_SUBTRACT", VK_SUBTRACT),
        ("KP_MINUS", VK_SUBTRACT),
        ("KP_DECIMAL", VK_DECIMAL),
        ("KP_PERIOD", VK_DECIMAL),
        ("KP_DOT", VK_DECIMAL),
        ("KP_DIVIDE", VK_DIVIDE),
        ("KP_SLASH", VK_DIVIDE),
        ("KP_DELETE", VK_DECIMAL),
        ("NUMPAD_DELETE", VK_DECIMAL),
        ("NUMPADDELETE", VK_DECIMAL),
    ];

    TABLE
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .map(|(_, vk)| *vk)
}

/// 解析 `"Control+Shift+a"` 形式的组合键。
///
/// 只按 `+` 切分并 trim，与 Sky 的 JS 层一致（`split("+")` 后归一化在 helper
/// 里完成）。末段是主键，前面都是修饰键。
pub fn parse_chord(spec: &str) -> Result<Keystroke> {
    let parts: Vec<&str> = spec.split('+').map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return Err(Error::Unsupported { feature: "key is required" });
    }
    let key_name = parts[parts.len() - 1];
    let key = parse_key(key_name).ok_or(Error::Unsupported {
        feature: "unsupported key",
    })?;

    let mut modifiers = Vec::with_capacity(parts.len().saturating_sub(1));
    for name in &parts[..parts.len() - 1] {
        let vk = parse_key(name).ok_or(Error::Unsupported {
            feature: "unsupported modifier",
        })?;
        // 修饰键位置上的非修饰键是调用方的错误。静默接受会变成「按住 a 再按 b」，
        // 语义完全不同。
        if !is_modifier(vk) {
            return Err(Error::Unsupported { feature: "expected a modifier" });
        }
        modifiers.push(vk);
    }
    Ok(Keystroke { modifiers, key })
}

fn is_modifier(vk: VIRTUAL_KEY) -> bool {
    matches!(vk.0, 0x11 | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0x10 | 0xA4 | 0xA5 | 0x5B | 0x5C)
}

fn normalize(name: &str) -> String {
    name.trim().to_ascii_uppercase().replace(['-', ' '], "_")
}

/// `KP_3` / `KP3` / `NUMPAD_3` / `NUM_3` 一律识别为小键盘数字。
fn numpad_digit(normalized: &str) -> Option<u8> {
    const PREFIXES: &[&str] = &["KP_", "KP", "NUMPAD_", "NUMPAD", "NUM_", "NUM"];
    for prefix in PREFIXES {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            if rest.len() == 1 {
                if let Some(d) = rest.chars().next().and_then(|c| c.to_digit(10)) {
                    return Some(d as u8);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_letters_and_digits() {
        assert_eq!(parse_key("a").map(|k| k.0), Some(65));
        assert_eq!(parse_key("7").map(|k| k.0), Some(55));
    }

    #[test]
    fn aliases_collapse() {
        assert_eq!(parse_key("ArrowDown"), parse_key("Down"));
        let page_up = parse_key("Page_Up").map(|k| k.0);
        assert_eq!(page_up, parse_key("PRIOR").map(|k| k.0));
        assert_eq!(page_up, Some(33));
    }

    #[test]
    fn numpad_forms() {
        for form in ["KP_3", "KP3", "NUMPAD_3", "NUM_3"] {
            assert_eq!(parse_key(form).map(|k| k.0), Some(99), "{form}");
        }
    }

    #[test]
    fn chord_splits_modifiers() {
        let k = parse_chord("Control+Shift+a").unwrap();
        assert_eq!(k.modifiers.len(), 2);
        assert_eq!(k.key.0, 65);
    }

    #[test]
    fn function_keys_are_bounded() {
        assert!(parse_key("F20").is_some());
        assert!(parse_key("F21").is_none());
    }
}