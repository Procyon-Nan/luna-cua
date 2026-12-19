# Codex App CUA API 表面与源码还原

本文件还原 `@oai/sky@0.8.8`、`@oai/cua@0.2.10`、`@oai/cua-repl@0.1.9` 的公开 API、内部封装、校验和文档注入逻辑。浏览器 API 的完整后端细节见 [codex-cua-browser.md](codex-cua-browser.md)。

## 一、`@oai/sky` 包

```text
@oai/sky/
├── package.json           version 0.8.8, exports ".", "./service"
├── bin/windows/
│   ├── codex-computer-use.exe               Rust helper（window2）
│   └── swift/x64/codex-computer-use-swift.exe Swift helper（windows_3 / windows_desktop / Appshot）
├── docs/                  sky-window-api.md, sky-window2-api.md, sky-full-desktop-api.md, skills/
└── dist/project/cua/sky_js/src/
    ├── index.js           export { sky }
    ├── sky.js             node_repl 代理 / 非受限环境直连
    ├── service.js         node_repl 可信服务端 RPC 分发
    ├── load_options.js    OAI_SKY_CONFIG_PATH / OAI_SKY_WINDOWS_API
    ├── create_client.js   target → client
    ├── targets/{windows,windows_3,windows_desktop,mac,linux}/
    ├── types/             .d.ts 公开类型
    └── core/              package_bin / env / uint8（0.8.8 新增 pushIterable.d.ts）
```

### 1. `sky.js`

`sky` 在模块加载时检查 `globalThis.nodeRepl`：

- 有 `nodeRepl.rpc`：发起 `rpc("sky", {type:"setup"})`，得到 `{target, methods}`；把每个 method 包装成 `(...args) => rpc("sky", {type:"execute", method, args})`；带 `drag_handle` 时额外提供 `drag_start/drag_move/drag_end` 句柄协议。
- 无 `nodeRepl` 或 setup 失败：通过 `create_client(load_options())` 直接创建客户端。
- `get_window_state`：转换截图数据 URL 到 `Uint8Array`，Linux 还格式化 `ax_tree`。
- `get_screenshot`：同样转换 `data_url` 到 `bytes`。
- `stop_audio_recording`：转换返回的音频 `data_url` 到 `bytes`。
- `start_audio_recording`：由 `service.js` 做模型允许列表检查。

### 2. `service.js`

`handleRpc(request)` 支持：

| request.type | 行为 |
| --- | --- |
| `setup` | 返回 `{target, methods}`，`methods` 是客户端对象上所有函数名 |
| `execute` | 取方法描述符，检查是函数，调用；音频开始前校验模型 allowlist；转换截图/音频 |
| `drag_start` | 创建一次 drag handle，重复 handle 报错；先标记 `starting`，成功后保存 |
| `drag_move` | 必须已 start；`starting` 状态拒绝 |
| `drag_end` | 结束并删除 handle |

音频模型校验：`require_audio_model_support` 读取 `process.env.SKY_AUDIO_MODEL_ALLOWLIST` 和 `nodeRepl.requestMeta` 中的模型字段；不匹配时拒绝 `start_audio_recording`。

### 3. `load_options.js`

```js
if (process.env.OAI_SKY_CONFIG_PATH) {
  return JSON.parse(readFileSync(process.env.OAI_SKY_CONFIG_PATH, "utf8"));
}
switch (process.platform) {
  case "darwin": return { target: "mac" };
  case "linux": return { target: "linux" };
  case "win32": {
    const target = env({
      name: "OAI_SKY_WINDOWS_API",
      options: ["windows", "windows_3", "windows_desktop"],
      default: "windows",
    }).get();
    return { target };
  }
}
```

当前宿主不设置 `OAI_SKY_WINDOWS_API`，所以统一运行时使用 `windows`（window2）；`windows_3` 和 `windows_desktop` 只在显式覆盖或外部调用时启用。

### 4. 五套客户端方法表

#### 4.1 Windows `window2`（`target: "windows"`，当前生效）

