//! 窗口枚举、过滤与几何。
//!
//! 过滤规则取自对 `codex-computer-use.exe` 的取证：它同时按**窗口类名**、
//! **进程名** 与 **WinRT 类名** 三条排除噪声窗口，并对 UWP 应用下钻子窗口。
//!
//! 本模块把这些规则整理成可读的数据表而非散在代码里的字符串比较。

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW, GetDesktopWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, IsIconic,
    IsWindowVisible, GA_ROOT, GWL_EXSTYLE, GW_OWNER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

use crate::error::{Error, Result};
use crate::win::process;

#[path = "foreground_handoff.rs"]
mod foreground_handoff;
pub use foreground_handoff::{ForegroundHandoff, LaunchWindow};
pub(crate) use foreground_handoff::handoff_click_time;

/// 窗口的稳定标识。
///
/// 句柄会被系统复用，所以身份判断不能只看 `hwnd`：还要看进程 id 与
/// 创建时间。这里用 `(hwnd, pid)` 作为一次会话内的身份，跨会话不复用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowId {
    pub hwnd: isize,
    pub pid: u32,
}

impl WindowId {
    pub fn from_hwnd(hwnd: HWND) -> Option<Self> {
        (!hwnd.is_invalid()).then(|| Self { hwnd: hwnd.0 as isize, pid: process::pid_of_window(hwnd) })
    }
}

/// 窗口的完整描述。
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub id: WindowId,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
    /// 扩展边框（物理像素，屏幕坐标）。这是真实可见边界。
    pub bounds: Rect,
}

/// 屏幕坐标矩形，物理像素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0
    }
    /// 窗口相对坐标转屏幕坐标。
    pub fn to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        (self.x + x, self.y + y)
    }
    /// 屏幕坐标转窗口相对坐标。
    pub fn to_local(&self, x: i32, y: i32) -> (i32, i32) {
        (x - self.x, y - self.y)
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        }
    }
}

/// 系统噪声窗口的类名。Sky 的名单与本机实测名单的并集。
const NOISE_CLASSES: &[&str] = &[
    "Default",
    "IME",
    "MSCTFIME UI",
    "Default IME",
    "Input Occlusion Window",
    "Backstop Window",
    "Program Manager",
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Taskbar",
    "Windows.UI.Core.CoreWindow",
    "Windows.UI.Core.AppWindow",
    // 本机实测追加
    "DummyDWMListenerWindow",
    "ThumbnailDeviceHelperWnd",
];

/// 噪声进程（小写比较）。被排除的是「这个进程的框架窗口作为目标」，
/// 不是「这个进程的一切」——UWP 应用的真实内容在它的子窗口里。
const NOISE_PROCESSES: &[&str] = &["lockapp.exe", "applicationframehost.exe", "_proxy.exe"];

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: 缓冲区长度与传入的容量一致。
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        String::new()
    }
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: 长度为 0 时不读取缓冲区。
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        String::new()
    }
}

/// 真实可见边界。
///
/// 优先用 `DWMWA_EXTENDED_FRAME_BOUNDS`。本机实测它与 `GetWindowRect`
/// 的差值有两个来源：DPI 虚拟化（大，比值 1.25）与不可见的调整边框（小，
/// 16px）。已声明 DPI 感知后只剩后者，此时 DWM 的值才是「用户看到的边界」。
pub fn window_bounds(hwnd: HWND) -> Result<Rect> {
    let mut rect = RECT::default();
    // SAFETY: rect 是本地可写变量，大小与 API 期望一致。
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr.is_ok() {
        let r = Rect::from(rect);
        if r.is_valid() {
            return Ok(r);
        }
    }
    // 回退到 GetWindowRect：DWM 对某些窗口（无主题、老式框架）不返回扩展边框。
    let mut fallback = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut fallback) }.map_err(|e| Error::Win32 {
        call: "GetWindowRect",
        code: e.code().0 as u32,
    })?;
    let r = Rect::from(fallback);
    if r.is_valid() {
        Ok(r)
    } else {
        Err(Error::WindowNotUsable { id: hwnd.0 as i64 })
    }
}

/// 窗口是否被 DWM 隐藏（cloaked）。
///
/// 虚拟桌面切换、UWP 挂起、以及某些系统界面会 cloaked 而不是隐藏窗口。
/// 只看 `IsWindowVisible` 会把它们当成可见窗口。
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: cloaked 是本地变量。
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

/// 窗口是否为「用户能看见、能操作」的顶层窗口。
pub fn is_usable_top_level(hwnd: HWND) -> bool {
    // 最小化的窗口仍然可枚举、可激活，只在动作时报告 WindowMinimized。
    // 把它排除在列表外会让调用方失去把它恢复的入口——那时它连窗口 id 都
    // 拿不到。
    is_visible_top_level(hwnd, true)
}

