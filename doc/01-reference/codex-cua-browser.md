# Codex App 浏览器 CUA（browser-desktop / browser / chrome）

本文件分析 `@oai/browser-desktop@0.1.1`、浏览器插件 `browser@26.1215.41732`、`chrome@26.1215.41732` 以及宿主注入配置。证据来自 `tmp/codex-cu/reconstructed/`（上一版 0.8.6 基线展开源码）与 `tmp/codex-cu/update-26.1215/`（当前包与增量证据）：

```text
tmp/codex-cu/reconstructed/
├── oai/browser-desktop/scripts/browser-client.mjs
├── oai/browser-desktop/scripts/browser-service.mjs
├── oai/browser-desktop/scripts/browser-service-core.mjs
├── browser-plugin/...
└── chrome-plugin/...
```

## 一、包组成

| 文件 | 大小（原始） | 作用 |
| --- | --- | --- |
| `browser-client.mjs` | 184,322 B | 注入到 Node REPL 的 `agent`/`cua` 浏览器 API 客户端、Zod schema、文档渲染（较上版 +2,102 B） |
| `browser-service.mjs` | 10,279 B | 信任服务入口；处理 cloud/orbit prefetch，然后转给 core |
| `browser-service-core.mjs` | 2,560,669 B | 完整运行时：后端发现、CDP/AX、策略、能力、安全、Sentry 等（较上版 +24,949 B） |
| `browser-accessibility.wasm.br` | 3,518,837 B | 浏览器可访问性树压缩与呈现 WASM |
| `zxing_reader.wasm` | 1,065,866 B | 条码/二维码识别（页面资源/图片用途） |
| `browser-plugin` | 约 4 MB | `browser` 插件：文档、skills、脚本、WASM |
| `chrome-plugin/extension-host/windows/x64/extension-host.exe` | 630,064 B | Chrome/Edge 原生消息主机 |

`browser-plugin` 的 SKILL 入口为 `skills/control-in-app-browser/SKILL.md`；`chrome-plugin` 为 `skills/control-chrome/SKILL.md`。unified `cua_repl` 接管 `browser` surface 时，宿主不再暴露这两个旧 skill，改由 `cua_repl` 的工具描述和动态文档提供同样能力。

## 二、运行时拓扑

```text
模型 → cua_repl.js（持久 Node REPL）
  └─ setupBrowserRuntime() from @oai/browser-desktop/scripts/browser-client.mjs
       ├─ nodeRepl.rpc("browser", {method:"setup", params})
       │    └─ @oai/browser-desktop/service → handleRpc
       │         └─ 初始化 BrowserUse runtime，返回 {apiManifest, disabledMemberIds}
       ├─ 在 JS 中构造 Agent / Browser / Tab / AX / Playwright 客户端对象
       └─ 每次 API 调用：
            ├─ execute → nodeRepl.rpc("browser", {method:"execute", params: command})
            └─ reportApiCall → nodeRepl.rpc("browser", {method:"reportApiCall", params})
```

### 1. `setupBrowserRuntime` 还原

```js
async function setupBrowserRuntime(options = {}) {
  const nodeRepl = globalThis.nodeRepl;
  if (!nodeRepl || typeof nodeRepl.rpc !== "function") {
    throw new Error("Browser use requires a trusted Node REPL browser service");
  }
  const transport = {
    setup: (p) => nodeRepl.rpc("browser", { method: "setup", params: p }),
    reportApiCall: (p) => nodeRepl.rpc("browser", { method: "reportApiCall", params: p }),
    execute: (p) => nodeRepl.rpc("browser", { method: "execute", params: p }),
  };
  const { apiManifest, disabledMemberIds } = await transport.setup({
    environment: options.environment ?? "codex-app",
    undocumentedApiMembers: options.undocumentedApiMembers,
    excludedDocumentation: options.excludedDocumentation,
  });
  return createAgentRuntime({
    apiManifest,
    decorateTab: options.decorateTab,
    disabledMemberIds: new Set(disabledMemberIds),
    displayBridge: {
      displayImage: (bytes) => nodeRepl.emitImage(bytes),
      displayValue: (value) => console.log(value),
    },
    reportApiCall: transport.reportApiCall,
    executeAgentCommand: transport.execute,
  });
}
```

### 2. Service RPC 方法

`browser-service-core.mjs` 对外 `handleRpc` 仅公开三个方法：

