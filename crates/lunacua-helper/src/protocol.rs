//! JSON-RPC 2.0 方法与业务状态。
//!
//! 窗口标识 `win32:0x<HWND>@<PID>` 用于检查句柄复用。窗口观察生成的元素标识包含观察与节点序号；使用元素时校验所属观察。
//! 动作回执记录派发状态。完整方法表见 `doc/03-protocol/lunacua-protocol.md`。

use serde::Deserialize;
use serde_json::{json, Value};
use crate::guide;
use crate::window_protocol::{ClickTarget, VERSION};
use windows::Win32::Foundation::HWND;

use lunacua_native::error::{Error, Result};
use lunacua_native::win::action::{self, Dispatched};
use lunacua_native::win::apps;
use lunacua_native::win::audio;
use lunacua_native::win::capture::{Capturer, CursorStyle, DesktopFrame, Shot};
use lunacua_native::win::cursor_manager::CursorManager;
use lunacua_native::win::desktop::{self, Shots};
use lunacua_native::win::input;
use lunacua_native::win::overlay::client::Overlay;
use lunacua_native::win::overlay::protocol::{Mark, Pulse};
use lunacua_native::win::registry::{ObservationId, RecordedScreenshot, Registry};
use lunacua_native::win::policy::{self, Target};
use lunacua_native::win::url_policy;
use lunacua_native::win::session::{Guard, Turn, Verdict};
use lunacua_native::win::settle;
use lunacua_native::win::tree::{format_tree, ScrollDirection};
use lunacua_native::win::uia::Uia;
use lunacua_native::win::window::{self, Rect, WindowId};

/// 点击波纹总时长。
const PULSE_MS: u32 = 320;

/// 树文本的字符预算。超过时截断并标记 `truncated`。
const TREE_BUDGET: usize = 64 * 1024;

/// 窗口 RPC 的默认截图宽度；传入 0 保留原始像素。
const DEFAULT_CAPTURE_WIDTH: u32 = 1280;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureOptions {
    max_width: Option<u32>,
    overview: Option<bool>,
    #[serde(default)]
    cursor_style: CursorStyle,
}

fn capture_options(params: &Value) -> Result<CaptureOptions> {
    Option::<CaptureOptions>::deserialize(params).map(Option::unwrap_or_default)
        .map_err(|e| Error::InvalidParams { detail: format!("invalid screenshot options: {e}") })
}

/// 把动作层的派发回调转成 JSON-RPC 通知帧。
///
/// 回调先将通知放入队列。主循环写完响应帧后依次发送通知。
struct DispatchCollector {
    observation: ObservationId,
    window: WindowId,
    frames: Vec<Value>,
    /// 最近一次带屏幕坐标的派发。覆盖层据此把光标画到「刚刚点的位置」。
    last_point: Option<(i32, i32)>,
}

impl DispatchCollector {
    fn new(observation: ObservationId, window: WindowId) -> Self {
        DispatchCollector {
            observation,
            window,
            frames: Vec::new(),
            last_point: None,
        }
    }
}

impl lunacua_native::win::action::Observer for DispatchCollector {
    fn dispatch(&mut self, info: lunacua_native::win::action::DispatchInfo) {
        self.last_point = info.point;
        let point = info.point.map(|(x, y)| json!({ "x": x, "y": y }));
        self.frames.push(json!({
            "jsonrpc": "2.0",
            "method": "event.dispatch",
            "params": {
                "observationId": encode_observation(self.observation),
                "kind": info.kind,
                "route": info.route.as_str(),
                "windowId": encode_window_id(self.window),
                "point": point,
            }
        }));
    }
}

struct PendingApproval { id: String, method: String, params: Value, app: String }

impl PendingApproval {
    fn matches(&self, method: &str, params: &Value, id: &Value) -> bool {
        let (Some(actual), Some(original)) = (params.as_object(), self.params.as_object()) else { return false };
        id.as_str() == Some(self.id.as_str()) && method == self.method && actual.len() == original.len() + 1
            && original.iter().all(|(key, value)| actual.get(key) == Some(value))
    }
}

struct DesktopContext {
    display: Option<usize>,
    foreground: Option<WindowId>,
    displays: Vec<Rect>,
    frame: Option<DesktopFrame>,
}

impl DesktopContext {
    fn current() -> Result<Self> {
        Ok(Self {
            display: None,
            foreground: WindowId::from_hwnd(input::foreground_window()),
            displays: lunacua_native::win::capture::display_layout()?,
            frame: None,
        })
    }

    fn validate(&self, dragging: bool) -> Result<()> {
        let current = Self::current()?;
        if self.displays != current.displays {
            return Err(Error::ObservationInvalidated { reason: "display layout changed" });
        }
        if !dragging && self.foreground != current.foreground { return Err(Error::ForegroundChanged); }
        Ok(())
    }
}

pub struct Server {
    pub uia: Uia,
    pub registry: Registry,
    /// 已开始但未结束的会话。
    session_open: bool,
    /// 正在进行的音频录制。同一时刻最多一个。
    recorder: Option<audio::Recorder>,
    /// 系统光标管理器。首次抑制时光标才启动子进程。
    cursor: Option<CursorManager>,
    /// 覆盖层进程。不可用时保持 `None`，所有展示调用退化为空操作。
    overlay: Option<Overlay>,
    capturer: Capturer,
    /// 桌面截图注册表。桌面级坐标动作必须引用其中的一张。
    shots: Shots,
    desktop_context: Option<DesktopContext>,
    /// 访问策略与审批票据。
    guard: Guard,
    // Trusted host approval for this one dispatch. Never retained while awaiting the next frame.
    approved_app: Option<String>,
    challenge: Option<PendingApproval>,
    /// 当前回合。物理状态的作用域。
    turn: Turn,
    monitor: Option<crate::monitor::InputMonitor>,
    notify: std::sync::mpsc::SyncSender<crate::Message>,
    observed_revision: Option<u64>,
    /// 本次请求里产生的派发事件。分发结束时由调用方取出写回。
    pending: Vec<Value>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Err(e) = self.finish_turn() {
            eprintln!("lunacua-helper: turn cleanup failed: {}", e.message());
        }
    }
}

