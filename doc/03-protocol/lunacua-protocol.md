# luna-cua 协议

本文记录 stdio 协议的帧格式、调用示例与设计背景。当前支持的方法由 [helper 分派表](../../crates/lunacua-helper/src/protocol.rs)和[窗口协议实现](../../crates/lunacua-helper/src/window_protocol.rs)定义。

## 与 Sky 的差异

| | Sky | luna-cua |
|---|---|---|
| 帧格式 | Windows NDJSON / macOS u32 LE | **统一 u32 LE** |
| 信封 | 自定义 `{id, method, params, meta}` | **JSON-RPC 2.0** |
| 回合 | `meta.session_id` + `meta.turn_id` | 显式 `session.start` / `session.end` |
| 预算 | `meta["x-oai-cua-request-budget-ms"]` | TypeScript 传输层为请求设置超时 |
| 审批 | 响应内嵌 `approvalRequest` + 重发 | 错误回执携带应用信息和单次 `approvalId`，宿主取得同意后恢复原请求 |
| 展示事件 | 无（覆盖层在独立进程） | **协议一等公民** `event.dispatch` |

## 帧格式

协议 2：`capabilities` 返回 `protocolVersion: 2`。部署时一起更新 TS 客户端和 helper。窗口 SDK 将 `windowId`、`observationId`、`elementId` 和 `screenshotId` 当作不透明字符串，只使用服务端返回的原值。窗口点击接受且只接受下列两种目标之一，线上的字段例子见[共享契约样例](../../packages/core/test/window-wire.json)。

```
┌────────────┬─────────────────────────┐
│ u32 LE len │  UTF-8 JSON payload     │
└────────────┴─────────────────────────┘
        4 字节        len 字节
```

规则：

- 前缀是小端 u32，值是 payload 的 **UTF-8 字节数**，**不含**自身 4 字节
- 写侧上限 8 MiB，读侧上限 64 MiB
- 半帧留在缓冲等待更多数据
- 无跨帧状态，任何帧都是独立 JSON

读取端先读 4 字节长度，再按该长度读取 UTF-8 载荷。帧边界与换行无关，每帧的 JSON 仍需独立解析。

## 消息类型

JSON-RPC 2.0 三种：

**请求**（客户端 → helper）
```json
{"jsonrpc": "2.0", "id": 1, "method": "observe", "params": {...}}
```

**响应**
```json
{"jsonrpc": "2.0", "id": 1, "result": {...}}
{"jsonrpc": "2.0", "id": 1, "error": {"code": -32602, "message": "..."}}
```

**通知**（无 id，双向）
```json
{"jsonrpc": "2.0", "method": "event.dispatch", "params": {...}}
```

## 方法全集

方法清单以 [helper 的协议分发实现](../../crates/lunacua-helper/src/protocol.rs)为准。以下按用途说明请求及返回值。

### 策略与回合

```jsonc
// policy.get
{}

// policy.set —— 整体替换，未写的字段走默认值。旧审批票据一并作废。
{"policy": {
  "enabled": true,
  "defaultAppAccess": "allow" | "approve" | "deny",
  "aumids": {"allow": ["..."], "deny": ["..."]},
  "allowBrowserAndComputerUse": true,
  "allowPersistentApproval": false,
  "browserUrlPolicy": {"default": "allow", "rules": [{"action": "deny", "host": "example.com"}]}
}}

// policy.approve —— app 取审批请求里的 `app` 字段
{"app": "Microsoft.Paint_8wekyb3d8bbwe!App", "persistent": true}

// turn.start
{"turnId": "optional", "reloadPolicy": true}

// turn.end
{}
```

首次 `session.start` 同时开启第一个回合。声明 `capabilities.isolatedTurns` 的执行器支持后续 `turn.start` 设置 `reloadPolicy: true`，在获取桌面控制权前重新加载本机策略并清空审批。省略该选项时沿用会话策略。跨 Agent 复用进程时必须开启此选项。

`turn.end` 完成清理后返回 `{ok: true, wasActive: boolean}`。活动回合空闲 5 分钟后会自动清理并发送 `expired` 事件。键鼠释放或 Escape 监听停止失败时，宿主应销毁执行器。

`policy.get` 返回策略、当前票据（`persistent` / `once`）与回合状态。

