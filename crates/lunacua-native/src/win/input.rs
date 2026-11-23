//! 输入派发：`SendInput`、焦点管理、剪贴板。
//!
//! 三条本机实测出来的硬事实决定了这个模块的形状：
//!
//! 1. **`SendInput` 只进焦点窗口**，没有 target 概念。A/B 双窗口测试：A 在前台
//!    文本落 A，B 切前台文本落 B。所以每个动作前必须先确认/建立前台。
//! 2. **`INPUT` 结构体在 x64 上是 40 字节**。用 28 字节的旧定义会让 `SendInput`
//!    返回 0 且 `GetLastError()` 为 0——静默失败，没有任何诊断信息。
//! 3. **`SetForegroundWindow` 不保证成功**。非前台进程调用会被焦点窃取防护拦下，
//!    返回 False 且前台不变。调用后必须校验 `GetForegroundWindow`。
//!
//! 中文与 emoji 走 `KEYEVENTF_UNICODE`，每个 UTF-16 码元一个 `INPUT`，
//! 代理对分两次发出。

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
    OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, LASTINPUTINFO, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, VIRTUAL_KEY, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SetForegroundWindow,
};

use crate::error::{Error, Result};

pub(crate) fn last_input_time() -> Option<u32> {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut last).as_bool().then_some(last.dwTime) }
}

/// 鼠标按键。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

impl MouseButton {
    pub fn down_flag(self) -> windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS {
        match self {
            MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
            MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
            MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
        }
    }
    pub fn up_flag(self) -> windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS {
        match self {
            MouseButton::Left => MOUSEEVENTF_LEFTUP,
            MouseButton::Right => MOUSEEVENTF_RIGHTUP,
            MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
        }
    }
}

/// 把窗口带到前台，并复核结果。
///
/// 返回 `Ok(())` 表示 `GetForegroundWindow()` 确认目标已是前台。
///
/// 焦点窃取防护（`SetForegroundWindow` 对非前台进程返回 False）的三级绕过，
/// 全部**不改变窗口的显示状态**：
///
/// 1. 直接 `SetForegroundWindow`。
/// 2. `AttachThreadInput` 到当前前台线程：附加后本线程被视为前台线程，
///    `SetForegroundWindow` 的检查通过。必须解除附加，否则两个线程的输入
///    队列会被绑在一起。
/// 3. `SetWindowPos` 到 `HWND_TOP` 加 `BringWindowToTop`。
///
/// **不用最小化-还原**。那条路径会破坏用户窗口状态：最大化的窗口还原后
/// 变成普通尺寸，最小化的窗口可能停在最小化状态。本机实测还把原本可见的
/// 其他窗口一并带离了桌面。
pub fn activate(hwnd: HWND) -> Result<()> {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetWindowThreadProcessId, SetWindowPos, HWND_TOP,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    // SAFETY: 全部是 Win32 调用；线程附加在返回前必定解除。
    unsafe {
        if GetForegroundWindow() == hwnd {
            return Ok(());
        }

        // 1. 直接尝试。返回值不可靠，以 GetForegroundWindow 为准。
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() == hwnd {
            return Ok(());
        }

        // 2. 附加到当前前台窗口的线程。
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(foreground, None)
        };
        let self_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0
            && foreground_thread != self_thread
            && AttachThreadInput(self_thread, foreground_thread, true).as_bool();

        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        let confirmed = GetForegroundWindow() == hwnd;

        if attached {
            let _ = AttachThreadInput(self_thread, foreground_thread, false);
        }
        if confirmed {
            return Ok(());
        }

        // 3. 提到 Z 序顶端再试一次。SWP_NOACTIVATE 保持用户当前的焦点不被
        //    我们抢走，只改变叠放次序；随后仍以 GetForegroundWindow 判定。
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() == hwnd {
            return Ok(());
        }

        Err(Error::InputOutcomeUnknown {
            detail: "failed to activate the target window; SendInput only reaches the \
                     foreground window"
                .into(),
        })
    }
}