impl Server {
    pub fn new(notify: std::sync::mpsc::SyncSender<crate::Message>) -> Result<Self> {
        // DPI 感知必须在任何窗口查询之前设定，否则返回的坐标是被虚拟化的逻辑
        // 像素，与 `SendInput` 的物理像素单位不一致。
        // 已设置 DPI 策略的进程沿用原设置。
        let _ = lunacua_native::win::dpi::init_dpi_awareness();
        let uia = Uia::new()?;
        // 53 个随机位可无损跨 JSON / JS，并使新 helper 的观察命名空间独立。
        let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }
            .map_err(|e| Error::HResult { call: "CoCreateGuid", hr: e.code().0 })?;
        let epoch = u64::from_be_bytes(guid.data4) & ((1u64 << 53) - 1);
        Ok(Server {
            uia,
            registry: Registry::new(epoch),
            session_open: false,
            recorder: None,
            cursor: None,
            overlay: None,
            capturer: Capturer::new(),
            shots: Shots::default(),
            desktop_context: None,
            guard: Guard::load()?,
            approved_app: None,
            challenge: None,
            turn: Turn::default(),
            monitor: None,
            notify,
            observed_revision: None,
            pending: Vec::new(),
        })
    }

    pub fn epoch(&self) -> u64 {
        self.registry.epoch()
    }

    /// 取出本次请求累积的派发事件。
    pub fn take_pending(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.pending)
    }

    /// 把动作层收集到的派发事件并入本次请求的待发队列。
    fn absorb(&mut self, collector: DispatchCollector) {
        // 先把光标挪到派发点，再放行事件：用户看到的顺序应当是
        // 「指针到了 → 按钮按下」。
        if let Some((x, y)) = collector.last_point {
            self.move_overlay_cursor(x, y, false);
        }
        self.pending.extend(collector.frames);
    }


    /// 分发一个方法。`Ok(value)` 是 result，`Err` 会变成 error。
    pub fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value> {
        let previous = self.challenge.take();
        if let Some(id) = params.get("approvalId") {
            let pending = previous.filter(|pending| pending.matches(method, params, id))
                .ok_or_else(|| Error::PolicyDenied { reason: "application approval expired or does not match this operation".into() })?;
            self.approved_app = Some(pending.app);
            let result = self.dispatch_inner(method, &pending.params);
            self.approved_app = None;
            return result;
        }
        let result = self.dispatch_inner(method, params);
        if let Err(Error::ApprovalRequired { request }) = &result {
            let nonce = unsafe { windows::Win32::System::Com::CoCreateGuid() }
                .map_err(|e| Error::HResult { call: "CoCreateGuid", hr: e.code().0 })?;
            self.challenge = Some(PendingApproval { id: format!("{nonce:?}"), method: method.into(),
                params: params.clone(), app: request.app.clone() });
        }
        result
    }

    pub fn approval_id(&self) -> Option<&str> { self.challenge.as_ref().map(|pending| pending.id.as_str()) }

    fn dispatch_inner(&mut self, method: &str, params: &Value) -> Result<Value> {
        // A guide lease can only be closed, never upgraded in place.
        if guide::active() && !matches!(method,
            "capabilities" | "policy.get" | "list_windows" | "list_apps" | "get_window" |
            "observe" | "capture_desktop" | "wait_for_stable" | "guide_start" | "guide_step" |
            "annotate" | "clear_annotations" | "desktop_cancel" | "desktop_close" |
            "interrupt" | "turn.end" | "session.end" | "shutdown") {
            return Err(Error::PolicyDenied { reason: "guide mode only permits observation and annotations".into() });
        }
        let action: fn(&mut Self, &Value) -> Result<Value> = match method {
            "capabilities" => return Ok(self.capabilities()),
            "session.start" => return self.session_start(params),
            "session.end" | "shutdown" => return self.session_end(),
            "list_windows" => return self.list_windows(),
            "list_apps" => return self.list_apps(),
            "get_window" => return self.get_window(params),
            "launch_app" => Self::launch_app,
            "activate_window" => Self::activate_window,
            "observe" => Self::observe,
            "wait_for_stable" => Self::wait_for_stable,
            "click" => Self::click,
            "view_type" => Self::view_type,
            "view_press" => Self::view_press,
            "view_scroll" => Self::view_scroll,
            "view_drag" => Self::view_drag,
            "type_text" => Self::type_text,
            "press_key" => Self::press_key,
            "scroll" => Self::scroll,
            "set_value" => Self::set_value,
            "drag" => Self::drag,
            "perform_secondary_action" => Self::secondary_action,
            "paste" => Self::paste,
            "start_audio_recording" => Self::start_audio_recording,
            "stop_audio_recording" => |s, _| s.stop_audio_recording(),
            "suppress_system_cursor" => |s, _| s.suppress_system_cursor(),
            "guide_start" => Self::guide_start,
            "guide_step" => Self::guide_step,
            "annotate" => Self::annotate,
            "clear_annotations" => |s, _| s.clear_annotations(),
            "start_overlay" => Self::start_overlay,
            "stop_overlay" => |s, _| s.stop_overlay(),
            "overlay_cursor" => Self::overlay_cursor,
            "overlay_pill" => Self::overlay_pill,
            "restore_system_cursor" => |s, _| s.restore_system_cursor(),
            "capture_desktop" => Self::capture_desktop,
            "desktop_click" => Self::desktop_click,
            "desktop_move" => Self::desktop_move,
            "desktop_scroll" => Self::desktop_scroll,
            "desktop_drag" => Self::desktop_drag,
            "desktop_mouse_down" => Self::desktop_mouse_down,
            "desktop_mouse_up" => Self::desktop_mouse_up,
            "desktop_type_text" => Self::desktop_type_text,
            "desktop_press_key" => Self::desktop_press_key,
            "desktop_paste" => Self::desktop_paste,
            "desktop_cancel" => Self::desktop_cancel,
            "desktop_close" => |s, _| s.desktop_close(),
            "interrupt" => |s, _| s.interrupt(),
            "policy.get" => return Ok(self.policy_get()),
            "policy.set" => return self.policy_set(params),
            "policy.approve" => return self.policy_approve(params),
            "turn.start" => return self.turn_start(params),
            "turn.end" => return self.turn_end(),
            other => return Err(Error::UnknownMethod { method: other.to_string() }),
        };
        if !self.turn.touch() {
            if let Some(event) = self.expire_turn()? { self.pending.push(event); }
            return Err(Error::InvalidParams { detail: "desktop control requires an active turn".into() });
        }
        // Cleanup must remain available after losing input ownership.
        if matches!(method, "guide_start" | "clear_annotations" | "interrupt" | "desktop_cancel" | "desktop_close" | "stop_audio_recording"
            | "restore_system_cursor" | "stop_overlay" | "overlay_cursor" | "overlay_pill") {
            return action(self, params);
        }
        self.guarded(method, |server| action(server, params))
    }

    fn guarded(&mut self, method: &str, run: impl FnOnce(&mut Self) -> Result<Value>) -> Result<Value> {
        let revision = action::user_revision();
        let observing = matches!(method, "capture_desktop" | "observe");
        if guide::active() {
            if !observing && self.observed_revision != Some(revision) {
                return Err(Error::ObservationInvalidated { reason: "user acted since the last guide observation" });
            }
        } else if crate::monitor::taken() || crate::monitor::moving() {
            return self.interrupted("not_sent");
        } else if self.observed_revision != Some(revision) {
            if !observing { return self.interrupted("not_sent"); }
            // A fresh observation can replace stale state as soon as the pointer is quiet.
            if self.observed_revision.is_some() { self.invalidate_observation()?; }
        }
        if method.starts_with("desktop_") && method != "desktop_mouse_up" {
            if let Some(context) = &self.desktop_context {
                // Dragging between applications may change focus but never the display layout.
                if let Err(error) = context.validate(method == "desktop_move" && input::dragging()) {
                    input::release_buttons()?;
                    return Err(error);
                }
            }
        }
        let result = run(self);
        if !guide::active() && (revision != action::user_revision() || crate::monitor::taken()) {
            // The operation may already have dispatched a prefix before the hook fired.
            let dispatched = match &result {
                _ if observing => "not_sent",
                Ok(value) if value["dispatched"] == "sent" => "sent",
                _ => "possibly_sent",
            };
            return self.interrupted(dispatched);
        }
        if observing && result.is_ok() { self.observed_revision = Some(revision); }
        result
    }

    fn interrupted(&mut self, dispatched: &'static str) -> Result<Value> {
        self.invalidate_observation()?;
        Err(Error::UserInput { takeover: crate::monitor::taken(), dispatched })
    }

    fn invalidate_observation(&mut self) -> Result<()> {
        self.observed_revision = None;
        self.registry.clear();
        self.clear_capture();
        self.challenge = None;
        self.overlay = None;
        input::release_buttons()
    }

    fn capabilities(&self) -> Value {
        json!({
            "protocolVersion": VERSION,
            "desktopLease": true,
            "isolatedTurns": true,
            "inputInterruption": true,
            "observedActions": true,
            "desktopScreenshotPixels": true,
            "displaySelection": true,
            "guide": true,
            "foregroundHandoff": true,
            "epoch": self.epoch(),
            "platform": "windows",
            "screenshot": lunacua_native::win::capture::capture_supported(),
            "accessibility": true,
            "input": "send_input",
            "captureWidth": DEFAULT_CAPTURE_WIDTH,
            "treeBudget": TREE_BUDGET,
            "maxDepth": lunacua_native::win::tree::DEFAULT_MAX_DEPTH,
            "childLimit": lunacua_native::win::tree::DEFAULT_CHILD_LIMIT,
            // 默认关闭系统回放录音；LUNA_ENABLE_AUDIO=1 时声明音频能力。
            "audio": std::env::var("LUNA_ENABLE_AUDIO").as_deref() == Ok("1"),
            // 光标抑制需要 `SetSystemCursor`，即对当前登录会话的系统光标有
            // 写权限。默认开启：不抑制光标的话，模型的操作与用户的鼠标会同时
            // 出现，用户无法判断哪个是真光标。
            "systemCursor": true,
            // 覆盖层是可选的展示层：它不影响 computer use 本身，只影响
            // 用户能否看见代理在动。
            "overlay": true,
        })
    }

    // ---------------------------------------------------------------- session

    fn start_lease(&mut self, id: &str) -> Result<()> {
        self.turn.start(id)?;
        self.observed_revision = Some(action::user_revision());
        match crate::monitor::InputMonitor::start(self.notify.clone()) {
            Ok(monitor) => self.monitor = Some(monitor),
            Err(error) => { self.turn.end(); return Err(error); }
        }
        Ok(())
    }

    fn session_start(&mut self, params: &Value) -> Result<Value> {
        let id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("default");
        if self.session_open {
            return Err(Error::InvalidParams { detail: "end the active session before starting another".into() });
        }
        self.start_lease(id)?;
        self.session_open = true;
        Ok(json!({ "sessionId": id, "epoch": self.epoch() }))
    }

    fn session_end(&mut self) -> Result<Value> {
        // 释放跨调用的物理输入状态，并使先前观察失效。
        self.finish_turn()?;
        self.guard.clear_approvals();
        self.session_open = false;
        Ok(json!({ "ok": true }))
    }

    // ---------------------------------------------------------------- policy

    fn policy_get(&self) -> Value {
        json!({
            "policy": self.guard.policy(),
            "approvals": policy::describe_approvals(self.guard.approvals()),
            "turn": {
                "id": self.turn.id(),
                "active": self.turn.is_active(),
            },
        })
    }

    /// 替换策略。传入的对象按 `Policy` 的结构解析，缺省字段走默认值。
    fn policy_set(&mut self, params: &Value) -> Result<Value> {
        let raw = params.get("policy").ok_or_else(|| Error::InvalidParams {
            detail: "policy is required".into(),
        })?;
        let policy: policy::Policy =
            serde_json::from_value(raw.clone()).map_err(|e| Error::InvalidParams {
                detail: format!("policy does not parse: {e}"),
            })?;
        self.guard.set_policy(policy);
        // 策略变了，旧票据的意义也变了——全部作废。
        self.guard.clear_approvals();
        Ok(self.policy_get())
    }

    /// 记一次审批。`app` 可以是 AUMID、完整路径或进程名。
    fn policy_approve(&mut self, params: &Value) -> Result<Value> {
        let app = params
            .get("app")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "app is required".into(),
            })?;
        let persistent = params
            .get("persistent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let granted = self.guard.approve(app, persistent);
        Ok(json!({
            "app": app,
            "persistent": granted,
            // 要求了持久审批但策略不允许时，这张票据只覆盖一次。
            "downgraded": persistent && !granted,
        }))
    }

    /// 开始一个新回合。旧回合的物理状态先释放。
    fn turn_start(&mut self, params: &Value) -> Result<Value> {
        if !self.session_open {
            return Err(Error::InvalidParams { detail: "start a session before starting a turn".into() });
        }
        let id = params
            .get("turnId")
            .and_then(Value::as_str)
            .unwrap_or("turn");
        if params.get("reloadPolicy") == Some(&Value::Bool(true)) {
            self.finish_turn()?;
            self.guard = Guard::load()?;
        } else if self.turn.is_active() {
            self.release_turn_state()?;
            if let Some(monitor) = self.monitor.take() { monitor.stop()?; }
        }
        self.start_lease(id)?;
        Ok(json!({ "turnId": id, "epoch": self.epoch() }))
    }

    /// 结束当前回合。
    fn turn_end(&mut self) -> Result<Value> {
        Ok(json!({ "ok": true, "wasActive": self.finish_turn()? }))
    }

    pub fn idle_remaining(&self) -> Option<std::time::Duration> {
        self.turn.idle_remaining()
    }

    pub fn expire_turn(&mut self) -> Result<Option<Value>> {
        Ok(self.finish_turn()?.then(|| json!({
            "jsonrpc": "2.0", "method": "event.state", "params": { "phase": "expired" }
        })))
    }

    fn finish_turn(&mut self) -> Result<bool> {
        self.challenge = None;
        if !self.turn.is_active() { return Ok(false); }
        let cleanup = self.release_turn_state();
        let stopped = self.monitor.take().map_or(Ok(()), crate::monitor::InputMonitor::stop);
        self.turn.end();
        guide::set_active(false);
        cleanup?;
        stopped?;
        Ok(true)
    }

    /// 即使键鼠释放失败，也要清空观察、审批和展示资源。
    fn release_turn_state(&mut self) -> Result<()> {
        self.guard.clear_approvals();
        let released = input::release_buttons();
        self.registry.clear();
        self.clear_capture();
        self.recorder = None;
        self.overlay = None;
        self.cursor = None;
        released
    }

    fn interrupt(&mut self) -> Result<Value> {
        if !guide::active() { let _ = input::send_escape(); }
        self.finish_turn()?;
        Ok(json!({ "ok": true }))
    }

    // ---------------------------------------------------------------- discovery

    fn list_windows(&self) -> Result<Value> {
        Ok(Self::window_snapshot(&window::list_windows()?))
    }

    fn window_snapshot(windows: &[window::WindowInfo]) -> Value {
        let foreground = input::foreground_window();
        let items: Vec<Value> = windows
            .iter()
            .map(|w| {
                json!({
                    "windowId": encode_window_id(w.id),
                    "app": w.process_name,
                    "title": w.title,
                    "className": w.class_name,
                    "focused": w.id.hwnd == foreground.0 as isize,
                    "minimized": window::is_minimized(HWND(w.id.hwnd as *mut _)),
                    "bounds": rect_json(w.bounds),
                })
            })
            .collect();
        let foreground = WindowId::from_hwnd(foreground);
        let executable = foreground.and_then(|w| lunacua_native::win::process::image_path_of_pid(w.pid).ok());
        json!({ "windows": items, "foregroundId": foreground.map(encode_window_id), "foregroundExecutable": executable })
    }

    fn list_apps(&self) -> Result<Value> {
        let (apps, windows) = apps::catalog()?;
        let mut result = Self::window_snapshot(&windows);
        let entries: Vec<Value> = apps
            .into_iter()
            .map(|e| {
                json!({
                    "id": e.id,
                    "displayName": e.display_name,
                    "windowIds": e.window_ids.into_iter().map(encode_window_id).collect::<Vec<_>>(),
                    "executable": e.executable.map(|p| p.display().to_string()),
                    "source": e.source.as_str(),
                    "useCount": e.use_count,
                    "lastUsedUnix": e.last_used_unix,
                })
            })
            .collect();
        result["apps"] = Value::Array(entries);
        Ok(result)
    }

    fn get_window(&self, params: &Value) -> Result<Value> {
        let id = self.window_id(params)?;
        let info = window::resolve(id)?;
        Ok(json!({
            "windowId": encode_window_id(info.id),
            "app": info.process_name,
            "title": info.title,
            "className": info.class_name,
            "bounds": rect_json(info.bounds),
        }))
    }

    /// 启动一个应用。
    ///
    /// 顺序是固定的，每一步都不省略：
    ///
    /// 1. **解析**目标（`apps::resolve_launch`）：包清单、AppsFolder 项、完整路径
    ///    或注册的可执行名。解析不出完整路径时拒绝——
    ///    `app policy requires a resolved executable path`。
    /// 2. **身份校验**（`win::app_identity`）：读版本资源的 `ProductName` 与签名
    ///    主体。只有版本信息缺失才拒绝；签名缺失记进回执，由调用方判断。
    /// 3. **策略判定**：与所有其它动作走同一套 `Guard`。
    /// 4. **启动**：打包应用走 `ActivateApplication`，其余走 shell。
    fn launch_app(&mut self, params: &Value) -> Result<Value> {
        let app = params
            .get("app")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "app is required".into(),
            })?;
        let target = apps::resolve_launch(app)?;
        let identity = lunacua_native::win::app_identity::inspect(&target.executable)?;
        if !identity.is_resolvable() {
            return Err(Error::PolicyDenied {
                reason: "app policy requires a resolved executable path".into(),
            });
        }
        self.authorize(
            &target.process,
            Some(&target.executable),
            target.aumid.as_deref(),
            &target.display_name,
        )?;
        Self::check_expected_foreground(params)?;
        target.launch()?;
        Ok(json!({
            "ok": true,
            "app": target.id,
            "displayName": target.display_name,
            "executable": target.executable,
            "productName": identity.product_name,
            "version": identity.version,
            "signer": identity.signer(),
        }))
    }

    /// 对当前窗口做策略判定。
    ///
    /// 每个动作都要走这一步：策略是「哪些应用允许被操作」，而动作的目标是
    /// 窗口——中间靠进程名与 AUMID 连起来。
    fn authorize_window(&mut self, hwnd: HWND) -> Result<()> {
        let pid = lunacua_native::win::process::pid_of_window(hwnd);
        let process = lunacua_native::win::process::process_name_of_pid(pid);
        let executable = lunacua_native::win::process::image_path_of_pid(pid).ok();
        let aumid = lunacua_native::win::packages::aumid_of_pid(pid);
        // 显示名取应用目录里的那条，取不到才退回进程名。窗口标题是**文档**的名字
        // （`无标题 - 画图`），把它当成应用名会让审批界面说出错误的东西。
        let display_name = apps::resolve(&process)
            .map(|entry| entry.display_name)
            .unwrap_or_else(|| process.clone());
        self.authorize(
            &process,
            executable.as_deref().map(std::path::Path::new),
            aumid.as_deref(),
            &display_name,
        )
    }

    /// 浏览器 URL 规则检查。
    ///
    /// 从观察树取得 URL 时应用规则；树未提供 URL 时跳过这项检查。
    fn authorize_url(&self, url: Option<&str>) -> Result<()> {
        let Some(url) = url else {
            return Ok(());
        };
        match self.guard.policy().browser_url_policy.evaluate(url) {
            url_policy::Verdict::Allowed => Ok(()),
            url_policy::Verdict::Denied => Err(Error::PolicyDenied {
                reason: format!("browser URL {url} is blocked by the URL policy"),
            }),
        }
    }

    /// 策略判定的统一入口。
    fn authorize(
        &mut self,
        process: &str,
        executable: Option<&std::path::Path>,
        aumid: Option<&str>,
        display_name: &str,
    ) -> Result<()> {
        if lunacua_native::win::classify::is_blocked_process(process) {
            return Err(Error::PolicyDenied {
                reason: "Computer Use is not allowed on this app by policy".into(),
            });
        }
        let target = Target {
            process,
            executable,
            aumid,
            is_browser: lunacua_native::win::classify::is_browser(process),
        };
        if let Some(approved) = self.approved_app.as_deref() {
            if !target.preferred_id().eq_ignore_ascii_case(approved) {
                return Err(Error::PolicyDenied { reason: "application identity changed during approval".into() });
            }
        }
        match self.guard.check(&target, display_name)? {
            Verdict::Allowed => self.guard.consume(&target),
            Verdict::NeedsApproval(_) if self.approved_app.is_some() => {}
            Verdict::NeedsApproval(request) => {
                // 返回待审批错误；批准后由调用方重新发起请求。
                return Err(Error::ApprovalRequired { request: *request });
            }
        }
        Ok(())
    }

    fn activate_window(&mut self, params: &Value) -> Result<Value> {
        let id = self.window_id(params)?;
        // 先恢复最小化窗口，再解析窗口身份。
        let hwnd = HWND(id.hwnd as *mut _);
        match window::resolve(id) {
            Ok(_) | Err(Error::WindowMinimized { .. }) => {}
            Err(err) => return Err(err),
        }
        self.authorize_window(hwnd)?;
        input::ensure_input_allowed(id.pid)?;
        Self::check_expected_foreground(params)?;
        self.registry.clear();
        action::ensure_input_frame()?;
        window::restore(hwnd)?;
        window::resolve(id)?;
        input::activate(hwnd)?;
        Ok(json!({ "ok": true }))
    }

    fn check_expected_foreground(params: &Value) -> Result<()> {
        action::ensure_input_frame()?;
        let Some(expected) = params.get("expectedForeground") else { return Ok(()) };
        let expected = if expected.is_null() { None } else {
            Some(decode_window_id(expected.as_str().ok_or_else(|| Error::InvalidParams {
                detail: "expectedForeground must be a window ID or null".into(),
            })?)?)
        };
        let hwnd = input::foreground_window();
        if WindowId::from_hwnd(hwnd) != expected { return Err(Error::ForegroundChanged); }
        if expected.is_some() { action::ensure_foreground(hwnd)?; }
        Ok(())
    }

    // ---------------------------------------------------------------- observe

    fn observe(&mut self, params: &Value) -> Result<Value> {
        let id = self.window_id(params)?;
        let info = window::resolve(id)?;
        let hwnd = HWND(info.id.hwnd as *mut _);
        self.authorize_window(hwnd)?;

        let include_text = params
            .get("includeTree")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let include_screenshot = params
            .get("includeScreenshot")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !include_text && !include_screenshot {
            return Err(Error::InvalidParams { detail: "request a screenshot, a tree, or both".into() });
        }
        let capture = include_screenshot.then(|| capture_options(params)).transpose()?;
        let started = std::time::Instant::now();
        let document = params.get("includeDocumentText").and_then(Value::as_bool).unwrap_or(false);
        let browser = lunacua_native::win::classify::is_browser(&info.process_name);
        let observed = if include_text || document || browser {
            Some(self.uia.observe_with(hwnd, lunacua_native::win::tree::DEFAULT_MAX_DEPTH,
                lunacua_native::win::tree::DEFAULT_CHILD_LIMIT, document,
                lunacua_native::win::uia::DEFAULT_OBSERVE_TIMEOUT_MS)?)
        } else {
            None
        };
        let url = observed.as_ref().filter(|_| browser)
            .and_then(|o| lunacua_native::win::url_policy::current_url(&o.root));
        self.authorize_url(url.as_deref())?;
        // 读取浏览器 URL 所需的树不授予模型元素点击能力。
        let root = observed.as_ref().filter(|_| include_text).map(|o| &o.root);
        let observation = self.registry.record_observation(info.id, info.bounds, root);
        let query = params.get("query").and_then(Value::as_str);

        // 树里的 id 用与 `elements` 表相同的 `obs-<n>-<node>` 形式：
        // 模型从树上读到 id 就能直接作为 `elementId` 用。
        let mut tree_text = root.map(|r| format_tree(r, &format!("{observation}-"))).unwrap_or_default();
        let mut truncated = false;
        if let Some(needle) = query {
            tree_text = filter_tree(&tree_text, needle);
        }
        if tree_text.len() > TREE_BUDGET {
            let mut end = TREE_BUDGET;
            while !tree_text.is_char_boundary(end) {
                end -= 1;
            }
            tree_text.truncate(end);
            truncated = true;
        }

        let nodes = root.map(lunacua_native::win::tree::flatten).unwrap_or_default();
        // Keyboard input is granted only for a focused element present in this window's requested tree.
        let mut keyboard = Value::Null;
        if include_text && input::foreground_window() == hwnd {
            if let Some(focus) = self.uia.keyboard_focus(hwnd)? {
                if let Some(node) = nodes.iter().find(|n| !n.role.is_empty() && n.runtime_id == focus.runtime_id) {
                    keyboard = json!({ "element": encode_element_id(observation, node.id),
                        "canType": focus.edit.as_ref().is_some_and(|s| s.writable) });
                    self.registry.record_keyboard(observation, focus);
                }
            }
        }
        let elements: serde_json::Map<String, Value> = nodes.into_iter()
            .filter(|n| !n.role.is_empty())
            .map(|n| {
                let key = encode_element_id(observation, n.id);
                let meta = json!({
                    "role": n.role,
                    "name": n.name,
                    "value": n.value,
                    "states": n.states.describe(),
                    "actions": n.secondary_actions,
                    "bounds": n.bounds.map(rect_json),
                });
                (key, meta)
            })
            .collect();

        let observed = observed.as_ref();
        self.registry.record_url(observation, url.clone());

        let mut payload = json!({
            "observationId": encode_observation(observation),
            "epoch": self.epoch(),
            "window": {
                "windowId": encode_window_id(info.id),
                "app": info.process_name,
                "title": info.title,
                "bounds": rect_json(info.bounds),
            },
            "tree": tree_text,
            "elements": elements,
            "keyboard": keyboard,
            "truncated": truncated,
            "focusedElement": observed.and_then(|o| o.focused.as_ref()).map(|(role, name)| json!({ "role": role, "name": name })),
            "selectedText": observed.and_then(|o| o.selected_text.as_ref()),
            "selectedElements": observed.into_iter().flat_map(|o| &o.selected_elements)
                .map(|(role, name)| json!({ "role": role, "name": name }))
                .collect::<Vec<_>>(),
            "documentText": observed.and_then(|o| o.document_text.as_ref()),
            "url": url,
        });

        if let Some(options) = capture {
            // 采集前后都核对前台窗口与几何。
            action::ensure_foreground(hwnd)?;
            let captured = self.capturer.capture_rect(
                hwnd, info.bounds, options.max_width.unwrap_or(DEFAULT_CAPTURE_WIDTH), options.cursor_style,
            );
            action::ensure_foreground(hwnd)?;
            if window::resolve(info.id)?.bounds != info.bounds {
                self.registry.invalidate(observation, "window geometry changed during capture");
                return Err(Error::WindowBoundsChanged);
            }
            match captured {
                Ok(shot) => {
                    let screenshot_id = format!("shot-{}", observation.0);
                    let mut image = screenshot_json(&screenshot_id, &shot);
                    image["zIndex"] = json!(0);
                    payload["screenshots"] = Value::Array(vec![image]);
                    self.registry.record_screenshot(observation, RecordedScreenshot {
                        id: screenshot_id, source: info.bounds, width: shot.width, height: shot.height,
                    });
                }
                Err(Error::WindowBoundsChanged) => return Err(Error::WindowBoundsChanged),
                Err(e) if !include_text => return Err(e),
                Err(e) => {
                    payload["degraded"] = json!(format!("screenshot_unavailable: {}", e.message()));
                }
            }
        }
        payload["elapsedMs"] = json!(started.elapsed().as_millis() as u64);
        Ok(payload)
    }

    fn wait_for_stable(&mut self, params: &Value) -> Result<Value> {
        let id = self.window_id(params)?;
        let info = window::resolve(id)?;
        let timeout = params.get("timeoutMs").and_then(Value::as_u64).unwrap_or(5000);
        let samples = params
            .get("stableSamples")
            .and_then(Value::as_u64)
            .unwrap_or(2) as u32;
        let stability = settle::wait_until_stable(
            &mut self.uia,
            HWND(info.id.hwnd as *mut _),
            timeout,
            samples,
        )?;
        Ok(json!({
            "stable": stability.stable,
            "elapsedMs": stability.elapsed_ms,
            "samples": stability.samples,
        }))
    }

    // ---------------------------------------------------------------- actions

    fn click(&mut self, params: &Value) -> Result<Value> {
        let location = ClickTarget::parse(params)
            .map_err(|detail| Error::InvalidParams { detail: detail.into() })?;
        let button = parse_button(params)?;
        let count = click_count(params)?;

        let executable = params.get("expectApp").map(|value| {
            let app = value.as_str().ok_or_else(|| Error::InvalidParams { detail: "expectApp must be an app name".into() })?;
            window::ForegroundHandoff::resolve_app(app)
        }).transpose()?;
        let target = self.prepare_target(params)?;
        let handoff = executable.as_deref()
            .map(|path| window::ForegroundHandoff::begin(target.hwnd, path)).transpose()?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = match location {
            ClickTarget::Element(element) => {
                let entry = self.resolve_element(&target, element)?;
                action::click_element(
                    &mut self.uia, &target, &entry, button, count, &mut observer,
                )?
            }
            ClickTarget::Pixel { image: id, x, y } => {
                let shot = self.registry.screenshot(target.observation, id)?;
                action::click_point(&target, shot.screen_point(x, y)?, button, count, &mut observer)?
            }
        };
        // 输入派发后使本次观察失效，同时拒绝断连后迟到的旧请求。
        self.registry.invalidate(target.observation, "the click consumed this observation; observe again");
        self.absorb(observer);
        Ok(match handoff { Some(watch) => handoff_receipt(&receipt, watch), None => receipt_json(&receipt) })
    }

    fn view_type(&mut self, params: &Value) -> Result<Value> {
        let text = params.get("text").and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams { detail: "text is required".into() })?;
        self.view_keyboard(params, action::ViewKeyboard::Text(text))
    }

    fn view_press(&mut self, params: &Value) -> Result<Value> {
        let key = params.get("key").and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams { detail: "key is required".into() })?;
        self.view_keyboard(params, action::ViewKeyboard::Press(key))
    }

    fn view_keyboard(&mut self, params: &Value, op: action::ViewKeyboard<'_>) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let focus = self.registry.validate(target.window, target.observation)?.keyboard.clone()
            .ok_or(Error::Unsupported { feature: "observe the focused keyboard target with tree:true" })?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let result = action::view_keyboard(&target, &mut self.uia, focus, op, &mut observer);
        if !observer.frames.is_empty() {
            self.registry.invalidate(target.observation, "keyboard input consumed this observation");
            self.absorb(observer);
        }
        result.map(|receipt| receipt_json(&receipt))
    }

    fn type_text(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "text is required".into(),
            })?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        // 指定了元素就先点它——文本要进正确的输入框，而 `SendInput` 只进焦点。
        if let Some(element) = params.get("elementId").and_then(Value::as_str) {
            let entry = self.resolve_element(&target, element)?;
            let click = action::click_element(
                &mut self.uia,
                &target,
                &entry,
                input::MouseButton::Left,
                1,
                &mut observer,
            )?;
            if click.dispatched != Dispatched::Sent {
                self.absorb(observer);
                return Ok(receipt_json(&click));
            }
        }
        let receipt = action::type_text(&target, text, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn press_key(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "key is required".into(),
            })?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::press_key(&target, key, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn view_scroll(&mut self, params: &Value) -> Result<Value> {
        let wheel = wheel_units(params)?;
        let pixel = parse_point(params)?;
        let target = self.prepare_target(params)?;
        let point = self.view_screenshot(&target, params)?.screen_point(pixel.0, pixel.1)?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::scroll_point(&target, point, wheel, &mut observer)?;
        self.registry.invalidate(target.observation, "input consumed this observation; observe again");
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn view_drag(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let path = drag_pixels(self.view_screenshot(&target, params)?, params)?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let (receipt, focus_changed) = action::drag_path(&target, &path, &mut observer)?;
        self.registry.invalidate(target.observation, "input consumed this observation; observe again");
        self.absorb(observer);
        let mut value = receipt_json(&receipt);
        if focus_changed { value["foregroundChanged"] = json!(true); }
        Ok(value)
    }

    fn view_screenshot(&self, target: &action::Target, params: &Value) -> Result<&RecordedScreenshot> {
        let id = params.get("screenshotId").and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams { detail: "screenshotId is required".into() })?;
        self.registry.screenshot(target.observation, id)
    }

    fn scroll(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        if let Some(id) = params.get("screenshotId").and_then(Value::as_str) {
            self.registry.screenshot(target.observation, id)?;
        }
        let element = match params.get("elementId").and_then(Value::as_str) {
            Some(id) => Some(self.resolve_element(&target, id)?),
            None => None,
        };

        // scrollX/scrollY 表示百分比；只有 direction 时按页滚动。
        if params.get("scrollX").is_some() || params.get("scrollY").is_some() {
            let x = params.get("scrollX").and_then(Value::as_f64).unwrap_or(0.0);
            let y = params.get("scrollY").and_then(Value::as_f64).unwrap_or(0.0);
            let mut observer = DispatchCollector::new(target.observation, target.window);
            let receipt = action::scroll_delta(
                &mut self.uia,
                &target,
                element.as_ref(),
                x,
                y,
                &mut observer,
            )?;
            self.absorb(observer);
            return Ok(receipt_json(&receipt));
        }

        let direction = match params.get("direction").and_then(Value::as_str) {
            Some("up") => ScrollDirection::Up,
            Some("down") => ScrollDirection::Down,
            Some("left") => ScrollDirection::Left,
            Some("right") => ScrollDirection::Right,
            other => {
                return Err(Error::InvalidParams {
                    detail: format!("unknown scroll direction: {other:?}"),
                })
            }
        };
        let amount = params.get("amount").and_then(Value::as_u64).unwrap_or(3) as u32;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::scroll(
            &mut self.uia,
            &target,
            element.as_ref(),
            direction,
            amount,
            &mut observer,
        )?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn set_value(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let element_id = params
            .get("elementId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "elementId is required for set_value".into(),
            })?;
        let value = params
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "value is required".into(),
            })?;
        let entry = self.resolve_element(&target, element_id)?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::set_value(&mut self.uia, &target, &entry, value, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn drag(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        if let Some(id) = params.get("screenshotId").and_then(Value::as_str) {
            self.registry.screenshot(target.observation, id)?;
        }
        let from = params
            .get("from")
            .and_then(parse_xy)
            .ok_or_else(|| Error::InvalidParams {
                detail: "from {x, y} is required".into(),
            })?;
        let to = params.get("to").and_then(parse_xy).ok_or_else(|| {
            Error::InvalidParams {
                detail: "to {x, y} is required".into(),
            }
        })?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::drag(&target, from, to, parse_button(params)?, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn secondary_action(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let element_id = params
            .get("elementId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "elementId is required for perform_secondary_action".into(),
            })?;
        let verb = params
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "action is required".into(),
            })?;
        let entry = self.resolve_element(&target, element_id)?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt =
            action::secondary_action(&mut self.uia, &target, &entry, verb, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    fn paste(&mut self, params: &Value) -> Result<Value> {
        let target = self.prepare_target(params)?;
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "text is required".into(),
            })?;
        let mut observer = DispatchCollector::new(target.observation, target.window);
        let receipt = action::paste(&target, text, &mut observer)?;
        self.absorb(observer);
        Ok(receipt_json(&receipt))
    }

    // ---------------------------------------------------------------- audio

    /// 开始录制系统音频（WASAPI loopback）。已有一路录音时先停掉它。
    fn start_audio_recording(&mut self, params: &Value) -> Result<Value> {
        require_audio_enabled()?;
        let max_duration = params.get("maxDurationMs").and_then(Value::as_u64);
        self.recorder = None;
        let recorder = audio::Recorder::start(max_duration)?;
        let cap = recorder.max_duration_ms();
        self.recorder = Some(recorder);
        Ok(json!({ "recording": true, "maxDurationMs": cap }))
    }

    /// 停止录制并返回 WAV。
    fn stop_audio_recording(&mut self) -> Result<Value> {
        require_audio_enabled()?;
        let Some(recorder) = self.recorder.take() else {
            return Err(Error::InvalidParams {
                detail: "no audio recording is in progress".into(),
            });
        };
        let elapsed_ms = recorder.elapsed().as_millis() as u64;
        let wav = recorder.stop();
        // WAV 只有 44 字节头部时，录制期间未收到音频帧。
        let sample_bytes = wav.len().saturating_sub(44);
        Ok(media_payload(json!({
            "mediaType": "audio/wav",
            "elapsedMs": elapsed_ms,
            "silent": sample_bytes == 0,
            "filepath": Value::Null,
        }), &wav))
    }

    // ---------------------------------------------------------------- desktop input

    fn desktop_target(&mut self, params: &Value) -> Result<(i32, i32)> {
        let (x, y) = desktop_point(&self.shots, params)?;
        // 平铺坐标绑定最新主图，旧协议的物理 point 可引用历史截图。
        if params.get("point").is_none() {
            let frame = self.desktop_context.as_ref().and_then(|c| c.frame.as_ref())
                .ok_or(Error::ObservationInvalidated { reason: "missing desktop frame" })?;
            self.capturer.check_target(frame, x, y)?;
        }
        Ok((x, y))
    }

    fn desktop_click(&mut self, params: &Value) -> Result<Value> {
        let (x, y) = self.desktop_target(params)?;
        let button = parse_button(params)?;
        let count = click_count(params)?;
        let dispatched = desktop::click(x, y, button, count)?;
        self.move_overlay_cursor(x, y, false);
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "point": { "x": x, "y": y },
        }))
    }

    fn desktop_move(&mut self, params: &Value) -> Result<Value> {
        let (x, y) = desktop_point(&self.shots, params)?;
        let dispatched = desktop::move_pointer(x, y)?;
        self.move_overlay_cursor(x, y, false);
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "point": { "x": x, "y": y },
        }))
    }

    fn desktop_scroll(&mut self, params: &Value) -> Result<Value> {
        let (x, y) = desktop_point(&self.shots, params)?;
        // deltaX/deltaY 使用滚轮单位（120 为一格），同时接受旧名称 scrollX/scrollY。
        let (horizontal, vertical) = desktop_wheel_units(params)?;
        let dispatched = desktop::scroll(x, y, vertical, horizontal)?;
        self.move_overlay_cursor(x, y, false);
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "point": { "x": x, "y": y },
        }))
    }

    fn desktop_drag(&mut self, params: &Value) -> Result<Value> {
        let path = params
            .get("path")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::InvalidParams {
                detail: "path is required".into(),
            })?;
        let points: Vec<(i32, i32)> = path
            .iter()
            .map(|value| {
                parse_xy(value).ok_or_else(|| Error::InvalidParams {
                    detail: "each path entry must be {x, y}".into(),
                })
            })
            .collect::<Result<_>>()?;
        let button = parse_button(params)?;
        let shot = params.get("screenshotId").and_then(Value::as_str);
        let dispatched = desktop::drag(&self.shots, shot, &points, button)?;
        if let Some(&(x, y)) = points.last() {
            self.move_overlay_cursor(x, y, false);
        }
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "points": path,
        }))
    }

    /// 在 `{x, y}` 处按下鼠标键并保持。与 `desktop_mouse_up` 配对。
    fn desktop_mouse_down(&mut self, params: &Value) -> Result<Value> {
        let (x, y) = self.desktop_target(params)?;
        let button = parse_button(params)?;
        let dispatched = desktop::mouse_down(x, y, button)?;
        self.move_overlay_cursor(x, y, true);
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "held": button.as_str(),
        }))
    }

    /// 抬起鼠标键。不带坐标：抬起作用于当前光标位置。
    fn desktop_mouse_up(&mut self, params: &Value) -> Result<Value> {
        let button = parse_button(params)?;
        let dispatched = desktop::mouse_up(button)?;
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "released": button.as_str(),
        }))
    }

    /// 桌面级文本输入。与窗口级 `type_text` 的区别只在于没有目标窗口。
    fn desktop_type_text(&mut self, params: &Value) -> Result<Value> {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "text is required".into(),
            })?;
        let dispatched = desktop::type_text(text)?;
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "chars": text.chars().count(),
        }))
    }

    fn desktop_press_key(&mut self, params: &Value) -> Result<Value> {
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "key is required".into(),
            })?;
        let dispatched = desktop::press_key(key)?;
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "send_input",
            "key": key,
        }))
    }

    /// 经剪贴板粘贴。中文与 emoji 的长文本只能走这条通道。
    fn desktop_paste(&mut self, params: &Value) -> Result<Value> {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "text is required".into(),
            })?;
        let dispatched = desktop::paste(text)?;
        Ok(json!({
            "dispatched": dispatched.as_str(),
            "route": "clipboard",
            "chars": text.chars().count(),
        }))
    }

    /// 读线程已使在途输入失效；在回复前释放仍然按下的键。
    fn desktop_cancel(&mut self, _params: &Value) -> Result<Value> {
        input::release_buttons()?;
        Ok(json!({ "ok": true }))
    }

    fn clear_capture(&mut self) {
        self.shots.clear();
        self.desktop_context = None;
        self.capturer.invalidate();
    }

    /// Closing the desktop client leaves the window client in the same leased turn.
    fn desktop_close(&mut self) -> Result<Value> {
        input::release_buttons()?;
        self.clear_capture();
        Ok(json!({ "ok": true, "stopped": false }))
    }

    // ---------------------------------------------------------------- cursor

    /// 抑制系统光标。用于「模型操作时屏幕上只留模型自己的指针」。
    ///
    /// 幂等：已抑制时直接返回。子进程在 helper 崩溃时会自行复原，
    /// 调用方不需要在异常路径上补救。
    fn suppress_system_cursor(&mut self) -> Result<Value> {
        if self.cursor.as_ref().is_some_and(|c| c.is_suppressed()) {
            return Ok(json!({ "suppressed": true }));
        }
        // 首次调用才启动子进程：不用鼠标的场景不应该多一个常驻进程。
        let manager = match self.cursor.take() {
            Some(manager) => manager,
            None => CursorManager::spawn()?,
        };
        let result = manager.suppress();
        self.cursor = Some(manager);
        result?;
        Ok(json!({
            "suppressed": true,
            "childPid": self.cursor.as_ref().map(|c| c.child_pid()),
        }))
    }

    fn restore_system_cursor(&mut self) -> Result<Value> {
        match self.cursor.as_ref() {
            Some(manager) if manager.is_suppressed() => manager.restore()?,
            _ => {}
        }
        Ok(json!({ "suppressed": false }))
    }

    // ---------------------------------------------------------------- overlay

    fn guide_start(&mut self, _: &Value) -> Result<Value> {
        if !guide::active() {
            if crate::monitor::taken() { return self.interrupted("not_sent"); }
            self.release_turn_state()?;
            guide::set_active(true);
            self.observed_revision = None;
            if crate::monitor::taken() { return self.interrupted("not_sent"); }
        }
        Ok(json!({ "mode": "guide" }))
    }

    fn marks(&mut self, params: &Value) -> Result<Vec<Mark>> {
        let annotations = Vec::<guide::Annotation>::deserialize(&params["annotations"])
            .map_err(|e| Error::InvalidParams { detail: format!("invalid annotations: {e}") })?;
        if !(1..=12).contains(&annotations.len()) {
            return Err(Error::InvalidParams { detail: "expected 1 to 12 annotations".into() });
        }
        let shot = if params.get("observationId").is_some() {
            let target = self.prepare_target(params)?;
            action::ensure_foreground(target.hwnd)?;
            self.view_screenshot(&target, params)?
        } else {
            let shot = self.shots.require(None)?;
            if let Some(context) = &self.desktop_context { context.validate(false)?; }
            shot
        };
        annotations.into_iter().map(|a| a.resolve(shot)).collect()
    }

    fn present(&mut self, marks: Vec<Mark>) -> Result<()> {
        if self.overlay.is_none() { self.open_overlay(false)?; }
        let overlay = self.overlay.as_mut().unwrap();
        if let Err(detail) = overlay.annotate(marks) {
            self.overlay = None;
            return Err(Error::Internal { detail });
        }
        Ok(())
    }

    fn annotate(&mut self, params: &Value) -> Result<Value> {
        let marks = self.marks(params)?;
        self.present(marks)?;
        Ok(json!({ "presented": true }))
    }

    fn clear_annotations(&mut self) -> Result<Value> {
        if self.overlay.is_some() { self.present(Vec::new())?; }
        Ok(json!({ "cleared": true }))
    }

    fn guide_step(&mut self, params: &Value) -> Result<Value> {
        if !guide::active() {
            return Err(Error::InvalidParams { detail: "enter guide mode before waiting for user input".into() });
        }
        let kind = guide::WaitFor::deserialize(&params["waitFor"])
            .map_err(|e| Error::InvalidParams { detail: format!("invalid waitFor: {e}") })?;
        let timeout = params["timeoutMs"].as_u64().unwrap_or(120_000).min(120_000);
        let mut marks = self.marks(params)?;
        if kind == guide::WaitFor::Confirm { marks[0].label.push_str("  ·  F8 确认"); }
        let target = marks[0].clone();
        self.present(marks)?;
        let result = guide::wait(kind, target, std::time::Duration::from_millis(timeout));
        self.clear_annotations()?;
        self.observed_revision = None;
        Ok(json!({ "status": if result? { "observed" } else { "timeout" } }))
    }

    fn start_overlay(&mut self, _params: &Value) -> Result<Value> {
        self.open_overlay(true)
    }

    fn open_overlay(&mut self, follow_input: bool) -> Result<Value> {
        self.overlay = None;
        let mut overlay = Overlay::spawn(None).map_err(|e| Error::Internal { detail: e })?;
        let (origin_x, origin_y, width, height) = virtual_desktop()?;
        overlay
            .resize(origin_x, origin_y, width, height)
            .map_err(|e| Error::Internal { detail: e })?;
        overlay.follow_input = follow_input;
        if follow_input {
            overlay.pill(Some("Luna is using your computer · Esc to cancel"))
                .map_err(|detail| Error::Internal { detail })?;
        }
        let pid = overlay.pid();
        self.overlay = Some(overlay);
        Ok(json!({
            "overlay": true,
            "pid": pid,
            "bounds": { "x": origin_x, "y": origin_y, "width": width, "height": height },
        }))
    }

    fn stop_overlay(&mut self) -> Result<Value> {
        self.overlay = None;
        Ok(json!({ "overlay": false }))
    }

    /// 移动自绘光标。`pulse: true` 时画一次点击波纹。
    fn overlay_cursor(&mut self, params: &Value) -> Result<Value> {
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(json!({ "overlay": false }));
        };
        let x = params.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
        let y = params.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
        let pressed = params.get("pressed").and_then(Value::as_bool).unwrap_or(false);
        let pulse = match params.get("pulse").and_then(Value::as_bool) {
            Some(true) => Some(Pulse {
                remaining_ms: PULSE_MS,
                total_ms: PULSE_MS,
            }),
            _ => None,
        };
        overlay
            .cursor(x, y, pressed, pulse)
            .map_err(|e| Error::Internal { detail: e })?;
        Ok(json!({ "overlay": true, "x": x, "y": y }))
    }

    fn overlay_pill(&mut self, params: &Value) -> Result<Value> {
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(json!({ "overlay": false }));
        };
        let text = params.get("text").and_then(Value::as_str);
        overlay
            .pill(text)
            .map_err(|e| Error::Internal { detail: e })?;
        Ok(json!({ "overlay": true, "visible": text.is_some() }))
    }

    /// 覆盖层内部用：把光标移到派发点。失败不影响动作本身。
    fn move_overlay_cursor(&mut self, x: i32, y: i32, pressed: bool) {
        if let Some(overlay) = self.overlay.as_mut().filter(|o| o.follow_input) {
            let _ = overlay.cursor(x, y, pressed, None);
        }
    }

    // ---------------------------------------------------------------- desktop

    fn capture_desktop(&mut self, params: &Value) -> Result<Value> {
        use lunacua_native::win::capture;
        let options = capture_options(params)?;
        let wait = match params.get("waitForChange") {
            None => 0,
            Some(value) => value.as_u64().filter(|&n| n <= 120_000)
                .ok_or_else(|| Error::InvalidParams { detail: "waitForChange must be 0..120000 ms".into() })?,
        };
        let mut context = DesktopContext::current()?;
        let previous = self.desktop_context.as_ref().filter(|old| old.displays == context.displays);
        context.display = match params.get("display") {
            Some(value) if value == "all" => None,
            Some(value) => Some(value.as_u64().filter(|&n| n > 0 && n <= context.displays.len() as u64)
                .ok_or_else(|| Error::InvalidParams { detail: "expected a display number or all".into() })? as usize),
            None => match previous {
                Some(old) => old.display,
                None => Some(capture::pointer_display(&context.displays)?),
            },
        };
        let overview = options.overview.unwrap_or(previous.is_none());
        let switching = self.desktop_context.is_some() && previous.is_none_or(|old| old.display != context.display);
        let drag_released = switching && input::dragging();
        if switching {
            input::release_buttons()?;
            self.overlay = None;
            self.shots.clear();
            self.desktop_context = None;
        } else if let Some(frame) = previous.and_then(|c| c.frame.as_ref()).filter(|_| wait > 0) {
            self.capturer.wait_for_change(frame, std::time::Duration::from_millis(wait))?;
            action::ensure_input_frame()?;
            // 启动应用时前台会切换。只校验最终截图期间的焦点。
            context.foreground = WindowId::from_hwnd(input::foreground_window());
        }
        let width = options.max_width.unwrap_or(0);
        let (shot, sheet) = match context.display {
            Some(index) => self.capturer.capture_display(index, overview, width, options.cursor_style)?,
            None => (self.capturer.capture_desktop(width, options.cursor_style)?, None),
        };
        // The JSON-RPC envelope and geometry need less than 1 KiB. Report an
        // oversized image as an RPC error rather than breaking the transport.
        if 4 * (shot.jpeg.len().div_ceil(3) + sheet.as_ref().map_or(0, |s| s.len().div_ceil(3))) > crate::framing::MAX_WRITE_FRAME - 1024 {
            return Err(Error::Unsupported { feature: "desktop screenshot exceeds transport size; request maxWidth" });
        }
        context.validate(false)?;
        let display = context.display.map_or(json!("all"), |number| json!(number));
        let count = context.displays.len();
        let id = self.shots.record(Rect {
            x: shot.origin_x,
            y: shot.origin_y,
            width: shot.source_width as i32,
            height: shot.source_height as i32,
        }, shot.width, shot.height);
        let mut result = screenshot_json(&id, &shot);
        context.frame = shot.desktop;
        self.desktop_context = Some(context);
        if drag_released { result["dragReleased"] = json!(true); }
        if count > 1 {
            result["display"] = display;
            result["displayCount"] = json!(count);
        }
        if let Some(sheet) = sheet {
            result["overview"] = media_payload(json!({ "mediaType": "image/jpeg" }), &sheet);
        }
        Ok(result)
    }

    // ---------------------------------------------------------------- helpers

    fn window_id(&self, params: &Value) -> Result<WindowId> {
        let raw = params
            .get("windowId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "windowId is required".into(),
            })?;
        decode_window_id(raw)
    }

    fn prepare_target(&mut self, params: &Value) -> Result<action::Target> {
        let observation_raw = params
            .get("observationId")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::InvalidParams {
                detail: "observationId is required; call observe before acting".into(),
            })?;
        let observation = decode_observation(observation_raw)?;
        let Some(observation_record) = self.registry.latest_for_observation(observation) else {
            // 区分两种失效：被新一次观察取代（正常流程，重新观察即可），
            // 与 helper 重启或从未存在（世代已变）。
            return Err(Error::ObservationInvalidated {
                reason: if self.registry.was_recorded(observation) {
                    "a newer observation superseded this one"
                } else {
                    "the observation belongs to a previous helper process or never existed"
                },
            });
        };
        let window = observation_record.window;
        if params.get("windowId").is_some() && self.window_id(params)? != window {
            return Err(Error::ObservationInvalidated { reason: "the observation belongs to another window" });
        }
        // 无效观察和被 URL 规则拒绝的目标不应消耗一次性应用审批。
        let target = action::prepare(&self.registry, window, observation)?;
        self.authorize_url(observation_record.url.as_deref())?;
        self.authorize_window(target.hwnd)?;
        Ok(target)
    }

    fn resolve_element(
        &self,
        target: &action::Target,
        raw: &str,
    ) -> Result<lunacua_native::win::registry::ElementEntry> {
        let (observation, node) = decode_element_id(raw)?;
        if observation != target.observation {
            return Err(Error::ElementStale {
                element: node,
                reason: "the element belongs to a different observation than the request",
            });
        }
        self.registry.element(observation, node).cloned()
    }
}

