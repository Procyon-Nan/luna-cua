//! 透明覆盖层：DirectComposition 合成 D2D 绘制的内容。
//!
//! - **一个不可激活的置顶窗口**占住整个虚拟桌面，`WS_EX_NOREDIRECTIONBITMAP`
//!   让 DirectComposition 直接接管这块区域，不需要 DWM 重定向位图。
//! - **D3D11 设备**（失败退回 WARP）→ D2D 设备 → DComp 设备 → `IDCompositionSurface`。
//!   没有交换链：内容画在 surface 上，DComp 负责合成。
//! - 使用 `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` 将覆盖层排除在捕获之外。
//! - `EndDraw` 或 `Commit` 失败后重建渲染资源。
//!
//! 绘制内容：箭头光标（按压时缩小） + 点击波纹 + 底部居中状态条。

use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{HWND, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_WINDING, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice3, IDCompositionDesktopDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SW_SHOWNOACTIVATE,
    WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DESTROY, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_numerics::Vector2;

use super::protocol::{Event, Mark, Pulse, Shape};

/// 箭头光标轮廓，以热点 (0,0) 为原点。
const CURSOR_SHAPE: &[(f32, f32)] = &[
    (0.0, 0.0),
    (0.0, 21.0),
    (5.2, 16.4),
    (8.6, 23.6),
    (11.8, 22.1),
    (8.4, 15.2),
    (14.6, 14.6),
];

/// 状态条尺寸。
const PILL_HEIGHT: f32 = 34.0;
const PILL_RADIUS: f32 = 17.0;
const PILL_BOTTOM_MARGIN: f32 = 48.0;

const CURSOR_FILL: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.11,
    g: 0.42,
    b: 0.95,
    a: 1.0,
};
const CURSOR_OUTLINE: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 0.92,
};
const PILL_FILL: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.09,
    g: 0.09,
    b: 0.11,
    a: 0.86,
};
const PILL_TEXT: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 0.95,
};

/// 覆盖层状态：位置、按压、波纹、状态条文本。
#[derive(Default)]
pub struct State {
    pub marks: Vec<Mark>,
    pub cursor: bool,
    pub x: i32,
    pub y: i32,
    pub pressed: bool,
    pub pulse: Option<Pulse>,
    pub pill: Option<String>,
}

/// 整条渲染链。设备丢失时整体替换。
pub struct Renderer {
    factory: ID2D1Factory1,
    text_format: IDWriteTextFormat,
    dcomp: IDCompositionDesktopDevice,
    hwnd: HWND,
    target: Option<IDCompositionTarget>,
    visual: Option<IDCompositionVisual>,
    surface: Option<IDCompositionSurface>,
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    /// WARP 回退后置位，避免每次重建都先试硬件。
    warp: bool,
    /// 以下接口只持有不读取。COM 的父子关系要求它们活得比使用者更久：
    /// D2D 设备依赖 DXGI 设备，DXGI 设备来自 D3D 设备；文字格式依赖 DWrite
    /// 工厂。提前释放会让后续绘制拿到悬空对象。
    _keepalive: KeepAlive,
}

/// 这些设备与工厂引用须在渲染资源存续期间保持有效。
struct KeepAlive {
    _d3d: ID3D11Device,
    _d2d: ID2D1Device,
    _dwrite: IDWriteFactory,
}

impl Renderer {
    pub fn create() -> Result<Self, String> {
        let force_warp = std::env::var("LUNA_CUA_CURSOR_FORCE_WARP").is_ok();
        Self::create_with(force_warp)
    }