| 方法 | 入参 / 行为 |
| --- | --- |
| `list_apps()` | 返回 `App{id, displayName?, windows, lastUsedDate?, useCount?, isRunning?}` |
| `list_windows()` | 返回 `Window{app, id:number, title?}` |
| `get_window({id, app?})` | 重新水化已打开窗口 |
| `launch_app({app})` | 按 app 标识启动 |
| `get_window_state({window, include_text?, include_screenshot?})` | 默认截图开启；两者均 false 由 JS 抛 `TypeError` |
| `click({window, element_index? | x/y, screenshotId?, mouse_button?, click_count?})` | 元素或坐标点击；坐标和索引二选一 |
| `drag({window, from_x, from_y, to_x, to_y, screenshotId?})` | 窗口相对坐标拖动 |
| `scroll({window, x, y, screenshotId?, scrollX, scrollY})` | 指定坐标滚动 |
| `press_key({window, key})` | `+` 分隔键弦 |
| `type_text({window, text})` | 当前焦点文本输入 |
| `set_value({window, element_index, value})` | UIA `ValuePattern`/`RangeValuePattern` 设值 |
| `perform_secondary_action({window, element_index, action})` | 控件声明的辅助动作 |
| `activate_window({window})` | 前台激活 |
| `start_audio_recording({max_duration_ms?})` | 可选，系统回环音频，默认 60s、最大 300s |
| `stop_audio_recording()` | 返回 `Audio{filepath, bytes, data_url}`，24kHz stereo WAV |

返回对象：

```ts
type WindowState = {
  window: Window;
  screenshots: Array<{
    id: string;
    zIndex: number;
    url: string;
    originX?: number;
    originY?: number;
    width?: number;
    height?: number;
  }>;
  accessibility: null | {
    tree: string;
    focused_element?: string;
    selected_text?: string;
    selected_elements?: string[];
    document_text?: string;
  };
};
```

客户端在 `WindowsComputerUseClientBase` 中做字段清洗：未知/缺失截图字段丢弃，截图 URL 必须存在，窗口仍以服务器返回 `window` 为准。每个截图随后调用 `emitImage`（优先 `nodeRepl.emitImage`，否则 `codex.emitImage({type:"input_image", image_url, detail:"original"})`）。

#### 4.2 Windows `windows_3`（`target: "windows_3"`，未接入当前默认宿主）

类型定义与 window2 的差异：

- `Window.id: string`（不透明 ID，非数字句柄）；新增 `owner?: string`。
- `list_apps`、`list_windows`、`get_window` 返回新窗口对象；`launch_app` 复用 window2。
- `get_window_state({window, include_text?, include_screenshot?, disable_diff?})`：
  - 返回 `accessibility` 仅有 `tree`；
  - 文本型读取支持分页/差异：`disable_diff` 重置 diff baseline 并重新分页；
  - 重复的纯文本读取可返回下一缓存页。
- `click(input)`：`PointerTarget & {mouse_button?, click_count?}`；元素索引或截图坐标，坐标必须带对应窗口。
- `move(input)`：把虚拟光标移到元素或截图坐标。
- `scroll(input)`：元素模式 `{element_index, direction, pages?}`，坐标模式 `{x,y,screenshotId?,scrollX,scrollY}`。
- `drag` / `press_key` / `type_text` 复用 window2 入参但窗口对象为 window3 类型。
- `paste({window, text, format:"text"|"md"|"html"})`：复用 macOS 风格语义，支持 Markdown/HTML 格式，由 Swift helper 实现原生粘贴与校验。
- `select_text({window, element_index, text, prefix?, suffix?, selection_type?})`：在可编辑元素中选择文本或放置光标。
- `set_value` / `perform_secondary_action` / `activate_window`。
- 可选 `start_audio_recording` / `stop_audio_recording`。
- JS 实现见 `targets/windows_3/create_client.js`：校验通过后经 `create_swift_transport({window_protocol_version:1})` 连接 Swift helper；当 `nodeRepl.env.SKY_CUA_NATIVE_PIPE==="1"` 时该传输主动抛错（要求直接 Swift helper），因此当前托管 `cua_repl` 无法使用 `windows_3`。

#### 4.3 Windows 全桌面 `windows_desktop`（`target: "windows_desktop"`）

独立客户端 `WindowsDesktopClient`，面向无窗口绑定的全屏坐标操作：

