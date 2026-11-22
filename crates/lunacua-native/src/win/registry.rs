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
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};
use crate::win::tree::Node;
use crate::win::window::{Rect, WindowId};

/// 一次观察的标识。单调递增，进程内唯一。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObservationId(pub u64);

impl std::fmt::Display for ObservationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "obs-{}", self.0)
    }
}

/// 注册表里的一个元素。
#[derive(Debug, Clone)]
pub struct ElementEntry {
    pub id: u64,
    pub role: String,
    pub name: Option<String>,
    pub automation_id: Option<String>,
    pub bounds: Option<Rect>,
    /// 从根到该节点的子索引路径，用于动作时重新解析真实元素。
    pub path: Vec<usize>,
}

/// 一次观察的完整记录。
#[derive(Debug, Clone)]
pub struct Observation {
    pub id: ObservationId,
    pub window: WindowId,
    /// 观察时的窗口边界。动作前比对，变了就拒绝。
    pub window_bounds: Rect,
    /// 观察时的前台窗口。用于检测用户是否切走了。
    pub foreground: isize,
    pub elements: HashMap<u64, ElementEntry>,
    /// 元素身份集合，用于界面改动检测。
    pub identities: std::collections::HashSet<(String, String)>,
    /// 这次观察产出的截图 id。`click` / `scroll` / `drag` 带上 `screenshotId`
    /// 时校验它，确保坐标来自那张截图而不是自己估的。
    pub screenshot: Option<String>,
    /// 浏览器窗口在这次观察时的当前 URL。非浏览器窗口为 `None`。
    pub url: Option<String>,
}

/// 元素与观察的注册表。
pub struct Registry {
    epoch: u64,
    next_observation: AtomicU64,
    /// 每个窗口的最新观察。
    latest: HashMap<WindowId, ObservationId>,
    observations: HashMap<ObservationId, Observation>,
    /// 观察是否已被失效（窗口变化、用户改动界面等）。
    invalidated: HashMap<ObservationId, &'static str>,
    /// 被更新的观察取代掉的 id。只保留 id 本身，用于给出准确错误：
    /// 「被新一次观察取代」和「从来不存在」是两件不同的事，前者不需要
    /// 怀疑 helper 出了问题。
    superseded: std::collections::HashSet<ObservationId>,
}

