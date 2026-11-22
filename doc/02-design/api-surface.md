# ChatLuna 工具表面

luna-cua 对模型暴露的形态。消费者只有 ChatLuna，因此不定义 SDK，只定义工具。

## 形态选择

上一版把这里写成 20 多个 SDK 方法，是按「跨平台 CUA 库」设计的。目标定为「让 ChatLuna 的 bot 用上 computer use」后，这个形态不对：

| | SDK 形态 | ChatLuna 工具形态 |
|---|---|---|
| 暴露方式 | TS 方法调用 | `ctx.tools.define` 注册的工具 |
| 模型如何用 | 宿主代码调用 | 模型选工具 + 填参数 |
| 权限 | 自己造审批流 | ChatLuna 的 `Risk` + 规则引擎 |
| 截图回传 | 自己的 data URL | `ChatFileBlock` |
| 超时 | 自己管 | `traits.timeout` + `ctx.background` |
| 状态 | session / epoch / lease | 对话回合 |

ChatLuna 已有的能力在本项目内不重造。

## 分层与依赖方向

```
LivingFairy (Cordis 插件)        宿主集成层：开关、配置、桌宠展示
        │ import
        ▼
@lunacua/core/chatluna           适配层：defineTool + schemastery Schema
        │ import
        ▼
@lunacua/core                    协议层 + 工具原始定义（JSON Schema + handler）
        │ stdio JSON-RPC (u32 LE 帧)
        ▼
lunacua-helper.exe (Rust)        执行层：UIA / WGC / SendInput / WASAPI
```

依赖单向：LivingFairy 依赖 luna-cua，luna-cua 不知道 LivingFairy 或 ChatLuna
的存在。这是依赖倒置——能力层定义自己的 API，集成层去适配它。LivingFairy 是
外观（Facade）：对 ChatLuna 只暴露「一个插件注册了 10 个工具」，helper 进程、
协议、UIA 全部不可见；同时它是适配器（Adapter）：把 luna-cua 的工具原始形状
翻译成 ChatLuna 的 `defineTool` 契约。

适配层放在子路径 `@lunacua/core/chatluna`，`@chatluna/tool` 与
`@chatluna/schema` 是 optional peer 依赖。只用协议层的宿主 `import
'@lunacua/core'` 不会加载适配层。

为什么要这一层：ChatLuna 的工具契约是 `defineTool` + schemastery `Schema` +
`run`/`render`；luna-cua 的工具定义是 JSON Schema + `handler`。两者的形状不同，
而业务判断（必填字段、动作语义、回执三态）已经在 `tools.ts` 里，适配层只做
形状翻译。

## 十个工具

选型依据：Sky window2 有 13 个方法，按语义去重后是「发现 / 观察 / 动作 / 等待 / 结束」五类；再加上与窗口无关的入口——整桌面会话、系统音频、系统光标、覆盖层、访问策略。ChatLuna 现有 `plugins/tool/*` 全部工具合计 14 个，CUA 再加 13 个会让模型的选择负担过重。

访问策略单独成一个工具而不是折进 `computer_windows`：它回答的是「这个应用能不能
动」而不是「有哪些应用」，而后者的描述已经够长。被策略挡住的动作会返回
`-32012`（需要审批）或 `-32011`（策略拒绝），`computer_policy` 是这两条路径的
出口。

桌面级坐标动作并入 `computer_desktop` 而不是各开一个工具：它们共享同一套前置
条件（`screenshotId`）与同一套坐标语义（屏幕坐标），拆开只会让模型在
「哪个工具接受屏幕坐标」上多绕一圈。

### 1. `computer_windows`

列出可操作的应用与窗口，或启动一个应用。

```ts
name: 'computer_windows'
description: '列出当前可见的应用与窗口，或启动一个应用。操作用户桌面之前先用它选定目标窗口。'
args: Schema.object({
  app: Schema.string().description(
    '要启动的应用标识（可执行名、AUMID 或 .exe 完整路径）。省略则只列出，不启动。'
  )
})
traits: { effect: 'read', parallel: true }
permission: { name: 'tool:computer_windows' }
```

