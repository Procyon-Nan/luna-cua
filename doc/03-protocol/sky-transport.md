# Sky 传输协议规范

逆向自 `@oai/sky@0.7.17` 的 JS 传输层与 helper 二进制字符串。这是 luna-cua 协议设计的事实基础。

## 第一条：Sky 有两套完全独立的传输

| | spawn 传输（默认） | native pipe（`SKY_CUA_NATIVE_PIPE=1`） |
|---|---|---|
| 谁是服务端 | 每次 spawn 一个 helper 进程 | 已存在的本机服务 |
| 进程生命周期 | 客户端管（spawn/kill/unref/parent-pid） | 客户端不管 |
| 帧格式 | **NDJSON**（`\n` 分隔） | **u32 LE 长度前缀** |
| 信封 | 自定义 `{id, method, params, meta?}` | **JSON-RPC 2.0**，外层 `method:"request"` |
| 预算元数据 | 有 `x-oai-cua-request-budget-ms` | 无 |
| 审批 | 响应里带 `approvalRequest`，客户端弹窗后**重发** | 服务端主动发 `requestComputerUseApproval` |
| 请求串行化 | 无，并发写 stdin 按 id 匹配 | 有，promise 链串行 |
| 桌面会话 | 支持 | **禁止**（构造即抛） |

两条传输实现**同一套 method/params**，只是信封不同。

## 帧格式

### spawn 传输：NDJSON

编码【读到 `helper_transport.js:1` 的 `q`】：

```js
const line = `${JSON.stringify({ id, method, params, ...(meta ? { meta } : {}) })}\n`
child.stdin.write(line, "utf8", cb)
```

解码【同一文件的 `P`】：

```js
buf += chunk                          // utf8 字符串累加（setEncoding("utf8")）
while ((i = buf.indexOf("\n")) !== -1) {
  const line = buf.slice(0, i).trim()
  buf = buf.slice(i + 1)
  if (line !== "") handleLine(line)   // JSON.parse
}
```

规则：

- 分隔符 `\n`（0x0A），`\r` 会被 `trim()` 吃掉
- **没有长度前缀，没有字节序问题**
- 一次 `data` 事件可能含多帧，半帧留缓冲 → 天然处理粘包/拆包
- 客户端侧**不设最大帧长**

服务端侧限制【读到，**Swift helper** 二进制字符串】：

```
computer use stdin line exceeded 1 MiB
computer use stdin queue exceeded 64 requests
computer use stdout queue exceeded 16 MiB
computer use request queue exceeded 64 requests
computer use window event exceeded 128 KiB
computer use hotkey event exceeded 1 KiB
```

**这组限制属于 Swift helper，不属于 Rust helper。** 已在 `codex-computer-use-swift.exe` 里逐条定位；`codex-computer-use.exe`（Rust，window2 后端）里没有对应文案。

所以它实际约束的是 **`windows_desktop` 全桌面会话**，不是 window2 的默认路径。此前文档把它当作 window2 的传输限制，是错的。

window2 走 Rust helper，Rust 侧没有可读的帧长/队列上限文案——限制值未知。已知的只有 JS 客户端侧那两个常量：请求侧 8 MiB（`frame is too large`）、读侧 64 MiB（`u32` 解码前检查）。

### 长度上限汇总

| 位置 | 值 | 适用 |
|---|---|---|
| JS 客户端写侧（native pipe） | 8 MiB | 仅 `SKY_CUA_NATIVE_PIPE=1` |
| JS 客户端读侧（native pipe） | 64 MiB | 同上 |
| Swift helper stdin 单行 | 1 MiB | `windows_desktop` |
| Swift helper stdout 队列 | 16 MiB | `windows_desktop` |
| Swift helper 请求队列 | 64 条 | `windows_desktop` |
| Rust helper | **未知** | window2 |

### native pipe：u32 LE 长度前缀

编码【读到 `computer_use_client.js:1`】：

