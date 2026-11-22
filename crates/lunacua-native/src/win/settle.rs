//! 等待窗口内容稳定。
//!
//! 「稳定」的定义是可执行的：连续 N 次采样的内容指纹一致。这里不做语义判断
//! （「这个操作成功了吗」由模型重新观察后自己决定），只保证「读到的是稳定后的
//! 状态」。
//!
//! 采样策略取自 Sky 已验证过的时间窗：动作后先等一会儿，如果还在变化就继续
//! 采样，直到连续一致或超时。

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use crate::error::Result;
use crate::win::guard::Snapshot;
use crate::win::registry::{ObservationId, Registry};
use crate::win::uia::{Observed, Uia};
use crate::win::window::{Rect, WindowId};

/// 采样间隔。低于 300 ms 会读到大量中间态（骨架屏、渐进渲染）；
/// 高于 500 ms 让等待变得不精确。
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

        // 首次采样没有前一次可比，按「一致」计——否则永远差一次。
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

/// 一次完整观察：读树 → 登记元素注册表 → 计算内容指纹。
pub struct ObservationResult {
    pub observed: Observed,
    pub snapshot: Snapshot,
    pub observation: ObservationId,
}

pub fn observe_and_record(
    uia: &mut Uia,
    registry: &mut Registry,
    hwnd: HWND,
    window: WindowId,
    window_bounds: Rect,
    foreground: isize,
    include_text: bool,
) -> Result<ObservationResult> {
    let observed = uia.observe_with(
        hwnd,
        crate::win::tree::DEFAULT_MAX_DEPTH,
        crate::win::tree::DEFAULT_CHILD_LIMIT,
        include_text,
        crate::win::uia::DEFAULT_OBSERVE_TIMEOUT_MS,
    )?;
    let snapshot = Snapshot::of(&observed.root);
    let observation = registry.record_observation(window, window_bounds, foreground, &observed.root);
    Ok(ObservationResult {
        observed,
        snapshot,
        observation,
    })
}