/// 虚拟桌面的屏幕原点与尺寸（多显示器时包含所有显示器的外接矩形）。
fn virtual_desktop() -> Result<(i32, i32, u32, u32)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    // SAFETY: 只读系统度量。
    let (x, y, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    if width <= 0 || height <= 0 {
        return Err(Error::Internal {
            detail: "virtual desktop metrics are unavailable".into(),
        });
    }
    Ok((x, y, width as u32, height as u32))
}

fn require_audio_enabled() -> Result<()> {
    match std::env::var("LUNA_ENABLE_AUDIO").as_deref() {
        Ok("1") => Ok(()),
        _ => Err(Error::Unsupported {
            feature: "computer audio recording (set LUNA_ENABLE_AUDIO=1 to enable it)",
        }),
    }
}

/// 把元素 id 编成 `obs-<n>-<node>`。
fn encode_element_id(observation: ObservationId, node: u64) -> String {
    format!("obs-{}-{}", observation.0, node)
}

fn decode_element_id(raw: &str) -> Result<(ObservationId, u64)> {
    let rest = raw.strip_prefix("obs-").ok_or(Error::InvalidParams {
        detail: format!("element id {raw} is not of the form obs-<n>-<node>"),
    })?;
    let (obs, node) = rest.split_once('-').ok_or(Error::InvalidParams {
        detail: format!("element id {raw} is not of the form obs-<n>-<node>"),
    })?;
    let obs = obs.parse::<u128>().map_err(|_| Error::InvalidParams {
        detail: format!("element id {raw} has a non-numeric observation"),
    })?;
    let node = node.parse::<u64>().map_err(|_| Error::InvalidParams {
        detail: format!("element id {raw} has a non-numeric node"),
    })?;
    Ok((ObservationId(obs), node))
}

