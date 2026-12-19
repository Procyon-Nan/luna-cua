# Codex App CUA 传输协议（cua_repl / Sky / browser）

本文件描述从模型 MCP 工具一直到 Rust/Swift helper 与浏览器服务的全部本地传输层。样本：Codex App `26.1215.5372.0`，CUA 运行时 `@oai/sky@0.8.8`、`@oai/cua@0.2.10`、`@oai/cua-repl@0.1.9`、`@oai/browser-desktop@0.1.1`。宿主 Skydive 伴生应用的命名管道见 [skydive-windows-analysis.md](../01-reference/skydive-windows-analysis.md)。

## 一、五层通道总览

```text
① MCP / JSON-RPC（Codex app-server ↔ node_repl / cua_repl 进程）
② node_repl 信任服务 RPC（globalThis.nodeRepl.rpc("sky"|"browser", req)）
③ 宿主 native pipe（node_repl ↔ Electron 主进程，Windows Sky 路径）
④ helper stdio NDJSON（Electron 主进程 ↔ codex-computer-use.exe）
⑤ 浏览器服务 RPC（node_repl ↔ browser-desktop runtime，内部再连各浏览器 peer）
```

另有两类宿主侧通道：

- 浏览器访问 host 管道：`BROWSER_USE_ACCESS_PIPE_PATH`（Ed25519 签名认证）；
- 浏览器认证代理管道/socket：`BROWSER_AUTH_BROKER_SOCKET_PATH`；
- Skydive 设置管道（Windows）：`\\.\pipe\codex-skydive-<32 hex>`，`ChatGPT.exe` 主进程与 `Skydive.exe` 之间换行分隔 JSON、随机 token 握手，详见 [skydive-windows-analysis.md](../01-reference/skydive-windows-analysis.md)。

## 二、MCP 与 `cua_repl` 配置

### 1. unified 插件

```json
{
  "mcpServers": {
    "cua_repl": {
      "command": "cua_node/bin/node_repl.exe",
      "args": ["--require-browser-access"],
      "enabled": true,
      "enabled_tools": ["js", "js_reset", "turn_ended"],
      "omit_tools_from": ["code_mode", "deferred"],
      "startup_timeout_sec": 120,
      "tools": { "js": { "output_token_limit": 25000 } },
      "env_vars": [
        "BROWSER_USE_ACCESS_EXECUTOR_ID",
        "BROWSER_USE_ACCESS_PIPE_PATH",
        "BROWSER_USE_ACCESS_VERIFYING_IDENTITY",
        "CODEX_WINDOWS_REGISTERED_CORE"
      ],
      "env": { "...": "见下" }
    }
  }
}
```

宿主注入的关键环境：

