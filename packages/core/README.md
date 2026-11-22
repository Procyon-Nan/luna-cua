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

`apply` 声明了 `inject: ['tools']`，Cordis 会等 ChatLuna 的工具服务就绪后再
注册 10 个工具。经 `ctx.plugin` 注册是必须的：直接调用 `apply` 会让 `inject`
失效，服务未就绪时立刻抛错。

配置（`computerUse.Config`）：

| 字段 | 默认 | 含义 |
|---|---|---|
| `binaryPath` | 按内置规则查找 | helper 可执行文件路径 |
| `enableWrites` | `true` | 关掉时只注册 `computer_windows` / `computer_observe` / `computer_policy` |
| `requestTimeoutMs` | 60 秒 | 单个协议请求的超时 |

派发事件通过 Cordis 事件 `lunacua/dispatch` 发出，桌宠据此渲染光标动作。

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
