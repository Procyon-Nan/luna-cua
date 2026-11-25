# @lunacua/core

luna-cua 的 TypeScript 侧：协议、会话、服务与 ChatLuna 工具。

协议层（`@lunacua/core`）不依赖 ChatLuna 或 Cordis。ChatLuna 的工具定义在
`@lunacua/core/chatluna` 子路径里，`@chatluna/tool` 与 `@chatluna/schema`
是 optional peer 依赖：只用协议层的宿主不会加载它们。

Windows x64 的 helper 和覆盖层由同版本的 `@lunacua/win32-x64` 随 npm 可选依赖安装。保持可选依赖启用即可；开发机指定其他构建时设置 `LUNA_HELPER_BIN` 或适配器的 `binaryPath`。核心包不从仓库 `target` 目录自动选取可执行文件。macOS 尚无平台包。

窗口 SDK 使用协议 2。调用 `session.start()` 后从 `await session.windows()` 的实际结果选出窗口；用 `await window.observe({tree: true, screenshot: true})` 返回的 view 读取 `view.observation`。元素点击传 `view.click({element: id})`，其中 id 是这次观察返回的控件 ID；图像点击传 `view.click({x, y})`，单位是输出截图像素。切换窗口须显式激活；每次投递后重新观察。收到 `possibly_sent` 时先读回业务状态，禁止自动重发。

在仓库根运行 `node scripts/probe-window-click.mjs --check` 可离线检查测试夹具。专用 Windows 测试桌面上的交互步骤见该脚本的 `--help`。

| 窗口动作 | 参数与目标 |
|---|---|
| `view.type('LF-204')` | 用 `tree:true` 观察，核对 `observation.keyboard.element` 和 `canType` 后写入 1–256 个非控制字符。每个字符投递前检查原文和选区。 |
| `view.press('End')` | 向本次树观察确认的键盘目标发送导航或编辑键，例如 `Tab`、`End`、`Ctrl+A`；系统快捷键在投递前拒绝。 |
| `view.scroll({x, y, deltaX:0, deltaY:1})` | 在截图落点滚动一格；正 X 向右，正 Y 向下，两个轴均为整数。 |
| `view.drag([{x:10,y:10}, {x:22,y:12}])` | 用左键沿本次截图中的路径拖动；路径包含 2 到 256 个点。 |

在专用 Windows 测试桌面运行 `node scripts/probe-window-click.mjs --actions`，可用夹具的文本值、按键、滚轮和拖动事件独立核对写入结果。

## 作为 ChatLuna 插件

```ts
import * as computerUse from '@lunacua/core/chatluna'

ctx.plugin(computerUse)
```

通过 `ctx.plugin` 加载后，工具服务注册一个 `computer_run({code})`。首次调用取得桌面所有权；同回合的后续调用复用该 QuickJS 环境。默认窗口模式从应用目录匹配目标。以 Windows 画图为例：

```js
var app = (await computer.apps()).find(a => /^Microsoft\.Paint_.*!App$/i.test(a.id))
if (!app) throw Error("应用目录中未找到画图")
var id = app.id
if (!app.windows.length) {
  await app.launch()
  app = (await computer.apps()).find(a => a.id === id)
}
var target = app?.windows.find(w => w.focused) ?? app?.windows[0]
if (target) {
  if (!target.focused) await target.activate()
  var view = await target.observe({tree:true})
  nodeRepl.write(view.tree)
}
```

观察选项包括 `tree`、`screenshot`、`documentText`。截图以原始像素返回，默认开启；只取树时传 `{tree:true,screenshot:false}`。窗口截图自动随 `observe()` 所在的工具调用返回。`show(view)` 可另外输出窗口、树和正文等文本信息，不会重复附图。回合结束、失败、取消或插件卸载时回收环境与 helper。另一个使用新版 helper 的进程争用桌面时立即收到 `desktop_busy`。

窗口仍在打开时，刷新目录并按原 ID 取窗口，无需再次启动。目录保存在脚本变量中；名称不唯一时，只输出匹配项的名称和 ID。需要区分同一应用的多个窗口时，按窗口标题选择。`computer.windows()` 用于查看当前打开的窗口，或重新定位已知窗口。

