# luna-cua 协议

luna-cua 自己的传输协议。设计依据见 [../03-protocol/sky-transport.md](../03-protocol/sky-transport.md)（Sky 的实现）与 [../02-design/architecture.md](../02-design/architecture.md)。

## 与 Sky 的差异

| | Sky | luna-cua |
|---|---|---|
| 帧格式 | Windows NDJSON / macOS u32 LE | **统一 u32 LE** |
| 信封 | 自定义 `{id, method, params, meta}` | **JSON-RPC 2.0** |
| 回合 | `meta.session_id` + `meta.turn_id` | 显式 `session.start` / `session.end` |
| 预算 | `meta["x-oai-cua-request-budget-ms"]` | JSON-RPC 默认超时机制 |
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

选 u32 LE 而非 NDJSON 的理由：截图经 base64 后整条消息要压成一行，字符串拷贝与 `JSON.parse` 成本随图像线性增长；二进制帧天然可行；解析无需扫描。Sky 自己的 macOS 后端也用 u32 LE（`targets/mac/native-pipe.js` 里同样的 8 MiB 写侧上限，`targets/mac/client.js` 里 `apiVersion` 默认值 `CodexComputerUseIPC-5`），是同一个结论的两个独立实例。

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
{"turnId": "optional"}

// turn.end
{}
```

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

`list_windows` 在同一响应中返回窗口列表和 `foregroundId`。Explorer 桌面返回桌面表面 ID；明确返回 `null` 时，本回合只读。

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

启动走两条通道：**AUMID 交给 `IApplicationActivationManager`**（失败会给出
`HRESULT`，不像 `ShellExecuteW` 只返回一个「大于 32 就算成功」的伪值），其余
交给 shell。

### 观察

窗口观察与输入需要有效回合；`session.start` 同时进入第一个回合。仅请求截图时，成功结果含图像，`tree` 为空字符串、`elements` 为空对象；捕获失败返回错误。同时请求树和图时，普通捕获失败通过 `degraded` 说明，焦点或窗口几何失效则拒绝该观察。

```jsonc
// observe
{
  "windowId": "win32:0x00041A0C",
  "includeTree": true,          // 默认 true
  "includeScreenshot": false,   // 默认 false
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
    "url": "data:image/jpeg;base64,...",
    "data": "...",                      // base64，不含 data: 前缀
    "originX": 397, "originY": 1,       // 裁剪区域在屏幕上的物理像素原点
    "width": 800, "height": 431,        // 编码后的像素尺寸
    "sourceWidth": 2560, "sourceHeight": 1380   // 缩放前的物理尺寸
  }]
}
```

`selectedElements` 是选区覆盖的元素。多选控件（列表、表格、缩略图视图）里
「选中了什么」是元素集合而不是字符串，`selectedText` 拿不到这些。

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

// capture_desktop：整桌面截图，不需要窗口。返回的 id 形如 `desktop-1`，
// 桌面级坐标动作必须引用它。
{"maxWidth": 1600}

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

全桌面会话没有目标窗口，所以校验换成**截图引用**。方法集合与 `@oai/sky` 的
`Desktop.Client`（`types/Desktop.d.ts`）一致：

| 方法 | 作用 |
|---|---|
| `capture_desktop` | 整桌面截图，返回 `desktop-<n>` |
| `desktop_click` / `desktop_move` / `desktop_scroll` | 坐标动作 |
| `desktop_mouse_down` / `desktop_mouse_up` | 按下 / 抬起，供拖拽句柄使用 |
| `desktop_drag` | 按 `path` 依次拖过一串点 |
| `desktop_type_text` / `desktop_press_key` / `desktop_paste` | 文本与按键 |
| `desktop_cancel` | 取消进行中的操作：松开可能按着的鼠标键 |
| `desktop_close` | 关闭桌面会话，回复 `stopped`（是否因 Escape 中断） |

```jsonc
// desktop_click / desktop_move / desktop_mouse_down
{"point": {"x": 400, "y": 300}, "screenshotId": "desktop-1"}
{"point": {"x": 400, "y": 300}, "screenshotId": "desktop-1", "button": "right", "clickCount": 2}
// desktop_scroll：120 是一格
{"point": {"x": 400, "y": 300}, "screenshotId": "desktop-1", "deltaX": 0, "deltaY": 360}
// desktop_mouse_up：不带坐标，位置就是当前光标处
{"button": "left"}
// desktop_drag：至少两个点，全部都要在截图区域内
{"path": [{"x": 200, "y": 300}, {"x": 300, "y": 300}, {"x": 400, "y": 300}],
 "screenshotId": "desktop-1"}
