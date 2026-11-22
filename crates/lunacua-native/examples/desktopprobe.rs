//! 桌面截图探针：整显示器捕获，校验几何字段与 JPEG 合法性。

use lunacua_native::win::capture::Capturer;
use lunacua_native::win::window::Rect;

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();
    let foreground = lunacua_native::win::input::foreground_window();
    if foreground.0.is_null() {
        println!("no foreground window");
        std::process::exit(1);
    }
    let Some(bounds) = lunacua_native::win::dpi::monitor_bounds(foreground) else {
        println!("monitor_bounds returned None");
        std::process::exit(1);
    };
    let area = Rect {
        x: bounds.left,
        y: bounds.top,
        width: bounds.right - bounds.left,
        height: bounds.bottom - bounds.top,
    };
    println!("desktop area = {area:?}");

    let mut capturer = Capturer::new();
    let started = std::time::Instant::now();
    match capturer.capture_rect(foreground, area, 1600) {
        Ok(shot) => {
            println!(
                "captured {}x{} (source {}x{}) at ({}, {}) -> {} bytes in {:?}",
                shot.width,
                shot.height,
                shot.source_width,
                shot.source_height,
                shot.origin_x,
                shot.origin_y,
                shot.jpeg.len(),
                started.elapsed()
            );
            let valid = shot.jpeg.starts_with(&[0xFF, 0xD8]) && shot.jpeg.ends_with(&[0xFF, 0xD9]);
            println!("valid jpeg = {valid}");
            let path = std::env::temp_dir().join("lunacua-desktop.jpg");
            let _ = std::fs::write(&path, &shot.jpeg);
            println!("written to {}", path.display());

            assert!(valid, "not a JPEG");
            assert_eq!(shot.origin_x, area.x, "originX");
            assert_eq!(shot.origin_y, area.y, "originY");
            assert_eq!(shot.source_width, area.width as u32, "source width");
            assert!(shot.width <= 1600, "scaled width exceeds max");
            println!("ok");
        }
        Err(e) => {
            println!("capture failed: {e}");
            std::process::exit(1);
        }
    }
}