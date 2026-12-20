//! helper 侧的覆盖层控制端。
//!
//! 覆盖层是独立进程：helper 拉起它，通过 stdin 下行指令，从 stdout 读事件。
//! 渲染资源由覆盖层自行重建并重画；helper 读取就绪状态和故障通知。

use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::protocol::{Command as OverlayCommand, Event, Mark, Pulse};

/// 等 `ready` 的超时。首次要建 D3D 设备，冷启动比后续慢。
const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// 覆盖层控制端。`None` 状态表示覆盖层不可用；所有方法都退化为空操作。
pub struct Overlay {
    pub follow_input: bool,
    stdin: ChildStdin,
    child: Child,
    acknowledgements: mpsc::Receiver<()>,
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

        let (tx, acknowledgements) = mpsc::channel();
        start_event_reader(stdout, tx);
        let overlay = Overlay { stdin, child, acknowledgements, follow_input: false };
        overlay.acknowledgements.recv_timeout(READY_TIMEOUT)
            .map_err(|e| format!("overlay {pid} did not become ready: {e}"))?;
        Ok(overlay)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// 按虚拟桌面尺寸重建。窗口尺寸变化时必须重新下发。
    pub fn resize(&mut self, origin_x: i32, origin_y: i32, width: u32, height: u32) -> Result<(), String> {
        self.send(&OverlayCommand::Resize {
            origin_x,
            origin_y,
            width,
            height,
        })
    }

    /// 移动光标。`pulse` 非空时画一次点击波纹。
    pub fn cursor(&mut self, x: i32, y: i32, pressed: bool, pulse: Option<Pulse>) -> Result<(), String> {
        self.send(&OverlayCommand::Cursor {
            x,
            y,
            pressed,
            pulse,
        })
    }

    /// 设置状态条文本。`None` 隐藏。
    pub fn pill(&mut self, text: Option<&str>) -> Result<(), String> {
        self.send(&OverlayCommand::Pill {
            text: text.map(str::to_string),
        })
    }

    /// The helper serializes requests and drops the overlay after a failed acknowledgement.
    pub fn annotate(&mut self, marks: Vec<Mark>) -> Result<(), String> {
        self.send(&OverlayCommand::Annotations { marks })?;
        self.acknowledgements.recv_timeout(Duration::from_secs(3))
            .map_err(|e| format!("overlay did not present annotations: {e}"))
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

/// 将就绪和绘制完成回执转发给串行请求线程。
fn start_event_reader(
    stdout: std::process::ChildStdout,
    ack: mpsc::Sender<()>,
) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut prefix = [0u8; 4];
            if reader.read_exact(&mut prefix).is_err() {
                break;
            }
            let len = u32::from_le_bytes(prefix) as usize;
            if len > 1 << 20 {
                break;
            }
            let mut payload = vec![0u8; len];
            if reader.read_exact(&mut payload).is_err() {
                break;
            }
            match serde_json::from_slice::<Event>(&payload) {
                Ok(Event::Ready { .. } | Event::Presented) => {
                    if ack.send(()).is_err() { break; }
                }
                Ok(Event::Recreated { reason }) => {
                    eprintln!("lunacua-helper: overlay recreated after: {reason}");
                }
                Ok(Event::Failed { reason }) => {
                    eprintln!("lunacua-helper: overlay failed: {reason}");
                    break;
                }
                Err(e) => {
                    eprintln!("lunacua-helper: overlay sent an unreadable event: {e}");
                }
            }
        }
    });
}

/// 发布包中的 helper 与覆盖层共用一个目录。
fn default_binary() -> Result<std::path::PathBuf, String> {
    std::env::current_exe()
        .map(|exe| exe.with_file_name("lunacua-overlay.exe"))
        .map_err(|e| format!("resolve overlay exe path: {e}"))
}
