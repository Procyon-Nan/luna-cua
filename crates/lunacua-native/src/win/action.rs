//! 动作阶梯：把「模型意图」变成一次真实的 OS 调用，并给出可信的回执。
//!
//! 三条设计约束直接来自取证（见 `doc/01-reference/sky-helper-internals.md`）：
//!
//! 1. **坐标类动作前必须复核窗口几何**。Sky 的文案 `window bounds changed
//!    before coordinate input` 是这条规则的证据：旧坐标在新几何下会落到别的
//!    元素上，而 `SendInput` 不会报错。
//! 2. **点击前用 `WindowFromPoint` 确认那个点属于目标窗口**。否则点击的是用户
//!    刚弹出的开始菜单或通知。对应文案 `(<x>, <y>) is over <app>, not target
//!    window`。
//! 3. **`dispatched` 在调用 OS API 的那一刻确定**。它不是一个事后推断的字段：
//!    `SendInput` 返回的事件数与请求数不等时，只能是 `PossiblySent`。
//!
//! 通道选择（`route`）：能用 UIA pattern 就不用物理输入。`set_value` 与
//! `perform_secondary_action` 本身只有 pattern 通道；`click` 走物理输入——
//! Sky 的二进制里 `InvokePattern` 出现 0 次，它是靠元素坐标点击的，我们保持
//! 同样的行为，因为 `InvokePattern` 在没有 provider 支持的应用上会静默无效。

use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{WindowFromPoint, GetAncestor, GA_ROOT};

use crate::error::{Error, Result};
use crate::win::input::{self, MouseButton};
use crate::win::keys;
use crate::win::process;
use crate::win::registry::{ElementEntry, ObservationId, Registry};
use crate::win::tree::ScrollDirection;
use crate::win::uia::Uia;
use crate::win::window::{self, Rect, WindowId};

/// 输入实际走的通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// UIA pattern（`Invoke` / `Value` / `ExpandCollapse` / `Scroll`）。
    UiaPattern,
    /// `SendInput` 物理输入（鼠标或键盘）。
    SendInput,
    /// 剪贴板 + `Ctrl+V`。
    Clipboard,
}

impl Route {
    pub fn as_str(self) -> &'static str {
        match self {
            Route::UiaPattern => "uia_pattern",
            Route::SendInput => "send_input",
            Route::Clipboard => "clipboard",
        }
    }
}

/// 动作是否已经生效。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatched {
    /// 已确认投递。
    Sent,
    /// 已尝试投递，但结果不可知。调用方必须重新观察，不能重试。
    PossiblySent,
    /// 确认没有投递。
    NotSent,
}

impl Dispatched {
    pub fn as_str(self) -> &'static str {
        match self {
            Dispatched::Sent => "sent",
            Dispatched::PossiblySent => "possibly_sent",
            Dispatched::NotSent => "not_sent",
        }
    }
}

/// 一次派发的事实：在调用 OS 输入 API 的那一刻确定。
#[derive(Debug, Clone, Copy)]
pub struct DispatchInfo {
    /// `click` / `type` / `key` / `scroll` / `drag` / `setValue` / `secondaryAction`
    pub kind: &'static str,
    pub route: Route,
    /// 屏幕坐标（物理像素）。键盘类动作为 None。
    pub point: Option<(i32, i32)>,
}

/// 派发观察者。展示层与协议层通过它拿到「刚刚发生了什么」。
///
/// 之所以是 trait 而不是回调闭包：调用点在动作函数内部、OS 调用之前，
/// 必须同步、不能重入、不能失败。trait 让这三点在类型上成立。
pub trait Observer {
    fn dispatch(&mut self, info: DispatchInfo);
}

/// 不需要事件时的空实现。
pub struct NoopObserver;

impl Observer for NoopObserver {
    fn dispatch(&mut self, _info: DispatchInfo) {}
}