返回：

```ts
{
  windows: Array<{
    windowId: string      // "win32:0x00041A0C"
    app: string
    title?: string
    focused: boolean
    minimized: boolean
    bounds: { x, y, width, height }   // 物理像素
  }>
  apps: Array<{ id: string; displayName?: string; running: boolean }>
}
```

**合并了 Sky 的**：`list_apps` + `list_windows` + `get_window` + `launch_app` + `activate_window`。

`get_window` 单独暴露没有意义——`windowId` 失效时重新调这个工具即可。`activate_window` 并入动作层（点击时自动激活）。

### 2. `computer_policy`

读取或修改访问策略，或给一个应用记一次审批。

```ts
name: 'computer_policy'
description: '读取或修改 computer-use 的访问策略，或给应用记一次审批。动作可能返回「需要审批」（审批后重发）或「策略不允许」（只能改策略）。'
args: Schema.object({
  action: Schema.union(['get', 'approve', 'set']).required(),
  app: Schema.string().description('approve 的目标：审批请求里的 app 字段'),
  persistent: Schema.boolean().description('approve 是否跨调用有效；策略关闭时降级为单次'),
  policy: Schema.object({
    enabled: Schema.boolean(),
    defaultAppAccess: Schema.union(['allow', 'approve', 'deny']),
    aumids: Schema.object({ allow: Schema.array(Schema.string()), deny: Schema.array(Schema.string()) }),
    allowBrowserAndComputerUse: Schema.boolean(),
    allowPersistentApproval: Schema.boolean(),
    browserUrlPolicy: Schema.object({
      default: Schema.union(['allow', 'deny']),
      rules: Schema.array(Schema.object({
        action: Schema.union(['allow', 'deny']).required(),
        host: Schema.string().description('支持 *.example.com'),
        port: Schema.natural(),
        path: Schema.string(),
        scheme: Schema.string()
      }))
    })
  }).description('set 用：整体替换策略')
})
traits: { effect: 'write', parallel: false }
permission: { name: 'tool:computer_policy', risk: 'dangerous' }
```

`get` 返回的策略文本包含当前票据与回合状态：

```
enabled: true
defaultAppAccess: approve
aumids.allow: (none)
aumids.deny: (none)
allowBrowserAndComputerUse: true
allowPersistentApproval: false
browserUrlPolicy: default=allow, 0 rule(s)
approvals: (none)
turn: (ended)
```

**审批与拒绝是可区分的**：`-32012` 表示「批一下就能过」，`-32011` 表示「改了策略
才能过」。工具层不改写这两条错误的含义，也不自动批准任何东西——审批是用户的
决定，模型的职责是把请求转述清楚。

### 3. `computer_observe`

读取一个窗口的无障碍树，可选附加截图。

```ts
name: 'computer_observe'
description: '读取目标窗口的无障碍树。树里的每个元素带一个 id，后续动作用它指定目标。观察结果只对下一次动作有效，动作之后要重新观察。'
args: Schema.object({
  windowId: Schema.string().required().description('来自 computer_windows 的窗口标识'),
  screenshot: Schema.boolean().default(false).description(
    '是否附上窗口截图。树读不出信息时才需要，截图占用较多上下文。'
  ),
  query: Schema.string().description(
    '只保留名称或角色匹配该关键词的子树，用于大窗口。'
  )
})
traits: { effect: 'read', parallel: false }
permission: (args) => ({ name: 'tool:computer_observe', target: { windowId: args.windowId } })
```

返回：

```ts
{
  observationId: string
  window: { windowId, app, title, bounds }
  tree: string                    // 格式化文本树，元素带 id
  elements: Record<string, {      // elementId → 元数据
    role: string
    name?: string
    value?: string
    states: string[]
    actions: string[]
    editable: boolean
  }>
  focusedElement?: string
  selectedText?: string
  documentText?: string
  truncated?: boolean
  degraded?: 'accessibility_timeout' | 'accessibility_unavailable'
}
```