**判定顺序**（拒绝优先）：

1. `enabled == false` → `-32011` `Computer Use is disabled by policy`
2. `aumids.deny` 命中 → `-32011` `Computer Use is not allowed on this app by policy`
3. 浏览器且 `allowBrowserAndComputerUse == false` → 同上
4. 浏览器且 `browserUrlPolicy` 拒绝当前 URL → `-32011` `browser URL <url> is blocked by the URL policy`
5. `aumids.allow` 命中 → 放行
6. 否则按 `defaultAppAccess`

**每个动作都过这一层**：`click` / `type_text` / `press_key` / `scroll` /
`set_value` / `drag` / `perform_secondary_action` / `paste` / `activate_window`
在解析目标之后、派发之前判定；`launch_app` 在解析启动目标之后判定。判定失败
时动作**没有发生**，调用方可以改了策略或审批后重发同一个请求。

`session.start` 打开首个回合并取得桌面租约。同一 Windows 登录会话的另一个 helper 争用时立即返回 `-32013`（`data.kind: "desktop_busy"`）。回合结束或切换时，清理执行器按住的鼠标键、覆盖层、光标抑制，以及已登记的观察。观察不能跨回合复用。

支持 `inputInterruption` 的 Windows helper 在自主操作租约内区分物理输入和注入事件。用户介入引起的 RPC 错误码为 `-32014`，`data.kind` 为 `pointer_moved` 或 `user_takeover`，`data.dispatched` 保留 `not_sent`、`sent` 或 `possibly_sent`。前者要求指针停止后重新调用 `capture_desktop` 或 `observe`，后者禁止本回合继续控制。清理和结束回合仍可用。空闲时的用户接管通过 `event.state` 通知宿主。Escape 继续使用退出码 130。

原生回合空闲五分钟到期后，helper 清理回合、释放租约，并发送 `event.state`（`phase: "expired"`）。ChatLuna 收到通知即关闭对应 JS 环境；新回合需重新枚举与观察。

### 会话

```jsonc
// session.start
{"sessionId": "optional"}

// session.end
{"sessionId": "..."}
```

`session.start` 可选。未显式开始时 runtime 创建一个隐式会话并复用，直到 shutdown 或 5 分钟空闲。这与 cua-driver 的模型一致。

`session.end` 负责：释放按住未放的鼠标键、取消进行中的 drag、结束 cursor overlay 动画、释放窗口输入租约。

**幂等**：重复调用无害。

### 发现

```jsonc
// list_windows
{}

// list_apps
{}

// get_window
{"windowId": "win32:0x00041A0C"}

// launch_app
{"app": "notepad.exe" | "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App" | "C:\\path\\app.exe"}

// activate_window
{"windowId": "<目标窗口 ID>", "expectedForeground": "<此前确认的前台 ID>"}
```

`list_windows` 在同一响应中返回窗口列表和 `foregroundId`。Explorer 桌面返回桌面表面 ID；返回 `null` 表示当时没有可确认的前台。窗口模式的键鼠输入需要已确认的目标；初始没有前台时仍可从应用目录启动程序。

`list_apps` 返回 `apps` 和本次枚举的窗口快照（`windows`、`foregroundId`、`foregroundExecutable`）。每个应用的 `windowIds` 引用同一响应中的窗口，空数组表示当时没有关联窗口。ChatLuna 将这些引用绑定为 `app.windows`；启动后再次调用 `list_apps`，按原应用 ID 取得新的窗口引用。

`launch_app` 返回启动前校验到的身份：

```jsonc
{"ok": true, "app": "Microsoft.Paint_8wekyb3d8bbwe!App", "displayName": "画图",
 "executable": "C:\\Program Files\\WindowsApps\\...\\mspaint.exe",
 "productName": "Paint", "version": "11.2605.81.0", "signer": null}
```

三条拒绝路径的文案与 Sky 一致：

| 情形 | 文案 |
|---|---|
| 标识解析不出完整路径 | `app policy requires a resolved executable path` |
| AUMID 不在包仓库里 | `app policy requires a registered packaged app` |
| 路径不是绝对路径 | `app policy requires an absolute executable path` |

打包应用的 AUMID 交给 `IApplicationActivationManager`；传统 AppsFolder 项通过其注册 ID 启动，保留快捷方式参数；其余可执行程序通过已核验的绝对路径启动。