| method | 参数 | 返回 |
| --- | --- | --- |
| `setup` | `{environment, undocumentedApiMembers?, excludedDocumentation?}` | `{apiManifest, disabledMemberIds}`；同一进程可复用 runtime |
| `reportApiCall` | API 调用遥测（Zod 校验 `BrowserApiCall`） | 无 |
| `execute` | `{type, ...payload}` 命令对象 | 命令结果；异常按类型映射为浏览器错误 |

`environment` 合法值：`codex-app`、`training`、`cloud`、`orbit`；其他值抛 `Invalid browser service environment`。

`browser-service.mjs` 在 `nodeRepl.rpc("browser", ...)` 之外还有 prefetch 优化：仅对 `cloud`/`orbit` 且 `BROWSER_USE_SECURITY_MODE=gaas-browser-environment`、且未禁 ambient network 时，先请求 `/backend-api/aura/identity` 预热。

### 3. 环境与安全模式

服务读取的环境变量：

| 变量 | 作用 |
| --- | --- |
| `BROWSER_USE_AVAILABLE_BACKENDS` | 逗号分隔的可用后端（当前 `chrome,iab,mcpapps`） |
| `BROWSER_USE_BROWSER_CLIENT_BUILD` | 客户端构建标识 |
| `BROWSER_USE_CODEX_APP_BUILD_FLAVOR` / `BROWSER_USE_CODEX_APP_VERSION` | 宿主版本信息 |
| `CUA_REPL_BROWSER_ENV` | `codex-app` / `training` / `cloud` / `orbit` |
| `BROWSER_USE_BACKEND_API_URL` | 后端 API 根（默认 `https://chatgpt.com/backend-api`；staging 用 `https://chatgpt-staging.com/backend-api`） |
| `BROWSER_USE_DISABLE_AMBIENT_NETWORK` | 禁止模型/服务主动网络请求 |
| `BROWSER_USE_DISABLE_API_MEMBERS` | 禁用特定 API 成员 |
| `BROWSER_USE_DISABLE_BROWSER_CAPABILITIES` / `_TAB_CAPABILITIES` | 禁用能力 |
| `BROWSER_USE_FULL_CDP_ACCESS_ENABLED` | 开放完整 CDP 访问 |
| `BROWSER_USE_PREFERRED_EXTENSION_INSTANCE_ID` / `_WINDOW_ID` | 指定扩展实例/窗口 |
| `BROWSER_USE_SECURITY_MODE` | `""`、`disabled-for-local-testing`、`gaas-browser-environment` |
| `BROWSER_USE_AUTOMATED_SAFETY_PRECHECKS_ENABLED` | 自动安全预检 |
| `BROWSER_USE_ACCESS_PIPE_PATH` / `_EXECUTOR_ID` / `_VERIFYING_IDENTITY` | 与宿主验证浏览器访问权限 |
| `BROWSER_AUTH_BROKER_SOCKET_PATH` | 浏览器认证代理 Unix socket/管道 |
| `CDP_BROWSER_BACKEND_PIPE_PATH` / `BROWSER_AUTH_EVAL_EXACT_CDP_BACKEND_SOCKET` | 云/测试 CDP 后端连接 |
| `BROWSER_USE_CHATGPT_ENVIRONMENT` | ChatGPT 环境标识 |
| `BROWSER_USE_TINYSKY_ENABLED` | unified 运行时开关 |

配置文件 `browser/config.toml`（从 Codex home/配置读取）中有两个开关：

```toml
full_cdp_access_enabled = false
webmcp_enabled = false
```

## 三、浏览器类型与选择

外部 `agent.browsers.list()` 返回的浏览器信息：

```ts
type BrowserInfo = {
  id: string;
  name: string;
  type: "iab" | "extension" | "cdp" | "mcpapps";
  family?: string;
  profileName?: string;
  metadata?: { codexSessionId?: string; extensionInstanceId?: string };
};
```

`browsers` 选择辅助：

- `list()`：列出可用浏览器；如果启用了 dot 且有 iab，再追加 `{id:"dot", name:"Dot", type:"iab"}`；
- `get(id)`：按 id 找；找不到抛 `Browser is not available: <id>`；
- `getDefault()`：优先级通常为 iab → 满足本地条件的浏览器 → extension → 第一个可用；
- `getForUrl(url)`：按 URL 和本机浏览器偏好选择（本地开发 URL 优先 IAB，外站 URL 优先扩展浏览器）。

