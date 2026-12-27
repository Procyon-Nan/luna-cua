//! WGC 捕获显示器，D3D11 按区域回读，WIC 缩放并编码 JPEG。
//!
//! 回合内复用 D3D11 设备和显示器捕获对象，等待变化时仅在本次请求内复用 WGC 会话。
//!
//! 像素格式：WGC 桌面帧是 `B8G8R8A8UIntNormalized`，staging 纹理同格式，
//! `GUID_WICPixelFormat32bppBGR` 直接接受，不需要换序。

use std::time::{Duration, Instant};

use windows::core::{Interface, BOOL};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ_WRITE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::Graphics::Imaging::{
    IWICBitmapEncoder, IWICBitmapFrameEncode, IWICBitmapScaler,
    IWICBitmapSource, IWICFormatConverter, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, CLSID_WICImagingFactory, GUID_ContainerFormatJpeg,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPBAG2};
use windows::Win32::System::Com::{
    CoCreateInstance, CLSCTX_INPROC_SERVER, STREAM_SEEK_END, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_R4};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use crate::error::{Error, Result};
use crate::win::window::{window_bounds, Rect};
use crate::win::cursor_marker;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Hidden,
    System,
    Highlight,
}

impl CursorStyle {
    fn position(self) -> Result<Option<(i32, i32)>> {
        if self == Self::Highlight { cursor_marker::position() } else { Ok(None) }
    }
}

/// WIC 的 ImageQuality 范围为 0.0 至 1.0。
const JPEG_QUALITY: f32 = 0.8;

type Display = (HMONITOR, Rect);

struct CaptureDevice {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    items: Vec<(Display, GraphicsCaptureItem)>,
}

struct CaptureSession {
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}

/// WGC SystemRelativeTime 与 QPC 使用同一时钟，单位为 100 ns。
fn capture_time() -> Result<i64> {
    let (mut ticks, mut frequency) = (0, 0);
    unsafe {
        QueryPerformanceFrequency(&mut frequency).map_err(|e| Error::HResult {
            call: "QueryPerformanceFrequency", hr: e.code().0,
        })?;
        QueryPerformanceCounter(&mut ticks).map_err(|e| Error::HResult {
            call: "QueryPerformanceCounter", hr: e.code().0,
        })?;
    }
    Ok((i128::from(ticks) * 10_000_000 / i128::from(frequency)) as i64)
}

impl CaptureSession {
    fn next_frame(&self, after: Option<i64>) -> Result<Option<Direct3D11CaptureFrame>> {
        let frame = match self.frame_pool.TryGetNextFrame() {
            Ok(frame) => frame,
            // windows-rs 把成功返回的空接口转换为 Error::empty()。
            Err(e) if e.code().is_ok() => return Ok(None),
            Err(e) => return Err(Error::HResult {
                call: "Direct3D11CaptureFramePool.TryGetNextFrame", hr: e.code().0,
            }),
        };
        if let Some(start) = after {
            let time = frame.SystemRelativeTime().map_err(|e| Error::HResult {
                call: "Direct3D11CaptureFrame.SystemRelativeTime", hr: e.code().0,
            })?;
            if time.Duration <= start { return Ok(None); }
        }
        Ok(Some(frame))
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        // 先停止采集，再关闭帧池。
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}

/// 一张截图。
pub struct Shot {
    pub jpeg: Vec<u8>,
    /// 裁出的区域在屏幕坐标里的原点（物理像素）。
    pub origin_x: i32,
    pub origin_y: i32,
    /// 裁剪区域的物理像素尺寸（缩放前）。
    pub source_width: u32,
    pub source_height: u32,
    /// 编码后的像素尺寸（缩放后）。
    pub width: u32,
    pub height: u32,
    /// 仅桌面主图保留缩放、标注和 JPEG 编码前的亮度。
    pub desktop: Option<DesktopFrame>,
}

pub struct DesktopFrame {
    bounds: Rect,
    luma: Vec<u8>,
    cursor: CursorStyle,
}

fn luma(pixel: &[u8]) -> u8 {
    ((pixel[0] as u16 + 2 * pixel[1] as u16 + pixel[2] as u16) / 4) as u8
}

impl DesktopFrame {
    /// 按行跳过 D3D 的对齐填充。每个物理像素保留一个亮度字节。
    pub fn new(bounds: Rect, pixels: &[u8], pitch: u32, cursor: CursorStyle) -> Self {
        let width = bounds.width as usize;
        let mut values = Vec::with_capacity(width * bounds.height as usize);
        for row in pixels.chunks_exact(pitch as usize) {
            values.extend(row[..width * 4].chunks_exact(4).map(luma));
        }
        Self { bounds, luma: values, cursor }
    }

