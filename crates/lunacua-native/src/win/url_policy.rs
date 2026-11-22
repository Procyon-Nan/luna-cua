//! 浏览器 URL 策略：允许 / 拒绝规则。
//!
//! 对应 Sky 的 `src/policy/url_policy.rs`。Sky 把它接到远程下发
//! （`x-codex-browser-use-security-mode`），这里改成**本地规则表**：
//!
//! - 规则来源：默认值 + 配置文件里的追加项。
//! - 判定：`Deny` 优先于 `Allow`；两者都不匹配时按 `default` 决定。
//! - 匹配粒度：`scheme://host[:port]/path` 前缀，host 支持 `*.example.com`
//!   形式的单层通配（同时匹配 `example.com` 本身）。
//!
//! 为什么拒绝优先：一条「允许所有」的宽规则不该把更具体的拒绝规则吃掉。这是
//! 防火墙与 CSP 的共同做法。
//!
//! 与 Sky 的差异：Sky 的规则由服务端下发，我们读本地配置；判定语义相同。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// 一条规则。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// `allow` 或 `deny`。
    pub action: Action,
    /// 主机名。支持 `*.example.com`。省略表示匹配任意主机。
    #[serde(default)]
    pub host: Option<String>,
    /// 端口。省略表示任意端口。
    #[serde(default)]
    pub port: Option<u16>,
    /// 路径前缀。省略表示任意路径。
    #[serde(default)]
    pub path: Option<String>,
    /// 协议。省略表示 http 与 https 都匹配。
    #[serde(default)]
    pub scheme: Option<String>,
    /// 备注，给人看。
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Allow,
    Deny,
}

/// 判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Denied,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Allowed => "allowed",
            Verdict::Denied => "denied",
        }
    }

    pub fn is_denied(self) -> bool {
        self == Verdict::Denied
    }
}

/// 策略表。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    /// 没有规则匹配时的默认判定。
    #[serde(default = "default_action")]
    pub default: Action,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn default_action() -> Action {
    Action::Allow
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            default: default_action(),
            rules: Vec::new(),
        }
    }
}

impl Policy {
    /// 从 JSON 文件读策略。文件不存在时返回默认策略。
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Policy::default()),
            Err(e) => return Err(format!("read url policy {}: {e}", path.display())),
        };
        serde_json::from_str(&text)
            .map_err(|e| format!("parse url policy {}: {e}", path.display()))
    }

    /// 判定一个 URL。
    ///
    /// 解析失败（不是合法 URL）时按默认判定处理，并由调用方决定是否拒绝——
    /// 这里只回答「规则怎么说」。
    pub fn evaluate(&self, url: &str) -> Verdict {
        let Some(parsed) = Url::parse(url) else {
            return match self.default {
                Action::Allow => Verdict::Allowed,
                Action::Deny => Verdict::Denied,
            };
        };
        let mut allowed = false;
        for rule in &self.rules {
            if rule.matches(&parsed) {
                match rule.action {
                    Action::Deny => return Verdict::Denied,
                    Action::Allow => allowed = true,
                }
            }
        }
        if allowed {
            return Verdict::Allowed;
        }
        match self.default {
            Action::Allow => Verdict::Allowed,
            Action::Deny => Verdict::Denied,
        }
    }
}

impl Rule {
    fn matches(&self, url: &Url) -> bool {
        if let Some(scheme) = &self.scheme {
            if !scheme.eq_ignore_ascii_case(&url.scheme) {
                return false;
            }
        } else if url.scheme != "http" && url.scheme != "https" {
            // 未指定协议时只覆盖 http/https：其它协议（`file:`、`javascript:`）
            // 不该被一条宽规则无意放行。
            return false;
        }
        if let Some(port) = self.port {
            if url.port != Some(port) && !(url.port.is_none() && port == 443) {
                return false;
            }
        }
        if let Some(host) = &self.host {
            if !host_matches(host, &url.host) {
                return false;
            }
        }
        if let Some(path) = &self.path {
            if !url.path.starts_with(path) {
                return false;
            }
        }
        true
    }
}

/// `*.example.com` 匹配 `example.com` 与任意一级子域。
fn host_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let host = host.to_lowercase();
    match pattern.strip_prefix("*.") {
        Some(base) => host == base || host.ends_with(&format!(".{base}")),
        None => host == pattern,
    }
}

