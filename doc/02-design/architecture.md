# luna-cua 架构

本文保留初期的架构取舍。当前发布接口与实际支持的平台见[仓库 README](../../README.md)。

## 定位

luna-cua 是一套契约、一个可插拔展示总线的桌面执行器。首版只实现 Windows。

不复刻 Sky 的四种 client，只保留一条主链：

```
窗口级观察 → 单动作 → 回执 → 可选后置验证
```

并把「动作已派发」这一事实在**派发点**同时送进协议流与展示流。

## 分层

```
┌─ L4 策略层（不在本仓库）─────────────────────────────────┐
│  ChatLuna / LivingFairy / 模型：决定做什么、解读树、选目标  │
└─────────────────────────────────────────────────────────┘
              ↑ 只消费 Observation / Receipt / Error，不接触 OS
┌─ L3 协议层  @lunacua/core（TypeScript，纯 JS）───────────┐
│  transport 管理 / session / 世代 / element 注册表          │
│  receipt 装配 / 派发事件 / 审批路由                        │
│  工具定义（JSON Schema + handler）                        │
│  chatluna/ 子路径：工具定义 → defineTool + schemastery    │
└─────────────────────────────────────────────────────────┘
              ↑ u32 LE 长度前缀 + JSON-RPC 2.0，双向事件通知
┌─ L2 执行层  Rust helper（独立进程）─────────────────────┐
│  动作阶梯（UIA → PostMessage → SendInput → clipboard）     │
│  settle / 通道选择 / 拒绝判定 / 窗口归属 / DPI 归一         │
│  在 dispatch 那一刻产生唯一一份「落点 + route」             │
└─────────────────────────────────────────────────────────┘
              ↑ cfg(target_os) 后端的原生调用
┌─ L1 原生能力层  Rust crates─────────────────────────────┐
│  win32: UIA / WGC / SendInput / PostMessage / DwmApi      │
└─────────────────────────────────────────────────────────┘
```

## 为什么这样切

| 切法 | 依据 | 不这样切会怎样 |
|---|---|---|
| 协议层独立成纯 TS 包 | 协议是唯一需要跨 Windows/macOS/未来第三个后端稳定的东西。Sky 把它和平台焊在一起，于是长出 4 套 client 类 | 协议与平台同层 → 两平台 API 必然分叉，「同类任务跨平台」硬约束失效 |
| 执行层在 helper 进程内，不在 TS 内 | Windows 的通道阶梯需要保存跨调用物理状态（按住的键、drag_id、当前 operation、前台窗口）；macOS 的 TCC 必须由签名二进制持有 | 放 TS → UIA 长遍历阻塞宿主事件循环（ZCode 记录 8s 遍历上限；`ax_native.node` 就是为此独立出去的） |
| 原生层单独成 crate，只暴露窄接口 | 同一份 dispatch 要能编成 `.node`（嵌入式）与 helper 二进制（stdio）两种产物 | 直接写 napi 绑定 → 嵌入式与 daemon 写成两份逻辑 |
| 展示总线在 L3，但事件产生点在 L2 | ZCode 的教训：漏了 native fire 层，屏幕上冒出第二个默认蓝光标 | 事件由 L3 生成 → 任何重试/新 API 都会绕过它，桌宠静默不表演 |

### 关键结构保证

`dispatched` 展示事件由 **L2 在真正调用 OS 输入 API 的那一刻**写入同一条 stdio 连接（作为事件通知帧），L3 只做转发。

展示层读取输入派发点记录的坐标。

## 进程模型

```
LivingFairy (Node)
   │
   ├─ @lunacua/core (TS) ── stdio ──> lunacua-helper.exe (Rust) ──> lunacua-overlay.exe
   │                                      │
   │                                      ├─ UIA 线程
   │                                      ├─ 截图线程（D3D11/MTA）
   │                                      └─ 输入调度
   │
   └─ onDispatch / lunacua/dispatch ←── event 通知帧 ───┘
```

**选择独立进程的依据**：