### 观察

窗口观察与输入需要有效回合；`session.start` 同时进入第一个回合。仅请求截图时，成功结果含图像，`tree` 为空字符串、`elements` 为空对象；捕获失败返回错误。同时请求树和图时，普通捕获失败通过 `degraded` 说明，焦点或窗口几何失效则拒绝该观察。

```jsonc
// observe
{
  "windowId": "win32:0x00041A0C",
  "includeTree": true,          // 默认 true
  "includeScreenshot": false,   // 默认 false
  "cursorStyle": "hidden",      // 仅截图：hidden（默认）、system 或 highlight
  "includeDocumentText": false,
  "query": "optional filter"
}
```

返回：

```jsonc
{
  "observationId": "obs_7f3a",
  "epoch": 3,
  "window": {...},
  "tree": "...",                          // 格式化文本树
  "elements": { "7f3a-37": {...}, ... },  // 结构化索引
  "focusedElement": {"role": "text", "name": "..."},
  "selectedText": "...",
  "selectedElements": [{"role": "list item", "name": "..."}],
  "documentText": "...",
  "screenshots": [{
    "id": "shot-0",
    "zIndex": 0,
    "mediaType": "image/jpeg",
    "bytes": 32957,
    "data": "...",                      // base64，不含 data: 前缀
    "originX": 397, "originY": 1,       // 裁剪区域在屏幕上的物理像素原点
    "width": 800, "height": 431,        // 编码后的像素尺寸
    "sourceWidth": 2560, "sourceHeight": 1380   // 缩放前的物理尺寸
  }]
}
```

跨屏窗口仍返回一张截图。`originX` 和 `originY` 是窗口左上角在虚拟桌面上的物理坐标，可为负数。各屏区域合成后统一缩放，动作与标注使用编码图的像素坐标。屏幕无法完整覆盖窗口或采集时布局改变，返回 `window_bounds_changed`。

`selectedElements` 是选区覆盖的元素。多选控件（列表、表格、缩略图视图）里
选区可包含多个元素。`selectedText` 只表示选中的文本。

**`epoch` 是 helper 进程世代**。helper 重启后 epoch 递增，所有旧 `elementId` 和 `observationId` 失效。

### 动作

协议 2 的 `observedActions: true` 表示支持以下窗口动作。目标窗口来自 `observationId`；调用方不得用全局桌面坐标替代截图坐标。经过窗口策略、焦点或命中校验后再派发；每次输入后调用方都重新观察。

| RPC | 必需参数（除 `observationId`） | 单位或语义 |
|---|---|---|
| `view_type` | `text` | 观察时的可编辑焦点及选区 |
| `view_press` | `key` | 观察时的键盘焦点 |
| `view_scroll` | `screenshotId, point, deltaX, deltaY` | 输入像素与滚轮格数，正 X 向右、正 Y 向下 |
| `view_drag` | `screenshotId, path` | 2 至 256 个截图像素点，左键拖动 |

前台窗口的树观察返回 `keyboard: { element, canType }` 或 `null`。只有能确认控件、可写属性及选区时才能输入文字；每次接受 1 至 256 个非控制字符。按键接受窗口内的导航、编辑操作，例如 `Tab`、`End`、`Ctrl+A`。焦点、选区或修饰键状态发生变化时返回 `keyboard_focus_changed`；键盘输入部分投递或丢失回执时返回 `possibly_sent`。这两种情形下 ChatLuna 只允许本回合继续观察。

若拖动在按下后丢失前台，回执为 `possibly_sent` 并带 `foregroundChanged: true`；宿主停止本回合写入。检查未通过且未派发时错误带 `data.dispatched: "not_sent"`。连接中断且没有有效回执时，宿主按结果未知处理。

所有动作都**必须**携带 `observationId`：

