//! UI Automation 树：遍历、压缩、格式化。
//!
//! 这是整个执行器里最贵的操作，也是风险最高的一处。本机实测的两条硬约束：
//!
//! 1. **`CacheRequest` 会把懒加载的树实体化**。某 `Chrome_WidgetWin_1` 窗口用
//!    逐节点 Walker 得到 11 个节点、2.4 秒；开启 CacheRequest 后遍历出 1980 个
//!    节点、耗时 182 秒。因此必须先限深度与节点数，再开缓存。
//! 2. **UIA 可能被挂住的 provider 拖死**，不返回也不抛异常。所有 UIA 调用必须
//!    由上层用线程与超时隔离。
//!
//! 压缩规则取自对 Sky 二进制 `0x1bcd5` 的反汇编：
//!
//! - `max_depth = 199`（顶层传 0，所以是根 + 199 层）
//! - 子节点三级处理（`0x1d575` / `0x1d7be`）：
//!   - `<= 100` 直接产出
//!   - `101..=498` 且父节点有边界框时，先丢弃四边都被父矩形包住的子节点
//!   - `>= 499` 整层折叠成 `(truncated: child_limit, omitted <n> children)`
//! - 祖先链环检测（`0x1d55e`）
//!
//! node 行格式取自 `0x1e98c`，见 [`format_node`]。

use std::collections::HashSet;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Variant::{VARIANT, VT_BOOL, VT_I4};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Variant::{VariantClear, VariantToStringAlloc};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationScrollPattern, IUIAutomationValuePattern,
    TreeScope, TreeScope_Children, TreeScope_Element, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ExpandCollapsePatternId,
    IUIAutomationTextPattern, TreeScope_Descendants, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_IsTextPatternAvailablePropertyId, UIA_NamePropertyId,
    UIA_PROPERTY_ID, UIA_ScrollPatternId, UIA_TextPatternId, UIA_ValuePatternId,
    UIA_ValueValuePropertyId,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};

use crate::error::{Error, Result};
use crate::win::window::Rect;

/// 遍历上限。默认值取自 Sky 二进制的实参。
pub const DEFAULT_MAX_DEPTH: usize = 199;
pub const DEFAULT_CHILD_LIMIT: usize = 499;
/// 子节点超过这个数就先做边界框去重（`0x1d575 cmp r12d, 0x65`）。
const DEDUPE_THRESHOLD: usize = 100;

/// 文档全文的字符上限。`TextPattern::GetText` 的实参是「最大字符数」，
/// 超过时 provider 会截断。64 KiB 与树预算同级。
const DOCUMENT_TEXT_LIMIT: i32 = 64 * 1024;
/// 选中文本的字符上限。选区通常远小于此，上限只用于防御超大选区。
const SELECTED_TEXT_LIMIT: i32 = 16 * 1024;

/// Host-only evidence: the strings establish both caret position and the text it would replace.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyboardFocus {
    pub runtime_id: Vec<i32>,
    pub edit: Option<EditSelection>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct EditSelection {
    pub before: Vec<u16>,
    pub selected: Vec<u16>,
    pub after: Vec<u16>,
    pub writable: bool,
}

/// 带文本信息的快照。
pub struct TextSnapshot {
    pub root: Node,
    pub focused: Option<(String, String)>,
    pub document_text: Option<String>,
    pub selected_text: Option<String>,
    /// 选区里的元素身份（role, name）。
    ///
    /// Sky 的 `AccessibilityState` 里有 `selected_elements: Array<string>`；
    /// 对多选控件（列表、表格、缩略图视图）来说，「选中了什么」是元素集合
    /// 而不是字符串，`selected_text` 拿不到这些。这里取每个选中范围所属的
    /// 那个元素。
    pub selected_elements: Vec<(String, String)>,
}

/// 滚动方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// 一个无障碍节点。
#[derive(Debug, Clone)]
pub struct Node {
    /// UIA 原始兄弟序号和观察时的身份；展示层可过滤掉前面的兄弟。
    pub sibling_index: usize,
    pub runtime_id: Vec<i32>,
    pub id: u64,
    pub role: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
    pub automation_id: Option<String>,
    pub class_name: Option<String>,
    pub bounds: Option<Rect>,
    pub states: NodeStates,
    pub secondary_actions: Vec<String>,
    pub depth: usize,
    pub cycle_truncated: bool,
    pub omitted_children: Option<usize>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, Default)]
pub struct NodeStates {
    pub enabled: bool,
    pub offscreen: bool,
    pub expandable: bool,
    /// 0 = collapsed, 1 = expanded, 2 = partially expanded, -1 = 无该模式
    pub expand_state: i32,
    pub settable: bool,
    /// 0 = string, 1 = float
    pub settable_kind: i32,
    /// 0 = 无, 1 = on, 2 = off, 3 = indeterminate
    pub toggle: u8,
}