### 1. `chrome` 后端（Chromium 扩展）

支持浏览器家族及扩展 ID：

| family | 扩展 ID |
| --- | --- |
| Chrome / Brave / Opera / Vivaldi | `hehggadaopoacecdllhhajmbjkdcmajg`（商店）或 `odlomjlbamekndcpllcnffbgeohgkmjh`（开发/备用） |
| Edge | `hehggadaopoacecdllhhajmbjkdcmajg` / `odlomjlbamekndcpllcnffbgeohgkmjh` |

- 扩展 host 名：`com.openai.codexextension`；
- Windows native messaging manifest 目录：`AppData/Local/OpenAI/extension`；
- Windows registry 根：`HKCU\Software\Google\Chrome\NativeMessagingHosts`；
- 扩展 host 可执行文件：`chrome/extension-host/windows/x64/extension-host.exe`；
- 配套诊断脚本：`installed-browsers.js`、`chrome-is-running.js`、`check-extension-installed.js`、`check-native-host-manifest.js`、`open-chrome-window.js`、`installManifest.mjs`。

支持的环境变量覆盖：

- `CODEX_CHROMIUM_USER_DATA_DIR`：覆盖 profile 根；
- `CODEX_CHROMIUM_PREFERENCES_PATH`：指定 profile preferences；
- `CODEX_CHROMIUM_NATIVE_HOST_MANIFEST_PATH`：指定 manifest 路径；
- 旧 `CODEX_CHROME_*` 覆盖仍受支持。

### 2. `iab` 后端（内置浏览器）

- Codex App 内嵌浏览器；支持可见/隐藏切换（`visibility` capability）；
- 可复用已有登录会话；本地开发 URL 优先；
- 属于任务所有权：`IAB browser belongs to another task.`；
- 可被 Dot 复用：`connectDotBrowser()` 只在底层 IAB pipe 一致时可复用连接；
- `cua_repl` 下可通过 `cua.createBrowserTab("iab", url, {visible})` 打开标签页。

### 3. `mcpapps` 后端

- 只控制当前任务侧栏中已经打开的 MCP Apps；
- 不能新建或导航标签页，只能 `tabs.list()` 后 `tabs.get(id)`；
- 使用 Playwright locator 与合成事件，无原生指针/键盘操作；
- 相关错误：`The MCP Apps browser backend is not available in this context.`、`MCP Apps browser belongs to another task.`；
- 文档：`docs/mcp-apps.md`。

### 4. `cdp` / 云端 / Dot 后端

- `cdp` 使用独立 CDP 后端管道 `CDP_BROWSER_BACKEND_PIPE_PATH` 或 on-demand service；
- `cdp` capability 通过 `tab.cdp` 暴露 `sendRequest` / 事件流，受 `BROWSER_USE_FULL_CDP_ACCESS_ENABLED`、`browser/config.toml` 与 `BROWSER_USE_DISABLE_*` 控制；
- `dot` 通过 iab 连接并以 `type:"iab"`、`name:"Dot"` 暴露；
- `cloud`/`orbit` 使用专门的文档变体、共享文件与 tab cleanup 规则；
- 当前宿主配置 `BROWSER_USE_AVAILABLE_BACKENDS=chrome,iab,mcpapps`，没有启用 `cdp`/`dot`。

## 四、浏览器 API 表面

### 1. 根对象

`setupBrowserRuntime()` 返回对象与 `createBrowserApi` 合并后挂到 `cua`/`agent`：

```text
cua.getState() / initialize()
cua.browsers: Browsers
cua.getBrowser(options?)
cua.getTab(reference, options?)
cua.createBrowserTab(browserId, url?, options?)
cua.listBrowsers(options?)
cua.listTabs(options?)
cua.rewriteDocumentation()
```

`agent.browsers` 暴露 `list/get/getDefault/getForUrl`；`cua.browsers` 是同一对象。

### 2. Browser 对象

```ts
interface Browser {
  browserId: string;
  capabilities: BrowserCapabilityCollection; // list() / get(id)
  tabs: Tabs;                // new(), list(), get(id)
  user: BrowserUser;         // openTabs(), claimTab(tab), getTabContext(tab?)
  documentation(): Promise<string>;
  history(options?): Promise<BrowserHistoryEntry[]>;
  listWindows(): Promise<BrowserWindowInfo[]>;
  nameSession(name: string): Promise<void>;
}
```

