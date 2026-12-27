# CHANGELOG

## 2026-12-27 version:0.4.0

- bd16179: 新增加载页切换场景，隔离桌面评估调用原生亮度比较逻辑，记录等待是否提前结束及 DeepSeek 四组对照结果。
- e7af6e7: 桌面脚本观察补足最近一次输入后的 500 毫秒间隔，提供延迟和等待变化两种可选参数，显式等待可随任务取消。
- 8f37f53: 桌面主图过滤早于观察请求的帧，支持基于上张主图等待大范围变化。等待期间复用 WGC 会话，只编码最终画面，保留接管与中断处理。
- f842553: 补充 Windows Sky 全桌面截图时序的静态分析与复核方法，区分输入后等待、时间戳过滤和采集超时。

## 2026-12-26 version:0.3.1

- 4348f9b: 桌面输入遇到前台或键盘焦点变化、派发结果未知时停止当前脚本并回传新图，保留派发回执。同一回合可按新图继续操作。鼠标停稳后首次观察即可恢复操作，用户接管仍终止本回合控制。

## 2026-12-26 version:0.3.0

- 3872eb5: 在 eval/ 增加 12 个隔离桌面场景，使用 ChatLuna 的 DeepSeek 路由和 LivingFairy 工具建立基线并对照评估。复用原生目标比较逻辑，分别记录写入、读回、模型回复和资源开销，补充独立桌面上的真实应用验证结果。
- e0ed1d6: 桌面点击和开始拖动前核对落点附近的像素，目标变化时停止操作并回传新图。同一脚本先截图再点击时直接返回已有截图，脚本出错丢失截图后需重新观察。
- e0ed1d6: 脚本结果标记已派发的点击和按键，方便宿主提醒模型确认实际效果。
- 5bedccd: 按窗口与各个显示器的交集回读并合成一张截图，保持点击和标注的坐标一致。窗口超出可见屏幕或跨越显示空隙时拒绝截图。
- 0474170: 窗口、桌面及缩略图在回合内复用 D3D11 设备和显示器捕获对象，每次观察重新采集并关闭 WGC 会话和帧池。
- 5fefbd6: 修正静音包导致的录音时长偏差，按帧截断到录制上限。执行器读写帧失败时释放资源，以非零状态退出并保留错误原因。
- 430eb0f: 窗口截图和系统音频在管道中只传一份 Base64，由 `Session` 补全 Data URL。接收端按帧长分配缓冲区，分片直接写入对应位置。
- 39c8e7d: 为桌面及窗口脚本提供标注，增加只读引导、绘制回执、用户操作等待和操作后重新观察。
- b74fc54: 首次观察默认选择指针所在屏幕，附带其他屏幕的编号概览，支持按编号切屏和查看完整虚拟桌面。
- 80d82f1: 桌面输入复用目标进程权限及焦点检查，逐字输入时核对原生焦点，独立移动和拖动后核对指针位置。
- 02338b4: Windows 执行器按租约监控用户键鼠介入，校验观察版本、显示器布局及前台窗口，保留中断回执。运行时要求指针移动后独立观察，用户接管后停止当前回合。
- 5c4f318: 新增 `DesktopHelper`，支持在回合之间复用原生执行器。复用前重新加载本机策略，按回合管理监听器和桌面资源，清理失败、超时或通信异常时丢弃进程。
- 15f73ea: 针对 Codex App `26.1215.5372.0` 更新 CUA 分析与 API 文档：`@oai/sky@0.8.8`（macOS 回合结束请求、native pipe 按需启动、`pushIterable.d.ts`）、`@oai/cua@0.2.10`、`@oai/cua-repl@0.1.9`（`windows_desktop` 指令与浏览器文档拆分）、`@oai/browser-desktop@0.1.1`（`captchaGuidance` 能力、`browsingIssue` 与文档更新）、插件 `26.1215.41732` 与 Rust/Swift helper 0.8.8 哈希/布局核对。
- 15f73ea: 新增 Skydive Windows 客户端分析报告，记录 MSIX Application 入口与 `openai-skydive-taskbar.exe` 别名、`--open-skydive` 宿主路由、命名管道设置协议、Swift + WinUI 3 结构、`SkydiveRTC.dll` WebRTC 导出、屏幕/音频/输入管线、命令 DSL、SQLite/DPAPI 持久化与安全权限。
- 2c71ae0: 新增 `DesktopEnvironment` 供宿主在同一 Agent 的多个回合间复用 QuickJS 变量和函数，隔离各回合的本机会话、应用、窗口、观察和拖动句柄。
- 2127ed9: 桌面和窗口脚本在观察前补足最近一次操作后的 100 毫秒刷新间隔，跨调用复用计时，保持连续输入和拖动速度。
- 205eed2: 桌面脚本改用 `desktop.observe()` 自动输出尺寸和截图，移除 `get_screenshot()`、`nodeRepl.emitImage()`、临时文件和图片跨线程传输。统一点击、滚动、键盘输入及拖动接口，原有脚本需按 SDK 文档迁移。
- 779ee5f: 以当前 Codex App `26.1212.4238.0` 的 `@oai/sky@0.8.6`、`@oai/cua@0.2.9`、`@oai/browser-desktop@0.1.1` 及 Rust/Swift helper 二进制为准，重写通用 CU 包架构、API、浏览器、helper、操作协议、覆盖层与传输协议分析文档，删除基于旧版 `0.7.17` 的 `sky-*` 文档并更新全部引用。
- 779ee5f: 记录当前 JS 包、宿主主进程 bundle 与 `node_repl.exe` 内嵌内核的源码还原位置、`nodeRepl` 基础与信任扩展接口及内嵌消息类型。
- 779ee5f: 按原工程目录结构重建 Rust/Swift helper 可读等价源码树（`tmp/codex-cu/reconstructed-src/rust-helper` 32 个源文件、`swift-helper` 26 个源文件），附 RVA/字符串证据索引与未决点标注。
- 779ee5f: 记录 Skydive macOS 客户端的包结构、宿主集成、WebRTC 双工协议、命令 DSL、安全与持久化分析报告。
- 1c47604: 回合空闲超时测试改用向前推进的时间点验证五分钟边界，修复 Windows CI 中倒减单调时钟导致的下溢。

