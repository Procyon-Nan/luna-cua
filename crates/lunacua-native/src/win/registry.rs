//! 元素注册表与观察世代。
//!
//! 这是 luna-cua 相对 Sky 的核心改进点。Sky 的 `element_index` 只做三重
//! 运行时校验（runtime ID / 进程 / 父节点），回答「这个元素还是那个元素吗」，
//! 但回答不了「你基于的观察还有效吗」——列表滚动后同一个按钮的 RuntimeId
//! 与父节点都不变，对应的数据行却变了。
//!
//! 本模块把「基于哪次观察」变成服务端可校验的参数：
//!
//! - 每次观察生成一个新的 `ObservationId`
//! - 元素 id 绑定到产生它的那次观察
//! - 动作必须携带 `ObservationId`，且必须匹配该窗口的最新观察
//! - helper 进程重启时整个注册表作废

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::win::tree::Node;
use crate::win::window::{Rect, WindowId};

/// 一次观察的标识。单调递增，进程内唯一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObservationId(pub u128);

impl std::fmt::Display for ObservationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "obs-{}", self.0)
    }
}

/// 注册表里的一个元素。
#[derive(Debug, Clone)]
pub struct ElementEntry {
    pub id: u64,
    /// 从根到该节点的子索引路径，用于动作时重新解析真实元素。
    pub path: Vec<usize>,
    pub runtime_id: Vec<i32>,
}

