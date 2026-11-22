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
//! - 主线程：读帧、分发、写帧。所有业务状态归主线程独占，不需要锁。
//! - UIA 线程：由 `Uia` 内部管理，主线程只做 `recv_timeout`。
//! - 父进程监视线程：只在一个退出的分支上调用 `process::exit`。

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

    if let Some(pid) = parent_pid {
        watch_parent(pid);
    }

    let mut server = match Server::new() {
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

    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut output = stdout.lock();

    loop {
        let frame = match framing::read_frame(&mut input) {
            Ok(Some(frame)) => frame,
            // EOF：正常结束。
            Ok(None) => break,
            Err(e) => {
                emit_error(Value::Null, -32700, &e.message());
                break;
            }
        };

        let request: Value = match serde_json::from_slice(&frame) {
            Ok(value) => value,
            Err(e) => {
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
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => {
                let mut data = json!({ "kind": error_kind(&e) });
                // click 的输入派发阶段使用 sent / possibly_sent 成功回执；
                // 所有校验错误都在 SendInput 之前。保留未知结果的独立语义。
                if method == "click" {
                    data["dispatched"] = json!(match e {
                        lunacua_native::Error::InputOutcomeUnknown { .. } => "possibly_sent",
                        _ => "not_sent",
                    });
                }
                // 审批请求必须进 `data`：客户端要拿它显示「哪个应用、什么风险、
                // 能否一直允许」，并在 `policy.approve` 里回填 `app`。塞进
                // `message` 只能给人读，机器无法可靠解析。
                if let lunacua_native::Error::ApprovalRequired { request } = &e {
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
        if method == "interrupt" {
            let _ = write_value(
                &mut output,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "event.state",
                    "params": { "phase": "interrupted" }
                }),
            );
            lunacua_native::win::input::exit_releasing_buttons(130);
        }
    }

    // 退出前释放物理状态：可能还按着的鼠标键必须抬起，否则用户桌面会卡在拖拽。
    lunacua_native::win::action::release_all();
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
        Error::DesktopLocked { .. } => "desktop_locked",
        Error::ElementNotObserved { .. } => "element_not_observed",
        Error::ElementStale { .. } => "element_stale",
        Error::ElementHasNoBounds { .. } => "element_has_no_bounds",
        Error::PatternUnavailable { .. } => "pattern_unavailable",
        Error::IntegrityBlocked { .. } => "integrity_blocked",
        Error::PointOutsideTarget { .. } => "point_outside_target",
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
/// 轮询 PID 会因为 PID 复用而失效。`OpenProcess` 失败时按「父进程已不可监视」
/// 处理，不阻止 helper 启动——手工调试时没有父进程是正常情况。
fn watch_parent(pid: u32) {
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
            Err(_) => return,
        };
        std::thread::spawn(move || {
            let handle = windows::Win32::Foundation::HANDLE(handle as *mut _);
            let result = WaitForSingleObject(handle, u32::MAX);
            let _ = CloseHandle(handle);
            if result == WAIT_OBJECT_0 {
                lunacua_native::win::input::exit_releasing_buttons(1);
            }
        });
    }
}