/// 动作回执。
#[derive(Debug, Clone)]
pub struct Receipt {
    pub dispatched: Dispatched,
    pub route: Route,
    pub elapsed_ms: u64,
    /// 需要模型知道的副作用，例如「为派发输入抢占了前台」。
    pub warning: Option<String>,
}

/// 一次动作的上下文：已校验的窗口与观察。
pub struct Target {
    pub window: WindowId,
    pub hwnd: HWND,
    pub bounds: Rect,
    pub observation: ObservationId,
}

/// 校验并按身份重新解析窗口。
///
/// 三步缺一不可：登记表校验（观察是否最新）→ 窗口身份复核（句柄是否被复用）
/// → 几何复核（坐标是否还有效）。
pub fn prepare(
    registry: &Registry,
    id: WindowId,
    observation: ObservationId,
) -> Result<Target> {
    let observation = registry.validate(id, observation)?;
    let info = window::resolve(id)?;
    if info.bounds != observation.window_bounds {
        return Err(Error::WindowBoundsChanged);
    }
    Ok(Target {
        window: id,
        hwnd: HWND(id.hwnd as *mut _),
        bounds: info.bounds,
        observation: observation.id,
    })
}

impl Target {
    /// 元素在屏幕上的中心点。动作派发前不做坐标缓存，每次都重新读实时边界。
    ///
    /// 用实时边界而不是观察时的缓存边界：观察之后键盘焦点、列表滚动等都可能
    /// 改变元素位置，而 `SendInput` 只认屏幕坐标。
    fn element_point(&self, element: &ElementEntry, uia: &mut Uia) -> Result<(i32, i32)> {
        let bounds = uia.element_rect(self.hwnd, &element.path, &element.runtime_id)?;
        if !bounds.is_valid() {
            return Err(Error::ElementHasNoBounds { element: element.id });
        }
        Ok((bounds.x + bounds.width / 2, bounds.y + bounds.height / 2))
    }

    /// 窗口相对坐标 → 屏幕坐标，并校验该点在窗口内。
    fn window_point(&self, x: i32, y: i32) -> Result<(i32, i32)> {
        if x < 0 || y < 0 || x >= self.bounds.width || y >= self.bounds.height {
            return Err(Error::PointOutsideTarget {
                x,
                y,
                actual: format!(
                    "outside window bounds {{ originX: 0, originY: 0, width: {}, height: {} }}",
                    self.bounds.width, self.bounds.height
                ),
            });
        }
        Ok(self.bounds.to_screen(x, y))
    }
}

/// 校验屏幕坐标点确实落在目标窗口上。
///
/// 这是「显示位置 = 投递位置」的运行时保证：覆盖层显示光标在 (x,y)，实际点击
/// 也在 (x,y)，且那个点确实属于目标窗口。
///
/// 同进程可同时有多个顶层窗口。只承认此窗口或其子窗口的命中。
fn ensure_point_belongs(target: &Target, screen_x: i32, screen_y: i32) -> Result<()> {
    let hit = unsafe { WindowFromPoint(POINT { x: screen_x, y: screen_y }) };
    if !hit.is_invalid() && root_of(hit) == root_of(target.hwnd) {
        return Ok(());
    }
    Err(Error::PointOutsideTarget {
        x: screen_x, y: screen_y,
        actual: if hit.is_invalid() { "no target window".into() } else {
            process::process_name_of_pid(process::pid_of_window(hit))
        },
    })
}

// The reader invalidates earlier frames even while the dispatcher is inside a drag or UIA call.
static INPUT_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
thread_local! { static FRAME_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }

pub fn stop_observed_input() -> u64 {
    INPUT_EPOCH.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1
}

pub fn begin_input_frame(epoch: u64) {
    FRAME_EPOCH.set(epoch);
}

pub(super) fn ensure_input_frame() -> Result<()> {
    if FRAME_EPOCH.get() != INPUT_EPOCH.load(std::sync::atomic::Ordering::Acquire) {
        return Err(Error::ObservationInvalidated { reason: "desktop session is closing" });
    }
    Ok(())
}