/// 窗口是否已经最小化。
pub fn is_minimized(hwnd: HWND) -> bool {
    // SAFETY: 纯查询。
    unsafe { IsIconic(hwnd).as_bool() }
}

fn is_visible_top_level(hwnd: HWND, allow_minimized: bool) -> bool {
    // SAFETY: 纯查询。
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if !allow_minimized && IsIconic(hwnd).as_bool() {
            return false;
        }
        // Launchers can legitimately use WS_EX_TOOLWINDOW to stay out of the taskbar.
        // Keep named, enabled, activatable panels; leave overlays and the shell out.
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW.0 != 0 && (ex_style & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0
            || !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd).as_bool()
            || windows::Win32::Graphics::Gdi::MonitorFromWindow(hwnd, windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONULL).is_invalid()
            || window_title(hwnd).trim().is_empty()) {
            return false;
        }
        // 有 owner 的窗口是对话框/弹出窗口，由所属窗口单独处理。
        if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
            if !owner.is_invalid() {
                return false;
            }
        }
    }
    if is_cloaked(hwnd) {
        return false;
    }
    let class = class_name(hwnd);
    if NOISE_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(&class)) {
        return false;
    }
    let pid = process::pid_of_window(hwnd);
    let proc_name = process::process_name_of_pid(pid).to_ascii_lowercase();
    if NOISE_PROCESSES.contains(&proc_name.as_str()) {
        return false;
    }
    true
}

/// 枚举所有可用顶层窗口。
pub fn list_windows() -> Result<Vec<WindowInfo>> {
    struct Collector {
        items: Vec<HWND>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam 由下方传入 &mut Collector，生命周期覆盖调用期。
        let collector = &mut *(lparam.0 as *mut Collector);
        if is_usable_top_level(hwnd) {
            collector.items.push(hwnd);
        }
        BOOL(1)
    }

    let mut collector = Collector { items: Vec::new() };
    // SAFETY: lparam 指向的 collector 在调用期间保持有效。
    unsafe {
        EnumWindows(Some(callback), LPARAM(&mut collector as *mut _ as isize)).map_err(|e| {
            Error::Win32 {
                call: "EnumWindows",
                code: e.code().0 as u32,
            }
        })?;
    }

    let mut out = Vec::with_capacity(collector.items.len());
    for hwnd in collector.items {
        if let Some(info) = describe(hwnd) {
            out.push(info);
        }
    }
    Ok(out)
}

/// 把一个顶层窗口补全为 `WindowInfo`。
pub fn describe(hwnd: HWND) -> Option<WindowInfo> {
    let bounds = window_bounds(hwnd).ok()?;
    let pid = process::pid_of_window(hwnd);
    Some(WindowInfo {
        id: WindowId {
            hwnd: hwnd.0 as isize,
            pid,
        },
        title: window_title(hwnd),
        class_name: class_name(hwnd),
        process_name: process::process_name_of_pid(pid),
        bounds,
    })
}

/// 按身份重新解析窗口，并复核它没有被系统复用。
pub fn resolve(id: WindowId) -> Result<WindowInfo> {
    let hwnd = HWND(id.hwnd as *mut _);
    if hwnd.is_invalid() {
        return Err(Error::WindowNotFound { id: id.hwnd as i64 });
    }
    let actual_pid = process::pid_of_window(hwnd);
    if actual_pid == 0 {
        return Err(Error::WindowNotFound { id: id.hwnd as i64 });
    }
    if actual_pid != id.pid {
        // 句柄被复用给了别的进程。
        return Err(Error::WindowIdentityChanged);
    }
    // 先判最小化：它可枚举、可激活，与「不可用」是两件事，混在一起会让
    // 调用方以为窗口没了。
    if is_minimized(hwnd) {
        return Err(Error::WindowMinimized { id: id.hwnd as i64 });
    }
    // 隐藏、cloaked、系统噪声窗口不可操作。
    if !is_visible_top_level(hwnd, true) {
        return Err(Error::WindowNotUsable { id: id.hwnd as i64 });
    }
    describe(hwnd).ok_or(Error::WindowNotUsable { id: id.hwnd as i64 })
}