| 变量 | 值/作用 |
| --- | --- |
| `CUA_REPL_ENABLED_SURFACES` | `browser`、`computer` 或 `browser,computer` |
| `CUA_REPL_BROWSER_ENV` | 可选 `codex-app|training|cloud|orbit` |
| `CUA_REPL_CONFIRMATION_POLICY_CONFIG` | JSON 字符串，按 key 提供确认政策 |
| `CUA_REPL_OMIT_CONFIRMATION_POLICY` | JSON `{"aeon":false}` 等 SKU 省略表 |
| `NODE_REPL_TRUSTED_SERVICES` | `{"browser":"@oai/browser-desktop/service","sky":"@oai/sky/service"}` |
| `NODE_REPL_JS_BANNER` | `await import("@oai/cua/tinyskyAlt");` |
| `NODE_REPL_TOOL_OVERRIDES` | 生成的 `js`/`js_reset` 工具描述 JSON |
| `NODE_REPL_NODE_MODULE_DIRS` / `NODE_REPL_NODE_PATH` / `NODE_REPL_TRUSTED_CODE_PATHS` | 自定义 Node/模块/可信路径 |
| `NODE_REPL_UNTRUSTED_ENV_ALLOWLIST` | 对不可信 JS 暴露的最小环境变量名单；包含 `CUA_REPL_*` 等 |
| `SKY_CUA_NATIVE_PIPE` / `SKY_CUA_NATIVE_PIPE_DIRECTORY` | 启用并指定 Windows Sky native pipe |
| `SKY_CUA_SERVICE_NATIVE_PIPE_PATH` | macOS Swift helper socket 路径覆盖（0.8.8） |
| `NODE_REPL_HOST_SERVICES_PIPE_PATH` | macOS native pipe 缺失时通过 host service `ensureService({service:"computer-use"})` 拉起服务（0.8.8） |
| `SKY_CUA_SERVICE_PATH` | macOS `launchServices.openApplication` 优先使用的 `Codex Computer Use.app` 路径（0.8.8） |
| `OAI_SKY_WINDOWS_API` | Windows target 覆盖：`windows|windows_3|windows_desktop`，并影响 `cua-repl` 指令选择 |
| `SKY_ENABLE_AUDIO` / `NODE_REPL_ENABLE_AUDIO` | 开启音频能力 |
| `SKY_AUDIO_MODEL_ALLOWLIST` | 允许调用音频的模型 ID 数组 |
| `BROWSER_USE_AVAILABLE_BACKENDS` | 可用浏览器后端列表 |
| `BROWSER_USE_CODEX_APP_BUILD_FLAVOR` / `_VERSION` | 宿主构建信息 |
| `BROWSER_USE_TINYSKY_ENABLED` | unified 开关 |
| `NODE_REPL_NATIVE_PIPE_CONNECT_TIMEOUT_MS` | native pipe 连接超时（当前 `1000`） |

### 2. legacy `node_repl`

旧 `computer-use` / `browser` 插件也使用 `node_repl` MCP 服务；宿主同样注入 `NODE_REPL_TRUSTED_SERVICES`、`NODE_REPL_TOOL_OVERRIDES`、`NODE_REPL_JS_BANNER` 等。unified surface 启用后，宿主移除对应旧 skill。

### 3. `node_repl` 扩展接口与内嵌源码

`node_repl.exe` 内嵌完整 JS 内核与信任 worker 源码，已从二进制字符串提取到 `tmp/codex-cu/reconstructed/node_repl/`。26.1215.5372.0 的 `node_repl.exe`（SHA-256 `c0df7d57…`，29,013,808 字节）中这 7 个脚本内容保持一致，仅换行格式为 CRLF：

| 文件 | 职责 |
| --- | --- |
| `kernel.js` | vm 持久 REPL 会话、单元格 ESM 编译、banner 执行、`nodeRepl.rpc` 与基础 `nodeRepl` 锁定全局 |
| `worker-runtime.js` | exec 状态、输出事件、`emitImage`/`emitAudio`、`requestMeta`、后台任务跟踪 |
| `privileged-node-repl.js` | 信任 worker 的 `nodeRepl` 扩展：`createElicitation`、`fetch`、`nativePipe`、`config`、`launchServices`、`otel`、`setResponseMeta` 等 |
| `privileged-node-repl-config.js` | `config.readToml/writeToml/read/readRequirements/prefetchRequirements/writeValue/batchWrite` 参数规范化 |
| `tracing.js` | 信任 worker 主循环：`service`、`turn_ended`、`run_hooks` 及信任服务消息分派 |
| `diagnostics.js`、`realmChecks.js`、`meriyah.umd.min.js` | 诊断源码脱敏、跨 realm 类型检查、JS 解析器 |

`globalThis.nodeRepl` 由基础层（`kernel.js` / `worker-runtime.js`）和信任层（`privileged-node-repl.js`）共同组成，属性均不可写且对象冻结：