/// 当前前台窗口。
pub fn foreground_window() -> HWND {
    // SAFETY: 纯查询。
    unsafe { GetForegroundWindow() }
}

/// 发送一组输入事件。
///
/// 校验 `SendInput` 返回的事件数是否等于请求数。不相等说明有事件被系统
/// 丢弃（通常是 UIPI 或完整性级别不匹配），此时结果不可知。
fn send(inputs: &[INPUT]) -> Result<()> {
    let mut held = HELD_BUTTONS.lock().unwrap();
    super::action::ensure_input_frame().and_then(|()| send_tracked(inputs, &mut held)).or_else(|error| {
        // A short click can stop after button-down, even without an active drag handle.
        release_held(&mut held)?;
        Err(error)
    })
}

// Only the prefix accepted by Windows may contribute a mouse button that cleanup has to lift.
static HELD_BUTTONS: std::sync::Mutex<u8> = std::sync::Mutex::new(0);
const BUTTONS: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

fn record_buttons(held: &mut u8, accepted: &[INPUT]) {
    for input in accepted.iter().filter(|input| input.r#type == INPUT_MOUSE) {
        // SAFETY: the input type selects the mouse arm of the INPUT union.
        let flags = unsafe { input.Anonymous.mi.dwFlags };
        for (index, button) in BUTTONS.iter().enumerate() {
            if flags.contains(button.down_flag()) { *held |= 1 << index; }
            if flags.contains(button.up_flag()) { *held &= !(1 << index); }
        }
    }
}

fn send_tracked(inputs: &[INPUT], held: &mut u8) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: inputs 是连续的有效数组，长度与 sizeof(INPUT) 都由 Rust 保证。
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    let code = unsafe { windows::Win32::Foundation::GetLastError().0 };
    record_buttons(held, &inputs[..sent as usize]);
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // 本机实测：INPUT 结构体大小写错时 sent=0 且 GetLastError()=0。
        Err(Error::InputOutcomeUnknown {
            detail: format!(
                "SendInput sent {sent} of {} events; GetLastError={code}",
                inputs.len()
            ),
        })
    }
}

fn key_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

// An incomplete chord can leave a modifier down. Record only the accepted prefix.
type HeldKey = (VIRTUAL_KEY, u16, KEYBD_EVENT_FLAGS);
static HELD_KEYS: std::sync::Mutex<Vec<HeldKey>> = std::sync::Mutex::new(Vec::new());

fn track_keys(held: &mut Vec<HeldKey>, accepted: &[INPUT]) {
    for event in accepted {
        let key = unsafe { event.Anonymous.ki };
        let id = (key.wVk, key.wScan, key.dwFlags & !KEYEVENTF_KEYUP);
        if key.dwFlags.contains(KEYEVENTF_KEYUP) { held.retain(|k| *k != id); }
        else if !held.contains(&id) { held.push(id); }
    }
}

fn release_keys(held: &mut Vec<HeldKey>) -> Result<()> {
    if held.is_empty() { return Ok(()); }
    let ups: Vec<_> = held.iter().rev().map(|&(vk, scan, flags)| {
        let mut input = key_input(vk, flags | KEYEVENTF_KEYUP);
        input.Anonymous.ki.wScan = scan;
        input
    }).collect();
    let n = unsafe { SendInput(&ups, std::mem::size_of::<INPUT>() as i32) } as usize;
    track_keys(held, &ups[..n]);
    if held.is_empty() { Ok(()) } else {
        Err(Error::InputOutcomeUnknown { detail: format!("{} keyboard releases still pending", held.len()) })
    }
}

fn send_keys(events: &[INPUT]) -> Result<()> {
    super::action::ensure_input_frame()?;
    let mut held = HELD_KEYS.lock().unwrap();
    if !held.is_empty() { return Err(Error::InputOutcomeUnknown { detail: "keyboard cleanup is pending".into() }); }
    let sent = unsafe { SendInput(events, std::mem::size_of::<INPUT>() as i32) } as usize;
    if sent == events.len() { return Ok(()); }
    if sent == 0 { return Err(Error::Win32 { call: "SendInput(keyboard)", code: unsafe { windows::Win32::Foundation::GetLastError().0 } }); }
    track_keys(&mut held, &events[..sent]);
    release_keys(&mut held)?;
    Err(Error::InputOutcomeUnknown { detail: format!("SendInput accepted {sent} of {} keyboard events", events.len()) })
}

