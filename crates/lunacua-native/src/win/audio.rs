//! 系统音频录制：WASAPI loopback → PCM → WAV。
//!
//! 使用默认回放端点的共享回环流读取当前混音。
//! ```text
//! IMMDeviceEnumerator::GetDefaultAudioEndpoint(eRender, eConsole)
//!     → IAudioClient::Initialize(SHARED, LOOPBACK)
//!     → IAudioCaptureClient::GetBuffer → 拷贝 → ReleaseBuffer
//! ```
//!
//! 输出统一为 24 kHz、16 位、双声道 PCM WAV。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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

/// WAV 输出采样率。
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
    handle: Option<JoinHandle<Vec<i16>>>,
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
        let stop_signal = stop.clone();
        let handle = thread::Builder::new()
            .name("lunacua-audio".into())
            .spawn(move || {
                let mut samples = Vec::new();
                if let Err(e) = capture_loop(&stop_signal, &mut samples, max_duration_ms) {
                    eprintln!("[lunacua-audio] {e}");
                }
                samples
            })
            .map_err(|_| Error::Unsupported {
                feature: "spawn audio capture thread",
            })?;
        Ok(Recorder {
            stop,
            handle: Some(handle),
            started: Instant::now(),
            max_duration_ms,
        })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn max_duration_ms(&self) -> u64 {
        self.max_duration_ms
    }

    /// 是否已达录制上限。
    pub fn exhausted(&self) -> bool {
        self.elapsed() >= Duration::from_millis(self.max_duration_ms)
    }

    /// 停止并返回 24 kHz / 16 位 / 双声道 WAV 字节。
    pub fn stop(mut self) -> Vec<u8> {
        encode_wav(&self.finish())
    }

    fn finish(&mut self) -> Vec<i16> {
        let Some(handle) = self.handle.take() else { return Vec::new() };
        self.stop.store(true, Ordering::Relaxed);
        handle.join().expect("audio capture thread panicked")
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.finish();
    }
}

/// 录制线程主体。
fn capture_loop(stop: &AtomicBool, out: &mut Vec<i16>, max_ms: u64) -> Result<()> {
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

        let result = capture_stream(stop, out, max_ms);
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

fn capture_stream(stop: &AtomicBool, out: &mut Vec<i16>, max_ms: u64) -> Result<()> {
    // SAFETY: 在录音线程已初始化的 COM 公寓中，按 GetBuffer / ReleaseBuffer 配对读包。
    unsafe {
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
        CoTaskMemFree(Some(mix.cast()));
        init.map_err(|e| Error::HResult {
            call: "IAudioClient.Initialize(loopback)",
            hr: e.code().0,
        })?;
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
        while !stop.load(Ordering::Relaxed) && started.elapsed().as_millis() < max_ms as u128 {
            let packet = match capture.GetNextPacketSize() {
                Ok(p) => p,
                Err(_) => break,
            };
            if packet == 0 {
                // 没有音频包时等待下一轮，直到收到停止请求或达到时长上限。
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
            // 静音包只提供帧数，不读取其缓冲区。
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                data = std::ptr::null_mut();
            }
            resampler.push(data, frames, out);
            let _ = capture.ReleaseBuffer(frames);

            if out.len() >= limit_samples {
                out.truncate(limit_samples);
                break;
            }
        }

        let _ = client.Stop();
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

/// 线性插值重采样，单声道复制到左右声道，多声道取前两个声道。
struct Resampler {
    in_rate: u32,
    in_channels: u16,
    sample_bytes: usize,
    float: bool,
    prev: [f32; 2],
    /// 每个输入帧推进 OUT_RATE，累计到 in_rate 时输出一帧。跨包保留余数。
    phase: u64,
}

impl Resampler {
    fn new(in_rate: u32, in_channels: u16, bits: u16, float: bool) -> Self {
        Resampler {
            in_rate: in_rate.max(1),
            in_channels: in_channels.max(1),
            sample_bytes: sample_bytes(bits).max(2),
            float,
            prev: [0.0; 2],
            phase: 0,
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

    /// 将一包输入追加到录音。空指针和等长的全零 PCM 共用同一条时间轴。
    unsafe fn push(&mut self, data: *const u8, frames: u32, out: &mut Vec<i16>) {
        let rate = u64::from(self.in_rate);
        let right = usize::from(self.in_channels > 1);
        for frame in 0..frames as usize {
            let current = if data.is_null() {
                [0.0; 2]
            } else {
                [self.read(data, frame, 0), self.read(data, frame, right)]
            };
            self.phase += u64::from(OUT_RATE);
            while self.phase >= rate {
                self.phase -= rate;
                let t = 1.0 - self.phase as f32 / OUT_RATE as f32;
                for (a, b) in self.prev.into_iter().zip(current) {
                    let sample = a + (b - a) * t;
                    out.push((sample.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
            }
            self.prev = current;
        }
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
    fn silent_packets_match_zero_pcm_across_packet_boundaries() {
        for rate in [44_100, 48_000] {
            let frames = rate / 5;
            let edge = rate / 20 + 1;
            let mut data = vec![0.5f32; frames as usize];
            data[edge as usize..(frames - edge) as usize].fill(0.0);
            let mut split = Resampler::new(rate, 1, 32, true);
            let mut out = Vec::new();
            let mut expected = Vec::new();
            unsafe {
                let pcm = data.as_ptr().cast();
                split.push(pcm, edge, &mut out);
                split.push(std::ptr::null(), frames - edge * 2, &mut out);
                split.push(pcm, edge, &mut out);
                Resampler::new(rate, 1, 32, true).push(pcm, frames, &mut expected);
            }
            assert_eq!(out.len(), 4800 * 2);
            assert_eq!([out[0], out[4800], out[9599]], [16383, 0, 16383]);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn resampler_passes_through_at_same_rate() {
        let mut r = Resampler::new(OUT_RATE, 2, 32, true);
        let mut out = Vec::new();
        let data = [-1.0f32, 1.0, 0.5, 0.0];
        unsafe { r.push(data.as_ptr().cast(), 2, &mut out) };
        assert_eq!(out, [-32767, 32767, 16383, 0]);
    }
}
