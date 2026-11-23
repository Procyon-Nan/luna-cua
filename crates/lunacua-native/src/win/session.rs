//! 策略、审批与回合状态。
//!
//! 三件事放在一起，因为它们的作用域相同：都是一个 helper 进程内的会话状态。
//!
//! - **策略**：`win::policy::Policy`，从 `%LOCALAPPDATA%\luna-cua\policy.json` 读。
//!   文件不存在时用默认策略（审批制）。
//! - **审批**：`win::policy::Approvals`。票据按应用标识记账，`allowPersistent
//!   Approval` 决定票据能否跨调用留存。
//! - **回合**：`Turn`。物理状态（按住未放的键、覆盖层、光标抑制）的作用域是
//!   回合而不是会话。Sky 用 Codex 的 `notify` 钩子 + `Local\CodexComputerUse
//!   TurnEnded-` 命名事件做到「回合可能在客户端毫无察觉时结束」；本地部署没有
//!   Codex，等价物是**显式的回合边界**与**空闲超时**：
//!
//!   - `turn.start` / `turn.end` 由调用方发；
//!   - 超过 `TURN_IDLE` 没有动作时回合自动结束——与 Sky 的传输层「turnKey
//!     变化时补偿一次 `end_turn`」是同一个兜底。

use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::win::policy::{self, ApprovalRequest, Approvals, Decision, Policy, Target};

/// 所有活动回合都持有同一 Windows 登录会话的命名互斥量。
#[derive(Debug)]
struct ActiveTurn {
    id: String,
    last_action: Instant,
    mutex: windows::core::Owned<windows::Win32::Foundation::HANDLE>,
}

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        // 主线程获得并释放互斥量，Owned 随后关闭句柄。
        unsafe { let _ = windows::Win32::System::Threading::ReleaseMutex(*self.mutex); }
    }
}

const TURN_IDLE: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Default)]
pub struct Turn(Option<ActiveTurn>);

impl Turn {
    pub fn start(&mut self, id: &str) -> Result<()> {
        use windows::core::{w, Owned};
        use windows::Win32::Foundation::{GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        if let Some(active) = &mut self.0 {
            id.clone_into(&mut active.id);
            active.last_action = Instant::now();
            return Ok(());
        }
        // Local 命名空间按登录会话隔离。被强制终止的上一持有者产生 WAIT_ABANDONED。
        unsafe {
            let mutex = Owned::new(CreateMutexW(None, false, w!(r"Local\LunaCUA.DesktopLease"))
                .map_err(|e| Error::HResult { call: "CreateMutexW(desktop lease)", hr: e.code().0 })?);
            match WaitForSingleObject(*mutex, 0) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => {
                    self.0 = Some(ActiveTurn { id: id.into(), last_action: Instant::now(), mutex });
                    Ok(())
                }
                WAIT_TIMEOUT => Err(Error::DesktopBusy),
                _ => Err(Error::Win32 { call: "WaitForSingleObject(desktop lease)", code: GetLastError().0 }),
            }
        }
    }

    /// 调用方先清理本回合的实际输入状态，再释放租约。
    pub fn end(&mut self) -> bool {
        self.0.take().is_some()
    }

    pub fn id(&self) -> Option<&str> {
        self.0.as_ref().map(|t| t.id.as_str())
    }

    pub fn is_active(&self) -> bool {
        self.0.is_some()
    }

    pub fn touch(&mut self) -> bool {
        let Some(t) = &mut self.0 else { return false };
        if t.last_action.elapsed() >= TURN_IDLE { return false; }
        t.last_action = Instant::now();
        true
    }

    pub fn idle_remaining(&self) -> Option<Duration> {
        self.0.as_ref().map(|t| TURN_IDLE.saturating_sub(t.last_action.elapsed()))
    }
}

/// 策略 + 审批。
pub struct Guard {
    policy: Policy,
    approvals: Approvals,
}

/// 一次判定的结果。
#[derive(Debug)]
pub enum Verdict {
    /// 允许执行。
    Allowed,
    /// 需要审批。
    NeedsApproval(Box<ApprovalRequest>),
}

impl Guard {
    /// 从默认位置加载策略。
    pub fn load() -> Result<Self> {
        let path = policy::default_path().filter(|p| p.is_absolute())
            .ok_or_else(|| Error::Internal { detail: "LOCALAPPDATA must identify the policy directory".into() })?;
        Ok(Guard {
            policy: Policy::load(&path)?,
            approvals: Approvals::new(),
        })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// 替换策略（测试与 `policy.set` 用）。
    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
    }

    pub fn approvals(&self) -> &Approvals {
        &self.approvals
    }

