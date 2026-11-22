# Sky API 表面全量清单

按四种 client 分节。行号恒为 `:1`（所有 `.js` 都是单行压缩），因此引用改用函数名或字节偏移定位。

## 1. window2（Windows 主路径）

定义：`types/window2/Window2ComputerUseClient.d.ts:16-33`

| 方法 | 入参 | 返回 |
|---|---|---|
| `list_windows()` | 无 | `Promise<Window[]>` |
| `get_window(input)` | `{id: number, app?: string}` | `Promise<Window>` |
| `list_apps()` | 无 | `Promise<ListAppsApp[]>` |
| `launch_app(input)` | `{app: string}` | `Promise<void>` |
| `get_window_state(input)` | `{window, include_text?, include_screenshot?}` | `Promise<WindowState>` |
| `click(input)` | `{window, element_index?, x?, y?, screenshotId?, mouse_button?, click_count?}` | `Promise<void>` |
| `press_key(input)` | `{window, key: string}` | `Promise<void>` |
| `type_text(input)` | `{window, text: string}` | `Promise<void>` |
| `scroll(input)` | `{window, x, y, screenshotId?, scrollX, scrollY}` | `Promise<void>` |
| `set_value(input)` | `{window, element_index, value}` | `Promise<void>` |
| `drag(input)` | `{window, from_x, from_y, to_x, to_y, screenshotId?}` | `Promise<void>` |
| `perform_secondary_action(input)` | `{window, element_index, action}` | `Promise<void>` |
| `activate_window(input)` | `{window}` | `Promise<void>` |
| `start/stop_audio_recording` | 可选，仅 `SKY_ENABLE_AUDIO=1` | — |

**window2 没有 `paste`，没有 `select_text`**【读到】。但 `docs/skills/oai_sky_lib/windows/SKILL.md:233-239` 写了一整节教用户调 `sky.paste({window, text, format})`。这是文档与类型的直接冲突，以 `.d.ts` 为准。

### 核心类型

```ts
type Window = {
  app: string           // 进程回溯的标识，可能是完整进程路径
  id: number            // 不透明窗口标识
  title?: string        // 用户可见标题，含 PII
}

type WindowState = {
  window: Window
  screenshots: Screenshot[]
  accessibility: AccessibilityState | null
}

type AccessibilityState = {
  tree: string                      // 带元素索引的格式化文本树
  focused_element?: string
  selected_text?: string
  selected_elements?: string[]
  document_text?: string
}

type Screenshot = {
  id: string                        // 仅在最近一次 window state 内稳定
  zIndex: number
  url: string                       // data URL
  originX?; originY?; width?; height?   // 逻辑像素
}
```

### 关键实现细节

**`get_window_state` 必须至少请求一项**：

```js
if (!include_screenshot && !include_text)
  throw new TypeError("get_window_state must request include_text, include_screenshot, or both")
```

【读到 `computer_use_client_base.js:1`】

**默认值**：`include_screenshot: true`、`include_text: false`。即默认你只拿到图，拿不到树，也就没有元素索引可用。

**`click` 是两个不同的 helper RPC**【读到】：

```js
const target = element_index ?? elementIndex ?? input.element
if (target == null)  → helper("click",         {window, x, y, screenshotId?, click_count, mouse_button})
else                 → helper("click_element", {window, element_index, click_count, mouse_button})
```

**`get_window_state` 有副作用**：拿到结果后会把每张截图主动 emit 到对话：

```js
for (const e of o.screenshots) yield N(e.url)   // N = nodeRepl.emitImage / codex.emitImage
```

这意味着它不是一个纯 getter。luna-cua 不复刻这个行为，展示交给上层。

**截图兜底**：wire 上缺 `id` 时补 `"screenshot-0"`，缺 `zIndex` 时补 `0`。所以类型上必填的字段在协议层可缺。

**`element_index` 在 wire 上按字符串处理**：JS 接受 number 或纯数字字符串，转成整数后发给 helper。

## 2. window（macOS）

定义：`types/window/WindowComputerUseClient.d.ts:14-29`