    /// 相对上次交付的主图抽样。每屏最多比较 160 × 90 个点，忽略零散变化。
    pub fn substantially_changed(&self, area: Rect, pixels: &[u8], pitch: u32) -> bool {
        let (left, top) = self.bounds.to_local(area.x, area.y);
        let width = area.width as usize;
        let height = area.height as usize;
        let (cols, rows) = (width.min(160), height.min(90));
        let threshold = (cols * rows * 3).div_ceil(100);
        let mut changes = 0;
        for j in 0..rows {
            let y = (2 * j + 1) * height / (2 * rows);
            let old = (top as usize + y) * self.bounds.width as usize + left as usize;
            let row = &pixels[y * pitch as usize..];
            for i in 0..cols {
                let x = (2 * i + 1) * width / (2 * cols);
                if self.luma[old + x].abs_diff(luma(&row[x * 4..])) > 32 {
                    changes += 1;
                    if changes >= threshold { return true; }
                }
            }
        }
        false
    }

    /// 横向覆盖目标及相邻文字，纵向避开相邻行。坐标均为物理屏幕像素。
    pub fn target_area(&self, x: i32, y: i32, display: Rect) -> Option<Rect> {
        let strip = Rect { x: x - 96, y: y - 16, width: 192, height: 32 };
        intersection(intersection(strip, display)?, self.bounds)
    }

    pub fn changed(&self, area: Rect, pixels: &[u8], pitch: u32) -> bool {
        let (x, y) = self.bounds.to_local(area.x, area.y);
        let width = area.width as usize;
        let mut changes = 0;
        for (i, row) in pixels.chunks(pitch as usize).take(area.height as usize).enumerate() {
            let start = (y as usize + i) * self.bounds.width as usize + x as usize;
            let before = &self.luma[start..start + width];
            for (old, new) in before.iter().zip(row.chunks_exact(4)) {
                // 忽略轻微变色和少量像素变化，如闪烁的插入符。
                if old.abs_diff(luma(new)) > 48 {
                    changes += 1;
                    if changes >= 80 { return true; }
                }
            }
        }
        false
    }
}

/// 由当前回合持有，首次截图时创建设备。
#[derive(Default)]
pub struct Capturer {
    device: Option<CaptureDevice>,
}

impl Capturer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 抓取窗口区域，返回 JPEG 与几何。
    ///
    /// `max_width = 0` 表示保持原尺寸。
    pub fn capture_window(&mut self, hwnd: HWND, max_width: u32) -> Result<Shot> {
        let bounds = window_bounds(hwnd)?;
        self.capture_rect(hwnd, bounds, max_width, CursorStyle::Hidden)
    }

    /// 按物理边界选择所有相交的显示器，窗口句柄不参与选屏。
    pub fn capture_rect(&mut self, _hwnd: HWND, area: Rect, max_width: u32, style: CursorStyle) -> Result<Shot> {
        let displays = self.displays()?;
        let regions = window_regions(&displays, area)?;
        let shot = self.capture_regions(&regions, max_width, style, false)?;
        if self.displays()? != displays {
            return Err(Error::WindowBoundsChanged);
        }
        Ok(shot)
    }

    pub fn capture_desktop(&mut self, max_width: u32, style: CursorStyle) -> Result<Shot> {
        let regions: Vec<_> = self.displays()?.into_iter().map(Region::full).collect();
        self.capture_regions(&regions, max_width, style, true)
    }

    /// 显示器编号从 1 开始，顺序与 display_layout 一致。
    pub fn capture_display(
        &mut self,
        index: usize,
        overview: bool,
        max_width: u32,
        style: CursorStyle,
    ) -> Result<(Shot, Option<Vec<u8>>)> {
        let mut monitors = self.displays()?;
        if !(1..=monitors.len()).contains(&index) {
            return Err(Error::InvalidParams { detail: format!("unknown display {index}") });
        }
        let selected = monitors.remove(index - 1);
        let sheet = if overview && !monitors.is_empty() {
            Some(contact_sheet(self, monitors, index)?)
        } else {
            None
        };
        let shot = self.capture_regions(&[Region::full(selected)], max_width, style, true)?;
        Ok((shot, sheet))
    }

    pub fn check_target(&mut self, frame: &DesktopFrame, x: i32, y: i32) -> Result<()> {
        let display = self.displays()?.into_iter().find(|(_, r)| r.contains(x, y))
            .ok_or(Error::ObservationInvalidated { reason: "no display at target" })?;
        let area = frame.target_area(x, y, display.1)
            .ok_or(Error::ObservationInvalidated { reason: "target outside observed display" })?;
        self.with_pixels(Region { display, area }, frame.cursor, None, |pixels, pitch| {
            if frame.changed(area, pixels, pitch) {
                return Err(Error::ObservationInvalidated { reason: "desktop target changed" });
            }
            Ok(())
        })
    }

