//! 应用访问策略：哪些应用允许操作、哪些需要审批。
//!
//! 对应 Sky 的 `src/policy/managed.rs` + `src/policy/auth.rs` + `src/policy/
//! url_policy.rs` 三者的**判定部分**。Sky 的策略由 Codex app-server 远程下发，
//! 需要账号与 auth token；这里换成**本地策略文件**，判定语义保持一致：
//!
//! | Sky 的键 | 这里 | 含义 |
//! |---|---|---|
//! | `defaultAppAccess` | `defaultAppAccess` | `allow` / `approve` / `deny` |
//! | `aumids.allow` / `aumids.deny` | 同 | 按 AUMID 精确匹配，拒绝优先 |
//! | `allowBrowserAndComputerUse` | 同 | 关掉时浏览器一律不允许操作 |
//! | `allow_persistent_approval` | `allowPersistentApproval` | 是否允许「一直允许」 |
//! | `x-codex-browser-use-security-mode` | `browserUrlPolicy`（见 `win::url_policy`） | 浏览器 URL 规则 |
//!
//! **没有 auth token**：Sky 用它证明「这个请求来自已登录的 Codex 账号」。本地
//! 部署里这个证明没有意义——能启动 helper 的进程本来就在同一个用户会话里。
//! 取而代之的是**审批票据**（`Approval`）：一次明确允许的有效期，按应用标识
//! 记账，`allowPersistentApproval` 关掉时票据只能覆盖单次调用。
//!
//! 四条错误文案与 Sky 一致（见 `doc/05-operations/error-messages.md`）：
//!
//! - `Computer Use is disabled by policy`
//! - `Computer Use is not allowed on this app by policy`
//! - `app policy requires a resolved executable path`
//! - `app policy requires an absolute executable path`

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// 默认访问级别。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// 允许。
    Allow,
    /// 需要一次明确审批。
    ///
    /// 这是默认值：未列出的应用需要一次明确允许，模型无法在用户不知情的前提下
    /// 操作一个没见过的应用。
    #[default]
    Approve,
    /// 一律拒绝。
    Deny,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Access::Allow => "allow",
            Access::Approve => "approve",
            Access::Deny => "deny",
        }
    }
}

/// 策略文件的结构。字段名与 Sky 的配置键一一对应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    /// 整体开关。关掉时所有 computer use 动作被拒绝。
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 未在 `allow` / `deny` 里列出的应用。
    #[serde(default)]
    pub default_app_access: Access,
    /// 允许操作的应用标识（AUMID、完整路径或进程名）。
    #[serde(default)]
    pub aumids: AppList,
    /// 浏览器是否允许操作。
    #[serde(default = "default_allowed")]
    pub allow_browser_and_computer_use: bool,
    /// 是否允许「一直允许」。关掉时审批只覆盖单次调用。
    #[serde(default)]
    pub allow_persistent_approval: bool,
    /// 浏览器 URL 规则。
    #[serde(default)]
    pub browser_url_policy: crate::win::url_policy::Policy,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppList {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

fn default_enabled() -> bool {
    true
}

fn default_allowed() -> bool {
    true
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            enabled: default_enabled(),
            default_app_access: Access::default(),
            aumids: AppList::default(),
            allow_browser_and_computer_use: default_allowed(),
            allow_persistent_approval: false,
            browser_url_policy: crate::win::url_policy::Policy::default(),
        }
    }
}