pub fn encode_observation(id: ObservationId) -> String {
    format!("obs-{}", id.0)
}

fn decode_observation(raw: &str) -> Result<ObservationId> {
    raw.strip_prefix("obs-")
        .and_then(|s| s.parse::<u128>().ok())
        .map(ObservationId)
        .ok_or(Error::InvalidParams {
            detail: format!("observation id {raw} is not of the form obs-<n>"),
        })
}

/// 窗口 id 形如 `win32:0x00041A0C@1234`：句柄 + 进程 id，用于识别句柄复用。
pub fn encode_window_id(id: WindowId) -> String {
    format!("win32:{:#010x}@{}", id.hwnd, id.pid)
}

fn decode_window_id(raw: &str) -> Result<WindowId> {
    let rest = raw.strip_prefix("win32:").ok_or(Error::InvalidParams {
        detail: format!("window id {raw} does not start with win32:"),
    })?;
    let (handle, pid) = rest.split_once('@').ok_or(Error::InvalidParams {
        detail: format!("window id {raw} is missing the process id"),
    })?;
    let hwnd = isize::from_str_radix(handle.trim_start_matches("0x"), 16).map_err(|_| {
        Error::InvalidParams {
            detail: format!("window id {raw} has a non-hex handle"),
        }
    })?;
    let pid = pid.parse::<u32>().map_err(|_| Error::InvalidParams {
        detail: format!("window id {raw} has a non-numeric process id"),
    })?;
    Ok(WindowId { hwnd, pid })
}

