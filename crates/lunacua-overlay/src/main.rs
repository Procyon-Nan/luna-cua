//! 覆盖层进程入口。
//!
//! 线程模型：
//!
//! - 主线程：消息循环 + 渲染。D3D/D2D/DComp 都必须在持有窗口的线程上工作。
//! - 读线程：从 stdin 读帧，投进队列，再 `SetEvent` 唤醒主线程。
//!
//! 读线程通过未命名事件通知主线程处理队列，无需访问窗口句柄。
//!
//! 输出：上行事件写到 stdout。helper 用它得知 `ready` 与 `recreated`。

use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use lunacua_native::win::overlay::protocol::{Command, Event, Pulse};
use lunacua_native::win::overlay::renderer::{encode_event, Renderer, State, DESTROYED};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    QS_ALLINPUT,
};

fn main() {
    let _ = lunacua_native::win::dpi::init_dpi_awareness();

    // 自检：建链、画一帧、退出。用于在没有 stdin 的情况下验证渲染路径。
    if std::env::args().skip(1).any(|a| a == "--selftest") {
        selftest();
        return;
    }

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    // SAFETY: 事件句柄在进程存活期间有效；主线程与读线程各自持有用途。
    let wake = match unsafe { CreateEventW(None, false, false, None) } {
        Ok(handle) => handle,
        Err(e) => {
            emit(&Event::Failed {
                reason: format!("CreateEventW failed: {e}"),
            });
            std::process::exit(1);
        }
    };
    start_stdin_reader(tx, wake);

    let mut renderer = match Renderer::create() {
        Ok(renderer) => renderer,
        Err(e) => {
            emit(&Event::Failed { reason: e });
            std::process::exit(1);
        }
    };
    emit(&Event::Ready {
        hwnd: renderer.hwnd().0 as i64,
        width: 0,
        height: 0,
    });

    match run(&mut renderer, &rx, wake) {
        Ok(()) => {}
        Err(e) => {
            emit(&Event::Failed { reason: e });
            std::process::exit(1);
        }
    }
    // SAFETY: 句柄由本进程独占，此时读线程已退出（stdin 关闭或进程即将结束）。
    unsafe {
        let _ = CloseHandle(wake);
    }
}

/// 建链 → 填满屏幕 → 画几帧 → 报告每一步。没有 stdin / 消息循环。
fn selftest() {
    let mut renderer = match Renderer::create() {
        Ok(renderer) => renderer,
        Err(e) => {
            println!("create failed: {e}");
            std::process::exit(1);
        }
    };
    println!("create ok hwnd=0x{:x} warp={}", renderer.hwnd().0 as usize, renderer.using_warp());

    let size = virtual_desktop();
    println!("virtual desktop {:?}", size);
    if let Err(e) = renderer.resize(size.0, size.1, size.2, size.3) {
        println!("resize failed: {e}");
        std::process::exit(1);
    }
    println!("resize ok");

    let state = State {
        x: size.0 + size.2 as i32 / 2,
        y: size.1 + size.3 as i32 / 2,
        pressed: false,
        pulse: Some(Pulse {
            remaining_ms: 200,
            total_ms: 320,
        }),
        pill: Some("Luna is using your computer".to_string()),
        cursor: true,
        ..State::default()
    };
    for frame in 0..3 {
        match renderer.draw(&state) {
            Ok(()) => println!("frame {frame} ok"),
            Err(e) => { eprintln!("frame {frame} failed: {e}"); std::process::exit(1); }
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    renderer.recreate("selftest").expect("recreate overlay");
    assert!(!DESTROYED.with(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)));
    renderer.draw(&state).expect("draw current state after recreation");
    println!("selftest ok");
}

fn virtual_desktop() -> (i32, i32, u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    // SAFETY: 只读系统度量。
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32,
        )
    }
}

