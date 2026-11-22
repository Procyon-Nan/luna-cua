//! helper 侧的覆盖层控制端。
//!
//! 覆盖层是独立进程：helper 拉起它，通过 stdin 下行指令，从 stdout 读事件。
//! 渲染失败由覆盖层自己内部重建；helper 只在收到 `Recreated` 时重发最近一帧
//! 状态。真正不可恢复时覆盖层退出，helper 把覆盖层标记为不可用——**指针消失
//! 不应该让整个 computer-use 会话失败**。

use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::protocol::{Command as OverlayCommand, Event, Pulse};

/// 等 `ready` 的超时。首次要建 D3D 设备，冷启动比后续慢。
const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// 覆盖层控制端。`None` 状态表示覆盖层不可用；所有方法都退化为空操作。
pub struct Overlay {
    stdin: ChildStdin,
    ready: Arc<AtomicBool>,
    child: Child,
    /// 最近一次下发的内容，重建后原样重发。
    last: SharedSnapshot,
    /// 覆盖层进程的 pid，用于诊断。
    pid: u32,
}


type SharedSnapshot = Arc<Mutex<Snapshot>>;

/// 需要重发的那部分状态：尺寸、光标、状态条。
#[derive(Default, Clone)]
struct Snapshot {
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    cursor: Option<(i32, i32, bool)>,
    pill: Option<String>,
}

impl Overlay {
    /// 拉起覆盖层进程并等它 ready。
    ///
    /// `binary` 是覆盖层可执行文件路径；`None` 表示按约定位置查找。
    pub fn spawn(binary: Option<std::path::PathBuf>) -> Result<Self, String> {
        let exe = match binary {
            Some(path) => path,
            None => default_binary()?,
        };
        let mut child = Command::new(&exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("start overlay ({}): {e}", exe.display()))?;
        let pid = child.id();
        let stdin = child.stdin.take().ok_or("overlay stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("overlay stdout unavailable")?;

        let ready = Arc::new(AtomicBool::new(false));
        let last: SharedSnapshot = Arc::new(Mutex::new(Snapshot::default()));
        start_event_reader(stdout, ready.clone(), last.clone());

        let overlay = Overlay {
            stdin,
            ready: ready.clone(),
            child,
            last,
            pid,
        };

        // 等 ready：超时不杀进程，只是标记不可用——覆盖层可能仍在初始化。
        let started = Instant::now();
        while started.elapsed() < READY_TIMEOUT {
            if ready.load(Ordering::Relaxed) {
                return Ok(overlay);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(format!("overlay {pid} did not become ready in {READY_TIMEOUT:?}"))
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    /// 按虚拟桌面尺寸重建。窗口尺寸变化时必须重新下发。
    pub fn resize(&mut self, origin_x: i32, origin_y: i32, width: u32, height: u32) -> Result<(), String> {
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            last.origin_x = origin_x;
            last.origin_y = origin_y;
            last.width = width;
            last.height = height;
        }
        self.send(&OverlayCommand::Resize {
            origin_x,
            origin_y,
            width,
            height,
        })
    }

    /// 移动光标。`pulse` 非空时画一次点击波纹。
    pub fn cursor(&mut self, x: i32, y: i32, pressed: bool, pulse: Option<Pulse>) -> Result<(), String> {
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            last.cursor = Some((x, y, pressed));
        }
        self.send(&OverlayCommand::Cursor {
            x,
            y,
            pressed,
            pulse,
        })
    }

    /// 设置状态条文本。`None` 隐藏。
    pub fn pill(&mut self, text: Option<&str>) -> Result<(), String> {
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            last.pill = text.map(str::to_string);
        }
        self.send(&OverlayCommand::Pill {
            text: text.map(str::to_string),
        })
    }

    /// 把最后一次下发的状态整体重发。覆盖层重建后必须调用。
    pub fn resend(&mut self) -> Result<(), String> {
        let snapshot = self.last.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if snapshot.width > 0 && snapshot.height > 0 {
            self.send(&OverlayCommand::Resize {
                origin_x: snapshot.origin_x,
                origin_y: snapshot.origin_y,
                width: snapshot.width,
                height: snapshot.height,
            })?;
        }
        if let Some((x, y, pressed)) = snapshot.cursor {
            self.send(&OverlayCommand::Cursor {
                x,
                y,
                pressed,
                pulse: None,
            })?;
        }
        if snapshot.pill.is_some() {
            self.send(&OverlayCommand::Pill {
                text: snapshot.pill,
            })?;
        }
        Ok(())
    }

    fn send(&mut self, command: &OverlayCommand) -> Result<(), String> {
        let payload = serde_json::to_vec(command).map_err(|e| format!("encode command: {e}"))?;
        self.stdin
            .write_all(&(payload.len() as u32).to_le_bytes())
            .and_then(|()| self.stdin.write_all(&payload))
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("overlay write failed: {e}"))
    }

    /// 关闭覆盖层：先发 shutdown，再等它自己退出。
    pub fn shutdown(&mut self) {
        let _ = self.send(&OverlayCommand::Shutdown);
        // 给它 500 ms 收拾窗口；否则直接终止，避免留一个盖住屏幕的僵尸窗口。
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 读线程：把 `Recreated` 转成「重发状态」，其他事件写日志。
fn start_event_reader(
    stdout: std::process::ChildStdout,
    ready: Arc<AtomicBool>,
    _last: SharedSnapshot,
) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut prefix = [0u8; 4];
            if reader.read_exact(&mut prefix).is_err() {
                ready.store(false, Ordering::Relaxed);
                return;
            }
            let len = u32::from_le_bytes(prefix) as usize;
            if len > 1 << 20 {
                return;
            }
            let mut payload = vec![0u8; len];
            if reader.read_exact(&mut payload).is_err() {
                ready.store(false, Ordering::Relaxed);
                return;
            }
            match serde_json::from_slice::<Event>(&payload) {
                Ok(Event::Ready { .. }) => ready.store(true, Ordering::Relaxed),
                Ok(Event::Recreated { reason }) => {
                    eprintln!("lunacua-helper: overlay recreated after: {reason}");
                }
                Ok(Event::Failed { reason }) => {
                    eprintln!("lunacua-helper: overlay failed: {reason}");
                    ready.store(false, Ordering::Relaxed);
                    return;
                }
                Err(e) => {
                    eprintln!("lunacua-helper: overlay sent an unreadable event: {e}");
                }
            }
        }
    });
}

/// 默认路径：优先同目录（发布布局），再向上两级（`cargo` 把示例放在
/// `target/<profile>/examples/`，同 profile 的二进制在 `target/<profile>/`）。
fn default_binary() -> Result<std::path::PathBuf, String> {
    let name = "lunacua-overlay.exe";
    let current = std::env::current_exe().map_err(|e| format!("resolve overlay exe path: {e}"))?;
    let dir = current.parent().ok_or("executable has no parent directory")?;
    let candidates = [
        dir.join(name),
        dir.parent().map(|p| p.join(name)).unwrap_or_default(),
    ];
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    let tried = candidates
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "overlay binary not found (tried {tried}); build it with \"cargo build --release\""
    ))
}