/// 一次观察的完整记录。
#[derive(Clone)]
pub struct Observation {
    pub id: ObservationId,
    pub window: WindowId,
    /// 观察时的窗口边界。动作前比对，变了就拒绝。
    pub window_bounds: Rect,
    pub elements: HashMap<u64, ElementEntry>,
    /// 这次观察产出的截图及其坐标转换参数。`click` / `scroll` / `drag` 带上 `screenshotId`
    /// 时校验它，确保坐标来自那张截图而不是自己估的。
    pub screenshot: Option<RecordedScreenshot>,
    /// 浏览器窗口在这次观察时的当前 URL。非浏览器窗口为 `None`。
    pub url: Option<String>,
    pub keyboard: Option<crate::win::tree::KeyboardFocus>,
    invalidated: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct RecordedScreenshot {
    pub id: String,
    pub source: Rect,
    pub width: u32,
    pub height: u32,
}

impl RecordedScreenshot {
    /// 取编码图像像素中心在物理屏幕中的落点。
    pub fn screen_point(&self, x: i32, y: i32) -> Result<(i32, i32)> {
        let scale = |pixel: i32, size: u32, origin: i32, span: i32| -> Option<i32> {
            if pixel < 0 || pixel as u32 >= size || span <= 0 { return None; }
            let offset = (2 * i64::from(pixel) + 1) * i64::from(span) / (2 * i64::from(size));
            i32::try_from(i64::from(origin) + offset).ok()
        };
        scale(x, self.width, self.source.x, self.source.width)
            .zip(scale(y, self.height, self.source.y, self.source.height))
            .ok_or_else(|| Error::InvalidParams {
                detail: format!("({x}, {y}) is outside screenshot bounds ({} x {})", self.width, self.height),
            })
    }
}

/// 元素与观察的注册表。
pub struct Registry {
    epoch: u64,
    next_observation: u64,
    first_in_turn: u64,
    /// 每个窗口的最新观察。
    latest: HashMap<WindowId, ObservationId>,
    observations: HashMap<ObservationId, Observation>,

}

impl Registry {
    /// 新建注册表。`epoch` 是 helper 的进程世代；每次启动都不同。
    pub fn new(epoch: u64) -> Self {
        Registry {
            epoch,
            next_observation: 1,
            first_in_turn: 1,
            latest: HashMap::new(),
            observations: HashMap::new(),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// 记录一次观察看到的浏览器 URL。
    pub fn record_url(&mut self, observation: ObservationId, url: Option<String>) {
        if let Some(record) = self.observations.get_mut(&observation) {
            record.url = url;
        }
    }

    pub fn record_keyboard(&mut self, observation: ObservationId, focus: crate::win::tree::KeyboardFocus) {
        if let Some(record) = self.observations.get_mut(&observation) { record.keyboard = Some(focus); }
    }

    /// 记录一次观察产出的截图 id。
    pub fn record_screenshot(&mut self, observation: ObservationId, shot: RecordedScreenshot) {
        if let Some(record) = self.observations.get_mut(&observation) {
            record.screenshot = Some(shot);
        }
    }

    /// 仅返回这次观察实际产出的图像。
    pub fn screenshot(&self, observation: ObservationId, id: &str) -> Result<&RecordedScreenshot> {
        self.observations.get(&observation)
            .and_then(|record| record.screenshot.as_ref())
            .filter(|shot| shot.id == id)
            .ok_or(Error::ElementStale {
                element: 0, reason: "the screenshot does not belong to this observation",
            })
    }

    pub fn record_observation(
        &mut self,
        window: WindowId,
        window_bounds: Rect,
        root: Option<&Node>,
    ) -> ObservationId {
        let serial = self.next_observation;
        self.next_observation += 1;
        let id = ObservationId(u128::from(self.epoch) << 64 | u128::from(serial));
        let mut elements = HashMap::new();
        fn collect(node: &Node, path: &mut Vec<usize>, out: &mut HashMap<u64, ElementEntry>) {
            // 注册所有有角色的节点，包括没有边界框的（窗口根、自绘容器）。
            // 只注册有边界的会让树里可见的 id 查不到，报出误导性的
            //「元素未观察」——它确实被观察了，只是不能换算成坐标。
            if !node.role.is_empty() {
                out.insert(
                    node.id,
                    ElementEntry {
                        id: node.id,
                        path: path.clone(),
                        runtime_id: node.runtime_id.clone(),
                    },
                );
            }
            for child in &node.children {
                path.push(child.sibling_index);
                collect(child, path, out);
                path.pop();
            }
        }
        if let Some(root) = root { collect(root, &mut Vec::new(), &mut elements); }
        let observation = Observation {
            id,
            window,
            window_bounds,
            elements,
            invalidated: None,
            screenshot: None,
            url: None,
            keyboard: None,
        };
        self.observations.insert(id, observation);
        if let Some(previous) = self.latest.insert(window, id) {
            self.observations.remove(&previous);
        }
        id
    }

    /// 让某次观察失效。
    pub fn invalidate(&mut self, id: ObservationId, reason: &'static str) {
        if let Some(record) = self.observations.get_mut(&id) {
            record.invalidated = Some(reason);
        }
    }

    /// 这次观察是否曾被记录过（即使已过期）。
    pub fn was_recorded(&self, id: ObservationId) -> bool {
        id.0 >> 64 == u128::from(self.epoch)
            && (self.first_in_turn..self.next_observation).contains(&(id.0 as u64))
    }

    /// 按观察 id 取记录，不校验它是否为最新。供 `prepare` 前置解析窗口。
    pub fn latest_for_observation(&self, id: ObservationId) -> Option<&Observation> {
        self.observations.get(&id)
    }

    /// 每个窗口只保留最新一条观察，旧引用与其他窗口的引用均无法通过校验。
    pub fn validate(&self, window: WindowId, observation: ObservationId) -> Result<&Observation> {
        let record = self.observations.get(&observation)
            .filter(|o| o.window == window)
            .ok_or(Error::ObservationInvalidated { reason: "no current observation for this window" })?;
        match record.invalidated {
            Some(reason) => Err(Error::ObservationInvalidated { reason }),
            None => Ok(record),
        }
    }

    /// 在给定观察里查元素。
    pub fn element(&self, observation: ObservationId, element: u64) -> Result<&ElementEntry> {
        self.observations
            .get(&observation)
            .and_then(|o| o.elements.get(&element))
            .ok_or(Error::ElementNotObserved { element })
    }

    pub fn clear(&mut self) {
        self.first_in_turn = self.next_observation;
        self.latest.clear();
        self.observations.clear();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::tree::NodeStates;

    fn node(id: u64, sibling_index: usize, children: Vec<Node>) -> Node {
        Node {
            id, sibling_index, runtime_id: vec![0, id as i32], role: "button".into(), name: None,
            description: None, value: None, automation_id: None, class_name: None,
            bounds: None, states: NodeStates::default(), secondary_actions: vec![],
            depth: 0, cycle_truncated: false, omitted_children: None, children,
        }
    }

    #[test]
    fn resized_image_maps_pixel_centres_into_negative_screen_origin() {
        let shot = RecordedScreenshot {
            id: "a".to_owned(), source: Rect { x: -1000, y: 205, width: 601, height: 400 },
            width: 300, height: 200,
        };
        assert_eq!(shot.screen_point(0, 0).unwrap(), (-999, 206));
        assert_eq!(shot.screen_point(299, 199).unwrap(), (-401, 604));
        for (x, y) in [(-1, 0), (0, -1), (300, 0), (0, 200)] {
            assert!(matches!(shot.screen_point(x, y), Err(Error::InvalidParams { .. })));
        }
    }

    #[test]
    fn element_paths_keep_raw_indices_and_observations_expire() {
        let window = WindowId { hwnd: 3, pid: 9 };
        let bounds = Rect { x: 0, y: 0, width: 600, height: 300 };
        let tree = node(1, 0, vec![node(7, 4, vec![node(8, 12, vec![])])]);
        let mut first = Registry::new(44);
        let obs = first.record_observation(window, bounds, Some(&tree));
        assert_eq!(first.element(obs, 8).unwrap().path, [4, 12]);
        let next = first.record_observation(window, bounds, Some(&tree));
        assert!(first.was_recorded(obs));
        assert!(first.validate(window, obs).is_err());
        first.invalidate(next, "consumed");
        assert!(first.validate(window, next).is_err());
        let mut second = Registry::new(45);
        second.record_observation(window, bounds, Some(&tree));
        assert!(second.validate(window, obs).is_err(), "helper restarted");
        first.clear();
        assert!(!first.was_recorded(obs));
        let fresh = first.record_observation(window, bounds, Some(&tree));
        assert_ne!(fresh, obs);
        assert!(first.validate(window, obs).is_err(), "old turn");
    }
}
