//! 桌面级坐标输入：没有目标窗口的点击、移动、滚动、拖拽。
//!
//! 方法集合与 Sky 的 `Desktop.Client`（`@oai/sky` 的 `types/Desktop.d.ts`）
//! 一一对应：
//!
//! | Sky | 这里 |
//! |---|---|
//! | `desktop_get_screenshot` | `capture_desktop`（helper 侧） |
//! | `desktop_click` / `desktop_move` / `desktop_scroll` | `click` / `move_pointer` / `scroll` |
//! | `desktop_mouse_down` / `desktop_mouse_up` | `mouse_down` / `mouse_up` |
//! | `desktop_type_text` / `desktop_press_key` / `desktop_paste` | `type_text` / `press_key` / `paste` |
//! | `desktop_cancel` / `desktop_close` | `cancel` / `close` |
//! | `drag`（`path: Point[]`） | `drag` |
//!
//! `drag_handle()` 在 Sky 里完全由客户端 JS 用 `desktop_mouse_down` →
//! `desktop_move` → `desktop_mouse_up` 拼出来，helper 没有对应方法；这里同样
//! 由 TS 侧的 `dragHandle()` 拼，不做成 helper 方法。
//!
//! 与窗口级动作的区别只有一条：**没有「这个点属于目标窗口」这层校验**。
//! 所以换成一条同样硬的前置检查——**必须先截图**。Sky 的检查是会话级的布尔
//! 标志（`get_screenshot` 成功后置位，任何输入失败后清除），这里同时保留
//! 截图 id 校验：坐标必须落在那张截图覆盖的屏幕区域里。
//!
//! Sky 的原文是 `Take a new desktop screenshot before sending input`，
//! 由客户端（`desktop_client.js`）在发请求前拦截。这里放在 helper 里，
//! 因为破坏前置条件的请求不该到达输入层。
//!
//! 坐标经 `SendInput` 的虚拟桌面绝对坐标送出，与窗口级动作走同一条通道。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};
use crate::win::input::{self, MouseButton};
use crate::win::window::Rect;

/// Sky 在缺少截图时的原文。逐字保留，便于与真实客户端对照。
pub const NEEDS_SCREENSHOT: &str = "Take a new desktop screenshot before sending input";

/// 一次桌面截图的标识。单调递增，进程内唯一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShotId(pub u64);

impl std::fmt::Display for ShotId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "desktop-{}", self.0)
    }
}

/// 桌面截图注册表。
///
/// 与窗口观察注册表分开：窗口观察绑定的是「某个窗口的树」，桌面截图绑定的是
/// 「整个虚拟桌面的一帧」。放在一起会让「桌面上点一下」意外地要求一个窗口。
pub struct Shots {
    next: AtomicU64,
    /// 只保留最近若干张：太久之前的截图与当前屏幕可能已经不同，允许模型拿它
    /// 继续点等于放弃了这条前置检查。
    recent: VecDeque<Record>,
}

/// 一张桌面截图覆盖的屏幕区域。
#[derive(Debug, Clone, Copy)]
pub struct Record {
    pub id: ShotId,
    /// 截图覆盖的屏幕矩形（逻辑像素，屏幕坐标）。
    pub area: Rect,
}

/// 保留的截图张数。取 8：一个回合里连续几次全桌面观察远达不到这个数量，
/// 而更早的截图已经没有参考价值。
const MAX_SHOTS: usize = 8;

impl Shots {
    pub fn new() -> Self {
        Shots {
            next: AtomicU64::new(1),
            recent: VecDeque::new(),
        }
    }

    pub fn clear(&mut self) {
        self.recent.clear();
    }

    /// 登记一张新的桌面截图，返回它的 id。
    pub fn record(&mut self, area: Rect) -> ShotId {
        let id = ShotId(self.next.fetch_add(1, Ordering::Relaxed));
        self.recent.push_back(Record { id, area });
        if self.recent.len() > MAX_SHOTS {
            self.recent.pop_front();
        }
        id
    }

    /// 最近一张截图。省略 `screenshotId` 时用它。
    pub fn latest(&self) -> Option<Record> {
        self.recent.back().copied()
    }

    /// 解析并校验一次桌面动作的截图 id。
    ///
    /// **强制要求**。没有截图就无法确认模型用的坐标与当前屏幕是同一套，
    /// 所以一张都没有时直接按 Sky 的原文拒绝；给了 id 就必须命中保留集。
    pub fn require(&self, raw: Option<&str>) -> Result<Record> {
        let Some(raw) = raw else {
            return match self.latest() {
                Some(record) => Ok(record),
                None => Err(Error::InvalidParams {
                    detail: NEEDS_SCREENSHOT.into(),
                }),
            };
        };
        let id = decode(raw)?;
        self.recent
            .iter()
            .find(|record| record.id == id)
            .copied()
            .ok_or(Error::InvalidParams {
                detail: format!("unknown screenshotId {raw}; take a new desktop screenshot"),
            })
    }