## 2026-11-28 version:0.2.1

- 33c106c: 自动发布时向 npm 传入本地 tarball 的绝对路径，避免相对路径被解析为 GitHub 仓库名。

## 2026-11-28 version:0.2.0

- 1538f08: 移除 `@lunacua/core/chatluna`；独立的 `@lunacua/core/runtime` 提供窗口和桌面脚本执行，返回文本与原始图片，由宿主管理授权、回合和展示。ChatLuna 用户改由 LivingFairy 注册工具。
- 1538f08: SDK 的安装、构建、测试与发布只使用公开依赖；移除 CI 的私有模板检出和访问凭据，发布前后均用安装包的 QuickJS 运行时只读枚举窗口。

## 2026-11-28 version:0.1.0

- 0e0743a: 新增统一版本更新命令和 GitHub Actions 发布流程。推送 main 的版本变更后，在 Windows 验证两个 npm 包，通过 OIDC 依次发布平台包和 SDK，并从公开 registry 验证安装与执行器握手。

- 15c478c: 两个 npm 包随附项目 MIT 许可证。Windows 平台包另附锁定依赖与 Rust 标准库的许可声明，并映射二进制中的本机源码路径；记录 npm 公开发布、安装验收和完整性核对流程。
- 15c478c: 独立 SDK 的 `computer_windows` 可启动应用，工具元数据改为写操作、串行执行并声明操作风险。

- 15c478c: 重写项目安装、接入和打包指南，补全仓库结构；按当前接口修订 SDK 工具说明，并区分设计稿、历史实测与已实现的平台能力。研究脚本改由调用方提供二进制路径。