pub fn ensure_foreground(hwnd: HWND) -> Result<()> {
    ensure_input_frame()?;
    let foreground = input::foreground_window();
    if foreground.is_invalid() || root_of(foreground) != root_of(hwnd) {
        return Err(Error::ForegroundChanged);
    }
    Ok(())
}

fn root_of(hwnd: HWND) -> HWND {
    // SAFETY: 纯查询。
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.is_invalid() { hwnd } else { root }
}

/// 激活目标窗口，确认完整性级别允许输入。
///
/// 返回的 `warning` 在「目标原本不在前台」时非空——这是模型应该知道的副作用：
/// 用户的输入焦点被抢走了。
fn bring_to_front(target: &Target) -> Result<Option<String>> {
    window::input_desktop_state()?;
    input::ensure_input_allowed(target.window.pid)?;
    let was_foreground = input::foreground_window() == target.hwnd;
    input::activate(target.hwnd)?;
    Ok(if was_foreground {
        None
    } else {
        Some("the target window was activated and now holds the foreground".into())
    })
}

// ------------------------------------------------------------------ click

/// 点击一个元素（走物理输入）。
pub fn click_element(
    uia: &mut Uia,
    target: &Target,
    element: &ElementEntry,
    button: MouseButton,
    count: u32,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let point = target.element_point(element, uia)?;
    click_point(target, point, button, count, observer)
}

/// 在已解析的屏幕物理像素处点击。输入前再次确认前台、窗口边界和实际命中窗口。
pub fn click_point(
    target: &Target,
    point: (i32, i32),
    button: MouseButton,
    count: u32,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    if button == MouseButton::Right && count > 1 {
        return Err(Error::Unsupported {
            feature: "right double click is not supported",
        });
    }
    let started = Instant::now();
    let (x, y) = point;
    guard_pointer(target, point)?;
    observer.dispatch(DispatchInfo {
        kind: "click",
        route: Route::SendInput,
        point: Some((x, y)),
    });
    finish(started, Route::SendInput, input::click_at(x, y, button, count), None)
}

fn guard_pointer(target: &Target, (x, y): (i32, i32)) -> Result<()> {
    window::input_desktop_state()?;
    input::ensure_input_allowed(target.window.pid)?;
    let current = window::resolve(target.window)?;
    if current.bounds != target.bounds { return Err(Error::WindowBoundsChanged); }
    if !current.bounds.contains(x, y) {
        return Err(Error::PointOutsideTarget { x, y, actual: "outside target window".into() });
    }
    ensure_foreground(target.hwnd)?;
    ensure_point_belongs(target, x, y)
}

