//! 覆盖层探针：验证独立覆盖层进程能建窗口、能画、能被截图排除、能干净退出。
//!
//! 判定依据：
//!
//! - 覆盖层进程起得来并回 `Ready`（D3D / D2D / DComp 链建成功）。
//! - 覆盖层窗口带 `WDA_EXCLUDEFROMCAPTURE`：用 `GetWindowDisplayAffinity`
//!   回读。这条保证模型截图里看不到自己的光标。
//! - 下发 `Cursor` / `Pill` / 多次移动后进程仍然存活。
//! - `Shutdown` 后窗口消失，不留盖住屏幕的僵尸窗口。
//!
//! 覆盖层是透明窗口，内容画在 DComp surface 上，没有 `GetDC` 可读的像素，
//! 所以这里验证「渲染链建起来且多帧绘制不崩」，不做逐像素比对。

use std::time::{Duration, Instant};

use lunacua_native::win::overlay::client::Overlay;
use lunacua_native::win::overlay::protocol::Pulse;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
};

/// 覆盖层的窗口类名。与 `renderer.rs` 里的注册名一致。
const OVERLAY_CLASS: &str = "LunaComputerUseCursorOverlay";

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();

    let started = Instant::now();
    // Cargo 将示例放在 <profile>/examples/，覆盖层放在 <profile>/。
    let exe = std::env::current_exe().expect("locate Cargo example");
    let binary = exe.ancestors().nth(2).expect("Cargo profile directory").join("lunacua-overlay.exe");
    let mut overlay = match Overlay::spawn(Some(binary)) {
        Ok(overlay) => overlay,
        Err(e) => {
            println!("spawn failed: {e}");
            std::process::exit(1);
        }
    };
    println!("ready in {:?}, pid={}", started.elapsed(), overlay.pid());

    let hwnd = find_overlay_window();
    let Some(hwnd) = hwnd else {
        println!("FAIL: overlay window not found after Ready");
        std::process::exit(1);
    };

    overlay.resize(0, 0, 1920, 1080).expect("resize");
    overlay.cursor(960, 540, false, None).expect("cursor");
    overlay
        .cursor(
            960,
            540,
            true,
            Some(Pulse {
                remaining_ms: 320,
                total_ms: 320,
            }),
        )
        .expect("cursor pulse");
    overlay
        .pill(Some("Luna is using your computer · Esc to cancel"))
        .expect("pill");
    std::thread::sleep(Duration::from_millis(400));

    let affinity = display_affinity(hwnd);
    println!(
        "window 0x{:x} display affinity = {:#x} (need {:#x})",
        hwnd.0 as usize,
        affinity,
        WDA_EXCLUDEFROMCAPTURE.0
    );

    // 连续移动：验证多帧绘制不崩（每帧都会 Commit + DwmFlush）。
    for step in 0..8 {
        overlay
            .cursor(400 + step * 90, 300 + step * 40, false, None)
            .expect("cursor sweep");
    }
    std::thread::sleep(Duration::from_millis(200));

    let mut ok = true;
    if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
        println!("FAIL: overlay window is not excluded from capture");
        ok = false;
    }
    if find_overlay_window().is_none() {
        println!("FAIL: overlay window disappeared while drawing");
        ok = false;
    }

    let pid = overlay.pid();
    overlay.shutdown();
    let gone = wait_gone(Duration::from_millis(1500));
    println!("overlay {pid} exited = {gone}");
    if !gone {
        println!("FAIL: overlay window survived shutdown");
        ok = false;
    }

    println!("{}", if ok { "overlay probe ok" } else { "overlay probe failed" });
    if !ok {
        std::process::exit(1);
    }
}

fn display_affinity(hwnd: HWND) -> u32 {
    let mut affinity = 0u32;
    // SAFETY: 句柄来自枚举结果。
    unsafe {
        if GetWindowDisplayAffinity(hwnd, &mut affinity).is_err() {
            return 0;
        }
    }
    affinity
}

fn find_overlay_window() -> Option<HWND> {
    struct Search {
        found: Option<HWND>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` 指向调用栈上的 `Search`，在枚举期间有效。
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut buffer = [0u16; 128];
        // SAFETY: 缓冲区大小已给出。
        let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if len > 0 && String::from_utf16_lossy(&buffer[..len as usize]) == OVERLAY_CLASS {
            search.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut search = Search { found: None };
    // SAFETY: 回调只读写 `search`，它在调用期间有效。
    unsafe {
        let _ = EnumWindows(
            Some(callback),
            LPARAM(&mut search as *mut Search as isize),
        );
    }
    search.found
}

fn wait_gone(limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if find_overlay_window().is_none() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    find_overlay_window().is_none()
}