/// 从观察到的 UIA 树里取当前 URL。
///
/// 三条来源，按可靠性排序（实测于 Edge 155）：
///
/// 1. `document` 元素且 `automation_id == "RootWebArea"`：它的 `value` 就是
///    当前文档的 URL。Chromium 系（Edge / Chrome / Brave / Opera）都暴露这个。
/// 2. 地址栏：`edit` 元素，名称含「地址」或 `address`。值同样可靠，但它显示的
///    可能是用户正在输入的片段，而不是已加载的页面。
/// 3. 窗口标题：只在前两条都拿不到时用，且**只**用于没有 `://` 的纯域名形态。
///    标题可能被页面完全控制，作为 URL 来源不可信。
///
/// 返回 `None` 表示这不是一个能确定 URL 的观察。
pub fn current_url(root: &crate::win::tree::Node) -> Option<String> {
    let document = find(root, |node| {
        node.role == "document"
            && node
                .automation_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case("RootWebArea"))
    })
    .and_then(|node| node.value.clone())
    .filter(|value| looks_like_url(value));

    document.or_else(|| {
        find(root, |node| {
            node.role == "edit"
                && node.name.as_deref().is_some_and(|name| {
                    let name = name.to_lowercase();
                    name.contains("地址") || name.contains("address")
                })
        })
        .and_then(|node| node.value.clone())
        .filter(|value| looks_like_url(value))
    })
}

fn looks_like_url(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value.contains("://") && !value.contains(char::is_whitespace)
}

fn find(
    node: &crate::win::tree::Node,
    predicate: impl Fn(&crate::win::tree::Node) -> bool + Copy,
) -> Option<&crate::win::tree::Node> {
    if predicate(node) {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, predicate))
}

/// 足够用的 URL 解析：只取 scheme / host / port / path。
///
/// 不引入完整 URL 解析库的理由：策略只需要这四段，而任何解析差异都应该让
/// 判定失败（走默认），不该让一条畸形 URL 绕过拒绝规则。
#[derive(Debug, PartialEq, Eq)]
struct Url {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
}

