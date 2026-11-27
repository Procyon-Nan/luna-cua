# 操作协议：模型应该怎样使用执行器

Sky 包中的 5 份 `SKILL.md` 说明如何选择窗口、根据截图或树执行一次动作、刷新观察并确认结果。

## 位置

```
docs/skills/oai_sky_lib/
├── windows/SKILL.md          247 行
├── macos/SKILL.md
├── linux/SKILL.md
├── windows-desktop/SKILL.md   25 行
└── windows-desktop/api.md     74 行
```

## 核心工作流：两格循环

Windows 版 SKILL 明确规定「**观察两格，动作一格**」的节奏：

### 第一格：观察并停下

```js
globalThis.state = await sky.get_window_state({
  window: targetWindow,
  include_screenshot: false,
  include_text: true,
})
globalThis.targetWindow = state.window
nodeRepl.write(String(state.accessibility?.tree || state.accessibility?.document_text || ""))
```

**停下，让人（或模型自己下一步）看清树，再选索引。**

### 第二格：一个动作 + 立刻刷新

```js
const observation = globalThis.state
if (observation?.accessibility == null) throw new Error("No accessibility observation; reobserve before acting")
const elementIndex = 12
globalThis.state = null
try {
  await sky.click({ window: observation.window, element_index: elementIndex })
  globalThis.state = await sky.get_window_state({
    window: observation.window,
    include_screenshot: true,
    include_text: true,
  })
} catch (error) {
  throw new Error("Input or refresh outcome is unknown; reobserve before retrying", { cause: error })
}
```

三个要点：

1. **动作前把 `state` 置 null** —— 强制自己在失败后不能拿旧状态继续
2. **动作后立刻重新观察**，不信任动作返回值
3. 出现 `outcome is unknown` 时，先观察结果。直接重发会在上一次输入已到达时重复执行。

## 选目标的铁律

```
Never reconstruct an app or window from guessed fields.
Do not call get_window, activate_window, or any input method until
selection has produced exactly one returned window.
```

标准流程：

```js
globalThis.apps = await sky.list_apps()
globalThis.targetApp = apps.find((app) => app.id === "<app id>")
if (!targetApp) throw new Error("Target app was not returned by list_apps")

const targetAppId = targetApp.id
if (targetApp.windows.length === 0) {
  await sky.launch_app({ app: targetApp.id })
  globalThis.apps = await sky.list_apps()
  globalThis.targetApp = apps.find((app) => app.id === targetAppId)
}
if (!targetApp?.windows.length) throw new Error("Target app did not expose a window after launch")

const windowTitleHint = "<optional exact window title>"
const candidateWindows = windowTitleHint === "<optional exact window title>"
  ? targetApp.windows
  : targetApp.windows.filter((w) =>
      new RegExp(`^${escapeRegExp(windowTitleHint)}$`, "i").test(w.title ?? ""))

const returnedWindow = requireUniqueWindow(candidateWindows, targetApp.id)
globalThis.targetWindow = await sky.get_window({ id: returnedWindow.id, app: returnedWindow.app })
await sky.activate_window({ window: targetWindow })
globalThis.state = await sky.get_window_state({ window: targetWindow })
```

`requireUniqueWindow` 在候选窗口数量不等于 1 时返回错误并列出候选窗口。

luna-cua 的 `elementId` 来自产生该元素的一次观察。

## 状态失效的恢复流程

SKILL 明确写了恢复链：

```
list_windows()
  → get_window({ id, app })
  → activate_window({ window })
  → get_window_state({ window, include_screenshot: true, include_text: true })
```

对应我们协议里的错误码：

| 错误 | 恢复动作 |
|---|---|
| `-32004` 窗口不存在 | `listWindows` 重新发现 |
| `-32001` 观察失效 | `observe` 重新观察 |
| `-32002` 元素失效 | `observe` 重新观察 |
| `-32005` 窗口最小化 | `activateWindow` → `getWindow` → `observe` |
| `-32006` 检测到用户输入 | `observe` 重新观察 |

## 重试策略

SKILL 的原则：

> If state capture or window activation fails, stop using prior coordinates or element indexes.
> Refresh the app/window selection and retry once; report the exact error if recovery fails.

手册在此处限制为一次重试。

对应我们的 `-32009`（超时，结果未知）：**不能重试**，必须先观察。

## 多久重新观察

这是最实用的部分：

> Treat `get_window_state` as an expensive point-in-time snapshot.
> Batch related inputs, then capture a new state when you need to verify progress
> or when focus, layout, modality, or element indexes may have changed.

以及关于等待时间：

> It's usually not necessary to pause/delay in between performing an action and
> getting the updated app state. The runtime will automatically wait an appropriate
> amount of time before capturing the new state if an action was recently performed.
> (It waits about 1 second, with additional delays of up to 5 seconds if the app has a
> loading indicator or other signs of state changes.)

**这解释了为什么不需要显式 sleep** —— 但我们的设计把这层做成显式 `waitForStable`，因为隐式等待不可观测、不可调。

## 截图的使用纪律

> Screenshots returned by `get_window_state` are displayed automatically.
> Do not decode, save, print, or emit them again solely for inspection.

Sky 的窗口客户端会展示 `get_window_state` 返回的截图。luna-cua 的 `win.observe()` 也返回截图；全桌面模式由调用方显式调用 `emitImage`。

## 模态对话框的处理

> If you expect a modal in the target app but `get_window_state` does not show it,
> call `sky.list_windows()` to find the modal or owned secondary window, then capture
> that returned window.

模态对话框在 Windows 上是**独立的顶层窗口**，不在主窗口的 UIA 子树里。

对应我们的设计：`WindowRef.modal` 字段 + `observe` 时的 `followFocusedModal` 选项。

## 输入落到错误窗口的检测

> If an input call reports that the point is over `StartMenuExperienceHost.exe` or another
> non-target window, call `sky.activate_window({ window: state.window })`,
> refresh screenshot-backed state, and retry the intended input once with the refreshed state.

Sky 的 helper 会检测「这个坐标点落在了别的窗口上」。这是我们从二进制读到的错误之一。

我们的设计：坐标输入必须在**最新的观察**内，且观察携带窗口的 `bounds`。坐标超出 `bounds` 直接拒绝。

## macOS 版的额外纪律

macOS 有 `get_app_state` 返回 diff 的机制，SKILL 说：

> pass true for `disableDiff` only when you need a fresh full accessibility tree

以及首次访问会注入 app 专属指引。**我们的设计不做 diff，也不注入指引**——diff 需要调用方维护「上一次树」状态，容易出错。

## 对 luna-cua 的移植

| Sky SKILL 的规则 | luna-cua |
|---|---|
| 选目标必须恰好一个候选窗口 | **采纳**，在工具层强制 |
| 动作前把旧 state 置 null | **采纳**，协议层用 `observationId` 强制 |
| 动作后立刻重新观察 | **采纳** |
| 结果未知时重新观察 | `-32009` 表示结果未知 |
| 最多重试一次 | **采纳** |
| 恢复链 list → get → activate → observe | **采纳** |
| 不显式 sleep，让 runtime 等 | **改为**显式 `waitForStable` |
| 截图自动展示 | 窗口模式自动展示；全桌面模式显式 `emitImage` |
| 默认 diff 树 | **不采纳** |

## 用户接管

helper 中包含 `user input was detected in this window` 错误文案。收到用户接管回执后，停止继续发送输入。