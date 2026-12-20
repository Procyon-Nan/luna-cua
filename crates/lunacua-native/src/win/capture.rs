//! 窗口截图：WGC 抓显示器 → D3D11 回读 → WIC 裁剪缩放 → JPEG。
//!
//! 按显示器缓存 WGC 会话，窗口观察时裁剪到目标矩形。
//! WIC 同步裁剪、缩放并编码 JPEG。
//!
//! 像素格式：WGC 桌面帧是 `B8G8R8A8UIntNormalized`，staging 纹理同格式，
//! `GUID_WICPixelFormat32bppBGR` 直接接受，不需要换序。

use windows::core::{Interface, BOOL};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_FLAG,
    D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ_WRITE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Imaging::{
    IWICBitmapClipper, IWICBitmapEncoder, IWICBitmapFrameEncode, IWICBitmapScaler,
    IWICBitmapSource, IWICFormatConverter, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICRect, CLSID_WICImagingFactory, GUID_ContainerFormatJpeg,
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

/// 一帧回读后的 CPU 位图。
struct Frame {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

struct CaptureSession {
    monitor: isize,
    include_cursor: bool,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        // 显式关闭：帧池晚于会话关闭会在部分驱动上留下一次访问违例。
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
}

/// 截图器。按显示器缓存 WGC 会话。
pub struct Capturer {
    session: Option<CaptureSession>,
}

impl Capturer {
    pub fn new() -> Self {
        Capturer { session: None }
    }

    /// 抓取窗口区域，返回 JPEG 与几何。
    ///
    /// `max_width = 0` 表示保持原尺寸。
    pub fn capture_window(&mut self, hwnd: HWND, max_width: u32) -> Result<Shot> {
        let bounds = window_bounds(hwnd)?;
        self.capture_rect(hwnd, bounds, max_width, CursorStyle::Hidden)
    }

    /// 抓取一块屏幕区域（物理像素，屏幕坐标）。
    ///
    /// 窗口截图与整桌面截图走同一条路径：WGC 只有显示器级捕获，任何「区域
    /// 截图」都是先抓显示器再裁剪。
    pub fn capture_rect(&mut self, hwnd_for_monitor: HWND, area: Rect, max_width: u32, cursor_style: CursorStyle) -> Result<Shot> {
        let include_cursor = cursor_style == CursorStyle::System;
        // SAFETY: 纯查询。
        let monitor = unsafe { MonitorFromWindow(hwnd_for_monitor, MONITOR_DEFAULTTONEAREST) };
        if monitor.0.is_null() {
            return Err(Error::Win32 {
                call: "MonitorFromWindow",
                code: 0,
            });
        }

        if self.session.as_ref().is_none_or(|s| s.monitor != monitor.0 as isize || s.include_cursor != include_cursor) {
            self.session = Some(CaptureSession::new(monitor, include_cursor)?);
        }

        let session = self.session.as_mut().expect("session just ensured");
        let before = cursor_style.position()?;
        let frame = session.grab()?;
        let marker = cursor_marker::stationary(before, cursor_style.position()?);

        let (origin_x, origin_y) = monitor_origin(monitor)?;
        let crop = Rect {
            x: area.x - origin_x,
            y: area.y - origin_y,
            width: area.width,
            height: area.height,
        };
        if crop.x < 0
            || crop.y < 0
            || crop.x + crop.width > frame.width as i32
            || crop.y + crop.height > frame.height as i32
        {
            // 窗口跨显示器或显示器配置刚变化。丢弃会话，下次重建。
            self.invalidate();
            return Err(Error::WindowBoundsChanged);
        }

        let (jpeg, width, height) = session.with_pixels(&frame, |pixels, pitch| unsafe {
            encode(pixels, pitch, (frame.width, frame.height), crop, max_width,
                marker.map(|(x, y)| (x - origin_x, y - origin_y)))
        })?;
        Ok(Shot {
            jpeg,
            origin_x: area.x,
            origin_y: area.y,
            source_width: crop.width as u32,
            source_height: crop.height as u32,
            width,
            height,
        })
    }

    /// 丢弃缓存的会话（显示器配置变化、设备丢失、抓取范围越界）。
    pub fn invalidate(&mut self) {
        self.session = None;
    }
}

/// Capture every visible monitor into one image in virtual-screen pixel coordinates.
pub fn capture_desktop(max_width: u32, cursor_style: CursorStyle) -> Result<Shot> {
    capture_monitors(displays()?, max_width, cursor_style)
}

/// Display numbers are one-based and follow display_layout's physical ordering.
pub fn capture_display(index: usize, overview: bool, max_width: u32, style: CursorStyle) -> Result<(Shot, Option<Vec<u8>>)> {
    let mut monitors = displays()?;
    if !(1..=monitors.len()).contains(&index) {
        return Err(Error::InvalidParams { detail: format!("unknown display {index}") });
    }
    let selected = monitors.remove(index - 1);
    let sheet = if overview && !monitors.is_empty() { Some(contact_sheet(monitors, index)?) } else { None };
    Ok((capture_monitors(vec![selected], max_width, style)?, sheet))
}

fn capture_monitors(monitors: Vec<(HMONITOR, Rect)>, max_width: u32, cursor_style: CursorStyle) -> Result<Shot> {
    let include_cursor = cursor_style == CursorStyle::System;
    let before = cursor_style.position()?;
    let bounds = monitors.iter().map(|(_, rect)| *rect).reduce(union)
        .ok_or(Error::Unsupported { feature: "desktop capture without visible displays" })?;
    let full = Rect { x: 0, y: 0, width: bounds.width, height: bounds.height };
    let dimensions = (full.width as u32, full.height as u32);
    let mut canvas = Vec::new();
    if monitors.len() > 1 {
        // WIC accepts a u32 buffer length. Empty spaces between displays remain black.
        let len = dimensions.0.checked_mul(dimensions.1).and_then(|n| n.checked_mul(4))
            .ok_or(Error::Unsupported { feature: "desktop exceeds WIC bitmap size" })?;
        canvas.try_reserve_exact(len as usize).map_err(|_| Error::Internal {
            detail: format!("unable to allocate desktop bitmap ({len} bytes)"),
        })?;
        canvas.resize(len as usize, 0);
    }
    let encode_desktop = |pixels: &mut [u8], pitch| {
        let marker = cursor_marker::stationary(before, cursor_style.position()?)
            .map(|(x, y)| (x - bounds.x, y - bounds.y));
        let (jpeg, width, height) = unsafe { encode(pixels, pitch, dimensions, full, max_width, marker) }?;
        Ok(Shot {
            jpeg, width, height, origin_x: bounds.x, origin_y: bounds.y,
            source_width: dimensions.0, source_height: dimensions.1,
        })
    };
    for (monitor, rect) in monitors {
        // A fresh WGC session yields a frame after the action that requested this capture.
        let mut session = CaptureSession::new(monitor, include_cursor)?;
        let frame = session.grab()?;
        if frame.width != rect.width as u32 || frame.height != rect.height as u32 {
            return Err(Error::WindowBoundsChanged);
        }
        if canvas.is_empty() {
            return session.with_pixels(&frame, encode_desktop);
        }
        session.with_pixels(&frame, |pixels, pitch| {
            place_display(&mut canvas, bounds, rect, pixels, pitch);
            Ok(())
        })?;
    }
    encode_desktop(&mut canvas, dimensions.0 * 4)
}

pub fn display_layout() -> Result<Vec<Rect>> {
    Ok(displays()?.into_iter().map(|(_, bounds)| bounds).collect())
}

fn displays() -> Result<Vec<(HMONITOR, Rect)>> {
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, area: *mut RECT, arg: LPARAM) -> BOOL {
        let r = unsafe { *area };
        let displays = unsafe { &mut *(arg.0 as *mut Vec<(HMONITOR, Rect)>) };
        displays.push((monitor, Rect {
            x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top,
        }));
        BOOL(1)
    }
    let mut monitors: Vec<(HMONITOR, Rect)> = Vec::new();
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
fn contact_sheet(monitors: Vec<(HMONITOR, Rect)>, selected: usize) -> Result<Vec<u8>> {
    const TILE: (usize, usize) = (320, 200);
    let cols = monitors.len().min(3);
    let w = TILE.0 * cols;
    let h = TILE.1 * monitors.len().div_ceil(cols);
    let mut sheet = vec![24u8; w * h * 4];
    for (i, (monitor, _)) in monitors.into_iter().enumerate() {
        let mut session = CaptureSession::new(monitor, false)?;
        let frame = session.grab()?;
        let (sw, sh) = (frame.width as usize, frame.height as usize);
        let scale = (312.0 / sw as f32).min(192.0 / sh as f32);
        let (tw, th) = ((sw as f32 * scale) as usize, (sh as f32 * scale) as usize);
        let left = i % cols * TILE.0 + (TILE.0 - tw) / 2;
        let top = i / cols * TILE.1 + (TILE.1 - th) / 2;
        session.with_pixels(&frame, |pixels, pitch| {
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
    let rect = Rect { x: 0, y: 0, width: w as i32, height: h as i32 };
    let (jpeg, _, _) = unsafe { encode(&mut sheet, w as u32 * 4, (w as u32, h as u32), rect, 0, None) }?;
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

fn place_display(canvas: &mut [u8], bounds: Rect, monitor: Rect, pixels: &[u8], pitch: u32) {
    let stride = bounds.width as usize * 4;
    let offset = (monitor.y - bounds.y) as usize * stride + (monitor.x - bounds.x) as usize * 4;
    let bytes = monitor.width as usize * 4;
    for (row, src) in pixels.chunks_exact(pitch as usize).enumerate() {
        let dst = offset + row * stride;
        canvas[dst..dst + bytes].copy_from_slice(&src[..bytes]);
    }
}

impl Default for Capturer {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureSession {
    fn new(monitor: HMONITOR, include_cursor: bool) -> Result<Self> {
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

            let interop: IGraphicsCaptureItemInterop =
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .map_err(|e| Error::HResult {
                        call: "GraphicsCaptureItem interop factory",
                        hr: e.code().0,
                    })?;
            let item: GraphicsCaptureItem =
                interop
                    .CreateForMonitor(monitor)
                    .map_err(|e| Error::HResult {
                        call: "CreateForMonitor",
                        hr: e.code().0,
                    })?;
            let size = item.Size().map_err(|e| Error::HResult {
                call: "GraphicsCaptureItem.Size",
                hr: e.code().0,
            })?;

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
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
            session.SetIsCursorCaptureEnabled(include_cursor).map_err(|e| Error::HResult {
                call: "SetIsCursorCaptureEnabled",
                hr: e.code().0,
            })?;
            // 边框开关在 Windows 11 才可用，失败无害。
            let _ = session.SetIsBorderRequired(false);
            session.StartCapture().map_err(|e| Error::HResult {
                call: "StartCapture",
                hr: e.code().0,
            })?;

            let context = device.GetImmediateContext().map_err(|e| Error::HResult {
                call: "GetImmediateContext",
                hr: e.code().0,
            })?;

            Ok(CaptureSession {
                monitor: monitor.0 as isize,
                include_cursor,
                frame_pool,
                session,
                device,
                context,
            })
        }
    }

    /// 取一帧，拷进可回读的 staging 纹理。
    fn grab(&mut self) -> Result<Frame> {
        // SAFETY: COM 调用；纹理尺寸从 desc 读出后即为有效值。
        unsafe {
            // 等待帧池提供下一帧；最多检查 50 次，每次间隔 4 ms。
            let mut frame = None;
            for _ in 0..50 {
                if let Ok(f) = self.frame_pool.TryGetNextFrame() {
                    frame = Some(f);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
            let frame = frame.ok_or(Error::Timeout {
                op: "FrameArrived",
                ms: 200,
            })?;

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

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: D3D11_BIND_FLAG(0).0 as u32,
                CPUAccessFlags: (D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE).0 as u32,
                MiscFlags: 0,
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
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, &source, 0, None);

            Ok(Frame {
                texture: staging,
                width: desc.Width,
                height: desc.Height,
            })
        }
    }

    /// Borrow the staging texture only while it is mapped. RowPitch may include padding.
    fn with_pixels<T>(&mut self, frame: &Frame, use_pixels: impl FnOnce(&mut [u8], u32) -> Result<T>) -> Result<T> {
        // SAFETY: Map/Unmap 严格配对，映射内存只在 Unmap 前使用。
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(
                    &frame.texture,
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
                mapped.pData.cast::<u8>(), mapped.RowPitch as usize * frame.height as usize,
            );
            let result = use_pixels(pixels, mapped.RowPitch);
            self.context.Unmap(&frame.texture, 0);
            result
        }
    }
}

/// 从整屏 BGRA 缓冲裁剪出窗口区域，缩放后编码为 JPEG。
///
/// 裁剪与缩放都交给 WIC：`IWICBitmapClipper` 产出窗口区域，
/// `IWICBitmapScaler` 用 Fant 插值缩放（文字最清晰的一档），
/// `IWICBitmapFrameEncode::WriteSource` 直接消费，CPU 侧只有一次 `Map`。
unsafe fn encode(
    src: &mut [u8],
    pitch: u32,
    screen: (u32, u32),
    crop: Rect,
    max_width: u32,
    marker: Option<(i32, i32)>,
) -> Result<(Vec<u8>, u32, u32)> {
    if let Some((x, y)) = marker.filter(|&(x, y)| crop.contains(x, y)) {
        cursor_marker::paint(src, pitch, screen.0, screen.1, x, y);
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
            screen.0,
            screen.1,
            &GUID_WICPixelFormat32bppBGR,
            pitch,
            src,
        )
        .map_err(|e| Error::HResult {
            call: "WIC.CreateBitmapFromMemory",
            hr: e.code().0,
        })?;

    let clipper: IWICBitmapClipper = factory.CreateBitmapClipper().map_err(|e| Error::HResult {
        call: "WIC.CreateBitmapClipper",
        hr: e.code().0,
    })?;
    let clip_rect = WICRect {
        X: crop.x,
        Y: crop.y,
        Width: crop.width,
        Height: crop.height,
    };
    clipper
        .Initialize(&bitmap, &clip_rect)
        .map_err(|e| Error::HResult {
            call: "IWICBitmapClipper.Initialize",
            hr: e.code().0,
        })?;

    let (out_w, out_h) = scaled_size(crop.width, crop.height, max_width);
    let mut source: IWICBitmapSource = clipper.cast().map_err(
        |e| Error::HResult {
            call: "IWICBitmapClipper as IWICBitmapSource",
            hr: e.code().0,
        },
    )?;
    if (out_w, out_h) != (crop.width as u32, crop.height as u32) {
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

fn scaled_size(width: i32, height: i32, max_width: u32) -> (u32, u32) {
    let (w, h) = (width.max(1) as u32, height.max(1) as u32);
    if max_width == 0 || w <= max_width {
        return (w, h);
    }
    let scale = max_width as f64 / w as f64;
    (max_width, ((h as f64 * scale).round() as u32).max(1))
}

/// 显示器左上角在虚拟桌面里的坐标。
fn monitor_origin(monitor: HMONITOR) -> Result<(i32, i32)> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: cbSize 已按结构体实际大小填写。
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(Error::Win32 {
            call: "GetMonitorInfoW",
            code: unsafe { windows::Win32::Foundation::GetLastError().0 },
        });
    }
    Ok((info.rcMonitor.left, info.rcMonitor.top))
}

/// 供上层检查：当前系统是否支持 WGC。
pub fn capture_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_respects_negative_origins_gaps_and_padded_gpu_rows() {
        let left = Rect { x: -2, y: -1, width: 2, height: 2 };
        let primary = Rect { x: 0, y: 0, width: 1, height: 2 };
        let bounds = union(primary, left);
        assert_eq!(bounds, Rect { x: -2, y: -1, width: 3, height: 3 });
        let mut canvas = [0; 3 * 3 * 4];
        let left_bgra = [1u32, 2, 99, 3, 4, 99].map(u32::to_le_bytes).concat();
        let right_bgra = [5u32, 6].map(u32::to_le_bytes).concat();
        place_display(&mut canvas, bounds, left, &left_bgra, 12);
        place_display(&mut canvas, bounds, primary, &right_bgra, 4);
        let actual: Vec<_> = canvas.chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap())).collect();
        assert_eq!(actual, [1, 2, 0, 3, 4, 5, 0, 0, 6]);
    }
}
