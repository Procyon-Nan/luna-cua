//! 桌面级坐标输入：没有目标窗口的点击、移动、滚动、拖拽。
//!
//! 点击、移动、滚动与拖动共享桌面截图记录。拖动句柄由客户端组合鼠标按下、移动和释放操作。
//!
//! 指针操作校验点是否落在桌面截图覆盖的屏幕区域；键盘和粘贴直接操作当前焦点。
//!
//! 坐标经 `SendInput` 的虚拟桌面绝对坐标送出，与窗口级动作走同一条通道。

use std::collections::VecDeque;

use crate::error::{Error, Result};
use crate::win::input::{self, MouseButton};
use crate::win::window::Rect;
use crate::win::registry::RecordedScreenshot;

/// 缺少桌面截图时返回的诊断。
pub const NEEDS_SCREENSHOT: &str = "Take a new desktop screenshot before sending input";

/// 桌面截图注册表。
///
/// 每条桌面截图记录保存捕获区域和像素尺寸，独立于窗口观察。
#[derive(Default)]
pub struct Shots {
    serial: u64,
    recent: VecDeque<RecordedScreenshot>,
}

impl RecordedScreenshot {
    /// 旧 SDK 的嵌套 point 已经是物理屏幕坐标。
    pub fn physical_point(&self, x: i32, y: i32) -> Result<(i32, i32)> {
        if self.source.contains(x, y) {
            Ok((x, y))
        } else {
            Err(Error::InvalidParams { detail: format!("({x}, {y}) is outside screenshot bounds") })
        }
    }
}

const MAX_SHOTS: usize = 8;

impl Shots {
    pub fn clear(&mut self) {
        self.recent.clear();
    }

    /// 登记一张新的桌面截图，返回它的 id。
    pub fn record(&mut self, source: Rect, width: u32, height: u32) -> String {
        self.serial += 1;
        let id = format!("desktop-{}", self.serial);
        if self.recent.len() == MAX_SHOTS {
            self.recent.pop_front();
        }
        self.recent.push_back(RecordedScreenshot { id: id.clone(), source, width, height });
        id
    }

    /// 平铺坐标使用最新截图；物理坐标也可引用之前的截图。
    pub fn require(&self, id: Option<&str>) -> Result<&RecordedScreenshot> {
        match id {
            None => self.recent.back().ok_or_else(|| Error::InvalidParams { detail: NEEDS_SCREENSHOT.into() }),
            Some(id) => self.recent.iter().find(|shot| shot.id == id).ok_or_else(|| Error::InvalidParams {
                detail: format!("unknown screenshotId {id}; take a new desktop screenshot"),
            }),
        }
    }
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

fn check_point(x: i32, y: i32) -> Result<()> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
    let point = POINT { x, y };
    if unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_invalid() {
        return Err(Error::InvalidParams { detail: format!("({x}, {y}) is outside all displays") });
    }
    let window = unsafe { WindowFromPoint(point) };
    if window.is_invalid() { return Err(Error::ObservationInvalidated { reason: "no window at target" }); }
    input::ensure_input_allowed(super::process::pid_of_window(window))
}

/// 在屏幕坐标处点击。
pub fn click(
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
    check_point(x, y)?;
    settle(input::click_at(x, y, button, count))
}

/// 把指针移到屏幕坐标处。
pub fn move_pointer(x: i32, y: i32) -> Result<Dispatched> {
    if let Err(e) = check_point(x, y) {
        input::release_buttons()?;
        return Err(e);
    }
    input::move_pointer(x, y).map(|()| Dispatched::Sent)
}

/// 在屏幕坐标处滚轮。`vertical` / `horizontal` 单位是 `SendInput` 的滚轮单位，
/// 一格滚轮对应 120 单位。
pub fn scroll(
    x: i32,
    y: i32,
    vertical: i32,
    horizontal: i32,
) -> Result<Dispatched> {
    check_point(x, y)?;
    settle(input::scroll_at(x, y, vertical, horizontal))
}