fn rect_json(r: Rect) -> Value {
    json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height })
}

fn receipt_json(receipt: &action::Receipt) -> Value {
    let mut out = json!({
        "dispatched": receipt.dispatched.as_str(),
        "route": receipt.route.as_str(),
        "elapsedMs": receipt.elapsed_ms,
    });
    if let Some(warning) = &receipt.warning {
        out["warning"] = json!(warning);
    }
    out
}

fn handoff_receipt(receipt: &action::Receipt, watch: window::ForegroundHandoff) -> Value {
    let mut result = receipt_json(receipt);
    match if receipt.dispatched == Dispatched::Sent { watch.finish() } else { Err("click dispatch was incomplete") } {
        Ok(window::LaunchWindow::Foreground(window)) => result["handoffWindowId"] = json!(encode_window_id(window)),
        Ok(window::LaunchWindow::Available(window)) => {
            result["availableWindowId"] = json!(encode_window_id(window));
            result["warning"] = json!("target window exists in the background; enumerate and activate it explicitly, do not repeat the click");
        }
        Err(reason) => {
            result["foregroundChanged"] = json!(true);
            let warning = receipt.warning.as_deref().map(|s| format!("{s}; ")).unwrap_or_default();
            result["warning"] = json!(format!("{warning}{reason}; stop input and read back, do not repeat the click"));
        }
    }
    result
}

