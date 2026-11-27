# cua-driver 参考

`@trycua/cua-driver@0.51.3` 是采用 MIT 许可的桌面执行器。本文比较其进程模型、输入契约、光标和状态验证。

## 平台支持

```
optionalDependencies:
  @trycua/cua-driver-darwin-arm64      0.51.3
  @trycua/cua-driver-darwin-x64        0.51.3
  @trycua/cua-driver-win32-arm64-msvc  0.51.3
  @trycua/cua-driver-win32-x64-msvc    0.51.3
  @trycua/cua-driver-linux-arm64-gnu   0.51.3
  @trycua/cua-driver-linux-x64-gnu     0.51.3
```

`license: MIT`，无 `engines`、无 `os`/`cpu` 限制。

macOS 原生包要求 macOS 13+。

## 架构

Rust 核心 + **UniFFI** 绑定。按 triple 发预编译包，Windows 包静态链接 MSVC CRT。

```
dist/
  index.d.ts                      入口（重新导出 native）
  native/cua_driver_contract.d.ts 3134 行：所有 record 类型
  native/cua_driver_sdk.d.ts      4766 行：所有方法
  daemon.d.ts / embedded.d.ts / electron.d.ts
```

### 执行模式

| 模式 | 说明 |
|---|---|
| `embedded` | 同进程，无 daemon。macOS 上会强制 |
| `daemon` | 连已安装 daemon 或指定 socket |

`create({ embedded: true })` 在 macOS 上强制进程内，否则优先用 `CuaDriver.app` daemon——**理由是 agent cursor 覆盖层与 app 的权限需要那个进程**。

该授权归属适用于文档所述的宿主运行方式。

## 方法清单

```ts
interface CuaDriverLike {
  // 观察
  listApps(input): Promise<ListAppsOutput>
  listWindows(input): Promise<ListWindowsOutput>
  getWindowState(input): Promise<WindowStateOutput>
  getDesktopState(input): Promise<ToolResult>
  verifyState(input): Promise<ToolResult>
  getScreenSize(input): Promise<ToolResult>
  getCursorPosition(input): Promise<ToolResult>

  // 输入
  click(input): Promise<ActionResult>
  typeText(input): Promise<ToolResult>
  pressKey(input): Promise<ToolResult>
  hotkey(input): Promise<ToolResult>
  scroll(input): Promise<ToolResult>
  drag(input): Promise<ToolResult>
  moveCursor(input): Promise<ToolResult>
  clipboardRead(input): Promise<ToolResult>
  clipboardWrite(input): Promise<ToolResult>
  invokeMenu(input): Promise<ToolResult>

  // 会话
  startSession(input): Promise<StartSessionOutput>
  endSession(input): Promise<EndSessionOutput>
  getSession(input): Promise<SessionOutput>
  listSessions(input): Promise<ListSessionsOutput>

  // Agent cursor（桌宠钩子）
  setAgentCursorEnabled(input): Promise<ToolResult>
  setAgentCursorTheme(input): Promise<ToolResult>
  setAgentCursorMotion(input): Promise<ToolResult>
  getAgentCursorState(input): Promise<ToolResult>

  // 视觉
  parseVisualRegions(input): Promise<ToolResult>
  setWindowFrame(input): Promise<ToolResult>

  // 协议适配
  callTool(name, argsJson): Promise<ToolResult>
  listToolsJson(): Promise<string>
  metadata(): Promise<DriverMetadata>

  executionMode(): DriverExecutionMode
  isAvailable(): boolean
  shutdown(): Promise<void>
  socketPath(): string
}
```

## 两个值得借鉴的设计

### 1. Agent cursor

这是**桌宠可视化的现成接口设计**：

```ts
SetAgentCursorThemeInput {
  session: string
  themeId: string                    // 如 "cua.default"
  reducedMotion: CursorReducedMotion // Auto / ...
}

SetAgentCursorMotionInput { ... }    // CursorMotionStyle / CursorMotionTiming
GetAgentCursorStateInput { session }
```