// desktop_type_text / desktop_paste
{"text": "hello"}
// desktop_press_key
{"key": "Return"}
```

`button` 接受 `"left" | "right" | "middle" | "l" | "r" | "m"`——单字母是 Sky
的正式取值，不是容错缩写。

四条强制规则：

1. **至少截过一次图**。一张都没有时任何输入动作 → `-32602`
   `Take a new desktop screenshot before sending input`（Sky 原文）。
2. **给了 `screenshotId` 就必须命中最近 8 张之一**，否则 → `-32602`
   `unknown screenshotId <id>`。省略时用**最近一张**——Sky 只维护「有没有截过
   图」这一个布尔条件，我们把「哪一张」也纳入校验。
3. **坐标必须落在该截图覆盖的屏幕区域内**（`originX/originY/width/height`）
   → 否则 `-32602` `(<x>, <y>) is outside screenshot bounds`（Sky 原文）。
4. **`clickCount` 限 1..3**，右键不支持多击。

为什么必须截图：窗口级动作能问 `WindowFromPoint`「这个点是不是你的」，
全桌面动作没有这个问题可问。确认「模型看到的坐标」与「实际点下去的坐标」是
同一套坐标系，唯一可靠的办法是要求它先产出一张图。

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

ChatLuna 适配器为此操作请求 `computer:application` 人工审批，绑定发起者、回合、应用、操作和目标。应用的 `riskLevel` 随请求展示；宿主使用 ChatLuna 的 `critical` 审批语义，低于 3 级的发起者直接拒绝，其他发起者遵循权限规则并由人批准单次操作。批准后，宿主以同一方法和相同参数追加 `approvalId` 发送一次。helper 校验请求内容和实际应用身份，按原观察及前台条件重新执行预检。票据在使用、下一条不同请求或回合结束时失效。拒绝、取消或等待超时均不投递输入。审批不会重新执行整段 JS；`possibly_sent` 不触发重试。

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
{"jsonrpc": "2.0", "method": "event.state", "params": {"phase": "observing" | "acting" | "idle" | "interrupted" | "expired"}}
```

**关键约束**：这些通知在动作投递点产生，不是事后补发。这样任何路径（含重试、未来新 API）都不会绕过展示。

### 生命週期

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

**`-32009` 特别重要**：它表达「超时了但动作**可能已经生效**」。调用方不能盲目重试，必须先重新观察。这对应 ZCode 的 `possibly_sent` 与 Sky 的 `WINDOWS_PASTE_OUTCOME_UNKNOWN`。

## 错误文案

错误文案是**给模型读的英文指令**，不是给人看的提示。见 [../05-operations/error-messages.md](../05-operations/error-messages.md)。

替换规则：含产品名的换（`Computer Use` → `Luna`），纯技术指令的留（`call get_window_state before using this window`）。

## 进程契约

```
luna-cua-helper [--session-dir <path>] --parent-pid <pid>
```

- `--parent-pid`：监视父进程，消失即退出
- stdin EOF → 优雅退出，退出码 0
- 被物理 Escape 打断 → 退出码 **130**
- 确认清理失败 → 非 0

环境变量：

| 变量 | 作用 |
|---|---|
| `LUNA_HELPER_BIN` | 覆盖 helper 路径（便于测试） |
| `LUNA_LOG_LEVEL` | `error`/`warn`/`info`/`debug`/`trace` |
| `LUNA_SESSION_DIR` | 会话状态目录（默认临时目录） |

**不设 `SKY_*` 或 `CODEX_*` 兼容变量**。luna-cua 不是 Sky 的 drop-in 替代，也不假装是。

## 容量限制

```
stdin frame  > 8 MiB    → 拒绝（-32600）
stdout frame > 64 MiB   → 终止连接
tree 文本    > 128 KiB  → 截断并标记 truncated: true
截图         > 4 MiB    → 降质重编码
待处理请求   > 64       → 拒绝（-32603）
```

树的字符预算比节点数预算更重要——ZCode 实测 Calculator 58 元素就有 9435 字符。

## 【未决】

1. `event.dispatch` 里的 `point` 是屏幕坐标还是窗口相对坐标？倾向屏幕坐标（展示层直接用），但需要确认多显示器场景。
2. 截图是否一并发送 bytes，还是只给 data URL？考虑 base64 开销（增大 33%）。
3. 是否需要 `observation.diff` 作为可选能力？目前决定不做，但大树场景可能需要。

## Windows 桌面图标与启动器

协议 2 的 Windows helper 使用 `desktopIcons` 声明 Explorer 桌面图标能力。`shell_show({expectedForeground})` 显式显示桌面；`shell_icons({})` 返回 `surfaceId`、`observationId` 和带名称、边界、ID 的图标。`shell_open({observationId,elementId})` 只双击这一观察中的可执行程序或其快捷方式。上述操作使用同一回合租约和 Explorer 应用策略。它们不通过程序路径直接启动应用。

窗口内的 `click` 支持可选的 `clickCount` 和 `expectApp`。预期应用从 Windows 应用目录的唯一显示名解析；桌面快捷方式则从原图标解析目标。声明交接的点击投递后，`handoffWindowId` 表示核实的目标前台窗口，仅用于后续重新观察；获得窗口引用不授予读取或输入权。不能确认交接时保留投递状态，返回警告，当前 JS 回合只读，不重放点击。

若点击后原窗口一直持有前台，且能从程序路径定位唯一的后台窗口，返回 `availableWindowId`。这能用于枚举后显式激活已有窗口；不能据此宣称程序是新启动的。启动器自动隐藏期间，允许焦点经过 Explorer 桌面或任务栏；只有源面板确已隐藏、期间没有其他输入且最终前台属于预期程序，才确认交接。