| 理由 | 说明 |
|---|---|
| 故障隔离 | 原生执行器与 ChatLuna 分进程运行；执行器退出后，宿主处理子进程断连 |
| 中断语义 | 物理 Escape 需要 helper 独立存活并退出码 130 |
| 权限归属 | Windows UIPI 的完整性级别是进程属性 |
| 升级不影响宿主 | helper 更新不需要重启 ChatLuna |

代价：多一层 IPC（实测 stdio NDJSON 延迟可接受，Sky 与 cua-driver 都这么做）。

## 帧格式选择

**采纳 u32 LE 长度前缀 + JSON-RPC 2.0**，不采纳 NDJSON。

理由：

| | NDJSON | u32 LE 帧 |
|---|---|---|
| 截图传输 | 整条消息压成一行，字符串拷贝与 `JSON.parse` 成本随图像线性增长 | 先读定长前缀，再按长度取字节 |
| 原始二进制 | 需要文本编码 | 帧长可描述任意字节载荷；本协议载荷使用 JSON |
| 解析开销 | 需要 `indexOf("\n")` 扫描并反复切片 | 定长前缀，一次定位 |
| 平台一致 | Sky 在 Windows 用，macOS 不用 | Sky 在 macOS 用 |

Sky 的 macOS native-pipe 使用 u32 LE。luna-cua 也使用 u32 LE 表示 JSON 帧长。

Swift helper 的字符串包含 `stdin line exceeded 1 MiB`、`stdout queue exceeded 16 MiB`、`request queue exceeded 64 requests`，对应其全桌面传输。window2 使用另一 helper；本次检查未确认该路径的限额。

## 元素寻址

**采纳 full-desktop 的 `element_id` 模型，不采纳 window2 的 `element_index`。**

| | `element_index` | `element_id` |
|---|---|---|
| 命名空间 | 隐式「最近一次 state」 | 显式，绑定 `window_id` + client 实例 |
| 是否校验 | 校验元素身份（runtime ID / 进程 / 父节点） | 未知即抛错 |
| 跨 state 复用 | 控件被复用后，相同身份可以对应另一行内容 | 过期观察返回错误 |

**更正**：本文此前写「Sky 的 `element_index` 不校验，树一变就静默点错」。取证后确认 helper 内部有完整的三重校验（见 [../01-reference/codex-cua-helper-rust.md](../01-reference/codex-cua-helper-rust.md) 元素校验一节），失效时会硬失败并给出明确文案。

三项校验检查元素身份。列表滚动可让同一按钮对应不同数据行，运行时 ID 和父节点却保持不变；此时需要刷新观察以确认内容。

`observationId` 补的就是这一环：把「基于哪次观察」变成服务端可校验的参数。

实现取自 `targets/linux/element_ids.js` 的注册表模式，并补上 Sky 缺的两条：**注册表绑定 helper 进程世代**，进程重启时整体作废；**元素 id 绑定 observation 世代**，观察失效即拒绝。

## 观察与动作的契约

综合三家做法：

```
Observation {
  observationId: string      // 每次观察新生成
  windowId: string
  tree: string               // 格式化文本树
  elements: Record<ElementId, ElementMeta>
  screenshot?: Screenshot
  epoch: number              // helper 世代
}

Action {
  observationId: string      // 必须携带
  elementId?: ElementId
  ...
}

Receipt {
  dispatched: "not_sent" | "possibly_sent" | "sent"   // ZCode 三态
  route: "uia_pattern" | "send_input" | "clipboard"
  verification?: Verification
}
```

**三处关键设计**：

1. **动作必须携带 `observationId`**。服务端校验它属于当前窗口的最新观察，否则硬失败。这把 Sky 只写在注释里的约束变成运行时约束。
2. **回执三态来自 ZCode**。`possibly_sent` 时调用方**不能重试**，必须先重新观察。
3. **`route` 记录实际走的是哪条通道**。这既是调试信息，也是展示总线的输入——桌宠可以据此决定「这次操作要不要显示激活动画」。

## 验证机制

Sky 的做法是「动作后重新读取状态」，靠调用方自觉。cua-driver 有 `verifyState` 谓词但语言过窄。

luna-cua 采纳**中间路线**：

