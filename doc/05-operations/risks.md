# 风险清单

按「别人做了很久才做对」排序。每条给证据与缓解。

## 1. macOS 后台输入基本不成立

**证据**：

- ZCode 真机记录 `foreground_required` 7 次调用失败 6 次——用户一动鼠标就崩
- `NSOpenPanel` 直接忽略窗口级键盘事件
- cua-driver 注释承认 `background` 只在 Linux 生效

**缓解**：不承诺「不抢焦点」。显式建模 `foregroundRequired` 并有 `activate` 升级路径。

**当前不影响**：首版只做 Windows。

## 2. Windows 也没有真后台输入

**证据**（本项目实测）：

- `SendInput` 无 target 概念，只进焦点窗口（A/B 双窗口实测）
- 非前台进程调 `SetForegroundWindow` 返回 `False`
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

与「UIA 不激活窗口」的直觉相反。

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
- 学 ZCode：拒绝而不是假装成功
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
- 树为空时强制走截图 + OCR（本机 Windows OCR 可用）

## 6. 元素寻址失效（stale index）

**证据**：

- 三家都做了 `state_id + node_id + index` + 拒绝 stale
- ZCode 记录「stale native token」现场事故
- Sky 的 `element_index` 有**三重运行时校验**（runtime ID / 进程 / 父节点），元素被销毁时会硬失败并给出明确文案

**Sky 缺的那一环**：三重校验保证「元素还是那个元素」，**不保证「你基于的观察仍然有效」**。典型场景：列表滚动后，同一个按钮的 RuntimeId 与父节点都没变，但它现在对应的是另一行数据。校验通过，点击也成功，结果却是错的。

**缓解**：

- 每个观察发不可猜测的 `observationId`，把「基于哪次观察」变成可校验参数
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

## 8. Chromium / Electron 无障碍默认关闭

**证据**（本项目实测）：

- VS Code 13 节点、QQ 2 节点
- 被探过的 Edge 窗口从 37 涨到 191 节点

**缓解**：

- 首次访问前发 `WM_GETOBJECT`（`UiaRootObjectId = -25`）
- 或对浏览器直接走 CDP
- 不可用时降级截图 + OCR

## 9. UIPI / 管理员窗口

**证据**：

- Sky 文案承认：`Accessibility is limited because the target window has higher Windows integrity`
- ZCode 明说高完整性 UIPI **未真实测试**

**缓解**：

- 启动时比较完整性级别并**提前拒绝**（`-32007`）
- 提供可选「提权 helper」但默认关闭
- 不试图用提权绕过——会破坏 UAC 体验且被 AV 标记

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

**当前影响**：首版 Windows 若不分发签名 exe，会触发 SmartScreen 警告。开发阶段可接受，发布前必须处理。

## 13. 构建矩阵缺 Mac

**证据**（本项目核实）：

- rustup 只有 `x86_64-pc-windows-msvc`
- 无 apple target、无 macOS SDK

**缓解**：现在就接 macOS CI runner（GitHub Actions `macos-14`），否则 macOS 永远停留在设计阶段。

**当前不影响**：首版只做 Windows。

## 14. 覆盖层设备丢失

**证据**（本项目从二进制读出）：

- Sky 有大量防御性重建逻辑：`_cursor overlay rendering operation failed after likely device loss; recreating overlay window`
- `recreate cursor overlay window after`
- `timed out waiting for stale cursor overlay process`

**推断**：D3D 设备丢失在实际使用中足够频繁，值得专门处理。

**缓解**（已实现）：

- 覆盖层是**独立进程**（`crates/lunacua-overlay`）。它崩溃不拖累输入能力。
- 绘制失败时销毁窗口、重建整条链（D3D → D2D → DComp → 窗口），然后重画；
  硬件链失败过一次就固定走 WARP。
- 重建后向上发 `event.recreated`，helper 重发最近一帧状态。
- `LUNA_CUA_CURSOR_FORCE_WARP=1` 强制软件渲染（对 Sky 的
  `CODEX_CUA_CURSOR_FORCE_WARP`）。