**默认只给树，不给截图**。Sky 的默认相反（`include_screenshot: true`），但桌宠场景的主要成本是 token，图应该按需取。

截图以 `ChatFileBlock` 返回：

```ts
content: [
  { type: 'text', text: tree },
  { type: 'file', mediaType: 'image/jpeg', data: { type: 'data', data: base64 } }
]
```

这样模型侧直接看到图，不需要额外解码步骤。

### 4. `computer_act`

执行单个动作。

```ts
name: 'computer_act'
description: '在目标窗口执行一个动作。必须带上一次 computer_observe 得到的 observationId。动作之后再观察一次，不要依赖返回值判断结果。'
args: Schema.object({
  observationId: Schema.string().required().description('上一次 computer_observe 返回的标识'),
  action: Schema.union([
    'click', 'type', 'key', 'scroll', 'setValue', 'drag', 'paste'
  ]).required().description('要执行的动作类型'),
  elementId: Schema.string().description(
    '目标元素 id，click / setValue / scroll 用。与 point 二选一，优先用元素。'
  ),
  point: Schema.object({
    x: Schema.natural().required(),
    y: Schema.natural().required()
  }).description('窗口内相对坐标（物理像素），元素定位不到时用。'),
  text: Schema.string().description('type / paste / setValue 要写入的文本'),
  key: Schema.string().description('key 动作的按键，如 "Control+a"、"Return"'),
  direction: Schema.union(['up', 'down', 'left', 'right']).description('scroll 按页滚动的方向'),
  amount: Schema.natural().description('scroll 的滚轮格数，默认 3'),
  scrollX: Schema.number().min(-100).max(100).description(
    '水平滚动量，占可滚动范围的百分比。负值向左。与 direction 二选一。'
  ),
  scrollY: Schema.number().min(-100).max(100).description(
    '垂直滚动量，占可滚动范围的百分比。负值向上。与 direction 二选一。'
  ),
  screenshotId: Schema.string().description(
    '坐标来自哪张截图。必须是产生该观察的那次截图 id；元素定位时省略。'
  ),
  to: Schema.object({
    x: Schema.natural().required(),
    y: Schema.natural().required()
  }).description('drag 的终点坐标'),
  button: Schema.union(['left', 'right', 'middle']).default('left').description('click 的鼠标键')
})
traits: { effect: 'write', parallel: false, timeout: 30_000 }
permission: (args) => ({
  name: 'tool:computer_act',
  target: { action: args.action },
  risk: 'dangerous'
})
```

返回回执：

```ts
{
  dispatched: 'sent' | 'possibly_sent' | 'not_sent'
  route: 'uia_pattern' | 'send_input' | 'clipboard'
  elapsedMs: number
  warning?: string     // 例如 "目标窗口已激活并抢占前台"
}
```

**为什么合成一个工具而不是 7 个**：

ChatLuna 的工具是 `native` 模式直接进上下文的。7 个动作拆成 7 个工具，描述总量反而更大，因为每个都要重复「必须带 observationId」「动作后再观察」这些共性说明。

合成一个后，`Schema.union` 会转成 `{ enum: [...] }`（`packages/core/schema/src/json-schema.ts` 的 `convertUnion`），模型看到的是清晰的枚举。

**代价**：参数组合约束（`action: 'click'` 时不该带 `text`）无法在 schema 层表达。缓解方式是在 SKILL 里说明，以及 helper 侧对多余参数返回明确错误而不是忽略。

**`setValue` 与 `type` 必须分开**：前者直接替换整个值（实测会间歇抢焦点），后者逐字输入到光标处。合并会让模型分不清该用哪个。

### 5. `computer_wait`

等待窗口内容稳定。