/// Scroll at the observed image point. Both wheel axes and the move form one SendInput batch.
pub fn scroll_point(target: &Target, point: (i32, i32), wheel: (i32, i32), observer: &mut dyn Observer) -> Result<Receipt> {
    let started = Instant::now();
    guard_pointer(target, point)?;
    observer.dispatch(DispatchInfo { kind: "scroll", route: Route::SendInput, point: Some(point) });
    finish(started, Route::SendInput, input::scroll_at(point.0, point.1, wheel.1, wheel.0), None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragStep { Down, Move, Up }

/// 起点与整条路径预检通过后才按下；中途终止只松开本执行器持有的按键。
pub fn drag_path(target: &Target, path: &[(i32, i32)], observer: &mut dyn Observer) -> Result<(Receipt, bool)> {
    guarded_drag(path, |(x, y)| ensure_point_belongs(target, x, y), |p| guard_pointer(target, p), |step, (x, y)| match step {
        DragStep::Down => {
            observer.dispatch(DispatchInfo { kind: "drag", route: Route::SendInput, point: Some((x, y)) });
            input::mouse_down(x, y, MouseButton::Left)
        }
        DragStep::Move => input::move_pointer(x, y),
        DragStep::Up => input::mouse_up_at(x, y, MouseButton::Left),
    }, input::release_buttons)
}

fn guarded_drag(
    path: &[(i32, i32)],
    hit_test: impl Fn((i32, i32)) -> Result<()>,
    mut check: impl FnMut((i32, i32)) -> Result<()>,
    mut send: impl FnMut(DragStep, (i32, i32)) -> Result<()>,
    release: impl FnOnce() -> Result<()>,
) -> Result<(Receipt, bool)> {
    let started = Instant::now();
    let [start, middle @ .., end] = path else {
        return Err(Error::InvalidParams { detail: "drag requires at least two points".into() });
    };
    for point in &path[1..] { hit_test(*point)?; }
    check(*start)?;
    let result = (|| {
        send(DragStep::Down, *start)?;
        for point in middle {
            check(*point)?;
            send(DragStep::Move, *point)?;
        }
        check(*end)?;
        send(DragStep::Up, *end)
    })();
    let (dispatched, warning, focus_changed) = match result {
        Ok(()) => (Dispatched::Sent, None, false),
        Err(err) => {
            let mut warning = err.message();
            if let Err(cleanup) = release() {
                warning.push_str(&format!("; button cleanup failed: {cleanup}"));
            }
            (Dispatched::PossiblySent, Some(warning), matches!(err, Error::ForegroundChanged))
        }
    };
    Ok((Receipt { dispatched, route: Route::SendInput, elapsed_ms: started.elapsed().as_millis() as u64, warning }, focus_changed))
}

// ------------------------------------------------------------------ keyboard

pub enum ViewKeyboard<'a> { Text(&'a str), Press(&'a str) }

fn window_key(spec: &str) -> Result<keys::Keystroke> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let stroke = keys::parse_chord(spec)?;
    // Only editing/navigation gestures. System shortcuts and application launch keys cannot be window-bound.
    let nav = [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT];
    let allowed = match stroke.modifiers.as_slice() {
        [] => nav.contains(&stroke.key) || [VK_RETURN, VK_ESCAPE, VK_TAB, VK_SPACE, VK_BACK, VK_DELETE].contains(&stroke.key),
        [m] if [VK_SHIFT, VK_LSHIFT, VK_RSHIFT].contains(m) => nav.contains(&stroke.key) || stroke.key == VK_TAB,
        [m] if [VK_CONTROL, VK_LCONTROL, VK_RCONTROL].contains(m) =>
            nav.contains(&stroke.key) || [VK_BACK, VK_DELETE, VIRTUAL_KEY(b'A' as u16)].contains(&stroke.key),
        _ => false,
    };
    if allowed { Ok(stroke) } else { Err(Error::Unsupported { feature: "key is not a window-local navigation or editing key" }) }
}

fn check_keyboard(target: &Target, uia: &mut Uia, expected: &crate::win::tree::KeyboardFocus,
    key: Option<windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY>) -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN};
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    window::input_desktop_state()?;
    input::ensure_input_allowed(target.window.pid)?;
    ensure_foreground(target.hwnd)?;
    if uia.keyboard_focus(target.hwnd)?.as_ref() != Some(expected) { return Err(Error::KeyboardFocusChanged); }
    // UIA runs out of process. Recheck native focus/modifiers immediately before SendInput.
    let mut gui = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if unsafe { GetGUIThreadInfo(0, &mut gui) }.is_err() || gui.hwndFocus.is_invalid() || root_of(gui.hwndFocus) != target.hwnd
        || gui.flags.0 & 0x1e != 0  // menu, popup, system-menu, or move/size loop
        || [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().chain(key)
            .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0) { return Err(Error::KeyboardFocusChanged); }
    ensure_foreground(target.hwnd)
}

