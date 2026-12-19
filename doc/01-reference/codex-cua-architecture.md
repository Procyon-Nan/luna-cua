# Codex App 通用 CU 架构与宿主集成

分析对象：Windows 版 `OpenAI.Codex 26.1215.5372.0`（x64）
静态样本：MSIX `app/resources/cua_node`、`app/resources/skydive`、`app/resources/plugins/openai-bundled`、`app.asar`、`webview.asar`、本机生成的插件缓存与 `config.toml`
证据边界：客户端包静态分析；未在桌面执行点击/输入动作。

## 一、当前组件矩阵

| 组件 | 版本 | 说明 |
| --- | --- | --- |
| Codex App（MSIX） | `26.1215.5372.0` | `OpenAI.Codex`，x64 |
| `cua_node` 运行时 | Node `24.24.0-cua.1` | `node.exe` + `node_repl.exe` + 私有 npm 包 |
| `@oai/sky` | `0.8.8` | 原生桌面客户端、helper 传输、Windows/macOS/Linux 适配 |
| `@oai/cua` | `0.2.10` | 面向模型的统一 `cua` API、平台绑定、文档注入 |
| `@oai/cua-repl` | `0.1.9` | `cua_repl` MCP 启动器、指令包、插件模板 |
| `@oai/browser-desktop` | `0.1.1` | 浏览器自动化服务与客户端 SDK |
| 随包插件 | `26.1215.41732` | `computer-use`、`unified-computer-use`、`browser`、`chrome` 等 |
| Windows Skydive | 随 App 内置 | `app/resources/skydive/`、`Skydive.exe`、`SkydiveRTC.dll`，详见 [skydive-windows-analysis.md](skydive-windows-analysis.md) |

应用版本 `5372` 与 CUA 插件/指令内置版本 `41732` 不一致；CUA 运行时与插件独立打包。`cua_node` 运行时的 Node 版本仍为 `24.24.0-cua.1`（`manifest.json` 未变），`node_repl.exe` 内嵌的 7 个 JS 脚本内容与上一版一致。

### 二进制与清单核对

| 文件 | 大小 | SHA-256 |
| --- | --- | --- |
| `@oai/sky/bin/windows/codex-computer-use.exe` | `1,588,016` | `3636d035ccd09b4d17b30a03553f0ba9a16724161f9b27e8f330b7de536772b6` |
| `@oai/sky/bin/windows/swift/x64/codex-computer-use-swift.exe` | `56,674,608` | `425f45a12fea3b38c0da5607bcea669e7d34688df882e97e70d58ed611618ab3` |
| `@oai/cua/bin/windows/codex-computer-use.exe` | `1,588,016` | `889081373b104d0fd12df7435aa6846149485ebe6e2e06f79c4c58f25ec31d37` |
| `resources/skydive/Skydive.exe` | `13,391,664` | `ab09d43ff8fad9bbf51a88c15612a996553191fd45f7c7cdb2a9dd2d5501cb6b` |
| `resources/skydive/SkydiveRTC.dll` | `10,467,120` | `253560043cc23a5ce73326c6af060e117e9caa5cbdb5cbf60ada4057870a1ba3` |
| `cua_node/bin/node_repl.exe` | `29,013,808` | `c0df7d5795b0c5e25aff92c00fbff50a7f47dec9c3ca52205414e25f48de2044` |

`@oai/sky/bin/windows/swift/x64/manifest.json` 记录的 Swift helper 哈希为 `02fa13d3…`、大小为 `56,658,944`，与包内实际文件不一致；三个 VC 运行库的清单大小/哈希也与实际文件不一致。`@oai/cua` 内同名 Rust helper 与 `@oai/sky` 内文件大小相同，PE 各节内容一致，整体 SHA-256 差异来自 Authenticode 签名/证书表。Rust helper 0.8.8 相对 0.8.6 仅有少量函数布局变化（`.pdata` 2905 个函数、`.text` 缩小 `0x80` 字节），可见字符串集合一致（仅证书链从 CA 03 更新到 CA 04）；Swift helper 0.8.8 的 `.text`、`.rdata` 及各 `.sw5*` 段与 0.8.6 完全相同，差异仅限签名/时间戳。