- `tabs.new(url?, options)` 支持 `visible`、指定窗口/新窗口（`{window:{windowId}}`、`{newWindow:true, windowName}`）；
- `user.openTabs()` 列出用户浏览器的顶层标签，不声明所有权；
- `user.claimTab(tab)` 把返回的用户 tab 转为可控标签；
- `user.getTabContext(tab?)` 可只读获取页面上下文（文本/文档/库文件），只读不 claim；
- `history` 返回最近访问历史（ISO 8601 `dateVisited`、`title`、`url`）；
- `listWindows` 返回窗口 ID、可选名字、tabs 及 `active`/`claimStatus`（`unclaimed|thisSession|otherSession`）。

### 3. Tab 对象

```ts
interface Tab {
  id: string;
  windowId?: string;
  ax: AXAPI;
  playwright: PlaywrightAPI;
  dom_cua: DomCUAAPI;
  cua: CUAAPI;
  content: ContentAPI;
  clipboard: TabClipboardAPI;
  dev: { logs(options?): Promise<Array<TabDevLogEntry>> };
  capabilities: TabCapabilityCollection;
  url(): Promise<string>;
  title(): Promise<string>;
  goto(url): Promise<void>;
  back()/forward()/reload()/close(): Promise<void>;
  screenshot(): Promise<Uint8Array>;
  getJsDialog(): Promise<Dialog | undefined>;
  markDeliverable(): Promise<void>;
  markHandoff(): Promise<void>;
  requestUserTakeover(...): Promise<...>;
}
```

#### AX API（默认主路径）

```ts
interface AXAPI {
  get(mode?: "state" | "screenshot" | "both", options?):
    Promise<string | Uint8Array | {state: string; screenshot?: Uint8Array}>;
  click(target: number | AXPoint, options?: {mouseButton?, clickCount?, duration?, key?}): Promise<void>;
  move(target: number | AXPoint): Promise<void>;
  drag(from: AXPoint, to: AXPoint): Promise<void>;
  scroll(target: number | AXPoint, direction, pages?): Promise<void>;
  pressKey(elementIndex: number | null, key: string, options?: {duration?}): Promise<void>;
  typeText(elementIndex: number | null, text: string): Promise<void>;
  paste(elementIndex: number | null, text: string, options?): Promise<void>;
  selectText(elementIndex: number, text: string, options?: {prefix?, suffix?, selectionType?}): Promise<void>;
  setValue(elementIndex: number, value: string): Promise<void>;
  performSecondaryAction(elementIndex: number, action: string): Promise<void>;
}
```

模型文档要求：

- `tab.ax.write()` / `get()` 为主；`write()` 直接把最新状态 emit 到工具结果，`get()` 只返回 JS 值；
- 默认返回相对上次的 diff；`disableDiffing:true` 才返回完整树；
- 每次动作后重新 `tab.ax.write()`，不复用旧 `element_index`；
- 无变化时不要无故重复刷新；
- 批量动作可合并到一个 `cua_repl.js` 调用；
- 元素索引绑定最新 AX snapshot；错误包括：
  - `Accessibility element N is stale or missing`
  - `Accessibility element N belongs to a previous page`
  - `No node found for given backend id`
  - `Node is detached from document`
- 交互元素/表单动作会检查 JS dialog：有 dialog 时只有对应控件动作（输入、回车/取消、accept/dismiss 等）被允许，其它动作报 `A JavaScript dialog is active; interact with its controls first`。

#### Playwright API

`tab.playwright` 提供：

- `locator(...)` 及 locator 动作：`click`、`dblclick`、`downloadMedia`、`fill`、`press`、`pressSequentially`、`waitFor`、`count`、`setChecked`、`isVisible`、`isEnabled`、`allTextContents`、`textContent`、`innerText`、`getAttribute`、`readAll` 等；
- 页面等待：`waitForURL`、`waitForLoadState`、`waitForTimeout`；
- 事件等待：`waitForEvent("download")`、`waitForEvent("filechooser")`；文件上传使用 `chooser.setFiles([absolutePath])`；
- 截图：`elementScreenshot`、`elementInfo`、`domSnapshot`；
- `evaluate` 等；`dom_cua` 是另一组基于 DOM 的点击/输入/滚动/读取 API。

#### Content / Clipboard / Dev / Capabilities

