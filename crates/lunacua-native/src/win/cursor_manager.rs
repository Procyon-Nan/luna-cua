//! 系统光标抑制：独立子进程 + 命名事件 + 光标方案复原。
//!
//! 结构对位 Sky 的 `src\overlay\system_cursor_manager.rs`（字符串池见
//! [sky-helper-internals](../../../../doc/01-reference/sky-helper-internals.md)
//! 第十二节）：
//!
//! - **父进程用自身路径重新启动自己**，参数 `--system-cursor-manager` 与
//!   `--parent-pid <pid>`，不需要额外的二进制。
//! - **命名事件同步**，前缀 `Local\LunaComputerUseSystemCursorManager-<pid>`：
//!   `-suppress` / `-restore` / `-shutdown` 由父进程发，`-ready` / `-ack`
//!   由子进程发。
//! - **父进程句柄保活**：子进程等父进程句柄变 signaled。父进程一死，子进程
//!   立刻复原光标再退出——这是「helper 崩溃后光标还能回来」的唯一保证。
//!
//! 为什么必须是独立进程：`SetSystemCursor` 改的是整个登录会话的系统光标。
//! helper 崩溃时光标会永久消失。把「持有被替换的光标」这件事放到专职子进程
//! 里，崩溃边界落在子进程上，而它的每条退出路径都执行复原。
//!
//! 复原方式：`SystemParametersInfoW(SPI_SETCURSORS)` 从当前活动的光标方案
//! 重新加载全部系统光标，一次调用完成，不需要逐个保存原句柄。
//!
//! 显示配置变化与电源恢复会让 Windows 重置系统光标，所以子进程带一个不可见
//! 窗口接收 `WM_DISPLAYCHANGE` / `WM_POWERBROADCAST`，收到后重新抑制。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, OpenProcess, SetEvent, TerminateProcess,
    WaitForMultipleObjects, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCursor, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
    MsgWaitForMultipleObjects, PeekMessageW, RegisterClassW, SetSystemCursor, SystemParametersInfoW,
    TranslateMessage, HCURSOR, MSG, OCR_APPSTARTING, OCR_CROSS, OCR_HAND, OCR_HELP, OCR_IBEAM,
    OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW, OCR_SIZENS, OCR_SIZENWSE, OCR_SIZEWE, OCR_UP,
    OCR_WAIT, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PM_REMOVE, QS_ALLINPUT, SM_CXCURSOR,
    SM_CYCURSOR, SPI_SETCURSORS, SYSTEM_CURSOR_ID, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_DISPLAYCHANGE, WM_POWERBROADCAST, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::error::{Error, Result};

/// 事件名称前缀。与 Sky 的 `Local\CodexComputerUseSystemCursorManager-` 对位。
const EVENT_PREFIX: &str = "Local\\LunaComputerUseSystemCursorManager-";
/// 单实例互斥体名。
const MUTEX_NAME: &str = "LunaComputerUseCursorOverlaySingletonMutex";
/// 等 ack 的超时。Sky 的取值未从二进制读出；2 秒覆盖一次
/// `SetSystemCursor` 循环加进程调度。
const ACK_TIMEOUT_MS: u32 = 2000;
/// 等子进程 ready 的超时。
const READY_TIMEOUT_MS: u32 = 5000;

/// 子进程被要求执行的操作。顺序即父进程事件数组下标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Suppress,
    Restore,
    Shutdown,
}

impl Op {
    fn index(self) -> usize {
        self as usize
    }
}

/// 抑制时会被替换的系统光标。
///
/// 只换箭头不够：文本光标、等待光标、调整大小光标在对应场景下可见。
const REPLACED: &[SYSTEM_CURSOR_ID] = &[
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_WAIT,
    OCR_CROSS,
    OCR_UP,
    OCR_SIZEALL,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_SIZENWSE,
    OCR_SIZENESW,
    OCR_NO,
    OCR_HAND,
    OCR_APPSTARTING,
    OCR_HELP,
];

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn event_name(pid: u32, op: &str) -> String {
    format!("{EVENT_PREFIX}{pid}-{op}")
}