pub fn view_keyboard(target: &Target, uia: &mut Uia, expected: crate::win::tree::KeyboardFocus,
    action: ViewKeyboard<'_>, observer: &mut dyn Observer) -> Result<Receipt> {
    let started = Instant::now();
    let kind = match action { ViewKeyboard::Text(_) => "type", ViewKeyboard::Press(_) => "key" };
    let mut notify = || observer.dispatch(DispatchInfo { kind, route: Route::SendInput, point: None });
    let result = match action {
        ViewKeyboard::Press(spec) => {
            let stroke = window_key(spec)?;
            check_keyboard(target, uia, &expected, Some(stroke.key))?;
            notify();
            stroke.press()
        }
        ViewKeyboard::Text(text) => {
            if text.is_empty() || text.chars().any(char::is_control) || text.chars().count() > 256 {
                return Err(Error::InvalidParams { detail: "type accepts 1 to 256 printable characters; use press for control keys".into() });
            }
            if !expected.edit.as_ref().is_some_and(|edit| edit.writable) {
                return Err(Error::Unsupported { feature: "focused element does not expose a writable text selection" });
            }
            type_characters(expected, text, |expected, ch, first| {
                if !first { std::thread::sleep(std::time::Duration::from_millis(input::TYPE_CHAR_GAP_MS)); }
                check_keyboard(target, uia, expected, None)?;
                if started.elapsed() >= std::time::Duration::from_secs(10) {
                    return Err(Error::Timeout { op: "view.type", ms: 10_000 });
                }
                if first { notify(); }
                input::send_character(ch)
            })
        }
    };
    result?;
    finish(started, Route::SendInput, Ok(()), None)
}

/// Advance only the expected caret after each accepted character. Before the next send
/// the live provider must expose the resulting text and caret, including replacement of a selection.
fn type_characters(mut expected: crate::win::tree::KeyboardFocus, text: &str,
    mut send: impl FnMut(&crate::win::tree::KeyboardFocus, char, bool) -> Result<()>) -> Result<()> {
    for (i, ch) in text.chars().enumerate() {
        if let Err(error) = send(&expected, ch, i == 0) {
            if i == 0 { return Err(error); }
            return Err(Error::InputOutcomeUnknown { detail: format!("{i} characters dispatched before {error}; stop and read back") });
        }
        let edit = expected.edit.as_mut().unwrap();
        edit.before.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
        edit.selected.clear();
    }
    Ok(())
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    use crate::win::tree::{EditSelection, KeyboardFocus};

    fn edit() -> KeyboardFocus {
        KeyboardFocus { runtime_id: vec![2, 42], edit: Some(EditSelection {
            before: vec![65], selected: vec![66], after: vec![67], writable: true,
        }) }
    }

    #[test]
    fn stops_before_input_or_after_an_identifiable_prefix() {
        let error = type_characters(edit(), "x", |_, _, _| Err(Error::KeyboardFocusChanged));
        assert!(matches!(error, Err(Error::KeyboardFocusChanged)));
        let mut sent = Vec::new();
        let error = type_characters(edit(), "😀xy", |expected, ch, first| {
            if !first {
                let selection = expected.edit.as_ref().unwrap();
                assert_eq!(selection.before, "A😀".encode_utf16().collect::<Vec<_>>());
                assert!(selection.selected.is_empty());
                assert_eq!(selection.after, [67]);
                return Err(Error::KeyboardFocusChanged);
            }
            sent.push(ch);
            Ok(())
        });
        assert_eq!(sent, ['😀']);
        assert!(matches!(error, Err(Error::InputOutcomeUnknown { detail }) if detail.contains("1 characters dispatched")));
    }

    #[test]
    fn admits_window_editing_but_not_system_shortcuts() {
        for key in ["Tab", "Ctrl+A", "Shift+Left", "Return"] { assert!(window_key(key).is_ok(), "{key}"); }
        for key in ["Alt+Tab", "Super+R", "Ctrl+Escape", "Ctrl+V", "F4"] {
            assert!(window_key(key).is_err(), "{key}");
        }
    }
}