    fn create_with(warp: bool) -> Result<Self, String> {
        // SAFETY: 全部是 COM/D3D 调用，接口由 RAII 管理。
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;
            let text_format = dwrite
                .CreateTextFormat(
                    windows::core::w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    14.0,
                    windows::core::w!("en-us"),
                )
                .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
            text_format
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)
                .and_then(|()| text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER))
                .map_err(|e| format!("configure text format failed: {e}"))?;

            let (d3d, used_warp) = create_d3d_device(warp)?;
            let d2d = create_d2d_device(&factory, &d3d)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice3(&d2d)
                .map_err(|e| format!("DCompositionCreateDevice3 failed: {e}"))?;

            Ok(Renderer {
                factory,
                text_format,
                dcomp,
                _keepalive: KeepAlive { _d3d: d3d, _d2d: d2d, _dwrite: dwrite },
                hwnd: create_overlay_window()?,
                target: None,
                visual: None,
                surface: None,
                width: 0,
                height: 0,
                origin_x: 0,
                origin_y: 0,
                warp: used_warp,
            })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn using_warp(&self) -> bool {
        self.warp
    }

    /// 按虚拟桌面尺寸重建。窗口尺寸变化、DPI 变化、设备丢失都走这条。
    pub fn resize(
        &mut self,
        origin_x: i32,
        origin_y: i32,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.origin_x = origin_x;
        self.origin_y = origin_y;
        self.width = width.max(1);
        self.height = height.max(1);
        // 窗口跟着虚拟桌面一起挪，覆盖层才能盖住所有显示器。
        // SAFETY: 窗口由本结构创建，句柄有效。
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                origin_x,
                origin_y,
                self.width as i32,
                self.height as i32,
                SWP_NOACTIVATE,
            )
            .map_err(|e| format!("SetWindowPos failed: {e}"))?;
        }
        self.rebuild_composition()
    }

    /// 重建 DComp 侧的 surface 与 visual，接到既有 target 上。
    fn rebuild_composition(&mut self) -> Result<(), String> {
        // SAFETY: 全部是 DComp 调用；旧接口在替换时由 RAII 释放。
        unsafe {
            let surface = self
                .dcomp
                .CreateSurface(
                    self.width,
                    self.height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|e| format!("CreateSurface failed: {e}"))?;
            let visual = self
                .dcomp
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {e}"))?;
            visual
                .SetContent(&surface)
                .map_err(|e| format!("SetContent failed: {e}"))?;

            let target = match self.target.take() {
                Some(target) => target,
                None => self
                    .dcomp
                    .CreateTargetForHwnd(self.hwnd, true)
                    .map_err(|e| format!("CreateTargetForHwnd failed: {e}"))?,
            };
            target
                .SetRoot(&visual)
                .map_err(|e| format!("SetRoot failed: {e}"))?;
            self.dcomp
                .Commit()
                .map_err(|e| format!("Commit failed: {e}"))?;

            self.target = Some(target);
            self.visual = Some(visual.into());
            self.surface = Some(surface);
        }
        Ok(())
    }

    /// 绘制一帧。返回 `Err` 表示资源已失效，调用方应重建。
    pub fn draw(&mut self, state: &State) -> Result<(), String> {
        let (Some(surface), Some(_visual)) = (self.surface.as_ref(), self.visual.as_ref()) else {
            return Ok(());
        };
        // SAFETY: 接口均处于有效状态；失效时下面的调用返回 HRESULT 错误。
        unsafe {
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface
                .BeginDraw(None, &mut offset)
                .map_err(|e| format!("BeginDraw failed: {e}"))?;
            let transparent = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            dc.Clear(Some(&transparent));
            dc.SetTransform(&windows_numerics::Matrix3x2::translation(
                (offset.x - self.origin_x) as f32, (offset.y - self.origin_y) as f32));
            for mark in &state.marks {
                draw_mark(&dc, &self.text_format, mark).map_err(|e| format!("draw annotation: {e}"))?;
            }
            if state.cursor && state.marks.is_empty() {
                draw_cursor(&dc, &self.factory, state.x as f32, state.y as f32, state.pressed)?;
                if let Some(pulse) = state.pulse {
                    draw_pulse(&dc, state.x as f32, state.y as f32, pulse)?;
                }
            }
            dc.SetTransform(&windows_numerics::Matrix3x2::translation(offset.x as f32, offset.y as f32));
            if let Some(text) = state.pill.as_deref() {
                draw_pill(&dc, &self.text_format, self.width, self.height, text)?;
            }
            // 通过 surface.EndDraw 结束 BeginDraw 返回的绘制上下文。额外调用 dc.EndDraw 会产生 D2DERR_WRONG_STATE。
            drop(dc);
            surface
                .EndDraw()
                .map_err(|e| format!("surface EndDraw failed: {e}"))?;
            // 每次绘制后等合成完成：否则连续两个动作的视觉会合并成一帧，
            // 用户看不到中间状态。
            self.dcomp.Commit().map_err(|e| format!("composition commit failed: {e}"))?;
            DwmFlush().map_err(|e| format!("DwmFlush failed: {e}"))?;
        }
        Ok(())
    }

    /// 设备丢失或窗口失效后重建整条链。
    pub fn recreate(&mut self, reason: &str) -> Result<(), String> {
        let (width, height) = (self.width, self.height);
        let (origin_x, origin_y) = (self.origin_x, self.origin_y);
        let warp = self.warp || std::env::var("LUNA_CUA_CURSOR_FORCE_WARP").is_ok();
        let mut fresh = Renderer::create_with(warp).map_err(|e| format!("recreate after {reason}: {e}"))?;
        fresh
            .resize(origin_x, origin_y, width, height)
            .map_err(|e| format!("recreate after {reason}: {e}"))?;
        *self = fresh;
        // 旧窗口在替换时发出 WM_DESTROY；事件循环继续服务新窗口。
        DESTROYED.with(|flag| flag.store(false, Ordering::Relaxed));
        Ok(())
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: 窗口由本结构创建。
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn create_overlay_window() -> Result<HWND, String> {
    let class_name = windows::core::w!("LunaComputerUseCursorOverlay");
    // SAFETY: 类名与模块句柄在调用期间有效。
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // 类已注册时返回 0，不影响后续创建。
        RegisterClassW(&class);

        // Layered + transparent lets pointer events reach windows in other processes.
        let ex_style = WINDOW_EX_STYLE(
            WS_EX_NOACTIVATE.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_LAYERED.0
                | WS_EX_TRANSPARENT.0
                | WS_EX_NOREDIRECTIONBITMAP.0,
        );
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(class_name.as_ptr()),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?;

        // 截图排除自己：否则模型会在截图里看到自己画的光标。
        if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
            let _ = DestroyWindow(hwnd);
            return Err(format!("SetWindowDisplayAffinity failed: {e}"));
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

/// 返回设备与「是否走了 WARP」。
fn create_d3d_device(warp: bool) -> Result<(ID3D11Device, bool), String> {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let attempt = |driver| -> Result<ID3D11Device, String> {
        let mut device: Option<ID3D11Device> = None;
        // SAFETY: 输出参数是局部变量，调用期间有效。
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .map_err(|e| format!("D3D11CreateDevice({driver:?}) failed: {e}"))?;
        device.ok_or_else(|| "D3D11CreateDevice returned no device".to_string())
    };

    if warp {
        return attempt(D3D_DRIVER_TYPE_WARP).map(|device| (device, true));
    }
    // 硬件设备创建失败时使用 WARP。
    match attempt(D3D_DRIVER_TYPE_HARDWARE) {
        Ok(device) => Ok((device, false)),
        Err(hardware) => attempt(D3D_DRIVER_TYPE_WARP)
            .map(|device| (device, true))
            .map_err(|warp| format!("{hardware}; WARP also failed: {warp}")),
    }
}

fn create_d2d_device(factory: &ID2D1Factory1, d3d: &ID3D11Device) -> Result<ID2D1Device, String> {
    // SAFETY: `d3d` 有效；D2D 要求先换成 DXGI 设备。
    unsafe {
        let dxgi: IDXGIDevice = d3d
            .cast()
            .map_err(|e| format!("ID3D11Device as IDXGIDevice failed: {e}"))?;
        factory
            .CreateDevice(&dxgi)
            .map_err(|e| format!("ID2D1Factory1::CreateDevice failed: {e}"))
    }
}

fn draw_cursor(
    dc: &ID2D1DeviceContext,
    factory: &ID2D1Factory1,
    x: f32,
    y: f32,
    pressed: bool,
) -> Result<(), String> {
    let scale = if pressed { 0.86 } else { 1.0 };
    // SAFETY: `dc` 处于 BeginDraw 之间；几何体由 RAII 释放。
    unsafe {
        let geometry = factory
            .CreatePathGeometry()
            .map_err(|e| format!("CreatePathGeometry failed: {e}"))?;
        let sink = geometry
            .Open()
            .map_err(|e| format!("path geometry Open failed: {e}"))?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        let points: Vec<Vector2> = CURSOR_SHAPE
            .iter()
            .map(|(px, py)| Vector2 {
                X: x + px * scale,
                Y: y + py * scale,
            })
            .collect();
        sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&points[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()
            .map_err(|e| format!("geometry sink Close failed: {e}"))?;

        let fill = dc
            .CreateSolidColorBrush(&CURSOR_FILL, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        let outline = dc
            .CreateSolidColorBrush(&CURSOR_OUTLINE, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        dc.FillGeometry(&geometry, &fill, None);
        // 白色描边让光标在浅色与深色背景上都可见。
        dc.DrawGeometry(&geometry, &outline, 1.4, None);
    }
    Ok(())
}

fn draw_pulse(dc: &ID2D1DeviceContext, x: f32, y: f32, pulse: Pulse) -> Result<(), String> {
    let total = pulse.total_ms.max(1) as f32;
    // 波纹从实心向外扩散并淡出。
    let progress = 1.0 - (pulse.remaining_ms as f32 / total).clamp(0.0, 1.0);
    let radius = 4.0 + 24.0 * progress;
    let color = D2D1_COLOR_F {
        r: CURSOR_FILL.r,
        g: CURSOR_FILL.g,
        b: CURSOR_FILL.b,
        a: 0.5 * (1.0 - progress),
    };
    // SAFETY: `dc` 处于 BeginDraw 之间。
    unsafe {
        let brush = dc
            .CreateSolidColorBrush(&color, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { X: x, Y: y },
            radiusX: radius,
            radiusY: radius,
        };
        dc.FillEllipse(&ellipse, &brush);
    }
    Ok(())
}

fn draw_mark(dc: &ID2D1DeviceContext, format: &IDWriteTextFormat, mark: &Mark) -> windows::core::Result<()> {
    let a = Vector2 { X: mark.start.0 as f32, Y: mark.start.1 as f32 };
    let b = Vector2 { X: mark.end.0 as f32, Y: mark.end.1 as f32 };
    let center = (a + b) * 0.5;
    let rect = D2D_RECT_F { left: a.X, top: a.Y, right: b.X, bottom: b.Y };
    unsafe {
        let blue = dc.CreateSolidColorBrush(&CURSOR_FILL, None)?;
        let white = dc.CreateSolidColorBrush(&CURSOR_OUTLINE, None)?;
        for (brush, stroke) in [(&white, 7.0), (&blue, 3.5)] {
            match mark.shape {
                Shape::Rect => dc.DrawRectangle(&rect, brush, stroke, None),
                Shape::Circle => dc.DrawEllipse(&D2D1_ELLIPSE { point: center,
                    radiusX: center.X - a.X, radiusY: center.Y - a.Y }, brush, stroke, None),
                Shape::Arrow => {
                    dc.DrawLine(a, b, brush, stroke, None);
                    let angle = (a.Y - b.Y).atan2(a.X - b.X);
                    for t in [angle - 0.5, angle + 0.5] {
                        let tip = b + Vector2 { X: t.cos(), Y: t.sin() } * 16.0;
                        dc.DrawLine(tip, b, brush, stroke, None);
                    }
                }
                Shape::Label => {}
            }
        }
        if mark.label.is_empty() { return Ok(()); }
        let Some(area) = crate::win::dpi::monitor_work_area_at(mark.start.0, mark.start.1) else { return Ok(()) };
        let width = (mark.label.chars().count() as f32 * 15.0 + 28.0)
            .min(460.0).min((area.right - area.left) as f32);
        let height = 16.0 + 21.0 * (mark.label.chars().count() as f32 / 28.0).ceil();
        let left = (center.X - width / 2.0).clamp(area.left as f32, area.right as f32 - width);
        let top = if a.Y - height - 8.0 >= area.top as f32 { a.Y - height - 8.0 }
            else { (b.Y + 8.0).min(area.bottom as f32 - height) };
        let rect = D2D_RECT_F { left, top, right: left + width, bottom: top + height };
        let fill = dc.CreateSolidColorBrush(&D2D1_COLOR_F { a: 0.96, ..PILL_FILL }, None)?;
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: 9.0, radiusY: 9.0 }, &fill);
        dc.DrawText(&mark.label.encode_utf16().collect::<Vec<_>>(), format, &rect, &white,
            Default::default(), DWRITE_MEASURING_MODE_NATURAL);
    }
    Ok(())
}

fn draw_pill(
    dc: &ID2D1DeviceContext,
    format: &IDWriteTextFormat,
    width: u32,
    height: u32,
    text: &str,
) -> Result<(), String> {
    // 宽度随文本长度变化，居中贴底。
    let text_width = (text.chars().count() as f32) * 7.6;
    let pill_width = (text_width + 48.0).clamp(180.0, (width as f32 - 32.0).max(180.0));
    let left = (width as f32 - pill_width) * 0.5;
    let top = height as f32 - PILL_BOTTOM_MARGIN - PILL_HEIGHT;
    // SAFETY: `dc` 处于 BeginDraw 之间。
    unsafe {
        let fill = dc
            .CreateSolidColorBrush(&PILL_FILL, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        let text_brush = dc
            .CreateSolidColorBrush(&PILL_TEXT, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?;
        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left,
                top,
                right: left + pill_width,
                bottom: top + PILL_HEIGHT,
            },
            radiusX: PILL_RADIUS,
            radiusY: PILL_RADIUS,
        };
        dc.FillRoundedRectangle(&rounded, &fill);
        let layout = D2D_RECT_F {
            left,
            top,
            right: left + pill_width,
            bottom: top + PILL_HEIGHT,
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        dc.DrawText(
            &utf16,
            format,
            &layout,
            &text_brush,
            Default::default(),
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        DESTROYED.with(|flag| flag.store(true, Ordering::Relaxed));
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

thread_local! {
    /// 窗口被销毁时置位，驱动事件循环退出。
    pub static DESTROYED: AtomicBool = const { AtomicBool::new(false) };
}

pub fn encode_event(event: &Event) -> Vec<u8> {
    serde_json::to_vec(event).unwrap_or_default()
}