    /// 只在本次等待中保留采集会话。中间帧不编码，也不替换坐标所绑定的主图。
    pub fn wait_for_change(&mut self, baseline: &DesktopFrame, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let after = Some(capture_time()?);
        let displays = self.displays()?;
        self.with_device(|device| {
            let mut sources = Vec::new();
            for display in displays {
                if intersection(baseline.bounds, display.1) == Some(display.1) {
                    sources.push((Region::full(display), device.start(display, false)?));
                }
            }
            let mut next = Instant::now();
            loop {
                super::action::ensure_input_frame()?;
                let now = Instant::now();
                if now >= deadline { return Ok(()); }
                if now < next {
                    std::thread::sleep((next.min(deadline) - now).min(Duration::from_millis(25)));
                    continue;
                }
                let mut sampled = false;
                for (region, source) in &sources {
                    // 帧池容量为 2，跳过积压的旧帧。
                    let Some(first) = source.next_frame(after)? else { continue };
                    let frame = source.next_frame(after)?.unwrap_or(first);
                    sampled = true;
                    if device.read_frame(*region, &frame, |pixels, pitch| {
                        Ok(baseline.substantially_changed(region.area, pixels, pitch))
                    })? {
                        return Ok(());
                    }
                }
                next = now + Duration::from_millis(if sampled { 250 } else { 16 });
            }
        })
    }

    fn displays(&mut self) -> Result<Vec<Display>> {
        let displays = displays()?;
        if let Some(device) = &mut self.device {
            device.items.retain(|(key, _)| displays.contains(key));
        }
        Ok(displays)
    }

    pub fn invalidate(&mut self) {
        self.device = None;
    }

    fn capture_regions(
        &mut self,
        regions: &[Region],
        max_width: u32,
        style: CursorStyle,
        desktop: bool,
    ) -> Result<Shot> {
        let bounds = regions.iter().map(|r| r.area).reduce(union)
            .ok_or(Error::Unsupported { feature: "desktop capture without visible displays" })?;
        let after = if desktop { Some(capture_time()?) } else { None };
        let before = style.position()?;
        let encode_image = |pixels: &mut [u8], pitch| {
            let desktop = desktop.then(|| DesktopFrame::new(bounds, pixels, pitch, style));
            let marker = cursor_marker::stationary(before, style.position()?)
                .filter(|&(x, y)| bounds.contains(x, y))
                .map(|(x, y)| bounds.to_local(x, y));
            let size = (bounds.width as u32, bounds.height as u32);
            let (jpeg, width, height) = unsafe { encode(pixels, pitch, size, max_width, marker) }?;
            Ok(Shot {
                jpeg, width, height, desktop, origin_x: bounds.x, origin_y: bounds.y,
                source_width: size.0, source_height: size.1,
            })
        };
        if let [region] = regions {
            return self.with_pixels(*region, style, after, encode_image);
        }

        // WIC 使用 u32 表示缓冲区长度，显示器之间的空隙保留为黑色。
        let len = (bounds.width as u32).checked_mul(bounds.height as u32).and_then(|n| n.checked_mul(4))
            .ok_or(Error::Unsupported { feature: "desktop exceeds WIC bitmap size" })?;
        let mut canvas = Vec::new();
        canvas.try_reserve_exact(len as usize).map_err(|_| Error::Internal {
            detail: format!("unable to allocate desktop bitmap ({len} bytes)"),
        })?;
        canvas.resize(len as usize, 0);
        for &region in regions {
            self.with_pixels(region, style, after, |pixels, pitch| {
                place_region(&mut canvas, bounds, region.area, pixels, pitch);
                Ok(())
            })?;
        }
        encode_image(&mut canvas, bounds.width as u32 * 4)
    }

    fn with_device<T>(&mut self, run: impl FnOnce(&mut CaptureDevice) -> Result<T>) -> Result<T> {
        let mut device = match self.device.take() {
            Some(device) => device,
            None => CaptureDevice::new()?,
        };
        let result = run(&mut device)?;
        self.device = Some(device);
        Ok(result)
    }