```ts
// 基础层（非信任上下文可用）
nodeRepl.cwd: string
nodeRepl.env: Readonly<Record<string, string | undefined>>
nodeRepl.homeDir: string
nodeRepl.tmpDir: string
nodeRepl.requestMeta: Record<string, unknown> | null   // 当前 exec 的元数据
nodeRepl.rpc(service: string, request: unknown): Promise<any>   // 转 trusted_service_request
nodeRepl.write(value: unknown, itemId?: string): void
nodeRepl.emitImage(imageLike): Promise<void>
nodeRepl.emitAudio(dataUrl): Promise<void>   // 仅 NODE_REPL_ENABLE_AUDIO=1 时挂载

// 信任 worker 扩展
nodeRepl.createElicitation(request): Promise<ElicitationResult>  // 需 MCP form elicitation
nodeRepl.fetch(input, init): Promise<Response>                   // authenticated_fetch
nodeRepl.nativePipe.createConnection(path): Promise<DuplexStream>
nodeRepl.config: {
  readToml(path), writeToml(path, value), read(options?), readRequirements(),
  prefetchRequirements(), writeValue({keyPath, value, mergeStrategy?, expectedVersion?}),
  batchWrite({edits, expectedVersion?, reloadUserConfig?})
}
nodeRepl.launchServices.openApplication({applicationPath} | {bundleIdentifier}) // macOS
nodeRepl.setResponseMeta(meta): void
nodeRepl.emitContentItem(text: string): void
nodeRepl.withSuspendedTimeout(fn): Promise<any>
nodeRepl.addTurnEndedHandler({run, timeoutMs}): () => void
nodeRepl.addAfterSubmittedCodeHook({run, timeoutMs}): () => void
nodeRepl.otel.{executionId, log, logBatch}
nodeRepl.privateKeys / gaasBrowserConfig / cloudBrowserAuthRelayVersion / telemetry
```

信任 worker 与 `kernel.js` 之间用 `trusted_service_request` / `trusted_service_response` 及一组 `emit_image`、`emit_audio`、`elicit`、`approval_request`、`authenticated_fetch`、`native_pipe_request/response/data/closed`、`response_meta`、`launch_services_action`、`config_action`、`suspend_timeout`/`resume_timeout`、`turn_ended`/`turn_ended_result`、`run_hooks`、`otel_logs` 消息往返。

模型首条 `cua_repl.js` 调用会触发 banner，在全局建立 `cua`；同一会话后续调用共享 JS 状态。`js_reset` 只丢弃 JS 绑定，不关闭浏览器标签或原生应用。

### 4. 回合 hook

`unified-computer-use` 和旧插件定义三组 hooks：

- `Stop` → `turn_ended({hook_event_name, session_id, turn_id})`
- `Interrupt` → `turn_ended({hook_event_name, session_id, turn_id})`
- `SubagentStop` → `turn_ended({hook_event_name, session_id: agent_id, turn_id})`

`cua_repl` 或 `node_repl` 收到 `turn_ended` 后清理/通知对应服务；浏览器服务注册 `turnEndedTracker` 并清理该 turn 创建的标签页/命令。`@oai/sky@0.8.8` 的 macOS 客户端还会通过 `nodeRepl.addTurnEndedHandler` 记录 `activeTurn`，在回合结束时向 helper 发送 `ComputerUseIPCCodexTurnEndedRequest`。

## 三、node_repl 信任服务 RPC

### 1. Sky 服务

`@oai/sky/service` 注册为 `sky` 服务。`sky.js` 与 `service.js` 的协议：

请求：

```json
{"type":"setup"}
{"type":"execute","method":"get_window_state","args":[{...}]}
{"type":"drag_start","handle_id":"<uuid>","point":{"x":0,"y":0}}
{"type":"drag_move","handle_id":"<uuid>","point":{"x":0,"y":0}}
{"type":"drag_end","handle_id":"<uuid>"}
```

响应：