- fb1b98b: 窗口和桌面截图改用 ChatLuna 原生的 `providerOptions.openai.imageDetail` 声明原图精度，移除对顶层 `imageDetail` 补丁的依赖。
- 8f3cf21: 对齐 Sky 的窗口观察、单步操作和刷新提示；桌面截图函数在回合内复用并输出原图宽高，明确左上原点和像素坐标范围。
- 328bb01: `computer_run` 两种模式均返回原始尺寸并请求 `original` 图像精度；由宿主统一选择隐藏、系统或醒目光标。醒目标记的箭尖对应点击热点，提示词要求按目标中心选点并核对结果。
- 328bb01: 清理截图和适配器：在截图缓冲区绘制光标，按实际 JPEG 大小写入可增长的流；统一截图参数校验、光标配置和 SDK 动作签名。
- 328bb01: 修复覆盖层逐帧泄漏绘图上下文和重建窗口后退出的问题；覆盖层自行重绘，删除 helper 中未使用的状态重发缓存。
- 328bb01: 修复 Alt/Option 组合键；精简连续虚拟键码的解析，修正光标探针的单色调色板，删除失效的旧协议探针及未使用的 Windows 依赖。
- fba872b: ChatLuna 按宿主配置提供互斥的窗口与全桌面接口及提示词。默认窗口模式从应用目录选择目标、复用已有窗口或启动后按原 ID 取窗；`win.observe()` 自动返回截图，`show(view)` 仅输出文本。
- fba872b: Windows helper 合并目录来源并过滤无可执行路径且无窗口的项目，将应用与同一次枚举的窗口关联。启动前核对观察时的前台，AppsFolder 快捷方式保留参数，可执行文件按已核验的绝对路径启动。

- c0f7da2: 对齐 Sky 的 Windows 全桌面输入与操作说明：模型直接使用最新截图像素，helper 统一映射屏幕位置并拒绝越界坐标和非法点击次数；保留 SDK 物理坐标调用。移除 `computer.showDesktop()`、`Session.showDesktop()`、`shell_show` 及对应能力声明。全桌面提示词按实际画面指导操作，窗口模式单独说明。

- 62fd341: 对齐 Sky 的 Windows 拖动与截图规则：移除脚本调用和 Promise 任务计数上限，逐点派发拖动、合并连续相同回执；拖动出错时只释放对应手势。键盘输入可先于首次截图，坐标操作需要截图；刷新失败后须重新截图。按桌面方法设置请求超时，取消成功后可在同一回合继续操作。

- 2fc1618: ChatLuna 的 Windows 全桌面接口按显示器布局截图，支持按画面点击、按键、输入、粘贴、滚动和连续拖动；移除 Explorer 图标枚举和快捷方式解析。取消和物理 Esc 会停止在途输入并释放按键；回合清理报错后，下一回合仍可取得桌面。已用本机画图完成爱心绘制。

- 64438ed: ChatLuna 统一由 `tool:computer_run` 授权，移除工具内部按应用和动作再次询问的流程。保留管理员显式禁止规则；策略文件读取或解析失败时中止启动并返回原因。已在前台的窗口跳过重复激活。

- 64438ed: 更新 `computer_run` 的模型操作规范：先观察选定目标，在同一次调用内执行一次动作并返回新画面；跨窗后按已核验的前台 ID 观察目标，只需打开应用时以交接回执结束。

- 1c54a15: Windows 的 `computer_run` 支持显示桌面、观察并双击 Explorer 图标，以及在启动器面板内点击后核验目标前台。可见的工具窗口纳入枚举，隐藏面板不接收输入。窗口枚举与激活统一使用 Explorer 桌面身份，无法确定前台时保持只读。应用访问接入 ChatLuna 审批，单次许可绑定原操作。

- 1c54a15: 修正 Chrome 空编辑框的 UIA 文本范围导致首字符后误停的问题。新增 Windows 双窗口业务探针，通过打包的 helper 验证逐票登记、草稿合计与零发送。

- ef57e19: 新增 `@lunacua/win32-x64`，打包同目录的 helper 与覆盖层。核心包清理旧编译产物后打包，通过同版本可选依赖定位后端；安装探针通过 helper 验证握手、窗口枚举与覆盖层启停。

