# 风险清单

本文记录设计阶段识别的平台限制、实测样本和应对方案。方案与当时的产品范围相关；现行用法见[项目首页](../../README.md)，实测覆盖见[验收矩阵](computer-use-acceptance.md)。

## 1. macOS 目标窗口对前台的要求

**证据**：

- ZCode 真机记录 `foreground_required` 7 次调用失败 6 次；报告将鼠标操作列为干预条件
- `NSOpenPanel` 直接忽略窗口级键盘事件
- cua-driver 注释说明 `background` 只在 Linux 生效

**缓解**：不承诺「不抢焦点」。显式建模 `foregroundRequired` 并有 `activate` 升级路径。

**范围**：当前原生包面向 Windows x64；macOS 条目来自外部参考记录。

## 2. Windows 输入通道的焦点要求

**证据**（Windows 探针及参考产品记录）：

- `SendInput` 无 target 概念，只进焦点窗口（A/B 双窗口实测）
- 记事本探针调用 `SetForegroundWindow` 返回 `False`，另一个切窗样本成功；须读取前台确认
- Sky 的 Windows 实现就是激活后 SendInput
- ZCode 三级阶梯里后台档对 Chromium/WinForms/Qt/GTK 结构上不可用
- `WM_MOUSEWHEEL` 在 10 个场景**全失败**

**缓解**：

- 产品承诺降级为「读操作不打扰，写操作可短暂激活并还焦」
- 先做 `PostMessage` 覆盖自绘/Win32 类应用（实测可行），再回落 `SendInput`
- `capabilities.backgroundInput` 默认 `false`

## 3. UIA `SetValue` 会间歇抢焦点

**证据**（本项目实测）：

- 两次采样中 **1 次**抢走前台（probe42：run1 stole=False，run2 stole=True）
- probe18 也 stole=True

**缓解**：

- 不在文档里承诺 UIA 写值不抢焦点
- 每次写值后校验 `GetForegroundWindow`，抢了就恢复
- 或改用 `WM_CHAR` 后台通道

## 4. 中英文 / emoji 的通道分裂

**证据**（本项目实测）：

- `SendInput` + `KEYEVENTF_UNICODE`：CJK + emoji 完整落地（仅在焦点窗口）
- `PostMessage(WM_CHAR)`：CJK 与代理对 emoji 都成功（后台，但 Chromium 内容区无效）
- IME 组字窗是独立顶层窗口，污染枚举与截图

**缓解**：

- 建立「通道 × 框架」矩阵并**允许显式失败**
- 返回具体的拒绝原因与已发送事件数
- 长文本一律走剪贴板 + 校验回读

## 5. AX 树性能与可读性

**证据**：

- ZCode 实测：Calculator 58 元素 ≈ 9435 字符；11 次快照共 112k 字符
- ZCode 实测：Chrome 搜索页 80 元素里 56 个是 `AXGroup`、75 个无 name/value 且被截断
- 本项目实测：Edge 191 节点 / 30ms、ChatGPT webview 378 节点 / 41ms
- 本项目实测：**VS Code 只有 13 节点、QQ 只有 2 节点**

**缓解**：

- 用**字符预算**而非节点数
- 按 role 配额
- `focusedElement`/`selectedText`/`documentText` 单独提字段
- 树为空时使用截图；需要识别文本时单独验证 OCR（本机 Windows OCR 可用）

## 6. 元素寻址失效（stale index）

**证据**：

- 三家都做了 `state_id + node_id + index` + 拒绝 stale
- ZCode 记录「stale native token」现场事故
- Sky 的 `element_index` 有**三重运行时校验**（runtime ID / 进程 / 父节点），元素被销毁时会硬失败并给出明确文案

运行时身份复核只覆盖元素身份。列表控件复用同一行按钮时，其 RuntimeId 和父节点可以保持不变，但当前行对应的数据已变化。输入前需核对业务目标与最新观察。

**缓解**：

- 为每次观察分配 `observationId`，把「基于哪次观察」变成可校验参数
- 动作必须带 `observationId`，服务端校验它是当前窗口的最新观察
- stale 直接报错要求重新观察
- **绝不自动重试非幂等动作**

## 7. 高 DPI 坐标系分裂

**证据**（本项目实测）：

- DPI-unaware 的 PowerShell 看到 `SM_CXSCREEN=2048`，声明感知后变成 `2560`（**1.25×**）
- `GetDpiForWindow` 对记事本返回 120
- `GetDpiForMonitor(MDT_EFFECTIVE_DPI)` 未声明时返回 96

**缓解**：

