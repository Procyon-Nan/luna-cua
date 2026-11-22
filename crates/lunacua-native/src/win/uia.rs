//! UIA 工作线程。
//!
//! UIA 的调用可能被挂起的 provider 永久阻塞，不返回也不抛异常。把 UIA 放进
//! 一个专用 STA 线程，主线程只做 `recv_timeout`，超时即放弃当前 worker：
//! 旧线程留在原地（Rust 无法强制终止线程），新请求交给新线程。
//!
//! 这一层存在的另一个原因是 **COM 单元亲和性**：`IUIAutomationElement` 不能
//! 随便跨线程使用。所有元素操作都在 worker 线程内完成，只有原始数据
//! （树、矩形、布尔）返回给主线程。

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use windows::Win32::Foundation::HWND;

use crate::error::{Error, Result};
use crate::win::tree::{self, Node, DEFAULT_CHILD_LIMIT, DEFAULT_MAX_DEPTH};
use crate::win::window::Rect;

/// 观察默认超时。Sky 的遍历上限是 8 秒（ZCode 记录的同数量级），
/// 这里取 10 秒留出系统负载余量。
pub const DEFAULT_OBSERVE_TIMEOUT_MS: u64 = 10_000;
/// 元素操作的超时。单元素查找与 pattern 调用远快于全树遍历。
pub const DEFAULT_ELEMENT_TIMEOUT_MS: u64 = 3_000;

enum Command {
    KeyboardFocus { hwnd: isize, reply: Sender<Result<Option<tree::KeyboardFocus>>> },
    Observe {
        hwnd: isize,
        max_depth: usize,
        child_limit: usize,
        include_text: bool,
        reply: Sender<Result<Observed>>,
    },
    ElementRect {
        runtime_id: Vec<i32>,
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<Rect>>,
    },
    ElementValue {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<Option<String>>>,
    },
    Invoke {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<()>>,
    },
    Toggle {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<()>>,
    },
    SetValue {
        hwnd: isize,
        path: Vec<usize>,
        value: String,
        reply: Sender<Result<()>>,
    },
    Expand {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<()>>,
    },
    Collapse {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<()>>,
    },
    Scroll {
        hwnd: isize,
        path: Vec<usize>,
        direction: tree::ScrollDirection,
        pages: u32,
        reply: Sender<Result<()>>,
    },
    CanScroll {
        hwnd: isize,
        path: Vec<usize>,
        reply: Sender<Result<bool>>,
    },
    SetScrollPercent {
        hwnd: isize,
        path: Vec<usize>,
        horizontal: f64,
        vertical: f64,
        reply: Sender<Result<()>>,
    },
}

/// 一次观察的结果。
pub struct Observed {
    pub root: Node,
    pub elapsed_ms: u64,
    /// 焦点元素的 (role, name)。只有请求了文本信息时才有。
    pub focused: Option<(String, String)>,
    pub document_text: Option<String>,
    pub selected_text: Option<String>,
    pub selected_elements: Vec<(String, String)>,
}

/// 主线程持有的 worker 句柄。
pub struct Uia {
    tx: Sender<Command>,
    /// worker 是否仍然可信。超时后置为 false，下次调用重建。
    healthy: bool,
    epoch: u64,
}