- e2d14fd: Windows 的 `computer_run` 新增窗口文字输入、按键、滚动和拖动。键盘输入核对控件及选区，指针动作绑定截图；键盘目标变化或投递不确定时，本回合保留读回并停止写入。增加协议回归测试与专用窗口验收探针。
- e2d14fd: 统一 Windows 的 Unicode、组合键投递和部分投递后的抬键处理；拖动预检逐点检查命中窗口，实际移动和松键前复核权限及窗口几何。收到回合结束或中断帧时撤销此前窗口动作的后续输入。

- fc7645c: ChatLuna 改为按回合持有的 `computer_run`。使用 QuickJS 保存窗口变量，按需返回树与图像；Windows helper 按交互会话独占桌面，切窗前检查预期前台。补充跨进程争用、取消与双窗口读回测试。
- fc7645c: 统一回合与桌面租约的释放，原生超时同步撤销 JS 上下文；修复取消监听、后台截图误判和光标子进程清理。工具失败保留点击回执与数字错误码。

- 5b3fda3: 升级窗口点击协议到 2，新增窗口与观察 SDK；Windows 校验前台、控件身份及截图映射，投递后旧观察失效。区分投递前拒绝和回执丢失，增加协议样例、故障注入测试与专用桌面验收探针。
- 5b3fda3: 窗口观察按请求返回树或图像，写入新观察时替换旧记录；回合结束拒绝窗口操作，中断或父进程退出时仅释放执行器仍按住的鼠标键。

- a270a90: 建立 Git 初始基线，纳入 Rust 与 TypeScript 源码、开发探针、Computer Use 改造设计和双窗口验收夹具；排除构建产物与本地索引。

- a270a90: 实现 `lunacua-native` 原生能力层：窗口枚举与噪声过滤、DPI 感知、
  完整性级别检查、UIA 树遍历与格式化、`SendInput` 输入派发、键盘别名解析、
  WGC 截图、元素注册表、界面改动检测、动作阶梯、应用目录与启动
- a270a90: 实现 `lunacua-helper` 执行器进程：u32 LE 帧 + JSON-RPC 2.0 传输、
  33 个方法、错误码映射、派发事件通知、父进程监视、退出时释放物理状态
- a270a90: 实现 `@lunacua/core` TypeScript 侧：传输、会话、服务（串行化与
  生命周期）、十个 ChatLuna 工具定义
- a270a90: 反汇编补完：树压缩参数、用户输入检测机制、元素寻址校验
- a270a90: 记录实现阶段实测到的九类平台行为（代理对事件顺序、WIC 质量取值、
  JPEG 像素格式协商、`ShowWindow` 恢复限制、焦点窃取绕过、`TextPattern`
  持有者、显示器级截图的覆盖问题等）
- a270a90: 补完音频录制：WASAPI loopback → 线性插值重采样 → 24 kHz / 16 位 /
  双声道 WAV，含 `start_audio_recording` / `stop_audio_recording` 与
  `computer_audio` 工具；端点无播放时不产生数据包的行为已实测记录
- a270a90: 补完应用目录：`shell:AppsFolder` 枚举（AUMID + 显示名）与
  `App Paths`、已运行进程三源合并；修正 `App Paths` 默认值读取（值为空串名，
  非 `Default`）
- a270a90: 补完截图几何：`originX`/`originY`/`width`/`height` 与
  `sourceWidth`/`sourceHeight`，以及 `capture_desktop` 整桌面截图与
  `computer_desktop` 工具
- a270a90: 补完 `screenshotId` 绑定（坐标必须来自产生它的那次观察）、
  任意量滚动（`scrollX`/`scrollY` 百分比）、`selectedElements` 选区元素
- a270a90: 修正 `selectedElements` 来源：`TextPattern` 之外补
  `SelectionItemPattern` 路径，WinForms `ListBox` 这类多选控件只有后者
- a270a90: 修正 WinUI 文本输入：实测逐字符间隔 30 ms 才稳定（20 ms 时 0/3，
  30~60 ms 时各 3/3），因此 action 层 `type_text` 默认走剪贴板，只有 ≤3 个
  UTF-16 码元才走物理输入；代理对独占一次投递
- a270a90: 修正元素点击的坐标复核：`WindowFromPoint` 按进程判定，修复打包应用
  （Windows Terminal 等）因外壳窗口不同而误报「点不在目标窗口」