### 新增伴生组件：Windows Skydive

`26.1215.5372.0` 在 MSIX 中新增 `Application Id="Skydive"`（`ChatGPT.exe --open-skydive`）、执行别名 `openai-skydive-taskbar.exe -> app/resources/skydive/Skydive.exe` 与 `com.microsoft.windows.copilotkeyprovider` 扩展；`app.asar` 主进程将 `--open-skydive` 路由到 `openNativeCompanion`，通过 `launchSkydive({alias, pipeId, expectedImage})` 启动 `Skydive.exe`，并用随机命名的命名管道 `\\.\pipe\codex-skydive-<hex>` 与该进程交换设置/launcher 状态。`resources/skydive/` 含 Swift + WinUI 3 主程序、`SkydiveRTC.dll`（libwebrtc 封装，25 个导出）及 XAML/引导资源。完整分析见 [skydive-windows-analysis.md](skydive-windows-analysis.md)。

## 二、模型侧主入口：unified-computer-use / cua_repl

当前包内的默认模型路径是 `unified-computer-use` 插件生成的 `cua_repl` MCP 服务。

```text
模型
  └─ MCP 工具：cua_repl.js / js_reset / turn_ended
       └─ node_repl.exe（持久 JavaScript 会话）
            └─ import("@oai/cua/tinyskyAlt")
                 ├─ globalThis.cua.browsers
                 │    └─ nodeRepl.rpc("browser") → @oai/browser-desktop/service
                 └─ globalThis.cua.computer
                      └─ nodeRepl.rpc("sky") → @oai/sky/service
                           └─ target = "windows"
                                └─ host native pipe → codex-computer-use.exe
```

### 当前本机生成的配置

`~/.codex/plugins/cache/openai-bundled/unified-computer-use/26.1215.41732/.mcp.json`：

- 服务名：`cua_repl`
- 命令：`cua_node/bin/node_repl.exe`
- 参数：`["--require-browser-access"]`
- `enabled_tools`：`js`、`js_reset`、`turn_ended`
- `tools.js.output_token_limit`：`25000`
- `CUA_REPL_ENABLED_SURFACES=browser,computer`
- `NODE_REPL_JS_BANNER=await import("@oai/cua/tinyskyAlt");`
- `NODE_REPL_TRUSTED_SERVICES={"browser":"@oai/browser-desktop/service","sky":"@oai/sky/service"}`
- `CUA_REPL_CONFIRMATION_POLICY_CONFIG={}`
- `CUA_REPL_OMIT_CONFIRMATION_POLICY={"aeon":false}`
- `SKY_CUA_NATIVE_PIPE=1`
- `SKY_CUA_NATIVE_PIPE_DIRECTORY=\\.\pipe\codex-computer-use-<uuid>`
- `BROWSER_USE_AVAILABLE_BACKENDS=chrome,iab,mcpapps`

宿主在启动前会按运行时插件模板写入 `.mcp.json`；`@oai/cua-repl` 插件模板本身是 disabled 且无启动参数，由 Desktop 填充命令、环境变量、surfaces 和说明覆盖。

### 旧插件的位置

`computer-use`、`browser`、`chrome` 插件仍随包分发并保留启用记录，但宿主按 `cuaReplSurfaces` 动态移除对应旧 skill：

- unified 接管 `browser` 时，移除旧 `browser` / `chrome` 技能入口；
- unified 接管 `computer` 时，移除旧 `computer-use` 技能入口；
- 旧 `node_repl` MCP 与旧 `@oai/sky` 包仍存在，供回退、其他平台和兼容路径使用。

## 三、宿主选择逻辑

宿主的 CUA 功能开关来自 `desktopFeatureAvailability`（app-server 下发），关键字段：