static NEXT_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Uia {
    pub fn new() -> Result<Self> {
        let epoch = NEXT_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = channel();
        spawn_worker(rx)?;
        Ok(Uia {
            tx,
            healthy: true,
            epoch,
        })
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn keyboard_focus(&mut self, hwnd: HWND) -> Result<Option<tree::KeyboardFocus>> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::KeyboardFocus { hwnd: hwnd.0 as isize, reply })
    }

    /// 在 worker 线程上遍历窗口树。
    pub fn observe(&mut self, hwnd: HWND) -> Result<Observed> {
        self.observe_with(
            hwnd,
            DEFAULT_MAX_DEPTH,
            DEFAULT_CHILD_LIMIT,
            false,
            DEFAULT_OBSERVE_TIMEOUT_MS,
        )
    }

    /// 完整参数的观察。
    ///
    /// `include_text` 控制是否额外读 `TextPattern`（文档全文与选中文本）。
    /// 这项读取在大文档上可能耗时数百毫秒，所以默认关闭。
    pub fn observe_with(
        &mut self,
        hwnd: HWND,
        max_depth: usize,
        child_limit: usize,
        include_text: bool,
        timeout_ms: u64,
    ) -> Result<Observed> {
        self.call(timeout_ms, |reply| Command::Observe {
            hwnd: hwnd.0 as isize,
            max_depth,
            child_limit,
            include_text,
            reply,
        })
    }

    pub fn element_rect(&mut self, hwnd: HWND, path: &[usize], runtime_id: &[i32]) -> Result<Rect> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::ElementRect {
            runtime_id: runtime_id.to_vec(),
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    pub fn element_value(&mut self, hwnd: HWND, path: &[usize]) -> Result<Option<String>> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::ElementValue {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    pub fn invoke(&mut self, hwnd: HWND, path: &[usize]) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::Invoke {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    pub fn toggle(&mut self, hwnd: HWND, path: &[usize]) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::Toggle {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    pub fn set_value(&mut self, hwnd: HWND, path: &[usize], value: &str) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::SetValue {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            value: value.to_string(),
            reply,
        })
    }

    pub fn expand(&mut self, hwnd: HWND, path: &[usize]) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::Expand {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    pub fn collapse(&mut self, hwnd: HWND, path: &[usize]) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::Collapse {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
    }

    /// 把元素滚到指定的百分比位置（`ScrollPattern.SetScrollPercent`）。
    ///
    /// `-1.0` 表示该轴不动，与 `ScrollAmount_NoAmount` 的取值一致。
    pub fn set_scroll_percent(
        &mut self,
        hwnd: HWND,
        path: &[usize],
        horizontal: f64,
        vertical: f64,
    ) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::SetScrollPercent {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            horizontal,
            vertical,
            reply,
        })
    }

    /// 元素是否暴露可用的 `ScrollPattern`。
    pub fn can_scroll(&mut self, hwnd: HWND, path: &[usize]) -> bool {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::CanScroll {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            reply,
        })
        .unwrap_or(false)
    }

    pub fn scroll(
        &mut self,
        hwnd: HWND,
        path: &[usize],
        direction: tree::ScrollDirection,
        pages: u32,
    ) -> Result<()> {
        self.call(DEFAULT_ELEMENT_TIMEOUT_MS, |reply| Command::Scroll {
            hwnd: hwnd.0 as isize,
            path: path.to_vec(),
            direction,
            pages,
            reply,
        })
    }

    /// 发一条命令并等待结果，超时即废弃 worker。
    fn call<T>(
        &mut self,
        timeout_ms: u64,
        mut build: impl FnMut(Sender<Result<T>>) -> Command,
    ) -> Result<T> {
        let (reply_tx, reply_rx) = channel();
        if self.healthy && self.tx.send(build(reply_tx)).is_ok() {
            return wait(reply_rx, timeout_ms, self);
        }
        // worker 已退出或不可信。重建一次，仍失败则如实报错。
        self.respawn()?;
        let (reply_tx, reply_rx) = channel();
        self.tx
            .send(build(reply_tx))
            .map_err(|_| Error::Unsupported {
                feature: "accessibility worker is unavailable",
            })?;
        wait(reply_rx, timeout_ms, self)
    }

    fn respawn(&mut self) -> Result<()> {
        let (tx, rx) = channel();
        spawn_worker(rx)?;
        self.tx = tx;
        self.healthy = true;
        self.epoch = NEXT_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}

fn wait<T>(rx: Receiver<Result<T>>, timeout_ms: u64, owner: &mut Uia) -> Result<T> {
    match rx.recv_timeout(Duration::from_millis(timeout_ms)) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            // provider 挂住。旧线程无法回收，标记不可信，下次换新的。
            owner.healthy = false;
            Err(Error::Timeout {
                op: "UIA call",
                ms: timeout_ms,
            })
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            owner.healthy = false;
            Err(Error::Unsupported {
                feature: "accessibility worker exited",
            })
        }
    }
}