- a270a90: 按反汇编结果重写树压缩：子节点 <=100 直接产出，101~498 且父节点有
  边界框时先剔除被父矩形整体包住的包装容器，>=499 整层折叠并报总数
- a270a90: 反汇编闭合三处旧缺口：已知元素集合的键是 RuntimeId（SipHash 哈希）、
  子节点 101 阈值是子节点多时先做边界框去重的开关、`CaptureCache` 无时间过期
  且仅在取帧失败时整条重建
- a270a90: 实现系统光标抑制：`--system-cursor-manager` 自调用子进程、命名事件
  协议（`suppress` / `restore` / `shutdown` / `ready` / `ack`）、空白光标替换
  14 个 `OCR_*`、`SPI_SETCURSORS` 复原、父进程句柄保活、单实例互斥体、
  `WM_DISPLAYCHANGE` / `WM_POWERBROADCAST` 后重新抑制；新增
  `suppress_system_cursor` / `restore_system_cursor` 与 `computer_pointer` 工具
- a270a90: 实现覆盖层：新 crate `lunacua-overlay`，DirectComposition 自绘光标 +
  点击波纹 + 状态条，`WDA_EXCLUDEFROMCAPTURE` 从截图排除自己，设备丢失重建与
  WARP 回退；helper 侧 `Overlay` 控制端与 `start_overlay` / `stop_overlay` /
  `overlay_cursor` / `overlay_pill` 方法；新增 `computer_overlay` 工具
- a270a90: 补完 `UserAssist` 使用统计：ROT13 值名解码、72/16 字节两种值格式、
  FILETIME → Unix 秒、AUMID 与路径双向匹配、`UEME_*` 内部计数键过滤；
  `AppEntry` 增加 `useCount` / `lastUsedUnix`，目录按使用频率排序
- a270a90: 补完桌面级坐标输入：`desktop_click` / `desktop_move` /
  `desktop_scroll` / `desktop_drag`；前置条件做成硬约束（`screenshotId` 必填、
  须来自最近 8 张桌面截图、坐标须落在截图覆盖区域内）；`computer_desktop`
  扩展为可执行动作的工具
- a270a90: 修正 `IDCompositionSurface` 的绘制收尾：返回的 D2D 上下文不能调
  `EndDraw`，否则设备进入 `D2DERR_WRONG_STATE` (0x88990001) 且第三帧起全部
  失败；同一 surface 用 `surface.EndDraw` 收尾可连续画任意多帧
- a270a90: 修正 `Error::Unsupported` 的语义重载：内部组件失败改用新的
  `Error::Internal`（HTTP 映射 -32603），不再被报成「本系统不支持该能力」
- a270a90: 修正覆盖层命令的 serde 字段命名（`rename_all` 只作用于变体名，
  结构体变体字段需 `rename_all_fields`）

- a270a90: 实现包仓库直读（`win/packages.rs`）：枚举
  `AppModel\Repository\Packages` 与 `AppxAllUserStore\Applications`，用
  `IAppxFactory` 解析 `AppxManifest.xml`（注册表的 App ID 子键不完整，本机
  186 个包里 58 个有清单声明却没有子键），AUMID 按**包族名**构造，显示名经
  `SHLoadIndirectString` 解析；`aumid_of_pid` 把运行中的窗口映射到 AUMID；
  启动走 `IApplicationActivationManager::ActivateApplication`
- a270a90: 实现可执行文件身份校验（`win/app_identity.rs`）：版本资源
  `ProductName` / `FileVersion` 与 Authenticode 签名主体。签名支持**内嵌**与
  **catalog** 两种形态——`notepad.exe`、`calc.exe` 与全部 `WindowsApps` 应用
  的可执行文件本身不带签名，只做内嵌签名会把整个系统应用集判成未签名
- a270a90: 实现应用分类词典（`win/classify.rs`）：终端 / 密码管理器 / 安全
  软件 / 浏览器四类，精确匹配而非子串（`st` 是终端，子串匹配会让 `notepad`
  命中）；风险等级只有 `low` / `high` 两档，密码管理器与安全软件为 `high`
