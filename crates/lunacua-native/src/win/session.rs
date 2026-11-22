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
//!   - 超过 `TURN_IDLE_MS` 没有动作时回合自动结束——与 Sky 的传输层「turnKey
//!     变化时补偿一次 `end_turn`」是同一个兜底。

use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::win::policy::{self, ApprovalRequest, Approvals, Decision, Policy, Target};

/// 没有动作多久之后回合自动结束。
///
/// 取 5 分钟：比一个回合内两次动作的间隔长得多，又不会让崩溃的客户端留下的
/// 按住键一直卡在桌面上。
const TURN_IDLE_MS: u64 = 5 * 60 * 1000;

/// 一个回合。
#[derive(Debug, Default)]
pub struct Turn {
    id: Option<String>,
    started: Option<Instant>,
    last_action: Option<Instant>,
    /// 本回合被拒绝过的应用。用于避免同一回合里反复请求同一个审批。
    denied: Vec<String>,
}

impl Turn {
    pub fn start(&mut self, id: &str) {
        self.id = Some(id.to_string());
        self.started = Some(Instant::now());
        self.last_action = Some(Instant::now());
        self.denied.clear();
    }

    /// 结束回合，返回「是否需要清理物理状态」。
    pub fn end(&mut self) -> bool {
        let was_active = self.id.is_some();
        self.id = None;
        self.started = None;
        self.last_action = None;
        self.denied.clear();
        was_active
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// 记录一次动作，并检查回合是否已因空闲而结束。
    ///
    /// 返回 `false` 表示回合在前一个动作之后已经空闲超时——调用方按「回合已结束」
    /// 处理，与 Sky 的 `Computer Use is no longer available in this turn because
    /// the turn has ended` 相同。
    pub fn touch(&mut self) -> bool {
        let Some(last) = self.last_action else {
            return false;
        };
        if last.elapsed() > Duration::from_millis(TURN_IDLE_MS) {
            self.end();
            return false;
        }
        self.last_action = Some(Instant::now());
        true
    }

    pub fn is_active(&self) -> bool {
        self.id.is_some()
    }

    pub fn note_denied(&mut self, identifier: &str) {
        if !self.denied.iter().any(|id| id.eq_ignore_ascii_case(identifier)) {
            self.denied.push(identifier.to_string());
        }
    }

    pub fn was_denied(&self, identifier: &str) -> bool {
        self.denied.iter().any(|id| id.eq_ignore_ascii_case(identifier))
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
    pub fn load() -> Self {
        let policy = policy::default_path()
            .and_then(|path| Policy::load(&path).ok())
            .unwrap_or_default();
        Guard {
            policy,
            approvals: Approvals::new(),
        }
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

    /// 动作派发成功后消费票据。
    pub fn consume(&mut self, target: &Target<'_>) {
        self.approvals.consume_once(target);
    }

    pub fn clear_approvals(&mut self) {
        self.approvals.clear();
    }
}

impl Default for Guard {
    fn default() -> Self {
        Self::load()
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
        turn.start("t1");
        assert!(turn.is_active());
        assert_eq!(turn.id(), Some("t1"));
        assert!(turn.touch());
        assert!(turn.end());
        assert!(!turn.is_active());
    }

    #[test]
    fn touch_on_an_ended_turn_reports_inactive() {
        let mut turn = Turn::default();
        assert!(!turn.touch());
    }
}