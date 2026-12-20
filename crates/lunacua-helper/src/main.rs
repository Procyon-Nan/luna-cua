//! luna-cua helper：stdio 上的 computer-use 执行器。
//!
//! 进程契约见 `doc/03-protocol/lunacua-protocol.md`：
//!
//! - stdin 逐帧读 JSON-RPC 2.0，stdout 逐帧写响应
//! - stdin EOF → 优雅退出，退出码 0
//! - `--parent-pid` 指定的父进程消失 → 立即退出（防止孤儿进程持有输入）
//! - `interrupt` 方法 → 物理 Escape + 退出码 130
//!
//! 线程模型：
//!
//! - stdin 线程读帧；主线程等待帧或回合到期，持有租约、分发请求并写响应。
//! - UIA 线程：由 `Uia` 内部管理，主线程只做 `recv_timeout`。
//! - 父进程监视线程：通知主线程停止接收动作并释放租约。

mod guide;
mod monitor;
mod framing;
mod protocol;
mod window_protocol;

use std::io::Write;

use serde_json::{json, Value};

use protocol::Server;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // 光标管理器子进程：同一个 exe 的自调用模式。它不读 stdin，只等命名事件，
    // 所以必须在协议循环之前分叉出去。
    if let Some(parent) = lunacua_native::win::cursor_manager::child_mode_parent(&args) {
        let parent = match parent {
            Some(pid) => pid,
            None => {
                eprintln!("lunacua-helper: missing parent pid");
                std::process::exit(2);
            }
        };
        if let Err(e) = lunacua_native::win::cursor_manager::run_child(parent) {
            eprintln!("lunacua-helper: system cursor manager failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut parent_pid = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--parent-pid" => {
                parent_pid = args.get(index + 1).and_then(|v| v.parse::<u32>().ok());
                index += 2;
            }
            _ => index += 1,
        }
    }

    let (tx, frames) = std::sync::mpsc::sync_channel(0);
    if let Some(pid) = parent_pid {
        watch_parent(pid, tx.clone());
    }

    let mut server = match Server::new(tx.clone()) {
        Ok(server) => server,
        Err(e) => {
            // 启动失败要在第一条响应之前让调用方看到原因，否则它只会等超时。
            emit_error(
                Value::Null,
                -32603,
                &format!("lunacua-helper failed to start: {e}"),
            );
            std::process::exit(1);
        }
    };

    // 读线程等待 stdin；主线程在客户端空闲或只写入部分帧时仍可按时释放桌面。
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let mut epoch = 0;
        loop {
            let request = match framing::read_frame(&mut input) {
                Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes),
                end => {
                    lunacua_native::win::action::stop_observed_input();
                    guide::cancel_wait();
                    let _ = tx.send(Message::End(end.map(|_| ())));
                    break;
                }
            };
            if matches!(request.as_ref().ok().and_then(|r| r["method"].as_str()),
                Some("shutdown" | "interrupt" | "turn.end" | "session.end" | "turn.start" | "session.start"
                    | "desktop_cancel" | "desktop_close")) {
                epoch = lunacua_native::win::action::stop_observed_input();
                guide::cancel_wait();
            }
            if tx.send(Message::Request(epoch, request)).is_err() { break; }
        }
    });
    let stdout = std::io::stdout();
    let mut output = stdout.lock();

    let mut status = 0;
    loop {
        use std::sync::mpsc::RecvTimeoutError::{Disconnected, Timeout};
        let next = match server.idle_remaining() {
            Some(time) if time.is_zero() => Err(Timeout),
            Some(time) => frames.recv_timeout(time),
            None => frames.recv().map_err(|_| Disconnected),
        };
        let message = match next {
            Ok(message) => message,
            Err(Disconnected) => break,
            Err(Timeout) => {
                match server.expire_turn() {
                    Ok(Some(event)) => {
                        if write_value(&mut output, &event).is_err() { break; }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("lunacua-helper: idle cleanup failed: {}", e.message());
                        status = 1;
                        break;
                    }
                }
                continue;
            }
        };
        let request = match message {
            Message::Takeover => {
                if write_value(&mut output, &json!({
                    "jsonrpc": "2.0", "method": "event.state", "params": { "phase": "user_takeover" }
                })).is_err() { break; }
                continue;
            }
            Message::ParentExited => {
                status = 1;
                break;
            }
            Message::End(end) => {
                if let Err(e) = end { emit_error(Value::Null, -32700, &e.message()); }
                break;
            }
            Message::Request(epoch, Ok(request)) => {
                lunacua_native::win::action::begin_input_frame(epoch);
                request
            }
            Message::Request(_, Err(e)) => {
                emit_error(Value::Null, -32700, &format!("invalid JSON: {e}"));
                continue;
            }
        };

        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = match request.get("method").and_then(Value::as_str) {
            Some(method) => method.to_string(),
            None => {
                emit_error(id, -32600, "request is missing a method");
                continue;
            }
        };
        let params = request.get("params").cloned().unwrap_or(Value::Null);

        let response = match server.dispatch(&method, &params) {
            Ok(result) => {
                // 直接移入结果，避免 json! 再复制整段截图或录音。
                let mut response = json!({ "jsonrpc": "2.0", "id": id });
                response["result"] = result;
                response
            }
            Err(e) => {
                let mut data = json!({ "kind": error_kind(&e) });
                // 观察绑定动作的投递后错误必须保留不确定状态。
                if matches!(method.as_str(), "launch_app" | "click" | "view_type" | "view_press" | "view_scroll" | "view_drag" | "desktop_click" | "desktop_move" | "desktop_scroll" | "desktop_drag"
                    | "desktop_mouse_down" | "desktop_mouse_up" | "desktop_type_text" | "desktop_press_key" | "desktop_paste") {
                    data["dispatched"] = json!(match e {
                        lunacua_native::Error::InputOutcomeUnknown { .. } => "possibly_sent",
                        lunacua_native::Error::Win32 { call: "ShellExecuteW", .. } |
                            lunacua_native::Error::HResult { call: "ActivateApplication", .. } => "possibly_sent",
                        _ => "not_sent",
                    });
                }
                if let lunacua_native::Error::UserInput { dispatched, .. } = &e {
                    data["dispatched"] = json!(dispatched);
                }
                // 审批请求必须进 `data`：客户端要拿它显示「哪个应用、什么风险、
                // 能否一直允许」，并在 `policy.approve` 里回填 `app`。塞进
                // `message` 只能给人读，机器无法可靠解析。
                if let lunacua_native::Error::ApprovalRequired { request } = &e {
                    data["dispatched"] = json!("not_sent");
                    data["approvalId"] = json!(server.approval_id());
                    data["approvalRequest"] = serde_json::to_value(request)
                        .unwrap_or(serde_json::Value::Null);
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": e.json_rpc_code(),
                        "message": e.message(),
                        "data": data,
                    }
                })
            }
        };

        if let Err(e) = write_value(&mut output, &response) {
            eprintln!("lunacua-helper: write failed: {}", e.message());
            break;
        }

        // 派发事件在响应之后发送。顺序有讲究：调用方先拿到回执，再看到事件，
        // 才能把「这次动作」和「它的展示」对应起来而不需要额外的关联字段。
        for event in server.take_pending() {
            if let Err(e) = write_value(&mut output, &event) {
                eprintln!("lunacua-helper: event write failed: {}", e.message());
                break;
            }
        }

        // shutdown 与 interrupt 都要求进程立即结束：前者是协议的收尾，
        // 后者是「用户按了 Escape，别再动了」。
        if method == "shutdown" {
            break;
        }
        if method == "interrupt" && response.get("result").is_some() {
            let _ = write_value(
                &mut output,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "event.state",
                    "params": { "phase": "interrupted" }
                }),
            );
            status = 130;
            break;
        }
    }
    drop(server);
    std::process::exit(status);
}

