//! 系统音频录制：WASAPI loopback → PCM → WAV。
//!
//! 与 Sky 的 `audio.rs` 同一条路径（它的字符串池里有
//! `create audio device enumerator` / `get default audio output` /
//! `initialize computer audio capture` / `read computer audio packet size` /
//! `RIFFWAVEfmt data`），即：
//!
//! ```text
//! IMMDeviceEnumerator::GetDefaultAudioEndpoint(eRender, eConsole)
//!     → IAudioClient::Initialize(SHARED, LOOPBACK)
//!     → IAudioCaptureClient::GetBuffer → 拷贝 → ReleaseBuffer
//! ```
//!
//! loopback 抓的是**渲染端点正在播放的混音**，所以录到的内容是机器上所有
//! 声音，不是某个应用的声音。
//!
//! 输出格式按 Sky 的类型定义固定为 **24 kHz、16 位、双声道** WAV：捕获端点
//! 的混音格式通常是 48 kHz float 双声道，所以要过一次重采样与位深转换。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{
    KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

use crate::error::{Error, Result};

/// 输出采样率。Sky 的 `Audio` 类型注释是「Raw 24 kHz stereo WAV bytes」。
const OUT_RATE: u32 = 24_000;
/// 输出位深。
const OUT_BITS: u16 = 16;
/// 输出声道数。
const OUT_CHANNELS: u16 = 2;
/// 单次录制的默认上限。
pub const DEFAULT_MAX_DURATION_MS: u64 = 60_000;
/// 单次录制的绝对上限。
pub const MAX_DURATION_MS: u64 = 300_000;
/// 抓取缓冲的轮询间隔。`GetNextPacketSize` 不阻塞，10 ms 与混音引擎的默认
/// 周期同量级。
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// 正在进行的录制。
pub struct Recorder {
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<i16>>>,
    handle: Option<JoinHandle<()>>,
    started: Instant,
    max_duration_ms: u64,
}

impl Recorder {
    /// 开始录制。`max_duration_ms` 超界时按上下限截断。
    pub fn start(max_duration_ms: Option<u64>) -> Result<Self> {
        let max_duration_ms = max_duration_ms
            .unwrap_or(DEFAULT_MAX_DURATION_MS)
            .clamp(1, MAX_DURATION_MS);
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(Vec::new()));
        let (stop_c, samples_c) = (stop.clone(), samples.clone());
        let limit = max_duration_ms;
        let handle = thread::Builder::new()
            .name("lunacua-audio".into())
            .spawn(move || {
                // 失败时保留已录到的数据：录到的部分比什么都没有有用。
                if let Err(e) = capture_loop(&stop_c, &samples_c, limit) {
                    eprintln!("[lunacua-audio] {e}");
                }
            })
            .map_err(|_| Error::Unsupported {
                feature: "spawn audio capture thread",
            })?;
        Ok(Recorder {
            stop,
            samples,
            handle: Some(handle),
            started: Instant::now(),
            max_duration_ms,
        })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// 是否已达录制上限。
    pub fn exhausted(&self) -> bool {
        self.elapsed() >= Duration::from_millis(self.max_duration_ms)
    }

    /// 停止并返回 24 kHz / 16 位 / 双声道 WAV 字节。
    pub fn stop(mut self) -> Vec<u8> {
        self.signal_stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let samples = self.samples.lock().map(|s| s.clone()).unwrap_or_default();
        encode_wav(&samples)
    }

