//! 通过 UIA 树指纹比较两次观察：节点数和最大深度、(role, name) 集合，以及含 value 的集合。

use std::collections::HashSet;

use crate::win::tree::{flatten, Node};

/// 一次观察的内容指纹。
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// 节点的角色与名称。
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
    /// 删除、值和结构变化使用 [`Snapshot::changed`] 检查。
    pub fn new_identities(&self, later: &Snapshot) -> Vec<(String, String)> {
        later
            .identities
            .difference(&self.identities)
            .cloned()
            .collect()
    }

    /// 内容是否发生了变化。
    ///
    /// 先比较节点数与最大深度，再比较身份集合及带值的集合。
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