- a270a90: 实现浏览器 URL 策略（`win/url_policy.rs`）：`scheme`/`host`/`port`/
  `path` 四段规则，拒绝优先，`*.example.com` 通配；当前 URL 从
  `document`（`RootWebArea`）的 `Value` 读，退回地址栏 `edit` 的 `Value`
- a270a90: 实现访问策略与审批（`win/policy.rs`、`win/session.rs`）：
  `enabled` / `defaultAppAccess` / `aumids.allow·deny` /
  `allowBrowserAndComputerUse` / `allowPersistentApproval` /
  `browserUrlPolicy`，键名与判定顺序对齐 Sky 的 `policy/managed.rs`；
  鉴权层用**审批票据**（`persistent` / `once`）代替 auth token；回合用
  `turn.start` / `turn.end` + 5 分钟空闲超时代替 Codex 的 `notify` 钩子
- a270a90: 策略接入协议：新增 `policy.get` / `policy.set` / `policy.approve` /
  `turn.start` / `turn.end` 五个方法（共 38 个）；每个动作在派发前判定，拒绝
  返回 `-32011`，需要审批返回 `-32012` 并在 `error.data.approvalRequest` 里
  给出应用标识、显示名、风险与分类；浏览器观察回执新增 `url`
- a270a90: 新增 `computer_policy` 工具（共 11 个）；`computer_windows` 的启动
  回执改为返回身份（`productName` / `version` / `signer`）
- a270a90: 修正 `GetFileVersionInfo` 的翻译表读取：`\VarFileInfo\Translation`
  里的键与字符串表的实际键不一致（Paint 是 `0000 04b0` → `040904B0`，
  Calculator 是 `0000 04b0` → `000004B0`），两种都要试
- a270a90: 修正 `SHLoadIndirectString` 的间接字符串语法：花括号要包住
  「包全名 + 资源 URI」整体，缺外层 `}` 返回 `E_FAIL`
- a270a90: 核对随桌面应用发布的 `@oai/sky` 构建产物（`types/Desktop.d.ts`、
  `targets/windows/desktop_client.js`、`bin/windows/swift/x64/` 的 helper 与
  `docs/skills/oai_sky_lib/windows-desktop/api.md`），据此补齐全桌面会话：
  `desktop_mouse_down` / `desktop_mouse_up` / `desktop_type_text` /
  `desktop_press_key` / `desktop_paste` / `desktop_cancel` / `desktop_close`
  七个方法，helper 方法总数 38 → 45
- a270a90: `desktop_drag` 从单段 `from`/`to` 改为 Sky 的 `path: Point[]`
  （至少两点，首点按下、逐点移动、末点抬起）；`drag_handle()` 按真实结构做成
  客户端状态机，由 `drag_start` / `drag_move` / `drag_end` 三个动作驱动，
  helper 只保留鼠标原语
- a270a90: 桌面输入的前置检查对齐 Sky：缺截图时的原文改为
  `Take a new desktop screenshot before sending input`，越界改为
  `(<x>, <y>) is outside screenshot bounds`；`screenshotId` 省略时使用最近一张
  截图（Sky 客户端只维护布尔条件），给了则必须命中保留集
- a270a90: `MouseButton` 接受 `l` / `r` / `m` 单字母别名；`clickCount` 限定
  1..3；桌面滚动参数改用 Sky 的 `deltaX` / `deltaY`（120 为一格），旧名仍接受
- a270a90: `computer_desktop` 工具补齐 `drag_start` / `drag_move` / `drag_end` /
  `type` / `paste` / `key` 六个动作，参数由 `from`/`to` 改为 `path`
- a270a90: 从 window2 helper 的「拼接串 + 指针/长度对」表逐条解码出四份应用分类
  词表，替换早先按拼接串人工切分的版本：终端 32 条（修正 `conemu c`→`conemuc`、
  `termpro`→`ttermpro`，补 `powershell`，删 Windows 侧不存在的 `st`）、密码管理器
  19 条、安全软件 104 条（原先只有 37 条近似项）、浏览器 6 条
