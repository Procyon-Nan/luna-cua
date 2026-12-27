# @lunacua/core

Node.js 桌面操作 SDK，包含两个入口：

| 导入路径 | 用途 |
| --- | --- |
| `@lunacua/core` | 直接使用原生执行器的类型化会话、窗口观察和输入 API |
| `@lunacua/core/runtime` | 在持久的 QuickJS 环境中执行受限脚本，返回文本和图像 |

Windows x64 的 helper 和覆盖层由同版本的 `@lunacua/win32-x64` 随 npm 可选依赖安装。保持可选依赖启用即可；开发机指定其他构建时设置 `LUNA_HELPER_BIN` 或运行时的 `binaryPath`。核心包不从仓库 `target` 目录自动选取可执行文件。macOS 尚无平台包。

窗口 SDK 使用协议 2。调用 `session.start()` 后从 `await session.windows()` 的实际结果选出窗口；用 `await window.observe({tree: true, screenshot: true})` 返回的 view 读取 `view.observation`。元素点击传 `view.click({element: id})`，其中 id 是这次观察返回的控件 ID；图像点击传 `view.click({x, y})`，单位是输出截图像素。切换窗口须显式激活；每次投递后重新观察。收到 `possibly_sent` 时先读回业务状态，禁止自动重发。

在仓库根运行 `node scripts/probe-window-click.mjs --check` 可离线检查测试夹具。专用 Windows 测试桌面上的交互步骤见该脚本的 `--help`。

| 窗口动作 | 参数与目标 |
|---|---|
| `view.type('LF-204')` | 用 `tree:true` 观察，核对 `observation.keyboard.element` 和 `canType` 后写入 1–256 个非控制字符。每个字符投递前检查原文和选区。 |
| `view.press('End')` | 向本次树观察确认的键盘目标发送导航或编辑键，例如 `Tab`、`End`、`Ctrl+A`；系统快捷键在投递前拒绝。 |
| `view.scroll({x, y, deltaX:0, deltaY:1})` | 在截图落点滚动一格；正 X 向右，正 Y 向下，两个轴均为整数。 |
| `view.drag([{x:10,y:10}, {x:22,y:12}])` | 用左键沿本次截图中的路径拖动；路径包含 2 到 256 个点。 |

在专用 Windows 测试桌面运行 `node scripts/probe-window-click.mjs --actions`，可用夹具的文本值、按键、滚轮和拖动事件独立核对写入结果。

## 脚本运行时

宿主通过 `DesktopCell.open(options, taskId, signal)` 建立任务。同一个 cell 中，多次调用 `run(code, signal)` 可以复用脚本变量和窗口引用。宿主应串行执行调用，并在任务结束、取消或失败时关闭 cell。

需要跨回合复用变量和函数时，从 `@lunacua/core/runtime` 导入 `DesktopEnvironment`，为每个 Agent 创建独立的 `const environment = new DesktopEnvironment('desktop')` 或使用 `'window'`。每回合将同一个 `environment` 传给 `DesktopCell.open({ environment, ...options }, taskId, signal)`，结束时执行 `await cell.close()`。等待关闭完成后再打开下一个 cell。省略 `environment` 时，关闭 cell 会同时销毁 QuickJS。

`environment.ready` 表示已有可用的脚本环境。每个回合都要重新获取桌面控制权并检查权限。旧应用、窗口、观察和拖动句柄失效。使用共享环境的桌面脚本每回合先调用 `await desktop.observe()` 才能发送输入。宿主负责空闲回收，重置、切换模式或结束 Agent 时调用 `environment.dispose()` 并丢弃该对象。

从 `@lunacua/core/runtime` 导入 `DesktopHelper`，在宿主实例中创建一个 `const helper = new DesktopHelper({ idleTimeoutMs: 30 * 60_000 })`。每次调用 `DesktopCell.open({ helper, environment, ...options }, taskId, signal)` 时传入同一个 helper 和当前 Agent 的 environment。将 `binaryPath`、`requestTimeoutMs` 等进程配置传给 `DesktopHelper`。同一时刻只有一个 cell 可以使用该执行器。