enum Message {
    Request(u64, serde_json::Result<Value>),
    End(lunacua_native::Result<()>),
    ParentExited,
    Takeover,
}

fn write_value<W: Write>(writer: &mut W, value: &Value) -> Result<(), lunacua_native::error::Error> {
    let text = value.to_string();
    framing::write_frame(writer, text.as_bytes())
}

/// 在还没有请求上下文时写一条错误帧（启动失败、JSON 解析失败）。
fn emit_error(id: Value, code: i32, message: &str) {
    let frame = json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    });
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = write_value(&mut out, &frame);
}

fn error_kind(error: &lunacua_native::error::Error) -> &'static str {
    use lunacua_native::error::Error;
    match error {
        Error::WindowNotFound { .. } => "window_not_found",
        Error::WindowMinimized { .. } => "window_minimized",
        Error::WindowNotUsable { .. } => "window_not_usable",
        Error::WindowBoundsChanged => "window_bounds_changed",
        Error::WindowIdentityChanged => "window_identity_changed",
        Error::ForegroundChanged => "foreground_changed",
        Error::KeyboardFocusChanged => "keyboard_focus_changed",
        Error::DesktopLocked { .. } => "desktop_locked",
        Error::DesktopBusy => "desktop_busy",
        Error::ElementNotObserved { .. } => "element_not_observed",
        Error::ElementStale { .. } => "element_stale",
        Error::ElementHasNoBounds { .. } => "element_has_no_bounds",
        Error::PatternUnavailable { .. } => "pattern_unavailable",
        Error::IntegrityBlocked { .. } => "integrity_blocked",
        Error::PointOutsideTarget { .. } => "point_outside_target",
        Error::UserInput { takeover: true, .. } => "user_takeover",
        Error::UserInput { takeover: false, .. } => "pointer_moved",
        Error::ObservationInvalidated { .. } => "observation_invalidated",
        Error::InputOutcomeUnknown { .. } => "input_outcome_unknown",
        Error::Win32 { .. } => "win32",
        Error::HResult { .. } => "hresult",
        Error::Unsupported { .. } => "unsupported",
        Error::Internal { .. } => "internal",
        Error::Timeout { .. } => "timeout",
        Error::Protocol { .. } => "protocol",
        Error::InvalidParams { .. } => "invalid_params",
        Error::UnknownMethod { .. } => "unknown_method",
        Error::PolicyDenied { .. } => "policy_denied",
        Error::ApprovalRequired { .. } => "approval_required",
    }
}