- a270a90: 新增应用发现排除名单（`WindowsDiscoveryExclusionPolicy`，15 个外壳宿主
  进程），在「已运行进程」这一来源里过滤 `ApplicationFrameHost` / `RuntimeBroker` /
  `TextInputHost` 等；与「不能操作」黑名单分开，后者仍只有 `lockapp` /
  `applicationframehost` / `_proxy`
- a270a90: 应用目录新增两条来源：`%LOCALAPPDATA%\Microsoft\WindowsApps` 的执行别名
  （`wt`、`mspaint`、`notepad`、`winget` 只在这里出现）与三份 `Uninstall` 视图的
  `DisplayIcon`；后者用 `UninstallString` 比对剔除卸载器与安装器（本机 51 条中
  剔除 27 条）。目录总数 435 → 463
- a270a90: 修正 `UninstallString` 解析：不带引号但路径含空格的形态（GBT 系列）
  按「从长到短找第一个绝对路径且以 `.exe` 结尾的前缀」处理，不用空格切分
- a270a90: 新增 `@lunacua/core/chatluna` 子路径作为 ChatLuna 适配层：把工具定义
  的 JSON Schema 翻译成 schemastery `Schema`（`enum`→`Schema.union`、
  `integer`→`Schema.natural`、未列入 `required` 的字段加 `optional()`、自由形态
  对象退化为 `Schema.dict(Schema.any())`），把 `TextResult` / `ContentResult`
  摊成 ChatLuna 的返回值，并把带图片的结果经 `render.result` 转成
  `{kind:'generic', content:[fileBlock]}`，模型因此能直接看到截图
- a270a90: `@chatluna/tool` 与 `@chatluna/schema` 声明为 optional peer 依赖并放进
  `peerDependenciesMeta`；只用协议层的宿主 `import '@lunacua/core'` 不会加载适配层
- a270a90: 新增 `tsconfig.build.json` 与 `npm run build`，产物输出到 `lib/`；
  `exports` 指向 `lib/`，`files` 只发布 `lib`。`moduleResolution` 用 `Bundler`
  而不是 `NodeNext`：`@chatluna/tool` 的 `lib/index.d.ts` 里 `export * from './types'`
  缺少扩展名，`NodeNext` 下这些再导出会被 `skipLibCheck` 静默吞掉
- a270a90: 适配层声明 `inject: ['tools']`，并在 `ctx.effect` 里回收 helper 进程。
  `inject` 只在经过 `ctx.plugin` 时生效，直接调用 `apply` 会在工具服务未就绪时
  立刻抛错；LivingFairy 因此改为 `ctx.plugin(ComputerUse, config.computer)`
- a270a90: 派发事件经 Cordis 事件 `lunacua/dispatch` 发出（`declare module 'cordis'`
  扩展 `Events`），桌宠据此渲染光标动作
- a270a90: 修正 `locate.ts` 的包根定位：源码在 `src/`、产物在 `lib/`，两处相对
  `target/release/lunacua-helper.exe` 的层级不同，按当前目录名是否为 `lib` 判断
- a270a90: 修正适配层的权限映射：原先只传权限名，丢了 `risk`，`computer_policy` /
  `computer_desktop` 的 `dangerous` 与文档表格不一致；改为传 `ToolPermissionSpec`
  函数形态，并给这两个工具补上 `risk: 'dangerous'`
- a270a90: `service.ts` 与 `tools.ts` 的包内类型引用由自引用（`from '@lunacua/core'`、
  `import('@lunacua/core').X`）改为相对导入。自引用依赖 `exports` 自解析到 `lib/`，
  使包内模块反向依赖自己的发布产物
- a270a90: 修正文档里的工具数量：实际是十个（`api-surface.md` 的编号从 10 跳到 12、
  多处写作「十一个工具」）
- a270a90: 更新 `architecture.md` 的过期段落：展示总线那节原写作「本期不实现」，
  现已实现为 `onDispatch` / `lunacua/dispatch` 与独立进程 `lunacua-overlay.exe`；
  「待定」里已裁决的两条（展示层独立进程、保留全桌面会话）改为结论记录