    fn signal_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

/// 录制线程主体。
fn capture_loop(stop: &AtomicBool, out: &Mutex<Vec<i16>>, max_ms: u64) -> Result<()> {
    // SAFETY: 本线程自己初始化并反初始化 COM；所有 COM 对象在本函数内释放。
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        // RPC_E_CHANGED_MODE (0x80010106)：线程已有其他公寓，可继续使用。
        if init.is_err() && init.0 != 0x8001_0106u32 as i32 {
            return Err(Error::HResult {
                call: "CoInitializeEx(audio)",
                hr: init.0,
            });
        }

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| Error::HResult {
                call: "CoCreateInstance(MMDeviceEnumerator)",
                hr: e.code().0,
            })?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| Error::HResult {
                call: "GetDefaultAudioEndpoint",
                hr: e.code().0,
            })?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| Error::HResult {
                call: "IMMDevice.Activate(IAudioClient)",
                hr: e.code().0,
            })?;

        let mix = client.GetMixFormat().map_err(|e| Error::HResult {
            call: "IAudioClient.GetMixFormat",
            hr: e.code().0,
        })?;
        let fmt = MixFormat::read(mix)?;

        // 100 ms 的引擎缓冲，足够覆盖调度抖动。周期参数传 0 使用引擎默认。
        // 第三个实参是缓冲时长（100ns 单位）。
        const BUFFER_100MS: i64 = 1_000_000;
        let init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            BUFFER_100MS,
            0,
            mix,
            None,
        );
        if let Err(e) = init {
            CoTaskMemFree(Some(mix as *const _));
            return Err(Error::HResult {
                call: "IAudioClient.Initialize(loopback)",
                hr: e.code().0,
            });
        }
        let capture: IAudioCaptureClient = client.GetService().map_err(|e| Error::HResult {
            call: "IAudioClient.GetService(IAudioCaptureClient)",
            hr: e.code().0,
        })?;
        client.Start().map_err(|e| Error::HResult {
            call: "IAudioClient.Start",
            hr: e.code().0,
        })?;

        let mut resampler = Resampler::new(fmt.rate, fmt.channels, fmt.bits, fmt.float);
        let started = Instant::now();
        let limit_samples =
            (OUT_RATE as u64 * OUT_CHANNELS as u64 * max_ms / 1000) as usize;
        let mut chunk: Vec<i16> = Vec::new();
        let mut written = 0usize;
        while !stop.load(Ordering::Relaxed) && started.elapsed().as_millis() < max_ms as u128 {
            let packet = match capture.GetNextPacketSize() {
                Ok(p) => p,
                Err(_) => break,
            };
            if packet == 0 {
                // 端点没有音频时 loopback 客户端不产生数据包。这是正常状态，
                // 不是错误——继续等，直到达上限或被停止。
                thread::sleep(POLL_INTERVAL);
                continue;
            }

            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            if capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .is_err()
            {
                break;
            }
            if frames > 0 {
                // AUDCLNT_BUFFERFLAGS_SILENT：数据无效，按静音推进时间轴。
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    resampler.push_silence(frames, &mut chunk);
                } else {
                    resampler.push(data, frames, &mut chunk);
                }
                written += chunk.len();
                if let Ok(mut sink) = out.lock() {
                    sink.extend_from_slice(&chunk);
                }
            }
            let _ = capture.ReleaseBuffer(frames);

            if written >= limit_samples {
                break;
            }
        }

        let _ = client.Stop();
        CoTaskMemFree(Some(mix as *const _));
        CoUninitialize();
        Ok(())
    }
}

/// 混音格式的关键字段。
struct MixFormat {
    rate: u32,
    channels: u16,
    bits: u16,
    float: bool,
}

impl MixFormat {
    /// 从 `GetMixFormat` 的指针读取。扩展格式读 `SubFormat`。
    unsafe fn read(fmt: *const WAVEFORMATEX) -> Result<Self> {
        if fmt.is_null() {
            return Err(Error::Unsupported {
                feature: "GetMixFormat returned null",
            });
        }
        let f = &*fmt;
        let mut float = f.wFormatTag as u32 == WAVE_FORMAT_IEEE_FLOAT;
        let mut bits = f.wBitsPerSample;
        if u32::from(f.wFormatTag) == WAVE_FORMAT_EXTENSIBLE {
            // WAVEFORMATEXTENSIBLE 是 packed 结构，SubFormat 必须按值拷贝
            // 读取，取引用会构成未对齐引用。
            let ext = fmt as *const WAVEFORMATEXTENSIBLE;
            let sub = std::ptr::addr_of!((*ext).SubFormat).read_unaligned();
            float = sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            bits = std::ptr::addr_of!((*ext).Format.wBitsPerSample).read_unaligned();
        }
        Ok(MixFormat {
            rate: f.nSamplesPerSec,
            channels: f.nChannels,
            bits,
            float,
        })
    }
}

/// 采样位深的字节数。0 表示不支持。
fn sample_bytes(bits: u16) -> usize {
    match bits {
        16 => 2,
        32 => 4,
        _ => 0,
    }
}

/// 线性插值重采样 + 位深转换。
///
/// 捕获端点是 48 kHz float 双声道（绝大多数机器），输出是 24 kHz int16
/// 双声道。线性插值避免 48→24 隔点取样造成的高频折叠；对语音和界面音效够用。
struct Resampler {
    in_rate: u32,
    in_channels: u16,
    sample_bytes: usize,
    float: bool,
    /// 上一个输入包的最后一帧，按声道展开的 f32。
    prev: Vec<f32>,
    /// 跨包保留的输入时间轴小数位置。
    phase: f64,
    /// 上一包已产出的最后一个输出点对应的时间轴位置。跨包插值需要它
    /// 所在的帧，否则包边界会把最后一段输入丢掉。
    last_pos: f64,
}

impl Resampler {
    fn new(in_rate: u32, in_channels: u16, bits: u16, float: bool) -> Self {
        Resampler {
            in_rate: in_rate.max(1),
            in_channels: in_channels.max(1),
            sample_bytes: sample_bytes(bits).max(2),
            float,
            prev: vec![0.0; in_channels.max(1) as usize],
            phase: 0.0,
            last_pos: -1.0,
        }
    }

    #[inline]
    fn frame_stride(&self) -> usize {
        self.sample_bytes * self.in_channels as usize
    }