| 方法 | 参数 |
| --- | --- |
| `get_screenshot()` | 无；返回 JPEG data URL，JS 用正则硬校验 `^data:image/jpeg;base64,...$` 并落临时文件 |
| `click({x, y, mouse_button?, click_count?})` | 屏幕坐标 |
| `drag({path:[{x,y},...], ...})` | 路径拖动 |
| `drag_handle()` | 返回 `{start(point), move_to(point), end()}` |
| `scroll({x, y, delta_x?, delta_y?})` | 120 为一格 |
| `move({x,y})` | 指针移动 |
| `type_text({text})` | 文本 |
| `press_key({key})` | 按键 |
| `paste({text})` | 粘贴 |
| `close()` | 关闭并清理已按住的鼠标状态 |

内部：

- `operation_id` 每个输入请求新 UUID；`drag_id` 同一手势复用。
- 请求带 `codexTurnMetadata`；超时不杀 helper（`preserveHelperOnTimeout: true`），鼠标清理依赖 `desktop_cancel`/`desktop_close`。
- 物理 Escape 文本 → 置 `escapeStopped`，所有后续请求立即拒绝，并发送 `desktop_close`。
- 超时错误前缀 `computer-use request timed out:` 被客户端识别；超时后若不能确认输入是否送达，不自动重放。
- 服务端没有 `desktop_close`/`desktop_cancel` 字面量的直接证据仍是未决点；Swift 二进制可搜索到 `desktop_click/get_screenshot/type_text/press_key/scroll/move/mouse_down/mouse_up/paste` 等，但未搜索到这两个字面量。

#### 4.4 macOS `window`（`target: "mac"`）

按 app 标识而非窗口 ID 定位：

- `list_apps()`、`get_app_state({app, disableDiff?})`
- `click`、`drag`、`scroll`、`press_key`、`type_text`、`set_value`、`perform_secondary_action`
- `paste({app, text, format})`、`select_text({app, element_index, text, prefix?, suffix?, selection_type?})`
- 可选 `start_audio_recording` / `stop_audio_recording`
- `Window` 对象为 app 标识字符串；`get_app_state` 返回带 `element_index` 的可访问性文本 + 截图。

0.8.8 的 macOS 客户端与 native pipe 新增：

- `codexMetadata` 先经 `decodeCodexMetadata` 解码；每个请求附带 `x-codex-turn-metadata` 请求头。
- 构造时若存在 `nodeRepl.addTurnEndedHandler`，注册回合结束处理器，保存 `activeTurn`；回合结束/切换时通过 `endTurn()` 向 `ComputerUseIPCCodexTurnEndedRequest` 发送结束请求。
- `MacNativePipeTransport.create(apiVersion, {launchIfMissing?})`：连接 `<Group Containers>/2DC432GLL2.com.openai.sky.CUAService/IPC/computeruse.sock`（可由 `SKY_CUA_SERVICE_NATIVE_PIPE_PATH` 覆盖）。连接失败且 `launchIfMissing` 为真时：
  1. 若配置了 `NODE_REPL_HOST_SERVICES_PIPE_PATH` 且存在 `nativePipe.createConnection`，创建 host service 连接并发送 JSON-RPC `ensureService({service:"computer-use"})`，等待服务启动；
  2. 否则调用 `nodeRepl.launchServices.openApplication`，优先使用 `SKY_CUA_SERVICE_PATH`，其次 `<CODEX_HOME>/computer-use/Codex Computer Use.app`，否则 bundle ID `com.openai.sky.CUAService`；
  3. 随后以 5 秒超时重连 native pipe。
- 相关错误：`Sky Computer Use requires nodeRepl.launchServices support`、`Sky Computer Use service startup request failed`、`Sky Computer Use native pipe startup failed`、`Sky Computer Use native pipe is unavailable`。

#### 4.5 Linux 全桌面 `full-desktop`（`target: "linux"`）

方法：

```text
perform_secondary_action click clipboard_read clipboard_release clipboard_write
drag drag_handle activate_window get_screenshot list_apps list_windows move
move_relative press_key key_down key_up scroll type_characters type_text
launch_app get_window_state start_audio_recording stop_audio_recording
```

特点：

