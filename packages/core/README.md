# @lunacua/core

luna-cua 的 TypeScript 侧：协议、会话、服务与 ChatLuna 工具。

协议层（`@lunacua/core`）不依赖 ChatLuna 或 Cordis。ChatLuna 的工具定义在
`@lunacua/core/chatluna` 子路径里，`@chatluna/tool` 与 `@chatluna/schema`
是 optional peer 依赖：只用协议层的宿主不会加载它们。

窗口 SDK 使用协议 2。调用 `session.start()` 后从 `await session.windows()` 的实际结果选出窗口；用 `await window.observe({tree: true, screenshot: true})` 返回的 view 读取 `view.observation`。元素点击传 `view.click({element: id})`，其中 id 是这次观察返回的控件 ID；图像点击传 `view.click({x, y})`，单位是输出截图像素。切换窗口须显式激活；每次投递后重新观察。收到 `possibly_sent` 时先读回业务状态，禁止自动重发。

在仓库根运行 `node scripts/probe-window-click.mjs --check` 可离线检查测试夹具。专用 Windows 测试桌面上的交互步骤见该脚本的 `--help`。

## 作为 ChatLuna 插件

```ts
import * as computerUse from '@lunacua/core/chatluna'

ctx.plugin(computerUse, { binaryPath: '.../lunacua-helper.exe' })
```

通过 `ctx.plugin` 加载后，工具服务注册一个 `computer_run({code})`。首次调用取得桌面所有权；同回合的后续调用复用该 QuickJS 环境。示例中的三行可分三次调用：

```js
var wins = await computer.windows(); show(wins)
// 根据实际列表选择目标后：
var target = wins[0]; await target.activate(); var view = await target.observe({tree:true}); show(view)
// 根据上一次返回的控件树选择实际 ID；点击后独立读回：
await view.click({element:"obs-3-12"}); show(await target.observe({tree:true}))
```

观察选项包括 `tree`、`screenshot`、`documentText`、`maxWidth`。截图默认开启；只取树时传 `{tree:true,screenshot:false}`。JS 可读元数据；图像字节只随 `show(view)` 的工具结果返回。回合结束、失败、取消或插件卸载时回收环境与 helper。另一个使用新版 helper 的进程争用桌面时立即收到 `desktop_busy`。

| 配置 | 默认 | 含义 |
|---|---|---|
| `binaryPath` | 自动查找 | 支持 `desktopLease` 的 helper。开发时可指定当前构建的 `target/debug/lunacua-helper.exe` 的绝对路径。 |
| `enableWrites` | `true` | 关闭时保留枚举和观察，拒绝激活与点击。 |
| `requestTimeoutMs` | 60000 | 单个 helper RPC 的超时，单位毫秒。 |

Windows helper 在启动时读取 `%LOCALAPPDATA%/luna-cua/policy.json`。例如，测试桌面可使用 `{"defaultAppAccess":"deny","aumids":{"allow":["notepad.exe"]}}` 限定写入目标。默认未列出的应用需要审批；JS 无权修改策略或自行批准。派发事件经 Cordis 的 `lunacua/dispatch` 发出。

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
