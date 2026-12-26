//! 隔离评估用两帧 RGBA 调用桌面目标检查，输入顺序为观察帧、派发前帧。
use std::io::{self, Read};

use lunacua_native::win::capture::{CursorStyle, DesktopFrame};
use lunacua_native::win::window::Rect;

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1).map(|s| s.parse::<i32>().unwrap());
    let [width, height, x, y] = std::array::from_fn(|_| args.next().unwrap());
    let bounds = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let pitch = width as u32 * 4;
    let mut pixels = vec![0; pitch as usize * height as usize];
    let mut input = io::stdin().lock();
    input.read_exact(&mut pixels)?;
    let frame = DesktopFrame::new(bounds, &pixels, pitch, CursorStyle::Hidden);
    input.read_exact(&mut pixels)?;
    let area = frame.target_area(x, y, bounds).unwrap();
    let start = (area.y * width + area.x) as usize * 4;
    println!("{}", frame.changed(area, &pixels[start..], pitch));
    Ok(())
}