fn internal(detail: impl Into<String>) -> Error {
    Error::Internal {
        detail: detail.into(),
    }
}

// ---------------------------------------------------------------- 父进程

/// 父进程侧的光标管理器。
pub struct CursorManager {
    process: HANDLE,
    /// `[suppress, restore, shutdown]`
    ops: [HANDLE; 3],
    ack: HANDLE,
    child_pid: u32,
    suppressed: AtomicBool,
}

impl CursorManager {
    /// 启动子进程并等它 ready。
    pub fn spawn() -> Result<Self> {
        let exe = std::env::current_exe().map_err(|_| internal("resolve helper exe path"))?;
        let pid = std::process::id();

        let suppress = create_event(pid, "suppress")?;
        let restore = create_event(pid, "restore")?;
        let shutdown = create_event(pid, "shutdown")?;
        let ready = create_event(pid, "ready")?;
        let ack = create_event(pid, "ack")?;

        let child = std::process::Command::new(&exe)
            .arg("--system-cursor-manager")
            .arg("--parent-pid")
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|_| internal("start system cursor manager"))?;
        let child_pid = child.id();
        // 丢掉 `Child`：它 drop 时只关句柄，不终止进程。这里另开一个句柄用于
        // 等待，因为 `Child` 内部的句柄不参与 `WaitForMultipleObjects`。
        drop(child);

        // SAFETY: 句柄在 Drop 里关闭。
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, child_pid) }
            .map_err(|_| internal("open system cursor manager process"))?;

        let manager = CursorManager {
            process,
            ops: [suppress, restore, shutdown],
            ack,
            child_pid,
            suppressed: AtomicBool::new(false),
        };

        // SAFETY: 句柄有效。
        if unsafe { WaitForSingleObject(ready, READY_TIMEOUT_MS) } != WAIT_OBJECT_0 {
            let _ = unsafe { TerminateProcess(process, 1) };
            return Err(internal("system cursor manager did not become ready"));
        }
        Ok(manager)
    }

    pub fn child_pid(&self) -> u32 {
        self.child_pid
    }

    pub fn is_suppressed(&self) -> bool {
        self.suppressed.load(Ordering::Relaxed)
    }

    /// 请子进程抑制光标，等 ack。
    pub fn suppress(&self) -> Result<()> {
        self.request(Op::Suppress)?;
        self.suppressed.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// 请子进程复原光标，等 ack。
    pub fn restore(&self) -> Result<()> {
        self.request(Op::Restore)?;
        self.suppressed.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn request(&self, op: Op) -> Result<()> {
        // SAFETY: 事件句柄由本结构持有。
        unsafe { SetEvent(self.ops[op.index()]) }
            .map_err(|_| internal("signal system cursor manager"))?;

        // 等 ack 或子进程退出，先到者胜。子进程先退出说明它崩了。
        let handles = [self.ack, self.process];
        // SAFETY: 两个句柄都有效。
        match unsafe { WaitForMultipleObjects(&handles, false, ACK_TIMEOUT_MS) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(Error::Timeout {
                op: "system cursor manager ack",
                ms: ACK_TIMEOUT_MS as u64,
            }),
            _ => Err(internal("system cursor manager exited before acking")),
        }
    }
}

impl Drop for CursorManager {
    fn drop(&mut self) {
        // 顺序固定：复原 → 关闭 → 回收。子进程在这两步各回一次 ack。
        if self.is_suppressed() {
            let _ = self.request(Op::Restore);
        }
        let _ = self.request(Op::Shutdown);
        // SAFETY: 句柄由本结构独占。
        unsafe {
            let _ = CloseHandle(self.ack);
            for handle in self.ops {
                let _ = CloseHandle(handle);
            }
            let _ = CloseHandle(self.process);
        }
    }
}

/// 创建父进程侧的命名事件（自动复位）。
fn create_event(pid: u32, op: &str) -> Result<HANDLE> {
    let name = wide(&event_name(pid, op));
    // SAFETY: 名称缓冲区在调用期间有效。
    unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) }
        .map_err(|_| internal("create system cursor manager event"))
}