impl NodeStates {
    /// 状态串，顺序与 Sky 的格式化器一致。
    pub fn describe(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.enabled {
            out.push("disabled");
        }
        match self.expand_state {
            0 if self.expandable => out.push("collapsed"),
            1 => out.push("expanded"),
            2 => out.push("partially expanded"),
            _ => {}
        }
        if self.settable {
            out.push(match self.settable_kind {
                0 => "settable, string",
                1 => "settable, float",
                _ => "settable",
            });
        }
        match self.toggle {
            1 => out.push("on"),
            2 => out.push("off"),
            3 => out.push("indeterminate"),
            _ => {}
        }
        out
    }
}

/// UIA 会话。持有 COM 对象，必须在同一个 STA 线程上创建与使用。
pub struct Session {
    automation: IUIAutomation,
}

fn role_name(control_type: i32) -> &'static str {
    match control_type {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combo box",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "list item",
        50008 => "list",
        50009 => "menu",
        50010 => "menu bar",
        50011 => "menu item",
        50012 => "progress bar",
        50013 => "radio button",
        50014 => "scroll bar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "status bar",
        50018 => "tab",
        50019 => "tab item",
        50020 => "text",
        50021 => "toolbar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "tree item",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "data grid",
        50029 => "data item",
        50030 => "document",
        50031 => "split button",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "header item",
        50036 => "table",
        50037 => "title bar",
        50038 => "separator",
        50039 => "semantic zoom",
        50040 => "app bar",
        _ => "element",
    }
}