```ts
waitForStable(timeoutMs, stableSamples)   // 等窗口稳定，不做语义判断
captureState()                            // 重新观察
```

不内置谓词语言，因为：

- 谓词语言会不断膨胀（cua-driver 的元素谓词只有 5 个字段、窗口只有 2 个，`MultiMatch` 直接不支持）
- 语义判断应该由模型做，执行器只保证「读到的是稳定后的状态」

`waitForStable` 用 Sky 已经验证过的时间窗：动作后等约 1 秒，若检测到加载指示器再等最多 5 秒。

## 审批与访问策略

**采纳 Sky 的应用级粒度与全部判定语义，把配置来源换成本地。**

```
ApprovalRequest { app, displayName, riskLevel, allowPersistentApproval, kinds }
```

- 授权粒度是应用标识（AUMID、`.exe` 全路径或可执行名）。
- 持久化批准写入 helper 内的票据表，不做远程下发
- `riskLevel` 保留 `low`/`high` 两档（Sky 也只有两档）；`kinds` 给出分类（终端 / 密码管理器 / 安全软件 / 浏览器）

策略键与 Sky 一致：`enabled`、`defaultAppAccess`、`aumids.allow` / `aumids.deny`、
`allowBrowserAndComputerUse`、`allowPersistentApproval`、`browserUrlPolicy`。

**换掉的**：`auth token`（用审批票据代替）、`config/read` 与
`configRequirements/read`（用本地 `policy.json` 与 `policy.set` 代替）、
`notify` 钩子（用 `turn.start` / `turn.end` 与空闲超时代替）。

**保留的**：`featureRequirements` 这类「哪些应用可以操作」的判定本身由
`win/policy.rs` 承担；`defaultAppAccess` 与浏览器 URL 规则也都在。

判定在**派发之前**：被拒绝的动作没有发生，所以改了策略或审批后重发同一个请求
是安全的。

## 展示总线

`ComputerUseService` 的 `onDispatch` 是这条总线的实际入口；Cordis 宿主拿到的是
`lunacua/dispatch` 事件。事件类型：

```ts
interface DispatchEvent {
  observationId: string
  kind: 'click' | 'type' | 'key' | 'scroll' | 'drag' | 'setValue' | 'secondaryAction'
  route: 'uia_pattern' | 'send_input' | 'clipboard'
  windowId: string
  point: { x: number; y: number } | null   // 屏幕坐标，物理像素；键盘动作为 null
}
```

`Session.onState(phase)` 另给出一路状态：`observing` / `acting` / `idle` / `interrupted`。

`onDispatch` 在 L2 调用系统输入 API 时触发，L3 负责转发。
协议里对应 `event.dispatch` 通知帧，见
[../03-protocol/lunacua-protocol.md](../03-protocol/lunacua-protocol.md)。

这样 LivingFairy 可以把「光标」换成任何表现形式——Live2D 角色、粒子、什么都不做——而不需要改执行层。仓库自带的实现是 `lunacua-overlay.exe`：独立进程、DirectComposition 自绘光标与状态条。

## 与前序方案的差异

本方案放弃了 workflow 设计提案中的两处：

| 提案 | 本方案 | 理由 |
|---|---|---|
| `windowId: string` 带平台前缀（`win32:0x...`） | 保留 | 跨平台日志排查方便，成本低 |
| `ElementId` 十进制字符串 | **改为带 observation 绑定的 id** | 纯十进制仍会跨 state 漂移，需显式绑定 |

## 待定

已裁决的两条记在这里，避免再次讨论：

| 问题 | 结论 |
|---|---|
| 展示层是独立进程还是与 helper 同进程 | 独立（`lunacua-overlay.exe`）。D3D/D2D/DComp 需要常驻消息循环，放进 helper 会阻塞请求处理；覆盖层崩溃也不该影响输入能力 |
| 是否保留全桌面会话这套 API | 保留，即 `computer_desktop`。它覆盖「目标不在已知窗口里」与「树描述不出屏幕内容」两种情况，这两个场景窗口级工具无法替代 |

仍然待定：

1. macOS 后端形态（本版不做，但接口要留对）