```js
const payload = Buffer.from(JSON.stringify(msg), "utf8")
if (payload.length > 8388608) throw new Error(`... frame is too large: ${payload.length}`)
const out = Buffer.alloc(4 + payload.length)
out.writeUInt32LE(payload.length, 0)      // 小端 u32
payload.copy(out, 4)
```

解码：

```
while (pending >= 4) {
  len = buf.readUInt32LE(0)
  if (len > 67108864) throw `... frame is too large: ${len}`   // 64 MiB
  if (pending < 4 + len) return                                 // 半帧，等
  msg = JSON.parse(buf.subarray(4, 4+len).toString())
  buf = buf.subarray(4+len)
}
```

- 写侧上限 8 MiB，读侧上限 64 MiB
- 前缀**不含**自身 4 字节；长度是 UTF-8 字节数
- macOS 版实现规则完全一致（8 MiB），可交叉验证这是通用约定

## 消息格式

### spawn 传输：自定义信封，**不是**标准 JSON-RPC

请求：

```json
{
  "id": 1,
  "method": "desktop_click",
  "params": {"x": 100, "y": 200, "mouse_button": "left", "click_count": 1, "operation_id": "<uuid>"},
  "meta": {"session_id": "...", "turn_id": "...", "x-oai-cua-request-budget-ms": 10000}
}
```

- `id`：传输实例自增整数，**从 1 开始**
- `meta`：仅当存在时带上；内容 = `codexTurnMetadataFromRequestMeta()` 的结果整体 + `"x-oai-cua-request-budget-ms": timeoutMs`

响应，**三种互斥形态**【读到 `helper_transport.js:1` 的 `U`】：

```json
{"id": 1, "ok": true,  "result": <any>}
{"id": 1, "ok": false, "approvalRequest": {"app": "<id>", "displayName": "<name>", "riskLevel": "low|high", "allowPersistentApproval": false}}
{"id": 1, "ok": false, "error": "<string>"}
```

判定顺序：

1. `ok` 为真值 → 取 `result`
2. `ok` 假且 `approvalRequest` 形状合法（`app` 非空字符串）→ 走审批重试
3. `ok` 假且 `error` 是字符串 → 以该字符串 reject
4. `id` 不是 number → 当作**无请求事件**，广播给 `onEvent` 监听者
5. `id` 是 number 但无对应 pending → 静默丢弃

### native pipe：JSON-RPC 2.0

客户端请求：

```json
{
  "id": 1,
  "jsonrpc": "2.0",
  "method": "request",
  "params": {
    "codexTurnMetadata": <meta|null>,
    "method": "desktop_click",
    "params": {...}
  }
}
```

**外层 method 恒为 `"request"`，真正的 method 在 `params.method`。**

服务端 → 客户端审批请求：

```json
{"id": "<string-uuid>", "method": "requestComputerUseApproval", "params": {...}}
```

判据是 `method === "requestComputerUseApproval" && typeof id === "string"`——**用字符串 id 与数字请求 id 区分**。

客户端审批回包：

```json
{"id": "<同一字符串 id>", "jsonrpc": "2.0", "result": <createElicitation 返回值>}
{"id": "<同一字符串 id>", "jsonrpc": "2.0", "error": {"code": -32000, "message": "..."}}
```

审批期间所有 pending 请求的 timeout 被 clearTimeout，审批结束后按原 `timeoutMs` **重新计时**。

## 方法全集

### window2（`target: "windows"`）

| method | params | 备注 |
|---|---|---|
| `activate_window` | `{window}` | 前台化 + 聚焦 |
| `get_window_state` | `{window, include_screenshot, include_text}` | 两者皆 false 时客户端先抛 TypeError |
| `list_apps` | `{}` | |
| `list_windows` | `{}` | |
| `get_window` | `{id, app?}` | 按 id 重新水化 |
| `launch_app` | `{app}` | 不经 shell |
| `click` | `{window, x, y, screenshotId?, click_count, mouse_button}` | 坐标点击，x/y 经 `Math.round` |
| `click_element` | `{window, element_index, click_count, mouse_button}` | 元素点击，**独立 RPC** |
| `scroll` | `{window, x, y, screenshotId?, scrollX, scrollY}` | |
| `drag` | `{window, from_x, from_y, to_x, to_y, screenshotId?}` | |
| `press_key` | `{window, key}` | `+` 分隔和弦 |
| `type_text` | `{window, text}` | |
| `perform_secondary_action` | `{window, element_index, action}` | |
| `set_value` | `{window, element_index, value}` | |
| `start/stop_audio_recording` | — | 仅 `SKY_ENABLE_AUDIO=1` |
| `end_turn` | `{}` | 回合结束 |