- 进程启动即 `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`
- **不要用 `SetProcessDPIAware`**（混合 DPI 多屏下错误）
- 内部统一物理像素
- API 层显式标注单位

## 8. Chromium / Electron 的节点数随应用状态变化

**证据**（本项目实测）：

- VS Code 13 节点、QQ 2 节点
- 被探过的 Edge 窗口从 37 涨到 191 节点

**缓解**：

- 首次访问前发 `WM_GETOBJECT`（`UiaRootObjectId = -25`）
- 或对浏览器直接走 CDP
- 不可用时降级截图 + OCR

## 9. UIPI / 管理员窗口

**证据**：

- 参考诊断：`Accessibility is limited because the target window has higher Windows integrity`
- ZCode 记录未覆盖高完整性目标

**缓解**：

- 启动时比较完整性级别并**提前拒绝**（`-32007`）
- 提供可选「提权 helper」但默认关闭
- 高完整性目标和 UAC 安全桌面分别验证

## 10. 最小化 / 锁屏 / 虚拟桌面

**证据**（本项目实测）：

- 最小化 → WGC `item.Size` 塌成 185×27、**0 帧**
- 328 窗中 16 个 cloaked
- Sky 有 `LockApp.exe`/`OpenInputDesktop`/`Winlogon` 检测

**缓解**：

- 显式错误码 + 引导（「请恢复窗口/解锁/切换桌面」）
- 绝不静默失败

## 11. 剪贴板恢复副作用

**证据**（本项目实测）：

- 多格式可完整往返（`Bitmap, RTF, System.String, UnicodeText, Text`）
- 但恢复期间有其他进程写剪贴板会全部丢失

**缓解**：

- 写前 `GetClipboardSequenceNumber`，恢复前校验未变
- 变了就放弃恢复并记录
- 深拷贝而非延迟渲染（`OleFlushClipboard`）

## 12. 签名与分发

**证据**：

- ZCode 文档：Windows Smart App Control 会拒绝未签名的新 `.node`
- macOS TCC 绑定签名 + 路径

**缓解**：

- Windows 侧 exe 签名
- macOS 侧独立 `.app` + 固定 bundle id + notarize
- 插件更新时 helper 路径保持稳定

**发布验证**：在干净的目标 Windows 环境中检查签名、SmartScreen 提示和实际启动结果。

## 13. 构建矩阵缺 Mac

**证据**（本项目核实）：

- rustup 只有 `x86_64-pc-windows-msvc`
- 无 apple target、无 macOS SDK

**验证条件**：使用 macOS 构建环境编译并打包后，在交互桌面验证授权和真实输入。

**范围**：当前原生包面向 Windows x64；macOS 条目来自外部参考记录。

## 14. 覆盖层设备丢失

**证据**（本项目从二进制读出）：

- 参考 helper 的诊断字符串包括：`_cursor overlay rendering operation failed after likely device loss; recreating overlay window`
- `recreate cursor overlay window after`
- `timed out waiting for stale cursor overlay process`

**缓解**（已实现）：

- 覆盖层是**独立进程**（`crates/lunacua-overlay`）。它崩溃不拖累输入能力。
- 绘制失败时重建渲染资源，由覆盖层用已有状态重画，并向 helper 报告 `recreated`。
- `LUNA_CUA_CURSOR_FORCE_WARP=1` 强制软件渲染（对 Sky 的
  `CODEX_CUA_CURSOR_FORCE_WARP`）。

**绘制失败的复现条件**：`IDCompositionSurface::BeginDraw` 返回的
D2D 上下文**不能**调 `EndDraw`——这一帧要用 `surface.EndDraw` 收尾。多调一次
`dc.EndDraw` 会让设备进入 `D2DERR_WRONG_STATE` (0x88990001)，第三帧起
全部失败。同一 surface 上用 `surface.EndDraw` 收尾在同一测试中连续绘制成功。

## 15. 输入监控失效

**证据**（本项目从二进制读出）：

- Sky 有 `user input monitor unavailable; guarded input cannot continue`
- 参考诊断与已知元素集合未建立时的拒绝分支对应，见[参考记录](../01-reference/codex-cua-helper-rust.md)。

**验收条件**：监控状态不可用时，停止发送依赖该状态的输入，记录原因。

## 16. 界面改动检测的覆盖面有限

**依据**（反汇编确证）：Sky 的检测是「当前元素集合 vs 上次观察记录的集合」比对。

**后果**：用户在同一元素内改动内容（在已打开的表单里改输入框的值、在编辑器里输入文字）不产生新元素，**检测不到**。两者同时编辑同一输入框时，集合变化不足以识别冲突。