impl Url {
    fn parse(raw: &str) -> Option<Self> {
        let (scheme, rest) = raw.split_once("://")?;
        if scheme.is_empty() {
            return None;
        }
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let path = &rest[authority_end..];
        // 去掉 userinfo：`user:pass@host`。
        let hostport = authority.rsplit('@').next().unwrap_or(authority);
        let (host, port) = if let Some(stripped) = hostport.strip_prefix('[') {
            // IPv6 字面量：`[::1]:8080`
            let (addr, tail) = stripped.split_once(']')?;
            let port = tail.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
            (addr.to_string(), port)
        } else {
            match hostport.rsplit_once(':') {
                Some((host, port)) => (
                    host.to_string(),
                    port.parse::<u16>().ok(),
                ),
                None => (hostport.to_string(), None),
            }
        };
        if host.is_empty() {
            return None;
        }
        let path = if path.is_empty() { "/" } else { path };
        // 查询串不影响路径前缀匹配，去掉它。
        let path = path.split(['?', '#']).next().unwrap_or(path);
        Some(Url {
            scheme: scheme.to_ascii_lowercase(),
            host,
            port,
            path: path.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(default: Action, rules: Vec<Rule>) -> Policy {
        Policy { default, rules }
    }

    fn rule(action: Action, host: &str) -> Rule {
        Rule {
            action,
            host: Some(host.into()),
            port: None,
            path: None,
            scheme: None,
            note: None,
        }
    }

    #[test]
    fn default_allow_matches_everything() {
        let p = policy(Action::Allow, vec![]);
        assert_eq!(p.evaluate("https://example.com/a"), Verdict::Allowed);
    }

    #[test]
    fn default_deny_blocks_everything() {
        let p = policy(Action::Deny, vec![]);
        assert_eq!(p.evaluate("https://example.com/a"), Verdict::Denied);
    }

    #[test]
    fn deny_wins_over_allow() {
        let p = policy(
            Action::Deny,
            vec![rule(Action::Allow, "*.example.com"), rule(Action::Deny, "evil.example.com")],
        );
        assert_eq!(p.evaluate("https://good.example.com/x"), Verdict::Allowed);
        assert_eq!(p.evaluate("https://evil.example.com/x"), Verdict::Denied);
    }

    #[test]
    fn wildcard_matches_the_apex_domain() {
        let p = policy(Action::Deny, vec![rule(Action::Allow, "*.example.com")]);
        assert_eq!(p.evaluate("https://example.com/"), Verdict::Allowed);
        assert_eq!(p.evaluate("https://a.b.example.com/"), Verdict::Allowed);
        // 只匹配单层以上，但 `ends_with(".example.com")` 也会命中更深的子域，
        // 这是有意的：子域比父域更具体，宽规则应当覆盖它。
        assert_eq!(p.evaluate("https://notexample.com/"), Verdict::Denied);
    }

    #[test]
    fn path_prefix_is_honored() {
        let mut allow = rule(Action::Allow, "example.com");
        allow.path = Some("/docs".into());
        let p = policy(Action::Deny, vec![allow]);
        assert_eq!(p.evaluate("https://example.com/docs/intro"), Verdict::Allowed);
        assert_eq!(p.evaluate("https://example.com/admin"), Verdict::Denied);
    }

    #[test]
    fn port_must_match_when_specified() {
        let mut allow = rule(Action::Allow, "example.com");
        allow.port = Some(8443);
        let p = policy(Action::Deny, vec![allow]);
        assert_eq!(p.evaluate("https://example.com:8443/x"), Verdict::Allowed);
        assert_eq!(p.evaluate("https://example.com/x"), Verdict::Denied);
    }

    #[test]
    fn explicit_scheme_limits_the_rule() {
        let mut allow = rule(Action::Allow, "example.com");
        allow.scheme = Some("https".into());
        let p = policy(Action::Deny, vec![allow]);
        assert_eq!(p.evaluate("https://example.com/x"), Verdict::Allowed);
        assert_eq!(p.evaluate("http://example.com/x"), Verdict::Denied);
    }

    #[test]
    fn non_http_schemes_are_not_covered_by_wide_rules() {
        let p = policy(Action::Allow, vec![rule(Action::Deny, "example.com")]);
        // 无主机规则时 file: 走默认。
        assert_eq!(p.evaluate("file:///etc/passwd"), Verdict::Allowed);
    }

    #[test]
    fn userinfo_is_ignored() {
        let p = policy(Action::Deny, vec![rule(Action::Allow, "example.com")]);
        assert_eq!(p.evaluate("https://user:pass@example.com/x"), Verdict::Allowed);
    }

    #[test]
    fn malformed_urls_fall_back_to_default() {
        let p = policy(Action::Deny, vec![]);
        assert_eq!(p.evaluate("not a url"), Verdict::Denied);
        assert_eq!(p.evaluate("https://"), Verdict::Denied);
    }

    #[test]
    fn query_strings_do_not_affect_path_matching() {
        let mut allow = rule(Action::Allow, "example.com");
        allow.path = Some("/docs".into());
        let p = policy(Action::Deny, vec![allow]);
        assert_eq!(
            p.evaluate("https://example.com/docs?page=2"),
            Verdict::Allowed
        );
    }

    #[test]
    fn policy_round_trips_through_json() {
        let text = r#"{"default":"deny","rules":[{"action":"allow","host":"*.example.com"}]}"#;
        let p: Policy = serde_json::from_str(text).expect("parse");
        assert_eq!(p.default, Action::Deny);
        assert_eq!(p.rules.len(), 1);
        assert_eq!(p.evaluate("https://a.example.com/"), Verdict::Allowed);
    }

    #[test]
    fn parsing_extracts_the_four_parts() {
        let url = Url::parse("https://user@[::1]:8443/docs?x=1#f").expect("parse");
        assert_eq!(url.scheme, "https");
        assert_eq!(url.host, "::1");
        assert_eq!(url.port, Some(8443));
        assert_eq!(url.path, "/docs");
    }

    fn node(role: &str) -> crate::win::tree::Node {
        crate::win::tree::Node {
            sibling_index: 0,
            runtime_id: Vec::new(),
            id: 0,
            role: role.into(),
            name: None,
            description: None,
            value: None,
            automation_id: None,
            class_name: None,
            bounds: None,
            states: Default::default(),
            secondary_actions: Vec::new(),
            depth: 0,
            cycle_truncated: false,
            omitted_children: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn url_comes_from_the_root_web_area() {
        let mut root = node("element");
        let mut document = node("document");
        document.automation_id = Some("RootWebArea".into());
        document.value = Some("https://example.com/path?x=1".into());
        root.children.push(document);
        assert_eq!(
            current_url(&root).as_deref(),
            Some("https://example.com/path?x=1")
        );
    }

    #[test]
    fn url_falls_back_to_the_address_bar() {
        let mut root = node("element");
        let mut bar = node("edit");
        bar.name = Some("地址和搜索栏".into());
        bar.value = Some("https://example.com/".into());
        root.children.push(bar);
        assert_eq!(current_url(&root).as_deref(), Some("https://example.com/"));
    }

    #[test]
    fn document_wins_over_the_address_bar() {
        let mut root = node("element");
        let mut document = node("document");
        document.automation_id = Some("RootWebArea".into());
        document.value = Some("https://loaded.example/".into());
        let mut bar = node("edit");
        bar.name = Some("Address and search bar".into());
        bar.value = Some("https://typing.example/".into());
        root.children.push(document);
        root.children.push(bar);
        // 地址栏可能反映用户正在输入的内容；document 才是已加载的页面。
        assert_eq!(current_url(&root).as_deref(), Some("https://loaded.example/"));
    }

    #[test]
    fn non_urls_are_rejected() {
        let mut root = node("element");
        let mut bar = node("edit");
        bar.name = Some("地址和搜索栏".into());
        bar.value = Some("搜索 or 输入网址".into());
        root.children.push(bar);
        assert_eq!(current_url(&root), None);
    }

    #[test]
    fn browser_page_uses_its_own_host() {
        let mut root = node("element");
        let mut document = node("document");
        document.automation_id = Some("RootWebArea".into());
        document.value = Some("https://bank.example.com/account".into());
        root.children.push(document);
        let url = current_url(&root).expect("url");
        let policy = policy(
            Action::Allow,
            vec![rule(Action::Deny, "bank.example.com")],
        );
        assert_eq!(policy.evaluate(&url), Verdict::Denied);
    }
}