| 方法 | 入参 | 返回 |
|---|---|---|
| `list_apps()` | 无 | `Promise<ListAppsApp[]>` |
| `get_app_state(input)` | `{app, disableDiff?}` | `Promise<AppState>` |
| `click(input)` | `{app, element_index?, x?, y?, mouse_button?, click_count?, key?, duration?}` | `Promise<void>` |
| `press_key(input)` | `{app, key, duration?}` | `Promise<void>` |
| `type_text(input)` | `{app, text}` | `Promise<void>` |
| `scroll(input)` | `{app, direction, pages?, element_index?, x?, y?}` | `Promise<void>` |
| `set_value(input)` | `{app, element_index, value}` | `Promise<void>` |
| `drag(input)` | `{app, from_x, from_y, to_x, to_y}` | `Promise<void>` |
| `perform_secondary_action(input)` | `{app, element_index, action}` | `Promise<void>` |
| `paste(input)` | `{app, text, format: "text"\|"md"\|"html"}` | `Promise<void>` |
| `select_text(input)` | `{app, element_index, text, prefix?, suffix?, selection_type?}` | `Promise<void>` |

### 这个模式的设计缺陷

**输入结构里没有窗口标识位**。所有动作只接受 `app: string`，`AppState` 只有 `{app, screenshot, text}`，`screenshot` 是单张不是数组。

两个同名文档窗口同时打开时：调用方既不能指定目标，也无法从返回值分辨拿到的是哪一个。目标由 macOS 侧「取该 app 的某个窗口」的隐式规则决定。

**这是 luna-cua 必须放弃的模型**，不是要复刻的能力。

### 其他陷阱

- `click.duration` 和 `press_key.duration` 单位是**秒**（window 模式），而 full-desktop 是**毫秒**。同名参数不同量纲。
- `get_app_state` 默认返回**与上一次树的 diff**，`disableDiff: true` 才给全量。
- 首次访问某个 app 时 `text` 会前缀一段 app 专属指引，第二次起不再注入。**所以 `get_app_state` 不是幂等的**。
- 目标 app 未运行时，`get_app_state` 会隐式启动它。

## 3. full-desktop（Linux，元素寻址最成熟的实现）

定义：`types/full-desktop/FullDesktopComputerUseClient.d.ts:24-49`

比另外两个模式多出：`move`、`move_relative`、`key_down`/`key_up`、`clipboard_read`/`write`/`release`、`drag_handle`、`get_screenshot`、`type_characters`、`get_window_state({query?, follow_focused_modal?})`。

缺 `set_value`、`select_text`、`paste`。

### 元素寻址：这是三家唯一显式失败的模型

`targets/linux/element_ids.js:1` 的注册表实现（还原后）：

```js
assign(tree, window, filtered) {
  const prev = this.windows.get(window.id) ?? new Map
  const map  = filtered ? new Map(prev) : new Map
  const walk = n => {
    const native = n.id
    const id = map.get(native) ?? prev.get(native) ?? String(this.next_id++)
    map.set(native, id)
    n.native_id = native
    n.id = id
    n.children.forEach(walk)
  }
  walk(tree); this.windows.set(window.id, map)
}

resolve(input) {
  const t = input.element_id
  if (t == null || !/^\d+$/.test(t)) return input        // 非十进制 → 原样透传
  const m = input.window && this.windows.get(input.window.id)
  for (const [native, id] of m ?? []) if (id === t) return {...input, element_id: native}
  throw new Error(`Unknown element ID ${t} for this window; refresh get_window_state()`)
}
```

要点：

1. 注册表是 **per-client 实例状态**，`next_id` 实例级单调递增 → 同 client 内跨窗口唯一
2. `windows` 以 `window.id` 为键，每窗口一张 `native_id ↔ 十进制 id` 表
3. 未知十进制 id **硬失败**，不是静默漂移
4. 原生 AT-SPI 的十进制 id 也接受（`/^\d+$/` 早退分支直接透传）

luna-cua 要借鉴这个模型。

### 元素寻址模型对照

**更正**：此前本文写「window2 的 `element_index` 不校验、静默漂移」。这个判断是错的。Windows helper 的二进制里有完整的三重运行时校验（runtime ID / 进程 / 父节点），失效时硬失败。详见 [sky-helper-internals.md](sky-helper-internals.md) 第九节。

| | `element_index`（window2） | `element_id`（full-desktop） |
|---|---|---|
| 命名空间 | 「最近一次 state」，但每次调用都带 `window` | 显式，绑定 `window.id` + client 实例 |
| 是否校验 | **校验，三重**（runtime ID / 进程 / 父节点） | 校验，未知即抛错 |
| 稳定性 | 元素身份稳定；**不保证「你基于的观察仍有效」** | 同左 |
| 是否结构化 | 否，埋在纯文本树里 | 是，`AccessibilityNode.id` 字段 |
| 真正的缺口 | 界面语义变了（如滚动后同一按钮对应不同行），校验通过但仍点错 | 同左 |