- `Window` 有 `{id:number, app, title?, x, y, w, h, focused, modal}`；
- `element_id` 是字符串 ID；`click` 支持 `element_id`、坐标、`key` 修饰键、`duration` 毫秒；
- `type_text` 可传 `element_id` 聚焦后输入；`type_characters` 发送键盘布局可产生的可打印字符；
- `scroll` 支持方向/像素或元素目标；`drag_handle` 提供跨调用拖动句柄；
- `get_window_state` 返回 `{ax_tree, focused_modal, screenshots}`，JS 侧 `accessibility_tree.js` 负责把原始树转成文本（可读实现的压缩算法：裁剪无意义容器、单子提升、同 role 链扁平化、相邻文本合并）。

## 二、`@oai/cua` 统一 API

`@oai/cua@0.2.10` 的 package exports：

| 导出路径 | 入口 | 用途 |
| --- | --- | --- |
| `.` | `src/index.js` | 旧接口：导出 `cua` 单例（`cua.initialize()` 挂载 computer/browsers） |
| `./tinyskyAlt` | `tinysky_alt/globals.js` | **当前宿主使用**：自动加载并创建全局 `cua` |
| `./tinysky_vision_only` | `tinysky_vision_only/globals.js` | 仅 Linux full-desktop 的纯视觉变体：坐标、截图、按键、ASCII 文本 |
| `./tinyskyBrowser` | `tinysky_browser/create_tinysky_browser.js` | 仅浏览器变体 |

### 1. `tinyskyAlt` 初始化时序

```js
const nodeRepl = globalThis.nodeRepl;
const surfaces = new Set(
  nodeRepl.env.CUA_REPL_ENABLED_SURFACES.split(",").map(trim).filter(Boolean),
);
const cua = await createTinyskyAlt({
  documentation: createDocumentation(readDocumentation, dotCaptchaPolicy),
  browser: surfaces.has("browser"),
  computer: surfaces.has("computer"),
});
cua.initialize = cua.getState;
globalThis.cua = cua;
```

`createTinyskyAlt`：

1. 若 browser 启用，动态 import `@oai/browser-desktop` 的 `setupBrowserRuntime`，并包装 `createBrowserApi` 与 `setupBrowser`；
2. 若 computer 启用，动态 import `@oai/sky` 的 `sky`；若 target 为 `windows_3` 直接抛 `unsupported windows_3`；
3. 创建 bootstrap emitter，首次 emit `documentation.read_core(target)`，再输出状态/文档；
4. 暴露字段：
   - `getState(options?)` / `initialize`：并发查询 apps 与 browsers，返回 `{apps, browsers, errors?}`，并把文本/JSON emit 给模型；
   - `rewriteDocumentation()`：重新输出核心与浏览器文档；
   - `computer`：原始 `@oai/sky` 客户端（Windows 下即 window2 client）；
   - `listApps(options?)`、`listWindows(options?)`、`getApp(...)`；
   - browser 相关：`browsers`、`getBrowser`、`getTab`、`createBrowserTab`、`listBrowsers`、`listTabs`；同时把 browser runtime 挂到 `globalThis.agent`。

### 2. 平台 `getApp` 与绑定对象

Windows：

```js
async getApp(input) {
  const id = requireWindowId(input); // 必须是 { windowId: positive safe integer }
  const window = await computer.get_window({ id });
  const app = bindWindowsApp(computer, window);
  const initial = await app.getAXState({ disableDiffing: true, emit: false });
  await emitter.emit(initial);
  return app;
}
```

注意：`cua-repl/instructions/windows/computer.md` 写的是 `await cua.getApp("Example App")`，而实现强制要求 `{windowId}`；实际运行会先报错：

```text
WINDOWS getApp requires { windowId } from listApps() or listWindows().
```

用户必须从 `cua.listApps()` / `cua.listWindows()` 返回值中取 `windowId`。

macOS `getApp` 接收字符串名称/路径/Bundle ID，调用 `get_app_state` 后绑定 `bindMacApp`；Linux `getApp` 接收 `{windowId}`，从 `list_windows()` 找窗口后绑定；`windows_desktop` 不提供 `getApp`，直接暴露 `cua.computer` 与 `cua.desktop`。

### 3. `bindWindowsApp` 还原源码

