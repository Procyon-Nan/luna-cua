//! 界面改动检测：判定「自上次观察以来，目标窗口的内容是否变了」。
//!
//! Sky 的机制是**已知元素集合比对**（反汇编位置 `0xa8861`，见
//! `doc/01-reference/sky-helper-internals.md` 2.2.1 节）：`get_window_state`
//! 时把每个节点的 (role, name) 键填进一个集合，之后重读当前树，只要有元素
//! 不在集合里就判定用户改动了界面。它不用 `SetWinEventHook`，也不用
//! 输入钩子——那两种做法都有「后台进程看不到前台输入」和「钩子被 UIPI 拦」
//! 的缺陷。
//!
//! 本模块沿用这个机制，并补上 Sky 缺的两类比较：
//!
//! - **Value 快照**：文本框里的内容改了，role 与 name 都没变，集合比对看不见。
//! - **结构形状**：元素数量与嵌套深度变了，但名字重合度高时集合比对只给出
//!   「没有新元素」，会漏掉删除。
//!
//! 三者合起来构成三层判据，任一层不一致都判定为「内容已变」。

use std::collections::HashSet;

use crate::win::tree::{flatten, Node};

/// 一次观察的内容指纹。
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// (role, name) 集合。Sky 的判据。
    pub identities: HashSet<(String, String)>,
    /// (role, name, value) 集合。补上「名字没变但值变了」。
    pub valued: HashSet<(String, String, String)>,
    /// (节点数, 最大深度) 形状。
    pub shape: (usize, usize),
}

impl Snapshot {
    pub fn of(root: &Node) -> Self {
        let nodes = flatten(root);
        let identities = nodes
            .iter()
            .filter(|n| !n.role.is_empty())
            .map(|n| (n.role.clone(), n.name.clone().unwrap_or_default()))
            .collect();
        let valued = nodes
            .iter()
            .filter(|n| !n.role.is_empty())
            .map(|n| {
                (
                    n.role.clone(),
                    n.name.clone().unwrap_or_default(),
                    n.value.clone().unwrap_or_default(),
                )
            })
            .collect();
        let max_depth = nodes.iter().map(|n| n.depth).max().unwrap_or(0);
        Snapshot {
            identities,
            valued,
            shape: (nodes.len(), max_depth),
        }
    }

    /// 与另一份指纹比较，返回**新增**元素的身份。
    ///
    /// 只报新增不报删除：删除是「用户关掉了什么」，新增才是「界面上多出了
    /// 模型不知道的东西」。返回空集合并不能证明界面没变——还要看
    /// [`Snapshot::changed`]。
    pub fn new_identities(&self, later: &Snapshot) -> Vec<(String, String)> {
        later
            .identities
            .difference(&self.identities)
            .cloned()
            .collect()
    }

    /// 内容是否发生了变化。
    ///
    /// 三层的顺序按成本从低到高：形状先用一次比较排除绝大多数「还在加载」的
    /// 中间态，再比身份集合，最后比带值的集合。
    pub fn changed(&self, later: &Snapshot) -> bool {
        if self.shape != later.shape {
            return true;
        }
        if self.identities != later.identities {
            return true;
        }
        self.valued != later.valued
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tree::{Node, NodeStates};

    fn node(role: &str, name: Option<&str>, value: Option<&str>, children: Vec<Node>) -> Node {
        Node {
            sibling_index: 0,
            runtime_id: Vec::new(),
            id: 0,
            role: role.into(),
            name: name.map(Into::into),
            description: None,
            value: value.map(Into::into),
            automation_id: None,
            class_name: None,
            bounds: None,
            states: NodeStates::default(),
            secondary_actions: Vec::new(),
            depth: 0,
            cycle_truncated: false,
            omitted_children: None,
            children,
        }
    }

    #[test]
    fn identical_trees_are_unchanged() {
        let a = node("window", Some("Doc"), None, vec![node("text", Some("hello"), None, vec![])]);
        let b = node("window", Some("Doc"), None, vec![node("text", Some("hello"), None, vec![])]);
        assert!(!Snapshot::of(&a).changed(&Snapshot::of(&b)));
    }

    #[test]
    fn value_change_is_detected() {
        // 这是集合比对看不见的那一类：role 与 name 都没变。
        let a = node("edit", None, Some(""), vec![]);
        let b = node("edit", None, Some("typed"), vec![]);
        assert!(Snapshot::of(&a).changed(&Snapshot::of(&b)));
    }

    #[test]
    fn removal_is_detected_by_shape() {
        let a = node("group", None, None, vec![node("button", Some("OK"), None, vec![])]);
        let b = node("group", None, None, vec![]);
        assert!(Snapshot::of(&a).changed(&Snapshot::of(&b)));
    }

    #[test]
    fn new_element_is_reported() {
        let a = node("group", None, None, vec![node("button", Some("OK"), None, vec![])]);
        let b = node(
            "group",
            None,
            None,
            vec![
                node("button", Some("OK"), None, vec![]),
                node("text", Some("Saved"), None, vec![]),
            ],
        );
        let new = Snapshot::of(&a).new_identities(&Snapshot::of(&b));
        assert_eq!(new, vec![("text".to_string(), "Saved".to_string())]);
    }
}