// ---------------------------------------------------------------- 子进程

/// 子进程入口。返回后调用方直接退出。
pub fn run_child(parent_pid: u32) -> Result<()> {
    // 光标位图按目标 DPI 生成，不声明会被系统拉伸。失败只影响清晰度。
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // 单实例：已有管理器在跑时立即退出，避免两个进程争抢光标。
    let mutex_name = wide(MUTEX_NAME);
    // SAFETY: 名称与生命周期由本进程控制。
    let mutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) }
        .map_err(|_| internal("create cursor overlay singleton mutex"))?;
    // ERROR_ALREADY_EXISTS 时句柄仍然有效，两种情况下都要关。
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: 句柄由本进程独占。
        unsafe {
            let _ = CloseHandle(mutex);
        }
        return Ok(());
    }

    // 事件名里的 pid 是**父进程**的 pid，不是自己的。
    // 顺序与 `Op` 的下标一致。
    let handles = [
        open_event(parent_pid, "suppress")?,
        open_event(parent_pid, "restore")?,
        open_event(parent_pid, "shutdown")?,
    ];
    let ready = open_event(parent_pid, "ready")?;
    let ack = open_event(parent_pid, "ack")?;

    // SAFETY: 句柄在退出前关闭。
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) }
        .map_err(|_| internal("open system cursor manager parent"))?;

    let window = MessageWindow::create()?;
    // SAFETY: 事件句柄有效。
    unsafe { SetEvent(ready) }.map_err(|_| internal("signal system cursor manager ready"))?;

    let waits = [handles[0], handles[1], handles[2], parent];
    let message_wake = waits.len();
    let mut suppressed = false;
    loop {
        // 消息队列与四个句柄一起等：显示器变化要重新抑制，父进程消失要退出，
        // 两者都必须能打断等待。
        // SAFETY: 句柄都有效；窗口已建立，本线程拥有消息队列。
        let wake = unsafe { MsgWaitForMultipleObjects(Some(&waits), false, INFINITE, QS_ALLINPUT) }
            .0 as usize;

        if wake == message_wake {
            pump_messages();
            // 系统光标在显示器配置变化与电源恢复后会被重置，需要重新抑制。
            if window.take_invalidated() && suppressed && suppress_cursors().is_err() {
                break;
            }
            continue;
        }

        match wake {
            0 => {
                if suppress_cursors().is_err() {
                    // 抑制中途失败：不要 ack，直接退出，让父进程看到
                    // 「exited before acking」而不是假成功。
                    break;
                }
                suppressed = true;
                let _ = unsafe { SetEvent(ack) };
            }
            1 => {
                restore_cursors();
                suppressed = false;
                let _ = unsafe { SetEvent(ack) };
            }
            // 关闭请求与父进程消失：复原 → （关闭时）ack → 退出。
            // 失败与 `WAIT_FAILED` 走同一条复原路径。
            _ => {
                if suppressed {
                    restore_cursors();
                    suppressed = false;
                }
                if wake == Op::Shutdown.index() {
                    let _ = unsafe { SetEvent(ack) };
                }
                break;
            }
        }
    }

    if suppressed {
        restore_cursors();
    }
    window.close();
    // SAFETY: 句柄由本进程独占。
    unsafe {
        for handle in waits {
            let _ = CloseHandle(handle);
        }
        let _ = CloseHandle(ack);
        let _ = CloseHandle(mutex);
    }
    Ok(())
}

fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: `msg` 在调用期间有效。
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn open_event(pid: u32, op: &str) -> Result<HANDLE> {
    let name = wide(&event_name(pid, op));
    // SAFETY: 名称缓冲区在调用期间有效。
    unsafe {
        OpenEventW(
            EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            false,
            PCWSTR(name.as_ptr()),
        )
    }
    .map_err(|_| internal("open system cursor manager event"))
}