- `setup` → `{target, methods}`
- `execute` → 方法返回值；`get_window_state` 的 screenshots 先转 `{filepath, data_url}` 到 JS 层，`sky.js` 再把 `data_url` 解码为 `bytes`；Linux 侧追加 `accessibility_tree` 格式化；
- `get_screenshot` 返回图片列表；`stop_audio_recording` 返回音频对象并解码 bytes；
- `start_audio_recording` 进入前检查 `SKY_AUDIO_MODEL_ALLOWLIST` 与 `nodeRepl.requestMeta` 的模型。

### 2. 浏览器服务

`@oai/browser-desktop/service` 注册为 `browser` 服务：

```text
{method:"setup", params:{environment, undocumentedApiMembers?, excludedDocumentation?}}
  -> {apiManifest, disabledMemberIds}

{method:"reportApiCall", params:{phase:"started"|"returned"|"threw", call_id, method, ...}}
  -> void

{method:"execute", params:{type:"<command_type>", browser_id?, tab_id?, ...}}
  -> command result
```

`setup` 首次调用初始化 runtime；同一进程后续调用可复用 `Nn`（若 environment/参数匹配）。`execute` 调用 `executeAgentCommand(command)`，内部按 command type 分派；浏览器命令若失败会 throw，JS 客户端根据 `classifyError` 归类。

## 四、Windows 原生 helper 传输

### 1. 传输选择（`WindowsComputerUseClient` 构造）

`WindowsComputerUseClient` 构造函数优先级：

1. 调用方显式传 `transport` → 直接使用；
2. `globalThis.nodeRepl.env.SKY_CUA_NATIVE_PIPE === "1"` → 使用 native pipe 传输 `O`；
3. 否则使用 `WindowsHelperTransport` 直接 spawn helper（旧 `node_repl` / 非托管环境）。

`WindowsHelperTransport` 按 `{helperArgs, helperCommand, timeoutMs}` 做进程共享缓存（refCount；显式 helper 参数会参与 key）。`windows_3` 使用独立 `create_swift_transport({window_protocol_version: 1})`，同样走 helper transport 或 native pipe；但在 native pipe 环境下主动报错 `This Windows target requires the direct Swift helper transport`。

### 2. spawn helper：NDJSON stdio

启动参数：

```text
<helper.exe> [args...] --parent-pid <node 进程 PID>
```

环境：`helperEnv` 与当前进程 env 合并；electron 宿主注入 `SKY_WINDOWS_HOST_EXE`。

stdio：`["pipe","pipe","pipe"]`，`windowsHide: true`；`child.unref()`；stdout/stderr unref；宿主进程退出时 kill 子进程。

#### 请求信封

每行 JSON：

```json
{"id": 1, "method": "get_window_state", "params": {...}, "meta": {...}}
```

- `id`：自增整数，从 1 开始；
- `meta`：`codexTurnMetadataFromRequestMeta()` 的整体对象（key 来自进程环境 `NODE_REPL_REQUEST_META` 与 `nodeRepl.requestMeta` 合并），再附加 `"x-oai-cua-request-budget-ms": timeoutMs`；
- `codexTurnMetadataFromRequestMeta`：
  - 解析 `NODE_REPL_REQUEST_META` 环境 JSON、`nodeRepl.requestMeta`、`x-codex-turn-metadata`；
  - 保留 `session_id`、`turn_id`、`thread_id`、`call_id`、`model`、`reasoning_effort` 等字段；
  - 审批重发时附加 `x-oai-cua-approved-app`。

#### 响应信封

严格三选一：

```json
{"id": 1, "ok": true, "result": ...}
{"id": 1, "ok": false, "approvalRequest": {
  "app": "string", "displayName?: string", "riskLevel?: "low"|"high",
  "allowPersistentApproval?: boolean
}}
{"id": 1, "ok": false, "error": "string"}
```

判定顺序：