/// 物理逐字输入的上限（UTF-16 码元）。
const PHYSICAL_TYPING_LIMIT: usize = 3;

/// 输入一段文本。
///
/// **默认走剪贴板**。逐字 `SendInput` 在 WinUI 目标上必须逐字符间隔 30 ms 才
/// 不丢字（见 `input::type_text` 的实测表），30 个字符就要 0.9 秒，而且仍
/// 有间歇失败；剪贴板通道只发一次 `Ctrl+V`，与文本长度无关。
///
/// 只有 3 个 UTF-16 码元以内的文本才走物理输入：那是「按几个键」的量级，
/// 并且避免了为一两个字污染用户剪贴板。
pub fn type_text(target: &Target, text: &str, observer: &mut dyn Observer) -> Result<Receipt> {
    let started = Instant::now();
    let warning = bring_to_front(target)?;
    let units = text.encode_utf16().count();
    let (route, result) = if units <= PHYSICAL_TYPING_LIMIT {
        (Route::SendInput, input::type_text(text))
    } else {
        (Route::Clipboard, input::paste_text(text))
    };
    observer.dispatch(DispatchInfo {
        kind: "type",
        route,
        point: None,
    });
    finish(started, route, result, warning)
}

/// 按一次组合键。
pub fn press_key(target: &Target, spec: &str, observer: &mut dyn Observer) -> Result<Receipt> {
    let stroke = keys::parse_chord(spec)?;
    let started = Instant::now();
    let warning = bring_to_front(target)?;
    observer.dispatch(DispatchInfo {
        kind: "key",
        route: Route::SendInput,
        point: None,
    });
    let result = input::chord(&stroke.modifiers, stroke.key);
    finish(started, Route::SendInput, result, warning)
}

/// 粘贴一段文本。
pub fn paste(target: &Target, text: &str, observer: &mut dyn Observer) -> Result<Receipt> {
    let started = Instant::now();
    let warning = bring_to_front(target)?;
    observer.dispatch(DispatchInfo {
        kind: "type",
        route: Route::Clipboard,
        point: None,
    });
    let result = input::paste_text(text);
    finish(started, Route::Clipboard, result, warning)
}

// ------------------------------------------------------------------ pattern

/// 直接替换元素的值（`ValuePattern`）。
///
/// 与 `type_text` 的区别：这是替换整个值，不是往光标处插入。Sky 的
/// `set_value` 走同一条路径。
pub fn set_value(
    uia: &mut Uia,
    target: &Target,
    element: &ElementEntry,
    value: &str,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let started = Instant::now();
    observer.dispatch(DispatchInfo {
        kind: "setValue",
        route: Route::UiaPattern,
        point: None,
    });
    match uia.set_value(target.hwnd, &element.path, value) {
        Ok(()) => Ok(Receipt {
            dispatched: Dispatched::Sent,
            route: Route::UiaPattern,
            elapsed_ms: started.elapsed().as_millis() as u64,
            warning: None,
        }),
        Err(e) => Err(e),
    }
}

/// 执行次级动作（`Expand` / `Collapse` / `Scroll` 等）。
pub fn secondary_action(
    uia: &mut Uia,
    target: &Target,
    element: &ElementEntry,
    action: &str,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let started = Instant::now();
    let normalized = action.trim().to_ascii_lowercase();
    observer.dispatch(DispatchInfo {
        kind: "secondaryAction",
        route: Route::UiaPattern,
        point: None,
    });
    let result = match normalized.as_str() {
        "expand" => uia.expand(target.hwnd, &element.path),
        "collapse" => uia.collapse(target.hwnd, &element.path),
        "scroll up" | "scroll_up" => {
            uia.scroll(target.hwnd, &element.path, ScrollDirection::Up, 1)
        }
        "scroll down" | "scroll_down" => {
            uia.scroll(target.hwnd, &element.path, ScrollDirection::Down, 1)
        }
        "scroll left" | "scroll_left" => {
            uia.scroll(target.hwnd, &element.path, ScrollDirection::Left, 1)
        }
        "scroll right" | "scroll_right" => {
            uia.scroll(target.hwnd, &element.path, ScrollDirection::Right, 1)
        }
        _ => {
            return Err(Error::Unsupported {
                feature: "unknown secondary action",
            })
        }
    };
    match result {
        Ok(()) => Ok(Receipt {
            dispatched: Dispatched::Sent,
            route: Route::UiaPattern,
            elapsed_ms: started.elapsed().as_millis() as u64,
            warning: None,
        }),
        Err(e) => Err(e),
    }
}