    fn with_pixels<T>(
        &mut self,
        region: Region,
        style: CursorStyle,
        after: Option<i64>,
        use_pixels: impl FnOnce(&mut [u8], u32) -> Result<T>,
    ) -> Result<T> {
        self.with_device(|device| {
            let capture = device.start(region.display, style == CursorStyle::System)?;
            for _ in 0..50 {
                if let Some(frame) = capture.next_frame(after)? {
                    return device.read_frame(region, &frame, use_pixels);
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            Err(Error::Timeout { op: "FrameArrived", ms: 200 })
        })
    }
}

pub fn capture_desktop(max_width: u32, style: CursorStyle) -> Result<Shot> {
    Capturer::new().capture_desktop(max_width, style)
}

pub fn capture_display(index: usize, overview: bool, max_width: u32, style: CursorStyle) -> Result<(Shot, Option<Vec<u8>>)> {
    Capturer::new().capture_display(index, overview, max_width, style)
}

#[derive(Clone, Copy)]
struct Region {
    display: Display,
    /// 当前显示器内需要回读的部分，使用虚拟桌面的物理坐标。
    area: Rect,
}

impl Region {
    fn full(display: Display) -> Self {
        Self { display, area: display.1 }
    }

    fn source_box(self) -> D3D11_BOX {
        let origin = self.display.1;
        D3D11_BOX {
            left: (self.area.x - origin.x) as u32,
            top: (self.area.y - origin.y) as u32,
            right: (self.area.right() - origin.x) as u32,
            bottom: (self.area.bottom() - origin.y) as u32,
            front: 0,
            back: 1,
        }
    }
}

fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = a.right().min(b.right()) - x;
    let height = a.bottom().min(b.bottom()) - y;
    let rect = Rect { x, y, width, height };
    rect.is_valid().then_some(rect)
}

fn window_regions(displays: &[Display], window: Rect) -> Result<Vec<Region>> {
    let mut regions: Vec<Region> = Vec::new();
    let mut covered = 0i64;
    for &display in displays {
        let Some(area) = intersection(display.1, window) else { continue };
        // 同一像素只能来自一块屏幕，重叠面积不能抵消屏幕间的空隙。
        if regions.iter().any(|other| intersection(other.area, area).is_some()) {
            return Err(Error::WindowBoundsChanged);
        }
        covered += i64::from(area.width) * i64::from(area.height);
        regions.push(Region { display, area });
    }
    if regions.is_empty() || covered != i64::from(window.width) * i64::from(window.height) {
        return Err(Error::WindowBoundsChanged);
    }
    Ok(regions)
}

pub fn display_layout() -> Result<Vec<Rect>> {
    Ok(displays()?.into_iter().map(|(_, bounds)| bounds).collect())
}

fn displays() -> Result<Vec<Display>> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, area: *mut RECT, arg: LPARAM) -> BOOL {
        let r = unsafe { *area };
        let displays = unsafe { &mut *(arg.0 as *mut Vec<Display>) };
        displays.push((monitor, Rect {
            x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top,
        }));
        BOOL(1)
    }
    let mut monitors: Vec<Display> = Vec::new();
    // With no DC and no clip, the callback rectangles are in virtual-screen coordinates.
    if !unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut monitors as *mut _ as isize)) }.as_bool() {
        return Err(Error::Win32 { call: "EnumDisplayMonitors", code: unsafe { GetLastError().0 } });
    }
    monitors.sort_by_key(|(_, r)| (r.x, r.y, r.width, r.height));
    Ok(monitors)
}

pub fn pointer_display(layout: &[Rect]) -> Result<usize> {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }
        .map_err(|e| Error::Win32 { call: "GetCursorPos", code: e.code().0 as u32 })?;
    layout.iter().position(|r| r.contains(p.x, p.y)).map(|i| i + 1)
        .ok_or(Error::ObservationInvalidated { reason: "pointer outside display layout" })
}

// Sample directly from each mapped BGRA frame. Only the small sheet is held in memory.
fn contact_sheet(capturer: &mut Capturer, monitors: Vec<Display>, selected: usize) -> Result<Vec<u8>> {
    const TILE: (usize, usize) = (320, 200);
    let cols = monitors.len().min(3);
    let w = TILE.0 * cols;
    let h = TILE.1 * monitors.len().div_ceil(cols);
    let mut sheet = vec![24u8; w * h * 4];
    for (i, display) in monitors.into_iter().enumerate() {
        let (sw, sh) = (display.1.width as usize, display.1.height as usize);
        let scale = (312.0 / sw as f32).min(192.0 / sh as f32);
        let (tw, th) = ((sw as f32 * scale) as usize, (sh as f32 * scale) as usize);
        let left = i % cols * TILE.0 + (TILE.0 - tw) / 2;
        let top = i / cols * TILE.1 + (TILE.1 - th) / 2;
        capturer.with_pixels(Region::full(display), CursorStyle::Hidden, None, |pixels, pitch| {
            for y in 0..th {
                for x in 0..tw {
                    let src = y * sh / th * pitch as usize + x * sw / tw * 4;
                    let dst = ((top + y) * w + left + x) * 4;
                    sheet[dst..dst + 4].copy_from_slice(&pixels[src..src + 4]);
                }
            }
            Ok(())
        })?;
        let number = if i + 1 < selected { i + 1 } else { i + 2 };
        draw_number(&mut sheet[(top * w + left) * 4..], w, number);
    }
    let (jpeg, _, _) = unsafe { encode(&mut sheet, w as u32 * 4, (w as u32, h as u32), 0, None) }?;
    Ok(jpeg)
}