/// 把全部系统光标替换为空白光标。
fn suppress_cursors() -> Result<()> {
    for id in REPLACED {
        // `SetSystemCursor` **销毁**传入的句柄，所以每个被替换的光标都要一个
        // 新副本。
        let blank = blank_cursor()?;
        // SAFETY: 句柄所有权在这里转移给系统。
        unsafe { SetSystemCursor(blank, *id) }.map_err(|e| Error::Win32 {
            call: "SetSystemCursor",
            code: e.code().0 as u32,
        })?;
    }
    Ok(())
}

/// 生成一个全透明光标，热点在左上角。
///
/// AND 掩码全 1、XOR 掩码全 0 → 光标区域完全透明，但仍是合法光标。
fn blank_cursor() -> Result<HCURSOR> {
    // SAFETY: 只读系统度量。
    let (width, height) = unsafe {
        (
            GetSystemMetrics(SM_CXCURSOR).max(1),
            GetSystemMetrics(SM_CYCURSOR).max(1),
        )
    };
    // 单色位图的每行按 16 位对齐。
    let stride = (width as usize).div_ceil(16) * 2;
    let and_mask = vec![0xffu8; stride * height as usize];
    let xor_mask = vec![0x00u8; stride * height as usize];
    // SAFETY: 两个掩码缓冲区按 stride × height 分配，调用期间有效。
    unsafe {
        CreateCursor(
            None,
            0,
            0,
            width,
            height,
            and_mask.as_ptr() as *const c_void,
            xor_mask.as_ptr() as *const c_void,
        )
    }
    .map_err(|_| internal("create blank cursor"))
}

/// 从当前活动光标方案复原全部系统光标。
fn restore_cursors() {
    // SAFETY: 只影响当前会话的鼠标外观。
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
}

// ---------------------------------------------------------------- 变化侦测窗口

thread_local! {
    /// 窗口过程置位，消息循环消费。
    static INVALIDATED: AtomicBool = const { AtomicBool::new(false) };
}

/// 一个不可见窗口，只为接收广播消息（`WM_DISPLAYCHANGE` /
/// `WM_POWERBROADCAST`）。消息专用窗口收不到广播，所以用零尺寸的隐藏弹出窗口。
struct MessageWindow(HWND);

impl MessageWindow {
    fn create() -> Result<Self> {
        let class_name = wide("LunaSystemCursorManagerWindow");
        // SAFETY: 类名缓冲区在调用期间有效。
        let module = unsafe { GetModuleHandleW(None) }
            .map_err(|_| internal("resolve helper module handle"))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // SAFETY: 类结构体在调用期间有效。重复注册返回 0，不影响后续创建。
        unsafe { RegisterClassW(&class) };
        // SAFETY: 类已注册，其余参数都是常量。
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(class_name.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .map_err(|_| internal("create system cursor manager window"))?;
        Ok(MessageWindow(hwnd))
    }

    /// 取走「系统光标已被重置」的标记。
    fn take_invalidated(&self) -> bool {
        INVALIDATED.with(|flag| flag.swap(false, Ordering::Relaxed))
    }

    fn close(&self) {
        // SAFETY: 窗口由本进程创建。
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DISPLAYCHANGE => {
            INVALIDATED.with(|flag| flag.store(true, Ordering::Relaxed));
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let event = wparam.0 as u32;
            if event == PBT_APMRESUMEAUTOMATIC || event == PBT_APMRESUMESUSPEND {
                INVALIDATED.with(|flag| flag.store(true, Ordering::Relaxed));
            }
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 命令行是否是子进程模式；是则返回 `--parent-pid`。
pub fn child_mode_parent(args: &[String]) -> Option<Option<u32>> {
    if !args.iter().any(|a| a == "--system-cursor-manager") {
        return None;
    }
    let pid = args
        .iter()
        .position(|a| a == "--parent-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|value| value.parse::<u32>().ok());
    Some(pid)
}