1. `ok` 真 → resolve `result`；
2. `approvalRequest` 合法（`app` 非空字符串）→ 调用审批 UI，接受后把 `x-oai-cua-approved-app` 加进下一轮 meta，重发原请求；
3. 否则以 `error` 文本 reject；
4. `id` 非数字视为无请求广播事件；`id` 是数字但无 pending 则忽略。

#### 审批流程

`helper_transport.js` 的 `it()`：

- 可用审批实现优先 `request.createElicitation`（调用方传入），否则 `nodeRepl.createElicitation`；
- 构造 elicitation：
  - `message`: `Allow Codex to use <displayName>?` / 音频 `Allow Computer Use to record computer audio?`
  - `meta.codex_approval_kind="mcp_tool_call"`、`connector_id="computer-use"`、`connector_name="Computer Use"`
  - `meta.persist`: `["session","always"]`（当 `allowPersistentApproval && !audio`）否则 `["session"]`
  - `meta.riskLevel`: `low|high`（默认 low）
  - `meta.tool_params={app}`、`tool_params_display`
- 只有 `action==="accept"` 才通过；
- 若 `allowPersistentApproval=false` 且返回了 `always`/持久化来源，则仍视为拒绝；
- 拒绝抛 `Computer Use was not approved to use <displayName>`；
- 审批等待期间，在 native pipe 客户端中会暂停所有 pending 请求的超时计时，审批结束后重新计时。

#### 超时与失败

默认超时 `defaultTimeout(method)`：

- `desktop_get_screenshot`、`desktop_type_text`、`desktop_paste`、`launch_app`：15 秒；
- 其他：10 秒；
- 优先级：调用参数 `timeoutMs` > 构造参数 `timeoutMs` > 默认。

超时抛 `computer-use request timed out: <method>`：

- `preserveHelperOnTimeout=false`：清理并杀掉 helper，所有 pending reject；
- `preserveHelperOnTimeout=true`（桌面会话）：只删该 pending，不杀 helper，由调用方决定 `desktop_cancel`/`desktop_close` 或恢复。

#### 回合切换与 `end_turn`

`WindowsHelperTransport.request` 在每次非 `end_turn` 请求前：

- 从 meta 计算 `turnKey = codexHome + "\0" + sessionId + "\0" + turnId`；
- 若当前活跃 turnKey 不同，自动向旧 turn 发送 `end_turn`（超时 10 秒，`skipTurnTransition` 可禁用）；
- `end_turn` 请求仅在存在匹配活跃 turn 且子进程仍活着时发送，否则返回 `null`（空操作）；
- 传输层按 turnKey 记录 `interruptedTurn`：一旦该 turn 的请求因物理 Escape 失败，同 turn 后续请求在本地立即 reject，不再发给 helper；换 turn 清除；
- 子进程退出码 130 → 所有 pending reject 为固定 Escape 文案；
- 中断标记文件路径：`<codexHome>/cache/computer-use/interrupts/<conversationId>/<turnId>`；后续新进程请求也会检查文件存在并拒绝该 turn；
- 物理 Escape 错误文本：

```text
Computer Use was stopped by the user with the physical Escape key. Stop your work, do not call further Computer Use tools in this turn, and send a final message noting that the user stopped Computer Use.
```

### 3. Native pipe（当前宿主 Windows 路径）

#### 帧格式

4 字节无符号小端长度 + UTF-8 JSON 载荷：

```text
[length: u32 LE][json bytes]
```

限制：

- 客户端发送端（sky `O`）：单帧 JSON ≤ 8 MiB（超限 `Computer Use native pipe frame is too large: <n>`）；
- 客户端接收端（sky `O`）：单帧 ≤ 64 MiB（防异常大响应）；
- 宿主 native pipe server 接收端：最大帧 8 MiB，过长断开连接；
- 宿主 browser/dynamic app tools 管道及浏览器访问管道有各自上限（见各自文档）。

#### 客户端 → 宿主 JSON-RPC

宿主接受三类消息：

1. `ping`：返回 `pong`；
2. `{method:"close"}`：清理该客户端关联的 turn 与 helper；
3. `request`：

