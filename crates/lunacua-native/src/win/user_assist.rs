//! `UserAssist` 使用统计：每个应用被启动过多少次、最后一次是什么时候。
//!
//! 注册表位置（HKCU，当前用户）：
//!
//! ```text
//! Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{<GUID>}\Count
//! ```
//!
//! 值名是**ROT13 编码**的路径或 GUID，值是 72 字节（Vista 起）的二进制块：
//!
//! | 偏移 | 含义 |
//! |---|---|
//! | 0 | 会话计数（每次登录清零） |
//! | 4 | 启动次数（累计） |
//! | 8 | 会话标记（每次登录置 1，登录后清零） |
//! | 60 | 最后一次使用的 FILETIME（UTC，100 纳秒） |
//!
//! Vista 之前的格式只有 16 字节，前 4 字节是计数，没有时间戳。两种都读。
//!
//! 用途是排序：把「用户常用的」排在前面，给模型一个合理的默认候选。Sky 的
//! `list_apps` 返回 `lastUsedDate` 与 `useCount`，数据源就是这里。

use std::collections::HashMap;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, REG_BINARY, REG_VALUE_TYPE,
};

/// 一个应用的使用记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// 累计启动次数。
    pub count: u32,
    /// 最后一次使用的 FILETIME（Windows 纪元，UTC）。旧格式没有这一项。
    pub last_used: Option<u64>,
}

/// 统计表的键：ROT13 解码后的**小写**路径或标识。
///
/// 解码后的值名有两种形态：完整路径（`C:\...\notepad.exe`）或 GUID 包裹的
/// AUMID（`{GUID}\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`）。调用方按
/// 「executable 的完整路径」或「AUMID」查这张表。
pub type UsageTable = HashMap<String, Usage>;

/// 读当前用户的 `UserAssist` 统计。
///
/// 读不到时返回空表：统计只用来排序，缺失不该让应用目录失败。
pub fn read() -> UsageTable {
    let mut table = UsageTable::new();
    for guid in assist_guids() {
        read_count_key(&guid, &mut table);
    }
    table
}

/// `UserAssist` 下的每个 GUID 子键代表一类来源（开始菜单、桌面、UWP 等）。
/// 全部读，不做分类——同一应用可能出现在多个类别里，取较大值。
fn assist_guids() -> Vec<String> {
    const ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist";
    let mut out = Vec::new();
    let root = wide(ROOT);
    // SAFETY: 键句柄在函数返回前关闭；缓冲区与传入容量一致。
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(root.as_ptr()), None, KEY_READ, &mut key)
            != ERROR_SUCCESS
        {
            return out;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 64];
            let mut name_len = name.len() as u32;
            if RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            ) != ERROR_SUCCESS
            {
                break;
            }
            index += 1;
            out.push(String::from_utf16_lossy(&name[..name_len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// `UserAssist` 里的内部计数键，不是应用。它们以 `UEME_` 开头
/// （例如 `UEME_CTLSESSION`、`UEME_CTLCUACOUNT`）。
fn is_internal(label: &str) -> bool {
    label.starts_with("ueme_")
}

fn read_count_key(guid: &str, table: &mut UsageTable) {
    let path = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist\\{guid}\\Count"
    );
    let path = wide(&path);
    // SAFETY: 键句柄在函数返回前关闭；缓冲区与传入容量一致。
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key)
            != ERROR_SUCCESS
        {
            return;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 1024];
            let mut name_len = name.len() as u32;
            // 这里只取名字，不取类型：`RegEnumValueW` 的类型参数是裸 `u32`，
            // 下面的 `RegQueryValueExW` 会重新读出真正的类型。
            let mut size = 0u32;
            let status = RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                Some(&mut size),
            );
            index += 1;
            if status != ERROR_SUCCESS {
                break;
            }
            if size == 0 || size > 4096 {
                continue;
            }
            let mut buffer = vec![0u8; size as usize];
            let mut kind = REG_VALUE_TYPE(REG_BINARY.0);
            if RegQueryValueExW(
                key,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut kind),
                Some(buffer.as_mut_ptr()),
                Some(&mut size),
            ) != ERROR_SUCCESS
            {
                continue;
            }
            buffer.truncate(size as usize);
            let Some(usage) = parse_value(&buffer) else {
                continue;
            };
            let Some(label) = decode_name(&name[..name_len as usize]) else {
                continue;
            };
            if is_internal(&label) {
                continue;
            }
            // 同一应用在多个类别里出现时取较大计数与较新的时间。
            table
                .entry(label)
                .and_modify(|existing| {
                    existing.count = existing.count.max(usage.count);
                    existing.last_used = match (existing.last_used, usage.last_used) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                })
                .or_insert(usage);
        }
        let _ = RegCloseKey(key);
    }
}