impl Session {
    /// 在当前线程初始化 COM（STA）并创建 UIA 客户端。
    ///
    /// 每个使用 UIA 的线程都必须自己调用。
    pub fn new() -> Result<Self> {
        // SAFETY: 只影响当前线程的 COM 模型。
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL)
                .map_err(|e| Error::HResult {
                    call: "CoCreateInstance(CUIAutomation)",
                    hr: e.code().0,
                })?;
            Ok(Session { automation })
        }
    }

    fn true_condition(&self) -> Result<windows::Win32::UI::Accessibility::IUIAutomationCondition> {
        // SAFETY: COM 调用。
        unsafe {
            self.automation
                .CreateTrueCondition()
                .map_err(|e| Error::HResult {
                    call: "CreateTrueCondition",
                    hr: e.code().0,
                })
        }
    }

    fn cache_request(&self) -> Result<IUIAutomationCacheRequest> {
        // SAFETY: COM 调用。
        unsafe {
            let req = self
                .automation
                .CreateCacheRequest()
                .map_err(|e| Error::HResult {
                    call: "CreateCacheRequest",
                    hr: e.code().0,
                })?;
            for prop in [
                UIA_NamePropertyId,
                UIA_AutomationIdPropertyId,
                UIA_ClassNamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_ValueValuePropertyId,
                UIA_ExpandCollapseExpandCollapseStatePropertyId,
            ] {
                let _ = req.AddProperty(prop);
            }
            let _ = req.SetTreeScope(TreeScope(TreeScope_Children.0 | TreeScope_Element.0));
            Ok(req)
        }
    }

    /// 读取窗口根元素。
    pub fn window_root(&self, hwnd: HWND) -> Result<IUIAutomationElement> {
        // SAFETY: COM 调用；hwnd 由调用方保证有效。
        unsafe {
            self.automation
                .ElementFromHandle(hwnd)
                .map_err(|e| Error::HResult {
                    call: "ElementFromHandle",
                    hr: e.code().0,
                })
        }
    }

    /// 遍历窗口的无障碍树。
    pub fn snapshot(&self, hwnd: HWND, max_depth: usize, child_limit: usize) -> Result<Node> {
        let root = self.window_root(hwnd)?;
        let cache = self.cache_request()?;
        let mut next_id: u64 = 0;
        let mut ancestors: HashSet<Vec<i32>> = HashSet::new();
        let mut node = self.walk(
            &root,
            &cache,
            0,
            max_depth,
            child_limit,
            &mut next_id,
            &mut ancestors,
        )?;
        node.depth = 0;
        Ok(node)
    }

    /// 一次快照附带文本信息：文档全文、选中的文本、焦点元素的身份。
    ///
    /// 这三项与树分开读取，因为它们的成本结构不同：树是一次 `FindAllBuildCache`
    /// 批量拿到的，文本要走 `TextPattern` 单次同步调用，在大型文档上会慢一个
    /// 数量级。默认不读，调用方显式要求时才读。
    pub fn snapshot_with_text(&self, hwnd: HWND, max_depth: usize, child_limit: usize) -> Result<TextSnapshot> {
        let root = self.window_root(hwnd)?;
        let cache = self.cache_request()?;
        let mut next_id: u64 = 0;
        let mut ancestors: HashSet<Vec<i32>> = HashSet::new();
        let mut node = self.walk(
            &root,
            &cache,
            0,
            max_depth,
            child_limit,
            &mut next_id,
            &mut ancestors,
        )?;
        node.depth = 0;

        let focused = self.focused_element_identity();
        let (document_text, selected_text, mut selected_elements) = self.text_of(&root);
        // TextPattern 拿不到选区时退回 SelectionItemPattern：多选控件只有后者。
        if selected_elements.is_empty() {
            selected_elements = self.selection_by_item(&root);
        }
        Ok(TextSnapshot {
            root: node,
            focused,
            document_text,
            selected_text,
            selected_elements,
        })
    }

    /// 找树的第一个支持 `TextPattern` 的后代元素。
    ///
    /// 用 `FindFirst` 加 `CreatePropertyCondition` 而不是自己遍历：UIA 的
    /// 搜索是 provider 侧实现的，比把所有子节点拉到本地再逐个试 pattern
    /// 快一个数量级。
    unsafe fn find_text_owner(&self, root: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        let condition = self
            .automation
            .CreatePropertyCondition(
                UIA_IsTextPatternAvailablePropertyId,
                &VARIANT::from(true),
            )
            .ok()?;
        root.FindFirst(TreeScope_Descendants, &condition).ok()
    }

    /// 焦点元素的 (role, name)。树上没法标出「哪个节点有焦点」——UIA 的
    /// `HasKeyboardFocus` 不在我们缓存的属性集里，且名称字符串跨进程读取
    /// 比在这里多读一次焦点元素便宜不了多少。
    fn focused_element_identity(&self) -> Option<(String, String)> {
        // SAFETY: COM 调用；失败时只是没有焦点信息。
        unsafe {
            let element = self.automation.GetFocusedElement().ok()?;
            let role = role_name(element.CurrentControlType().map(|v| v.0).unwrap_or(0));
            let name = element
                .CurrentName()
                .map(|b| b.to_string())
                .unwrap_or_default();
            Some((role.to_string(), name))
        }
    }

    pub fn keyboard_focus(&self, hwnd: HWND) -> Option<KeyboardFocus> {
        use windows::Win32::UI::Accessibility::{
            IUIAutomationTextRange, TextPatternRangeEndpoint_End as End, TextPatternRangeEndpoint_Start as Start,
            UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_EditControlTypeId, UIA_HyperlinkControlTypeId,
            UIA_IsReadOnlyAttributeId, UIA_RadioButtonControlTypeId,
        };
        unsafe {
            let root = self.window_root(hwnd).ok()?;
            let element = self.automation.GetFocusedElement().ok()?;
            let walker = self.automation.RawViewWalker().ok()?;
            let mut node = element.clone();
            let mut depth = 0;
            while !self.automation.CompareElements(&node, &root).ok()?.as_bool() {
                if depth >= DEFAULT_MAX_DEPTH { return None; }
                node = walker.GetParentElement(&node).ok()?;
                depth += 1;
            }
            if !element.CurrentIsEnabled().ok()?.as_bool() || element.CurrentIsPassword().ok()?.as_bool() {
                return None;
            }
            let runtime_id = element_runtime_id(&element);
            if runtime_id.is_empty() { return None; }
            let edit = if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                let ranges = pattern.GetSelection().ok()?;
                if ranges.Length().ok()? != 1 { return None; }
                let range = ranges.GetElement(0).ok()?;
                let doc = pattern.DocumentRange().ok()?;
                let before = doc.Clone().ok()?;
                before.MoveEndpointByRange(End, &range, Start).ok()?;
                let after = doc.Clone().ok()?;
                after.MoveEndpointByRange(Start, &range, End).ok()?;
                // Reject truncation: two different carets beyond the limit must never compare equal.
                let read = |r: &IUIAutomationTextRange| {
                    let text = r.GetText(DOCUMENT_TEXT_LIMIT + 1).ok()?;
                    (text.len() <= DOCUMENT_TEXT_LIMIT as usize).then(|| text.to_vec())
                };
                let writable = range.GetAttributeValue(UIA_IsReadOnlyAttributeId).ok().and_then(|mut value| {
                    let readonly = variant_bool(&value);
                    let _ = VariantClear(&mut value);
                    readonly
                }) == Some(false);
                let mut edit = EditSelection { before: read(&before)?, selected: read(&range)?, after: read(&after)?, writable };
                // Chrome can expose text outside an empty edit as the tail of DocumentRange.
                // Only a collapsed caret at the start of a confirmed empty value has no tail.
                if edit.writable && edit.before.is_empty() && edit.selected.is_empty() && !edit.after.is_empty()
                    && element.CurrentControlType().ok()? == UIA_EditControlTypeId
                    && element.CurrentFrameworkId().is_ok_and(|id| id == "Chrome")
                    && range.CompareEndpoints(Start, &range, End).ok()? == 0
                    && range.CompareEndpoints(Start, &doc, Start).ok()? == 0
                    && matches!(self.current_value(&element), Ok(None))
                {
                    edit.after.clear();
                }
                Some(edit)
            } else {
                // These single controls have no editable caret or independent list selection.
                if ![UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_RadioButtonControlTypeId, UIA_HyperlinkControlTypeId]
                    .contains(&element.CurrentControlType().ok()?) { return None; }
                None
            };
            Some(KeyboardFocus { runtime_id, edit })
        }
    }

    /// 从 `SelectionItemPattern.IsSelected` 收集被选中的元素。
    ///
    /// `TextPattern` 只覆盖文本控件；列表、缩略图视图这类多选控件暴露的是
    /// `SelectionItemPattern`，`GetSelection` 在它们身上根本不存在。实测：
    /// WinForms `ListBox` 的根元素与整个子树都没有 `TextPattern`，每个
    /// `list item` 只有 `SelectionItemPattern`。
    fn selection_by_item(&self, root: &IUIAutomationElement) -> Vec<(String, String)> {
        use windows::Win32::UI::Accessibility::{
            IUIAutomationSelectionItemPattern, UIA_IsSelectionItemPatternAvailablePropertyId,
            UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId,
        };
        let mut out = Vec::new();
        // SAFETY: COM 调用；任何一步失败都只是少一个元素。
        unsafe {
            let Ok(condition) = self.automation.CreatePropertyCondition(
                UIA_IsSelectionItemPatternAvailablePropertyId,
                &VARIANT::from(true),
            ) else {
                return out;
            };
            let Ok(items) = root.FindAllBuildCache(
                TreeScope_Descendants,
                &condition,
                &match self.cache_request() {
                    Ok(c) => c,
                    Err(_) => return out,
                },
            ) else {
                return out;
            };
            let count = items.Length().unwrap_or(0).max(0);
            for i in 0..count {
                let Ok(item) = items.GetElement(i) else {
                    continue;
                };
                let selected = item
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .and_then(|p| p.CurrentIsSelected())
                    .map(|v| v.as_bool())
                    .unwrap_or(false);
                if !selected {
                    continue;
                }
                let role = role_name(item.CachedControlType().map(|v| v.0).unwrap_or(0));
                let name = cached_string(&item, UIA_NamePropertyId).unwrap_or_default();
                out.push((role.to_string(), name));
            }
            let _ = UIA_SelectionItemIsSelectedPropertyId;
        }
        out
    }

    /// 读文档全文与选中文本。
    ///
    /// `TextPattern` 不在窗口根元素上——它在文档元素（`Document` 控制类型）上。
    /// 先向下找第一个支持该 pattern 的后代，找不到才退回根元素：某些应用
    /// （例如记事本的 WinUI 版本）把 pattern 直接暴露在窗口上。
    fn text_of(
        &self,
        root: &IUIAutomationElement,
    ) -> (Option<String>, Option<String>, Vec<(String, String)>) {
        // SAFETY: COM 调用；任何一步失败都返回 None，不影响树。
        unsafe {
            let pattern = self
                .find_text_owner(root)
                .and_then(|owner| owner.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok());
            let Some(pattern) = pattern else {
                return (None, None, Vec::new());
            };

            // 文档全文。上限按字符数截断，避免超大文档撑爆响应帧。
            let document_text = pattern
                .DocumentRange()
                .and_then(|range| range.GetText(DOCUMENT_TEXT_LIMIT))
                .ok()
                .map(|b| b.to_string())
                .filter(|s| !s.is_empty());

            // 选中文本：GetSelection 返回范围数组，通常只有一个元素。
            // 同一个数组也用来取「选中了哪些元素」——每个范围能回答自己
            // 属于哪个元素（`GetEnclosingElement`）。
            let mut selected_text = None;
            let mut selected_elements = Vec::new();
            if let Ok(ranges) = pattern.GetSelection() {
                if let Ok(count) = ranges.Length() {
                    for i in 0..count.max(0) {
                        let Ok(range) = ranges.GetElement(i) else {
                            continue;
                        };
                        if selected_text.is_none() {
                            selected_text = range
                                .GetText(SELECTED_TEXT_LIMIT)
                                .ok()
                                .map(|b| b.to_string())
                                .filter(|s| !s.is_empty());
                        }
                        if let Ok(element) = range.GetEnclosingElement() {
                            let role =
                                role_name(element.CurrentControlType().map(|v| v.0).unwrap_or(0));
                            let name = element.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                            let identity = (role.to_string(), name);
                            if !selected_elements.contains(&identity) {
                                selected_elements.push(identity);
                            }
                        }
                    }
                }
            }

            (document_text, selected_text, selected_elements)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        element: &IUIAutomationElement,
        cache: &IUIAutomationCacheRequest,
        depth: usize,
        max_depth: usize,
        child_limit: usize,
        next_id: &mut u64,
        ancestors: &mut HashSet<Vec<i32>>,
    ) -> Result<Node> {
        // SAFETY: COM 调用。
        unsafe {
            if depth > max_depth {
                return Ok(truncated_node(depth, 0));
            }

            let runtime_id = element_runtime_id(element);
            let cycle = !runtime_id.is_empty() && !ancestors.insert(runtime_id.clone());

            let id = *next_id;
            *next_id += 1;

            let mut node = Node {
                sibling_index: 0,
                runtime_id,
                id,
                role: role_name(element.CachedControlType().map(|v| v.0).unwrap_or(0)).to_string(),
                name: cached_string(element, UIA_NamePropertyId),
                description: None,
                value: cached_string(element, UIA_ValueValuePropertyId),
                automation_id: cached_string(element, UIA_AutomationIdPropertyId),
                class_name: cached_string(element, UIA_ClassNamePropertyId),
                bounds: cached_bounds(element),
                states: cached_states(element),
                secondary_actions: secondary_actions(element),
                depth,
                cycle_truncated: cycle,
                omitted_children: None,
                children: Vec::new(),
            };

            if cycle {
                node.omitted_children = Some(0);
                return Ok(node);
            }

            // 关键：用 BuildUpdatedCache 物化子节点。直接用 FindAll 拿到的
            // 子元素是**未缓存**的，后续 CachedXxx 读取会全部返回空。
            if let Ok(children) = element.FindAllBuildCache(TreeScope_Children, &self.true_condition()?, cache) {
                let count = children.Length().unwrap_or(0).max(0) as usize;
                if count >= child_limit {
                    // 整层折叠：一个子节点都不展开，只报总数。
                    node.omitted_children = Some(count);
                } else {
                    // 子节点多时先剔除「整体落在父矩形内」的包装容器，
                    // 它们不携带信息，只是布局中间层。
                    let dedupe = count > DEDUPE_THRESHOLD && node.bounds.is_some();
                    let parent = node.bounds;
                    for i in 0..count {
                        let Ok(child) = children.GetElement(i as i32) else {
                            continue;
                        };
                        if dedupe && parent.is_some_and(|p| is_contained_by(&child, p)) {
                            continue;
                        }
                        if let Ok(mut sub) = self.walk(
                            &child,
                            cache,
                            depth + 1,
                            max_depth,
                            child_limit,
                            next_id,
                            ancestors,
                        ) {
                            sub.sibling_index = i;
                            node.children.push(sub);
                        }
                    }
                }
            }
            ancestors.remove(&node.runtime_id);
            Ok(node)
        }
    }

    /// 按元素 id 找回落后的真实元素。用于动作派发。
    ///
    /// 这是「元素 → 实时元素」的桥：树快照里的 id 只是序号，真正操作时必须
    /// 重新解析，否则坐标会基于过期数据。
    pub fn find_by_path(&self, hwnd: HWND, path: &[usize]) -> Result<IUIAutomationElement> {
        // SAFETY: COM 调用。
        unsafe {
            let mut current = self.window_root(hwnd)?;
            for &index in path {
                let condition = self
                    .automation
                    .CreateTrueCondition()
                    .map_err(|e| Error::HResult {
                        call: "CreateTrueCondition",
                        hr: e.code().0,
                    })?;
                let children = current
                    .FindAll(TreeScope_Children, &condition)
                    .map_err(|e| Error::HResult {
                        call: "FindAll",
                        hr: e.code().0,
                    })?;
                current = children.GetElement(index as i32).map_err(|e| Error::HResult {
                    call: "GetElement",
                    hr: e.code().0,
                })?;
            }
            Ok(current)
        }
    }

    /// 邀请元素（`InvokePattern`）。返回是否可用。
    pub fn invoke(&self, element: &IUIAutomationElement) -> Result<()> {
        use windows::Win32::UI::Accessibility::{IUIAutomationInvokePattern, UIA_InvokePatternId};
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationInvokePattern = element
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "InvokePattern",
                })?;
            pattern.Invoke().map_err(|e| Error::HResult {
                call: "InvokePattern.Invoke",
                hr: e.code().0,
            })
        }
    }

    /// 切换（`TogglePattern`）。返回是否可用。
    pub fn toggle(&self, element: &IUIAutomationElement) -> Result<()> {
        use windows::Win32::UI::Accessibility::{IUIAutomationTogglePattern, UIA_TogglePatternId};
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationTogglePattern = element
                .GetCurrentPatternAs(UIA_TogglePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "TogglePattern",
                })?;
            pattern.Toggle().map_err(|e| Error::HResult {
                call: "TogglePattern.Toggle",
                hr: e.code().0,
            })
        }
    }

    /// 写入值（`ValuePattern`）。
    pub fn set_value(&self, element: &IUIAutomationElement, value: &str) -> Result<()> {
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationValuePattern = element
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ValuePattern",
                })?;
            if pattern.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true) {
                return Err(Error::PatternUnavailable {
                    pattern: "ValuePattern (read-only)",
                });
            }
            pattern
                .SetValue(&windows::core::BSTR::from(value))
                .map_err(|e| Error::HResult {
                    call: "ValuePattern.SetValue",
                    hr: e.code().0,
                })
        }
    }

    /// 当前值（实时，非缓存）。
    pub fn current_value(&self, element: &IUIAutomationElement) -> Result<Option<String>> {
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationValuePattern = element
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ValuePattern",
                })?;
            let value = pattern.CurrentValue().map_err(|e| Error::HResult {
                call: "ValuePattern.CurrentValue",
                hr: e.code().0,
            })?;
            let text = value.to_string();
            Ok(if text.is_empty() { None } else { Some(text) })
        }
    }

    /// 展开（`ExpandCollapsePattern`）。
    pub fn expand(&self, element: &IUIAutomationElement) -> Result<()> {
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationExpandCollapsePattern = element
                .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ExpandCollapsePattern",
                })?;
            pattern.Expand().map_err(|e| Error::HResult {
                call: "ExpandCollapsePattern.Expand",
                hr: e.code().0,
            })
        }
    }

    /// 折叠（`ExpandCollapsePattern`）。
    pub fn collapse(&self, element: &IUIAutomationElement) -> Result<()> {
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationExpandCollapsePattern = element
                .GetCurrentPatternAs(UIA_ExpandCollapsePatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ExpandCollapsePattern",
                })?;
            pattern.Collapse().map_err(|e| Error::HResult {
                call: "ExpandCollapsePattern.Collapse",
                hr: e.code().0,
            })
        }
    }

    /// 元素是否暴露 `ScrollPattern`。
    pub fn is_scrollable(&self, element: &IUIAutomationElement) -> bool {
        // SAFETY: COM 调用；失败即视为不可滚动。
        unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                .is_ok()
        }
    }

    /// 按方向滚动（`ScrollPattern`）。
    ///
    /// `pages` 是滚动次数。UIA 的 `Scroll` 一次移动的是「一大格」，
    /// 具体像素由 provider 决定——这比直接发滚轮事件更可靠：它不依赖焦点，
    /// 也不受 UIPI 影响。
    pub fn scroll(
        &self,
        element: &IUIAutomationElement,
        direction: ScrollDirection,
        pages: u32,
    ) -> Result<()> {
        use windows::Win32::UI::Accessibility::{
            ScrollAmount_LargeDecrement, ScrollAmount_LargeIncrement, ScrollAmount_NoAmount,
        };
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationScrollPattern = element
                .GetCurrentPatternAs(UIA_ScrollPatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ScrollPattern",
                })?;
            let count = pages.max(1);
            for _ in 0..count {
                let (horizontal, vertical) = match direction {
                    ScrollDirection::Up => (ScrollAmount_NoAmount, ScrollAmount_LargeDecrement),
                    ScrollDirection::Down => (ScrollAmount_NoAmount, ScrollAmount_LargeIncrement),
                    ScrollDirection::Left => (ScrollAmount_LargeDecrement, ScrollAmount_NoAmount),
                    ScrollDirection::Right => (ScrollAmount_LargeIncrement, ScrollAmount_NoAmount),
                };
                pattern.Scroll(horizontal, vertical).map_err(|e| Error::HResult {
                    call: "ScrollPattern.Scroll",
                    hr: e.code().0,
                })?;
            }
            Ok(())
        }
    }

    /// 滚动元素的百分比位置（`ScrollPattern` 的 `SetScrollPercent`）。
    ///
    /// 这是「任意滚动量」的落点：Sky 的 `scroll` 接的是 `scrollX`/`scrollY`
    /// 两个百分比数值，而不是「方向 + 次数」。百分比语义与 provider 的可滚动
    /// 范围绑定，与像素无关，因此不用猜滚动步长。
    ///
    /// `-1.0`（`ScrollAmount_NoAmount`）表示该轴不动。
    pub fn set_scroll_percent(
        &self,
        element: &IUIAutomationElement,
        horizontal: f64,
        vertical: f64,
    ) -> Result<()> {
        // SAFETY: COM 调用。
        unsafe {
            let pattern: IUIAutomationScrollPattern = element
                .GetCurrentPatternAs(UIA_ScrollPatternId)
                .map_err(|_| Error::PatternUnavailable {
                    pattern: "ScrollPattern",
                })?;
            pattern
                .SetScrollPercent(horizontal, vertical)
                .map_err(|e| Error::HResult {
                    call: "ScrollPattern.SetScrollPercent",
                    hr: e.code().0,
                })
        }
    }

    /// 当前元素的边界框（实时，非缓存）。
    pub fn current_bounds(&self, element: &IUIAutomationElement) -> Result<Rect> {
        // SAFETY: COM 调用。
        unsafe {
            let mut v: VARIANT = element
                .GetCurrentPropertyValue(UIA_BoundingRectanglePropertyId)
                .map_err(|e| Error::HResult {
                    call: "GetCurrentPropertyValue(BoundingRectangle)",
                    hr: e.code().0,
                })?;
            let array = v.Anonymous.Anonymous.Anonymous.parray;
            let rect = if array.is_null() {
                None
            } else {
                Some(read_rect_from_safearray(array))
            };
            let _ = VariantClear(&mut v);
            rect.ok_or(Error::ElementHasNoBounds { element: 0 })
        }
    }

    /// 元素是否可聚焦/已聚焦（供动作前的状态复核）。
    pub fn current_enabled(&self, element: &IUIAutomationElement) -> bool {
        // SAFETY: COM 调用。
        unsafe {
            element
                .CurrentIsEnabled()
                .map(|b| b.as_bool())
                .unwrap_or(false)
        }
    }
}