fn draw_number(pixels: &mut [u8], stride: usize, number: usize) {
    // 3×5 digits, four pixels per cell, with a solid margin for contrast.
    const DIGITS: [[u8; 5]; 10] = [
        [7,5,5,5,7], [2,6,2,2,7], [7,1,7,4,7], [7,1,7,1,7], [5,5,7,1,1],
        [7,4,7,1,7], [7,4,7,5,7], [7,1,1,1,1], [7,5,7,5,7], [7,5,7,1,7],
    ];
    for (i, digit) in number.to_string().bytes().enumerate() {
        let rows = DIGITS[(digit - b'0') as usize];
        for y in 0..28 {
            for x in 0..20 {
                let offset = (y * stride + i * 20 + x) * 4;
                let lit = (4..24).contains(&y) && (4..16).contains(&x) && rows[y / 4 - 1] & (8 >> (x / 4)) != 0;
                pixels[offset..offset+4].copy_from_slice(if lit { &[255; 4] } else { &[180, 65, 20, 255] });
            }
        }
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, width: a.right().max(b.right()) - x, height: a.bottom().max(b.bottom()) - y }
}

fn place_region(canvas: &mut [u8], bounds: Rect, area: Rect, pixels: &[u8], pitch: u32) {
    let stride = bounds.width as usize * 4;
    let offset = (area.y - bounds.y) as usize * stride + (area.x - bounds.x) as usize * 4;
    let bytes = area.width as usize * 4;
    for (row, src) in pixels.chunks_exact(pitch as usize).enumerate() {
        let dst = offset + row * stride;
        canvas[dst..dst + bytes].copy_from_slice(&src[..bytes]);
    }
}