impl Policy {
    /// 读策略文件。文件不存在时用默认策略（审批制）。
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Policy::default()),
            Err(e) => {
                return Err(Error::Internal {
                    detail: format!("read policy {}: {e}", path.display()),
                })
            }
        };
        serde_json::from_str(&text).map_err(|e| Error::Internal {
            detail: format!("parse policy {}: {e}", path.display()),
        })
    }

    /// 判定一个应用能否被操作。
    ///
    /// 判定顺序（每一步都可以拒绝，且拒绝优先于放行）：
    ///
    /// 1. 策略关闭 → `Computer Use is disabled by policy`
    /// 2. `deny` 命中 → `Computer Use is not allowed on this app by policy`
    /// 3. 浏览器且 `allowBrowserAndComputerUse == false` → 同上
    /// 4. `allow` 命中 → 允许
    /// 5. 否则按 `defaultAppAccess`
    pub fn decide(&self, target: &Target<'_>) -> Decision {
        if !self.enabled {
            return Decision::Deny {
                reason: "Computer Use is disabled by policy",
            };
        }
        let ids = target.identifiers();
        if ids
            .iter()
            .any(|id| self.aumids.deny.iter().any(|d| d.eq_ignore_ascii_case(id)))
        {
            return Decision::Deny {
                reason: "Computer Use is not allowed on this app by policy",
            };
        }
        if target.is_browser && !self.allow_browser_and_computer_use {
            return Decision::Deny {
                reason: "Computer Use is not allowed on this app by policy",
            };
        }
        if ids
            .iter()
            .any(|id| self.aumids.allow.iter().any(|a| a.eq_ignore_ascii_case(id)))
        {
            return Decision::Allow;
        }
        match self.default_app_access {
            Access::Allow => Decision::Allow,
            Access::Deny => Decision::Deny {
                reason: "Computer Use is not allowed on this app by policy",
            },
            Access::Approve => Decision::Approve,
        }
    }
}

/// 被操作的对象。
#[derive(Debug, Clone)]
pub struct Target<'a> {
    /// 进程名（`notepad.exe`）。
    pub process: &'a str,
    /// 可执行文件完整路径。目录里有就用它；只有进程名时是 `None`。
    pub executable: Option<&'a Path>,
    /// AUMID。打包应用才有。
    pub aumid: Option<&'a str>,
    /// 是否是浏览器。
    pub is_browser: bool,
}

impl Target<'_> {
    /// 用于策略匹配的标识集合。顺序无关，匹配时全部尝试。
    ///
    /// `executable` 必须是**绝对路径**才参与匹配：相对路径的含义依赖工作目录，
    /// 而工作目录不是这个进程能保证的（Sky: `app policy requires an absolute
    /// executable path`）。
    pub fn identifiers(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(3);
        if let Some(aumid) = self.aumid {
            out.push(aumid.to_string());
        }
        if let Some(path) = self.executable {
            if path.is_absolute() {
                out.push(path.display().to_string());
            }
        }
        out.push(self.process.to_string());
        out
    }

    /// 审批请求里用的标识：`identifiers()` 的首项。
    ///
    /// 与匹配顺序一致，所以调用方把这一项回填给 `policy.approve` 时，下一次
    /// 判定会在同一个位置命中它。
    pub fn preferred_id(&self) -> String {
        self.identifiers()
            .into_iter()
            .next()
            .unwrap_or_else(|| self.process.to_string())
    }
}

/// 判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Approve,
    Deny { reason: &'static str },
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Approve => "approve",
            Decision::Deny { .. } => "deny",
        }
    }

    pub fn is_allowed(self) -> bool {
        self == Decision::Allow
    }
}

/// 审批票据：一次明确允许的有效期。
///
/// `persistent` 为真时票据一直有效（`allowPersistentApproval = true` 时才可能），
/// 否则只覆盖紧接着的一次调用。判定用的是「票据对应的应用标识」而不是进程——
/// 同一个应用下次以新进程出现时，单次票据已经用掉了。
#[derive(Debug, Default)]
pub struct Approvals {
    persistent: Vec<String>,
    /// 单次票据。取用即消费。
    once: Option<String>,
}

impl Approvals {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记一次审批。`persistent` 只应在策略允许时传 true。
    pub fn grant(&mut self, identifier: &str, persistent: bool) {
        if persistent {
            if !self
                .persistent
                .iter()
                .any(|id| id.eq_ignore_ascii_case(identifier))
            {
                self.persistent.push(identifier.to_string());
            }
        } else {
            self.once = Some(identifier.to_string());
        }
    }