/// 在 `(x, y)` 处按下鼠标键并保持。与 [`mouse_up`] 配对使用。
pub fn mouse_down(
    x: i32,
    y: i32,
    button: MouseButton,
) -> Result<Dispatched> {
    check_point(x, y)?;
    input::mouse_down(x, y, button).map(|()| Dispatched::Sent)
}

/// 在当前指针位置释放鼠标键。
pub fn mouse_up(button: MouseButton) -> Result<Dispatched> {
    settle(input::mouse_up(button))
}

/// 按顺序拖过一串点。
///
/// 在路径起点按下鼠标键，依次移动到各点，并在终点释放。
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
        record.physical_point(x, y)?;
        check_point(x, y)?;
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
    input::type_text(text).map(|()| Dispatched::Sent)
}

/// 通过剪贴板粘贴文本。长文本可一次性送入焦点控件。
pub fn paste(text: &str) -> Result<Dispatched> {
    input::paste_text(text).map(|()| Dispatched::Sent)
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
        let shots = Shots::default();
        let error = shots.require(None).expect_err("must reject");
        assert!(error.message().contains(NEEDS_SCREENSHOT));
    }

    #[test]
    fn an_omitted_id_uses_the_latest_screenshot() {
        let mut shots = Shots::default();
        shots.record(area(), 1920, 1080);
        let latest = shots.record(area(), 1920, 1080);
        let record = shots.require(None).expect("accepted");
        assert_eq!(record.id, latest);
    }

    #[test]
    fn unknown_screenshot_id_is_rejected() {
        let shots = Shots::default();
        assert!(shots.require(Some("desktop-99")).is_err());
        assert!(shots.require(Some("nonsense")).is_err());
    }

    #[test]
    fn recorded_screenshot_is_accepted() {
        let mut shots = Shots::default();
        let id = shots.record(area(), 1920, 1080);
        let record = shots.require(Some(&id)).expect("accepted");
        assert_eq!(record.source.height, 1080);
    }

    #[test]
    fn points_outside_the_shot_are_rejected() {
        let mut shots = Shots::default();
        let id = shots.record(area(), 1920, 1080);
        let record = shots.require(Some(&id)).unwrap();
        assert!(record.physical_point(0, 0).is_ok());
        assert!(record.physical_point(1919, 1079).is_ok());
        assert!(record.physical_point(1920, 500).is_err());
        assert!(record.physical_point(500, 1080).is_err());
    }

    #[test]
    fn negative_origin_is_respected() {
        let mut shots = Shots::default();
        // 左侧副屏：虚拟桌面原点为负。
        let id = shots.record(Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        }, 1920, 1080);
        let record = shots.require(Some(&id)).unwrap();
        assert!(record.physical_point(-1920, 10).is_ok());
        assert!(record.physical_point(-1, 10).is_ok());
        assert!(record.physical_point(0, 10).is_err());
    }

    #[test]
    fn old_screenshots_are_evicted() {
        let mut shots = Shots::default();
        let first = shots.record(area(), 1920, 1080);
        for _ in 0..MAX_SHOTS {
            shots.record(area(), 1920, 1080);
        }
        assert!(shots.require(Some(&first)).is_err());
        assert_eq!(shots.recent.len(), MAX_SHOTS);
    }

    #[test]
    fn click_count_is_bounded() {
        let error = click(10, 10, MouseButton::Left, 0).expect_err("reject");
        assert!(error.message().contains("click_count must be between 1 and 3"));
        let error = click(10, 10, MouseButton::Left, 4).expect_err("reject");
        assert!(error.message().contains("click_count must be between 1 and 3"));
    }

    #[test]
    fn drag_needs_two_points() {
        let mut shots = Shots::default();
        shots.record(area(), 1920, 1080);
        let error = drag(&shots, None, &[(10, 10)], MouseButton::Left).expect_err("reject");
        assert!(error.message().contains("drag requires at least two points"));
    }

    #[test]
    fn drag_rejects_a_path_leaving_the_screenshot() {
        let mut shots = Shots::default();
        shots.record(area(), 1920, 1080);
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