/// Unicode surrogate halves are contiguous inside the same OS input batch.
pub(super) fn send_character(ch: char) -> Result<()> {
    let mut buf = [0; 2];
    let units = ch.encode_utf16(&mut buf);
    let mut events: Vec<_> = units.iter().map(|u| unicode_input(*u, KEYEVENTF_UNICODE)).collect();
    events.extend(units.iter().rev().map(|u| unicode_input(*u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)));
    send_keys(&events)
}

fn mouse_input(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// 把屏幕坐标转换为 `SendInput` 的绝对坐标。
///
/// `MOUSEEVENTF_ABSOLUTE` 使用 0..65535 的归一化坐标，且在多显示器环境下
/// 必须配合 `MOUSEEVENTF_VIRTUALDESK`，否则会以主显示器为参照。
fn to_absolute(x: i32, y: i32) -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    // SAFETY: 纯查询。
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        (absolute_pixel(x, vx, vw), absolute_pixel(y, vy, vh))
    }
}

// Windows maps the 65536 absolute positions into half-open screen-pixel intervals.
// Use the pixel centre: the old lower-edge rounding could inject one pixel left/up of the hit-test.
fn absolute_pixel(pixel: i32, origin: i32, span: i32) -> i32 {
    let index = i64::from(pixel) - i64::from(origin);
    ((2 * index + 1) * 32768 / i64::from(span)).clamp(0, 65535) as i32
}

/// 在屏幕坐标处点击。
///
/// 调用方必须先 `activate()` 目标窗口——`SendInput` 只进焦点窗口，
/// 这里不做激活，以免把「激活失败」和「点击失败」混在一起。
pub fn click_at(screen_x: i32, screen_y: i32, button: MouseButton, count: u32) -> Result<()> {
    if count == 0 {
        return Err(Error::Unsupported {
            feature: "click_count must be >= 1",
        });
    }
    let (nx, ny) = to_absolute(screen_x, screen_y);
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let mut inputs = vec![mouse_input(move_flags, nx, ny, 0)];
    for _ in 0..count {
        inputs.push(mouse_input(button.down_flag(), 0, 0, 0));
        inputs.push(mouse_input(button.up_flag(), 0, 0, 0));
    }
    if let Some(time) = super::window::handoff_click_time()? {
        for event in &mut inputs {
            event.Anonymous.mi.time = time;
        }
    }
    send(&inputs)
}

/// 把指针移到屏幕坐标处，不按键。
///
/// 与 `click_at` 一样走虚拟桌面绝对坐标：多显示器时指针可以落到负坐标区域。
pub fn move_pointer(screen_x: i32, screen_y: i32) -> Result<()> {
    let (nx, ny) = to_absolute(screen_x, screen_y);
    // Preserve the intermediate points of freehand strokes in the application's message queue.
    let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK
        | windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MOVE_NOCOALESCE;
    send(&[mouse_input(flags, nx, ny, 0)])
}

/// 把指针移到屏幕坐标处并按下某个键，不抬起。
///
/// 与 `click_at` 分成两个原语的理由：Sky 的 `desktop_mouse_down` /
/// `desktop_mouse_up` 就是分开的，拖拽句柄靠它们把「按住」这个状态跨多次
/// 调用保留下来。合并成一个原语就无法表达「中途截图看看」。
pub fn mouse_down(screen_x: i32, screen_y: i32, button: MouseButton) -> Result<()> {
    move_with_button(screen_x, screen_y, button.down_flag())
}

pub fn mouse_up_at(screen_x: i32, screen_y: i32, button: MouseButton) -> Result<()> {
    move_with_button(screen_x, screen_y, button.up_flag())
}