impl Registry {
    /// 新建注册表。`epoch` 是 helper 的进程世代；每次启动都不同。
    pub fn new(epoch: u64) -> Self {
        Registry {
            epoch,
            next_observation: AtomicU64::new(1),
            latest: HashMap::new(),
            observations: HashMap::new(),
            invalidated: HashMap::new(),
            superseded: std::collections::HashSet::new(),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// 登记一次新的观察。
    /// 记录一次观察看到的浏览器 URL。
    pub fn record_url(&mut self, observation: ObservationId, url: Option<String>) {
        if let Some(record) = self.observations.get_mut(&observation) {
            record.url = url;
        }
    }

    /// 记录一次观察产出的截图 id。
    pub fn record_screenshot(&mut self, observation: ObservationId, id: &str) {
        if let Some(record) = self.observations.get_mut(&observation) {
            record.screenshot = Some(id.to_string());
        }
    }

    /// 校验请求里带的 `screenshotId` 属于该观察。
    ///
    /// 缺失时放行（调用方可能是按元素操作的，不需要截图）；给了但与该观察
    /// 产出的截图不符时必须拒绝——否则坐标可能来自一张过期或别处的截图。
    pub fn validate_screenshot(&self, observation: ObservationId, id: Option<&str>) -> Result<()> {
        let Some(requested) = id else {
            return Ok(());
        };
        let record = self
            .observations
            .get(&observation)
            .ok_or(Error::ObservationInvalidated {
                reason: "the observation is no longer recorded",
            })?;
        match record.screenshot.as_deref() {
            Some(actual) if actual == requested => Ok(()),
            Some(_) => Err(Error::ElementStale {
                element: 0,
                reason: "the screenshot id does not belong to this observation",
            }),
            None => Err(Error::ElementStale {
                element: 0,
                reason: "this observation produced no screenshot",
            }),
        }
    }

    pub fn record_observation(
        &mut self,
        window: WindowId,
        window_bounds: Rect,
        foreground: isize,
        root: &Node,
    ) -> ObservationId {
        let id = ObservationId(self.next_observation.fetch_add(1, Ordering::Relaxed));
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
                        role: node.role.clone(),
                        name: node.name.clone(),
                        automation_id: node.automation_id.clone(),
                        bounds: node.bounds,
                        path: path.clone(),
                    },
                );
            }
            for (i, child) in node.children.iter().enumerate() {
                path.push(i);
                collect(child, path, out);
                path.pop();
            }
        }
        collect(root, &mut Vec::new(), &mut elements);
        let observation = Observation {
            id,
            window,
            window_bounds,
            foreground,
            elements,
            identities: crate::win::tree::identity_set(root),
            screenshot: None,
            url: None,
        };
        self.observations.insert(id, observation);
        if let Some(previous) = self.latest.insert(window, id) {
            self.superseded.insert(previous);
        }
        id
    }

    /// 让某次观察失效。
    pub fn invalidate(&mut self, id: ObservationId, reason: &'static str) {
        self.invalidated.insert(id, reason);
    }

    /// 这次观察是否曾被记录过（即使已过期）。
    pub fn was_recorded(&self, id: ObservationId) -> bool {
        self.observations.contains_key(&id) || self.superseded.contains(&id)
    }

    /// 按观察 id 取记录，不校验它是否为最新。供 `prepare` 前置解析窗口。
    pub fn latest_for_observation(&self, id: ObservationId) -> Option<&Observation> {
        self.observations.get(&id)
    }

    /// 取某窗口的最新观察。
    pub fn latest_for(&self, window: WindowId) -> Option<&Observation> {
        let id = self.latest.get(&window)?;
        self.observations.get(id)
    }

    /// 校验一次动作是否被允许：`observation_id` 必须是该窗口的最新观察，
    /// 且该观察未被失效。
    pub fn validate(&self, window: WindowId, observation: ObservationId) -> Result<&Observation> {
        let latest = self.latest.get(&window).copied().ok_or(
            Error::ObservationInvalidated {
                reason: "no observation has been recorded for this window",
            },
        )?;
        if latest != observation {
            return Err(Error::ObservationInvalidated {
                reason: "the observation is not the latest one for this window",
            });
        }
        if let Some(reason) = self.invalidated.get(&observation) {
            return Err(Error::ObservationInvalidated { reason });
        }
        self.observations
            .get(&observation)
            .ok_or(Error::ObservationInvalidated {
                reason: "the observation does not exist",
            })
    }

    /// 该观察是否仍是它所属窗口的最新观察。
    pub fn latest_matches(&self, observation: ObservationId) -> bool {
        self.observations
            .get(&observation)
            .and_then(|o| self.latest.get(&o.window))
            .is_some_and(|latest| *latest == observation)
            && !self.invalidated.contains_key(&observation)
    }

    /// 在给定观察里查元素。
    pub fn element(&self, observation: ObservationId, element: u64) -> Result<&ElementEntry> {
        self.observations
            .get(&observation)
            .and_then(|o| o.elements.get(&element))
            .ok_or(Error::ElementNotObserved { element })
    }

    /// 删除过期的观察，只保留每个窗口的最新一条。
    ///
    /// 不做这一步会让注册表随观察次数无限增长——每次 `computer_observe`
    /// 都插入一整棵树的元素条目。
    pub fn prune(&mut self) {
        let keep: std::collections::HashSet<ObservationId> = self.latest.values().copied().collect();
        let dropped: Vec<ObservationId> = self
            .observations
            .keys()
            .copied()
            .filter(|id| !keep.contains(id))
            .collect();
        for id in dropped {
            self.observations.remove(&id);
            self.invalidated.remove(&id);
        }
        // 「被取代」的 id 只用于错误分类，不需要永久保留。
        // 超过 256 条时丢弃最早的一半，避免长会话里的无界增长。
        if self.superseded.len() > 256 {
            let mut ids: Vec<ObservationId> = self.superseded.iter().copied().collect();
            ids.sort_by_key(|id| id.0);
            for id in ids.drain(..ids.len() / 2) {
                self.superseded.remove(&id);
            }
        }
    }

    pub fn observation_count(&self) -> usize {
        self.observations.len()
    }
}