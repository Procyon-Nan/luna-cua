//! DPI 感知与坐标换算。
//!
//! 这一层存在的原因是：Windows 上「像素」有两种含义。
//!
//! - **物理像素**：截图、`GetWindowRect`（已声明感知时）、`SendInput` 实际落点
//! - **逻辑像素**：UIA 的 `BoundingRectangle`、未被虚拟化的窗口坐标
//!
//! 未声明 DPI 感知时，`GetWindowRect` 返回的是被虚拟化后的值。本机实测：
//! 未声明时 `GetWindowRect` 宽 1198，声明后宽 1484，比值 1.2387 ≈ 1.25；
//! 同一窗口 `DWMWA_EXTENDED_FRAME_BOUNDS` 为 1484。即**差值全部来自 DPI 虚拟化**。
//!
//! 因此本 crate 在入口处做一次声明，之后所有几何数据都按物理像素解释。

use std::sync::Once;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

use crate::error::{Error, Result};

static AWARE: Once = Once::new();
static mut AWARE_OK: bool = false;

/// 声明 Per-Monitor-V2 DPI 感知。
///
/// Windows API 在设置后再次调用会返回 ERROR_ACCESS_DENIED（5）。同一进程中的调用记录：
///
/// ```text
/// SetPMv2 call#1  ok=True   err=0
/// SetPMv2 call#2  ok=False  err=5   (ERROR_ACCESS_DENIED)
/// ```
///
/// 所以这里用 `Once` 保证只调用一次，并且把 `ERROR_ACCESS_DENIED` 视为成功
/// （说明此前已经声明过）。
pub fn init_dpi_awareness() -> Result<()> {
    AWARE.call_once(|| {
        // SAFETY: 该调用只影响本进程的 DPI 策略，无内存安全约束。
        let ok = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // ERROR_ACCESS_DENIED(5) = 已设置过，视为成功。
        let success = ok.is_ok() || unsafe { windows::Win32::Foundation::GetLastError().0 } == 5;
        unsafe { AWARE_OK = success };
    });
    if unsafe { AWARE_OK } {
        Ok(())
    } else {
        Err(Error::Win32 {
            call: "SetProcessDpiAwarenessContext",
            code: unsafe { windows::Win32::Foundation::GetLastError().0 },
        })
    }
}

/// 窗口所在监视器的 DPI。
pub fn dpi_for_window(hwnd: HWND) -> u32 {
    // SAFETY: hwnd 由调用方保证有效。
    unsafe { GetDpiForWindow(hwnd) }
}

/// 窗口的缩放因子（96 DPI = 1.0）。
pub fn scale_for_window(hwnd: HWND) -> f64 {
    let dpi = dpi_for_window(hwnd);
    if dpi == 0 {
        // 无效句柄时按系统默认处理，用于降级路径。
        1.0
    } else {
        dpi as f64 / 96.0
    }
}

/// 逻辑像素转物理像素。
pub fn to_physical(value: i32, scale: f64) -> i32 {
    (value as f64 * scale).round() as i32
}

/// 物理像素转逻辑像素。
pub fn to_logical(value: i32, scale: f64) -> i32 {
    (value as f64 / scale).round() as i32
}

/// 监视器的工作区（物理像素），用于判断坐标是否落在桌面上。
pub fn monitor_work_area(hwnd: HWND) -> Option<RECT> {
    // SAFETY: hwnd 无效时 MonitorFromWindow 返回 NULL，下面会检查。
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: info.cbSize 已按要求设置。
    let ok: BOOL = unsafe { GetMonitorInfoW(hmon, &mut info) };
    if ok.as_bool() {
        Some(info.rcWork)
    } else {
        None
    }
}

/// 监视器的完整矩形（含任务栏区域）。
pub fn monitor_bounds(hwnd: HWND) -> Option<RECT> {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok: BOOL = unsafe { GetMonitorInfoW(hmon, &mut info) };
    if ok.as_bool() {
        Some(info.rcMonitor)
    } else {
        None
    }
}

/// 包含指定屏幕点的监视器工作区。
pub fn monitor_work_area_at(x: i32, y: i32) -> Option<RECT> {
    let hmon = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok: BOOL = unsafe { GetMonitorInfoW(hmon, &mut info) };
    if ok.as_bool() {
        Some(info.rcWork)
    } else {
        None
    }
}