| 字段 | 作用 |
| --- | --- |
| `browserUseTinysky` | 启用 unified `cua_repl` 运行时 |
| `computerUse` | 启用原生桌面 Computer Use |
| `computerAudio` | 允许系统音频录制（还需模型支持 audio 模态） |
| `externalBrowserUse` | 启用 Chrome/Chromium 扩展后端 |
| `inAppBrowserUse` | 启用内置浏览器 `iab` |
| `dotBrowserUse` | 启用 Dot 浏览器（依赖 iab） |
| `mcpAppsBrowserUse` | 启用 `mcpapps` 侧栏应用后端 |
| `deferCuaTools` | 工具延迟暴露策略；影响 `omit_tools_from` |
| `omitCuaConfirmationPolicyBySku` | 按 SKU 省略确认政策 |
| `lazyTrustedWorker` | `NODE_REPL_LAZY_TRUSTED_WORKER` |

### 后端列表

```js
const browserBackends = [];
if (features.externalBrowserUse) browserBackends.push("chrome");
if (features.inAppBrowserUse) {
  browserBackends.push("iab");
  if (features.dotBrowserUse) browserBackends.push("dot");
  if (features.mcpAppsBrowserUse) browserBackends.push("mcpapps");
}
```

本机快照得到 `chrome,iab,mcpapps`。

### unified 启用条件

```text
unifiedEnabled =
  browserUseTinysky
  && !isWsl
  && nodePath/nodeReplPath 存在
  && appServerVersion 支持 mcpToolExposure
  && unified-computer-use 已安装、已启用、availability=AVAILABLE
```

在此基础上：

```text
cuaReplSurfaces = []
if (unifiedEnabled && browserBackends.length > 0) -> "browser"
if (unifiedEnabled && computerUse && computerUsePluginEnabled && win32) -> "computer"
```

本机 `cuaReplSurfaces=["browser","computer"]`。

在 Windows 上，unified `computer` 生效后，旧 `computer-use` 通过 `node_repl` 的直接路径被关闭；macOS 存在独立 `Codex Computer Use.app` 服务路径，逻辑不同。

## 四、`cua_repl` 环境与工具定义生成

宿主从 `@oai/cua-repl` 读取平台 Markdown 指令并组装工具描述：

- `NODE_REPL_TOOL_OVERRIDES`：覆盖 `js`、`js_reset` 工具描述与字段说明；
- `js.description`：平台描述 + 浏览器段落或禁用说明 + 原生电脑段落或禁用说明 + 输出说明 + 可选音频说明 + 任务完成说明；
- `js_reset.description`：重置持久 JS 会话的说明；
- 服务端 `server_instructions`：`UI automation through cua_repl using the initialized cua API.`
- `CUA_REPL_BROWSER_ENV`：`codex-app`（默认）、`training`、`cloud`、`orbit`，决定浏览器文档变体和工具描述。

`cua_repl` 的文档不是一次性静态 prompt：

1. 首次执行/进入 `cua` API 时，`create_bootstrap_emitter` 通过 `nodeRepl.write` 注入 `cua.core` 文档；
2. 首次选择浏览器时注入该浏览器实例的文档；
3. 首次声明 `browser.window` 时追加 browser-windows 指引；
4. 第一次选择浏览器后注入 `other-browser-apis`；
5. `cua.rewriteDocumentation()` 或模型变更提示后可重新输出文档。

## 五、内置提示注入与确认政策

### 纯文本确认政策

`@oai/cua/tinyskyAlt` 在组装文档时按以下优先级选择确认政策：

1. `CUA_REPL_CONFIRMATION_POLICY_CONFIG`（JSON，按 key 取字符串，UTF-8 ≤ 20 KB）：
   - 环境为 `orbit` 或产品 SKU 为 `aeon` 时取 `dot_cua_confirmation_policy`；
   - 其他情况取 `computer_use`；
2. `CUA_REPL_OMIT_CONFIRMATION_POLICY`：按 `product_sku` 返回 true 时省略政策；
3. `requestMeta["openai/confirmation_policies"]` 中的 `computer_use`；
4. 内置 `tinysky-alt-confirmations.md`；
5. 训练环境（`training`）使用调用方传入值或空串；
6. `orbit` 环境使用 `dot_captcha_confirmation_policy` 动态生成 CAPTCHA 条款。

宿主当前传入 `CUA_REPL_CONFIRMATION_POLICY_CONFIG={}`，并传入 `CUA_REPL_OMIT_CONFIRMATION_POLICY={"aeon":false}`。