/// 一格滚轮是 120 单位。百分之一屏幕高度按 1.2 格折算。
const WHEEL_UNITS_PER_PERCENT: f64 = 1.2;

/// 滚动。优先用元素上的 `ScrollPattern`；元素没有该 pattern 时退回滚轮事件。
pub fn scroll(
    uia: &mut Uia,
    target: &Target,
    element: Option<&ElementEntry>,
    direction: ScrollDirection,
    pages: u32,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let started = Instant::now();
    if let Some(element) = element {
        // 只有在 pattern 真的可用时才走它——先探一次能力再派发，
        // 避免发出「可能已滚」的事件后实际走了滚轮通道。
        if uia.can_scroll(target.hwnd, &element.path) {
            observer.dispatch(DispatchInfo {
                kind: "scroll",
                route: Route::UiaPattern,
                point: None,
            });
            uia.scroll(target.hwnd, &element.path, direction, pages)?;
            return Ok(Receipt {
                dispatched: Dispatched::Sent,
                route: Route::UiaPattern,
                elapsed_ms: started.elapsed().as_millis() as u64,
                warning: None,
            });
        }
    }

    // 退路：在窗口中心发滚轮事件。一「页」按三格滚轮折算，与常见滚动步长一致。
    let warning = bring_to_front(target)?;
    let cx = target.bounds.x + target.bounds.width / 2;
    let cy = target.bounds.y + target.bounds.height / 2;
    observer.dispatch(DispatchInfo {
        kind: "scroll",
        route: Route::SendInput,
        point: Some((cx, cy)),
    });
    let horizontal = matches!(direction, ScrollDirection::Left | ScrollDirection::Right);
    let sign = match direction {
        ScrollDirection::Up | ScrollDirection::Left => 1,
        ScrollDirection::Down | ScrollDirection::Right => -1,
    };
    let delta = sign * 120 * pages.max(1) as i32;
    let result = input::scroll_at(cx, cy, if horizontal { 0 } else { delta }, if horizontal { delta } else { 0 });
    finish(started, Route::SendInput, result, warning)
}

