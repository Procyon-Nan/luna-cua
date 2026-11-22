# luna-cua 实现状态

最后核对：2026-11-23

当前 ChatLuna 工具为 `computer_run`。Windows 的独占、持久 JS 和点击链路见[改造清单](../02-design/luna-cua-rework.md)；下列记录保留当时版本与探针的验证条件。

## Windows x64 分发验收

在仓库外的新 npm 项目中仅指定核心包 tarball，以本地 registry 提供平台包元数据。禁用安装脚本后，npm 按可选依赖安装了与本次打包 SHA-512 一致的 `@lunacua/win32-x64@0.1.0`。未设置 helper 路径或 NODE_PATH，安装目录内的 helper 返回协议 2、桌面独占和观察绑定动作能力，并枚举到 5 个窗口。通过 SDK 启动覆盖层、取得就绪后的子进程 PID，停止后确认该进程已退出。未向桌面投递输入。[复验入口](../../scripts/probe-installed.mjs)。

## 历史构建记录（2026-11-22）

```
cargo build --release                            # 无警告
cargo clippy --workspace --all-targets           # 无警告
cargo test --workspace                           # 92 个单元测试通过
cd packages/core && npx tsc --noEmit             # 无错误
cd packages/core && npm run build                # 产出 lib/
```

产物：`target/release/lunacua-helper.exe`（1000 KB）与 `lunacua-overlay.exe`（314 KB），均 `strip` + `lto`；`packages/core/lib/` 是 `@lunacua/core` 的发包入口。

本机的 ChatLuna 工作区里，`packages/core/node_modules/@chatluna/*` 与 `cordis`、
`schemastery`，以及 LivingFairy 的 `node_modules/@lunacua/core`，都是手工建的符号
链接，**只为类型检查与实际运行提供解析路径**，不是 `package.json` 声明的依赖。
当前 Windows 的安装包和验收记录见上节。

`tsc` 用 `moduleResolution: Bundler` 而不是 `NodeNext`：`@chatluna/tool` 的
`lib/index.d.ts` 里 `export * from './types'` 没有扩展名，`NodeNext` 下这些再导出
会被 `skipLibCheck` 静默吞掉，表现为「`@chatluna/tool` 没有导出 `ToolCallContext`」。

## 端到端验证记录

全部在本机真实桌面运行，不是模拟。

### 窗口枚举

```
win32:0x0115062c@22560  WindowsTerminal.exe  CASCADIA_HOSTING_WINDOW_CLASS  ◑ LivingFairy 会话记录文件
```

窗口 id 含句柄与进程 id，用于识别句柄复用。

### UIA 树

Windows Terminal，23 个节点，32 ms：

```
obs-1-0 element
	obs-1-1 pane
	obs-1-2 pane
		obs-1-3 tab, ID: TabView
			obs-1-4 list, ID: TabListView
				obs-1-5 tab item, ◑ LivingFairy 会话记录文件
					obs-1-6 image
					obs-1-7 text, ◑ LivingFairy 会话记录文件, ID: HeaderTextBlock
					obs-1-8 button, 关闭标签页, ID: CloseButton
			obs-1-9 split button (collapsed), 新建标签页, ID: NewTabButton
```

行首 id 直接用作 `elementId`。

### 截图

```
max_width=    0 -> 305480 bytes in 269ms  valid jpeg = true
max_width= 1280 ->  98249 bytes in  10ms  valid jpeg = true
max_width=  768 ->  41199 bytes in  17ms  valid jpeg = true
```

像素内容人工核对：窗口内容、颜色、裁剪范围均正确。

### 输入

| 通道 | 目标 | 结果 |
|---|---|---|
| `SendInput` + `KEYEVENTF_UNICODE` | Win32 `EDIT`（Win+R） | `abc 中文 😀` 完整正确 |
| `SendInput`，74 字符单次 | Win32 `EDIT` | 100% 正确 |
| `SendInput`，逐字符 30 ms | Notepad（WinUI） | 9 类文本全部精确匹配 |
| 剪贴板 + `Ctrl+V` | Notepad（WinUI） | 8 类文本全部精确匹配，含 123 字符 |

WinUI 上逐字 `SendInput` 必须逐字符间隔 30 ms（20 ms 时 0/3，30~60 ms 时各
3/3）。因此 action 层的 `type_text` 默认走剪贴板，只有 ≤3 个 UTF-16 码元才
走物理输入。实测表与机制见 `doc/05-operations/risks.md` 第 18 条。

