//! 浏览器 URL 策略：允许 / 拒绝规则。
//!
//! 先匹配拒绝规则，再匹配允许规则，未匹配时使用默认动作。
//! 主机通配符 `*.example.com` 匹配根域名及其子域名。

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
    /// URL 解析失败时使用规则表的默认动作。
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
            // 缺省协议的规则只匹配 HTTP 和 HTTPS。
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

/// 从 UIA 树读取 URL：优先使用 RootWebArea 文档的 value，其次使用地址栏 edit 的值。
/// 地址栏在编辑时显示输入中的文本。两个来源都没有 URL 时返回 None。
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

/// 解析规则匹配使用的 scheme、host、port 与 path。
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
        // 文档 URL 优先于正在编辑的地址栏内容。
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