impl CaptureDevice {
    fn new() -> Result<Self> {
        // SAFETY: 全部是 COM/WinRT 调用；接口由 RAII 管理。
        // 截图线程使用 MTA：WGC 的自由线程帧池与 D3D 设备都不需要 STA 消息泵。
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                Default::default(),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
            .map_err(|e| Error::HResult {
                call: "D3D11CreateDevice",
                hr: e.code().0,
            })?;
            let device = device.ok_or(Error::HResult {
                call: "D3D11CreateDevice",
                hr: 0,
            })?;

            let dxgi_device: IDXGIDevice = device.cast().map_err(|e| Error::HResult {
                call: "ID3D11Device as IDXGIDevice",
                hr: e.code().0,
            })?;
            let inspectable =
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device).map_err(|e| Error::HResult {
                    call: "CreateDirect3D11DeviceFromDXGIDevice",
                    hr: e.code().0,
                })?;
            let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| Error::HResult {
                call: "IDirect3DDevice cast",
                hr: e.code().0,
            })?;

            let context = device.GetImmediateContext().map_err(|e| Error::HResult {
                call: "GetImmediateContext",
                hr: e.code().0,
            })?;

            Ok(Self { device, context, winrt_device, items: Vec::new() })
        }
    }

    fn item(&mut self, display: Display) -> Result<GraphicsCaptureItem> {
        if let Some((_, item)) = self.items.iter().find(|(key, _)| *key == display) {
            return Ok(item.clone());
        }
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| Error::HResult {
                call: "GraphicsCaptureItem interop factory",
                hr: e.code().0,
            })?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(display.0) }
            .map_err(|e| Error::HResult { call: "CreateForMonitor", hr: e.code().0 })?;
        self.items.push((display, item.clone()));
        Ok(item)
    }

    fn start(&mut self, display: Display, include_cursor: bool) -> Result<CaptureSession> {
        let item = self.item(display)?;
        let size = item.Size().map_err(|e| Error::HResult {
            call: "GraphicsCaptureItem.Size",
            hr: e.code().0,
        })?;
        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| Error::HResult {
            call: "CreateFreeThreaded",
            hr: e.code().0,
        })?;
        let session = frame_pool
            .CreateCaptureSession(&item)
            .map_err(|e| Error::HResult {
                call: "CreateCaptureSession",
                hr: e.code().0,
            })?;
        let capture = CaptureSession { frame_pool, session };
        capture.session.SetIsCursorCaptureEnabled(include_cursor).map_err(|e| Error::HResult {
            call: "SetIsCursorCaptureEnabled",
            hr: e.code().0,
        })?;
        // 边框开关在 Windows 11 才可用，失败无害。
        let _ = capture.session.SetIsBorderRequired(false);
        capture.session.StartCapture().map_err(|e| Error::HResult {
            call: "StartCapture",
            hr: e.code().0,
        })?;
        Ok(capture)
    }

    fn read_frame<T>(
        &self, region: Region, frame: &Direct3D11CaptureFrame,
        use_pixels: impl FnOnce(&mut [u8], u32) -> Result<T>,
    ) -> Result<T> {
        let bounds = region.display.1;
        let texture = unsafe {
            let content = frame.ContentSize().map_err(|e| Error::HResult {
                call: "Direct3D11CaptureFrame.ContentSize",
                hr: e.code().0,
            })?;
            if (content.Width, content.Height) != (bounds.width, bounds.height) {
                return Err(Error::WindowBoundsChanged);
            }
            let surface = frame.Surface().map_err(|e| Error::HResult {
                call: "Direct3D11CaptureFrame.Surface",
                hr: e.code().0,
            })?;
            let access: IDirect3DDxgiInterfaceAccess =
                surface.cast().map_err(|e| Error::HResult {
                    call: "IDirect3DSurface as IDirect3DDxgiInterfaceAccess",
                    hr: e.code().0,
                })?;
            let source: ID3D11Texture2D = access.GetInterface().map_err(|e| Error::HResult {
                call: "GetInterface(ID3D11Texture2D)",
                hr: e.code().0,
            })?;

            self.copy_region(&source, region)?
        };
        // SAFETY: Map/Unmap 严格配对，映射内存只在 Unmap 前使用。
        let result = unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(
                    &texture,
                    0,
                    D3D11_MAP_READ_WRITE,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|e| Error::HResult {
                    call: "ID3D11DeviceContext.Map",
                    hr: e.code().0,
                })?;

            let pixels = std::slice::from_raw_parts_mut(
                mapped.pData.cast::<u8>(), mapped.RowPitch as usize * region.area.height as usize,
            );
            let result = use_pixels(pixels, mapped.RowPitch);
            self.context.Unmap(&texture, 0);
            result
        };
        result
    }

    fn copy_region(&self, source: &ID3D11Texture2D, region: Region) -> Result<ID3D11Texture2D> {
        let bounds = region.display.1;
        // SAFETY: 交集以显示器左上角为原点，目标纹理与交集等大。
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            if (desc.Width, desc.Height) != (bounds.width as u32, bounds.height as u32) {
                return Err(Error::WindowBoundsChanged);
            }

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: region.area.width as u32,
                Height: region.area.height as u32,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: (D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE).0 as u32,
                ..Default::default()
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            self.device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .map_err(|e| Error::HResult {
                    call: "CreateTexture2D(staging)",
                    hr: e.code().0,
                })?;
            let staging = staging.ok_or(Error::HResult {
                call: "CreateTexture2D(staging)",
                hr: 0,
            })?;
            let source_box = region.source_box();
            self.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, source, 0, Some(&source_box));

            Ok(staging)
        }
    }
}