fn truncated_node(depth: usize, omitted: usize) -> Node {
    Node {
        sibling_index: 0,
        runtime_id: Vec::new(),
        id: 0,
        role: String::new(),
        name: None,
        description: None,
        value: None,
        automation_id: None,
        class_name: None,
        bounds: None,
        states: NodeStates::default(),
        secondary_actions: Vec::new(),
        depth,
        cycle_truncated: false,
        omitted_children: Some(omitted),
        children: Vec::new(),
    }
}

/// 子元素是否整体被父矩形包住。
///
/// 判据取自 `0x1d900` 的四边比较；四条同时成立即视为纯包装容器。
unsafe fn is_contained_by(child: &IUIAutomationElement, parent: Rect) -> bool {
    let Some(rect) = cached_bounds(child) else {
        return false;
    };
    if !rect.is_valid() {
        return false;
    }
    rect.x >= parent.x
        && rect.y >= parent.y
        && rect.right() <= parent.right()
        && rect.bottom() <= parent.bottom()
}

unsafe fn cached_string(element: &IUIAutomationElement, prop: UIA_PROPERTY_ID) -> Option<String> {
    let mut v = element.GetCachedPropertyValue(prop).ok()?;
    let s = variant_to_string(&v);
    let _ = VariantClear(&mut v);
    s.filter(|s| !s.trim().is_empty())
}

