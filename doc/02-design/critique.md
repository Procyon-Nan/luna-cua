# 初期设计审查记录

本次审查覆盖 Windows 原生调用、坐标约定和 ChatLuna 工具接入。下列要求针对初期提案；当前 SDK 和发布范围见[仓库 README](../../README.md)。

## 平台测试与设计建议

### 一、UIA 超时不能杀 helper（可行性）

**测试结果**：冻结 UIA provider 后，预算设为 1000 ms 的 `FindAll` 在 390,449 ms 后正常返回。

遍历预算无法中止被阻塞的 COM 调用。原提案在读取超时后重启 helper，会使整个会话的元素标识失效。

**要求**：

1. UIA 遍历跑在专用 STA 线程；超时 → 放弃该线程，返回 `truncated` + `degraded: "accessibility_timeout"`
2. 窗口级 quarantine：同一 `windowId` 连续 N 次超时 → 立即返回，不再支付耗时
3. `observe` / `waitStable` 超时**只放弃，不杀进程**；`helperGeneration` 只在进程真退出时递增

同一测试环境中，QQ 窗口的一次观察耗时 133 秒。

### 二、坐标契约（对标）

**要求**：`PointTarget` 使用截图内的像素坐标，并携带产生该截图的 `observationId`。拒绝过期引用。

**涉及的接口与测试**：

1. 坐标与截图绑定后，展示点与输入点可使用同一几何变换。
2. macOS 需要明确定义 Core Graphics 和 AppKit 坐标的原点与翻转基准。ZCode 的记录包含一次 `mainScreen` 选择错误造成的 458 px 偏移。
3. 协议、`Screenshot`、`PresentationEvent` 及坐标测试共同使用这一约定。
4. 在 100% 和 125% Windows 缩放设置下分别核对截图与输入点。

### 三、先做宿主冒烟再写原生（落地）

建议先接入宿主，验证工具声明、超时和并发处理，再接入原生执行器。下表记录当时需要验证的条件：

| 约束 | 后果 |
|---|---|
| JSON Schema 子集 | 验证 13 分支的 `Action` 能否注册 |
| 默认并行（未设 `traits.parallel`） | 同一次桌面任务的点击需要按调用顺序派发 |
| 后台截断 8 KiB | 超过当时后台阈值的观察结果会被截断 |
| 工具名 64 字符 + `mcp__id__tool` 规则 | 命名要提前定 |
| 无 GUI 环境 | `isAvailable()` 要能干净返回不可用 |

**验收五条**（全部可机器断言）：

1. 模型调用能让记事本写入 `中文 Test 😀` 并读回一致
2. 工具名不冲突
3. 三个工具的 inputSchema 全部通过校验，日志无 `Skipped`
4. 两次并发调用被串行
5. 无 GUI 环境下返回不可用且不抛

## 保留的设计与理由

| 设计 | 依据 |
|---|---|
| 回执四轴（`dispatch` × `effect` × `route` × `evidence`） | 分别记录输入投递、界面效果、执行方式与证据 |
| 派发点产生展示事件 | L2 在投递时通过同一条 stdio 连接发出事件 |
| 用字符串编码窗口 ID | `JSON.stringify` 无法直接序列化 `bigint` |
| `elementId` 绑定观察 | Windows helper 校验 runtime ID、进程和父节点；滚动后，同一控件可对应不同数据行。观察 ID 提供检查引用是否过期的依据。见[元素索引校验](../01-reference/codex-cua-helper-rust.md)元素校验一节。 |
| `backgroundInput: false` | 调用方可在输入前读取前台要求 |
| `helperGeneration` 绑定元素注册表 | 进程重启后使历史引用失效 |
| 按需启动 helper | 由启动者管理进程生命周期 |
| 按工具授权 | 授权范围与 ChatLuna 暴露给用户的工具一致 |

## 建议一并修的小项

### 回执语义

- 实测 `SendInput` 报告已接收全部 10 个事件，目标控件读回为空。回执应分别记录投递数量和应用层效果。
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

## 初期提案的范围调整

当时建议将协议类型放入 SDK，复用 stdio 传输，先交付有安装验收环境的 Windows 平台包。复杂的状态谓词、额外平台包和 macOS 原生代码均需要对应的调用方及测试环境。

## macOS 的验收前提

采用 cua-driver 的 macOS 路径时，还需考虑其文档列出的 macOS 13+ 要求。原提案通过 Node 启动签名二进制；验收时应分别记录 helper、Node 的签名及 TCC 面板上出现的授权对象。

## 初期提案的范围冲突

评审对照的初期范围：

| 已定 | 提案实际上 |
|---|---|
| 仅 Windows | 安排了 macOS 后端 |
| observation 作用域 elementId | 用了别的寻址方案 |
| 不做谓词语言 | 保留了 8 谓词 |
| v1 必须做用户输入检测 | 未在里程碑中体现 |


本次评审选定 Windows 为首个交付平台，采用与观察绑定的 `elementId`，将用户接管列入验收范围。

## 验证方法说明

本次测试环境：

- WSL2 → `powershell.exe` / `cmd.exe` / `csc.exe`
- Windows 桌面会话 `SessionId=1`，单显示器 `2560×1440 @120dpi (1.25×)`，DWM 开启
- 自建被测宿主：原生 Win32 窗口（`CreateWindowExW` + `BUTTON`/`EDIT`，带点击计数器）、WinForms 双窗口、动态插入控件窗口
- 外部目标：`Notepad`（WinUI3 `RichEditD2DPT`）、`msedge`、`ChatGPT`、`QQ`、`WindowsTerminal`、资源管理器
- HIGH 完整性目标：`easytier-gui`

测试使用 27 个 PowerShell 脚本和 6 个 C# 程序，数据见 [Windows 原生测试记录](../04-platform/windows-native.md)。