宿主显式配置 `ctx.plugin(computerUse, {mode:'desktop'})` 后，JS 只提供全桌面客户端 `desktop`。用 `var screen = async () => { const [s] = await desktop.get_screenshot(); await nodeRepl.emitImage(s.data_url) }; await screen()` 查看当前画面。坐标取自最新截图，键盘输入发往当前焦点。显示器布局变化后重新截图；应用仍在更新时，先观察结果再继续。完成后调用 `await desktop.close()`。

Windows 整桌面的操作与原版 Sky 使用相同的方法和参数：

| 操作 | 调用 |
|---|---|
| 观察 | `const [shot] = await desktop.get_screenshot(); await nodeRepl.emitImage(shot.data_url)`；亦可读取 `shot.bytes`、`shot.filepath`。 |
| 打开系统界面、按键 | `await desktop.press_key({key:"Win+r"})`、`await desktop.press_key({key:"Enter"})`。 |
| 输入当前焦点 | `await desktop.type_text({text})` 逐字输入；`await desktop.paste({text})` 替换剪贴板并粘贴。 |
| 点击、移动、滚动 | `desktop.click({x,y,click_count,mouse_button})`、`desktop.move({x,y})`、`desktop.scroll({x,y,delta_x,delta_y})`，滚轮一格为 120，正 X 向右、正 Y 向下。 |
| 连续或分步拖动 | `await desktop.drag({path:[{x,y}, ...]})`；也可用 `desktop.drag_handle()`，依次 `start(point)`、`move_to(point)`、`end()`。 |
| 结束 | `await desktop.close()` 关闭该客户端，清理临时截图和输入；回合结束自动清理。 |

建议先截图确认界面。新客户端可直接向当前焦点发送按键、文本或粘贴；按坐标操作时需要截图。截图按虚拟桌面拼接各显示器，默认使用实际像素；坐标以返回图像的左上角为原点。窗口模式的焦点控件约束仅适用于窗口方法。管理员启用了应用或 URL 拒绝规则时，使用窗口接口而不开放整屏。

| 配置 | 默认 | 含义 |
|---|---|---|
| `mode` | `window` | `window` 与 `desktop` 互斥。若策略禁止全桌面，使用它会报错；管理员可改用窗口模式。 |
| `cursorStyle` | `hidden` | 两种模式共用。截图可隐藏光标、显示系统光标（`system`）或用箭尖标出静止指针的位置（`highlight`）。 |
| `binaryPath` | 自动查找 | 可指定当前构建的 `target/debug/lunacua-helper.exe` 的绝对路径。 |
| `enableWrites` | `true` | 关闭时保留当前模式的观察能力，拒绝启动应用、切窗及键盘、指针输入。 |
| `requestTimeoutMs` | 按方法 | 单个 helper RPC 的超时，单位毫秒。桌面截图、逐字输入、粘贴及启动应用默认 15 秒，其余 `desktop_*` 请求 10 秒，其他请求 60 秒。 |

ChatLuna 的 `tool:computer_run` 是唯一的用户授权入口。工具获准后，打开应用、读取窗口、输入、按键和点击均不再询问。每次工具调用是否需要确认，由 ChatLuna 的用户等级、权限规则与审批模式决定。

Windows helper 启动时读取 `%LOCALAPPDATA%/luna-cua/policy.json`。显式拒绝的应用、浏览器 URL 规则和插件的只读配置仍然生效；JS 无权修改策略。派发事件经 Cordis 的 `lunacua/dispatch` 发出。

## 只使用协议层

```ts
import { ComputerUseService, createTools } from '@lunacua/core'

const service = new ComputerUseService({
  onDispatch: (event) => console.log(event.kind, event.point),
})

// 工具的原始形状：JSON Schema 参数 + handler，与 ChatLuna 无关
for (const tool of createTools(service)) {
  console.log(tool.name, tool.parameters)
}

await service.release() // 回合结束：释放鼠标键、覆盖层、系统光标
await service.dispose() // 卸载：结束 helper 进程
```

## 构建

```bash
npm run build     # tsc -p tsconfig.build.json → lib/
npm run typecheck # tsc --noEmit
```

产物 `lib/` 是其他包依赖本包的入口。开发时若要让 ChatLuna 工作区引用它，
把本包链接进 `node_modules/@lunacua/core` 即可。