fn move_with_button(screen_x: i32, screen_y: i32, button_flag: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) -> Result<()> {
    let (nx, ny) = to_absolute(screen_x, screen_y);
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send(&[
        mouse_input(move_flags, nx, ny, 0),
        mouse_input(button_flag, 0, 0, 0),
    ])
}

/// 在当前指针位置抬起某个键。
///
/// 不带坐标：`SendInput` 的抬起事件作用于光标所在处，而拖拽句柄在
/// `mouse_down` 之后可能已经移动过多次，使用快照里的起点会把它拽回去。
pub fn mouse_up(button: MouseButton) -> Result<()> {
    send(&[mouse_input(button.up_flag(), 0, 0, 0)])
}

/// 从 `from` 拖到 `to`。
///
/// 分三步发送：移动+按下 → 移动到终点 → 抬起。中间不插入 sleep，
/// 让系统自己按时间戳排序。需要中间帧的场合（例如画布绘制）由调用方
/// 拆成多次 `drag_step`。
pub fn drag(from: (i32, i32), to: (i32, i32), button: MouseButton) -> Result<()> {
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    let (fx, fy) = to_absolute(from.0, from.1);
    let (tx, ty) = to_absolute(to.0, to.1);
    let inputs = [
        mouse_input(move_flags, fx, fy, 0),
        mouse_input(button.down_flag(), 0, 0, 0),
        mouse_input(move_flags, tx, ty, 0),
        mouse_input(button.up_flag(), 0, 0, 0),
    ];
    send(&inputs)
}

/// 在屏幕坐标处滚轮。
///
/// `delta` 的单位是 `WHEEL_DELTA` 的 1/120 倍数（一「格」= 120）。
/// 正值向上，负值向下。
pub fn scroll_at(screen_x: i32, screen_y: i32, vertical: i32, horizontal: i32) -> Result<()> {
    let (nx, ny) = to_absolute(screen_x, screen_y);
    let move_flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    // 两个轴可以同时滚动：先竖直后水平，各自一次事件。
    let mut inputs = vec![mouse_input(move_flags, nx, ny, 0)];
    if vertical != 0 {
        inputs.push(mouse_input(MOUSEEVENTF_WHEEL, 0, 0, vertical));
    }
    if horizontal != 0 {
        inputs.push(mouse_input(
            windows::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_HWHEEL,
            0,
            0,
            horizontal,
        ));
    }
    send(&inputs)
}

/// 用 `KEYEVENTF_UNICODE` 输入一段文本。
///
/// 逐 UTF-16 码元发送。CJK 与 emoji 都可用，但代理对的事件顺序有讲究：
/// 高代理与低代理的 keydown 必须**连续**，中间不能插入 keyup——否则接收方会
/// 收到两个孤立代理，控件里存成两个 U+FFFD。
///
/// 实测：Win32 `EDIT` 控件（Win+R 对话框）在 keydown/up 交替发送时把 😀 存成
/// 两个替换字符；改成 `down(hi), down(lo), up(lo), up(hi)` 后正确。
///
/// 这是跨框架最可靠的文本通道：不依赖键盘布局、不依赖 IME 状态。
pub fn type_text(text: &str) -> Result<()> {
    type_text_with_gap(text, TYPE_CHAR_GAP_MS)
}

/// 字符之间的间隔（毫秒）。
///
/// 本机实测（记事本 WinUI，2026-11-22）——这是唯一能稳定通过的参数组合：
///
/// | 方式 | 结果 |
/// |---|---|
/// | 一次 `SendInput` 发 20 字符 | 前 10 个到达，其余折叠成末字符重复 |
/// | 每批 2 个、间隔 20 ms | 短文本常过、长文本间歇丢 |
/// | **逐字符、间隔 30 ms** | 30/35/40/50/60 ms 各 3 次全部正确 |
/// | 逐字符、间隔 20 ms | 0/3 |
///
/// 机制：WinUI 的文本输入管线把同一「输入帧」内的重复按键事件合并成按住不放，
/// 后续 down 被吞、keyup 只投递一次。间隔 30 ms 是它的输入合并窗口与本机
/// 合成节拍的实测边界。观察绑定的文本动作与原始逐字输入共用该间隔。
pub(super) const TYPE_CHAR_GAP_MS: u64 = 30;