unsafe fn cached_bounds(element: &IUIAutomationElement) -> Option<Rect> {
    let mut v = element
        .GetCachedPropertyValue(UIA_BoundingRectanglePropertyId)
        .ok()?;
    let array = v.Anonymous.Anonymous.Anonymous.parray;
    let rect = if array.is_null() {
        None
    } else {
        Some(read_rect_from_safearray(array))
    };
    let _ = VariantClear(&mut v);
    rect
}

unsafe fn cached_states(element: &IUIAutomationElement) -> NodeStates {
    let mut enabled = true;
    if let Ok(mut v) = element.GetCachedPropertyValue(UIA_IsEnabledPropertyId) {
        enabled = variant_bool(&v).unwrap_or(true);
        let _ = VariantClear(&mut v);
    }
    let mut offscreen = false;
    if let Ok(mut v) = element.GetCachedPropertyValue(UIA_IsOffscreenPropertyId) {
        offscreen = variant_bool(&v).unwrap_or(false);
        let _ = VariantClear(&mut v);
    }
    let mut expand_state = -1i32;
    if let Ok(mut v) = element.GetCachedPropertyValue(UIA_ExpandCollapseExpandCollapseStatePropertyId) {
        expand_state = variant_i32(&v).unwrap_or(-1);
        let _ = VariantClear(&mut v);
    }

    let mut states = NodeStates {
        enabled,
        offscreen,
        expandable: expand_state >= 0,
        expand_state,
        ..Default::default()
    };

    if let Ok(p) = element.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
        if let Ok(readonly) = p.CachedIsReadOnly() {
            states.settable = !readonly.as_bool();
            states.settable_kind = 0;
        }
    }
    states
}