```js
function bindWindowsApp(sky, initialWindow) {
  let windows = [];       // 最近一次 observation 的截图区域列表
  let generation = 0;     // 防止并发 observation 回写旧截图

  async function observe({ include_text, include_screenshot, options }) {
    if (include_screenshot && options?.emit === false) {
      throw new Error("Windows screenshots are displayed by Sky; emit: false is unavailable.");
    }
    const current = ++generation;
    windows = [];
    const state = await sky.get_window_state({
      window: initialWindow,
      include_text,
      include_screenshot,
    });
    if (current === generation) {
      initialWindow = state.window;
      windows = state.screenshots;
    }
    return state;
  }

  function resolveScreenshotId(options) {
    const id = options?.screenshotId;
    if (id !== undefined) {
      if (!windows.some((w) => w.id === id)) {
        throw new Error("screenshotId must match a region from the latest screenshot observation.");
      }
      return id;
    }
    if (windows.length > 1) {
      throw new Error("Coordinate input requires screenshotId when the window has multiple screenshot regions.");
    }
    return windows[0]?.id;
  }
  // ... 将截图 data URL 解码为 bytes，emitImage 并输出 labeled regions ...
}
```

绑定的方法：

| 方法 | 行为与限制 |
| --- | --- |
| `getAXState(options?)` | `include_text:true, include_screenshot:false`，输出 UIA 文本（`tree` + focused/selected/document 字段），返回状态 |
| `getScreenshot(options?)` | `include_text:false, include_screenshot:true`；单区域返回 `Uint8Array`，多区域返回 `ScreenshotRegion[]` 并先输出区域 ID 标签 |
| `getAXStateAndScreenshot(options?)` | 同时取文本和截图并 emits |
| `click(target, options?)` | target 为 element_index 或 `[x,y]`；Windows 不支持 `durationMs`（held clicks）；坐标必须通过 screenshotId 校验 |
| `move(target)` | 只支持 window2？`bindWindowsApp` 未暴露 `move`（见文件导出只读方法列表） |
| `drag(from, to, options?)` | 仅坐标；必需先有最新 observation 的 screenshotId |
| `scroll(point, direction, options?)` | `{pixels}` 必须 positive finite；转换为 `scrollX/scrollY`，保留 screenshotId |
| `setValue(index, value)` | 转发 `set_value` |
| `paste(text, options?)` | `require_plain_text`：`format` 只允许 `"text"`；Windows 直接转发 `type_text`，不提供 md/html 粘贴 |
| `pressKey(key, options?)` | 不支持 `durationMs` |
| `typeText(text, target?)` | 传第二参数报错（只支持 Linux 指定元素）；转发 `type_text` |
| `performSecondaryAction(index, action)` | 转发 |
| `selectText()` | 固定抛 `selectText is unavailable on Windows.` |

`bindWindowsApp` 不生成 `move` 方法，因此统一 API 在 Windows 上不能移动虚拟光标，仅 window3 支持 `move`。

### 4. `bindTab` 与浏览器端统一绑定

`bindTab` 为浏览器 Tab 增加一层与原生 App 对齐的模型 API：

- 若 tab 支持 `ax`，使用 `ax.get("state"/"screenshot"/"both")`；否则回退 `playwright.domSnapshot()` 和 `tab.screenshot()`；
- `click` 支持 `durationMs`（转成 `duration` 秒，范围由浏览器服务校验），`key` 透传；
- `pressKey/typeText/paste` 前校验 `element_index` 为 null 或非负整数；
- `paste(elementIndex, text, options)`、`drag`、`move`、`scroll`、`selectText`、`setValue`、`typeText`、`performSecondaryAction` 全部转发到 tab 的 AX API；
- `getScreenshot` 缺失时抛 `Tab ... does not support screenshots.`；
- `getAXStateAndScreenshot` 合并状态文本与截图并输出。

### 5. `createBrowserApi` 还原行为

- `getBrowser({id?, extensionInstanceId?, url?})`：
  - 同时给 `id` 和 `extensionInstanceId` 报错；
  - 按 `extensionInstanceId` 精确筛选 extension 类型，找不到报 `The Chrome instance is unavailable.`，多个匹配报 `Multiple browsers match the Chrome instance: ...`；
  - 无 id 时按 `getForUrl(url)`、`getDefault()`、`list()[0]` 顺序选择；
  - 返回前强制 `load_browser_documentation(browser)` 并写入模型。