```jsonc
// click
{"observationId": "obs-7", "elementId": "obs-7-37"}
// point 是返回图像上的像素；所属截图 id 必填。由 helper 完成缩放和屏幕原点换算。
{"observationId": "obs-7", "point": {"x": 400, "y": 300}, "screenshotId": "shot-7"}

// type_text
{"observationId": "obs_7f3a", "text": "你好", "elementId": "7f3a-37"}

// press_key
{"observationId": "obs_7f3a", "key": "Control+a"}

// scroll：任意量（百分比，负 = 左/上）
{"observationId": "obs_7f3a", "scrollX": 0, "scrollY": 25, "elementId": "obs-7-37"}
// scroll：按页（没有 scrollX/scrollY 时生效）
{"observationId": "obs_7f3a", "direction": "down", "amount": 3, "elementId": "obs-7-37"}

// set_value
{"observationId": "obs_7f3a", "elementId": "7f3a-37", "value": "hello"}

// drag
{"observationId": "obs_7f3a", "from": {"x":200,"y":300}, "to": {"x":400,"y":300}, "durationMs": 500}

// capture_desktop 省略 maxWidth 时保留原始像素。
{"display": 2, "overview": true, "maxWidth": 1600, "cursorStyle": "system"}
// 最长等 15 秒，当前屏幕主体变化时提前返回新图。
{"waitForChange": 15000}

// start_audio_recording / stop_audio_recording：WASAPI loopback
{"maxDurationMs": 60000}      // 默认 60000，上限 300000
{}                            // stop：返回 24 kHz / 16 位 / 双声道 WAV

// perform_secondary_action
{"observationId": "obs_7f3a", "elementId": "obs-7-37", "action": "Expand"}

// paste
{"observationId": "obs_7f3a", "text": "# 标题\n内容", "format": "md"}

```

返回回执：

```jsonc
{
  "dispatched": "sent" | "possibly_sent" | "not_sent",
  "route": "uia_pattern" | "send_input" | "clipboard",
  "elapsedMs": 42
}
```

### 桌面级输入

支持 `displaySelection` 的执行器每回合首次默认选择指针所在屏幕，后续沿用选择。`display` 接受从 1 开始的编号或 `"all"`。编号按显示器物理原点的 X、Y 升序排列。多屏主图返回 `display` 与 `displayCount`。首次默认附加其他屏幕的编号概览，可用 `overview: true` 再次请求。概览只有 `mediaType`、`bytes`、`data`，不登记为操作截图。

切换屏幕或布局改变会作废旧截图，若执行器因此释放拖动，结果包含 `dragReleased: true`。观察不会移动指针或转移键盘焦点。

桌面操作以最新截图左上角为原点。点击、移动、滚动和按下鼠标直接传截图上的像素 `x, y`。

`capture_desktop.waitForChange` 接受 0 到 120000 的整数毫秒值，默认 0。首次观察、切屏或缺少同一显示范围的基准时直接截图。等待期间允许前台应用切换，最终采集时重新记录并校验前台窗口。每屏相对上一张主图比较亮度，概览和等待中的采样帧不参与坐标登记。超时正常返回一次最新截图，用户介入仍按中断处理。

| 方法 | 作用 |
|---|---|
| `capture_desktop` | 采集指定范围，默认原始像素，返回 `desktop-<n>`、物理原点、编码和源尺寸及 JPEG 数据 |
| `desktop_click` / `desktop_move` / `desktop_scroll` | 坐标动作 |
| `desktop_mouse_down` / `desktop_mouse_up` | 按下 / 抬起，供拖拽句柄使用 |
| `desktop_drag` | 按 `path` 依次拖过一串点 |
| `desktop_type_text` / `desktop_press_key` / `desktop_paste` | 文本与按键 |
| `desktop_cancel` | 取消进行中的操作，释放会话持有的鼠标键 |
| `desktop_close` | 释放按住的键和桌面截图；回合租约仍由 session/turn 管理 |

```jsonc
// desktop_click / desktop_move / desktop_mouse_down
{"x": 400, "y": 300}
{"x": 400, "y": 300, "button": "left", "clickCount": 2}
// desktop_scroll：120 是一格，正 X 向右、正 Y 向下
{"x": 400, "y": 300, "deltaX": 0, "deltaY": 360}
// desktop_mouse_up：不带坐标，位置就是当前光标处
{"button": "left"}
// desktop_drag：独立 SDK 的物理桌面坐标路径，至少两个点
{"path": [{"x": 200, "y": 300}, {"x": 300, "y": 300}, {"x": 400, "y": 300}],
 "screenshotId": "desktop-1"}
// desktop_type_text / desktop_paste
{"text": "hello"}
// desktop_press_key
{"key": "Return"}
```