验证探针：`textverify`（剪贴板路径 8 类）、`typeverify`（物理路径 9 类）。

### 协议

```
capabilities  {"epoch":1,"platform":"windows","screenshot":true,"treeBudget":65536,...}
list_windows  3 个窗口
observe       observationId=obs-1, elements=23, elapsedMs=32
wait_for_stable  {"stable":true,"elapsedMs":754,"samples":3}
click          {"dispatched":"sent","route":"send_input","elapsedMs":1}
event.dispatch {"kind":"click","point":{"x":1280,"y":460},"route":"send_input"}
```

错误路径：

| 场景 | 错误码 |
|---|---|
| 用被取代的 observationId | -32001 |
| 坐标越界 | -32602 |
| 窗口不存在 | -32004 |
| 窗口最小化 | -32005 |

### 音频

WASAPI loopback，输出 24 kHz / 16 位 / 双声道 WAV。用 PowerShell 播一段
440 Hz / 幅度 12000 的正弦波作为声源：

```
native  audioprobe   2s 录音 -> 191084 bytes  duration=1.990s  peak=11999
工具层  computer_audio  2.5s -> 240044 bytes  rate=24000 ch=2 seconds=2.500 peak=11999
```

峰值 11999 对应输入幅度 12000，说明重采样与位深转换没有引入衰减或削波。
采样时长与墙钟相差 110 ms，来自引擎缓冲的启动延迟。

**端点没有播放任何东西时 loopback 不产生数据包**，录到的是 44 字节的空 WAV，
回执里 `silent: true`。这是 WASAPI 的固有行为，不是录制失败。

### 应用目录

```
total: 463 apps
  shell:AppsFolder = 225      AUMID，含 UWP 与传统桌面快捷方式
  package          = 161      包仓库直读（去重后新出现 161 条）
  App Paths        = 48       注册表默认值里的完整路径
  installed        = 14       Uninstall 三视图的 DisplayIcon（已排除卸载器）
  alias            = 11       %LOCALAPPDATA%\Microsoft\WindowsApps 的执行别名
  running          = 4        当前窗口对应的进程
```

`App Paths` 的可执行路径存在键的**默认值**（名为空串）里，不是名为
`Default` 的值——这一点最初写错，目录里一条 App Paths 都没有。

`installed` 的过滤是「`DisplayIcon` 与 `UninstallString` 指向同一个可执行
文件时跳过」：这类登记描述的是「卸载这个程序」而不是「启动它」。
GBT 系列在 `HKLM` 与 `WOW6432Node` 两处各登记一次，且 `UninstallString`
**不带引号但路径含空格**，所以解析时按「从长到短找第一个绝对路径且以
`.exe` 结尾的前缀」，不能用空格切分。

已运行进程里的外壳宿主进程（`ApplicationFrameHost`、`RuntimeBroker`、
`TextInputHost`、`SearchHost` 等 15 个）在发现阶段就排除，名单取自
window2 helper 的 `WindowsDiscoveryExclusionPolicy` 表。

`alias` 补的是 `%LOCALAPPDATA%\Microsoft\WindowsApps`：`wt.exe`、`mspaint.exe`、
`notepad.exe`、`winget.exe` 这些重执行桩只在那个目录里，`shell:AppsFolder`
给的是本地化显示名、`App Paths` 里根本没有它们。没有这条来源，模型搜 `wt`
拿不到任何东西。

### 包仓库

```
catalog: 495 entries, 187 with a resolved executable
all-user packages (HKLM): 62
```

495 条 AUMID 来自 186 个包（HKCU 仓库）。**注册表的 App ID 子键不完整**：
186 个包里只有 69 个带子键，而其中 58 个的清单声明了 App ID 却没有子键
（例如 FilePicker、AppResolverUX）。所以以 `AppxManifest.xml` 为准，用
`IAppxFactory` 解析；注册表子键只作清单不可读时的退路。

AUMID 的左边是**包族名**而不是包全名。用全名（带版本与架构）调用
`ActivateApplication` 一律返回 `E_INVALIDARG`，这一点用两种语言各验证过：
C# 里 `Activator.CreateInstance` + `ActivateApplication` 同样失败。

```
Microsoft.WindowsCalculator_8wekyb3d8bbwe!App  -> pid 25436 in 326 ms
Microsoft.Paint_8wekyb3d8bbwe!App             -> pid 27568 in  82 ms
Microsoft.NotARealPackage_8wekyb3d8bbwe!App   -> 0x80073cf1 (APPMODEL_ERROR_PACKAGE_NOT_FOUND)
```