两者的差距比我原先以为的小得多。它们共同的缺口是**没有 observation 绑定**——这正是 luna-cua 用 `observationId` 要补的那一环。

### 树文本格式（唯一能在 JS 侧读到完整规则的）

`targets/linux/accessibility_tree.js:1`：

- 每行：`${"\t".repeat(depth)}${node.id} ${role} (${states}) ${attrs}`
- role 归一：`group/panel/filler/section/generic → container`；`text/static/label → text`；`menu item → ""`
- states 顺序固定：`focused, selected, expanded, indeterminate, checked/unchecked, settable, disabled`
- 次级动作：先算 `showcontextmenuCount === 1`，丢弃第一个 action 若它是 `press|click|dodefault|clickancestor`，剩余拼成 `Secondary Actions: a, b`
- 结构压缩会丢节点：单子容器提升、同 role 容器链扁平化、相邻 `text` 叶子合并（合并节点沿用第一个子节点的 id）

## 4. windows_desktop（全桌面会话）

| 方法 | 说明 |
|---|---|
| `get_screenshot()` | 全桌面 JPEG data URL |
| `click` / `move` / `scroll` | 坐标输入 |
| `drag` / `drag_handle()` | 拖拽，`drag_handle` 是状态机 |
| `type_text` / `press_key` / `paste` | 输入 |
| `close()` | 关闭桌面会话 |

**必须先截图才能输入**。`desktop_client.js:1` 对 `desktop_click`/`desktop_scroll`/`desktop_move`/`desktop_mouse_down`/`desktop_type_text`/`desktop_press_key`/`desktop_paste` 都有前置检查，未截图时报 `Take a new desktop screenshot before sending input`。

**截图必须匹配正则**：`^data:image\/jpeg;base64,[A-Za-z0-9+/]+={0,2}$`，PNG 会被判为非法。

## 5. 跨调用状态依赖全量清单

| 依赖 | 硬/软 | 证据 |
|---|---|---|
| `screenshotId` 必须是目标窗口缓存中的 id | 硬 | `window2/Click.d.ts:12-13` 等注释；JS 只透传，helper 强制 |
| `element_index` 仅对产生它的 state 有效 | 硬（helper 校验元素身份）／软（无法校验观察语义） | `window2/Click.d.ts:6-7`；helper 二进制三重校验文案 |
| `include_text: false` 时 `accessibility === null` | 硬 | `window2/GetWindowState.d.ts:4-5` |
| 必须至少请求 text 或 screenshot 之一 | 硬 | `computer_use_client_base.js:1` |
| window 绑定会失效，需 `get_window` 重新水化 | 软 | `window2/GetWindow.d.ts:10` |
| `state.window` 应覆盖本地 binding | 软 | `windows/SKILL.md:41,78` |
| get_window_state 自动 emit 截图 | 硬（副作用） | `computer_use_client_base.js:1` |
| 音频方法存在性依赖 `SKY_ENABLE_AUDIO === "1"` | 硬 | `computer_use_client_base.js:1` 末尾 `deleteProperty` |

## 6. 文档与实现的冲突

1. window2 无 `paste`，但 Windows SKILL 教用户调 `sky.paste`
2. `duration` 单位：window 是秒，full-desktop 是毫秒
3. `Screenshot.url` 类型注释写 data URL，但 macOS SKILL 说总是 `file://`
4. `sky-window2-api.md` 与 `CUA/docs/api.md` 逐行相同，是拷贝；以 `SKY/docs/*.md` 为权威
5. `get_window_state` 在 window2 会 emit 图，在 full-desktop 不会

## 附：本次实际验证过的文件

`SKY/package.json`、`docs/{sky-window-api,sky-window2-api,sky-full-desktop-api}.md`、`docs/skills/oai_sky_lib/{windows,linux,macos,windows-desktop}/*`、`types/**/*.d.ts`（全 69 个）、`targets/linux/{element_ids,accessibility_tree,get_window_state,get_screenshot,click,scroll,type_text,perform_secondary_action,drag_handle,action_settler}.js`、`targets/mac/{client,computer-use-policy,native-pipe,window_result}.js`、`targets/windows/internal/{computer_use_client,computer_use_client_base,helper_transport}.js`、`targets/windows/desktop_client.js`、`CUA/docs/{api,guidance,confirmations}.md`。