**再一层**：如果目标应用不暴露完整无障碍树（Chromium 默认关闭、自绘界面），集合本身就不完整，检测退化成「检测不到任何变化」。

**缓解**：

- 检测范围从「元素集合」扩展到「元素集合 + 已知元素的 Value/Name 快照」
- 记录观察时刻的 `GetForegroundWindow`，动作前复核前台窗口未变
- 无障碍树节点数低于阈值时，判定为「检测能力不足」，对写操作按降级处理而非放行

## 17. 截图是显示器级捕获，后台窗口会截到别的内容

**证据**（本项目实测）：

- 本项目的窗口截图使用显示器级捕获后裁剪；独立探针也验证了 `CreateForWindow`，见[平台实测](../04-platform/windows-native.md)
- 抓整块显示器再按窗口矩形裁剪
- 三个窗口逐个截图，两个未在前台的 Notepad 截出来的是覆盖在上面的 Minecraft 画面

**后果**：按窗口矩形裁剪显示器帧时，遮挡区域记录的是上层窗口的像素。

**缓解**（已实现）：

- 当前 helper 在捕获前后校验目标在前台，并检查窗口边界；模型需先激活后台窗口，再请求截图。

**残留**：目标窗口被另一个 always-on-top 窗口部分覆盖时，裁出来的区域里那块仍是别的窗口。

## 18. 快速连续输入会被目标应用的文本管线丢事件

**证据**（本项目实测）：

- Win32 `EDIT` 控件（Win+R 对话框）单次 `SendInput` 74 字符：100% 正确
- Notepad 的 WinUI 文本框：单次 11 字符出现 `hello oorld`（丢 `w`）、`hello ddddd`
- 同一文本改走剪贴板粘贴：`hello world` 正确，但连续多轮里仍有间歇失败

`SendInput` 返回已投递的事件数，实际写入内容需从目标控件读回。下表记录不同发送间隔的读回结果。

**本机复测（2026-11-22，记事本 WinUI，用 `TextPattern` 文档文本校验）**：

| 方式 | 20 字符的结果 |
|---|---|
| 一次 `SendInput` 发完 | 前 10 个到达，其余折叠成末字符重复 |
| 每批 2 个、间隔 20 ms | 短文本常过，长文本间歇丢 |
| 逐字符、间隔 20 ms | 0/3 |
| 逐字符、间隔 30~60 ms | 各 3/3 |

该样本在 30 ms 和 60 ms 间隔分别通过三次；测试未测量接收端的事件合并过程。

**缓解**：

- **`type_text` 默认走剪贴板**：只有 3 个 UTF-16 码元以内才用物理输入。剪贴板
  通道只发一次 `Ctrl+V`，与文本长度无关；实测 8 类文本（ASCII / CJK / emoji /
  混合 / 123 字符长文本）全部精确匹配
- 物理输入通道仍保留并实测可用：逐字符间隔 30 ms，`typeverify` 探针守住它
- 模型侧纪律：输入后重新观察并核对文档文本（`includeDocumentText`）

**不做**：按目标进程名切换策略。剪贴板在所有目标上都是同一条路径，按进程
分流只会让行为不可预测。

## 19. loopback 录不到「静音」的音频

**证据**（本项目实测）：

- 端点没有播放任何内容时，`IAudioCaptureClient::GetNextPacketSize` 持续返回 0，
  录到的是 44 字节的空 WAV
- 播放一段 440 Hz 正弦波后同一段代码拿到 191084 字节、峰值 11999

**含义**：`start_audio_recording` 不会因为「没声音」而失败，该样本返回仅含文件头的 WAV 和 `silent: true`。调用方应检查采样数据与 `silent`。

**缓解**：回执带 `silent: boolean`；工具描述写明录的是整机混音。

**不做**：用静音检测推断用户的意图，或者自动延长/重试录制。录音的存在与否
由调用方决定，执行层只如实报告。

## 20. `shell:AppsFolder` 的 AUMID 与显示名的对应关系不稳定

**证据**（本项目实测）：225 个 `shell:AppsFolder` 条目里，多数 AUMID 形如
`Adobe.CreativeCloud`，也有形如 `{6D809377-...}\Adobe\Adobe Media Encoder 2025\...`
的 GUID 前缀形式。后者是 shell 为传统桌面快捷方式合成的标识，与 UWP 的 AUMID
命名规则不同。

**影响**：把 `id` 原样传给 `launch_app` 能启动，但不要假定它符合任何可解析的
格式——它是 shell 的私有标识。

**缓解**：`launch_app` 把标识整体交给 `ShellExecuteW`，由 shell 解析。

## 汇总