### 显示名解析

清单与注册表里的显示名是三种形态，实测命中率：

| 形态 | 处理 | 结果 |
|---|---|---|
| `@{<包全名>?ms-resource://<Name>/Resources/<Key>}` | 直接交给 `SHLoadIndirectString` | 44 / 84 |
| `ms-resource:<Key>` | 补全成 `@{<包全名>?ms-resource://<Name>/Resources/<Key>}` | 25 / 29 |
| 普通文本 | 原样返回 | — |

花括号必须包住「包全名 + 资源 URI」整体。`@{<包全名>?ms-resource://...` 少了
外层 `}` 返回 `E_FAIL` (0x80004005)，这一点排查了两轮——先是怀疑 COM 公寓、
再怀疑语言列表，最后把整串按四种写法各测一遍才定位。

### 可执行文件身份

```
notepad.exe    product="Microsoft® Windows® Operating System" version=10.0.26100.8875 signer="Microsoft Windows"
calc.exe       product="Microsoft® Windows® Operating System" version=10.0.26100.1882 signer="Microsoft Windows"
msedge.exe     product="Microsoft Edge"                         version=155.0.4283.45   signer="Microsoft Corporation"
mspaint.exe    product="Paint"                                  version=11.2605.81.0     signer=null（未签名）
CalculatorApp  product="Microsoft Calculator"                   version=11.2607.0.0      signer=null（未签名）
```

`notepad.exe` 的 `WinVerifyTrust(WTD_CHOICE_FILE)` 返回 `TRUST_E_NOSIGNATURE`，
但 `Get-AuthenticodeSignature` 报 `Valid` / `Catalog`。**签名有两种形态**：内嵌
与 catalog（签名记在系统 `.cat` 里，按文件哈希查）。只做内嵌会把 `notepad.exe`、
`calc.exe` 与全部 `WindowsApps` 应用判成未签名。catalog 路径下的主体是
`Microsoft Windows`（叶证书的显示名），不是 `Microsoft Corporation`——
两者都是对的，只是叶证书不同。

版本资源的翻译表有一个陷阱：`\VarFileInfo\Translation` 里的键**不一定是**字符串
表实际使用的键。

| 文件 | `Translation` | 字符串表的键 |
|---|---|---|
| Paint `mspaint.exe` | `0000 04b0` | `040904B0` |
| Calculator `CalculatorApp.exe` | `0000 04b0` | `000004B0` |

第一版按 `Translation` 拼键，Paint 读得到、Calculator 读不到；第二版跳过
`lang = 0` 的对再补 `0409`，反而把 Calculator 弄丢。最终做法是两对全试。

### 浏览器 URL

Edge 155 的 UIA 树里，当前 URL 有两处：

```
document | name=Some("Example Domain") | value=Some("https://example.com/path?x=1") | id=Some("RootWebArea")
edit     | name=Some("地址和搜索栏")   | value=Some("https://example.com/path?x=1")
```

取 `document`（`RootWebArea`）的 `Value`，退回名称含「地址」/`address` 的 `edit`。
`document` 优先：地址栏可能反映用户正在输入的片段，而 `document` 是已加载的页面。

### 访问策略

```
policy.get      defaultAppAccess=approve  allowPersistentApproval=false
click（未审批）  -32012 computer use needs approval for Microsoft.Paint_8wekyb3d8bbwe!App (low)
policy.approve  {"app":"Microsoft.Paint_8wekyb3d8bbwe!App","persistent":false,"downgraded":true}
click（已审批）  dispatched=sent
policy.set(deny)  -> click: -32011 Computer Use is not allowed on this app by policy
policy.set(off)   -> click: -32011 Computer Use is disabled by policy
policy.set(allow) -> click: dispatched=sent
```

`persistent: true` 在 `allowPersistentApproval = false` 时被降级为单次票据，
回执里如实报 `downgraded: true`。

URL 策略按当前页判定：

```
browser: msedge.exe "Example Domain - 个人 - Microsoft Edge"
url reported     = "https://example.com/path?x=1"
click（无规则）   dispatched=sent
policy.set(deny example.com)
click（host 被禁） -32011 browser URL https://example.com/path?x=1 is blocked by the URL policy
policy.set(allowBrowserAndComputerUse=false)
click（浏览器关）  -32011 Computer Use is not allowed on this app by policy
```

### 回合

