//! 窗口截图：WGC 抓显示器 → D3D11 回读 → WIC 裁剪缩放 → JPEG。
//!
//! 路径与 Sky 一致，理由来自同一批硬约束（`doc/01-reference/sky-helper-internals.md`
//! 2.4 节的反汇编结论）：
//!
//! - **只走 `CreateForMonitor`**。`CreateForWindow` 对硬件加速的窗口（Chromium、
//!   Electron、多数 UWP）返回黑帧，也不支持被 DWM 隐藏的窗口。窗口截图的做法是
//!   抓整块显示器再裁剪。
//! - **会话缓存**。WGC 建会话要几十毫秒（设备 + 帧池 + 启动捕获），每次截图都
//!   新建会让连续观察慢一个数量级。这里按显示器缓存，窗口移动只改裁剪矩形。
//! - **编码走 WIC**，不是 WinRT `BitmapEncoder`。WIC 同步完成，不需要等
//!   `IAsyncOperation`；裁剪与缩放由 `IWICBitmapClipper` / `IWICBitmapScaler`
//!   在编码入口一次做完，CPU 侧只需要一次 `Map` 读回。
//!
//! 像素格式：WGC 桌面帧是 `B8G8R8A8UIntNormalized`，staging 纹理同格式，
//! `GUID_WICPixelFormat32bppBGR` 直接接受，不需要换序。

use std::ffi::c_void;

use windows::core::Interface;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_FLAG,
    D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Imaging::{
    IWICBitmapClipper, IWICBitmapEncoder, IWICBitmapFrameEncode, IWICBitmapScaler,
    IWICBitmapSource, IWICFormatConverter, IWICImagingFactory, IWICStream,
    WICBitmapDitherTypeNone, WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICRect, CLSID_WICImagingFactory, GUID_ContainerFormatJpeg,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR,
};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{
    CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_CUR, STREAM_SEEK_SET,
};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_R4};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use crate::error::{Error, Result};
use crate::win::window::{window_bounds, Rect};

/// JPEG 质量。Sky 的 `ImageQuality` 实参没能从二进制取出（internals 17 节列为
/// 未恢复项）。
///
/// **WIC 的 `ImageQuality` 是 0.0~1.0 的比例，不是 0~100 的分数**——传 80 会让
/// `IWICBitmapFrameEncode::Initialize` 返回 `WINCODEC_ERR_VALUEOUTOFRANGE`
/// (0x88982F05)，且错误信息不含任何关于取值范围的提示。0.8 对应常见的
/// 「质量 80」，2560 宽的文字截图约 150 KB。
const JPEG_QUALITY: f32 = 0.8;

/// 一帧回读后的 CPU 位图。
struct Frame {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

struct CaptureSession {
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
    monitor: Option<isize>,
    session: Option<CaptureSession>,
}

impl Capturer {
    pub fn new() -> Self {
        Capturer {
            monitor: None,
            session: None,
        }
    }

    /// 抓取窗口区域，返回 JPEG 与几何。
    ///
    /// `max_width = 0` 表示保持原尺寸。
    pub fn capture_window(&mut self, hwnd: HWND, max_width: u32) -> Result<Shot> {
        let bounds = window_bounds(hwnd)?;
        self.capture_rect(hwnd, bounds, max_width)
    }