    pub fn grant_persistent_identifiers(&self) -> &[String] {
        &self.persistent
    }

    /// 该应用是否已有票据。单次票据在这里**不消费**——调用方先查、
    /// 确认动作真的派发了再 `consume_once`。
    pub fn allows(&self, target: &Target<'_>) -> bool {
        let ids = target.identifiers();
        if ids
            .iter()
            .any(|id| self.persistent.iter().any(|p| p.eq_ignore_ascii_case(id)))
        {
            return true;
        }
        match &self.once {
            Some(once) => ids.iter().any(|id| id.eq_ignore_ascii_case(once)),
            None => false,
        }
    }

    /// 消费单次票据。动作派发成功后调用。
    pub fn consume_once(&mut self, target: &Target<'_>) {
        let ids = target.identifiers();
        if self
            .once
            .as_ref()
            .is_some_and(|once| ids.iter().any(|id| id.eq_ignore_ascii_case(once)))
        {
            self.once = None;
        }
    }

    pub fn clear(&mut self) {
        self.persistent.clear();
        self.once = None;
    }
}

/// 一次审批请求的描述。字段与 Sky 的 `approvalRequest` 对应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub app: String,
    pub display_name: String,
    pub risk_level: &'static str,
    pub allow_persistent_approval: bool,
    /// 应用分类（终端 / 密码管理器 / 浏览器…）。
    pub kinds: Vec<&'static str>,
}

impl ApprovalRequest {
    pub fn build(target: &Target<'_>, display_name: &str, policy: &Policy) -> Self {
        let classification = crate::win::classify::classify(target.process, display_name);
        // `app` 是审批时回填 `policy.approve` 的标识，所以取**最具体**的那个：
        // AUMID → 完整路径 → 进程名。三个都能命中同一个应用，AUMID 跨版本稳定，
        // 进程名最不稳定。
        ApprovalRequest {
            app: target.preferred_id(),
            display_name: display_name.to_string(),
            risk_level: classification.risk.as_str(),
            allow_persistent_approval: policy.allow_persistent_approval,
            kinds: classification.kinds.iter().map(|k| k.as_str()).collect(),
        }
    }
}

/// 策略文件的默认位置：`%LOCALAPPDATA%\luna-cua\policy.json`。
pub fn default_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| std::path::PathBuf::from(base).join("luna-cua").join("policy.json"))
}