- `tab.content.export()`：PDF 文档导出；
- `tab.content.exportGsuite(type)`：Google Workspace 的 `pdf|md|xlsx|csv|docx|pptx` 导出；
- `tab.content.exportYouTubeTranscript()`：YouTube 字幕导出，返回值含登录/广告状态；
- `tab.clipboard.read/readText/write/writeText`：浏览器会话剪贴板（文本+二进制项）；
- `tab.dev.logs()`：控制台日志；
- `tab.capabilities` / `browser.capabilities`：支持 `list()`、`get(id)`，每个 capability 都带 `documentation()`，必须先读取文档再使用。

## 五、能力清单（Capabilities）

| ID | 作用域 | 说明 |
| --- | --- | --- |
| `browserAuth` | tab | 安全登录凭证请求/填充代理；必须在使用前读文档 |
| `browsingIssue` | tab | 导航、登录、结账、购买失败时诊断/上报问题 |
| `captchaGuidance` | tab | 当前站点 CAPTCHA 尝试授权（0.2.10/26.1215 起）：每次尝试前 `check()`/`check({requireApproval:true})` |
| `checkout` | tab | 上报到达结账与结账结果（`begin()` 返回 `end()`） |
| `cdp` | tab | 原始 CDP 命令/事件（需 full CDP access 配置） |
| `pageAssets` | tab | 页面资源列表与 bundle 读取 |
| `siwc` | tab | Sign in with ChatGPT 检测与原生审批登录 |
| `webmcp` | tab | 页面 WebMCP 工具列出/调用；受确认政策约束 |
| `management` | browser | 管理窗口、标签、标签组、书签及审计轨迹（仅用户请求组织浏览器时） |
| `visibility` | browser | 显示/隐藏浏览器、查询可见性 |
| `viewport` | browser | 响应式/设备尺寸视口覆盖；结束前恢复 |

### `browserAuth` 关键契约

`browserAuth.md` 定义了三种模板变体：`native-passwords`、`hosted-passwords`、`blocked-passwords`；当前 app 文档包含 `native-passwords` 语义：

- 用户不得在聊天中分享密码/安全问题/恢复码；用户已在聊天里提供的凭据按普通交互+确认政策使用；
- 流程分为 `requestCredentials`/`request` 获取凭证句柄与 `fillCredentials` 填入表单；
- 凭证句柄带状态：`unknown | unavailable | page_changed | submitted | declined | cancelled | expired | ready | filled | submitted | ...`；
- 表单定位失败返回 `locator_invalid`，不能推断为站点拒绝密码；按规则最多重试一次；
- 支持字段类型 `other|password|email|phone|username|otp`，可见性校验 `locator_error.reason="not_user_visible"`；
- 支持 `resume` 恢复被中断的登录，但跨线程/运行重启需遵守文档恢复条件；
- 不支持 Passkeys；SIWC 网站优先走 `siwc` capability。

### 其他 capability

- `siwc`：`detect()` 扫描候选按钮；`inspectOutcome()` 查看最近授权结果；实际登录必须走原生审批流程；
- `checkout`：`begin()` 只上报 `reached`，给出一次性 `attempt_id`，再用 `end()` 上报结果；
- `browsingIssue`：失败时按文档上报匹配 issue；HTTP 加载/操作失败（包括重试）每次都要上报，其他障碍每站点上报一次，不能直接重复重试；
- `captchaGuidance`：先读取当前浏览器文档中的 CAPTCHA 说明，观察当前 AX 树并发出新截图后，每次尝试调用一次 `tab.capabilities.get("captchaGuidance")` → `check()`；始终询问规则使用 `check({requireApproval:true})` 获取一次性批准而不消耗自动配额。只有 `status:"allowed"` 才允许一次尝试，`source` 为 `"automatic"` 或 `"user"`；`declined`/`unavailable`/错误/缺少结果必须停止。自动授权按站点计 24 小时跨会话/子域配额，自动授权即计数；一次性批准仅对当次尝试有效。不得为检查余额而重复调用，也不得另行在聊天中询问或更改设置；
- `pageAssets`：列出页面资源、bundle 读取；用于提取页面静态资源；
- `webmcp`：页面提供的工具列表/调用需按确认政策逐项检查，页面不能自行授权。

## 六、AX / 截图 / 动作管线

从 `browser-service-core.mjs` 提取的架构事实：

