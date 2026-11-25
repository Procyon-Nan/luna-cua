//! 系统光标抑制探针：验证子进程起得来、抑制生效、**父进程崩溃后自动复原**。
//!
//! 三个模式：
//!
//! - `--system-cursor-manager --parent-pid <pid>`：光标管理器子进程（与
//!   `lunacua-helper` 的同一入口一致）。
//! - `--victim`：启动管理器、抑制光标、然后 `process::exit(0)` 直接退出。
//!   **不走 `Drop`**，模拟 helper 崩溃，用于验证子进程的兜底复原。
//! - 默认：拉起 victim，验证抑制生效；victim 退出后验证光标复原。
//!
//! 判定方式：读系统光标的单色掩码位图（`GetIconInfo` 的 `hbmMask`），
//! 逐行判断。我们的空白光标是 AND 全 1、XOR 全 0，所以掩码里恰好一半的行
//! 全 1、另一半全 0。真实光标（箭头、I 型、手型）总会有混合位。
//!
//! 不能用「句柄变了没有」判断：`SetSystemCursor` 把位图**复制**进系统槽位，
//! 句柄值在抑制前后不变。也不能用「是不是单色」判断：I 型光标本身就是单色的。

use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read, Write};
use std::time::{Duration, Instant};

use lunacua_native::win::cursor_manager::{self, CursorManager};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, RGBQUAD,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CopyIcon, DestroyIcon, GetCursorInfo, GetIconInfo, CURSORINFO, HCURSOR, ICONINFO,
};

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(parent) = cursor_manager::child_mode_parent(&args) {
        match parent {
            Some(pid) => cursor_manager::run_child(pid).expect("cursor manager child"),
            None => {
                eprintln!("missing parent pid");
                std::process::exit(2);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--victim") {
        let manager = CursorManager::spawn().expect("spawn");
        manager.suppress().expect("suppress");
        println!("victim ready pid={}", manager.child_pid());
        let _ = std::io::stdout().flush();
        // 等到 stdin 出现一个字节再退出，父进程才有窗口观察抑制状态。
        let mut byte = [0u8; 1];
        let _ = std::io::stdin().read(&mut byte);
        // 关键：绕过 Drop。父进程「崩溃」时不会发出 restore。
        std::process::exit(0);
    }

    let before = describe();
    println!("before     = {before}");

    let exe = std::env::current_exe().expect("current exe");
    let mut victim = std::process::Command::new(&exe)
        .arg("--victim")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn victim");
    let mut stdin = victim.stdin.take().expect("victim stdin");
    let mut reader = BufReader::new(victim.stdout.take().expect("victim stdout"));
    let mut line = String::new();
    reader.read_line(&mut line).expect("read victim ready");
    println!("victim: {}", line.trim());
    if !line.starts_with("victim ready") {
        println!("FAIL: victim did not report ready");
        std::process::exit(1);
    }

    let suppressed = describe();
    println!("suppressed = {suppressed}");

    // 放行 victim：它绕过 Drop 直接退出，模拟崩溃。
    let _ = stdin.write_all(b"x");
    drop(stdin);
    let status = victim.wait().expect("wait victim");
    println!("victim exited with {status}");

    let restored = wait_for_restore(Duration::from_secs(3));
    println!("restored   = {restored}");

    let mut ok = true;
    if !suppressed.contains("blank") {
        println!("FAIL: system cursor is not blank while suppressed");
        ok = false;
    }
    if restored.contains("blank") {
        println!("FAIL: system cursor is still blank after the owning process died");
        ok = false;
    }
    println!("{}", if ok { "cursor probe ok" } else { "cursor probe failed" });
    if !ok {
        std::process::exit(1);
    }
}

/// 「空白光标 / 真实光标 / 读不出来」。
fn describe() -> String {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` 在整个调用期间有效。
    unsafe {
        let _ = GetCursorInfo(&mut info);
    }
    let kind = match is_blank(info.hCursor) {
        Some(true) => "blank",
        Some(false) => "opaque",
        None => "unreadable",
    };
    format!("handle=0x{:x} {kind}", info.hCursor.0 as usize)
}

fn wait_for_restore(limit: Duration) -> String {
    let deadline = Instant::now() + limit;
    let mut last = describe();
    while Instant::now() < deadline {
        if !last.contains("blank") {
            return last;
        }
        std::thread::sleep(Duration::from_millis(50));
        last = describe();
    }
    last
}

/// 光标位图是否是「完全透明」的空白光标。
///
/// 单色掩码位图是 2×高度：上半 AND、下半 XOR。空白光标是 AND 全 1、XOR 全 0，
/// 因此读回来恰好一半的行全 1、一半的行全 0。真实光标的掩码里一定有混合位。
fn is_blank(cursor: HCURSOR) -> Option<bool> {
    // SAFETY: 句柄来自 `GetCursorInfo`；复制出的图标由本函数销毁。
    unsafe {
        let copy = CopyIcon(cursor.into()).ok()?;
        let mut icon = ICONINFO::default();
        let read = GetIconInfo(copy, &mut icon).is_ok();
        let _ = DestroyIcon(copy);
        if !read || icon.hbmMask.is_invalid() {
            return None;
        }
        let blank = mask_rows_uniform(icon.hbmMask);
        let _ = DeleteObject(icon.hbmMask.into());
        if !icon.hbmColor.is_invalid() {
            let _ = DeleteObject(icon.hbmColor.into());
        }
        blank
    }
}

/// 掩码位图的每一行是否都只含 0x00 或 0xff，且两类行各占一半。
fn mask_rows_uniform(bitmap: HBITMAP) -> Option<bool> {
    // SAFETY: `bitmap` 是刚由 `GetIconInfo` 复制出的位图。
    unsafe {
        let mut bm = BITMAP::default();
        let bytes = GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        );
        if bytes == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            return None;
        }
        let width = bm.bmWidth as usize;
        let height = bm.bmHeight as usize;
        // 1bpp 的每行按 32 位对齐。
        let stride = width.div_ceil(32) * 4;
        let mut pixels = vec![0u8; stride * height];
        // GetDIBits 写入 1bpp 的两个调色板项；绑定中的 BITMAPINFO 只声明一个。
        #[repr(C)]
        struct MonoBitmapInfo {
            header: BITMAPINFOHEADER,
            colors: [RGBQUAD; 2],
        }
        let mut info = MonoBitmapInfo {
            header: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bm.bmWidth,
                biHeight: bm.bmHeight,
                biPlanes: 1,
                biBitCount: 1,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            colors: [RGBQUAD::default(); 2],
        };
        let dc: HDC = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut c_void),
            (&raw mut info).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if lines as usize != height {
            return None;
        }

        let mut ones = 0usize;
        let mut zeros = 0usize;
        for row in pixels.chunks_exact(stride) {
            if row.iter().all(|&b| b == 0xff) {
                ones += 1;
            } else if row.iter().all(|&b| b == 0x00) {
                zeros += 1;
            } else {
                return Some(false);
            }
        }
        Some(ones * 2 == height && zeros * 2 == height)
    }
}