/// 审批计数，用于诊断。
pub fn describe_approvals(approvals: &Approvals) -> HashMap<String, &'static str> {
    let mut out = HashMap::new();
    for id in approvals.grant_persistent_identifiers() {
        out.insert(id.clone(), "persistent");
    }
    if let Some(once) = &approvals.once {
        out.insert(once.clone(), "once");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target<'a>(process: &'a str, aumid: Option<&'a str>, is_browser: bool) -> Target<'a> {
        Target {
            process,
            executable: None,
            aumid,
            is_browser,
        }
    }

    #[test]
    fn default_policy_requires_approval() {
        let policy = Policy::default();
        let decision = policy.decide(&target("notepad.exe", None, false));
        assert_eq!(decision, Decision::Approve);
    }

    #[test]
    fn disabled_policy_denies_everything() {
        let policy = Policy {
            enabled: false,
            ..Policy::default()
        };
        assert_eq!(
            policy.decide(&target("notepad.exe", None, false)),
            Decision::Deny {
                reason: "Computer Use is disabled by policy"
            }
        );
    }

    #[test]
    fn deny_list_wins_over_allow_list() {
        let policy = Policy {
            aumids: AppList {
                allow: vec!["Microsoft.Paint_8wekyb3d8bbwe!App".into()],
                deny: vec!["Microsoft.Paint_8wekyb3d8bbwe!App".into()],
            },
            ..Policy::default()
        };
        assert_eq!(
            policy.decide(&target(
                "mspaint.exe",
                Some("Microsoft.Paint_8wekyb3d8bbwe!App"),
                false
            )),
            Decision::Deny {
                reason: "Computer Use is not allowed on this app by policy"
            }
        );
    }

    #[test]
    fn allow_list_overrides_the_default() {
        let policy = Policy {
            aumids: AppList {
                allow: vec!["mspaint.exe".into()],
                deny: Vec::new(),
            },
            ..Policy::default()
        };
        assert_eq!(policy.decide(&target("mspaint.exe", None, false)), Decision::Allow);
    }

    #[test]
    fn browsers_are_denied_when_disabled() {
        let policy = Policy {
            allow_browser_and_computer_use: false,
            ..Policy::default()
        };
        assert!(matches!(
            policy.decide(&target("msedge.exe", None, true)),
            Decision::Deny { .. }
        ));
        // 非浏览器不受这条影响。
        assert_eq!(policy.decide(&target("notepad.exe", None, false)), Decision::Approve);
    }

    #[test]
    fn identifier_matching_is_case_insensitive() {
        let policy = Policy {
            aumids: AppList {
                allow: vec!["MICROSOFT.PAINT_8WEKYB3D8BBWE!APP".into()],
                deny: Vec::new(),
            },
            ..Policy::default()
        };
        assert_eq!(
            policy.decide(&target(
                "mspaint.exe",
                Some("microsoft.paint_8wekyb3d8bbwe!app"),
                false
            )),
            Decision::Allow
        );
    }

    #[test]
    fn relative_executables_do_not_participate() {
        let target = Target {
            process: "evil.exe",
            executable: Some(Path::new("evil.exe")),
            aumid: None,
            is_browser: false,
        };
        let ids = target.identifiers();
        assert!(!ids.contains(&"evil.exe\\".to_string()));
        assert_eq!(ids, vec!["evil.exe".to_string()]);
    }

    #[test]
    fn one_shot_approval_is_consumed() {
        let mut approvals = Approvals::new();
        let app = target("notepad.exe", None, false);
        approvals.grant("notepad.exe", false);
        assert!(approvals.allows(&app));
        approvals.consume_once(&app);
        assert!(!approvals.allows(&app));
    }

    #[test]
    fn persistent_approval_survives_consumption() {
        let mut approvals = Approvals::new();
        let app = target("notepad.exe", None, false);
        approvals.grant("notepad.exe", true);
        assert!(approvals.allows(&app));
        approvals.consume_once(&app);
        assert!(approvals.allows(&app));
    }

    #[test]
    fn approval_does_not_leak_to_another_app() {
        let mut approvals = Approvals::new();
        approvals.grant("notepad.exe", false);
        assert!(!approvals.allows(&target("calc.exe", None, false)));
    }

    #[test]
    fn approval_request_reports_risk_and_kinds() {
        let policy = Policy {
            allow_persistent_approval: true,
            ..Policy::default()
        };
        let request = ApprovalRequest::build(
            &target("1Password.exe", None, false),
            "1Password",
            &policy,
        );
        assert_eq!(request.risk_level, "high");
        assert!(request.kinds.contains(&"password_manager"));
        assert!(request.allow_persistent_approval);
    }

    #[test]
    fn policy_file_round_trips() {
        let text = r#"{
            "enabled": true,
            "defaultAppAccess": "allow",
            "aumids": {"allow": ["notepad.exe"], "deny": ["evil.exe"]},
            "allowBrowserAndComputerUse": false,
            "allowPersistentApproval": true
        }"#;
        let policy: Policy = serde_json::from_str(text).expect("parse");
        assert_eq!(policy.default_app_access, Access::Allow);
        assert_eq!(policy.aumids.deny, vec!["evil.exe".to_string()]);
        assert!(!policy.allow_browser_and_computer_use);
        assert!(policy.allow_persistent_approval);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let policy: Policy = serde_json::from_str("{}").expect("parse");
        assert!(policy.enabled);
        assert_eq!(policy.default_app_access, Access::Approve);
        assert!(policy.allow_browser_and_computer_use);
        assert!(!policy.allow_persistent_approval);
    }
}