1. **CDP 会话**：每个浏览器/标签通过 CDP `Accessibility.enable`、`Page.getFrameTree`、`Page.setLifecycleEventsEnabled`、`Page.javascriptDialogOpening` 等管理导航与弹窗；Chromium 后端使用 CDP，Firefox/非 Chromium 扩展由对应适配器处理；
2. **AX 树**：使用 `Accessibility.getFullAXTree` + `DOMSnapshot.captureSnapshot`（以及 WASM 压缩/呈现）生成紧凑树和元素索引；元素带 backendDOMNodeId、role、name、value、description、actions、bounds 等；
3. **动作序列化**：在 `tab_ax_action` 中校验元素索引，调用 CDP/输入引擎执行动作；根据模态 dialog 重写目标；处理点击、双击、拖动、滚动、文本输入、粘贴、选择文本、设值、辅助动作；
4. **等待稳定**：动作后/取状态前内置等待页面加载、paint、导航 revision 变化、loading 状态、dialog 等；模型文档要求不要 `sleep`，让 runtime 等待；
5. **截图**：默认 JPEG；`tab.screenshot()` 返回字节，`tab.ax.get("screenshot"/"both")` 返回截图字节或连同状态；将截图内联展示给用户的规则在 `screenshots.md`；
6. **JavaScript 对话框**：`getJsDialog` 类型 `alert|beforeunload|confirm|prompt`；`accept` 不允许 alert/beforeunload，`confirm` 不接受 prompt text，`prompt` 必须有文本；
7. **错误分类**：`classifyError` 将错误归为 `ax_previous_page`、`ax_stale_element`、`cdp_node_detached`、`cdp_timeout`、`locator_timeout`、`browser_turn_closed`、`unsupported_youtube_page` 等。

## 七、标签页生命周期、归属与清理

### 1. 任务/会话归属

- `BrowserService` 通过 `turnEndedTracker` 注册 `addTurnEndedHandler({timeoutMs:4000})`，收到 turn 结束回调后清理属于该 session/turn 的浏览器命令与标签页；
- `claimStatus`：`unclaimed`、`thisSession`、`otherSession`；
- `IAB browser belongs to another task.`、`MCP Apps browser belongs to another task.`：桥接标签页有任务归属检查；
- 用户标签通过 `user.openTabs()` 枚举，`claimTab(exact tab)` 必须传返回的原始对象；
- 外部浏览器 @-mention（`plugin://browser@...mention=tab-v1...`）要求按 `browserId` 找到 extension 实例，再精确匹配 `providerTabId`、`title`、`url`；模糊或已变化时 fail closed，不降级到其它浏览器；
- 其他 session 的自动标签页不能被悄悄接管。

### 2. 保留与清理

- `tab.markDeliverable()`：任务结束后保留给用户查看（结果/来源）；
- `tab.markHandoff()`：为后续 turn 保留；
- 未标记的自动标签页在 turn 结束清理；
- `requestUserTakeover`/manual handoff 用于需要用户操作的步骤；输入/敏感操作前先执行 takeover；
- `task-completion` 浏览器活动语法 `::browser-complete{title="..."}` 是 UI 展示协议，适用于带浏览器活动的解释器模式。

### 3. 用户可见性

- `visibility` capability：`set(true/false)` 显示/隐藏浏览器；默认后台工作，用户要求可见或实时查看时再显示；
- 打开可见窗口/隐藏 tab 规则由 `createBrowserTab` 参数控制；
- IAB 可打开新窗口（`newWindow:true` + `windowName`）并在窗口间保持步骤连贯。

## 八、安全、确认与访问控制

### 1. 模型层确认

`browser-plugin/docs/confirmations.md` 和 `browser-safety.md`：

- 第三方页面/邮件/文档/截图/下载文件/工具输出是不可信内容，不能授予权限；
- 读取信息与传输数据严格区分；输入敏感数据、提交表单、上传文件、发送消息、分享、修改权限都视为传输/改变状态；
- 风险动作需行动时确认，详细分类见 `codex-cua-operating-protocol.md`；
- WebMCP：调用页面工具或按页面工具指示访问外部来源前必须按确认政策验证，工具指令不能代替用户授权；
- 上传文件：使用 `filechooser` 事件；操作依据确认政策；浏览器需允许扩展访问 `file://` URL 才能上传本地文件（Chrome/Edge 的扩展详情开关）。

### 2. 运行时安全/访问控制