/// 对已裁剪或合成的 BGRA 图像统一缩放并编码。
unsafe fn encode(
    src: &mut [u8],
    pitch: u32,
    size: (u32, u32),
    max_width: u32,
    marker: Option<(i32, i32)>,
) -> Result<(Vec<u8>, u32, u32)> {
    if let Some((x, y)) = marker {
        cursor_marker::paint(src, pitch, size.0, size.1, x, y);
    }
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| {
            Error::HResult {
                call: "CoCreateInstance(WICImagingFactory)",
                hr: e.code().0,
            }
        })?;

    let bitmap = factory
        .CreateBitmapFromMemory(
            size.0,
            size.1,
            &GUID_WICPixelFormat32bppBGR,
            pitch,
            src,
        )
        .map_err(|e| Error::HResult {
            call: "WIC.CreateBitmapFromMemory",
            hr: e.code().0,
        })?;

    let (out_w, out_h) = scaled_size(size, max_width);
    let mut source: IWICBitmapSource = bitmap.into();
    if (out_w, out_h) != size {
        let scaler: IWICBitmapScaler = factory.CreateBitmapScaler().map_err(|e| Error::HResult {
            call: "WIC.CreateBitmapScaler",
            hr: e.code().0,
        })?;
        scaler
            .Initialize(&source, out_w, out_h, WICBitmapInterpolationModeFant)
            .map_err(|e| Error::HResult {
                call: "IWICBitmapScaler.Initialize",
                hr: e.code().0,
            })?;
        source = scaler.cast().map_err(|e| Error::HResult {
            call: "IWICBitmapScaler as IWICBitmapSource",
            hr: e.code().0,
        })?;
    }

    // JPEG 编码器只接受 24bppBGR，源是 32bppBGR，必须过一次格式转换。
    let converter: IWICFormatConverter = factory.CreateFormatConverter().map_err(|e| Error::HResult {
        call: "WIC.CreateFormatConverter",
        hr: e.code().0,
    })?;
    converter
        .Initialize(
            &source,
            &GUID_WICPixelFormat24bppBGR,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .map_err(|e| Error::HResult {
            call: "IWICFormatConverter.Initialize",
            hr: e.code().0,
        })?;
    let source: IWICBitmapSource = converter.cast().map_err(|e| Error::HResult {
        call: "IWICFormatConverter as IWICBitmapSource",
        hr: e.code().0,
    })?;

    // COM owns and grows the stream as the JPEG encoder writes.
    let stream = CreateStreamOnHGlobal(Default::default(), true).map_err(|e| Error::HResult {
        call: "CreateStreamOnHGlobal",
        hr: e.code().0,
    })?;
    let encoder: IWICBitmapEncoder = factory
        .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
        .map_err(|e| Error::HResult {
            call: "WIC.CreateEncoder",
            hr: e.code().0,
        })?;
    encoder
        .Initialize(&stream, WICBitmapEncoderNoCache)
        .map_err(|e| Error::HResult {
            call: "IWICBitmapEncoder.Initialize",
            hr: e.code().0,
        })?;

    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut options = None;
    encoder
        .CreateNewFrame(&mut frame, &mut options)
        .map_err(|e| Error::HResult {
            call: "IWICBitmapEncoder.CreateNewFrame",
            hr: e.code().0,
        })?;
    let frame = frame.ok_or(Error::HResult {
        call: "IWICBitmapEncoder.CreateNewFrame",
        hr: 0,
    })?;

    if let Some(bag) = &options {
        set_image_quality(bag, JPEG_QUALITY);
    }
    frame
        .Initialize(options.as_ref())
        .map_err(|e| Error::HResult {
            call: "IWICBitmapFrameEncode.Initialize",
            hr: e.code().0,
        })?;
    frame.SetSize(out_w, out_h).map_err(|e| Error::HResult {
        call: "IWICBitmapFrameEncode.SetSize",
        hr: e.code().0,
    })?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame
        .SetPixelFormat(&mut format)
        .map_err(|e| Error::HResult {
            call: "IWICBitmapFrameEncode.SetPixelFormat",
            hr: e.code().0,
        })?;
    if format != GUID_WICPixelFormat24bppBGR {
        return Err(Error::Unsupported {
            feature: "JPEG encoder does not accept 24bppBGR input",
        });
    }
    frame
        .WriteSource(&source, std::ptr::null())
        .map_err(|e| Error::HResult {
            call: "IWICBitmapFrameEncode.WriteSource",
            hr: e.code().0,
        })?;
    frame.Commit().map_err(|e| Error::HResult {
        call: "IWICBitmapFrameEncode.Commit",
        hr: e.code().0,
    })?;
    encoder.Commit().map_err(|e| Error::HResult {
        call: "IWICBitmapEncoder.Commit",
        hr: e.code().0,
    })?;

    let mut size = 0u64;
    stream.Seek(0, STREAM_SEEK_END, Some(&mut size)).map_err(|e| Error::HResult {
        call: "IStream.Seek(END)", hr: e.code().0,
    })?;
    let size = u32::try_from(size).map_err(|_| Error::Unsupported {
        feature: "JPEG output exceeds IStream read size",
    })?;
    stream.Seek(0, STREAM_SEEK_SET, None).map_err(|e| Error::HResult {
        call: "IStream.Seek(SET)", hr: e.code().0,
    })?;
    let mut out = vec![0u8; size as usize];
    let mut read = 0;
    stream.Read(out.as_mut_ptr().cast(), size, Some(&mut read)).ok().map_err(|e| Error::HResult {
        call: "IStream.Read", hr: e.code().0,
    })?;
    if read != size {
        return Err(Error::Internal { detail: format!("IStream.Read returned {read} of {size} JPEG bytes") });
    }
    Ok((out, out_w, out_h))
}