fn click_count(params: &Value) -> Result<u32> {
    match params.get("clickCount") {
        None => Ok(1),
        Some(value) => match value.as_u64() {
            Some(n @ 1..=3) => Ok(n as u32),
            _ => Err(Error::InvalidParams { detail: "clickCount must be 1, 2 or 3".into() }),
        },
    }
}

fn parse_button(params: &Value) -> Result<input::MouseButton> {
    let Some(value) = params.get("button") else { return Ok(input::MouseButton::Left); };
    match value.as_str() {
        Some("left" | "l") => Ok(input::MouseButton::Left),
        Some("right" | "r") => Ok(input::MouseButton::Right),
        Some("middle" | "m") => Ok(input::MouseButton::Middle),
        _ => Err(Error::InvalidParams {
            detail: format!("unsupported mouse_button: {value}"),
        }),
    }
}

fn desktop_wheel_units(params: &Value) -> Result<(i32, i32)> {
    let axis = |key: &str, alias: &str, sign: i32| match params.get(key).or_else(|| params.get(alias)) {
        None => Ok(0),
        Some(v) => v.as_i64().and_then(|n| i32::try_from(n).ok()).and_then(|n| n.checked_mul(sign))
            .ok_or_else(|| Error::InvalidParams { detail: format!("{key} must fit in a native wheel delta") }),
    };
    // Screen coordinates increase downwards; positive Win32 wheel units scroll up.
    Ok((axis("deltaX", "scrollX", 1)?, axis("deltaY", "scrollY", -1)?))
}