### desktop（`target: "windows_desktop"`）

| method | params |
|---|---|
| `desktop_get_screenshot` | `{operation_id}` |
| `desktop_click` | `{x, y, mouse_button?, click_count?, operation_id}` |
| `desktop_move` | `{x, y, drag_id?, operation_id}` |
| `desktop_mouse_down` | `{x, y, drag_id, operation_id}` |
| `desktop_mouse_up` | `{drag_id, operation_id}` |
| `desktop_scroll` | `{x, y, delta_x?, delta_y?, operation_id}`（120 = 一格） |
| `desktop_type_text` | `{text, operation_id}` |
| `desktop_press_key` | `{key, operation_id}` |
| `desktop_paste` | `{text, operation_id}` |
| `desktop_cancel` | `{operation_id, drag_id?}` |
| `desktop_close` | `{}` |

`operation_id` = `crypto.randomUUID()`，**每个输入请求一个新 UUID**。`drag_id` 在同一手势内复用。

### Swift helper 存在但 JS 从不调用

【读到，二进制字符串】`desktop_cleanup_mouse_up`、`desktop_prepare_input`、`service_info`、`diagnostic_state`、`get_capture_border_access`、`request_capture_border_access`，以及一整批 `appshot` 方法。

### 【未决】`desktop_close` / `desktop_cancel` 字面量缺失

Swift 二进制里的 `desktop_` 字面量只有 12 种，**没有** `desktop_close`、`desktop_cancel`（ASCII 与 UTF-16 都搜过，0 命中）。但 JS 确实会发这两个方法。

两种可能：服务端用前缀+后缀分派，或版本偏移。**重新实现时两个都必须实现**，因为客户端一定会发。

## 进程启动

### 命令行

```
<helper> [args...] --parent-pid <node进程pid>
```

`--parent-pid` **永远追加在最后**。若调用方显式传了 `helperCommand`，则不再追加。

Swift helper 的 CLI 文案【读到】：`Usage: codex-computer-use [--parent-pid <pid>]`、`--parent-pid requires a process ID`、`invalid parent process ID: `、`unknown argument: `、`unexpected extra argument: `。另有内部参数 `--system-cursor-manager`、`--previous-notify`。

**`--parent-pid` 语义**【推断】：helper 监视父进程句柄，父进程消失即自行退出。Swift 有 `WindowsParentProcessMonitor`、`create parent process monitor failed with Win32 error`。

### spawn 选项

```js
spawn(helperCommand, helperArgs, {
  env: helperEnv ? { ...process.env, ...helperEnv } : undefined,
  stdio: ["pipe", "pipe", "pipe"],
  windowsHide: true,
})
child.unref()
unref(child.stdin); unref(child.stdout); unref(child.stderr)
process.once("exit", () => { if (child.exitCode == null) child.kill() })
```

要点：`windowsHide: true` 不弹控制台；`unref()` 不阻止宿主退出；`env` 与 `process.env` **合并**不是替换。

### 环境变量

| 变量 | 作用 |
|---|---|
| `SKY_WINDOWS_FULL_DESKTOP=1` | desktop 传输总是注入；未启用时 `desktop_*` 报 `Full desktop is not enabled` |
| `SKY_CUA_NATIVE_PIPE=1` | 切到 native pipe |
| `SKY_CUA_NATIVE_PIPE_DIRECTORY` | native pipe 目录，必需 |
| `OAI_SKY_WINDOWS_BIN` | 覆盖 helper 绝对路径 |
| `SKY_ENABLE_AUDIO=1` | 启用音频方法 |
| `CODEX_HOME` | 回合标识、中断标记目录 |