/// 设置 JPEG 质量。失败不回退——质量参数缺失时 WIC 用 75，与预期差别不大，
/// 不值得为它中断整条截图路径。
unsafe fn set_image_quality(
    bag: &windows::Win32::System::Com::StructuredStorage::IPropertyBag2,
    quality: f32,
) {
    let mut name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
    let prop = PROPBAG2 {
        // PROPBAG2_TYPE_DATA = 1。填 0 会让编码器拒绝整个属性包
        // （WINCODEC_ERR_VALUEOUTOFRANGE，0x88982F05）。
        dwType: 1,
        vt: VARENUM(VT_R4.0),
        cfType: 0,
        dwHint: 0,
        pstrName: windows::core::PWSTR(name.as_mut_ptr()),
        clsid: Default::default(),
    };
    let mut value = VARIANT::default();
    let inner = &mut *value.Anonymous.Anonymous;
    inner.vt = VT_R4;
    inner.Anonymous.fltVal = quality;
    let _ = bag.Write(1, &prop, &value);
}

fn scaled_size((w, h): (u32, u32), max_width: u32) -> (u32, u32) {
    if max_width == 0 || w <= max_width {
        return (w, h);
    }
    let scale = max_width as f64 / w as f64;
    (max_width, ((h as f64 * scale).round() as u32).max(1))
}

/// 供上层检查：当前系统是否支持 WGC。
pub fn capture_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_wait_ignores_small_motion_and_compares_to_the_original_display() {
        let bounds = Rect { x: -160, y: 0, width: 320, height: 90 };
        let right = Rect { x: 0, width: 160, ..bounds };
        let frame = DesktopFrame::new(bounds, &vec![0; 320 * 90 * 4], 1280, CursorStyle::Hidden);
        let mut pixels = vec![0; 672 * 90];
        for row in pixels.chunks_exact_mut(672) { row[640..].fill(255); }
        pixels[..672 * 2].fill(255);
        assert!(!frame.substantially_changed(right, &pixels, 672));
        pixels[672 * 2..672 * 4].fill(255);
        assert!(frame.substantially_changed(right, &pixels, 672));
    }

    #[test]
    fn target_check_uses_screen_coordinates_and_skips_pitch_padding() {
        let display = Rect { x: -300, y: 20, width: 300, height: 100 };
        let mut image = vec![255; 1280 * 100];
        for row in image.chunks_mut(1280) { row[1200..].fill(0); }
        let frame = DesktopFrame::new(display, &image, 1280, CursorStyle::Hidden);
        let area = frame.target_area(-2, 60, display).unwrap();
        assert_eq!(area, Rect { x: -98, y: 44, width: 98, height: 32 });
        let mut patch = vec![0; 512 * 32];
        for row in patch.chunks_mut(512) {
            row[..98 * 4].fill(255);
            row[40..44].fill(0); // 一列插入符
        }
        assert!(!frame.changed(area, &patch, 512));
        for row in patch.chunks_mut(512).take(12) {
            row[..12 * 4].fill(0);
        }
        assert!(frame.changed(area, &patch, 512));
    }

    #[test]
    fn window_crops_use_local_texture_coordinates_and_require_full_coverage() {
        let left = Rect { x: -800, y: 100, width: 800, height: 600 };
        let right = Rect { x: 0, y: 0, width: 1200, height: 900 };
        let screens = [left, right].map(|rect| (HMONITOR::default(), rect));
        let window = Rect { x: -50, y: 110, width: 80, height: 40 };
        let regions = window_regions(&screens, window).unwrap();
        let a = regions[0].source_box();
        let b = regions[1].source_box();
        assert_eq!((a.left, a.top, a.right, a.bottom), (750, 10, 800, 50));
        assert_eq!((b.left, b.top, b.right, b.bottom), (0, 110, 30, 150));
        for area in [Rect { y: 99, ..window }, Rect { x: -801, ..window }] {
            assert!(matches!(window_regions(&screens, area), Err(Error::WindowBoundsChanged)));
        }
    }

    #[test]
    fn composite_respects_negative_origins_gaps_and_padded_gpu_rows() {
        let left = Rect { x: -2, y: -1, width: 2, height: 2 };
        let primary = Rect { x: 0, y: 0, width: 1, height: 2 };
        let bounds = union(primary, left);
        assert_eq!(bounds, Rect { x: -2, y: -1, width: 3, height: 3 });
        let mut canvas = [0; 3 * 3 * 4];
        let left_bgra = [1u32, 2, 99, 3, 4, 99].map(u32::to_le_bytes).concat();
        let right_bgra = [5u32, 6].map(u32::to_le_bytes).concat();
        place_region(&mut canvas, bounds, left, &left_bgra, 12);
        place_region(&mut canvas, bounds, primary, &right_bgra, 4);
        let actual: Vec<_> = canvas.chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect();
        assert_eq!(actual, [1, 2, 0, 3, 4, 5, 0, 0, 6]);
    }
}