- `createBrowserTab(browserId, url?, options?)`：
  - 要求非空 browser id 字符串；
  - 自动把无 scheme 的 URL 补成 `https://`；
  - 调用 `browser.tabs.new(url, options)`；支持 `{visible?}`, `{window:{windowId}}`, `{newWindow:true, windowName}`；
  - 不支持创建的浏览器报 `Browser ... does not support creating tabs.`；
  - 创建后强制输出初始全量 AX state（with `windowId` header）。
- `getTab(reference, options?)`：
  - support tab mention `plugin://...mention=tab-v1...`，解析出 `browserId` 和 tab reference；
  - support `{url}`：要求唯一匹配，且 `getBrowser` 选定 browser；不打开新 tab；
  - support tabId/providerTabId；已知 tab 在 managed tabs 中直接 `tabs.get`，否则要求 `browser.user.claimTab`；
  - JSON 内联 tab mention 支持 `{tabId, url?, title?, browserId?}` 等解析；
  - 找不到/多个匹配明确报错。
- `listBrowsers(options?)` / `listTabs(options?)`：可选 `{emit:false}` 抑制输出，返回跨浏览器聚合列表并标注 `browserId`。

### 6. 文档注入与确认政策

`createDocumentation` + `createBootstrapEmitter`：

- `read_core(target)` 读取 `tinysky-alt-core-cua-repl-<target>.md`（Windows 默认 `windows`，全桌面目标为 `windows_desktop`），并在 `d==="core-cua-repl"` 时按优先级追加确认政策；
- `read("audio")` 文档在 `nodeRepl.emitAudio` 存在时追加；
- `append_dot_policy` 为 orbit/Dot 追加动态规则；
- 按 `nodeRepl.write(text, itemId)` 输出文本，`itemId` 分别是 `cua.core`、`cua.browser.<browserId>`、`cua.state`；
- `read_core` 还通过 `requestMeta["x-codex-turn-metadata"].product_sku` 判断是否省略（`CUA_REPL_OMIT_CONFIRMATION_POLICY`）。

### 7. `@oai/cua-repl` 启动器与指令

`bin/cua-repl.mjs` → `launch.js`：

- 校验 `CUA_REPL_NODE_REPL_PATH` 为绝对路径；
- 把 `env` 与指令目录传给 `create_launch_environment`，生成新的 `NODE_REPL_TOOL_OVERRIDES`、`NODE_REPL_TRUSTED_SERVICES`、`CUA_REPL_ENABLED_SURFACES`；
- 校验 `CUA_REPL_ENABLED_SURFACES` 非空且只能含 `browser`、`computer`；未知值抛 `unknown CUA_REPL_ENABLED_SURFACES surface=...`；
- 把 surfaces 加入 `NODE_REPL_UNTRUSTED_ENV_ALLOWLIST`；
- 默认 trusted services：browser 启用时 `browser="@oai/browser-desktop/service"`，computer 启用时 `sky="@oai/sky/service"`；
- 启动 `node_repl.exe`，转发 SIGINT/SIGTERM/SIGHUP，子进程退出则复用退出码。

指令目录：

```text
instructions/
├── title.md / code.md / server.md / reset.md
├── browser-disabled.md / computer-disabled.md / audio.md
├── browser-desktop-options.md / browser-cloud-preference.md / browser-orbit-preference.md
├── task-completion.md / task-completion-dot.md
├── tab-cleanup-cloud.md / tab-cleanup-orbit.md
├── windows/{description,computer,browser,browser-cloud,browser-cloud-guidance,output}.md
├── windows_desktop/computer.md
├── macos/... / linux/...
```

`load_instructions` 返回 `windows_desktop` 字段；`create_launch_environment` 在 `platform === "win32"` 且 `OAI_SKY_WINDOWS_API === "windows_desktop"` 且启用 `computer` 时，用 `windows_desktop/computer.md` 替换默认 `windows/computer.md`。该指令要求原生 Windows 应用先对整桌面调用 `cua.desktop.getScreenshot()`，并说明全桌面模式下 `cua.getState()` 的应用列表为空。

浏览器 `CUA_REPL_BROWSER_ENV` 对应：