```
turn.start {"turnId":"probe-turn","epoch":1}
turn.end   {"ok":true,"wasActive":true}
turn.end   {"ok":true,"wasActive":false}     ← 幂等
```

### 截图几何

```
observe + screenshot, maxWidth=800:
  originX=0 originY=0 width=800 height=431 sourceWidth=2560 sourceHeight=1380
capture_desktop, maxWidth=1024:
  originX=0 originY=0 width=1024 height=576
```

`origin` 是裁剪区域在屏幕上的物理像素原点，`width`/`height` 是编码后的像素
尺寸，`sourceWidth`/`sourceHeight` 是缩放前的物理尺寸。

### 选中元素

`selected_elements` 有两条来源，按可用性依次尝试：

1. `TextPattern.GetSelection()` 的范围所属元素（文本控件）
2. `SelectionItemPattern.IsSelected` 的列表项（多选控件）

第 2 条是必需的：WinForms `ListBox` 的根元素与整个子树都没有 `TextPattern`，
每个 `list item` 只有 `SelectionItemPattern`，只做第 1 条会得到空数组。

验证方式：用 PowerShell 起一个多选 `ListBox`（选中第 2、4 项），读回：

```
selection window         luna selection test
selectedElements         [{"name":"beta","role":"list item"},{"name":"delta","role":"list item"}]
```

探针 `selectionprobe` 与 `npm run probe` 在窗口存在时都会断言这一项。

### 任意量滚动与截图绑定

```
scroll scrollY=25 + screenshotId=shot-0   -> dispatched=sent
click  screenshotId=shot-does-not-exist   -> -32002
```

`screenshotId` 必须属于产生坐标的那次观察。校验在服务端做，不是文档约定。

### 元素点击（有边界框）

```
obs-2-1 bounds={"x":397,"y":1,"width":2163,"height":40}
click -> dispatched=sent route=send_input
event.dispatch -> {"kind":"click","point":{"x":1478,"y":21},...}
```

派发点 (1478, 21) 正是该元素边界框的中心。这条路径走完
`elementId → 实时元素 → CurrentBoundingRectangle → WindowFromPoint 复核 → SendInput`
全程，没有一步靠猜。

`WindowFromPoint` 复核按**进程**判定而不是只比根句柄：Windows Terminal 这类
打包应用的 `GA_ROOT` 与 UIA 拿到的 hwnd 不是同一个外壳窗口。

### ChatLuna 工具层

十个工具全部经 `ComputerUseService` → `Session` → `helper` 完整调用链验证通过。

经 `@lunacua/core/chatluna` 适配后，`@chatluna/tool` 的 `toolSpec()` 全部接受，
必填项与原始定义逐项一致：

```
count 10
computer_windows     required=[]                     props=1
computer_policy      required=[action]               props=4
computer_observe     required=[windowId]             props=4
computer_act         required=[observationId,action] props=15
computer_wait        required=[windowId]             props=3
computer_desktop     required=[]                     props=11
computer_audio       required=[action]               props=2
computer_pointer     required=[action]               props=1
computer_overlay     required=[action]               props=6
computer_done        required=[]                     props=0
```

schemastery 的参数校验生效，拒绝发生在 `run` 之前：

```
computer_act {action:'click'}                    -> Invalid arguments: $.observationId missing required value at observationId
computer_act {observationId:'obs-1',action:'explode'}
                                                 -> Invalid arguments: $.action expected "click" | "type" | ...
```

截图经 `render.result` 变成 `ChatFileBlock`，模型直接看到图片：

```
computer_desktop {action:'screenshot',maxWidth:800}
  content kinds: text,file
  {type:'file', mediaType:'image/jpeg', data:{type:'data', data:'/9j/4AAQ...'}}   38528 字节
```

Cordis 侧的注册与卸载：

```
ctx.plugin(ComputerUse)                       state=2 (ACTIVE)  10 个工具
                                              computer_windows:read  computer_policy:write  … computer_done:write
ctx.plugin(ComputerUse, {enableWrites:false}) 3 个工具（computer_windows / computer_policy / computer_observe）
dispose                                       工具数归零，helper 进程随之回收
```

`app.tools.execute({name:'computer_windows'})` 返回 `ok: true`，文本来自真实桌面
（java 游戏窗口 + Windows Terminal）。经 LivingFairy 的包入口注册时结果相同。

权限映射经 `permissionOf` 解析后与「权限映射」一节的表一致：