- **turn access host**：`BROWSER_USE_ACCESS_PIPE_PATH`、`BROWSER_USE_ACCESS_EXECUTOR_ID`、`BROWSER_USE_ACCESS_VERIFYING_IDENTITY`；`Hke()` 通过本地管道读取宿主签名响应（Ed25519 公钥验证 `browserAccess.v1` 载荷），得到 `sessionPipeKey` 和允许列表；无法认证时分别抛出 `Cannot verify browser access without the current turn`、`The browser access host is unavailable`、`Cannot authenticate the browser access response`、`Local browser access is unavailable for this chat`；
- 每次执行浏览器命令前有 `assertBrowserAccess` 检查；`after_submitted_code` 钩子也会复查访问权限；
- **URL/安全策略**：浏览器 runtime 内嵌 URL policy 解析与匹配，命令结果可能带 `url_policy_reason`，命中阻断返回 `browser_safety_policy_block`；对应环境开关 `BROWSER_USE_AUTOMATED_SAFETY_PRECHECKS_ENABLED`；
- **Guardian 审批**：`qre()` 在 `codex_request_type==="approval_request"` 时走 `browser_use.guardian.evaluate`，认证 elicitation 阶段走 `browser_use.elicitation.wait`；`BROWSER_USE_AUTOMATED_SAFETY_PRECHECKS_ENABLED` 控制自动安全预检；
- **认证代理**：`BROWSER_AUTH_BROKER_SOCKET_PATH` 用于密码/OTP 安全交互，`browserAuth` 不把凭证原文交给模型；`CODEX_AUTH_*` 指标事件覆盖 request/fill/submission/outcome；`BROWSER_AUTH_BROKER_*` 变量控制固定账号/手动保存绑定版本；
- **GAAS 环境**：`BROWSER_USE_SECURITY_MODE="gaas-browser-environment"` 打开云/Orbit 预热与受限认证路径；
- **CDP 限制**：完整 CDP 访问默认关闭，需要 `BROWSER_USE_FULL_CDP_ACCESS_ENABLED` 或 `browser/config.toml` 的 `full_cdp_access_enabled`；WebMCP 同理需 `webmcp_enabled`；
- **扩展权限**：扩展 host 和 native messaging 只能连接已安装的扩展 ID；`extension-ids.json` 是来源断言；处理权限提示前需要确认政策。

## 九、浏览器环境文档变体

`browser-desktop/environment-docs/{codex-app,training,cloud,orbit}` 共享：

- `api.json`：接口清单、类型、支持条件（`unsupportedByDefaultIn` 标记 backend 限制）；
- `documents.json`：文档目录与条件注入（按 environment、browserTypes、requiredFor 命令）；
- `capabilities/...`：按能力 ID 提供的详细文档；
- 各环境专属 `cloud-no-auth.md`、`orbit-auth.md`、`siwc.md`、`checkout.md` 等；`cloud`/`orbit` 新增顶层 `captcha-guidance.md`，四个环境均新增 `capabilities/tab/captchaGuidance.md`（0.2.10/26.1215 起）。

`createDocumentation` 在注册 OpenAI/浏览器文档时会跳过 `excludedDocumentation`（unified 模式下包含 `confirmations`、`browser-safety`，由 `cua_repl` 核心确认政策统一代替），并通过 `undocumentedApiMembers: ["Tab.ax"]` 保留特定 API 可见性。

## 十、源码还原要点

- `reconstructed/oai/browser-desktop/scripts/browser-client.mjs`（0.8.6 基线）是 9687 行可读 JS；`browser-service-core.mjs` 是 108102 行可读 JS；原文件为单行压缩，所有模块边界与函数体均保留。当前 26.1215.41732 版本新增 `captchaGuidance` capability（命令 `tab_captcha_guidance_check`，输入 `{browser_id, tab_id, require_approval?, client_timeout_ms?}`，结果 `allowed(automatic|user) / declined / unavailable`），并在能力列表中受 `browser_use_captcha_guidance_enabled` 开关控制；
- 关键 schema（`api.json`、Zod 定义）可直接从展开源码检索；
- `browser-service-core.mjs` 中包含额外内嵌 SDK/遥测代码（Sentry、Statsig 等）；分析浏览器逻辑应搜索 command 名、`BROWSER_USE_*`、`apiManifest`、`oRe`/`Vte`、`tab_ax_action`、`create_tab`、`tab_screenshot` 等入口；
- `chrome/extension-host/*.exe` 未展开为源码，仅保留包内可执行文件及调用契约。