/// 父进程消失时立即退出。
///
/// 用一个句柄 + 等待线程而不是轮询 PID：句柄在父进程退出时变成 signaled，
/// 调用方显式指定的父进程必须可监视；手工启动可省略 --parent-pid。
fn watch_parent(pid: u32, tx: std::sync::mpsc::SyncSender<Message>) {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };

    // SAFETY: 句柄在监视线程内独占，线程退出前不关闭也不会泄漏到主线程。
    // 以 `isize` 传递句柄值，避开 `HANDLE` 未实现 `Send` 的问题——所有权在这里
    // 明确转移，监视线程是唯一持有者。
    unsafe {
        let handle = match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(handle) => handle.0 as isize,
            Err(e) => {
                eprintln!("lunacua-helper: cannot watch parent process {pid}: {e}");
                std::process::exit(1);
            }
        };
        std::thread::spawn(move || {
            let handle = windows::Win32::Foundation::HANDLE(handle as *mut _);
            let result = WaitForSingleObject(handle, u32::MAX);
            let _ = CloseHandle(handle);
            if result == WAIT_OBJECT_0 {
                // 主线程在等帧时由它完整收尾；若它阻塞在系统调用或管道写入中，
                // 立即抬起本进程持有的按键并退出，由内核回收租约。
                if tx.try_send(Message::ParentExited).is_err() {
                    lunacua_native::win::input::exit_releasing_buttons(1);
                }
            }
        });
    }
}