/// 每个 Unicode 字符单独投递；两个 UTF-16 代理码元属于同一批次。
pub fn type_text_with_gap(text: &str, gap_ms: u64) -> Result<()> {
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && gap_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(gap_ms));
        }
        if let Err(err) = send_character(ch) {
            if index == 0 { return Err(err); }
            return Err(Error::InputOutcomeUnknown { detail: format!("{index} characters dispatched before {err}") });
        }
    }
    Ok(())
}

/// 仅供对照实验：按指定分块大小发送，块间休眠。
#[doc(hidden)]
pub fn type_text_chunked_for_test(text: &str, chunk: usize, gap_ms: u64) -> Result<()> {
    if chunk == 0 {
        return type_text(text);
    }
    let chars: Vec<char> = text.chars().collect();
    for group in chars.chunks(chunk) {
        let piece: String = group.iter().collect();
        type_text(&piece)?;
        if gap_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(gap_ms));
        }
    }
    Ok(())
}

/// 仅供对照实验：代理对按 down/up/down/up 顺序发送。
#[doc(hidden)]
pub fn type_text_alternating_for_test(text: &str) -> Result<()> {
    let mut inputs = Vec::new();
    for unit in text.encode_utf16() {
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE));
        inputs.push(unicode_input(unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    send_keys(&inputs)
}

fn unicode_input(scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// 按下并释放一个虚拟键。
pub fn press_vk(vk: VIRTUAL_KEY) -> Result<()> {
    chord(&[], vk)
}

/// 组合键：依次按下 modifiers，再按 key，然后按相反顺序释放。
pub fn chord(modifiers: &[VIRTUAL_KEY], key: VIRTUAL_KEY) -> Result<()> {
    let mut inputs = Vec::with_capacity((modifiers.len() * 2) + 2);
    for &m in modifiers {
        inputs.push(key_input(m, KEYBD_EVENT_FLAGS(0)));
    }
    inputs.push(key_input(key, KEYBD_EVENT_FLAGS(0)));
    inputs.push(key_input(key, KEYEVENTF_KEYUP));
    for &m in modifiers.iter().rev() {
        inputs.push(key_input(m, KEYEVENTF_KEYUP));
    }
    send_keys(&inputs)
}

/// 按下并释放一个按名字指定的键。名字解析见 `keys::parse_key`。
pub fn press_key(spec: &str) -> Result<()> {
    crate::win::keys::parse_chord(spec)?.press()
}

/// 发送物理 Escape。用于中断当前回合。
pub fn send_escape() -> Result<()> {
    press_vk(VK_ESCAPE)
}

/// 仅抬起当前执行器已派发按下、尚未派发抬起的按钮。
pub fn release_buttons() -> Result<()> {
    let keys = release_keys(&mut HELD_KEYS.lock().unwrap());
    let buttons = release_held(&mut HELD_BUTTONS.lock().unwrap());
    keys.and(buttons)
}

/// 父进程监视线程与输入线程可以同时运行；持锁至退出，避免清理后再次按下。
pub fn exit_releasing_buttons(status: i32) -> ! {
    let mut keys = HELD_KEYS.lock().unwrap();
    if let Err(e) = release_keys(&mut keys) { eprintln!("lunacua-helper: {e}"); }
    let mut held = HELD_BUTTONS.lock().unwrap();
    if let Err(e) = release_held(&mut held) {
        eprintln!("lunacua-helper: mouse cleanup failed: {}", e.message());
    }
    std::process::exit(status)
}

fn release_held(held: &mut u8) -> Result<()> {
    let inputs: Vec<_> = BUTTONS.iter().enumerate()
        .filter(|(index, _)| *held & (1 << index) != 0)
        .map(|(_, button)| mouse_input(button.up_flag(), 0, 0, 0)).collect();
    send_tracked(&inputs, held)
}

// ---------------------------------------------------------------- 剪贴板

fn clipboard_error(call: &'static str) -> impl FnOnce(windows::core::Error) -> Error {
    move |e| Error::Win32 { call, code: e.code().0 as u32 }
}

fn unicode_payload(text: &str) -> Result<windows::core::Owned<windows::Win32::Foundation::HGLOBAL>> {
    if text.contains('\0') { return Err(Error::InvalidParams { detail: "clipboard text cannot contain NUL".into() }); }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let handle = windows::core::Owned::new(GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).map_err(clipboard_error("GlobalAlloc"))?);
        let ptr = GlobalLock(*handle) as *mut u16;
        if ptr.is_null() { return Err(Error::Win32 { call: "GlobalLock", code: windows::Win32::Foundation::GetLastError().0 }); }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(*handle);
        Ok(handle)
    }
}