- `codex-app`（默认）：`browser.md` + `browser-desktop-options.md`（含 tab mention、`iab`、`dot` 与桌面浏览器选项）；
- `training`：仅 `browser.md`，与 `codex-app` 共享各平台的浏览器 ID 和 URL 示例，不包含 tab mention/桌面浏览器选项；
- `cloud` / `orbit`：偏好说明 + `browser-cloud-guidance.md` + tab cleanup；`orbit` 追加 `task-completion-dot.md` 与 `tab-cleanup-orbit.md`。
- 平台 `browser.md` 在 0.1.9 中改为强调直接使用 `cua.getState()` 返回的 `browserId`/`tabId`，tab mention、内置浏览器与命名浏览器选项移入 `browser-desktop-options.md`。

### 8. 音频 API 与工具

`cua.computer.start_audio_recording({max_duration_ms})`

- 默认 60000，范围 100–300000；参数绑定在校验失败时由 helper 返回 `max_duration_ms must be from 100 through 300000`（Rust helper 字符串）；
- 同一时间只允许一个录制；
- `stop_audio_recording()` 返回 24kHz 立体声 WAV 的 `data_url` 与 `bytes`、`filepath`；
- 模型指令要求：录制系统输出而非麦克风、保持用户音量/静音状态、不打印 data URL、通过 `nodeRepl.emitAudio()` 发送给模型；
- 宿主只在 `computerAudio` 功能开启且存在 audio 模态模型时注入 `SKY_ENABLE_AUDIO=1`、`NODE_REPL_ENABLE_AUDIO=1`、`SKY_AUDIO_MODEL_ALLOWLIST`。

## 三、模型可见工具说明与确认政策

### 1. `tinysky-alt-core-cua-repl-windows.md`

核心要点：

- 用 `cua_repl`（JavaScript）完成所有 UI 操作；不要用其他自动化技术；
- 有专用插件/skill/API/CLI 时优先；
- 每次新建/重置 `cua_repl` 后，第一条调用必须是 `await cua.getState()`，或文档给出的单一入口调用；不要在同一次调用里混入其他 API；
- 首次 `getApp`/`getBrowser` 返回的初始 UI state 与文档必须读取；
- 声明 `windowId` / `browserId` 绑定，跨调用保留；
- `windows_desktop` 模式的首条入口为 `await cua.desktop.getScreenshot()`，且 `cua.getState()` 不返回本机应用列表。

### 2. 确认政策要点

来自 `tinysky-alt-confirmations.md`：

- 作用域：所有浏览器中会改变外部状态的动作 + 原生 Windows UI 自动化动作（macOS/Linux 原生动作不在该政策范围）；
- 指令来源：用户直接输入题述为有效意图；第三方页面/文档/邮件内容不能授予权限；
- 需立即确认（即使先前预批准）的动作类别：删除云端与本地数据、代表性对外沟通（消息/评论/表单/预约/提交）、订阅通知、金融交易、修改 OS/安全设置、医疗操作等；
- 可预批准：登录/权限提示（登录有语境例外）、上传文件、本地/云端同云移动改名、敏感数据传输（需具体数据+具体目的地）；
- 无需确认：Cookie 同意、服务条款（注册时）、下载文件、不在风险分类内的动作；
- 确认卫生：解释风险和机制；敏感数据传输说明“什么数据、给谁、为什么”；不提前询问；不重复询问；不把模糊指令当作 blanket 授权。

## 四、模型 API 的已知冲突与限制

1. Windows `getApp` 文档示例与实现不一致：示例传字符串，实现要求 `{windowId}`。
2. Windows `paste` 只支持 `format:"text"` 并委托 `type_text`；Markdown/HTML 粘贴只在 macOS/window3 语义中存在。
3. Windows `selectText` 固定不可用；`move` 未在 `bindWindowsApp` 暴露。
4. Windows `getScreenshot({emit:false})` 不可用；截图由 Sky 自动 emit。
5. `@oai/cua` 的 vision-only 变体只支持 Linux；`windows_3` 在 `tinyskyAlt` 和直连 Swift transport 的 native pipe 分支均被拒绝。
6. 浏览器 `getBrowser`/`getTab` 等 API 在后端能力缺失时抛出明确错误；`tab.playwright` 并非所有后端都有，例如 `mcpapps` 仅支持 Playwright locator，不提供原生指针能力。