| 风险 | 影响首版 | 严重度 |
|---|---|---|
| 无真后台输入 | 是 | 高（产品承诺层面） |
| UIA SetValue 抢焦点 | 是 | 中 |
| 通道分裂 | 是 | 高 |
| 树性能/可读性 | 是 | 中 |
| 元素寻址失效 | 是 | 高（已设计缓解） |
| 高 DPI | 是 | 高（坐标误差） |
| Chromium a11y | 是 | 中 |
| UIPI | 是 | 低（可拒绝） |
| 最小化/锁屏 | 是 | 低（可拒绝） |
| 剪贴板恢复 | 是 | 中 |
| 签名 | 发布前 | 中 |
| 覆盖层设备丢失 | 是 | 低（独立进程 + 自动重建，已实测） |
| 输入监控失败 | 是 | 低（可拒绝） |
| 截图截到别的窗口 | 是 | 中（已缓解到可用） |
| 快速输入丢事件 | 是 | 中（模型侧核对） |
| loopback 静音录成空 WAV | 是 | 低（有 `silent` 标记） |
| shell AUMID 不透明 | 是 | 低（交给 shell 解析） |
| 系统光标抑制影响整个会话 | 是 | 中（独立子进程 + 父进程保活，残余风险是子进程被强杀） |
| 桌面级输入无窗口归属校验 | 是 | 中（截图引用 + 区域校验，残余风险是模型看图估错坐标） |
| 「当前 URL」读不到 | 是 | 中（读不到时放行，等于该窗口不受 URL 规则约束） |
| 启动校验挡不住已签名但不同源 | 否 | 低（签名只证明发布者，不证明这个程序该被操作） |
| macOS 全部 | 否 | — |

## 21. 系统光标抑制会影响整个登录会话

`SetSystemCursor` 在当前登录会话范围内替换系统光标；恢复前，隐藏效果仍对该会话生效。

**缓解**（已实现）：

- 抑制动作放在**独立子进程**里（`--system-cursor-manager` 自调用）。崩溃边界
  落在子进程上，而它的每条退出路径都执行复原。
- 子进程持有父进程句柄并等待它变 signaled。父进程一消失立刻复原再退出。
  这条路径已用「绕过 `Drop` 直接 `process::exit`」的 victim 进程实测。
- 复原用 `SystemParametersInfoW(SPI_SETCURSORS)`：从当前活动的 Windows 光标
  方案重新加载全部光标，一次调用完成。
- 单实例互斥体防止两个管理器争抢光标。

**残余风险**：子进程自己被强杀（任务管理器结束进程）时不会执行复原。此时
用户在「鼠标设置 → 指针」里重新应用一次方案即可恢复。

## 22. 桌面级坐标输入没有窗口归属校验

窗口级动作要求 `WindowFromPoint` 命中目标窗口。桌面模式允许跨窗口操作，只检查显示器范围、落点窗口和目标进程权限。

**坐标来源**：模型的 `x` / `y` 使用最近一次桌面截图的像素坐标。helper 根据该截图的尺寸、原点和屏幕范围换算并检查落点。协议的嵌套 `point` 表示物理屏幕坐标，可另指定 `screenshotId`。

**剩余风险**：坐标在图内并不能验证命中的是预期控件。动作后需读取界面确认结果。

## 23. 当前 URL 无法读取时跳过 URL 规则

浏览器 URL 从 UIA 树里的 `document`（`automation_id == "RootWebArea"`）的 `Value`
读，退回地址栏 `edit` 的 `Value`。两者都拿不到时返回 `None`，动作照常放行。

**已知条件**：页面尚未提交或控件未提供 URL 时，该项检查跳过。应用级策略仍然单独执行。

**缓解**：拒绝规则仍然生效于能读到 URL 的窗口，而实测的 Edge / Chrome 都能读到
（见 `implementation-status.md`）。需要更强保证时，用 `allowBrowserAndComputerUse:
false` 整体关掉浏览器——那条判据不依赖 URL。

**残余风险**：模型可以在一个读不到 URL 的浏览器窗口里访问被规则禁止的站点。

## 24. 程序签名与操作授权

`app_identity` 提供发布者信息；是否允许操作由策略判定。
用 `Microsoft Corporation` 签名的 `mshta.exe` 与用同一发布者签名的一个正常应用，
在校验里没有区别。

**缓解**：发布者字符串进回执（`signer`），由调用方与策略决定；`aumids.deny`
可以按路径精确排除。

**残余风险**：`signer` 为 `null`（未取得发布者）时没有任何发布者信息。
这类应用只能靠包仓库里的包身份（AUMID）来描述，而 AUMID 的来源是注册表，
可被管理员改。