/// 按任意量滚动。语义与 Sky 的 `scroll` 一致：`scroll_x` / `scroll_y` 是
/// **百分比位移**，负值表示左/上，正值表示右/下，范围 ±100。
///
/// 有可滚动元素时走 `ScrollPattern.SetScrollPercent`：它按内容比例移动，
/// 与像素和滚动步长无关。没有元素或元素没有该 pattern 时退回滚轮：
/// 1% 折算成 1.2 格滚轮（120 单位/格），这是「一格滚轮约等于百分之一」的
/// 常用近似。
pub fn scroll_delta(
    uia: &mut Uia,
    target: &Target,
    element: Option<&ElementEntry>,
    scroll_x: f64,
    scroll_y: f64,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let started = Instant::now();
    let scroll_x = scroll_x.clamp(-100.0, 100.0);
    let scroll_y = scroll_y.clamp(-100.0, 100.0);

    if let Some(element) = element {
        if uia.can_scroll(target.hwnd, &element.path) {
            // -1.0 = ScrollAmount_NoAmount，该轴不动。
            let horizontal = if scroll_x == 0.0 { -1.0 } else { scroll_x };
            let vertical = if scroll_y == 0.0 { -1.0 } else { scroll_y };
            observer.dispatch(DispatchInfo {
                kind: "scroll",
                route: Route::UiaPattern,
                point: None,
            });
            uia.set_scroll_percent(target.hwnd, &element.path, horizontal, vertical)?;
            return Ok(Receipt {
                dispatched: Dispatched::Sent,
                route: Route::UiaPattern,
                elapsed_ms: started.elapsed().as_millis() as u64,
                warning: None,
            });
        }
    }

    let warning = bring_to_front(target)?;
    let cx = target.bounds.x + target.bounds.width / 2;
    let cy = target.bounds.y + target.bounds.height / 2;
    observer.dispatch(DispatchInfo {
        kind: "scroll",
        route: Route::SendInput,
        point: Some((cx, cy)),
    });
    // 屏幕坐标里向下滚动 = 滚轮负值，所以 y 要取反；x 同向。
    let vertical = -(scroll_y * WHEEL_UNITS_PER_PERCENT) as i32;
    let horizontal = (scroll_x * WHEEL_UNITS_PER_PERCENT) as i32;
    let result = input::scroll_at(cx, cy, vertical, horizontal);
    finish(started, Route::SendInput, result, warning)
}

/// 从一点拖到另一点（窗口相对坐标）。
pub fn drag(
    target: &Target,
    from: (i32, i32),
    to: (i32, i32),
    button: MouseButton,
    observer: &mut dyn Observer,
) -> Result<Receipt> {
    let started = Instant::now();
    let from = target.window_point(from.0, from.1)?;
    let to = target.window_point(to.0, to.1)?;
    let warning = bring_to_front(target)?;
    ensure_point_belongs(target, from.0, from.1)?;
    observer.dispatch(DispatchInfo {
        kind: "drag",
        route: Route::SendInput,
        point: Some(from),
    });
    finish(started, Route::SendInput, input::drag(from, to, button), warning)
}

/// 统一收尾：把 `SendInput` 的错误映射成三态回执。
fn finish(
    started: Instant,
    route: Route,
    result: Result<()>,
    warning: Option<String>,
) -> Result<Receipt> {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(()) => Ok(Receipt {
            dispatched: Dispatched::Sent,
            route,
            elapsed_ms,
            warning,
        }),
        Err(Error::InputOutcomeUnknown { .. }) => Ok(Receipt {
            dispatched: Dispatched::PossiblySent,
            route,
            elapsed_ms,
            warning,
        }),
        Err(e) => Err(e),
    }
}

/// 释放本执行器已按下但尚未抬起的鼠标键。
pub fn release_all() {
    if let Err(e) = input::release_buttons() { eprintln!("lunacua-helper: input cleanup failed: {e}"); }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    #[test]
    fn obstruction_rejects_the_whole_drag_before_input() {
        let result = guarded_drag(&[(0, 0), (1, 1), (2, 2)], |(x, _)| {
            if x == 1 { Err(Error::ForegroundChanged) } else { Ok(()) }
        }, |_| panic!("path rejected before dispatch"), |_, _| panic!("unexpected input"), || panic!("nothing to release"));
        assert!(matches!(result, Err(Error::ForegroundChanged)));
    }

    #[test]
    fn takeover_during_drag_releases_owned_button_without_visiting_endpoint() {
        use std::cell::Cell;
        let down = Cell::new(false);
        let (receipt, focus_changed) = guarded_drag(&[(0, 0), (1, 1), (2, 2)], |_| Ok(()), |_| {
            if down.get() { Err(Error::ForegroundChanged) } else { Ok(()) }
        }, |step, _| {
            assert_eq!(step, DragStep::Down);
            down.set(true);
            Ok(())
        }, || {
            assert!(down.replace(false));
            Ok(())
        }).unwrap();
        assert_eq!(receipt.dispatched, Dispatched::PossiblySent);
        assert!(focus_changed);
        assert!(!down.get());
    }
}
