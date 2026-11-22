//! 覆盖层线协议。
//!
//! 与 helper 的 JSON-RPC 不同：覆盖层只是渲染器，没有方法表、没有响应，
//! 只有「往哪儿画什么」。所以用单向下行指令 + 上行事件。
//!
//! 传输复用 helper 的约定：长度前缀帧（4 字节小端长度 + UTF-8 JSON，
//! 见 `doc/03-protocol/lunacua-protocol.md`）。

use serde::{Deserialize, Serialize};

/// 下行指令：helper → 覆盖层。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    /// 按虚拟桌面尺寸重建渲染资源。窗口尺寸、DPI 变化、设备丢失后都发这个。
    Resize {
        /// 虚拟桌面左上角的屏幕坐标（多显示器时可能为负）。
        origin_x: i32,
        origin_y: i32,
        width: u32,
        height: u32,
    },
    /// 光标位置与按压状态。
    Cursor {
        /// 屏幕坐标，物理像素。
        x: i32,
        y: i32,
        #[serde(default)]
        pressed: bool,
        /// 点击波纹。`None` 表示不画。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pulse: Option<Pulse>,
    },
    /// 状态条文本。`None` 隐藏状态条。
    Pill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// 退出。
    Shutdown,
}

/// 一次点击的视觉波纹。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Pulse {
    /// 剩余时长。
    pub remaining_ms: u32,
    /// 总时长，覆盖层用来算进度。
    pub total_ms: u32,
}

/// 上行事件：覆盖层 → helper。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
    /// 初始化完成，可以接收指令。
    Ready {
        hwnd: i64,
        width: u32,
        height: u32,
    },
    /// 渲染资源丢失并已重建。helper 收到后重发最近一帧状态。
    Recreated { reason: String },
    /// 不可恢复的错误。进程随即退出。
    Failed { reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip() {
        let resize = Command::Resize {
            origin_x: -1920,
            origin_y: 0,
            width: 3840,
            height: 1080,
        };
        let text = serde_json::to_string(&resize).unwrap();
        assert!(text.contains("\"op\":\"resize\""));
        assert!(text.contains("\"originX\":-1920"));
        match serde_json::from_str(&text).unwrap() {
            Command::Resize { origin_x, .. } => assert_eq!(origin_x, -1920),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn cursor_defaults_to_unpressed_without_pulse() {
        let parsed: Command = serde_json::from_str(r#"{"op":"cursor","x":5,"y":6}"#).unwrap();
        match parsed {
            Command::Cursor { x, y, pressed, pulse } => {
                assert_eq!((x, y), (5, 6));
                assert!(!pressed);
                assert!(pulse.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn pill_can_hide() {
        let parsed: Command = serde_json::from_str(r#"{"op":"pill"}"#).unwrap();
        assert!(matches!(parsed, Command::Pill { text: None }));
    }
}