每个 **session 独立主题**，与 ZCode 的「多会话彩色光标」是同一个问题的两种解法。

接口允许调用方设置光标样式。

对展示层有用的接口是光标外观与动画参数。

### 2. `verifyState` 谓词

```ts
VerifyStateInput {
  pid: bigint
  windowId: bigint
  expect: Array<StatePredicate>     // 1~8 个，逻辑 AND
  timeoutMs?: bigint                // 0 = 只采样一次
  stableSamples?: bigint            // 连续满足次数
  includeScreenshot?: boolean
}

VerifyStateOutput {
  status: VerificationStatus
  stable: boolean
  elapsedMs: bigint
  samples: bigint
  predicates: Array<PredicateOutcome>
}
```

`verifyState` 接受期望状态，由驱动采样并验证。

**但语言过窄**：元素谓词只有 5 个字段、窗口只有 2 个，`MultiMatch` 直接不支持。任何真实场景都会撞到表达力上限。

luna-cua 采用稳定性采样；具体界面含义由调用方根据观察结果判断。

## 接口差异

### 1. `bigint` 泄漏到 JS

`windowId`、`elapsedMs`、`samples`、`frame` 全是 `bigint`。

README 自己警告：

> do not convert them to `number`

`JSON.stringify` 无法直接序列化 `bigint`，ChatLuna 工具参数需要 JSON 表示。

luna-cua 以带平台前缀的字符串表示 `windowId`。

### 2. 87 个工具

`listToolsJson` 返回的工具体量远超一个模型能有效使用的范围。Sky 的 window2 只有 13 个方法，足够完成绝大多数任务。

luna-cua 的 ChatLuna 适配器通过一个 `computer_run` 工具提供操作。

### 3. macOS 的 TCC 归属问题

README 明确：

> On macOS, the application must spawn the daemon from the process that owns the Accessibility and Screen Recording grants. Launching through a gateway, terminal, `open`, or `NSWorkspace` changes the responsibility chain.

且 `cua_driver_sdk.d.ts:1554` 逐字写着：

> These probes execute in the importing SDK process so the operating system attributes the request to the host application

含义：**授权绑到导入 SDK 的进程**。对 LivingFairy 来说，就是绑到 ChatLuna 宿主。

后果：插件或宿主更新导致路径变化 → 用户要重新授权。这是硬伤。

签名、安装方式及 TCC 面板所列授权对象是 luna-cua macOS 后端的验收项目。

## `background` 投递的真实限制

`cua_driver_contract.d.ts:1113` 的注释（逐字）：

> background (default) never takes the user's keyboard or pointer and refuses with background_unavailable when the item can only be reached by opening a menu. foreground is the explicit escalation... Linux honors it; macOS and Windows accept it and keep their existing menu behavior.

**关键**：`background` 实际只在 Linux 成立。macOS 与 Windows 接受这个参数，但仍保持既有行为（即会抢焦点）。

luna-cua 的 [Windows 实测](../04-platform/windows-native.md)记录了 `SendInput` 向当前焦点派发的行为。

## `PrivateWorkerOptions`

> The child receives configuration and actions only over inherited stdio. It exposes no socket and cannot be reconnected after the host channel closes.

luna-cua 使用 stdio 连接宿主与 helper。

## 参考价值总结

| 可借鉴 | 不借鉴 |
|---|---|
| Agent cursor 作为 API | bigint 类型 |
| `verifyState` 的「声明期望」思路 | 谓词 DSL 的窄语言 |
| Session 模型（implicit + 空闲过期） | 87 个工具的体量 |
| `stableSamples` | macOS 的 TCC 归属方案 |
| `PrivateWorkerOptions` 的 stdio 形态 | `background` 能力的宣称 |
| 平台支持矩阵的声明方式 | — |

## 来源

`/tmp/cuadrv/package/`（0.51.3 tarball 解包）：`README.md`、`dist/index.d.ts`、`dist/native/cua_driver_contract.d.ts`、`dist/native/cua_driver_sdk.d.ts`、`dist/electron.d.ts`、`package.json`。