```json
{
  "id": 1,
  "jsonrpc": "2.0",
  "method": "request",
  "params": {
    "codexTurnMetadata": {...},
    "method": "<sky method>",
    "params": {...}
  }
}
```

响应：

```json
{"id":1,"jsonrpc":"2.0","result":...}
{"id":1,"jsonrpc":"2.0","error":{"code":-32000,"message":"..."}}
```

- 宿主侧每个连接 socket 映射到一个活动 turnKey；
- 非 `close`/`end_turn` 请求同一时刻只允许一个全局活跃（`Computer Use helper already has an active request`）；
- `end_turn` 仅在 socket 当前活动 turn 与 meta 匹配时转发；
- `close`/`end_turn` 不占并发锁；其他请求设置并发锁并在 finally 释放；
- 每个请求转成宿主 `WindowsHelperTransport.request(method, params, {codexTurnMetadata, createElicitation})`，实际 helper 进程由宿主懒加载（`WindowsHelperTransport` 构造参数 `helperArgs:["--parent-pid", process.pid]`、`helperCommand`、`helperEnv:{CODEX_CLI_PATH?, SKY_ENABLE_AUDIO:"1"}`）。

#### 宿主 → 客户端审批请求

```json
{
  "id": "computer-use-approval:<uuid>",
  "jsonrpc": "2.0",
  "method": "requestComputerUseApproval",
  "params": {...elicitation request...}
}
```

客户端响应：

```json
{"id":"same","jsonrpc":"2.0","result":{"action":"accept","_meta":{"persist":"session"}}}
{"id":"same","jsonrpc":"2.0","error":{"code":-32000,"message":"..."}}
```

- 宿主以 `computer-use-approval:` 前缀区分审批响应；
- 超时 300 秒报 `Computer Use app approval timed out`；
- 客户端断开/管道关闭：拒绝所有 pending 审批并报 `Computer Use native pipe client disconnected` / `...shutting down`；
- 宿主记录 `app-approval-requested` / `app-approval-resolved`、`tool-called`、`started`/`ended` 分析事件；`pluginId="computer-use@openai-bundled"`、`mcpServerName="node_repl"`（即使调用来自 unified `cua_repl`）。

#### 客户端接收逻辑（sky `O`）

- 收到 `requestComputerUseApproval` → 调 `createElicitation`，期间清理 pending 超时并在 finally 恢复；
- 收到普通数字 id 响应 → 成功取 `result`，失败取 `error.message` 抛错；
- 断开时所有 pending reject `Computer Use native pipe closed before response`。

### 4. 宿主 turn 清理与 notify

- 宿主 `closeActiveTurn(session_id, turn_id)` 清理对应 turn 的 socket 映射并关闭 helper transport（关闭即清理物理输入/覆盖层/拖动状态）；
- 宿主在启动 native pipe 前确保 `config.toml` 的 `notify` 数组包含：

```toml
notify = [
  "<路径>/codex-computer-use.exe",
  "turn-ended",
  "--previous-notify",
  "<原始 notify JSON>",
]
```

这样 Codex CLI/app-server 在 turn 结束时也会调用 helper 发送 turn-ended 信号；与 `Local\CodexComputerUseTurnEnded-*` 命名事件配合。

### 5. 物理 Escape 与中断标记

- helper 检测物理 Escape → 结束当前动作、清理按下状态、退出码 130 或返回 Escape 错误；
- JS 传输层识别退出码 130 / 错误文本 / 标记文件：
  1. 本地 turn 级熔断（同 turn 拒绝后续请求）；
  2. 写 `<codexHome>/cache/computer-use/interrupts/<conversation>/<turn>/`；
  3. 桌面客户端置 `escapeStopped=true` 并发送 `desktop_close`。

## 五、游戏手柄式拖拽句柄协议（`@oai/sky`）