    /// 读第 `frame` 帧第 `channel` 个采样，转成 f32。
    #[inline]
    unsafe fn read(&self, data: *const u8, frame: usize, channel: usize) -> f32 {
        let offset = frame * self.frame_stride() + channel * self.sample_bytes;
        match (self.float, self.sample_bytes) {
            (true, 4) => *(data.add(offset) as *const f32),
            (false, 2) => *(data.add(offset) as *const i16) as f32 / 32768.0,
            (false, 4) => *(data.add(offset) as *const i32) as f32 / 2147483648.0,
            _ => 0.0,
        }
    }

    /// 推一段输入帧，产出重采样、混成双声道的 int16。
    ///
    /// 输入时间轴从「上一包最后一帧」开始，因此插值在包边界上是连续的。
    unsafe fn push(&mut self, data: *const u8, frames: u32, out: &mut Vec<i16>) {
        out.clear();
        if frames == 0 {
            return;
        }
        let step = self.in_rate as f64 / OUT_RATE as f64;
        let in_ch = self.in_channels as usize;
        let last = frames as usize - 1;

        // 时间轴以「本包第 0 帧」为原点，`prev` 是第 -1 帧。所以可插值的
        // 区间是 [-1, frames-1]，超出 frames-1 的点必须留给下一包：它的
        // 右端点在下一包里。
        let mut pos = self.phase;
        while pos < last as f64 {
            let i = pos.floor() as usize;
            let t = (pos - i as f64) as f32;
            for ch in 0..OUT_CHANNELS as usize {
                let src = ch.min(in_ch - 1);
                let a = if i == 0 {
                    self.prev[src]
                } else {
                    self.read(data, i - 1, src)
                };
                let b = self.read(data, i, src);
                let v = a + (b - a) * t;
                out.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            self.last_pos = pos;
            pos += step;
        }
        // 下一包的时间轴原点在本包第 `frames` 帧，所以相位要减去 frames。
        self.phase = pos - frames as f64;

        self.prev.clear();
        for ch in 0..in_ch {
            self.prev.push(self.read(data, last, ch));
        }
    }

    /// 静音包：按同样的时间轴推进，产出零。
    fn push_silence(&mut self, frames: u32, out: &mut Vec<i16>) {
        let produced = (frames as f64 / (self.in_rate as f64 / OUT_RATE as f64)) as usize;
        out.clear();
        out.resize(produced * OUT_CHANNELS as usize, 0);
        self.prev.iter_mut().for_each(|v| *v = 0.0);
        self.phase -= frames as f64;
        self.last_pos = frames as f64 - 1.0;
    }
}

/// 构造 16 位 PCM WAV。
fn encode_wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    out.extend_from_slice(&OUT_CHANNELS.to_le_bytes());
    out.extend_from_slice(&OUT_RATE.to_le_bytes());
    out.extend_from_slice(&(OUT_RATE * OUT_CHANNELS as u32 * OUT_BITS as u32 / 8).to_le_bytes());
    out.extend_from_slice(&(OUT_CHANNELS * OUT_BITS / 8).to_le_bytes());
    out.extend_from_slice(&OUT_BITS.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_matches_pcm16_stereo_24k() {
        let wav = encode_wav(&[0; 4]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 96_000);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
    }

    #[test]
    fn resampler_halves_the_rate() {
        // 48 kHz 双声道 float 输入 480 帧。单包会留下一个待插值点给下一包，
        // 所以产出 239 帧；再推一个包凑齐累计比例。
        let frames = 480usize;
        let mut data = vec![0f32; frames * 2];
        for f in 0..frames {
            data[f * 2] = 0.5;
            data[f * 2 + 1] = 0.5;
        }
        let mut r = Resampler::new(48_000, 2, 32, true);
        let mut out = Vec::new();
        unsafe { r.push(data.as_ptr() as *const u8, frames as u32, &mut out) };
        let first = out.len() / 2;
        unsafe { r.push(data.as_ptr() as *const u8, frames as u32, &mut out) };
        let total = first + out.len() / 2;
        // 两包共 960 帧输入，应产出 480 帧（误差不超过 1 帧）。
        assert!((total as i64 - 480).abs() <= 1, "produced {total} frames");
        assert!(out.iter().all(|s| (*s - 16383).abs() <= 1));
    }

    #[test]
    fn resampler_passes_through_at_same_rate() {
        let frames = 100usize;
        let mut data = vec![0f32; frames * 2];
        for f in 0..frames {
            data[f * 2] = -1.0;
            data[f * 2 + 1] = 1.0;
        }
        let mut r = Resampler::new(OUT_RATE, 2, 32, true);
        let mut out = Vec::new();
        unsafe { r.push(data.as_ptr() as *const u8, frames as u32, &mut out) };
        // 时间轴第一个点在 prev(=0) 与第 0 帧之间，所以首帧是插值结果。
        assert_eq!(out.len(), 99 * 2);
        assert_eq!(out[0], 0);
        assert_eq!(out[2], -32767);
        assert_eq!(out[3], 32767);
    }
}