    /// 坐标是否落在截图覆盖的区域内。不在时拒绝——那说明模型给的点超出了
    /// 它看到的那张图。Sky 的原文是 `(<x>, <y>) is outside screenshot bounds`。
    pub fn validate_point(&self, record: &Record, x: i32, y: i32) -> Result<()> {
        let area = record.area;
        let inside = x >= area.x
            && y >= area.y
            && x < area.x + area.width
            && y < area.y + area.height;
        if inside {
            return Ok(());
        }
        Err(Error::InvalidParams {
            detail: format!("({x}, {y}) is outside screenshot bounds"),
        })
    }

    pub fn count(&self) -> usize {
        self.recent.len()
    }
}

impl Default for Shots {
    fn default() -> Self {
        Self::new()
    }
}

/// `desktop-<n>` → `ShotId`。
fn decode(raw: &str) -> Result<ShotId> {
    raw.strip_prefix("desktop-")
        .and_then(|rest| rest.parse::<u64>().ok())
        .map(ShotId)
        .ok_or(Error::InvalidParams {
            detail: format!("unknown screenshotId {raw}; take a new desktop screenshot"),
        })
}

/// 一次桌面动作的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatched {
    Sent,
    PossiblySent,
}

impl Dispatched {
    pub fn as_str(self) -> &'static str {
        match self {
            Dispatched::Sent => "sent",
            Dispatched::PossiblySent => "possibly_sent",
        }
    }
}

/// 把「输入已派发但结果不可知」当作 `PossiblySent` 上报，其余错误原样传出。
fn settle(result: Result<()>) -> Result<Dispatched> {
    result
        .map(|()| Dispatched::Sent)
        .or_else(|e| match e {
            Error::InputOutcomeUnknown { .. } => Ok(Dispatched::PossiblySent),
            other => Err(other),
        })
}

/// 在屏幕坐标处点击。
pub fn click(
    shots: &Shots,
    shot: Option<&str>,
    x: i32,
    y: i32,
    button: MouseButton,
    count: u32,
) -> Result<Dispatched> {
    if !(1..=3).contains(&count) {
        return Err(Error::InvalidParams {
            detail: "click_count must be between 1 and 3".into(),
        });
    }
    if button == MouseButton::Right && count > 1 {
        return Err(Error::Unsupported { feature: "right double click is not supported" });
    }
    let record = shots.require(shot)?;
    shots.validate_point(&record, x, y)?;
    settle(input::click_at(x, y, button, count))
}

/// 把指针移到屏幕坐标处。
pub fn move_pointer(shots: &Shots, shot: Option<&str>, x: i32, y: i32) -> Result<Dispatched> {
    let record = shots.require(shot)?;
    shots.validate_point(&record, x, y)?;
    settle(input::move_pointer(x, y))
}

/// 在屏幕坐标处滚轮。`vertical` / `horizontal` 单位是 `SendInput` 的滚轮单位，
/// 一格是 120——与 Sky 的 `120 is one wheel notch` 一致。
pub fn scroll(
    shots: &Shots,
    shot: Option<&str>,
    x: i32,
    y: i32,
    vertical: i32,
    horizontal: i32,
) -> Result<Dispatched> {
    let record = shots.require(shot)?;
    shots.validate_point(&record, x, y)?;
    settle(input::scroll_at(x, y, vertical, horizontal))
}

/// 在 `(x, y)` 处按下鼠标键并保持。与 [`mouse_up`] 配对使用。
pub fn mouse_down(
    shots: &Shots,
    shot: Option<&str>,
    x: i32,
    y: i32,
    button: MouseButton,
) -> Result<Dispatched> {
    let record = shots.require(shot)?;
    shots.validate_point(&record, x, y)?;
    settle(input::mouse_down(x, y, button))
}

/// 抬起鼠标键。位置就是当前光标位置——`mouse_down` 之后可能已经移动过。
pub fn mouse_up(button: MouseButton) -> Result<Dispatched> {
    settle(input::mouse_up(button))
}

/// 按顺序拖过一串点。
///
/// Sky 的 `drag` 就是这个形状：`path[0]` 按下，中间的点逐个移动，
/// `path[last]` 之后抬起。少于两个点时拒绝——一个点的「拖拽」没有意义。
pub fn drag(
    shots: &Shots,
    shot: Option<&str>,
    path: &[(i32, i32)],
    button: MouseButton,
) -> Result<Dispatched> {
    if path.len() < 2 {
        return Err(Error::InvalidParams {
            detail: "drag requires at least two points".into(),
        });
    }
    let record = shots.require(shot)?;
    for &(x, y) in path {
        shots.validate_point(&record, x, y)?;
    }
    let (start, rest) = path.split_first().expect("length checked");
    input::mouse_down(start.0, start.1, button)?;
    // Button-down already reached Windows. The input layer releases held buttons on error.
    rest.iter().try_for_each(|&(x, y)| input::move_pointer(x, y))
        .and_then(|()| input::mouse_up(button))
        .map(|()| Dispatched::Sent)
        .map_err(|e| Error::InputOutcomeUnknown { detail: format!("drag interrupted after button-down: {e}") })
}

