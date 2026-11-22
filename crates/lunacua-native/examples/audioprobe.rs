//! 音频录制探针：录 2 秒系统声音（需要有声音在播），校验 WAV 头。
//!
//! 断言的是格式与时长，不是内容——静音环境下采样可以是全零。

use std::time::Duration;

use lunacua_native::win::audio;

fn main() {
    println!("starting 2s loopback recording...");
    let recorder = match audio::Recorder::start(Some(2000)) {
        Ok(r) => r,
        Err(e) => {
            println!("start failed: {e}");
            std::process::exit(1);
        }
    };
    std::thread::sleep(Duration::from_millis(2100));
    let elapsed = recorder.elapsed();
    let wav = recorder.stop();
    println!(
        "elapsed={:?} bytes={} valid_header={}",
        elapsed,
        wav.len(),
        wav.starts_with(b"RIFF") && &wav[8..12] == b"WAVE"
    );
    if wav.len() < 44 {
        println!("recording produced a header only");
        std::process::exit(1);
    }
    let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
    let channels = u16::from_le_bytes(wav[22..24].try_into().unwrap());
    let bits = u16::from_le_bytes(wav[34..36].try_into().unwrap());
    let data_len = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
    println!(
        "  rate={rate} channels={channels} bits={bits} data={data_len} bytes"
    );
    let seconds = data_len as f64 / (rate as f64 * channels as f64 * bits as f64 / 8.0);
    println!("  duration={seconds:.3}s");
    let peak = wav[44..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
        .max()
        .unwrap_or(0);
    println!("  peak sample={peak} (0 = silent input)");

    assert_eq!(rate, 24_000, "sample rate");
    assert_eq!(channels, 2, "channels");
    assert_eq!(bits, 16, "bits per sample");
    // 采样数与墙钟允许 300 ms 的偏差（引擎缓冲的启动延迟）。
    assert!(
        (seconds - elapsed.as_secs_f64()).abs() < 0.3,
        "duration {seconds:.3}s does not match wall clock {:.3}s",
        elapsed.as_secs_f64()
    );
    println!("ok");
}