unsafe fn secondary_actions(element: &IUIAutomationElement) -> Vec<String> {
    let mut actions = Vec::new();
    if let Ok(p) = element.GetCachedPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) {
        if p.CachedHorizontallyScrollable().map(|b| b.as_bool()).unwrap_or(false) {
            actions.push("Scroll Left".to_string());
            actions.push("Scroll Right".to_string());
        }
        if p.CachedVerticallyScrollable().map(|b| b.as_bool()).unwrap_or(false) {
            actions.push("Scroll Up".to_string());
            actions.push("Scroll Down".to_string());
        }
    }
    if let Ok(p) = element
        .GetCachedPatternAs::<IUIAutomationExpandCollapsePattern>(
            windows::Win32::UI::Accessibility::UIA_ExpandCollapsePatternId,
        )
    {
        // ExpandCollapseState: 0=Collapsed, 1=Expanded, 2=PartiallyExpanded, 3=LeafNode
        match p.CachedExpandCollapseState() {
            Ok(s) if s.0 == 0 => actions.push("Expand".to_string()),
            Ok(s) if s.0 == 1 || s.0 == 2 => actions.push("Collapse".to_string()),
            _ => {}
        }
    }
    actions
}

/// GetRuntimeId 的 SAFEARRAY 由调用方释放。缺任一分量即没有可验证的身份。
pub(crate) fn element_runtime_id(element: &IUIAutomationElement) -> Vec<i32> {
    use windows::Win32::System::Ole::{
        SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    };

    unsafe {
        let Ok(array) = element.GetRuntimeId() else { return Vec::new() };
        if array.is_null() { return Vec::new(); }
        let read = || -> windows::core::Result<Vec<i32>> {
            let indices = SafeArrayGetLBound(array, 1)?..=SafeArrayGetUBound(array, 1)?;
            indices.map(|i| {
                let mut value = 0i32;
                SafeArrayGetElement(array, &i, (&mut value as *mut i32).cast())?;
                Ok(value)
            }).collect()
        };
        let id = read();
        let _ = SafeArrayDestroy(array);
        id.unwrap_or_default()
    }
}