### CAPTCHA 动态政策

`dot_captcha_confirmation_policy.js` 只在以下条件同时满足时覆盖政策：

- 环境为 `orbit` 或 SKU 为 `aeon`；
- 请求元数据中的模型匹配 `/^gpt-(?:next$|(\d+)(?:\.(\d+))?-(?:sol|astra)(?:$|-))/`，且版本 > 6 或 6.x≥2；
- `training` 返回空串，否则按 `dot_tool_confirmation_captcha` 开关返回：
  - 允许自动解 CAPTCHA；
  - 每次求解前询问；
  - 或配置覆盖文案。

## 六、宿主原生管道与审批桥

Windows 上 `@oai/sky` 选择 native pipe 路径（`nodeRepl.env.SKY_CUA_NATIVE_PIPE==="1"`）：

1. 宿主生成命名管道 `\\.\pipe\codex-computer-use-<uuid>`，监听连接；
2. `node_repl` 通过宿主注入的 `nativePipe.createConnection` 连接；
3. 客户端发 4 字节 LE 长度前缀 + JSON-RPC 2.0；
4. 宿主把内部 `request` 转发给 `WindowsHelperTransport`，后者启动 `codex-computer-use.exe`，走 stdio NDJSON；
5. helper 需要应用审批时返回 `approvalRequest`；宿主向 node_repl 发 `requestComputerUseApproval` 请求，经 `createElicitation` 显示 Codex 审批 UI；批准后重试，并带上 `x-oai-cua-approved-app` 元数据；
6. helper 退出码 130 或 Escape 文本会写 turn 级中断标记，并让同 turn 后续请求立即失败。

宿主同时维护：

- `codexTurnMetadata`：`session_id`、`turn_id`、`thread_id`、`call_id`、模型信息等；
- 活动 turn 跟踪：按 socket 记录当前 turn，切换/`end_turn` 时补发 `ended` 分析事件；
- `notify` 配置：确保 `config.toml` 的 `notify` 包含 `codex-computer-use.exe turn-ended`（以及 `--previous-notify` 保留原通知），使 helper 能收到 turn-ended 通知；
- 单并发限制：同一 native pipe 服务器上一次只允许一个非 `close`/`end_turn` 请求，否则返回 `Computer Use helper already has an active request`；
- 审批超时 300 秒，管道关闭时拒绝所有待决审批。

## 七、音频启用条件

`computerAudio` 需要全部满足：

1. 宿主功能开关 `computerAudio=true`；
2. 平台为 Windows 或 macOS；
3. `node_repl` 与原生电脑 surface 可用；
4. 查询 app-server 模型列表，存在至少一个声明 `inputModalities` 含 `audio` 的模型；
5. 本地宿主（非远程连接）；
6. `@oai/sky` ≥ `0.7.14-0` 且 `@oai/cua-repl` ≥ `0.1.3-0`；
7. app-server 版本支持 `computerAudio`。

满足后宿主注入：

```text
SKY_ENABLE_AUDIO=1
NODE_REPL_ENABLE_AUDIO=1
SKY_AUDIO_MODEL_ALLOWLIST=<模型 ID JSON 数组>
```

不满足时注入 `SKY_ENABLE_AUDIO=0`、`NODE_REPL_ENABLE_AUDIO=0`。Windows native pipe 服务器自身也给 helper 传 `SKY_ENABLE_AUDIO=1`。

## 八、浏览器后端选择与配置

宿主根据功能开关生成 `BROWSER_USE_AVAILABLE_BACKENDS`；当前为 `chrome,iab,mcpapps`。

浏览器服务环境变量还包括：

- `BROWSER_USE_BACKEND_API_URL`
- `BROWSER_USE_BROWSER_CLIENT_BUILD`
- `BROWSER_USE_CODEX_APP_BUILD_FLAVOR` / `BROWSER_USE_CODEX_APP_VERSION`
- `BROWSER_USE_TINYSKY_ENABLED`
- `BROWSER_USE_PREFERRED_EXTENSION_INSTANCE_ID` / `BROWSER_USE_PREFERRED_WINDOW_ID`
- `BROWSER_USE_FULL_CDP_ACCESS_ENABLED`
- `BROWSER_USE_SECURITY_MODE`
- `BROWSER_USE_AUTOMATED_SAFETY_PRECHECKS_ENABLED`
- 访问验证：`BROWSER_USE_ACCESS_PIPE_PATH`、`BROWSER_USE_ACCESS_EXECUTOR_ID`、`BROWSER_USE_ACCESS_VERIFYING_IDENTITY`
- 认证代理：`BROWSER_AUTH_BROKER_SOCKET_PATH` 等