```ts
name: 'computer_wait'
description: '等待目标窗口稳定（连续采样内容不再变化）。刚执行完动作、准备读取结果时用它，比固定 sleep 可靠。'
args: Schema.object({
  windowId: Schema.string().required(),
  timeoutMs: Schema.natural().default(5000).description('最长等待时间，默认 5 秒'),
  stableSamples: Schema.natural().default(2).description('连续多少次采样一致才算稳定')
})
traits: { effect: 'read', parallel: false, timeout: 15_000 }
permission: { name: 'tool:computer_wait' }
```

返回：

```ts
{ stable: boolean; elapsedMs: number; samples: number }
```

**不做语义判断**。「这个操作成功了吗」由模型重新观察后自己决定。执行器只保证读到的是稳定后的状态。

### 6. `computer_desktop`

全桌面会话：截图与坐标动作。与 `computer_observe` 的区别：不需要先选窗口。

```ts
name: 'computer_desktop'
description: '在整个桌面上工作。省略 action 时截图。目标不在某个已知窗口里，或树无法描述屏幕内容时用它。坐标是屏幕坐标。'
args: Schema.object({
  action: Schema.union([
    'screenshot', 'click', 'move', 'scroll', 'drag',
    'drag_start', 'drag_move', 'drag_end',
    'type', 'paste', 'key',
  ]).description('省略即截图。drag_* 是拖拽句柄：按住期间可以截图确认位置'),
  maxWidth: Schema.natural().default(1600).description('截图时缩放到该宽度；0 保持原尺寸'),
  screenshotId: Schema.string()
    .description('锁定坐标出自哪张桌面截图。省略时用最近一张'),
  point: Schema.object({ x: Schema.number(), y: Schema.number() })
    .description('屏幕坐标，click / move / scroll / drag_* 必填'),
  path: Schema.array(Schema.object({ x: Schema.number(), y: Schema.number() }))
    .min(2).description('拖拽路径：首点按下，末点抬起'),
  button: Schema.union(['left', 'right', 'middle', 'l', 'r', 'm']).default('left'),
  clickCount: Schema.natural().min(1).max(3).default(1),
  deltaX: Schema.number(), deltaY: Schema.number(),
  text: Schema.string().description('type / paste 必填'),
  key: Schema.string().description('key 必填，如 Return、Control+a'),
})
traits: { effect: 'write', parallel: false, timeout: 30_000 }
permission: { name: 'tool:computer_desktop', risk: 'dangerous' }
```

截图返回图像块，文字部分带 `desktop-<n>`、`screen origin: (x, y)` 与 `image: WxH`。

**坐标语义与 `computer_act` 的 `point` 不同**：后者是窗口相对坐标，这里是屏幕坐标。两者相差一个 `origin`，模型需要知道这一点，因此把它写进返回文字而不是只放在类型里。

**坐标动作要求先截过图**：一张都没有时拒绝，原文为 Sky 的
`Take a new desktop screenshot before sending input`；给了 `screenshotId`
就必须命中最近 8 张之一，坐标必须落在该截图覆盖的屏幕区域内，否则
`(<x>, <y>) is outside screenshot bounds`。窗口级动作能把点交给
`WindowFromPoint` 校验「这个点是不是你的」，全桌面动作没有这个问题可问；
要求截图是确认「模型看到的坐标」与「实际点下去的坐标」属于同一套的唯一可靠办法。

`drag_start` / `drag_move` / `drag_end` 是 Sky 的 `drag_handle()`：按下之后
可以先截图看位置，再决定往哪拖、什么时候松手。一次成型的拖拽用 `drag` +
`path`，两者走同一组鼠标原语。

### 7. `computer_pointer`

系统光标抑制。

```ts
name: 'computer_pointer'
description: '隐藏或复原 Windows 系统光标。展示自己的指针时隐藏，让屏幕上只有一个指针；会话结束时复原。'
args: Schema.object({
  action: Schema.union(['hide', 'restore']).required()
})
traits: { effect: 'write', parallel: false, timeout: 15_000 }
permission: { name: 'tool:computer_pointer' }
```

抑制由 helper 的专职子进程执行。父进程消失时子进程立刻复原——helper 崩溃
不会让用户的光标永久消失。