正常执行 `await cell.close()` 时释放桌面，进程从释放完成开始计算空闲时间。后续回合重新读取管理员策略，再应用本次授权。旧执行器未声明 `isolatedTurns` 时按回合启动和退出。调用中断或清理失败时丢弃进程，宿主也可通过 `await cell.close({ discardHelper: true })` 明确要求退出。宿主卸载时调用 `await helper.dispose()`。

在同一个 cell 内，`desktop.observe()` 补足最近一次操作后的 500 毫秒刷新间隔，窗口观察和 Guide 保留 100 毫秒间隔。跨 `run()` 调用时只等待剩余时间。尚无输入时可直接观察，连续输入和拖动各点之间也不额外等待。操作结果为 `possibly_sent` 时同样留出刷新时间，`not_sent` 不重置计时。应用仍在加载时，根据返回的画面或控件树决定是否再次观察。

以下是由用户主动运行的一次性截图脚本：用户授权读取整个桌面，宿主通过 `acceptDefaultApproval` 传递此次授权，并用 `enableWrites: false` 禁用输入。脚本将截图写入当前目录的 `desktop.jpg`。

```js
import { randomUUID } from 'node:crypto'
import { writeFile } from 'node:fs/promises'
import { DesktopCell } from '@lunacua/core/runtime'

const signal = AbortSignal.timeout(30_000)
const cell = await DesktopCell.open({ mode: 'desktop', enableWrites: false, acceptDefaultApproval: true }, randomUUID(), signal)
try {
  const result = await cell.run('await desktop.observe({ display: "all" })', signal)
  for (const block of result.content) {
    if (block.type === 'image') await writeFile('desktop.jpg', Buffer.from(block.data, 'base64'))
    else console.log(block.text)
  }
} finally {
  await cell.close()
}
```

`run` 返回 `CellResult`。其中 `content` 包含文本块 `{ type: 'text', text }` 和图像块 `{ type: 'image', mediaType, data }`，`data` 是不带前缀的 base64 数据。宿主可将图像发送到界面或编码为模型 API 所需的消息格式。

### 窗口模式

默认的 `window` 模式通过 `computer.apps()` 获取应用目录，再选择窗口。以下代码在 cell 内执行，以 Windows 画图为例：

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

观察选项包括 `tree`、`screenshot`、`documentText`。截图以原始像素返回，默认开启；只取树时传 `{tree:true,screenshot:false}`。窗口截图自动随 `observe()` 所在的脚本结果返回。`show(view)` 可另外输出窗口、树和正文等文本信息，不会重复附图。另一个会话已持有桌面租约时，新会话收到 `desktop_busy`。

窗口横跨显示器时，`observe()` 会把各屏上可见的区域合成一张图。点击和标注直接使用这张图的坐标。窗口有部分位于屏幕外或显示器之间的空隙时，截图返回 `window_bounds_changed`，将窗口移回可见区域后重新观察。

窗口仍在打开时，刷新目录并按原 ID 取窗口，无需再次启动。目录保存在脚本变量中；名称不唯一时，只输出匹配项的名称和 ID。需要区分同一应用的多个窗口时，按窗口标题选择。`computer.windows()` 用于查看当前打开的窗口，或重新定位已知窗口。

### 桌面模式

宿主在 `DesktopCell.open` 中指定 `mode: 'desktop'` 后，脚本通过 `await desktop.observe()` 观察桌面。运行时将尺寸和图片直接加入当次工具结果，脚本收到 `{ width, height }`。宿主需要自行处理原始图片时，可调用 SDK 的 `session.captureDesktop()`。

首次观察默认选择指针所在屏幕。多屏时，主图后还会附一张带编号的其他屏幕概览，返回值增加 `display` 和 `displayCount`。概览只用于认屏，操作坐标取自主图。普通观察沿用当前屏幕，每个新回合重新选择。

| 观察范围 | 调用 |
|---|---|
| 指定屏幕 | `await desktop.observe({ display: 2 })`，编号按物理位置从左到右、同列从上到下 |
| 所有屏幕 | `await desktop.observe({ display: 'all' })` |
| 刷新其他屏幕概览 | `await desktop.observe({ overview: true })` |

