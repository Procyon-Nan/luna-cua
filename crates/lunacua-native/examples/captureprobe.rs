//! 截图链路冒烟测试：WGC → D3D11 回读 → WIC 裁剪缩放 → JPEG。
//!
//! 运行：`cargo run --example captureprobe`

use lunacua_native::win::capture::{capture_supported, Capturer};
use lunacua_native::win::window::{is_usable_top_level, list_windows};
use windows::Win32::Foundation::HWND;

fn main() {
    println!("WGC supported = {}", capture_supported());

    let windows = match list_windows() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("list_windows failed: {e}");
            return;
        }
    };
    println!("windows = {}", windows.len());
    for w in &windows {
        println!("  {:?} {} [{}] {}", w.id, w.process_name, w.class_name, w.title);
    }

    let target = windows
        .iter()
        .find(|w| w.bounds.width > 400 && w.bounds.height > 300)
        .or_else(|| windows.first());
    let Some(target) = target else {
        println!("no target window");
        return;
    };

    let hwnd = HWND(target.id.hwnd as *mut _);
    println!(
        "\ntarget = {} bounds = {:?} usable = {}",
        target.process_name,
        target.bounds,
        is_usable_top_level(hwnd)
    );

    let mut capturer = Capturer::new();
    for max_width in [0u32, 1280, 768] {
        let started = std::time::Instant::now();
        match capturer.capture_window(hwnd, max_width) {
            Ok(shot) => {
                let jpeg = &shot.jpeg;
                println!(
                    "max_width={max_width:5} -> {} bytes in {:?}",
                    jpeg.len(),
                    started.elapsed()
                );
                // JPEG 魔数校验：FF D8 开头，FF D9 结尾。
                let ok = jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.ends_with(&[0xFF, 0xD9]);
                println!("  valid jpeg = {ok}");
                if max_width == 768 {
                    let path = std::env::temp_dir().join("lunacua-capture-probe.jpg");
                    if std::fs::write(&path, jpeg).is_ok() {
                        println!("  written to {}", path.display());
                    }
                }
            }
            Err(e) => println!("max_width={max_width:5} -> error: {e}"),
        }
    }
}