`button` 接受 `"left" | "right" | "middle" | "l" | "r" | "m"`。

四条强制规则：

1. **坐标操作需要桌面截图**。首次截图前可直接向当前焦点发送按键、文本或粘贴。模型客户端刷新截图失败后，须重新截图成功才能继续输入。
2. **平铺 `x, y` 使用最新截图的编码像素**，范围是 `[0, width) × [0, height)`。helper 根据该图的实际尺寸和虚拟桌面原点定位；调用方直接传图上的点。
3. **旧 SDK 的嵌套 `point` 仍使用物理桌面坐标**。`point` 和 `desktop_drag.path` 可附 `screenshotId` 引用最近 8 张中的一张，省略时使用最新截图；平铺坐标不能混用 `point` 或 `screenshotId`。
4. **`clickCount` 限 1..3**，右键不支持多击。

`desktop_click` 和 `desktop_mouse_down` 的平铺坐标在派发前还会核对局部画面。执行器在本回合保留最新桌面主图的物理像素亮度，按落点所在显示器裁剪 192 × 32 像素区域。至少 80 个像素的亮度相差超过 48 时，返回 `-32001`、`kind: observation_invalidated` 和 `dispatched: not_sent`。调用方重新观察后再定位。此检查依据局部亮度变化，无法区分区域外的变化和外观相同的目标。旧式物理 `point` 和 `desktop_drag.path` 继续使用原有截图几何校验。

桌面指针操作会检查落点是否属于真实显示器以及命中进程的输入权限。普通点击仍一次派发，独立移动和拖动会核对实际指针位置。桌面键盘输入检查原生焦点、目标进程权限和已按下的修饰键。逐字输入过程中及写入剪贴板后重新确认焦点。部分输入失败时，`input_outcome_unknown` 携带 `possibly_sent` 和已发送前缀的说明。

桌面模式下，`DesktopCell` 遇到输入前的 `foreground_changed`、`keyboard_focus_changed`、`observation_invalidated` 或输入结果 `possibly_sent` 时跳过剩余脚本，保留回执并请求新图。截图成功后，模型可在下一次回复中按新图继续。截图失败时先单独观察。指针停稳后，原生执行器会在首次观察时清除失效记录并接受新图，观察期间再次发生的用户输入仍会中断本次观察。

`drag_handle()` 在 Sky 里不带对应方法——客户端 JS 用 `desktop_mouse_down` →
`desktop_move` → `desktop_mouse_up` 自己拼一个状态机。这里相同：`ComputerUseService`
上的 `dragHandle()` 走这三个原语，helper 不保存句柄状态。

回执：

```jsonc
{ "dispatched": "sent" | "possibly_sent", "route": "send_input", "point": {...} }
{ "dispatched": "sent", "route": "send_input", "held": "left" }
{ "dispatched": "sent", "route": "clipboard", "chars": 5 }
```

### 系统光标

```jsonc
// suppress_system_cursor：抑制整机会话的系统光标
{}
// → {"suppressed": true, "childPid": 12345}

// restore_system_cursor：从当前活动光标方案复原
{}
// → {"suppressed": false}
```

抑制由 helper 的**专职子进程**执行（`--system-cursor-manager --parent-pid <pid>`
自调用）。父进程消失时子进程立刻复原再退出——helper 崩溃不会让光标永久消失。

### 覆盖层

```jsonc
// start_overlay：铺满虚拟桌面并显示状态条
{}   // → {"overlay": true, "pid": ..., "bounds": {...}}

// stop_overlay
{}   // → {"overlay": false}

// overlay_cursor：移动自绘光标；pulse 时画一次点击波纹
{"x": 400, "y": 300, "pressed": false, "pulse": true}

// overlay_pill：状态条文本；省略 text 隐藏
{"text": "Luna is using your computer"}
```

覆盖层是独立进程（`lunacua-overlay.exe`），用 DirectComposition 画在不可激活
的置顶窗口上。它带 `WDA_EXCLUDEFROMCAPTURE`，所以模型截图里看不到自己的
光标。设备丢失时覆盖层自己重建并向 helper 发 `recreated` 事件。

### 标注和用户引导