**实现中实测到的一条陷阱**：`IDCompositionSurface::BeginDraw` 返回的
D2D 上下文**不能**调 `EndDraw`——这一帧要用 `surface.EndDraw` 收尾。多调一次
`dc.EndDraw` 会让设备进入 `D2DERR_WRONG_STATE` (0x88990001)，第三帧起
全部失败。同一 surface 上用 `surface.EndDraw` 收尾可以连续画任意多帧。

## 15. 输入监控失效

**证据**（本项目从二进制读出）：

- Sky 有 `user input monitor unavailable; guarded input cannot continue`
- 该监控走 UIA 事件订阅（`src\accessibility\monitor.rs`），不是全局输入钩子

**含义**：UIA 事件订阅建立失败时，Sky **拒绝输入**而不是假装没事。

**缓解**：同样策略。`-32010` 或类似错误码，明确拒绝。

## 16. 界面改动检测的覆盖面有限

**依据**（反汇编确证）：Sky 的检测是「当前元素集合 vs 上次观察记录的集合」比对，不是事件监听。

**后果**：用户在同一元素内改动内容（在已打开的表单里改输入框的值、在编辑器里输入文字）不产生新元素，**检测不到**。这在「bot 正要在输入框里写东西，用户同时也在写」的场景下正是最危险的。

**再一层**：如果目标应用不暴露完整无障碍树（Chromium 默认关闭、自绘界面），集合本身就不完整，检测退化成「检测不到任何变化」。

**缓解**：

- 检测范围从「元素集合」扩展到「元素集合 + 已知元素的 Value/Name 快照」
- 记录观察时刻的 `GetForegroundWindow`，动作前复核前台窗口未变
- 无障碍树节点数低于阈值时，判定为「检测能力不足」，对写操作按降级处理而非放行

## 17. 截图是显示器级捕获，后台窗口会截到别的内容

**证据**（本项目实测）：

- WGC 只有 `CreateForMonitor` 一条路（Sky 也一样，`CreateForWindow` 在它的二进制里出现 0 次）
- 抓整块显示器再按窗口矩形裁剪
- 三个窗口逐个截图，两个未在前台的 Notepad 截出来的是覆盖在上面的 Minecraft 画面

**后果**：`includeScreenshot: true` 时拿到的可能不是目标窗口，而是「屏幕上那个位置当前显示的东西」。模型据此判断会得出错误结论。

**缓解**（已实现）：

- 截图前先 `activate` 目标窗口，并让 WGC 丢弃旧会话重建（焦点切换后新的一帧要等合成器推进）
- 回执里带 `screenshotWarning`，说明「为了截图激活了目标窗口」
- 截图失败不中断观察，只标 `degraded`，树仍然可用

**残留**：目标窗口被另一个 always-on-top 窗口部分覆盖时，裁出来的区域里那块仍是别的窗口。

## 18. 快速连续输入会被目标应用的文本管线丢事件

**证据**（本项目实测）：

- Win32 `EDIT` 控件（Win+R 对话框）单次 `SendInput` 74 字符：100% 正确
- Notepad 的 WinUI 文本框：单次 11 字符出现 `hello oorld`（丢 `w`）、`hello ddddd`
- 同一文本改走剪贴板粘贴：`hello world` 正确，但连续多轮里仍有间歇失败

**原因**：`SendInput` 把事件一次性塞进系统输入队列，接收方按自己的节奏消费。WinUI 的文本管线是异步的（跨进程、跨线程、有合成步骤），事件到达速度超过它的处理速度时会被合并或丢弃。Win32 `EDIT` 是同步的，所以没有这个问题。

**本机复测（2026-11-22，记事本 WinUI，用 `TextPattern` 文档文本校验）**：

| 方式 | 20 字符的结果 |
|---|---|
| 一次 `SendInput` 发完 | 前 10 个到达，其余折叠成末字符重复 |
| 每批 2 个、间隔 20 ms | 短文本常过，长文本间歇丢 |
| 逐字符、间隔 20 ms | 0/3 |
| 逐字符、间隔 30~60 ms | 各 3/3 |