// The caller owns the allocation or holds the clipboard open until decoding finishes.
unsafe fn unicode_text(allocation: windows::Win32::Foundation::HGLOBAL) -> Result<String> {
    unsafe {
        let ptr = GlobalLock(allocation);
        if ptr.is_null() { return Err(Error::Win32 { call: "GlobalLock", code: windows::Win32::Foundation::GetLastError().0 }); }
        let units = std::slice::from_raw_parts(ptr as *const u16,
            windows::Win32::System::Memory::GlobalSize(allocation) / 2);
        let text = units.iter().position(|u| *u == 0)
            .map(|len| String::from_utf16_lossy(&units[..len]))
            .ok_or(Error::InputOutcomeUnknown { detail: "clipboard text has no terminator".into() });
        let _ = GlobalUnlock(allocation);
        text
    }
}

/// Prepare the Unicode data, replace the clipboard, then verify before sending Ctrl+V.
pub fn set_clipboard_text(text: &str) -> Result<()> {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};
    let handle = unicode_payload(text)?;
    unsafe {
        // EmptyClipboard assigns ownership to the HWND passed to OpenClipboard.
        let owner = CreateWindowExW(Default::default(), w!("STATIC"), None, Default::default(),
            0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).map_err(clipboard_error("CreateWindowExW(clipboard)"))?;
        let result = OpenClipboard(Some(owner)).map_err(clipboard_error("OpenClipboard")).and_then(|()| {
            let write = EmptyClipboard().map_err(clipboard_error("EmptyClipboard")).and_then(|()| {
                SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(handle.0)))
                    .map_err(clipboard_error("SetClipboardData"))
            });
            if write.is_ok() { std::mem::forget(handle); } // ownership passed to Windows
            let close = CloseClipboard().map_err(clipboard_error("CloseClipboard"));
            write.and(close)
        });
        let _ = DestroyWindow(owner);
        result?;
    }
    // 读回校验。
    let actual = read_clipboard_text()?;
    if actual != text {
        return Err(Error::InputOutcomeUnknown {
            detail: format!(
                "clipboard did not contain the requested text after setting it \
                 (expected {} chars, got {})",
                text.chars().count(),
                actual.chars().count()
            ),
        });
    }
    Ok(())
}

/// 读取剪贴板文本。
pub fn read_clipboard_text() -> Result<String> {
    // SAFETY: 句柄在使用期间保持有效，CloseClipboard 在返回前调用。
    unsafe {
        if OpenClipboard(None).is_err() {
            return Err(Error::Win32 {
                call: "OpenClipboard",
                code: windows::Win32::Foundation::GetLastError().0,
            });
        }
        let result = (|| -> Result<String> {
            if IsClipboardFormatAvailable(13).is_err() {
                return Ok(String::new());
            }
            let handle = GetClipboardData(13).map_err(|e| Error::Win32 {
                call: "GetClipboardData",
                code: e.code().0 as u32,
            })?;
            unicode_text(windows::Win32::Foundation::HGLOBAL(handle.0))
        })();
        let _ = CloseClipboard();
        result
    }
}