/// 从 SAFEARRAY(double[4]) 读出矩形。
///
/// # Safety
/// `array` 必须是有效的 4 元素 double SAFEARRAY。
unsafe fn read_rect_from_safearray(array: *mut SAFEARRAY) -> Rect {
    use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetLBound};
    let mut left = 0f64;
    let mut top = 0f64;
    let mut width = 0f64;
    let mut height = 0f64;
    let lbound = SafeArrayGetLBound(array, 1).unwrap_or(0);
    let _ = SafeArrayGetElement(array, &lbound, &mut left as *mut _ as *mut _);
    let _ = SafeArrayGetElement(array, &(lbound + 1), &mut top as *mut _ as *mut _);
    let _ = SafeArrayGetElement(array, &(lbound + 2), &mut width as *mut _ as *mut _);
    let _ = SafeArrayGetElement(array, &(lbound + 3), &mut height as *mut _ as *mut _);
    Rect {
        x: left.round() as i32,
        y: top.round() as i32,
        width: width.round() as i32,
        height: height.round() as i32,
    }
}

unsafe fn variant_bool(v: &VARIANT) -> Option<bool> {
    let inner = &v.Anonymous.Anonymous;
    if inner.vt != VT_BOOL {
        return None;
    }
    // VARIANT_BOOL: -1 = true, 0 = false
    Some(inner.Anonymous.boolVal.0 != 0)
}

