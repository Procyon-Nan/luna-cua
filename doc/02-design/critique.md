# 对抗性批评与裁决

设计提案经三个独立视角审查：**可行性**（平台能不能做到）、**对标**（是否真追平 Sky/ZCode）、**落地**（这个团队建不建得出来）。

三者独立给出同一个判决：**Go with changes**。方向成立，但有多处必须先改。

## 判决汇总

| 视角 | 判决 | 最关键的一条 |
|---|---|---|
| 可行性 | Go with changes | `observe` 超时必须「放弃线程」而不是「杀 helper」 |
| 对标 | Go with changes | 坐标契约改为栅格相对 + `observationId` 强制绑定 |
| 落地 | Go with changes | 先做 2~3 天的零 Rust 宿主冒烟，再写原生 |

## 必须先改的三条

### 一、UIA 超时不能杀 helper（可行性）

**证据**（批评者实测）：`NtSuspendProcess` 冻结 UIA provider 后，一份配置 1000ms 预算的 `FindAll` 实测跑了 **390,449 ms**，且**没有抛异常**、正常返回。

含义：任何「预算内截断」的假设在挂死的 provider 上完全不成立。而提案原设计是「单连接串行 + 超时杀 helper + `helperGeneration++` 作废全部 elementId」——这会**把一次读超时放大成整个会话的 elementId 灭绝**。

**要求**：

1. UIA 遍历跑在专用 STA 线程；超时 → 放弃该线程，返回 `truncated` + `degraded: "accessibility_timeout"`
2. 窗口级 quarantine：同一 `windowId` 连续 N 次超时 → 立即返回，不再支付耗时
3. `observe` / `waitStable` 超时**只放弃，不杀进程**；`helperGeneration` 只在进程真退出时递增

**这不是理论场景**：本机桌面上的 QQ 已经把单次观察拖到 133 秒。

### 二、坐标契约（对标）

**要求**：`PointTarget` 改为**栅格相对**坐标，并由 `observationId` 强制绑定，fail-closed 不 fallback。

**理由**（这条同时踩了四个面）：

1. 绝对点与栅格无关 ⇒ 「显示位置 = 投递位置」这条不变量**绑定无效**
2. macOS 侧 CG↔NS 的翻转基准与原点约定必须一次性定死；ZCode 因误用 `mainScreen` 吃过 458px 偏移，且**只能在真机上发现**
3. 它是唯一会污染全部下游类型的改动（wire、`Screenshot`、`PresentationEvent`、M1 的 8 条坐标断言都依赖它），改得越晚越贵
4. M1 验收里「100% / 125% DPI」那一条，唯一真正考验的就是这里

**这是类型层的地基，不是局部修补。**

### 三、先做宿主冒烟再写原生（落地）

**要求**：在写任何 Rust 之前，先做一个 2~3 天的零 Rust 冒烟——一个约 120 行的 `.mjs`，内部 `spawn` PowerShell 跑已验证的那 5 步，接进 ChatLuna 暴露 3 个工具。

**为什么值得**：ChatLuna 接缝有五条硬约束，写多少 Rust 都绕不开，而现在全部未验证：

| 约束 | 后果 |
|---|---|
| 受限的 JSON Schema 子集 | 我们的 `Action` 13 分支联合体可能不被支持 |
| 默认并行（`traits.parallel` 未设即并行） | 两次点击可能交错 |
| 后台截断 8 KiB | 观察结果可能被截 |
| 工具名 64 字符 + `mcp__id__tool` 规则 | 命名要提前定 |
| 无 GUI 环境 | `isAvailable()` 要能干净返回不可用 |

**验收五条**（全部可机器断言）：

1. 模型调用能让记事本写入 `中文 Test 😀` 并读回一致
2. 工具名不冲突
3. 三个工具的 inputSchema 全部通过校验，日志无 `Skipped`
4. 两次并发调用被串行
5. 无 GUI 环境下返回不可用且不抛

## 已经确认正确的部分（不要改）

三个批评者独立确认这几点是对的：

| 设计 | 依据 |
|---|---|
| 回执四轴正交（`dispatch` × `effect` × `route` × `evidence`） | 比三家都完整：ZCode 有 `dispatch` 无 `effect/route`，cua-driver 有 `effect/route` 无 `dispatch`，Sky 全无 |
| 派发点产生展示事件 | 用 L2 dispatch 点 + 同一 stdio 有序连接从**结构上**满足，比纪律可靠 |
| 拒绝 `windowId: bigint` | cua-driver README 原文「do not convert them to `number`」，而 `JSON.stringify(bigint)` 直接抛错 |
| 拒绝 `element_index: number` | 批评者实测了 8 位漂移，是「全提案最有实证价值的一条」 |
| `elementId` + 硬失败 | 比静默漂移安全一个数量级 |

**更正**：上表后两行依据的是一个已被推翻的前提。Windows helper 的二进制里有完整的三重元素校验（runtime ID / 进程 / 父节点），`element_index` 失效时会硬失败，不是静默漂移。批评者观察到的漂移发生在**跨 state 的语义变化**上（元素仍在，但对应的内容变了），这类失效 helper 的校验本来就抓不到。

因此「拒绝 `element_index`」的理由需要重写：不是「它会静默点错」，而是「它无法表达『你基于哪次观察』」。`observationId` 仍然要做，但它是补 Sky 缺的一环，不是替代一个更差的设计。详见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第九节。
| `backgroundInput: false` 如实报告 | 与 cua-driver 合同逐字一致 |
| `helperGeneration` 绑元素注册表 | 修掉 Sky 的缺口 |
| 不做常驻 daemon（v1） | ZCode 的 Windows peer 校验门敞开，引用属实 |
| 不做 per-app 每次审批 | 桌宠场景下不可用 |
| 中文/emoji 走 Unicode 直投 + clipboard | 实测全通 |
| 不做 overlay 光标 | ZCode 的原生覆盖层不可复用；cua-driver 的 Windows 实现要预乘 alpha + 脏矩形 + 双跳 |