/// 通过剪贴板粘贴文本：写剪贴板 → `Ctrl+V`。
///
/// 长文本用这个通道比逐字 `SendInput` 快一个数量级，且不会因事件队列
/// 溢出丢字符。
pub fn paste_text(text: &str) -> Result<()> {
    set_clipboard_text(text)?;
    chord(
        &[windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL],
        windows::Win32::UI::Input::KeyboardAndMouse::VK_V,
    )
}

/// 检查当前完整性级别是否允许向目标进程发送输入。
///
/// UIPI 会静默丢弃来自较低完整性进程的输入事件：`SendInput` 返回成功但
/// 事件没有到达。因此必须在派发前检查，而不是从返回值推断。
pub fn ensure_input_allowed(target_pid: u32) -> Result<()> {
    let own = crate::win::process::own_integrity_level()?;
    match crate::win::process::integrity_level_of_pid(target_pid) {
        Ok(target) if target > own => Err(Error::IntegrityBlocked {
            target: crate::win::process::process_name_of_pid(target_pid),
            target_il: target.0,
            self_il: own.0,
        }),
        // 查不到目标进程时放行：OpenProcess 对某些进程直接失败（本机实测），
        // 拒绝会让这些应用完全不可操作。真正的失败会在 SendInput 事件数校验里暴露。
        Ok(_) | Err(_) => Ok(()),
    }
}

/// 打开 handle 时使用的占位，避免调用方直接依赖 Win32 类型。
pub fn close_handle(handle: windows::Win32::Foundation::HANDLE) {
    // SAFETY: 调用方转交所有权。
    unsafe {
        let _ = CloseHandle(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_keyboard_batch_only_releases_accepted_keys() {
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT;
        let stroke = [
            key_input(VK_SHIFT, KEYBD_EVENT_FLAGS(0)),
            key_input(VK_ESCAPE, KEYBD_EVENT_FLAGS(0)),
            key_input(VK_ESCAPE, KEYEVENTF_KEYUP),
            key_input(VK_SHIFT, KEYEVENTF_KEYUP),
        ];
        for (accepted, expected) in [(0, vec![]), (1, vec![VK_SHIFT]), (2, vec![VK_SHIFT, VK_ESCAPE]),
                                     (3, vec![VK_SHIFT]), (4, vec![])] {
            let mut held = Vec::new();
            track_keys(&mut held, &stroke[..accepted]);
            assert_eq!(held.into_iter().map(|k| k.0).collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn cleanup_owns_only_the_accepted_down_without_a_matching_up() {
        let click = [
            mouse_input(MOUSEEVENTF_MOVE, 0, 0, 0),
            mouse_input(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0),
            mouse_input(MOUSEEVENTF_RIGHTUP, 0, 0, 0),
        ];
        for (accepted, expected) in [(0, 0), (1, 0), (2, 2), (3, 0)] {
            let mut held = 0;
            record_buttons(&mut held, &click[..accepted]);
            assert_eq!(held, expected);
        }
    }

    #[test]
    fn absolute_move_targets_the_hit_tested_pixel_across_a_negative_origin() {
        let (origin, width) = (-1920, 4480);
        for pixel in origin..origin + width {
            assert_eq!(origin + absolute_pixel(pixel, origin, width) * width / 65536, pixel);
        }
    }

    #[test]
    fn input_struct_is_40_bytes_on_x64() {
        // 这是本模块最重要的不变量。28 字节的旧定义会静默失败。
        assert_eq!(std::mem::size_of::<INPUT>(), 40);
    }

    #[test]
    fn utf16_surrogate_pairs_are_split() {
        // 验证 emoji 会拆成两个 UTF-16 码元（两个 INPUT 对）。
        let units: Vec<u16> = "😀".encode_utf16().collect();
        assert_eq!(units.len(), 2);
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    #[test]
    fn unicode_clipboard_payload_preserves_non_bmp_and_multiline_text() {
        let text = "测试 ❤️ 😀\r\nsecond line";
        let allocation = unicode_payload(text).unwrap();
        assert_eq!(unsafe { unicode_text(*allocation) }.unwrap(), text);
        assert!(unicode_payload("a\0b").is_err());
    }
}
