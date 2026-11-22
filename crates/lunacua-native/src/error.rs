use serde::{Serialize, Serializer};

/// 原生层错误。
///
/// 每个变体都对应一种**可区分**的失败原因。上层据此决定能否重试、
/// 是否需要让调用方重新观察。合并变体会让调用方只能一律重试，这是
/// 非幂等动作最危险的降级方式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 目标窗口当前不存在。可以重新枚举。
    WindowNotFound { id: i64 },
    ForegroundChanged,
    KeyboardFocusChanged,
    /// 目标窗口最小化。需要先恢复。
    WindowMinimized { id: i64 },
    /// 目标窗口不可作为操作对象（系统窗口、无内容窗口）。
    WindowNotUsable { id: i64 },
    /// 窗口边界在读取之后发生了变化。
    WindowBoundsChanged,
    /// 窗口身份在读取之后发生了变化（句柄被复用）。
    WindowIdentityChanged,
    /// 桌面被锁定，当前输入桌面不是可交互桌面。
    DesktopLocked { desktop: String },
    /// 当前 Windows 会话已有其他 helper 持有桌面。
    DesktopBusy,
    /// 元素不在最近一次观察记录里。
    ElementNotObserved { element: u64 },
    /// 元素已被销毁或不属于缓存的祖先。
    ElementStale { element: u64, reason: &'static str },
    /// 元素缺少边界框，无法换算为坐标。
    ElementHasNoBounds { element: u64 },
    /// 元素不暴露所需的 UIA pattern。
    PatternUnavailable { pattern: &'static str },
    /// 元素位于更高完整性级别的进程，无法操作。
    IntegrityBlocked { target: String, target_il: u32, self_il: u32 },
    /// 坐标落在目标窗口之外，或落在别的窗口上。
    PointOutsideTarget { x: i32, y: i32, actual: String },
    /// 观察已失效（窗口在两次观察之间被改动）。
    ObservationInvalidated { reason: &'static str },
    /// 输入已经发出但结果不可知。
    InputOutcomeUnknown { detail: String },
    /// 系统调用失败。
    Win32 { call: &'static str, code: u32 },
    /// COM 调用失败。
    HResult { call: &'static str, hr: i32 },
    /// 能力不可用（例如系统的 WGC 版本不支持某属性）。
    Unsupported { feature: &'static str },
    /// 内部组件失败：辅助进程起不来、系统对象创建失败等。
    ///
    /// 与 `Unsupported` 分开是因为两者的 JSON-RPC 码不同：能力缺失是调用方
    /// 参数问题（-32602），内部组件崩溃是服务端故障（-32603）。
    Internal { detail: String },
    /// 超时。
    Timeout { op: &'static str, ms: u64 },
    /// 传输帧格式错误（长度前缀不符、JSON 解析失败）。对应 -32700。
    Protocol { detail: String },
    /// 请求里缺少必需参数或参数组合非法。对应 -32602。
    InvalidParams { detail: String },
    /// 方法名不存在。对应 -32601。
    UnknownMethod { method: String },
    /// 被访问策略拒绝。对应 -32011。
    ///
    /// 与 `InvalidParams` 分开是因为两者的处置不同：参数错误要改请求，策略拒绝
    /// 要么改策略要么请用户审批，重发同一个请求永远不会成功。
    PolicyDenied { reason: String },
    /// 需要用户审批。对应 -32012。
    ///
    /// 与 `PolicyDenied` 分开：这条是**可解的**——调用方用 `policy.approve`
    /// 记一次批准后重发就会成功，而 `PolicyDenied` 重发永远不会成功。
    ApprovalRequired {
        request: crate::win::policy::ApprovalRequest,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// 这条错误是否意味着「调用方必须先重新观察」。
    pub fn requires_reobservation(&self) -> bool {
        matches!(
            self,
            Error::WindowBoundsChanged
                | Error::WindowIdentityChanged
                | Error::ElementStale { .. }
                | Error::ElementNotObserved { .. }
                | Error::ObservationInvalidated { .. }
                | Error::ForegroundChanged
                | Error::KeyboardFocusChanged
                | Error::WindowNotUsable { .. }
                | Error::WindowMinimized { .. }
                | Error::WindowNotFound { .. }
        )
    }

    /// 这条错误是否允许重试同一个动作。
    ///
    /// 只有「确定没有派发」的失败才允许重试。`InputOutcomeUnknown` 与
    /// `Timeout` 一律不允许——重试等于可能执行两次。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Error::Win32 { .. } | Error::HResult { .. } | Error::Unsupported { .. } | Error::Internal { .. }
        )
    }

    /// 对应的 JSON-RPC 错误码。
    ///
    /// 业务码的分配见 `doc/03-protocol/lunacua-protocol.md` 的错误码表。
    /// `-32009` 表达「超时了但动作可能已经生效」，调用方不能盲目重试。
    pub fn json_rpc_code(&self) -> i32 {
        match self {
            Error::Protocol { .. } => -32700,
            Error::InvalidParams { .. } => -32602,
            Error::UnknownMethod { .. } => -32601,
            Error::DesktopLocked { .. } => -32010,
            Error::DesktopBusy => -32013,
            Error::PolicyDenied { .. } => -32011,
            Error::ApprovalRequired { .. } => -32012,
            Error::ForegroundChanged | Error::KeyboardFocusChanged | Error::ObservationInvalidated { .. }
            | Error::WindowBoundsChanged
            | Error::WindowIdentityChanged => -32001,
            Error::ElementStale { .. } | Error::ElementNotObserved { .. } => -32002,
            Error::WindowNotFound { .. } => -32004,
            Error::WindowMinimized { .. } => -32005,
            Error::IntegrityBlocked { .. } => -32007,
            Error::InputOutcomeUnknown { .. } | Error::Timeout { .. } => -32009,
            Error::Unsupported { .. }
            | Error::PatternUnavailable { .. }
            | Error::ElementHasNoBounds { .. }
            | Error::PointOutsideTarget { .. }
            | Error::WindowNotUsable { .. } => -32602,
            Error::Win32 { .. } | Error::HResult { .. } | Error::Internal { .. } => -32603,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Error::WindowNotFound { id } => {
                format!("window id {id} was not found; discover the window again")
            }
            Error::ForegroundChanged => "foreground changed; stop desktop input for this turn".into(),
            Error::KeyboardFocusChanged => "keyboard focus, selection or key state changed; stop desktop input for this turn".into(),
            Error::WindowMinimized { id } => format!(
                "window {id} is minimized; call activate_window to restore it, then observe again"
            ),
            Error::WindowNotUsable { id } => {
                format!("window {id} is not a usable app window")
            }
            Error::WindowBoundsChanged => {
                "window bounds changed; observe the window again before using this window".into()
            }
            Error::WindowIdentityChanged => {
                "window changed; observe the window again before using this window".into()
            }
            Error::DesktopBusy => "another computer-use turn owns this Windows desktop".into(),
            Error::DesktopLocked { desktop } => format!(
                "Windows desktop is locked (input desktop is {desktop}); \
                 unlock before using computer-use"
            ),
            Error::ElementNotObserved { element } => format!(
                "element {element} was not present in the last observation; \
                 observe the window again before using this element"
            ),
            Error::ElementStale { element, reason } => {
                format!("element {element} is stale: {reason}; observe the window again before retrying")
            }
            Error::ElementHasNoBounds { element } => {
                format!("element {element} has no cached bounds")
            }
            Error::PatternUnavailable { pattern } => {
                format!("element no longer exposes {pattern}")
            }
            Error::IntegrityBlocked {
                target,
                target_il,
                self_il,
            } => format!(
                "Accessibility is limited because the target window has higher Windows \
                 integrity than the Computer Use helper ({target}: IL {target_il} vs helper IL {self_il})."
            ),
            Error::PointOutsideTarget { x, y, actual } => format!(
                "({x}, {y}) is over {actual}, not target window; \
                 activate the target or take a fresh screenshot before retrying"
            ),
            Error::ObservationInvalidated { reason } => {
                format!("observation is no longer valid: {reason}; observe the window again before retrying")
            }
            Error::InputOutcomeUnknown { detail } => format!(
                "input was dispatched but its outcome is unknown: {detail}; \
                 observe before retrying so the action is not performed twice"
            ),
            Error::Win32 { call, code } => format!("{call} failed with Win32 error {code}"),
            Error::HResult { call, hr } => format!("{call} failed with HRESULT 0x{hr:08x}"),
            Error::Unsupported { feature } => format!("{feature} is not supported on this system"),
            Error::Internal { detail } => format!("internal failure: {detail}"),
            Error::Timeout { op, ms } => format!("{op} timed out after {ms} ms"),
            Error::Protocol { detail } => format!("protocol error: {detail}"),
            Error::InvalidParams { detail } => format!("invalid params: {detail}"),
            Error::UnknownMethod { method } => format!("unsupported method: {method}"),
            Error::PolicyDenied { reason } => reason.clone(),
            Error::ApprovalRequired { request } => format!(
                "computer use needs approval for {} ({})",
                request.display_name, request.risk_level
            ),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for Error {}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.message())
    }
}