fn parse_xy(value: &Value) -> Option<(i32, i32)> {
    Some((
        i32::try_from(value.get("x")?.as_i64()?).ok()?,
        i32::try_from(value.get("y")?.as_i64()?).ok()?,
    ))
}

fn wheel_units(params: &Value) -> Result<(i32, i32)> {
    let axis = |key, factor| match params.get(key) {
        None => Ok(0),
        Some(v) => v.as_i64().and_then(|n| i32::try_from(n).ok()).and_then(|n| n.checked_mul(factor))
            .ok_or_else(|| Error::InvalidParams { detail: format!("{key} must be an integer wheel notch count in range") }),
    };
    let wheel = (axis("deltaX", 120)?, axis("deltaY", -120)?);
    if wheel == (0, 0) { return Err(Error::InvalidParams { detail: "at least one wheel delta must be nonzero".into() }); }
    Ok(wheel)
}

fn drag_pixels(shot: &RecordedScreenshot, params: &Value) -> Result<Vec<(i32, i32)>> {
    let path = params.get("path").and_then(Value::as_array)
        .filter(|path| (2..=256).contains(&path.len()))
        .ok_or_else(|| Error::InvalidParams { detail: "drag path requires 2 to 256 screenshot points".into() })?;
    path.iter().map(|p| {
        let (x, y) = parse_xy(p).ok_or_else(|| Error::InvalidParams { detail: "expected integer image point {x, y}".into() })?;
        shot.screen_point(x, y)
    }).collect()
}