unsafe fn variant_i32(v: &VARIANT) -> Option<i32> {
    let inner = &v.Anonymous.Anonymous;
    if inner.vt != VT_I4 {
        return None;
    }
    Some(inner.Anonymous.lVal)
}

unsafe fn variant_to_string(v: &VARIANT) -> Option<String> {
    let ptr = VariantToStringAlloc(v).ok()?;
    let s = ptr.to_string().ok();
    windows::Win32::System::Com::CoTaskMemFree(Some(ptr.0 as *const _));
    s
}

/// 格式化整棵树为文本。
///
/// 行首的 id 是**可寻址的元素 id**，直接用作动作的 `elementId`。树与
/// `elements` 索引共用这一套 id，模型看到树就能立刻拿 id 去动作。
pub fn format_tree(root: &Node, prefix: &str) -> String {
    let mut out = String::with_capacity(4096);
    fn walk(node: &Node, prefix: &str, out: &mut String) {
        if !node.role.is_empty() {
            out.push_str(&"\t".repeat(node.depth));
            out.push_str(&format_node(node, prefix));
            out.push('\n');
        }
        if let Some(omitted) = node.omitted_children {
            if omitted > 0 {
                out.push_str(&"\t".repeat(node.depth + 1));
                // `omitted` 之外的那一段在 Sky 里是「保留了几个」，整层折叠时
                // 是 0。这里按同一格式输出。
                out.push_str(&format!(
                    "(truncated: {}, omitted {omitted} children)\n",
                    node.children.len()
                ));
            }
            return;
        }
        for child in &node.children {
            walk(child, prefix, out);
        }
    }
    walk(root, prefix, &mut out);
    out
}

/// 单个节点的一行。
///
/// 格式取自 Sky 二进制 `0x1e98c` 的反汇编：
///
/// ```text
/// <id> <role> (<state>, <state>) <name>, Description: <d>, Value: <v>, ID: <id>
/// ```
///
/// `ID:` 的值若含下划线则跳过（Sky 用 `0x5f` 做过滤，原因未明，按对等实现保留）。
pub fn format_node(node: &Node, prefix: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut head = format!("{prefix}{} {}", node.id, node.role);
    let states = node.states.describe();
    if !states.is_empty() {
        head.push_str(&format!(" ({})", states.join(", ")));
    }
    parts.push(head);
    if let Some(name) = &node.name {
        parts.push(name.clone());
    }
    if let Some(desc) = &node.description {
        parts.push(format!("Description: {desc}"));
    }
    if let Some(value) = &node.value {
        parts.push(format!("Value: {value}"));
    }
    if let Some(aid) = &node.automation_id {
        if !aid.contains('_') {
            parts.push(format!("ID: {aid}"));
        }
    }
    if !node.secondary_actions.is_empty() {
        parts.push(format!("Secondary Actions: {}", node.secondary_actions.join(", ")));
    }
    parts.join(", ")
}

/// 收集树中所有节点。
pub fn flatten(root: &Node) -> Vec<&Node> {
    let mut out = Vec::new();
    fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
        out.push(node);
        for c in &node.children {
            walk(c, out);
        }
    }
    walk(root, &mut out);
    out
}

/// 按 id 找到节点，并返回从根到它的索引路径。用于后续按路径重新解析。
pub fn path_to(root: &Node, target: u64) -> Option<Vec<usize>> {
    fn walk(node: &Node, target: u64, path: &mut Vec<usize>) -> bool {
        if node.id == target {
            return true;
        }
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if walk(child, target, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    if walk(root, target, &mut path) {
        Some(path)
    } else {
        None
    }
}

/// 判断两个快照之间，元素的角色/名称集合是否一致。供界面改动检测使用。
pub fn identity_set(root: &Node) -> HashSet<(String, String)> {
    flatten(root)
        .into_iter()
        .filter(|n| !n.role.is_empty())
        .map(|n| {
            (
                n.role.clone(),
                n.name.clone().unwrap_or_default(),
            )
        })
        .collect()
}