/// 恢复一个最小化的窗口。
///
/// 只由显式的 `activate_window` 调用。普通动作路径不隐式恢复——那会在用户
/// 把窗口最小化后仍被脚本抢回前台，属于不应发生的行为。
///
/// 两条路径的原因：`SW_RESTORE` 只对真正处于 `WS_MINIMIZE` 状态的窗口有效。
/// 本机实测 Windows Terminal 处于「被移到屏幕外+最小化」的混合状态，
/// `ShowWindow(SW_RESTORE)` 之后 `IsIconic` 仍为 true，几何还在
/// `(-31992,-32000)`。这时只能把它移回可见区域。
pub fn restore(hwnd: HWND) -> Result<()> {
    if !is_minimized(hwnd) {
        return Ok(());
    }

    // SAFETY: 纯窗口状态调用。
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_RESTORE};
        let _ = ShowWindow(hwnd, SW_RESTORE);
    }
    if !is_minimized(hwnd) {
        return Ok(());
    }

    // 回退：同尺寸移到主显示器工作区中央。
    let area = crate::win::dpi::monitor_work_area(hwnd)
        .map(Rect::from)
        .ok_or(Error::Win32 {
            call: "MonitorFromWindow",
            code: 0,
        })?;
    let bounds = window_bounds(hwnd).unwrap_or(Rect {
        x: 0,
        y: 0,
        width: area.width / 2,
        height: area.height / 2,
    });
    let width = bounds.width.clamp(320, area.width);
    let height = bounds.height.clamp(240, area.height);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - height) / 2;
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOZORDER, SWP_SHOWWINDOW};
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_SHOWWINDOW,
        );
    }
    if is_minimized(hwnd) {
        return Err(Error::WindowMinimized {
            id: hwnd.0 as i64,
        });
    }
    Ok(())
}

/// 寻找 UWP 应用的真实内容子窗口。
///
/// `ApplicationFrameHost.exe` 持有外层框架窗口，内容在自己的进程里。
/// 本机实测：外层 `ApplicationFrameWindow` pid=29940，内层
/// `Windows.UI.Core.CoreWindow` pid=20836。
pub fn find_packaged_child_window(root: HWND) -> Option<HWND> {
    struct Collector {
        found: Option<HWND>,
    }

    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: 同上，lparam 指向调用期间有效的 Collector。
        let collector = &mut *(lparam.0 as *mut Collector);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let class = class_name(hwnd);
        if class.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
            || class.eq_ignore_ascii_case("Windows.UI.Core.AppWindow")
        {
            collector.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut collector = Collector { found: None };
    unsafe {
        let _ = EnumChildWindows(
            Some(root),
            Some(callback),
            LPARAM(&mut collector as *mut _ as isize),
        );
    }
    collector.found
}

/// 桌面窗口句柄。没有前台窗口时用来定位显示器。
pub fn desktop_window() -> Result<HWND> {
    // SAFETY: 纯查询。
    let hwnd = unsafe { GetDesktopWindow() };
    if hwnd.0.is_null() {
        Err(Error::Win32 {
            call: "GetDesktopWindow",
            code: 0,
        })
    } else {
        Ok(hwnd)
    }
}

/// 窗口的根祖先。
pub fn root_of(hwnd: HWND) -> HWND {
    // SAFETY: 纯查询；失败时返回自身的替代值。
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.is_invalid() { hwnd } else { root }
}

/// 当前输入桌面是否是可交互桌面（未锁屏）。
///
/// Sky 的做法：`OpenInputDesktop` 失败即视为锁屏，并把桌面名报给模型。
pub fn input_desktop_state() -> Result<()> {
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS,
        DESKTOP_SWITCHDESKTOP, UOI_NAME,
    };

    // SAFETY: 桌面句柄在返回前关闭。
    unsafe {
        let desktop = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP)
            .map_err(|e| Error::Win32 {
                call: "OpenInputDesktop",
                code: e.code().0 as u32,
            })?;

        let mut needed = 0u32;
        let handle = windows::Win32::Foundation::HANDLE(desktop.0);
        let _ = GetUserObjectInformationW(handle, UOI_NAME, None, 0, Some(&mut needed));
        let mut buf = vec![0u8; needed.max(16) as usize];
        let mut written = 0u32;
        let read = GetUserObjectInformationW(
            handle,
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut _),
            buf.len() as u32,
            Some(&mut written),
        );
        let _ = CloseDesktop(desktop);

        if read.is_err() || written < 4 {
            return Ok(());
        }
        // 返回的是 USER_OBJECT_NAME_INFORMATION：一个 UNICODE_STRING 紧跟名字缓冲。
        let name_ptr = buf.as_ptr() as *const u16;
        let byte_len = *(name_ptr as *const u32) as usize;
        let name = if byte_len < 4 || byte_len % 2 != 0 || byte_len / 2 > buf.len() {
            String::from("unknown")
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(
                name_ptr.add(4),
                byte_len / 2 - 2,
            ))
        };
        // 锁屏时输入桌面是 "Winlogon"。
        if name.eq_ignore_ascii_case("Winlogon") {
            return Err(Error::DesktopLocked { desktop: name });
        }
        Ok(())
    }
}
