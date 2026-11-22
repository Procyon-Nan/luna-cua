//! 诊断：为什么某个顶层窗口被过滤掉。
//!
//! 枚举所有顶层窗口，逐条打印每个过滤判据的结果。

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, GetWindow,
};

fn main() {
    unsafe extern "system" fn callback(hwnd: HWND, _lparam: LPARAM) -> BOOL {
        unsafe { inspect(hwnd) };
        BOOL(1)
    }

    // SAFETY: 回调只做查询。
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM(0));
    }
}

unsafe fn inspect(hwnd: HWND) {
    let visible = IsWindowVisible(hwnd).as_bool();
    let iconic = IsIconic(hwnd).as_bool();
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let toolwindow = ex & 0x00000080 != 0;
    let owner = match GetWindow(hwnd, GW_OWNER) {
        Ok(o) => !o.is_invalid(),
        Err(_) => false,
    };
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    let mut buf = [0u16; 256];
    let n = GetClassNameW(hwnd, &mut buf);
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    let len = GetWindowTextLengthW(hwnd);
    let mut title = vec![0u16; (len + 1).max(1) as usize];
    let n = if len > 0 {
        GetWindowTextW(hwnd, &mut title)
    } else {
        0
    };
    let title = String::from_utf16_lossy(&title[..n.max(0) as usize]);
    let pid = lunacua_native::win::process::pid_of_window(hwnd);

    let verdict = lunacua_native::win::window::is_usable_top_level(hwnd);
    if verdict || !class.contains("IME") {
        println!(
            "{:#010x} pid={pid:<6} visible={visible:<5} iconic={iconic:<5} tool={toolwindow:<5} \
             owner={owner:<5} cloaked={cloaked:<3} class={class:<40} verdict={verdict}  {title}",
            hwnd.0 as usize
        );
    }
}