/// 在桌面上按一次键。
pub fn press_key(key: &str) -> Result<Dispatched> {
    settle(input::press_key(key))
}

/// 在桌面上逐字输入文本。
pub fn type_text(text: &str) -> Result<Dispatched> {
    settle(input::type_text(text))
}

/// 通过剪贴板粘贴文本。长文本可一次性送入焦点控件。
pub fn paste(text: &str) -> Result<Dispatched> {
    settle(input::paste_text(text))
}

/// 诊断：当前保留的截图。
pub fn describe(shots: &Shots) -> Vec<(String, Rect)> {
    shots
        .recent
        .iter()
        .map(|record| (record.id.to_string(), record.area))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }
    }

    #[test]
    fn desktop_input_without_a_screenshot_is_rejected() {
        let shots = Shots::new();
        let error = shots.require(None).expect_err("must reject");
        assert!(error.message().contains(NEEDS_SCREENSHOT));
    }

    #[test]
    fn an_omitted_id_uses_the_latest_screenshot() {
        let mut shots = Shots::new();
        shots.record(area());
        let latest = shots.record(area());
        let record = shots.require(None).expect("accepted");
        assert_eq!(record.id, latest);
    }

    #[test]
    fn unknown_screenshot_id_is_rejected() {
        let shots = Shots::new();
        assert!(shots.require(Some("desktop-99")).is_err());
        assert!(shots.require(Some("nonsense")).is_err());
    }

    #[test]
    fn recorded_screenshot_is_accepted() {
        let mut shots = Shots::new();
        let id = shots.record(area());
        let record = shots.require(Some(&id.to_string())).expect("accepted");
        assert_eq!(record.area.height, 1080);
    }

    #[test]
    fn points_outside_the_shot_are_rejected() {
        let mut shots = Shots::new();
        let id = shots.record(area());
        let record = shots.require(Some(&id.to_string())).unwrap();
        assert!(shots.validate_point(&record, 0, 0).is_ok());
        assert!(shots.validate_point(&record, 1919, 1079).is_ok());
        assert!(shots.validate_point(&record, 1920, 500).is_err());
        assert!(shots.validate_point(&record, 500, 1080).is_err());
    }

    #[test]
    fn negative_origin_is_respected() {
        let mut shots = Shots::new();
        // 左侧副屏：虚拟桌面原点为负。
        let id = shots.record(Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        });
        let record = shots.require(Some(&id.to_string())).unwrap();
        assert!(shots.validate_point(&record, -1920, 10).is_ok());
        assert!(shots.validate_point(&record, -1, 10).is_ok());
        assert!(shots.validate_point(&record, 0, 10).is_err());
    }

    #[test]
    fn old_screenshots_are_evicted() {
        let mut shots = Shots::new();
        let first = shots.record(area());
        for _ in 0..MAX_SHOTS {
            shots.record(area());
        }
        assert!(shots.require(Some(&first.to_string())).is_err());
        assert_eq!(shots.count(), MAX_SHOTS);
    }

    #[test]
    fn click_count_is_bounded() {
        let mut shots = Shots::new();
        shots.record(area());
        let error = click(&shots, None, 10, 10, MouseButton::Left, 0).expect_err("reject");
        assert!(error.message().contains("click_count must be between 1 and 3"));
        let error = click(&shots, None, 10, 10, MouseButton::Left, 4).expect_err("reject");
        assert!(error.message().contains("click_count must be between 1 and 3"));
    }

    #[test]
    fn drag_needs_two_points() {
        let mut shots = Shots::new();
        shots.record(area());
        let error = drag(&shots, None, &[(10, 10)], MouseButton::Left).expect_err("reject");
        assert!(error.message().contains("drag requires at least two points"));
    }

    #[test]
    fn drag_rejects_a_path_leaving_the_screenshot() {
        let mut shots = Shots::new();
        shots.record(area());
        let error = drag(
            &shots,
            None,
            &[(10, 10), (5000, 10)],
            MouseButton::Left,
        )
        .expect_err("reject");
        assert!(error.message().contains("outside screenshot bounds"));
    }

    #[test]
    fn button_names_round_trip() {
        assert_eq!(MouseButton::Left.as_str(), "left");
        assert_eq!(MouseButton::Middle.as_str(), "middle");
        assert_eq!(Dispatched::PossiblySent.as_str(), "possibly_sent");
    }
}