## 回合语义

### turnKey 的构造

```
turnKey = codexHome + "\0" + conversationId + "\0" + turnId
```

其中 `conversationId = meta.session_id`、`turnId = meta.turn_id`，两者都必须是非空字符串，否则视为「无回合」。

### `end_turn` 的三处触发

1. **传输层自动补偿**：检测到 turnKey 变化时，用**旧回合**的 meta 发一次 `end_turn`
2. **nodeRepl 的 turn-ended 回调**：`timeoutMs: 4000`
3. **`end_turn` 自己完成后清理状态**

若没有 helper 子进程或子进程已退出，`end_turn` 是**免费空操作**。

### `end_turn` 在服务端做什么【读到，二进制字符串】

- 终止本回合的 cursor overlay 动画：`cursor movement ended with the turn`
- 释放本回合的窗口输入租约：`Another Computer Use input mode is active; close it or end the turn before switching modes`
- 释放按住未放的鼠标键与取消未完成的 guarded input
- 结束 audio 录制上下文

### 为什么必须发

helper 持有**跨请求的物理状态**：按住的鼠标键、窗口输入租约、cursor overlay、剪贴板快照、audio 录制。这些状态的作用域是「回合」。

若新回合请求直接到来而不先 `end_turn`，旧回合按住未放的键会污染新回合输入，租约会一直阻塞其它会话。

### 服务端侧的第四条围栏

【读到】Rust helper 有 `Local\CodexComputerUseTurnEnded-` 命名事件与 `--previous-notify` 参数。

【推断】helper 把自己写成 Codex 的 `notify` 钩子（保留旧命令，用 `--previous-notify <旧命令> turn-ended <payload>` 串联）。Codex 回合结束时调用该钩子 → helper 找到 turn key → Signal 命名事件 → 此后同回合请求返回 `Computer Use is no longer available in this turn because the turn has ended`。

**这解释了为什么光靠客户端 `end_turn` 不够**：Codex 可能在客户端毫无察觉时结束回合。

luna-cua 没有 Codex，这一层可以不要，但**回合概念本身要保留**，因为物理状态的清理语义依赖它。

## 审批

### 服务端判据

需要审批时返回：

```json
{"id": 1, "ok": false, "approvalRequest": {
  "app": "<id>", "displayName": "<name>",
  "riskLevel": "low|high", "allowPersistentApproval": true
}}
```

客户端在**下一次**请求的 `meta` 里回填 `x-oai-cua-approved-app = app`，服务端据此放行。

其他审批结果码【读到，Swift 侧键名】：`deniedBySystem`、`notDeclaredByApp`、`deniedByUser`、`userPromptRequired`、`allowed`、`unsupportedMethod`、`windowAppMismatch`、`windowNotFound`。

### 客户端弹窗请求体

```json
{
  "message": "Allow Codex to use <displayName>?",
  "meta": {
    "codex_approval_kind": "mcp_tool_call",
    "connector_id": "computer-use",
    "connector_name": "Computer Use",
    "persist": ["session", "always"],
    "riskLevel": "low",
    "tool_params": {"app": "<app id>"},
    "tool_params_display": [{"name": "app", "display_name": "App", "value": "<displayName>"}]
  }
}
```

音频特例（`app === "computer-audio"`）：message 改为询问录音，`persist` 恒为 `["session"]`（不允许持久授权）。

### 粒度

**应用标识**级（可执行名 / AUMID / `.exe` 全路径），不是窗口级，不是方法类别级。一次批准覆盖该 app 在本回合的所有动作，持久化后覆盖全局。

`riskLevel` 只有 `low`/`high` 两档。

## 中断（物理 Escape）

### 常量

```
Computer Use was stopped by the user with the physical Escape key. Stop your work,
do not call further Computer Use tools in this turn, and send a final message noting
that the user stopped Computer Use.
```