## 建议一并修的小项

### 回执语义

- `SendInput` 的 `n == 总数 && err == 0` 应为 `possibly_sent`，不是 `sent`（实测：报告 10/10 成功但读回为空）
- `PostMessage` 的 `err = 5` 应为 `UIPI_BLOCKED`，`retry: "never"`
- `setValue` 默认标记 `delivery.mode: "foreground"`，还焦失败要如实报告

### 元素寻址

- `RuntimeId` 缺失时不要用结构元组 hash，直接 `ephemeral: true`
- `windowId` 加入防 HWND 复用的分量
- 结构元组命中时加指纹校验 + `ELEMENT_AMBIGUOUS`

### 树遍历

- 主遍历用预算化 walker，**禁止** `FindAll(TreeScope.Subtree)`
- `maxChars` 默认降到 4000~5000，并在 v1 就返回**结构化 element 全表**（截断只影响文本）

### 会话语义

- `endTurn` 要定义 release 语义 + `phase: "ended"` 事件
- `interrupt` 使 `sessionEpoch++`，后续所有动作返回 `USER_STOPPED`（`retry: "never"`）直到 `endTurn`
- Sky 的原文语义是「Escape 后本回合不得再调用任何工具」

### 表面完整性

- `click` 补 `key` / `modifiers`，通道阶梯补第 0 级「带修饰键直进物理 lane」
- `Action` 补 `move` / `moveRelative`
- 补 `list_apps` verb + `launchApp` 的解析策略
- 定义 `ClipboardOp` / `ClipboardResult`，写明 `paste` 与 `clipboard` 的分工

## 落地视角建议删掉的东西

落地批评者认为以下在当前规模下是负债（每条附理由）：

| 删掉 | 理由 |
|---|---|
| `@lunacua/protocol` 独立包 | 只有一个消费者 |
| `luna-napi` | 提案自己倾向不做；`npx @napi-rs/cli` 本机实测失败 |
| `luna-core` + `Backend` trait | 无法用第二个实现验证 |
| `luna-darwin` | 无 Mac |
| Presenter 4 相位机 | 消费者是 10 行桩 |
| `ControllerLease` / `sessionEpoch` | 单进程宿主，场景不存在 |
| `nativeKey` 结构元组兜底 | 无验收断言 |
| 8 谓词语言 | 已决定不做 |
| 4 个 platform 包 | 只产得出 1 个 |

**保留但降级**：`waitFor` → `waitStable` + `waitForElementValue`；`Receipt` 6 字段 → 3 字段；`dispatch` 三态保留（这是真差异，成本低）。

## 一条重要的方向调整

落地批评者指出：**macOS 应当明确移出 v1 并删掉相应卖点**，或者先做真机 spike 再决策。

可行性批评者补充了一条提案没提的事实：**走 cua-driver 后端会把 macOS 下限抬到 13+**（`README.md:70`）。

还有一条需要 spike 才能确认的矛盾：

> 提案说「直接 spawn 签名二进制不改变 TCC 责任链」，而 cua-driver README 原话是「授权归**宿主进程**」「权限函数在宿主进程里执行」。

两者倾向相反。**spike 的验收问题应精确化为：TCC 面板上出现的授权对象是 helper 还是 Node。**

## 提案静默推翻的四条既有决定

落地批评者指出设计提案与已定方针有四处冲突：

| 已定 | 提案实际上 |
|---|---|
| 仅 Windows | 安排了 macOS 后端 |
| observation 作用域 elementId | 用了别的寻址方案 |
| 不做谓词语言 | 保留了 8 谓词 |
| v1 必须做用户输入检测 | 未在里程碑中体现 |

**这四条必须澄清**，否则实现在两套语义间摇摆。

本仓库的立场：**以已定方针为准**——首版只 Windows、`elementId` 绑 observation、不做谓词语言、用户输入检测在 v1。

## 验证方法说明

可行性批评者的实测环境：

- WSL2 → `powershell.exe` / `cmd.exe` / `csc.exe`
- Windows 桌面会话 `SessionId=1`，单显示器 `2560×1440 @120dpi (1.25×)`，DWM 开启
- 自建被测宿主：原生 Win32 窗口（`CreateWindowExW` + `BUTTON`/`EDIT`，带点击计数器）、WinForms 双窗口、动态插入控件窗口
- 外部目标：`Notepad`（WinUI3 `RichEditD2DPT`）、`msedge`、`ChatGPT`、`QQ`、`WindowsTerminal`、资源管理器
- HIGH 完整性目标：`easytier-gui`

**这个 agent 在本机实际编译运行了 27 个 PowerShell 脚本和 6 个 C# 程序**，产物原本在 `%TEMP%\lunacompile\` 与 `%TEMP%\luna_*.ps1`，已清理，关键数据抄入 [../04-platform/windows-native.md](../04-platform/windows-native.md)。

## 流程教训

授予子代理「评估可行性」这类任务时，必须明确禁止在本机执行探测。原文的任务描述只写了「只读」，被理解成「不修改文件」，于是它编译并运行了程序。

**改进**：调研类任务的 prompt 必须含明确禁止项——不得启动进程、不得编译、不得运行探测脚本；需要实测数据时由主代理在获得用户同意后单独执行。