普通观察补足输入结束后的 500 毫秒刷新间隔。局部状态更新可用 `await desktop.observe({ delay: 1500 })` 延迟取图。等待启动页切换等大范围变化可用 `await desktop.observe({ waitForChange: 15000 })`，画面明显变化时提前回图，超时返回最新画面。

执行器以同一回合上一次交付的主图为基准，每屏约每 250 毫秒抽样一次。首次观察、切屏和同一脚本已观察时跳过变化检测。小动画和局部文字变化通常不会触发提前返回，是否加载完成由模型查看结果后判断。

`delay` 与 `waitForChange` 只能选一个，均接受 0 到 120000 的整数毫秒值，可与 `display`、`overview` 同用。延迟从调用时开始，与剩余刷新间隔取较大值。等待变化时，刷新间隔计入等待时间。单段脚本的 30 秒执行预算最多增加 120 秒显式等待时间。SDK 的 `session.captureDesktop()` 支持 `waitForChange`，这段等待额外计入 RPC 超时预算。`delay` 由脚本运行时处理。

切换屏幕会释放拖动、作废旧截图，保留鼠标位置和键盘焦点。显示器布局变化后重新观察。SDK 的 `session.captureDesktop()` 接受相同选项，缩略图数据位于 `overview`，没有截图 ID。

将确定的连续操作放在 `desktop.observe()` 前。脚本内观察后再点击、双击或开始拖动时，运行时保留已截的图并停止后续操作。已经开始的拖动可继续移动和释放。宿主交付桌面截图后应跳过同一模型回复的后续操作，让模型看过新图再决定下一步。

点击、双击和开始拖动前，原生执行器会对比落点附近的画面。目标明显变化、输入前的前台窗口或键盘焦点发生变化时，运行时停止当前脚本，返回 `CellResult.interrupted`、`not_sent` 回执和新图。输入结果未知时同样停止并回图，回执为 `possibly_sent`。先核对已经发生的效果，再在同一回合的下一次模型回复中继续。运行时不会重放输入。

脚本出错丢失截图、回图失败或用户移动鼠标后，先单独观察。指针停稳后即可获取新图。若观察后紧跟输入，运行时只交付截图并跳过该输入。用户实际按键或点击仍会停止本回合控制。

`CellResult.sentClickOrKey` 表示脚本已派发点击或按键。操作是否完成需要从应用界面确认。填写或选择后先观察并核对目标与内容，再另行提交。用户限定一次的提交已派发或派发结果未知时，只读核对结果。

| 操作 | 调用 |
|---|---|
| 点击并观察 | `await desktop.click({x,y}); await desktop.observe()`。可选 `button` 指定鼠标键，`clickCount` 取 1、2 或 3。双击可用 `await desktop.doubleClick({x,y})`。 |
| 按键与输入 | `await desktop.press('Ctrl+A')` 发送快捷键，`await desktop.type(text)` 逐字输入，`await desktop.paste(text)` 通过剪贴板粘贴。 |
| 移动与滚动 | `await desktop.move({x,y})`、`await desktop.scroll({x,y,deltaX,deltaY})`。滚轮一格为 120，正 X 向右、正 Y 向下。 |
| 连续或分步拖动 | `await desktop.drag([from, to])` 接受至少两个坐标点。分步拖动时用 `const h = desktop.dragHandle()`，依次执行 `await h.start(from)`、`await h.moveTo(to)`、`await h.end()`。 |
| 结束 | `await desktop.close()` 关闭客户端并释放输入。宿主关闭 cell 时也会清理。 |

建议先截图确认界面。独立脚本可以直接向当前焦点发送按键、文本或粘贴，按坐标操作前需要截图。共享脚本环境每回合首次输入前都需要截图。截图默认使用实际像素，坐标以返回图像的左上角为原点。桌面输入会检查目标进程权限和冲突修饰键。逐字输入与粘贴会核对 Windows 焦点，独立移动和拖动会核对指针落点。桌面模式要求应用和 URL 访问均获准；即便只截图，显式拒绝规则也会阻止创建整桌面 cell。