```
computer_windows   read  tool:computer_windows  risk=-
computer_policy    write tool:computer_policy   risk=dangerous
computer_observe   read  tool:computer_observe  risk=-
computer_act       write tool:computer_act      risk=dangerous
computer_wait      read  tool:computer_wait     risk=-
computer_desktop   write tool:computer_desktop  risk=dangerous
computer_audio     write tool:computer_audio    risk=dangerous
computer_pointer   write tool:computer_pointer  risk=-
computer_overlay   write tool:computer_overlay  risk=-
computer_done      write tool:computer_done     risk=-
```

`dangerous` 的作用在 `@chatluna/permission` 的 `withRisk` 里：没有显式规则命中、按默认
放行的调用会被改成先询问（`effect: 'ask'`，带 `review: true`）；命中显式 `allow` 规则的
调用仍直接放行。`critical` 另加一条：等级低于 3 直接拒绝。

调用链完整形态：

```
LivingFairy.apply
  └─ ctx.plugin(@lunacua/core/chatluna, config.computer)
       ├─ inject: ['tools'] → 等 ChatLuna 工具服务就绪
       ├─ ctx.tools.define × 10
       ├─ ctx.emit('lunacua/dispatch', event)   ← 每次派发输入
       └─ ctx.effect → service.dispose()        ← 卸载时回收 helper 进程
```

## 模块清单

### `crates/lunacua-native`

| 模块 | 职责 |
|---|---|
| `error.rs` | 21 个可区分错误变体 + JSON-RPC 错误码映射 |
| `win/window.rs` | 窗口枚举、噪声过滤、DWM 边界、身份复核、最小化恢复 |
| `win/dpi.rs` | 进程 DPI 感知、坐标换算、显示器工作区 |
| `win/process.rs` | 完整性级别、进程名、镜像路径 |
| `win/tree.rs` | UIA 遍历、缓存、格式化、`TextPattern` |
| `win/uia.rs` | 专用 STA 线程 + 超时放弃 |
| `win/input.rs` | `SendInput`、焦点管理、剪贴板 |
| `win/keys.rs` | 1810 字节别名表的多别名解析 |
| `win/capture.rs` | WGC → D3D11 → WIC → JPEG |
| `win/registry.rs` | 观察世代与元素注册表 |
| `win/guard.rs` | 三层界面改动检测 |
| `win/action.rs` | 动作阶梯 + 派发观察者 |
| `win/settle.rs` | 稳定性等待、观察记录 |
| `win/apps.rs` | 应用目录（六条来源合并）、启动目标解析与分流 |
| `win/shell_apps.rs` | `shell:AppsFolder` 枚举（AUMID + 显示名） |
| `win/audio.rs` | WASAPI loopback 录制、重采样、WAV 封装 |
| `win/cursor_manager.rs` | 系统光标抑制：自调用子进程 + 命名事件 + `SPI_SETCURSORS` 复原 |
| `win/overlay/` | 覆盖层：独立进程，DirectComposition 自绘光标与状态条 |
| `win/desktop.rs` | 桌面级坐标输入 + 「必须先截图」前置检查 |
| `win/user_assist.rs` | `UserAssist` 使用次数与最近使用时间 |
| `win/packages.rs` | 包仓库直读、AUMID 构造、`ActivateApplication` 启动 |
| `win/app_identity.rs` | 版本资源 + Authenticode 签名（内嵌与 catalog 两种形态） |
| `win/classify.rs` | 终端 / 密码管理器 / 安全软件 / 浏览器词典与风险分级 |
| `win/url_policy.rs` | 浏览器 URL 黑白名单、从 UIA 树取当前 URL |
| `win/policy.rs` | 访问策略（`defaultAppAccess` / `aumids` / 浏览器开关）、审批票据 |
| `win/session.rs` | 策略 + 审批的执行入口、回合状态 |

### `crates/lunacua-helper`

| 模块 | 职责 |
|---|---|
| `framing.rs` | u32 LE 帧 |
| `protocol.rs` | 45 个方法、错误映射、派发事件 |
| `main.rs` | 主循环、父进程监视、退出清理 |

### `crates/lunacua-overlay`

| 模块 | 职责 |
|---|---|
| `main.rs` | 消息循环 + 渲染；读线程解帧并唤醒主线程 |

与 helper 分开进程：D3D/D2D/DComp 需要常驻消息循环，放进 helper 会阻塞请求
处理；覆盖层崩溃不应该影响输入能力。这也是 Sky 的做法（它的覆盖层是独立的
Swift 二进制）。

### `packages/core`