这条字符串在 JS 与**两个 helper 二进制里各出现一次**——双向字面量比对是协议的一部分。

### 三条发现路径

1. **响应错误文案**等于该常量（desktop 会话接受无句号短版）
2. **退出码 130**：`child.on("exit", (code) => { if (code === 130) writeMarker(...) })`
3. **标记文件存在性**：每个非豁免请求发送**前**检查

标记文件路径：

```
$CODEX_HOME/cache/computer-use/interrupts/<sanitized conversation_id>/<sanitized turn_id>
```

清洗规则：`[^A-Za-z0-9._-] → "_"`。

写标记文件的目的是让**新 spawn 的 helper** 也知道该回合已被打断。

### 豁免方法

```js
isLifecycle = desktopSession && ["desktop_cancel", "desktop_close", "close"].includes(method)
```

这些方法既不检查标记文件、也不做回合切换、也不被拦截。

### 粘滞行为

- 传输层记住被打断的回合，同回合后续请求**立即** reject，不发往 helper
- 换回合自动清除
- 桌面客户端置 `escapeStopped = true`，随后**所有**方法直接 reject，同时发 `desktop_close` 释放物理状态

## 超时

### 默认值

```js
function defaultTimeout(method) {
  switch (method) {
    case "desktop_get_screenshot":
    case "desktop_type_text":
    case "desktop_paste":
    case "launch_app":            return 15000
    default:                      return 10000
  }
}
```

优先级：`opts.timeoutMs` > 构造参数 > `defaultTimeout(method)`。

### 超时后果

```js
const err = new Error(`computer-use request timed out: ${method}`)
if (preserveHelperOnTimeout) { pending.delete(id); reject(err) }        // 只杀这一个请求
else { cleanup(child); child.kill(); rejectAll(err, child) }            // 整棵 pending 全灭
```

**`preserveHelperOnTimeout: true`** 语义 = 超时不杀进程，进程内的物理状态（按住的键、拖拽、租约）继续存在，交给调用方决定下一步（通常 `desktop_cancel`）。桌面会话固定为 true。

文本前缀 `computer-use request timed out: ` 是**可判别契约**——`desktop_client.js` 用 `startsWith()` 决定是否跳过鼠标释放清理。

## 进程共享

模块级 `Map`，key = `JSON.stringify({helperArgs, helperCommand, timeoutMs})`：

- 相同配置的多个 window2 client **共用一个 helper 进程**，refCount 计数
- `closeTransport()` 递减，归零才真正关闭
- desktop 客户端**永不共享**
- `timeoutMs` 参与 key ⇒ 不同超时值会得到**不同进程**

## 可据以重新实现的最小契约

**必须实现**

1. 命令行接受 `--parent-pid <pid>`；父进程消失即退出；stdin EOF → 退出
2. 读 stdin 按 `\n` 切行（每行 ≤ 1 MiB，队列 ≤ 64）；写 stdout 每行一个 JSON 对象（队列 ≤ 16 MiB）
3. 请求 `{id, method, params, meta?}`；`meta.session_id`/`turn_id` 决定回合
4. 响应严格三选一：`{id, ok:true, result}` / `{id, ok:false, approvalRequest}` / `{id, ok:false, error:"<string>"}`
5. **错误文案几乎全是给模型看的英文指令**，不要改成人类向措辞。完整文案池见 [../05-operations/error-messages.md](../05-operations/error-messages.md)
6. 状态机约束：必须持有「当前按下的鼠标键 / 进行中 drag_id / 当前 operation / 当前回合」
7. `desktop_get_screenshot` 返回 JPEG data URL（客户端用正则硬校验，PNG 判非法）
8. `end_turn` 释放本回合的按键/租约/overlay；重复调用幂等
9. 中断写标记文件，使新进程也能拒绝已中断回合

**建议**

- 一个 helper 进程服务多个逻辑 client；桌面会话独立进程
- 所有超时都是客户端侧的；服务端应有自己的看门狗，宁可返回「可能已生效」的错误也不要无限阻塞