| 配置 | 默认 | 含义 |
|---|---|---|
| `mode` | `window` | `window` 与 `desktop` 互斥。若策略禁止全桌面，使用它会报错；管理员可改用窗口模式。 |
| `cursorStyle` | `hidden` | 两种模式共用。截图可隐藏光标、显示系统光标（`system`）或用箭尖标出静止指针的位置（`highlight`）。 |
| `binaryPath` | 自动查找 | 可指定当前构建的 `target/debug/lunacua-helper.exe` 的绝对路径。 |
| `enableWrites` | `true` | 关闭时保留当前模式的观察能力，拒绝启动应用、切窗及键盘、指针输入。 |
| `requestTimeoutMs` | 按方法 | 单个 helper RPC 的超时，单位毫秒。桌面截图、逐字输入、粘贴及启动应用默认 15 秒，其余 `desktop_*` 请求 10 秒，其他请求 60 秒。 |

`acceptDefaultApproval` 默认为 `false`。默认策略为逐应用审批时，宿主可用窗口模式保留审批边界；使用整桌面模式前须取得覆盖整个桌面的授权。

Windows helper 启动时读取 `%LOCALAPPDATA%/luna-cua/policy.json`。默认保留应用审批策略。宿主已经取得用户授权后，可在创建 cell 时设置 `acceptDefaultApproval: true`，使当前会话接受默认的应用审批要求。显式拒绝的应用、URL 规则和只读配置仍然生效。`onDispatch` 可接收原生输入派发事件。

### 桌面标注与用户引导

QuickJS 中可以用 `desktop` 或已有截图的前台窗口 `view` 绘制标注。每次绘制替换上一组标注，可用 `clearAnnotations()` 清除。标注按截图像素定位，回合结束自动清理。

```js
await desktop.highlight({ x: 180, y: 110, width: 120, height: 36, label: '保存' })
await desktop.arrow({ from: { x: 80, y: 90 }, to: { x: 180, y: 110 } })
await desktop.annotate([
  { type: 'circle', x: 200, y: 110, radius: 16, step: 1, label: '打开菜单' },
  { type: 'rect', x: 180, y: 160, width: 110, height: 36, step: 2, label: '选择导出' },
  { type: 'label', x: 270, y: 240, label: '导出设置' },
])
await desktop.clearAnnotations()
```

分步引导由宿主直接调用，独立于 QuickJS 执行时限。第一次调用 `await cell.guide({}, signal)` 获取截图，桌面模式也可以单独传 `display` 或 `overview`。窗口模式仅观察当前前台窗口。进入引导会释放已按下的键鼠，本回合禁止 `cell.run()` 和原生输入。

```js
// 根据上一步的截图选取目标，每次只指导一步。
const result = await cell.guide({
  target: { x: 180, y: 110, width: 120, height: 36 },
  step: 1,
  text: '点击保存',
  waitFor: 'click',
}, signal)
```

`target` 可以只给圆心 `x, y`，或加上 `width, height` 表示矩形。附加标注通过 `annotations` 传入。省略 `target` 时使用首个标注作为目标。`waitFor` 可取 `click`（默认，目标内左击）、`drag`（从目标拖动）、`scroll`（滚轮）、`input`（键盘活动后停顿 700 毫秒）、`confirm`（按 F8）。执行器只记录输入活动，不读取用户键入的内容。

标注确认绘制后开始计时。交互结束后清除标注，等待界面刷新并返回新截图。宿主应让模型查看画面再决定下一步。`timeoutMs` 默认为 120000，可缩短等待时间。超时只返回提示，按 Escape 立即中断执行器。引导步骤的 RPC 超时为 140 秒，包含原生绘制与清理时间。

## 只使用协议层

```ts
import { ComputerUseService, createTools } from '@lunacua/core'

const service = new ComputerUseService({
  onDispatch: (event) => console.log(event.kind, event.point),
})

// 独立 SDK 提供各工具的 JSON Schema 和处理函数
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

发布产物位于 `lib/`。