    /// 判定一个应用能否被操作。
    ///
    /// `display_name` 只用于审批请求，不参与判定。
    pub fn check(&self, target: &Target<'_>, display_name: &str) -> Result<Verdict> {
        match self.policy.decide(target) {
            Decision::Allow => Ok(Verdict::Allowed),
            Decision::Deny { reason } => Err(Error::PolicyDenied {
                reason: reason.to_string(),
            }),
            Decision::Approve => {
                if self.approvals.allows(target) {
                    return Ok(Verdict::Allowed);
                }
                Ok(Verdict::NeedsApproval(Box::new(ApprovalRequest::build(
                    target,
                    display_name,
                    &self.policy,
                ))))
            }
        }
    }

    /// 记一次审批。
    ///
    /// `persistent` 只有在策略允许时才生效——调用方要求「一直允许」而策略关掉了
    /// 这条时，降级为单次票据并如实返回 `false`。
    pub fn approve(&mut self, identifier: &str, persistent: bool) -> bool {
        let persistent = persistent && self.policy.allow_persistent_approval;
        self.approvals.grant(identifier, persistent);
        persistent
    }

    /// 策略通过后为本次请求消费票据；即使后续前台校验失败也不能挪作他用。
    pub fn consume(&mut self, target: &Target<'_>) {
        self.approvals.consume_once(target);
    }

    pub fn clear_approvals(&mut self) {
        self.approvals.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(name: &'static str) -> Target<'static> {
        Target {
            process: name,
            executable: None,
            aumid: None,
            is_browser: false,
        }
    }

    #[cfg(test)]
    use crate::win::policy::Access;

    fn guard_with(policy: Policy) -> Guard {
        Guard {
            policy,
            approvals: Approvals::new(),
        }
    }

    #[test]
    fn default_policy_needs_approval() {
        let guard = guard_with(Policy::default());
        let verdict = guard.check(&target("notepad.exe"), "Notepad").expect("check");
        assert!(matches!(verdict, Verdict::NeedsApproval(_)));
    }

    #[test]
    fn allowed_app_passes_without_approval() {
        let policy = Policy {
            default_app_access: Access::Allow,
            ..Policy::default()
        };
        let guard = guard_with(policy);
        assert!(matches!(
            guard.check(&target("notepad.exe"), "Notepad").expect("check"),
            Verdict::Allowed
        ));
    }

    #[test]
    fn denied_policy_produces_an_error() {
        let policy = Policy {
            default_app_access: Access::Deny,
            ..Policy::default()
        };
        let guard = guard_with(policy);
        let error = guard.check(&target("notepad.exe"), "Notepad").expect_err("denied");
        assert!(error.message().contains("not allowed on this app by policy"));
    }

    #[test]
    fn approval_unblocks_the_next_check() {
        let mut guard = guard_with(Policy::default());
        guard.approve("notepad.exe", false);
        assert!(matches!(
            guard.check(&target("notepad.exe"), "Notepad").expect("check"),
            Verdict::Allowed
        ));
        guard.consume(&target("notepad.exe"));
        assert!(matches!(
            guard.check(&target("notepad.exe"), "Notepad").expect("check"),
            Verdict::NeedsApproval(_)
        ));
    }

    #[test]
    fn persistent_approval_is_downgraded_when_policy_forbids_it() {
        let mut guard = guard_with(Policy::default());
        // 默认策略 `allowPersistentApproval = false`。
        assert!(!guard.approve("notepad.exe", true));
        guard.consume(&target("notepad.exe"));
        assert!(matches!(
            guard.check(&target("notepad.exe"), "Notepad").expect("check"),
            Verdict::NeedsApproval(_)
        ));
    }

    #[test]
    fn persistent_approval_holds_when_policy_allows_it() {
        let mut guard = guard_with(Policy {
            allow_persistent_approval: true,
            ..Policy::default()
        });
        assert!(guard.approve("notepad.exe", true));
        guard.consume(&target("notepad.exe"));
        assert!(matches!(
            guard.check(&target("notepad.exe"), "Notepad").expect("check"),
            Verdict::Allowed
        ));
    }

    #[test]
    fn turn_tracks_its_lifecycle() {
        let mut turn = Turn::default();
        assert!(!turn.is_active());
        turn.start("t1").expect("desktop lease");
        assert!(turn.is_active());
        assert_eq!(turn.id(), Some("t1"));
        assert!(turn.touch());
        turn.0.as_mut().unwrap().last_action -= TURN_IDLE;
        assert!(!turn.touch());
        assert_eq!(turn.idle_remaining(), Some(Duration::ZERO));
        assert!(turn.end());
        assert!(!turn.is_active());
    }

    #[test]
    fn touch_on_an_ended_turn_reports_inactive() {
        let mut turn = Turn::default();
        assert!(!turn.touch());
    }
}