    /// 抓取一块屏幕区域（物理像素，屏幕坐标）。
    ///
    /// 窗口截图与整桌面截图走同一条路径：WGC 只有显示器级捕获，任何「区域
    /// 截图」都是先抓显示器再裁剪。
    pub fn capture_rect(&mut self, hwnd_for_monitor: HWND, area: Rect, max_width: u32) -> Result<Shot> {
        // SAFETY: 纯查询。
        let monitor = unsafe { MonitorFromWindow(hwnd_for_monitor, MONITOR_DEFAULTTONEAREST) };
        if monitor.0.is_null() {
            return Err(Error::Win32 {
                call: "MonitorFromWindow",
                code: 0,
            });
        }

        if self.monitor != Some(monitor.0 as isize) || self.session.is_none() {
            self.session = Some(CaptureSession::new(monitor)?);
            self.monitor = Some(monitor.0 as isize);
        }

        let session = self.session.as_mut().expect("session just ensured");
        let frame = session.grab()?;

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

        let (jpeg, width, height) = session.read_back(&frame, crop, max_width)?;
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
        self.monitor = None;
    }
}

impl Default for Capturer {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureSession {
    fn new(monitor: HMONITOR) -> Result<Self> {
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
            // 光标不进截图：覆盖层自己画，且截图里的光标会与派发坐标混淆。
            // 边框开关在 Windows 11 才可用，失败无害。
            let _ = session.SetIsCursorCaptureEnabled(false);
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
            // WGC 的帧由合成器异步产生。刚 StartCapture 时队列可能为空，
            // 短暂重试；超过 200 ms 说明捕获管道卡住。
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
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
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

    /// 读出裁剪区域并编码。返回 (JPEG, 输出宽, 输出高)。
    fn read_back(&self, frame: &Frame, crop: Rect, max_width: u32) -> Result<(Vec<u8>, u32, u32)> {
        // SAFETY: Map/Unmap 严格配对，映射内存只在 Unmap 前使用。
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(
                    &frame.texture,
                    0,
                    D3D11_MAP_READ,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|e| Error::HResult {
                    call: "ID3D11DeviceContext.Map",
                    hr: e.code().0,
                })?;

            let result = encode(
                mapped.pData,
                mapped.RowPitch,
                (frame.width, frame.height),
                crop,
                max_width,
            );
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
    src: *const c_void,
    pitch: u32,
    screen: (u32, u32),
    crop: Rect,
    max_width: u32,
) -> Result<(Vec<u8>, u32, u32)> {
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
            std::slice::from_raw_parts(
                src as *const u8,
                pitch as usize * screen.1 as usize,
            ),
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

    // JPEG 编码器只写不读，缓冲区按「原始 BGRA 的一半」预估。质量 80 的实际
    // 输出远低于此；超出时在写出前用 Stat() 判定并报错，不会静默截断。
    let capacity = (out_w as usize * out_h as usize * 2).max(64 * 1024);
    let buffer = vec![0u8; capacity];

    let stream: IWICStream = factory.CreateStream().map_err(|e| Error::HResult {
        call: "WIC.CreateStream",
        hr: e.code().0,
    })?;
    stream
        .InitializeFromMemory(&buffer)
        .map_err(|e| Error::HResult {
            call: "IWICStream.InitializeFromMemory",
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

    let istream: IStream = stream.cast().map_err(|e| Error::HResult {
        call: "IWICStream as IStream",
        hr: e.code().0,
    })?;
    // `IWICStream::InitializeFromMemory` 的 `Stat().cbSize` 报的是**预分配缓冲区
    // 容量**，不是编码器实际写入的长度。写入长度只能从当前 seek 位置取。
    let mut size = 0u64;
    istream
        .Seek(0, STREAM_SEEK_CUR, Some(&mut size))
        .map_err(|e| Error::HResult {
            call: "IStream.Seek(CUR)",
            hr: e.code().0,
        })?;
    if size as usize > buffer.len() {
        return Err(Error::Unsupported {
            feature: "JPEG output exceeded the preallocated buffer",
        });
    }

    istream
        .Seek(0, STREAM_SEEK_SET, None)
        .map_err(|e| Error::HResult {
            call: "IStream.Seek",
            hr: e.code().0,
        })?;
    let mut out = vec![0u8; size as usize];
    let mut read = 0u32;
    let _ = istream.Read(out.as_mut_ptr() as *mut _, size as u32, Some(&mut read));
    if read as usize != out.len() {
        return Err(Error::HResult {
            call: "IStream.Read (short read)",
            hr: read as i32,
        });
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