机制：WinUI 把同一输入帧内的重复按键事件合并成「按住不放」，后续 down 被
吞、keyup 只投递一次。30 ms 是它的输入合并窗口与本机合成节拍的实测边界。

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

**含义**：`start_audio_recording` 不会因为「没声音」而失败，它会安静地录出一段
静音。调用方必须看 `silent` 字段，不能把「没有报错」当成「录到了东西」。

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
| 高 DPI | 是 | 高（必踩） |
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

`SetSystemCursor` 改的是**当前登录会话的全部系统光标**，不是某个窗口的光标。
helper 崩溃而不复原，用户就再也看不到鼠标指针。

**缓解**（已实现）：

- 抑制动作放在**独立子进程**里（`--system-cursor-manager` 自调用）。崩溃边界
  落在子进程上，而它的每条退出路径都执行复原。
- 子进程持有父进程句柄并等待它变 signaled。父进程一消失立刻复原再退出。
  这条路径已用「绕过 `Drop` 直接 `process::exit`」的 victim 进程实测。
- 复原用 `SystemParametersInfoW(SPI_SETCURSORS)`：从当前活动的 Windows 光标
  方案重新加载全部光标，一次调用完成。
- 单实例互斥体防止两个管理器争抢光标。

**残余风险**：子进程自己被强杀（任务管理器结束进程）时不会执行复原。此时
用户在「鼠标设置 → 指针」里重新应用一次方案即可恢复。这是 `SetSystemCursor`
的固有代价，加一层 watchdog 只是把同一个风险推给 watchdog 自己。

## 22. 桌面级坐标输入没有窗口归属校验

窗口级动作能把点交给 `WindowFromPoint`，确认「这个点属于目标窗口」。全桌面
动作没有目标窗口，这层校验不存在。

**缓解**（已实现）：把「必须先截图」做成硬约束——`screenshotId` 必填、必须来自
最近 8 张桌面截图、坐标必须落在该截图覆盖的屏幕区域内。这三条保证模型用的
坐标系与当前屏幕是同一套，且点没有超出它看到的那张图。

**残余风险**：模型可以截一张图之后，凭想象给出图内的任意坐标。这与「看错了」
是同一种失败，无法用校验消除——只能靠模型自己重新观察。


## 23. 「当前 URL」读不到时 URL 策略形同不存在

浏览器 URL 从 UIA 树里的 `document`（`automation_id == "RootWebArea"`）的 `Value`
读，退回地址栏 `edit` 的 `Value`。两者都拿不到时返回 `None`，动作照常放行。

**为什么不拒绝**：拒绝读不到 URL 的浏览器会让它完全不可操作，而读不到的原因
常常与风险无关——Firefox 的地址栏名称是 `Search with Google or enter address`，
不含「地址」也不含 `address`；某些 Chromium 版本在页面尚未提交时 `RootWebArea`
的 `Value` 为空。

**缓解**：拒绝规则仍然生效于能读到 URL 的窗口，而实测的 Edge / Chrome 都能读到
（见 `implementation-status.md`）。需要更强保证时，用 `allowBrowserAndComputerUse:
false` 整体关掉浏览器——那条判据不依赖 URL。

**残余风险**：模型可以在一个读不到 URL 的浏览器窗口里访问被规则禁止的站点。

## 24. 启动校验挡不住「签名有效但不同源」

`app_identity` 回答的是「这个文件是谁发布的」，不是「这个文件该不该被操作」。
用 `Microsoft Corporation` 签名的 `mshta.exe` 与用同一发布者签名的一个正常应用，
在校验里没有区别。

**缓解**：发布者字符串进回执（`signer`），由调用方与策略决定；`aumids.deny`
可以按路径精确排除。策略层是唯一有足够信息做这个判断的地方——helper 不知道
用户想让模型做什么。

**残余风险**：`signer` 为 `null`（未签名，打包应用常见）时没有任何发布者信息。
这类应用只能靠包仓库里的包身份（AUMID）来描述，而 AUMID 的来源是注册表，
可被管理员改。