声明 `guide` 的执行器支持下列请求。桌面标注使用最新主图像素，窗口标注另传前台窗口的 `observationId` 与 `screenshotId`。同组最多 12 个标注，`label` 最多 120 个字符，`step` 为可选编号。

```jsonc
// annotate 在自主操作和引导中均可使用
{"annotations":[{"type":"rect","x":60,"y":80,"width":100,"height":36,"label":"保存","step":1}]}
// clear_annotations
{}
// guide_start 释放模型持有的键鼠，清除之前的观察
{}
// 先执行 capture_desktop 或 observe，查看截图后再调用 guide_step
{"annotations":[{"type":"circle","x":110,"y":98,"radius":18,"label":"点击保存"}],"waitFor":"click"}
```

支持 `rect`、`circle`、`arrow`（`from` 和 `to` 各含 `x,y`）、`label`（`x,y,label`）。覆盖层提交绘制并收到 `presented` 回执后开始等待。`click` 等待首个目标内左击，`drag` 等待从目标开始的拖动，`scroll` 等待滚动，`input` 等待键盘活动停止 700 毫秒，`confirm` 等待 F8。仅保留本步需要的事件种类、位置和时间。

`guide_step` 清除标注后返回 `{"status":"observed"}` 或 `{"status":"timeout"}`。`timeoutMs` 默认和上限为 120000。收到交互后宿主等待刷新，重新获取截图并检查操作效果。引导租约禁止输入、激活、启动应用、改写策略或直接切换回自主操作。结束此回合后才可获取新的控制租约。Escape 仍立即中断。

### 稳定性

```jsonc
// wait_for_stable
{"windowId": "win32:0x00041A0C", "timeoutMs": 5000, "stableSamples": 2}
```

返回：

```jsonc
{"stable": true, "elapsedMs": 1240, "samples": 3}
```

**不做语义判断**。「这个操作成功了吗」由模型在重新观察后自己判断。执行器只保证读到的是稳定后的状态。

`stableSamples` 的含义：连续 N 次采样的窗口内容哈希一致，才算稳定。

### 审批

列出窗口只返回元数据。读取窗口内容、激活窗口或向窗口输入，先检查目标应用策略；需要审批时，原请求返回错误：

```jsonc
{
  "jsonrpc": "2.0",
  "id": 3,
  "error": {
    "code": -32012, "message": "computer use needs approval for notepad.exe (low)",
    "data": {
      "kind": "approval_required", "dispatched": "not_sent", "approvalId": "<nonce>",
      "approvalRequest": { "app": "notepad.exe", "displayName": "记事本", "riskLevel": "low",
                           "allowPersistentApproval": false, "kinds": [] }
    }
  }
}
```

LivingFairy 为自主操作和重置请求 `tool:computer_run` 授权，为只读引导单独请求 `tool:computer_guide` 授权。工具获准后，适配器将专属 helper 内存策略中的默认 `approve` 改为 `allow`，其余字段原样保留。不写策略文件，也不影响其他宿主。管理员显式拒绝的目标直接返回错误。

独立 SDK 宿主保留原生审批协议。宿主批准后追加 `approvalId` 恢复同一请求；helper 校验方法、参数及应用身份，重新核对观察与前台。票据在使用、下一条请求或回合结束时失效。

```jsonc
{"jsonrpc":"2.0","id":4,"method":"activate_window","params":{"windowId":"<原窗口>","expectedForeground":"<原前台>","approvalId":"<nonce>"}}
```

### 展示事件

**由 L2 在调用 OS 输入 API 的那一刻发出**：

```jsonc
{
  "jsonrpc": "2.0",
  "method": "event.dispatch",
  "params": {
    "sessionId": "default",
    "observationId": "obs_7f3a",
    "kind": "click",
    "route": "send_input",
    "point": {"x": 400, "y": 300},        // 物理像素，屏幕坐标
    "windowId": "win32:0x00041A0C"
  }
}
```

还有状态事件：

```jsonc
{"jsonrpc": "2.0", "method": "event.state", "params": {"phase": "observing" | "acting" | "idle" | "interrupted" | "expired" | "user_takeover"}}
```

派发通知记录输入投递；状态通知报告会话阶段。

### 生命周期

```jsonc
// capabilities
{}

// interrupt  （等价于物理 Escape）
{}

// shutdown
{}
```

## 错误码

沿用 JSON-RPC 标准码 + 自定义业务码：