详细实现见 [codex-cua-browser.md](codex-cua-browser.md)。

## 九、打包目录与源码还原位置

```text
app/resources/
├── cua_node/
│   ├── manifest.json
│   └── bin/
│       ├── node.exe / node_repl.exe
│       └── node_modules/@oai/
│           ├── sky/             0.8.8
│           ├── cua/             0.2.10
│           ├── cua-repl/        0.1.9
│           └── browser-desktop/ 0.1.1
├── plugins/openai-bundled/plugins/
│   ├── computer-use/            26.1215.41732
│   ├── unified-computer-use/    26.1215.41732
│   ├── browser/                 26.1215.41732
│   └── chrome/                  26.1215.41732
├── skydive/                     Windows Skydive（Skydive.exe、SkydiveRTC.dll、XAML/资源）
├── app.asar                     宿主主进程代码
└── webview.asar                 渲染层与设置 UI
```

上一版（`26.1212.4238.0` / 0.8.6）的 JS 包全部用 Prettier 展开为可读源码，存放在工作区忽略目录 `tmp/codex-cu/reconstructed/`；本轮 `26.1215.5372.0` 增量取证、展开的宿主 bundle、新包差异与 Skydive 提取物位于 `tmp/codex-cu/update-26.1215/`：

```text
tmp/codex-cu/reconstructed/
├── oai/sky/dist/...               逐文件展开的 @oai/sky 源码
├── oai/cua/dist/lib/js/oai_js_cua/ @oai/cua 源码
├── oai/cua-repl/                  启动器、指令、插件模板
├── oai/browser-desktop/scripts/   browser-client / service / core（展开）
├── browser-plugin/                缓存的 browser 插件与文档
├── chrome-plugin/                 随包 chrome 插件（扩展 host、安装脚本）
├── computer-use-plugin/           旧 computer-use 插件
├── unified-computer-use/          运行时生成的 unified 插件缓存
├── node_repl/                     从 node_repl.exe 内嵌资源提取的 JS 源码
│   ├── kernel.js                  vm 持久会话、banner、nodeRepl 基础桥
│   ├── worker-runtime.js          emitImage/emitAudio、requestMeta、exec 状态
│   ├── privileged-node-repl.js    信任服务 RPC、nativePipe、createElicitation、config、otel
│   ├── privileged-node-repl-config.js
│   ├── tracing.js                 信任服务/approval/turn_ended 消息分派
│   ├── diagnostics.js / realmChecks.js / meriyah.umd.min.js
└── host/
    ├── early-bootstrap-916.js     宿主 CUA 相关主进程 bundle（展开）
    └── config.snapshot.toml       本机宿主生成配置快照
```

还原方式：复制原始 npm 包后对 `.js/.mjs` 执行 `prettier --write`；模块路径与 `.d.ts` 保持原结构，标识符仍是压缩后的短名。本轮新增/变化源码可直接在 `tmp/codex-cu/update-26.1215/app-new/`（`early-bootstrap-134-…js`、`early-bootstrap-928-…js`、`package.json`）和 `tmp/codex-cu/update-26.1215/strings/` 中检索。

Rust/Swift helper 的原工程目录级可读源码重建位于：

```text
tmp/codex-cu/reconstructed-src/
├── rust-helper/   Cargo.toml + src/（32 个 .rs）+ README.md + EVIDENCE.md
└── swift-helper/  Package.swift + Sources/ComputerUse/（26 个 .swift）+ README.md + EVIDENCE.md
```

两者均是带 RVA/字符串证据的可读等价源码，不是原始工程逐字文本；helper 二进制无法还原为原始工程源码的部分以 `[推断]`/未决点标注。
