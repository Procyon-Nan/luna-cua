//! 按固定间隔比较窗口 UIA 树的指纹。连续相同达到指定次数时返回 stable；超时则报告采样次数和耗时。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use crate::error::Result;
use crate::win::guard::Snapshot;
use crate::win::uia::Uia;

/// 两次 UIA 采样之间的间隔。
const SAMPLE_INTERVAL: Duration = Duration::from_millis(350);

pub struct Stability {
    pub stable: bool,
    pub elapsed_ms: u64,
    pub samples: u32,
}

/// 等待窗口内容稳定。
///
/// `stable_samples` 是「连续多少次一致」。1 次等于不检查——一次采样之后没有
/// 任何比较对象，所以最少按 2 处理。
pub fn wait_until_stable(
    uia: &mut Uia,
    hwnd: HWND,
    timeout_ms: u64,
    stable_samples: u32,
) -> Result<Stability> {
    let started = Instant::now();
    let needed = stable_samples.max(2);
    let mut previous: Option<Snapshot> = None;
    let mut consecutive = 0u32;
    let mut samples = 0u32;

    loop {
        let observed = uia.observe(hwnd)?;
        samples += 1;
        let snapshot = Snapshot::of(&observed.root);

        // 首份指纹作为连续相同序列的第一个样本。
        match &previous {
            Some(prev) if prev.changed(&snapshot) => consecutive = 1,
            _ => consecutive += 1,
        }
        previous = Some(snapshot);

        if consecutive >= needed {
            return Ok(Stability {
                stable: true,
                elapsed_ms: started.elapsed().as_millis() as u64,
                samples,
            });
        }
        if started.elapsed() >= Duration::from_millis(timeout_ms) {
            return Ok(Stability {
                stable: false,
                elapsed_ms: started.elapsed().as_millis() as u64,
                samples,
            });
        }
        std::thread::sleep(SAMPLE_INTERVAL);
    }
}
