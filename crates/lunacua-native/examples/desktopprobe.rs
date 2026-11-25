//! Validate the full-desktop image against Windows virtual-screen geometry.
use lunacua_native::win::{capture::{capture_desktop, CursorStyle}, dpi};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn main() {
    dpi::init_dpi_awareness().unwrap();
    let (x, y, w, h) = unsafe {
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
         GetSystemMetrics(SM_CXVIRTUALSCREEN) as u32, GetSystemMetrics(SM_CYVIRTUALSCREEN) as u32)
    };
    for (style, max_width) in [(CursorStyle::Hidden, 0), (CursorStyle::System, 1600), (CursorStyle::Highlight, 0)] {
        let shot = capture_desktop(max_width, style).expect("full desktop image");
        assert_eq!((shot.origin_x, shot.origin_y, shot.source_width, shot.source_height), (x, y, w, h));
        assert!(shot.jpeg.starts_with(&[0xff, 0xd8]) && shot.jpeg.ends_with(&[0xff, 0xd9]));
        assert_eq!(shot.width, if max_width == 0 { w } else { w.min(max_width) });
        assert_eq!(shot.height, ((h as f64 * shot.width as f64 / w as f64).round() as u32).max(1));
        println!("desktop {}x{} from {w}x{h} at ({x}, {y}), {} JPEG bytes", shot.width, shot.height, shot.jpeg.len());
    }
}