### 8. `computer_overlay`

自绘覆盖层。

```ts
name: 'computer_overlay'
description: '控制画代理指针与状态条的屏幕覆盖层。动作前启动，让用户看见发生了什么；结束时关闭。'
args: Schema.object({
  action: Schema.union(['start', 'stop', 'cursor', 'pill']).required(),
  x: Schema.number(), y: Schema.number(),
  pressed: Schema.boolean(), pulse: Schema.boolean(),
  text: Schema.string().description('pill 的文本；省略即隐藏')
})
traits: { effect: 'write', parallel: false, timeout: 20_000 }
permission: { name: 'tool:computer_overlay' }
```

覆盖层是独立进程（`lunacua-overlay.exe`），用 DirectComposition 画在不可激活
的置顶窗口上，并带 `WDA_EXCLUDEFROMCAPTURE`——模型截图里看不到自己的光标。
它挂掉不影响动作执行，只影响可见性。

### 9. `computer_audio`

录制系统音频。

```ts
name: 'computer_audio'
description: '录制系统正在播放的声音并返回 WAV。录制在后台进行，期间可以继续执行其他动作。'
args: Schema.object({
  action: Schema.union(['start', 'stop']).required(),
  maxDurationMs: Schema.natural().max(300000).default(60000)
    .description('录制时长上限，默认 60 秒，最大 300 秒')
})
traits: { effect: 'write', parallel: false, timeout: 320_000 }
permission: { name: 'tool:computer_audio', risk: 'dangerous' }
```

返回 24 kHz / 16 位 / 双声道 WAV 文件块。`silent: true` 表示整段录制没有声音（端点没有播放内容）——这是 WASAPI loopback 的正常状态。

**录的是机器的混音输出**，不是某个应用的音频。回执与工具描述都明确写出这一点，避免模型以为能「只录这个程序的声」。

### 10. `computer_done`

结束操作，释放物理状态。

```ts
name: 'computer_done'
description: '结束本次电脑操作。释放可能仍按着的鼠标键、取消进行中的拖拽、关闭光标提示。任务完成后调用。'
args: Schema.object({})
traits: { effect: 'write', parallel: false }
permission: { name: 'tool:computer_done' }
```

**为什么需要它**：helper 持有跨调用的物理状态——按住的鼠标键、进行中的 `drag_id`、窗口输入租约。Sky 有 `end_turn` 做这件事，且它的传输层会在回合切换时**自动补偿**一次（因为调用方常常忘记）。

我们不依赖模型记得调用：插件侧在对话回合结束时也发一次 `session.end`，`computer_done` 只是让模型可以提前释放。

## 不做的工具

| 不做 | 理由 |
|---|---|
| `computer_paste` 单独成工具 | 已并入 `computer_act` 的 `paste` 动作 |
| `computer_full_screen` | 已由 `computer_desktop` 覆盖 |
| `computer_move` 单独成工具 | 已并入 `computer_desktop` 的 `move` 动作 |
| `computer_key_down` / `key_up` | 跨动作按住键，桌宠用不到 |
| `computer_drag_handle` | 拖拽中途要观察的场景，用 `drag` 够 |
| `computer_select_text` | 选区已经在 `computer_observe` 的 `selectedText` / `selectedElements` 里 |

## 权限映射

ChatLuna 的 `Risk` 是 `review` / `dangerous` / `critical`（`packages/permission/core/src/types.ts:16`）：

| 工具 | risk | 说明 |
|---|---|---|
| `computer_windows` | 无 | 列出是纯读取；`app` 参数会走启动校验，但启动本身要过策略 |
| `computer_policy` | `dangerous` | 能放开限制：改 `defaultAppAccess` 或给应用记审批等于替用户做主 |
| `computer_observe` | 无 | 纯读取（浏览器窗口会附带当前 URL） |
| `computer_act` | `dangerous` | 动鼠标键盘，有副作用。默认 allow 会转成询问 |
| `computer_wait` | 无 | 纯读取 |
| `computer_desktop` | `dangerous` | 既能截图也能点击/拖拽，工具级 risk 只能取最严的那档 |
| `computer_pointer` | 无 | 只改光标外观，不动用户的输入目标 |
| `computer_overlay` | 无 | 只画像素，不拦截任何输入（`WS_EX_TRANSPARENT`） |
| `computer_audio` | `dangerous` | 录的是整机混音，等于录下用户听到的一切 |
| `computer_done` | 无 | 只做清理（释放鼠标键、关覆盖层、复原光标） |