| code | 含义 |
|---|---|
| `-32700` | JSON 解析失败 |
| `-32600` | 无效请求 |
| `-32601` | 方法不存在 |
| `-32602` | 参数无效 |
| `-32603` | 内部错误 |
| `-32000` | 用户中断（物理 Escape） |
| `-32001` | 观察已失效（stale observation） |
| `-32002` | 元素已失效（stale element） |
| `-32003` | helper 世代不匹配 |
| `-32004` | 窗口不存在或已关闭 |
| `-32005` | 窗口已最小化 |
| `-32006` | 检测到用户输入 |
| `-32007` | 权限不足（UIPI） |
| `-32008` | 会话已结束 |
| `-32009` | 操作超时，结果未知 |
| `-32010` | 后台输入不可用 |
| `-32011` | 被访问策略拒绝（策略或 URL 规则） |
| `-32012` | 需要用户审批；`error.data.approvalRequest` 给出应用与风险 |

`-32009` 表示在截止时间前未取得确定结果。调用方应先重新观察；原输入已生效时，直接重试会重复执行。

## 错误文案

模型收到英文错误文案，并据此选择重新观察、更新引用或结束操作。见[错误文案说明](../05-operations/error-messages.md)。

## 进程契约

```
lunacua-helper [--parent-pid <pid>]
```

- `--parent-pid`：监视父进程，消失即退出
- stdin EOF → 优雅退出，退出码 0
- 被物理 Escape 打断 → 退出码 **130**
- 帧读写失败或回合清理失败 → 将原因写入 stderr，退出码 1

开发机可设置 `LUNA_HELPER_BIN` 指定 helper 路径。未指定时，SDK 从当前平台包解析二进制。

## 容量限制

宿主写入的请求帧上限为 8 MiB，helper 返回的响应帧上限为 64 MiB。长度按载荷字节数计算，超限时传输层拒绝该帧。具体检查见 [Rust 帧读写](../../crates/lunacua-helper/src/framing.rs)和 [TypeScript 传输层](../../packages/core/src/transport.ts)。

窗口截图和系统音频的 RPC 响应只传一份 Base64 `data`。直接使用 `Transport` 或标准输入输出协议时，按 `mediaType` 和 `data` 拼接 Data URL。SDK 的 `Session.observe()` 和 `Session.stopAudioRecording()` 分别补全 `screenshots[].url` 和 `dataUrl`。桌面截图沿用原有的 `data` 字段。

系统回放录音输出 24 kHz、16 位双声道 PCM WAV。静音包按实际帧数计入录音，采样余数跨包保留。录制时长默认 60 秒，最多 300 秒，达到上限的最后一包只保留剩余帧。

## 【未决】

1. `event.dispatch` 里的 `point` 是屏幕坐标还是窗口相对坐标？倾向屏幕坐标（展示层直接用），但需要确认多显示器场景。
2. 是否需要 `observation.diff`？当前调用方可读取完整观察；评估增量协议前需测量大树的传输与解析成本。

## Windows 桌面图标与启动器

Windows helper 使用 `desktopScreenshotPixels` 声明支持平铺截图坐标。`capture_desktop` 返回当前画面。系统快捷键通过 `desktop_press_key` 发送；ChatLuna 在全桌面模式下将模型选定的像素原样传给 `desktop_click`，随后可在同一次工具调用中读取新画面。窗口枚举与窗口观察属于窗口模式；该区分由 ChatLuna 宿主执行，独立协议客户端仍按 RPC 调用。

窗口内的 `click` 支持可选的 `clickCount` 和 `expectApp`。预期应用从 Windows 应用目录的唯一显示名解析。声明交接的点击投递后，`handoffWindowId` 表示核实的目标前台窗口，仅用于后续重新观察；获得窗口引用不授予读取或输入权。不能确认交接时保留投递状态，返回警告，当前 JS 回合只读，不重放点击。

若点击后原窗口一直持有前台，且能从程序路径定位唯一的后台窗口，返回 `availableWindowId`。这能用于枚举后显式激活已有窗口；不能据此宣称程序是新启动的。启动器自动隐藏期间，允许焦点经过 Explorer 桌面或任务栏；只有源面板确已隐藏、期间没有其他输入且最终前台属于预期程序，才确认交接。