| 模块 | 职责 |
|---|---|
| `types.ts` | 协议类型 |
| `transport.ts` | stdio JSON-RPC 客户端 |
| `session.ts` | 有类型的方法封装 |
| `service.ts` | 进程生命周期、串行化、最小化自动恢复、`drag_handle` 状态机 |
| `tools.ts` | 十个工具的原始定义（JSON Schema 参数 + handler），不依赖 ChatLuna |
| `locate.ts` | helper 路径查找 |
| `chatluna/tools.ts` | JSON Schema → schemastery、返回块 → `ChatFileBlock` 的形状翻译 |
| `chatluna/index.ts` | Cordis 插件入口：`inject: ['tools']`、注册工具、`lunacua/dispatch` 事件、卸载回收 |

## 与 Sky 的差异

| 项 | Sky | luna-cua |
|---|---|---|
| 元素寻址 | 三重运行时校验（runtime ID / 进程 / 父节点） | 再加**观察世代绑定**：元素 id 携带 `obs-<n>`，旧观察的元素 id 被硬拒绝 |
| 界面改动检测 | 「当前元素集合 vs 上次集合」 | 再加 Value 快照与结构形状两层判据 |
| 焦点窃取绕过 | 未从二进制读出 | `AttachThreadInput`，不改变窗口显示状态 |
| 编码 | WinRT `BitmapEncoder` | WIC，同步完成，裁剪缩放一次做完 |
| 帧格式 | Windows NDJSON / macOS u32 LE | 统一 u32 LE |
| 信封 | 自定义 | JSON-RPC 2.0 |
| 应用目录 | `shell:AppsFolder` + 执行别名 + `App Paths` + `Uninstall` 三视图 + `UserAssist` + 包仓库 | 同，另加已运行进程并排除 15 个外壳宿主进程；包仓库直读补齐 shell 给不出的可执行路径 |
| 应用启动 | `ShellExecuteW` + `ActivateApplication` | 同；AUMID 一律走 `ActivateApplication`，失败有 HRESULT |
| 启动前身份校验 | 版本资源 + Authenticode | 同；另加 catalog 签名（系统应用与打包应用都是这种） |
| 策略来源 | Codex app-server 下发 | 本地 `policy.json` 或 `policy.set`，键名与判定顺序相同 |
| 浏览器 URL 策略 | 服务端下发的规则 | 本地规则表，判定语义相同；当前 URL 从 UIA 树读 |
| 审批 | `x-oai-cua-approved-app` 请求头 | `policy.approve`，票据为 `persistent` / `once` 两种 |
| 音频 | WASAPI loopback → 24 kHz WAV | 同 |
| 截图几何 | `originX`/`originY`/`width`/`height` | 同，另加 `sourceWidth`/`sourceHeight` |
| 滚动 | `scrollX`/`scrollY` 百分比 | 同；另保留按页滚动 |
| 全桌面坐标输入 | 必须先截图（`no screenshots captured for <window>`） | 同，但按**截图 id** 校验，且校验坐标落在截图覆盖区域内 |
| 系统光标抑制 | 独立子进程 + 命名事件 + 父进程句柄保活 | 同 |
| 覆盖层 | 独立进程，DirectComposition | 同；自绘光标 + 点击波纹 + 状态条，含设备丢失重建与 WARP 回退 |

## 未实现

无。Sky 的三层策略（URL 黑白名单、账号鉴权与远程下发、包仓库直读）都已按本地
部署的条件重新实现：

| Sky 的组件 | 这里的对应 | 差别只在策略来源 |
|---|---|---|
| `policy/url_policy.rs` | `win/url_policy.rs` | 本地规则表代替服务端下发；判定语义（拒绝优先、`*.host` 通配）相同 |
| `policy/managed.rs` | `win/policy.rs` | 本地 `policy.json` 或 `policy.set` 代替 `config/read`；键名与判定顺序相同 |
| `policy/auth.rs` | `win/policy.rs` 的 `Approvals` | 审批票据代替 auth token。token 证明「请求来自已登录账号」，本地部署里这个证明没有意义 |
| `codex/notify_config.rs` | `turn.start` / `turn.end` + 空闲超时 | 显式回合边界代替 Codex 的 `notify` 钩子 |
| `shell/app_identity/native.rs` | `win/app_identity.rs` | 相同：版本资源 + `WinVerifyTrust`；另加 catalog 签名 |
| `AppModel\Repository\Packages` 直读 | `win/packages.rs` | 相同：注册表 + `IAppxFactory` 解析清单 + `SHLoadIndirectString` 解析显示名 |