per-app 审批现在由 helper 自己做：动作被策略挡住时返回 `-32012`，`data.approvalRequest`
里带着应用标识、显示名、风险等级与分类，调用方据此决定要不要 `policy.approve`。
ChatLuna 的规则引擎可以按 `target` 更早拦截，但那层是「要不要让工具被调用」，
helper 这层是「让不让这个应用被操作」——两者的判据不同，都需要。

持久化授权对应 ChatLuna 的 `Answer`（`once` / `turn` / `session` / `day` / `always`）。
helper 侧只区分两档：`once`（一次调用后作废）与 `persistent`（直到策略变化）。
更细的有效期由插件层按 `Answer` 换算——helper 拿不到 ChatLuna 的会话概念，替它
猜一个到期时间只会多一个需要同步的状态。

## 与 SKILL 的分工

**工具定义承载「怎么调」，SKILL 承载「为什么这样调」。**

| 内容 | 放哪 |
|---|---|
| 参数类型、枚举值 | 工具 schema |
| 「必须带 observationId」 | 工具 description |
| 「动作后要重新观察」 | 工具 description + SKILL |
| 「两份文档时怎么选目标」 | **SKILL** |
| 「树读不出来时改用截图」 | **SKILL** |
| 「遇到 stale 怎么恢复」 | **SKILL** |
| 「用户中途抢输入怎么办」 | **SKILL** |

理由：ChatLuna 的工具是 `native` 模式直接进上下文的，模型**不读 SKILL 也必须能调对**；SKILL 是按需读取的，适合承载判断逻辑。

SKILL 的内容见 [skill-draft.md](skill-draft.md)。

## ChatLuna 接缝的已知约束

| 约束 | 位置 | 影响 |
|---|---|---|
| 工具名 `^[a-zA-Z0-9_-]{1,64}$` | `packages/tool/core/src/index.ts:68` | 五个名字都合规 |
| `Schema.union` → `{enum}` | `packages/core/schema/src/json-schema.ts:convertUnion` | `action` 参数可行 |
| 后台结果截断 8 KiB | `packages/background/core/src/service.ts:24` 的 `RESULT_LIMIT` | `computer_observe` 的树必须控制在 4~5 KB |
| 默认 180 秒转后台 | `packages/background/core/src/service.ts:334` | 长时间观察会被转后台，需给 `traits.timeout` |
| 截图走 `ChatFileBlock` | `packages/core/message/src/content.ts:33` | 用 `{ type: 'file', mediaType, data: {type:'data', data} }` |

**树大小的实际约束**：8 KiB 是后台截断阈值，不是硬上限——同步返回的结果不受它限制（受 `call.timeout` 限制）。但超过 8 KiB 的树对模型也不友好。ZCode 实测 Calculator 58 元素就有 9435 字符，说明字符预算必须做。

`computer_observe` 的 `truncated: true` 就是为此准备的：树超过预算时截断并标记，模型可以加 `query` 缩小范围。

## 未定

1. **`computer_act` 的 `action` 枚举是否要拆**。合成一个有参数组合问题，拆开有描述冗余问题。倾向合成，待冒烟验证模型实际使用情况。
2. **截图是否默认关闭**。Sky 默认开，我们默认关。若模型频繁请求截图，说明树的质量不够，要回头改树格式而不是改默认值。
3. **`computer_windows` 的 `app` 参数语义**。现在是「给了就启动，不给就列出」，一个工具两个行为。是否拆成 `computer_apps` + `computer_launch`。