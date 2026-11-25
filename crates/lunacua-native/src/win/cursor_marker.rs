use windows::Win32::UI::WindowsAndMessaging::{GetCursorInfo, CURSORINFO, CURSOR_SHOWING};

use crate::error::{Error, Result};

pub(super) fn position() -> Result<Option<(i32, i32)>> {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetCursorInfo(&mut info) }.map_err(|e| Error::HResult {
        call: "GetCursorInfo",
        hr: e.code().0,
    })?;
    Ok((info.flags == CURSOR_SHOWING).then_some((info.ptScreenPos.x, info.ptScreenPos.y)))
}

/// 只绘制捕获期间保持不动的指针，避免将采样位置标到另一帧上。
pub(super) fn stationary(before: Option<(i32, i32)>, after: Option<(i32, i32)>) -> Option<(i32, i32)> {
    before.filter(|_| before == after)
}

// 原始截图像素；箭头尖端 (0, 0) 对应系统光标热点。
const ARROW: [(f32, f32); 7] = [
    (0.0, 0.0), (0.0, 17.0), (4.25, 13.0), (7.75, 20.0),
    (11.0, 18.25), (7.5, 11.5), (14.0, 11.5),
];

/// 到箭头轮廓的有符号距离，内部为负；用于抗锯齿描边和连续泛光。
fn arrow_distance(x: f32, y: f32) -> f32 {
    let mut inside = false;
    let mut distance_squared = f32::INFINITY;
    for i in 0..ARROW.len() {
        let (ax, ay) = ARROW[i];
        let (bx, by) = ARROW[(i + 1) % ARROW.len()];
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        distance_squared = distance_squared.min((x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2));
        if (ay > y) != (by > y) && x < ax + (y - ay) * dx / dy {
            inside = !inside;
        }
    }
    distance_squared.sqrt() * if inside { -1.0 } else { 1.0 }
}

/// 在 BGRA 截图中绘制红色箭头、实心黑边和蓝色泛光。
pub(super) fn paint(pixels: &mut [u8], pitch: u32, width: u32, height: u32, x: i32, y: i32) {
    // 箭头本体 14 × 20 个原图像素，四周各留 6 像素泛光。
    for py in (y - 6).max(0)..(y + 26).min(height as i32) {
        for px in (x - 6).max(0)..(x + 20).min(width as i32) {
            let dy = (py - y) as f32 + 0.5;
            let distance = arrow_distance((px - x) as f32 + 0.5, dy);
            let offset = py as usize * pitch as usize + px as usize * 4;
            let pixel = &mut pixels[offset..offset + 3];
            let glow_distance = (distance - 2.0).max(0.0);
            blend(pixel, [255.0, 133.0, 42.0], 0.85 * (-glow_distance.powi(2) / 5.0).exp());
            blend(pixel, [0.0; 3], (2.5 - distance).clamp(0.0, 1.0));
            let gradient = (dy / 20.0).clamp(0.0, 1.0);
            blend(pixel, [72.0 - gradient * 25.0, 55.0 - gradient * 35.0, 255.0 - gradient * 30.0],
                (0.5 - distance).clamp(0.0, 1.0));
        }
    }
}

fn blend(pixel: &mut [u8], color: [f32; 3], alpha: f32) {
    for channel in 0..3 {
        let old = pixel[channel] as f32;
        pixel[channel] = (old + (color[channel] - old) * alpha).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_tip_matches_hotspot_and_clips_at_edges() {
        let mut pixels = vec![128; 80 * 80 * 4];
        assert_eq!(arrow_distance(0.0, 0.0), 0.0);
        assert!(arrow_distance(2.0, 5.0) < 0.0);
        paint(&mut pixels, 320, 80, 80, 40, 40);
        assert_eq!(&pixels[..4], &[128; 4]);
        let red = &pixels[(45 * 80 + 42) * 4..][..4];
        assert!(red[2] > 230 && red[1] < 60 && red[0] < 80);
        assert_eq!(red[3], 128);
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            if pixel != [128; 4] {
                assert!((34..60).contains(&(index % 80)) && (34..66).contains(&(index / 80)));
            }
        }
        paint(&mut pixels, 320, 80, 80, 0, 0);
        paint(&mut pixels, 320, 80, 80, 79, 79);
    }

    #[test]
    fn moving_or_hidden_cursor_has_no_position_marker() {
        assert_eq!(stationary(Some((-50, 20)), Some((-50, 20))), Some((-50, 20)));
        assert_eq!(stationary(Some((10, 20)), Some((11, 20))), None);
        assert_eq!(stationary(None, None), None);
    }
}