仅当 target 客户端暴露 `drag_handle`（Linux full-desktop）时：

- 客户端生成随机 UUID `handle_id`；
- `drag_start` → helper `drag_handle().start(point)`，成功后保存；
- 重复 start 报 `drag handle can only be started once`；
- `starting` 尚未完成的 move/end 报 `Sky drag handle is still starting`；
- `drag_move` / `drag_end` 不存在/已结束报 `Sky drag handle has not been started`；
- `drag_handle` 方法未暴露时调用报 `Sky runtime does not support drag handles`。

## 六、浏览器服务内部通道

### 1. 命令 schema

`browser-client.mjs` 定义 ~100 种命令类型，Zod 校验。主要类别：

```text
浏览器/标签生命周期：list_browsers get_browser get_default_browser get_browser_for_url
  create_tab get_tab close_tab mark_tab list_tabs runtime_config name_session selected_tab
  list_browser_windows tabs_content
导航：navigate_tab_url/back/forward/reload
用户上下文：browser_user_open_tabs/claim_tab/get_tab_context
AX：tab_ax_get_state tab_ax_action
DOM：dom_cua_click/double_click/keypress/scroll/type/get_visible_dom/download_media
坐标/输入：cua_click/double_click/keypress/drag/move/scroll/type/download_media
截图：tab_screenshot
Playwright：playwright_*（locator 操作、等待、下载、文件选择、evaluate、domSnapshot、elementInfo/screenshot）
内容/剪贴板/开发：tab_content_export* tab_clipboard_* tab_dev_logs tab_get_js_dialog tab_handle_js_dialog
能力：tab_cdp_call/events, tab_browser_auth_*, tab_checkout_*, tab_browsing_issue_*,
      tab_siwc_*, tab_page_assets_*, webmcp_*
```

每条命令带 `browser_id`/`tab_id`（按命令需要），由 `transport.send({command: ...})` 发往 `nodeRepl.rpc("browser", {method:"execute", params: command})`。

### 2. 后端 peer 连接

- `browser-service-core.mjs` 通过 `BrowserService` / peer 抽象发现可用浏览器；
- 每个 peer 都有自己的 pipe/连接（扩展 host、IAB、MCP Apps、CDP 进程或 on-demand service）；
- `--require-browser-access` 决定是否强制 `BROWSER_USE_ACCESS_*` 验证；
- 当前宿主配置可用后端 `chrome,iab,mcpapps`，云端/测试可通过 `on-demand-service` 与 `cdp-backend://` 注入。

### 3. 浏览器访问校验管道

`BROWSER_USE_ACCESS_PIPE_PATH` 协议（`codex.browserAccess.v1`）：

请求载荷：

```json
{
  "domain": "codex.browserAccess.v1",
  "request": {
    "executorId": "...",
    "sessionId": "...",
    "turnId": "...",
    "nonce": "<32字节hex>"
  },
  "allowed": true,
  "browserSessionId": "...",
  "sessionPipeKey": "..."
}
```

宿主用 Ed25519 公钥验证响应，并核对 `payload === serialize(request, allowed, sessionPipeKey)`；通过后得到 `sessionPipeKey` 用于跨进程 peer 会话；验证失败按以下错误拒绝：`Cannot verify browser access without the current turn`、`The browser access host is unavailable`、`Cannot authenticate the browser access response`、`Local browser access is unavailable for this chat`。

### 4. 浏览器认证代理协议

- 连接 `BROWSER_AUTH_BROKER_SOCKET_PATH`；
- 帧长上限 128 KiB（`pke = 128 * 1024`），默认连接/响应超时 5s（`mke = 5000`）；
- 注册消息：`{type:"register", fields, options?, qr_code?, credential_reference?, origins?, account_username?, manual_save_fields?, manual_save_session_id?, credential_binding?, email_otp_session_id?}`；
- 服务端响应通过 `resultSent`/`submissionReceived` 等状态机约束，结果状态有 `filled`、`submitted`、`declined`、`cancelled`、`expired`、`unavailable`、`locator_invalid`、`form_setup_failed`、`page_changed` 等；
- 浏览器认证状态机不允许模型接触密码原文，模型只拿到 handle/status。