fn spawn_worker(rx: Receiver<Command>) -> Result<()> {
    let (ready_tx, ready_rx) = channel::<Result<()>>();
    std::thread::Builder::new()
        .name("lunacua-uia".into())
        .spawn(move || {
            let session = match tree::Session::new() {
                Ok(s) => {
                    let _ = ready_tx.send(Ok(()));
                    s
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            while let Ok(command) = rx.recv() {
                run(&session, command);
            }
        })
        .map_err(|e| Error::Win32 {
            call: "thread spawn (UIA worker)",
            code: e.raw_os_error().unwrap_or(0) as u32,
        })?;
    ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| Error::Timeout {
            op: "accessibility worker start",
            ms: 5000,
        })?
}

fn run(session: &tree::Session, command: Command) {
    match command {
        Command::KeyboardFocus { hwnd, reply } => { let _ = reply.send(Ok(session.keyboard_focus(HWND(hwnd as *mut _)))); }
        Command::Observe {
            hwnd,
            max_depth,
            child_limit,
            include_text,
            reply,
        } => {
            let started = std::time::Instant::now();
            let result = if include_text {
                session
                    .snapshot_with_text(HWND(hwnd as *mut _), max_depth, child_limit)
                    .map(|snapshot| Observed {
                        root: snapshot.root,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        focused: snapshot.focused,
                        document_text: snapshot.document_text,
                        selected_text: snapshot.selected_text,
                        selected_elements: snapshot.selected_elements,
                    })
            } else {
                session
                    .snapshot(HWND(hwnd as *mut _), max_depth, child_limit)
                    .map(|root| Observed {
                        root,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        focused: None,
                        document_text: None,
                        selected_text: None,
                        selected_elements: Vec::new(),
                    })
            };
            let _ = reply.send(result);
        }
        Command::ElementRect { hwnd, path, runtime_id, reply } => {
            let _ = reply.send(resolve_rect(session, HWND(hwnd as *mut _), &path, &runtime_id));
        }
        Command::ElementValue { hwnd, path, reply } => {
            let _ = reply.send(resolve_value(session, HWND(hwnd as *mut _), &path));
        }
        Command::Invoke { hwnd, path, reply } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.invoke(&element),
            ));
        }
        Command::Toggle { hwnd, path, reply } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.toggle(&element),
            ));
        }
        Command::SetValue {
            hwnd,
            path,
            value,
            reply,
        } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.set_value(&element, &value),
            ));
        }
        Command::Expand { hwnd, path, reply } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.expand(&element),
            ));
        }
        Command::Collapse { hwnd, path, reply } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.collapse(&element),
            ));
        }
        Command::Scroll {
            hwnd,
            path,
            direction,
            pages,
            reply,
        } => {
            let _ = reply.send(resolve(session, HWND(hwnd as *mut _), &path).and_then(
                |element| session.scroll(&element, direction, pages),
            ));
        }
        Command::SetScrollPercent {
            hwnd,
            path,
            horizontal,
            vertical,
            reply,
        } => {
            let _ = reply.send(
                resolve(session, HWND(hwnd as *mut _), &path).and_then(|element| {
                    session.set_scroll_percent(&element, horizontal, vertical)
                }),
            );
        }
        Command::CanScroll { hwnd, path, reply } => {
            let result = resolve(session, HWND(hwnd as *mut _), &path)
                .map(|element| session.is_scrollable(&element));
            let _ = reply.send(result);
        }
    }
}

fn resolve(
    session: &tree::Session,
    hwnd: HWND,
    path: &[usize],
) -> Result<windows::Win32::UI::Accessibility::IUIAutomationElement> {
    session
        .find_by_path(hwnd, path)
        .map_err(|_| Error::ElementStale {
            element: 0,
            reason: "the element path no longer resolves; the interface changed",
        })
}

fn resolve_rect(session: &tree::Session, hwnd: HWND, path: &[usize], expected: &[i32]) -> Result<Rect> {
    let element = resolve(session, hwnd, path)?;
    if expected.is_empty() || tree::element_runtime_id(&element) != expected {
        return Err(Error::ElementStale {
            element: 0, reason: "the observed element identity cannot be confirmed",
        });
    }
    session.current_bounds(&element)
}

fn resolve_value(session: &tree::Session, hwnd: HWND, path: &[usize]) -> Result<Option<String>> {
    let element = resolve(session, hwnd, path)?;
    session.current_value(&element)
}