/// 解析一个 `Count` 值。
///
/// 两种长度：
/// - 72 字节（Vista+）：`[0..4]` 会话计数，`[4..8]` 累计次数，`[60..68]` FILETIME
/// - 16 字节（XP）：`[0..4]` 累计次数，无时间戳
fn parse_value(buffer: &[u8]) -> Option<Usage> {
    if buffer.len() >= 72 {
        let count = u32::from_le_bytes(buffer[4..8].try_into().ok()?);
        let filetime = u64::from_le_bytes(buffer[60..68].try_into().ok()?);
        // FILETIME 为 0 表示从未记录过时间。
        let last_used = (filetime != 0).then_some(filetime);
        return Some(Usage { count, last_used });
    }
    if buffer.len() >= 16 {
        let count = u32::from_le_bytes(buffer[4..8].try_into().ok()?);
        return Some(Usage {
            count,
            last_used: None,
        });
    }
    None
}

/// ROT13 解码值名，转小写，并去掉 `{GUID}\` 前缀。
///
/// Windows 存的是 ROT13 编码的 UTF-16 字符串；`{GUID}` 包裹的条目真实标识在
/// 花括号之后。
fn decode_name(raw: &[u16]) -> Option<String> {
    // 值名以 NUL 结尾；`RegEnumValueW` 返回的 `name_len` 不含 NUL。
    let text: String = raw
        .iter()
        .copied()
        .take_while(|&unit| unit != 0)
        .map(|unit| {
            char::from_u32(unit as u32)
                .map(rot13)
                .unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let label = match trimmed.strip_prefix('{') {
        Some(rest) => rest
            .split_once('}')
            .map(|(_, tail)| tail.trim_start_matches('\\'))
            .unwrap_or(trimmed),
        None => trimmed,
    };
    if label.is_empty() {
        return None;
    }
    Some(label.to_lowercase())
}

/// ROT13：只动 ASCII 字母。`UserAssist` 用这个把路径伪装成不可直接搜索的形式，
/// 不是加密。
fn rot13(c: char) -> char {
    match c {
        'a'..='z' => char::from_u32((c as u32 - b'a' as u32 + 13) % 26 + b'a' as u32)
            .unwrap_or(c),
        'A'..='Z' => char::from_u32((c as u32 - b'A' as u32 + 13) % 26 + b'A' as u32)
            .unwrap_or(c),
        _ => c,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 把 FILETIME 换成 Unix 秒。用于序列化给上层。
pub fn filetime_to_unix(filetime: u64) -> Option<i64> {
    // 1601-01-01 到 1970-01-01 之间有 11644473600 秒。
    const EPOCH_DIFFERENCE_SECS: u64 = 11_644_473_600;
    let seconds = filetime / 10_000_000;
    if seconds < EPOCH_DIFFERENCE_SECS {
        return None;
    }
    i64::try_from(seconds - EPOCH_DIFFERENCE_SECS).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rot13_round_trips() {
        let encoded: String = "C:\\Windows\\notepad.exe".chars().map(rot13).collect();
        assert_eq!(encoded, "P:\\Jvaqbjf\\abgrcnq.rkr");
        let decoded: String = encoded.chars().map(rot13).collect();
        assert_eq!(decoded, "C:\\Windows\\notepad.exe");
    }

    #[test]
    fn guid_prefix_is_stripped_and_lowercased() {
        let raw: Vec<u16> = "{ZC1A2B3C-0000-0000-0000-000000000000}\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
            .encode_utf16()
            .collect();
        // ROT13 编码的 `{GUID}\AUMID` 在这里用原文验证解析逻辑：
        // `decode_name` 先 ROT13 再剥前缀，所以输入要先反向编码。
        let encoded: Vec<u16> = raw.iter().copied().map(|u| rot13(char::from_u32(u as u32).unwrap()) as u16).collect();
        let decoded = decode_name(&encoded).expect("decoded");
        assert_eq!(decoded, "microsoft.windowscalculator_8wekyb3d8bbwe!app");
    }

    #[test]
    fn internal_counters_are_filtered() {
        assert!(is_internal("ueme_ctlsession"));
        assert!(is_internal("ueme_ctlcuacount:ctor"));
        assert!(!is_internal("c:\\windows\\notepad.exe"));
        assert!(!is_internal("microsoft.sechealthui_8wekyb3d8bbwe!sechealthui"));
    }

    #[test]
    fn vista_value_parses_count_and_time() {
        let mut buffer = vec![0u8; 72];
        buffer[4..8].copy_from_slice(&7u32.to_le_bytes());
        let filetime = 132_000_000_000_000_000u64;
        buffer[60..68].copy_from_slice(&filetime.to_le_bytes());
        let usage = parse_value(&buffer).expect("usage");
        assert_eq!(usage.count, 7);
        assert_eq!(usage.last_used, Some(filetime));
    }

    #[test]
    fn xp_value_has_no_timestamp() {
        let mut buffer = vec![0u8; 16];
        buffer[4..8].copy_from_slice(&3u32.to_le_bytes());
        let usage = parse_value(&buffer).expect("usage");
        assert_eq!(usage.count, 3);
        assert_eq!(usage.last_used, None);
    }

    #[test]
    fn zero_filetime_is_no_timestamp() {
        let buffer = vec![0u8; 72];
        let usage = parse_value(&buffer).expect("usage");
        assert_eq!(usage.last_used, None);
    }

    #[test]
    fn filetime_converts_to_unix_seconds() {
        // 2024-01-01T00:00:00Z
        assert_eq!(filetime_to_unix(133_485_408_000_000_000), Some(1_704_067_200));
        assert_eq!(filetime_to_unix(0), None);
    }
}