## 七、协议限制与错误码汇总

| 限制/字段 | 值 |
| --- | --- |
| helper NDJSON 输入行 | Swift helper：1 MiB；queue 64；Rust helper：见协议输入 |
| helper stdout 队列 | Swift helper：16 MiB；queue 64 |
| native pipe 客户端发帧 | 8 MiB |
| native pipe 客户端收帧 | 64 MiB |
| 宿主 native pipe 入帧 | 8 MiB |
| 浏览器 access/broker 帧 | 浏览器 access 管道由宿主管控；broker `pke=128 KiB`，超时 5s |
| Skydive 设置管道 | 换行分隔 JSON；Windows 使用随机命名的命名管道与 32 字节十六进制 token |
| 审批超时 | 300s |
| 默认 helper 请求超时 | 10s（特殊方法 15s） |
| native pipe `NODE_REPL_NATIVE_PIPE_CONNECT_TIMEOUT_MS` | 默认 1000ms（本机快照） |
| 单并发（native pipe server） | 非 close/end_turn 请求同时仅 1 个 |
| turn 中断熔断 | 同 turn 内粘滞，换 turn 清除 |
| API 调用报告队列 | client 侧最多 128 条（`rRe=128`） |
| 浏览器 turn 清理超时 | 4000ms |

## 八、源码还原片段：native pipe 客户端

```js
class NativePipeTransport {
  constructor(nodeRepl, timeoutMs) {
    this.connect = nodeRepl.nativePipe.createConnection;
    this.elicitation = nodeRepl.createElicitation;
    this.pipePath = nodeRepl.env.SKY_CUA_NATIVE_PIPE_DIRECTORY.trim();
    this.timeoutMs = timeoutMs;
    this.pending = new Map();
    this.done = false;
  }

  request(method, params, options = {}) {
    return this.queue.then(async () => {
      if (this.done) throw new Error("Computer Use native pipe is closed");
      const socket = await this.connectOnce();
      return this.sendRequest(socket, "request", {
        codexTurnMetadata: options.codexTurnMetadata,
        method,
        params,
      }, method, this.elicitation);
    });
  }

  onMessage(socket, message) {
    if (message.method === "requestComputerUseApproval" && typeof message.id === "string") {
      return this.handleApproval(socket, message.id, message.params);
    }
    if (typeof message.id !== "number") return;
    const pending = this.pending.get(message.id);
    if (!pending) return;
    this.pending.delete(message.id);
    clearTimeout(pending.timeout);
    if (message.error == null) pending.resolve(message.result);
    else pending.reject(new Error(message.error.message));
  }
}
```

宿主 native pipe server 对应的简化逻辑：

```js
async function handleMessage(socket, raw) {
  const msg = JSONRPCMessageSchema.safeParse(raw);
  if (!msg.success || approvalBridge.handleApprovalResponse(msg.data)) return;

  const bypass = isCloseOrEndTurn(msg.data);   // 不占并发锁
  if (active && !bypass) {
    return sendError(socket, msg.data.id, "Computer Use helper already has an active request");
  }
  if (!bypass) active = true;
  try {
    const { codexTurnMetadata, method, params } = parseRequest(msg.data.params);
    trackTurnTransition(socket, msg.data, method);
    const result = await (await getHelperTransport()).request(method, params, {
      codexTurnMetadata,
      createElicitation: (req) => approvalBridge.requestApprovalForSender(sender, req),
    });
    trackTurnAfterResult(socket, msg.data, method);
    sendResult(socket, msg.data.id, result);
  } catch (err) {
    sendError(socket, msg.data.id, err.message);
  } finally {
    if (!bypass) active = false;
  }
}
```