fn run(renderer: &mut Renderer, commands: &Receiver<Vec<u8>>, wake: HANDLE) -> Result<(), String> {
    let mut state = State::default();
    let mut pulse_started: Option<Instant> = None;
    let waits = [wake];

    // 先建一次最小尺寸：读到第一条 Resize 之前也要有可用的 surface。
    renderer.resize(0, 0, 1, 1)?;

    loop {
        // 波纹进行中要逐帧画衰减，否则等指令。
        let timeout = if pulse_started.is_some() { 16 } else { u32::MAX };
        // SAFETY: 句柄有效；本线程拥有窗口的消息队列。
        let reason = unsafe { MsgWaitForMultipleObjects(Some(&waits), false, timeout, QS_ALLINPUT) };

        let code = reason.0 as usize;
        if code == WAIT_OBJECT_0.0 as usize + 1 {
            pump();
        } else if reason != WAIT_OBJECT_0 && reason != WAIT_TIMEOUT {
            return Err(format!("MsgWaitForMultipleObjects failed: {}", reason.0));
        }

        let present = drain_commands(renderer, commands, &mut state, &mut pulse_started)?;
        if DESTROYED.with(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Ok(());
        }

        // 波纹按时间衰减；过期就清掉。
        if let (Some(started), Some(pulse)) = (pulse_started, state.pulse) {
            let elapsed = started.elapsed().as_millis() as u32;
            if elapsed >= pulse.total_ms {
                state.pulse = None;
                pulse_started = None;
            } else {
                state.pulse = Some(Pulse {
                    remaining_ms: pulse.total_ms - elapsed,
                    total_ms: pulse.total_ms,
                });
            }
        }

        if let Err(e) = renderer.draw(&state) {
            renderer.recreate(&e)?;
            renderer.draw(&state)?;
            emit(&Event::Recreated { reason: e });
        }
        if present { emit(&Event::Presented); }
    }
}

fn drain_commands(
    renderer: &mut Renderer,
    commands: &Receiver<Vec<u8>>,
    state: &mut State,
    pulse_started: &mut Option<Instant>,
) -> Result<bool, String> {
    let mut present = false;
    while let Ok(frame) = commands.try_recv() {
        let command: Command =
            serde_json::from_slice(&frame).map_err(|e| format!("invalid command: {e}"))?;
        match command {
            Command::Resize {
                origin_x,
                origin_y,
                width,
                height,
            } => renderer.resize(origin_x, origin_y, width, height)?,
            Command::Cursor {
                x,
                y,
                pressed,
                pulse,
            } => {
                state.cursor = true;
                state.x = x;
                state.y = y;
                state.pressed = pressed;
                state.pulse = pulse;
                *pulse_started = pulse.map(|_| Instant::now());
            }
            Command::Pill { text } => state.pill = text,
            Command::Annotations { marks } => {
                state.marks = marks;
                present = true;
            }
            // 与窗口关闭一样，在绘制前正常退出。
            Command::Shutdown => {
                DESTROYED.with(|flag| flag.store(true, std::sync::atomic::Ordering::Relaxed));
            }
        }
    }
    Ok(present)
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: `msg` 在调用期间有效；本线程拥有该窗口的消息队列。
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn emit(event: &Event) {
    let payload = encode_event(event);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(&(payload.len() as u32).to_le_bytes());
    let _ = out.write_all(&payload);
    let _ = out.flush();
}

/// 从 stdin 读帧并投递；每帧都唤醒主线程。
fn start_stdin_reader(tx: mpsc::Sender<Vec<u8>>, wake: HANDLE) {
    // 以 `isize` 传递句柄：所有权在这里明确转移，读线程是唯一使用者。
    let wake = wake.0 as isize;
    std::thread::spawn(move || {
        let wake = HANDLE(wake as *mut _);
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        loop {
            let mut prefix = [0u8; 4];
            if input.read_exact(&mut prefix).is_err() {
                // stdin 关闭：helper 没了，覆盖层也该退出。
                std::process::exit(0);
            }
            let len = u32::from_le_bytes(prefix) as usize;
            if len > 1 << 20 {
                std::process::exit(1);
            }
            let mut payload = vec![0u8; len];
            if input.read_exact(&mut payload).is_err() {
                std::process::exit(0);
            }
            if tx.send(payload).is_err() {
                std::process::exit(0);
            }
            // SAFETY: 事件句柄在进程存活期间有效。
            unsafe {
                let _ = SetEvent(wake);
            }
        }
    });
}