/// 平铺坐标相对于最新截图；嵌套 point 使用物理屏幕坐标。
fn desktop_point(shots: &Shots, params: &Value) -> Result<(i32, i32)> {
    if params.get("point").is_some() {
        if params.get("x").is_some() || params.get("y").is_some() {
            return Err(Error::InvalidParams { detail: "use either screenshot x/y or physical point".into() });
        }
        let (x, y) = parse_point(params)?;
        let id = params.get("screenshotId").map(|v| v.as_str().ok_or_else(|| Error::InvalidParams {
            detail: "screenshotId must be a string".into(),
        })).transpose()?;
        return shots.require(id)?.physical_point(x, y);
    }
    if params.get("screenshotId").is_some() {
        return Err(Error::InvalidParams { detail: "screenshot x/y refer to the latest desktop screenshot; omit screenshotId".into() });
    }
    let (x, y) = parse_xy(params).ok_or_else(|| Error::InvalidParams { detail: "expected integer screenshot x and y".into() })?;
    shots.require(None)?.screen_point(x, y)
}

fn parse_point(params: &Value) -> Result<(i32, i32)> {
    params
        .get("point")
        .and_then(parse_xy)
        .ok_or_else(|| Error::InvalidParams {
            detail: "either elementId or point {x, y} is required".into(),
        })
}

/// 按关键词过滤树。
///
/// 保留匹配行及其祖先链（用缩进深度判断父子关系），不匹配的兄弟子树整段丢弃。
fn filter_tree(tree: &str, needle: &str) -> String {
    let needle = needle.to_lowercase();
    let lines: Vec<&str> = tree.lines().collect();
    let mut keep = vec![false; lines.len()];
    let mut keep_below: Option<usize> = None;

    for (i, line) in lines.iter().enumerate() {
        let depth = line.chars().take_while(|c| *c == '\t').count();
        // 上一行匹配后，它下面的整棵子树都保留。
        if let Some(kept_depth) = keep_below {
            if depth > kept_depth {
                keep[i] = true;
                continue;
            }
            keep_below = None;
        }
        if line.to_lowercase().contains(&needle) {
            keep[i] = true;
            keep_below = Some(depth);
        }
    }

    // 补上匹配行的祖先链。
    for i in (0..lines.len()).rev() {
        if !keep[i] {
            continue;
        }
        let depth = lines[i].chars().take_while(|c| *c == '\t').count();
        if depth == 0 {
            continue;
        }
        // 往上找第一个深度严格更小的行。
        for j in (0..i).rev() {
            let d = lines[j].chars().take_while(|c| *c == '\t').count();
            if d < depth {
                keep[j] = true;
                if d == 0 {
                    break;
                }
            }
        }
    }

    lines
        .iter()
        .zip(keep.iter())
        .filter(|(_, k)| **k)
        .map(|(line, _)| *line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn screenshot_json(id: &str, shot: &Shot) -> Value {
    media_payload(json!({
        "id": id,
        "mediaType": "image/jpeg",
        "originX": shot.origin_x,
        "originY": shot.origin_y,
        "sourceWidth": shot.source_width,
        "sourceHeight": shot.source_height,
        "width": shot.width,
        "height": shot.height,
    }), &shot.jpeg)
}

fn media_payload(mut fields: Value, bytes: &[u8]) -> Value {
    fields["bytes"] = Value::from(bytes.len());
    fields["data"] = Value::String(base64(bytes));
    fields
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let packed = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(packed >> 18) as usize & 63] as char);
        out.push(TABLE[(packed >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(packed >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[packed as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod interruption_tests {
    use super::*;

    #[test]
    fn stale_frames_and_interrupted_observations_never_restore_control() {
        let mut server = Server::new(std::sync::mpsc::sync_channel(0).0).unwrap();
        let observe = |_: &mut Server| Ok(json!({}));
        server.guarded("capture_desktop", observe).unwrap();
        action::invalidate_observations();
        server.guarded("capture_desktop", observe).unwrap();
        server.guarded("desktop_press_key", |_| Ok(json!({}))).unwrap();
        action::invalidate_observations();
        let stale = server.guarded("desktop_press_key", |_| panic!("stale input"));
        assert!(matches!(stale, Err(Error::UserInput { takeover: false, dispatched: "not_sent" })));
        let mixed = server.guarded("observe", |s| {
            action::invalidate_observations();
            observe(s)
        });
        assert!(matches!(mixed, Err(Error::UserInput { .. })));
        assert!(server.guarded("activate_window", |_| panic!("missed interruption")).is_err());
        server.guarded("observe", observe).unwrap();
        action::begin_input_frame(0);
        let typing = server.guarded("view_type", |_| {
            action::ensure_input_frame()?;
            action::invalidate_observations();
            action::ensure_input_frame()?;
            panic!("next character must be fenced")
        });
        assert!(matches!(typing, Err(Error::UserInput { dispatched: "possibly_sent", .. })));
    }
}

#[cfg(test)]
mod approval_tests {
    use super::*;

    #[test]
    fn resumed_action_binds_the_original_observation_element_and_foreground() {
        let pending = PendingApproval { id: "nonce".into(), method: "activate_window".into(), app: "app".into(),
            params: json!({ "windowId": "new", "expectedForeground": "old" }) };
        let retry = json!({ "windowId": "new", "expectedForeground": "old", "approvalId": "nonce" });
        assert!(pending.matches("activate_window", &retry, &retry["approvalId"]));
        assert!(!pending.matches("click", &retry, &retry["approvalId"]));
        for drift in [json!({ "windowId": "other", "expectedForeground": "old", "approvalId": "nonce" }),
                      json!({ "windowId": "new", "approvalId": "nonce" }),
                      json!({ "windowId": "new", "expectedForeground": "old", "approvalId": "stale" })] {
            assert!(!pending.matches("activate_window", &drift, &drift["approvalId"]));
        }
    }
}

#[cfg(test)]
mod view_pointer_tests {
    use super::*;

    #[test]
    fn screenshot_options_accept_omitted_params_and_reject_invalid_dimensions_or_styles() {
        assert!(capture_options(&Value::Null).unwrap().max_width.is_none());
        assert_eq!(capture_options(&json!({"maxWidth": 0})).unwrap().max_width, Some(0));
        for bad in [json!({"maxWidth": 4294967296u64}), json!({"maxWidth": -1}), json!({"cursorStyle": "bad"})] {
            assert!(matches!(capture_options(&bad), Err(Error::InvalidParams { .. })));
        }
    }
    #[test]
    fn malformed_click_options_never_become_a_default_left_click() {
        assert_eq!(click_count(&json!({})).unwrap(), 1);
        assert!(parse_button(&json!({ "button": false })).is_err());
        for invalid in [json!(-1), json!(1.5), json!("2"), json!(4_294_967_297u64)] {
            assert!(click_count(&json!({ "clickCount": invalid })).is_err());
        }
    }

    #[test]
    fn desktop_pixels_use_the_latest_image_and_legacy_points_remain_physical() {
        let mut shots = Shots::default();
        let pixel = json!({ "x": 435, "y": 464 });
        assert!(desktop_point(&shots, &pixel).is_err());
        let first = shots.record(Rect { x: 0, y: 0, width: 2560, height: 1440 }, 2560, 1440);
        assert_eq!(desktop_point(&shots, &pixel).unwrap(), (435, 464));
        shots.record(Rect { x: -1920, y: -100, width: 3840, height: 1080 }, 1920, 540);
        assert_eq!(desktop_point(&shots, &pixel).unwrap(), (-1049, 829));
        let physical = json!({ "point": { "x": -1049, "y": 829 } });
        assert_eq!(desktop_point(&shots, &physical).unwrap(), (-1049, 829));
        let old = json!({ "point": pixel, "screenshotId": first });
        assert_eq!(desktop_point(&shots, &old).unwrap(), (435, 464));
        for bad in [json!({ "x": 1920, "y": 0 }), json!({ "x": 1, "y": 2, "point": pixel }),
                    json!({ "x": 1, "y": 2, "screenshotId": first })] {
            assert!(desktop_point(&shots, &bad).is_err());
        }
    }

    #[test]
    fn desktop_wheel_preserves_subnotch_units_and_scrolls_positive_y_down() {
        assert_eq!(desktop_wheel_units(&json!({"deltaX":120,"deltaY":30})).unwrap(), (120, -30));
        assert_eq!(desktop_wheel_units(&json!({"scrollY":-120})).unwrap(), (0, 120));
        assert!(desktop_wheel_units(&json!({"deltaY":-2147483648i64})).is_err());
    }
    #[test]
    fn rejects_bad_wheel_units_and_maps_positive_values_down_and_right() {
        assert_eq!(wheel_units(&json!({"deltaX":-2,"deltaY":3})).unwrap(), (-240, -360));
        for bad in [json!({}), json!({"deltaX": 0.5}), json!({"deltaY": -2147483648i64})] {
            assert!(wheel_units(&bad).is_err());
        }
    }

    #[test]
    fn maps_every_path_point_with_the_same_frame_and_rejects_a_bad_interior_point() {
        let shot = RecordedScreenshot { id: "frame".into(), width: 10, height: 5,
            source: Rect { x:-20, y:10, width:20, height:10 } };
        let path = json!({"path":[{"x":0,"y":0},{"x":4,"y":2},{"x":9,"y":4}]});
        assert_eq!(drag_pixels(&shot, &path).unwrap(), [(-19,11),(-11,15),(-1,19)]);
        for pixel in [json!(-1), json!(10), json!(0.5), json!(4294967296u64)] {
            let mut bad = path.clone();
            bad["path"][1]["x"] = pixel;
            assert!(drag_pixels(&shot, &bad).is_err());
        }
    }
}
