//! 逐个窗口截图，判断「截到别的窗口」是几何问题还是合成问题。
//!
//! 输出每个窗口的 DWM 边界、前台状态、抓到的 JPEG 尺寸，并落盘到临时目录。

use lunacua_native::win::capture::Capturer;
use lunacua_native::win::input;
use lunacua_native::win::window::list_windows;
use windows::Win32::Foundation::HWND;

fn main() {
    let foreground = input::foreground_window();
    println!("foreground = {:#x}", foreground.0 as usize);

    let windows = list_windows().unwrap_or_default();
    let mut capturer = Capturer::new();
    for w in &windows {
        let hwnd = HWND(w.id.hwnd as *mut _);
        print!(
            "{:<24} {:>10} bounds={:?} fg={}",
            w.process_name,
            format!("{:#x}", w.id.hwnd),
            w.bounds,
            w.id.hwnd == foreground.0 as isize
        );
        match capturer.capture_window(hwnd, 400) {
            Ok(shot) => {
                let jpeg = &shot.jpeg;
                let path = std::env::temp_dir().join(format!("luna-win-{}.jpg", w.id.hwnd));
                let _ = std::fs::write(&path, jpeg);
                println!(" -> {} bytes  {}", jpeg.len(), path.display());
            }
            Err(e) => println!(" -> error: {e}"),
        }
    }
}