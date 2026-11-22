# Rust helper 的行为规格（从二进制提取）

`codex-computer-use.exe` 的闭源部分不是黑盒。除协议外，它的行为契约以**字符串常量**的形式完整存在于 `.rdata` 段里：错误文案、格式化模板、字段标签、方法名、词典表。

这份文档按机制组织这些证据。所有引文都来自 `bin/windows/codex-computer-use.exe`（1,548,592 字节）的 `strings -n 8` 输出与原始 `.rdata` 转储。

## 一、二进制事实

| 项 | 值 |
|---|---|
| 语言 | Rust（`rustc 8bab26f4f68e0e26f0bb7960be334d5b520ea452`） |
| 构建用户 | `runneradmin`（CI 构建机） |
| `windows` crate | `0.61.3` |
| 其他依赖 | `serde_json 1.0.149`、`base64 0.22.1`、`anyhow 1.0.102`、`indexmap 2.14.0`、`toml 0.8.23`、`winnow 0.7.15` |
| 依赖总数 | 13 个直接 crate，全部为通用基础设施，**没有 UI 自动化框架** |

依赖清单证明整条 UIA / 截图 / 输入都是对着 `windows` crate 的原始 COM/Win32 绑定手写的，没有借助 `uiautomation`、`xcap`、`enigo` 一类封装。

证据等级说明：

- **反汇编确证** —— 从 `.pdata` 函数表 + capstone 反汇编读出的控制流与立即数，见第七节
- **导入表确证** —— `objdump -p` 直接读出
- **字符串读到** —— 字符串本身是原文，但语义可能需要推断，推断处已明确标注
- **未决** —— 无法从二进制确定数值、枚举、默认值的地方，统一在第十九节列出

## 二、导入表：用了哪些 Win32 API

这一节是判定的直接依据。`objdump -p` 的导入表列出了全部静态链接符号。

### 2.1 输入：只有 `SendInput`，没有 `PostMessage`

```
user32.dll: SendInput, keybd_event, SetCursorPos, SetForegroundWindow,
            SetActiveWindow, SetFocus, AttachThreadInput, SwitchToThisWindow,
            ShowWindow, WaitForInputIdle, BringWindowToTop, SetWindowPos
```

**`PostMessageW` 与 `SendMessageW` 都不在导入表里**（整个二进制的字符串里也没有这两个词）。`GetProcAddress` 虽被导入，但没有可供动态解析的证据。

这条事实推翻了此前文档里的一个假设：

> 旧结论：Sky 的输入走「UIA → PostMessage → SendInput」三级阶梯。
> 事实：**Sky 的 Windows helper 只有 SendInput 一条输入通道。**

连带推论：ZCode 的 `WM_CHAR` 后台输入路线是 ZCode 自己的创新，Sky 没有这一步。我们文档里那句「Sky 的做法是三级阶梯」需要改成「ZCode 的做法是三级阶梯」。

`keybd_event` 也在导入表里，但它是 `SendInput` 的旧版替代品，通常用于覆盖层里的光标抑制相关逻辑，不是输入主通道。证据：字符串里 `SendInput sent \n events; GetLastError=` 是输入失败时的诊断文案，说明 `SendInput` 是主路径。

**`SendInput` 的调用点已确认唯一**（`0xaf55a`，func `0xaf523`），且 `sizeof(INPUT)` 是硬编码的：

```
0xaf523  push rsi
0xaf524  sub  rsp, 0x80
0xaf52b  mov  rsi, rdx          ; rsi = 输入数量
0xaf52e  mov  rdx, rcx          ; rdx = INPUT 数组指针
0xaf531  mov  rax, rsi
0xaf534  shr  rax, 0x20
0xaf538  mov  r8, rsi
0xaf53b  shl  r8, 0x20
0xaf53f  test rax, rax
0xaf542  mov  ecx, 0x201        ; SendInput 默认参数标志
0xaf547  cmove rcx, r8
0xaf54b  cmp  cl, 1
0xaf54e  je   0xaf572           ; 空输入 → 走 panic 分支
0xaf550  shr  rcx, 0x20
0xaf554  mov  r8d, 0x28         ; ← sizeof(INPUT) = 40
0xaf55a  call [SendInput]
```

`r8d = 0x28` = 40 字节，与 x64 上 `INPUT` 结构体的实际大小一致，**印证了本机实测的「用 28 字节旧定义会静默失败」那个坑**。Sky 用的是正确的 40 字节定义。

返回值检查也很严格：`cmp eax, esi; jne 0xaf5a1` —— `SendInput` 返回的事件数必须等于请求数，否则走错误路径（`0xaf5a1` 调 `GetLastError` 并格式化 `SendInput sent <n> events; GetLastError=<e>`）。

### 2.2 钩子与用户输入检测：已经反汇编确认

```
SetWindowsHookExW, UnhookWindowsHookEx, CallNextHookEx
SetWinEventHook, UnhookWinEvent
```

| 调用 | 位置 | 参数 | 判定 |
|---|---|---|---|
| `SetWindowsHookExW` | `0x5c179`（func `0x5c162`，参数透传的包装） | 由调用方给出 | 装了低级钩子，类型来自调用方 |
| `SetWinEventHook` | `0x49ba0`（func `0x47dc2`，**覆盖层函数**，同一函数里还有 `RegisterClassW` / `SetWindowDisplayAffinity` / `SetWindowTextW`） | `eventMin = 3`、`eventMax = 3` | **`EVENT_SYSTEM_FOREGROUND`**，覆盖层用它跟随前台窗口 |

三个决定性事实：

**一、用户输入检测不走 `SetWinEventHook`。**

`SetWinEventHook` 在整个二进制里**只有一个调用点**，在覆盖层函数里，订阅的是 `EVENT_SYSTEM_FOREGROUND`。这条路径与「这个窗口里有没有用户输入」无关。

**二、用户输入检测是一个「已知元素集合」的比对。**

`user input was detected in this window` 由函数 `0xa8861` 抛出。它的完整逻辑：

```
0xa887f  cmp dword ptr [r12 + 0x38], -1
0xa8885  je  0xa8970                  ; == -1 → "user input monitor unavailable"
0xa8899  call 0xaeef4                 ; 构造用于比对的集合
0xa88b3  mov rsi, [r12 + 0x290]       ; 指针数组基址
0xa88bb  mov rbx, [r12 + 0x298]
0xa88c3  mov r14, [r12 + 0x2a0]
0xa88cb  mov r15, [r12 + 0x278]
0xa88d3  mov r12, [r12 + 0x280]
0xa88db  shl rbp, 3                   ; 元素数 × 8（指针大小）
0xa88e1  cmp rbp, rdi                 ; 遍历
0xa88fd  call 0x6029e                 ; 逐项转成可比较的键
0xa890e  call 0x60324                 ; 在缓存中查找
0xa8913  test rax, rax
0xa8916  jne 0xa8940                  ; 命中 → 抛 "user input was detected"
0xa891e  ...                          ; 全部未命中 → 正常返回
```

**三、这个集合在每次 `get_window_state` 时被填充。**

最大的那个函数（`0x97ccb`，61,962 字节，占代码段 5%）在 `0x9b635` 处调用 `0x6248d`，在循环里逐个注册：

```
0x9b61e  test rbx, rbx
0x9b623  add rsi, 0x30
0x9b62a  mov rdx, qword ptr [rsi]
0x9b635  call 0x6248d          ; 插入哈希集合
0x9b63a  add rsi, 0x38         ; 步长 0x38 = 元素数组的元素大小
0x9b63e  dec rdi
0x9b641  jne 0x9b62a           ; 遍历全部元素
```

`0x6248d` 本身是标准哈希集合插入：`shr rbx, 0x39` 取高位做墓碑标记（open addressing），写 `[rcx + rdx]` 与 `[rcx + r8 + 0x10]` 两个位置配合探测。

### 2.2.1 修正：这不是「用户输入检测」，是「用户是否改动了 Agent 已知的元素」

把上面三条串起来，机制是：

```
get_window_state
  → 遍历无障碍树，把每个元素的标识写进集合 S
（用户可能在此之后操作界面）
动作派发前
  → 比较当前窗口的可访问元素与集合 S
  → 有元素不在 S 里 → "user input was detected in this window"
```

**判定依据是「出现了 Agent 上次观察时不存在的元素」，不是「检测到输入事件」。**

这解释了文案为什么要求 `call get_window_state before continuing`：重新观察会把新元素加进 S，错误自然消失。

三类行为需要区分清楚：

| 用户行为 | 集合 S 是否变化 | 是否触发拒绝 |
|---|---|---|
| 在输入框里打字（不产生新元素） | 不变 | **不触发** |
| 打开菜单、切换标签页（新元素出现） | 变化 | 触发 |
| 滚动列表（虚化渲染出新行） | 变化 | 触发 |

即它对「界面结构变化」敏感，对「同一元素的内容变化」不敏感。键入文字改变的是 Value 属性而非元素集合，所以这条机制抓不到。

这与 Sky 的 SKILL 纪律一致：它要求「动作后重新观察」，而不是「检测用户输入」。SKILL 里的原话是 element indexes 只在产生它们的那次观察里有效。

### 2.2.2 降级语义

```
[r12 + 0x38] == -1  →  "user input monitor unavailable; guarded input cannot continue"
```

`-1` 是这个字段的哨兵值（与 `0x1bcd5` 里用 `-1` 表示「无」一致）。集合未初始化时拒绝输入，不当作「没有用户操作」。

**这个降级是正确的设计**：如果无法建立「已知元素集合」，就不能判断界面是否被改过，此时继续按旧坐标/旧索引操作等于盲操作。

### 2.3 UI Automation

```
uiautomationcore.dll: UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
                      UiaRaiseNotificationEvent, UiaRaiseStructureChangedEvent,
                      UiaReturnRawElementProvider
```

**注意：这里只有「提供者」（provider）侧 API，没有「客户端」（client）侧 API。** 客户端侧（`CUIAutomation` 的 `CreateTrueCondition`、`ElementFromHandle`、`FindAll` 等）全部通过 COM 虚表调用，不经过导出函数，所以不出现在导入表里。

`CoCreateInstance`、`CoInitializeEx`、`CoIncrementMTAUsage`、`CoTaskMemFree` 都在 `ole32.dll` 导入表里，配合字符串 `create UIAutomation`、`get UIA root element`、`initialize COM for UI Automation`，可以确认客户端侧用 COM 直调。

provider 侧五个导出只有一种用途解释得通：**helper 给自己的覆盖层窗口注册了一个 UIA provider**，让覆盖层对辅助技术（以及它自己的 UIA 客户端）可见。对应字符串 `set overlay accessible window name`、`create display overlay text renderer`、`set display overlay accessibility text`。

`UiaRaiseStructureChangedEvent` / `UiaRaiseNotificationEvent` 是 provider 主动通知客户端「我的树变了」，用在覆盖层状态条文本更新时。它们与「读取目标应用的无障碍树」无关——那条路径走的是 COM 客户端的 `FindAll`，不需要任何导出函数。

### 2.4 截图：WGC 显示器级

```
d3d11.dll:  D3D11CreateDevice, CreateDirect3D11DeviceFromDXGIDevice
d2d1.dll:   D2D1CreateFactory
dwrite.dll: DWriteCreateFactory
dwmapi.dll: DwmGetWindowAttribute, DwmFlush
```

WinRT 激活的类名（`RoGetActivationFactory`）：

```
Windows.Graphics.Capture.GraphicsCaptureItem
Windows.Graphics.Capture.Direct3D11CaptureFramePool
Windows.Graphics.Imaging.BitmapEncoder
Windows.Graphics.Imaging.BitmapPropertySet
Windows.Graphics.Imaging.BitmapTypedValue
Windows.Graphics.Imaging.SoftwareBitmap
Windows.Storage.Streams.InMemoryRandomAccessStream
Windows.Storage.Streams.Buffer
Windows.Storage.Streams.DataReader
Windows.UI.Composition.Compositor
Windows.ApplicationModel.AppInfo
Windows.Foundation.Metadata.ApiInformation
Windows.Foundation.PropertyValue
```

**只调用 `CreateForMonitor`，不调用 `CreateForWindow`。** `CreateForWindow` 在二进制里出现 0 次，`CreateForMonitor` 出现 1 次。窗口截图的实现方式是**抓整个显示器再裁剪**：

```
window crop is outside captured monitor
```

配合 `GetMonitorInfoW failed` / `no monitor found for window`，路径是：窗口 → `MonitorFromWindow` → `GetMonitorInfoW` → `CreateForMonitor` → 全屏帧 → 按窗口矩形裁剪。

编码链路完整可读：

```
SoftwareBitmap.CreateCopyFromSurfaceAsync
  → BitmapEncoder.CreateAsync(image/jpeg)
  → BitmapPropertySet.new + BitmapTypedValue.Create + Insert("ImageQuality", ...)
  → BitmapEncoder.BitmapTransform  (裁剪)
  → FlushAsync
  → InMemoryRandomAccessStream → DataReader → bytes → base64
```

输出是 **JPEG**，不是 PNG（`image/jpeg` 出现，`image/png` 不出现）。

### 2.5 窗口与进程

```
EnumWindows, EnumChildWindows, GetWindowTextW, GetClassNameW, GetWindowRect,
GetWindowLongPtrW, IsIconic, IsWindowVisible, GetForegroundWindow,
GetWindowThreadProcessId, GetAncestor, GetTopWindow, GetWindow,
WindowFromPoint, MonitorFromWindow, MonitorFromPoint, GetMonitorInfoW,
EnumDisplayMonitors, GetSystemMetrics, GetDpiForWindow, GetDpiForSystem,
GetDpiForMonitor, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
SetProcessDPIAware, DwmGetWindowAttribute
```

**`EnumChildWindows` 存在**——说明窗口枚举不只看顶层，也会找子窗口（`no packaged app child window found` 印证：UWP 应用的主窗口在一个子窗口里）。

`SwitchToThisWindow` 与 `SetForegroundWindow` 同时存在，是激活窗口的两条路。

`OpenInputDesktop` + `GetUserObjectInformationW` + 字符串 `Windows desktop is locked (input desktop is \n)` 说明它会在每次操作前检查桌面是否被锁。

`GetThreadDesktop` / `SetThreadDesktop` / `OpenInputDesktop` 三件套常见于「操作安全桌面或锁屏桌面」的实现，也是「判断当前输入桌面是否是可交互桌面」的标准做法。

### 2.6 剪贴板

```
OpenClipboard, EmptyClipboard, SetClipboardData, GetClipboardData,
IsClipboardFormatAvailable, CloseClipboard, GlobalAlloc, GlobalLock
```

配合 `verify clipboard text before paste` 与 `clipboard did not contain requested text after setting it`：**粘贴前先写剪贴板，再读回校验内容一致，然后发 `Ctrl+V`**（`CTRLV` 常量）。这是防止剪贴板被别的进程抢占后粘错内容。

### 2.7 不存在的 API

| 未使用 | 含义 |
|---|---|
| `PostMessageW` / `SendMessageW` | 没有消息注入通道 |
| `PrintWindow` | 不用 GDI 截图 |
| `BitBlt` / `GetDC` | 同上 |
| `BlockInput` | 不独占输入队列 |
| `MapVirtualKey` | 键位映射是硬编码表（见下） |
| `GetKeyboardLayout` / `GetAsyncKeyState` | 不读键盘布局与实时键态 |

## 三、窗口枚举的噪声过滤

helper 维护一份硬编码的**系统窗口黑名单**，用来排除不该被当成目标窗口的顶层窗口：

```
Default            ← 桌面的隐藏消息窗口
IME
MSCTFIME UI        ← 输入法框架窗口
Program Manager    ← 桌面本身
Taskbar            ← 任务栏
Backstop Window
Input Occlusion Window
Windows.UI.Core.CoreWindow     ← UWP 框架窗口
Windows.UI.Core.AppWindow      ← 同上
```

最后两条是类名，前者匹配 Win32 类名，后者匹配 UWP 的 WinRT 类名。这两个类名是 UWP 应用容器窗口的标志：真正的内容窗口是它的子窗口，这就是 `EnumChildWindows` 与 `no packaged app child window found` 的来由。

另有按进程名的黑名单：

```
LockApp.exe                 ← 锁屏
ApplicationFrameHost.exe    ← UWP 宿主进程
_proxy.exe                  ← 桌面应用的代理进程
```

`ApplicationFrameHost.exe` 在黑名单里，与上面 UWP 子窗口的发现互相印证：UWP 应用的顶层窗口属主是 ApplicationFrameHost，真正内容在子窗口，属主是应用自己的进程。

## 四、应用分类词典

binary 里有一组按用途分好的应用名词典，用于 `list_apps` 的排序与风险分类。

### 4.1 终端类

32 条。与另外三张表一样，是「拼接串 + 指针/长度对」：拼接串
`alacrittybashcmdcmder…wslwt` 后面紧跟 32 组 `(u64 指针, u64 长度)`，
逐条解出来是：

```
alacritty, bash, cmd, cmder, conemu, conemu64, conemu64c, conemuc,
conhost, fluentterminal, git-bash, hyper, kitty, mintty, mobaxterm,
openconsole, powershell, powershell_ise, putty, puttytel, pwsh, tabby,
terminal, terminus, termius, ttermpro, warp, wezterm, wezterm-gui,
windowsterminal, wsl, wt
```

按拼接串人工切分会把 `conemuc` 读成 `conemu c`、把 `ttermpro` 读成
`termpro`，并漏掉 `powershell`。`st`（X11 的 Simple Terminal）不在这张表里。

### 4.2 密码管理器类

19 条，同样从指针表逐条解出：

```
1password, 1password-browsersupport, bitwarden, dashlane, enpass,
enpass password manager, icloud passwords, icloudpasswords, identities,
keepass, keepass password safe, keepassxc, keeper password manager,
keeperpasswordmanager, lastpass, nordpass, proton pass, protonpass,
roboform
```

### 4.3 安全软件类

104 条。词表以「拼接串 + 指针/长度对」的形式存放在二进制里：拼接串本身无
分隔符，紧随其后的是一串 `(u64 指针, u64 长度)` 对，解出来的 104 条与拼接串
逐字节一致。完整表：

```
a2start, ad-aware antivirus, adaware, avg antivirus, avg antivirus free,
avg internet security, avgui, avgnt, avast antivirus, avast free antivirus,
avast one, avast premium security, avastui, avktray, avira, avira antivirus,
avira free antivirus, avira.oe.systray, avira.systray, avp, avpui, bdagent,
bitdefender, bitdefender agent, bitdefender antivirus free,
bitdefender security center, bitdefender total security, cis, cistray, clamwin,
clamwin antivirus, comodo antivirus, comodo firewall, comodo internet security,
crowdstrike falcon sensor, crowdstrike windows sensor, csfalconcontainer,
csfalconservice, dr.web, dr.web security space, dwservice, egui,
emsisoft anti-malware, emsisoft security center, eset, eset gui,
eset internet security, eset main gui, eset nod32 antivirus, eset security,
f-secure, fs_ui_32, g data antivirus, g data security software,
g data securitycenter, g data total protection, gdsc, kaspersky,
kaspersky anti-virus, kaspersky free, kaspersky internet security,
kaspersky security cloud, kaspersky total security, malwarebytes,
malwarebytes anti-malware, mbam, mbamgui, mcafee, mcafee livesafe,
mcafee security, mcafee security scan plus, mcafee total protection,
mcafee ui container, mcuicnt, microsoft defender,
microsoft defender antivirus, norton 360, norton antivirus, norton security,
nortonsecurity, panda dome, panda security, pccntmon, psuaconsole, seccenter,
sechealthui, securityhealthsystray, sophos home, sophos ui, trend micro,
trend micro internet security, trend micro maximum security, totalav,
totalav ultimate antivirus, totalav ultimate antivirus user interface,
uiwinmgr, uistub, webroot secureanywhere, windows security, wrsa, zatray,
zlclient, zonealarm, zonealarm security
```

结构上与其他三份词典相同：按可执行名 / 显示名的小写形式匹配。

### 4.3b 应用发现排除名单

同一 region 里还有一张表，是**应用发现阶段**的排除名单（序列化名
`WindowsDiscoveryExclusionPolicy`）。15 条，同样无分隔符：

```
applicationframehost, backgroundtaskhost, click to do, clicktodoapp, ctfmon,
inputapp, lockapp, runtimebroker, searchapp, searchhost, shellexperiencehost,
sihost, startmenuexperiencehost, tabtip, textinputhost
```

全是 Windows 外壳自身的宿主进程。它回答的是「这个进程要不要进应用目录」，
与第二节那份「能不能操作这个窗口」的黑名单是两回事：`_proxy.exe` 只在前者
之外的那张表里。

### 4.4 四份词典的用途：推断

二进制里只有词典本身，**没有对应的使用点字符串**。以下是按行业惯例的推断，未经证实：

| 词典 | 推断用途 |
|---|---|
| 终端 | 需要特殊输入处理（控制台窗口不走 IME 路径） |
| 密码管理器 | 高风险，审批加严 |
| 安全软件 | 会被 UIPI / 自我保护阻挡，提前识别可给出准确错误 |
| 浏览器 | `url_policy` 的判定对象：只有浏览器才有当前 URL 可查 |

可从 `riskLevel` 只有 `low` / `high` 两档反推：这些词典不产生细粒度风险等级，只产生两档之一。luna-cua 把这条推断落实为：密码管理器与安全软件 → `high`，其余 → `low`。

### 4.5 进程名对照表（紧邻 `ComputerUseAllowForbiddenTargets`）

同一区域还有一段小写串，用途未证实：

```
codex
codex (command prompt
fluent terminal
git bash
powershell
tera term
uninstall
windows powershell
windows terminal
```

`uninstall` 不是应用名，所以这更像**窗口标题关键词**而非进程名。luna-cua 不做对应实现。

### 4.6 浏览器

```
msedge, chrome, brave, opera, iexplore, firefox
```

这份清单服务于 `url_policy.rs`（浏览器 URL 黑白名单）。luna-cua 的实现见 `crates/lunacua-native/src/win/classify.rs` 与 `win/url_policy.rs`。

## 五、应用目录（app catalog）

从字符串还原出完整的数据来源链：

```
shell:AppsFolder\\                    ← UWP 应用枚举入口，SHCreateItemFromParsingName
%APPDATA%\Microsoft\Windows\Start Menu\Programs      ← 用户开始菜单
%ProgramData%\Microsoft\Windows\Start Menu\Programs  ← 机器开始菜单
%LOCALAPPDATA%\Microsoft\WindowsApps                ← 应用执行别名
shell:AppsFolder\windows-app-execution-aliases       ← 别名目录
HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths
HKLM\Software\Microsoft\Windows\CurrentVersion\App Paths
Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths
HKCU\...\Uninstall / HKLM\...\Uninstall / HKLM-WOW64\Uninstall
HKCU\...\Explorer\UserAssist          ← 使用次数与最近使用时间
Software\Classes\Local Settings\Software\Microsoft\Windows
  \CurrentVersion\AppModel\Repository\Packages
SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore\Applications
```

缓存文件：`computer-use-app-catalog\shell-apps.json`，结构（从 serde 结构体名推断）：

```
ShellAppsCache { apps: [ShellApp], cached_at_unix_seconds }
ShellApp { display_name, identifier, target_path, process_keys,
           last_used, use_count, install_state }
ShellInstallState
```

**内置的固定映射**（绕开目录查询的快捷方式）：

```
Microsoft.Paint_8wekyb3d8bbwe!App                 → mspaint
Microsoft.ScreenSketch_8wekyb3d8bbwe!App          → snippingtool
Microsoft.WindowsCalculator_8wekyb3d8bbwe!App     → calc
Microsoft.WindowsTerminal_8wekyb3d8bbwe!App       → （终端）
```

`UserAssist` 的读取解释了 `list_apps` 返回的 `lastUsedDate` 与 `useCount` 从哪里来。

## 六、可执行文件身份验证

`src\shell\app_identity\native.rs` 用 Authenticode 签名与版本资源做应用身份校验：

```
WinVerifyTrust                     ← wintrust.dll
GetFileVersionInfoExW / VerQueryValueW
CertNameToStrW                     ← crypt32.dll
```

错误文案：

```
executable has no version information
executable has no ProductName
executable publisher could not be read
executable publisher is missing
executable signer is missing
executable signer certificate is missing
executable signer subject is missing
executable signer is invalid
executable has no unambiguous signer
executable has multiple signatures
executable signature is not trusted (<publisher>)
executable has conflicting version identities
executable has an incomplete version identity
executable has no valid version translations
invalid executable version string
```

**用途**：`launch_app` 前校验目标可执行文件的发布者，防止「同名不同源」的替换攻击。这一层与 Codex 的远程策略绑定（`app policy requires a resolved executable path` 等），我们不能整体照搬，但「启动前核对签名主体」这条本身是值得保留的安全措施。

## 七、树格式化与压缩：反汇编还原

这一节不再是「字符串里看到了什么」，而是从 `.pdata` 函数表 + capstone 反汇编得到的实际控制流。

### 7.1 定位方法与两个关键函数

二进制没有符号表（`objdump -t` 输出 `no symbols`），但 `.pdata` 段（x64 异常表）保存了每个函数的 RVA 区间：

```
.pdata 33924 字节 / 12 字节每项 → 2827 个函数
.text  1202336 字节
```

由此可以枚举全部函数，再用 RIP 相对寻址解出每个函数引用的字符串，从而按「引用了哪个字面量」定位函数。

结果：

| 函数 | 大小 | 职责 |
|---|---|---|
| `0x1bcd5` | 8607 B | **树遍历器**（递归，含全部压缩规则） |
| `0x1e98c` | 1568 B | **节点行格式化器** |

`0x1bcd5` 调 `0x1e98c` 一次（`0x1c39f`），并在 `0x1d632` 递归调用自己。

### 7.2 节点行格式（已确证，非推断）

格式化器的字段偏移与字面量全部读出。节点对象（`rdi`）与输出缓冲区（`rsp+0x88`）之间的对应关系：

| 偏移 | 含义 | 输出写法 |
|---|---|---|
| `+0xd8` | 角色名 | 经 `0x1efac` 转出，居中输出 |
| `+0x10e`, `+0x10f` | 两个可见性标志 | `(` 前缀条件 |
| `+0x10d` | 若为 0 | `disabled` |
| `+0x113` | 三态枚举 0/1/2 | `collapsed`(9) / `expanded`(8) / `partially expanded`(18) |
| `+0x110`, `+0x111` | 可设置标志 + 类型 0/1/2 | `settable`(8) / `settable, string`(16) / `settable, float`(15) |
| `+0x48`, `+0x50`, `+0x58` | 有值标记 + 字符串 | `, ` 连接 + 名字 |
| `+0x60`, `+0x68`, `+0x70` | 有值标记 + 字符串 | `Description: <v>` |
| `+0x112` | 三态 0/1/2 | `off`(3) / `on`(2) / `indeterminate`(13) → `Value: <v>` |
| `+0x20`, `+0x28` | 有值标记 + 串 | `Secondary Actions: <a, b>` |
| `+0xc0` → `0xe42f` | AutomationId | `ID: <v>`，**且先过 `0x1400c312c(..., 0x5f)` 检查下划线 `_`，含下划线则跳过** |
| `+0xe0`, `+0xf0` | 有值标记 + 计数 | `(truncated: <n>, omitted <m> children)` |

括号内各段用 `", "` 连接（`r9` = 指针，`[rsp+0x20]` = 2 字节，即 `", "`）。

最终行由 `[rsp+0x78]`/`[rsp+0x80]` 的内容与单个空格（长度 1）拼接后写入输出。

**`ID:` 的下划线过滤是一个遗漏点**：`AutomationId` 含 `_` 就不显示。这解释了为什么某些 Win32 控件的自动 ID 不出现在树里。

### 7.3 三个压缩规则（已确证）

**规则一：`max_depth = 199`**

```
0x1d500  cmp qword ptr [rsp + 0x68], 0xc7
0x1d509  jbe 0x14001d55e          ; <=199 继续
```

`[rsp+0x68]` 是深度计数器，在入口由 `r9` 传入（`0x1bce8`），每层 `inc`（`0x1d5ee`）后作为 `r9` 递归传下去（`0x1d62d`）。超过 199 层，写入 `max_depth` 为截断原因（`mov eax, 9` → 长度 9，指针 `0x133533` = `"max_depth"`）。

顶层调用（`0x19a7e xor r9d, r9d` → `0x19a81 call`）传的是 `r9 = 0`，计数从 0 起。所以允许的层数是**根 + 199 层子节点 = 200 层**，第 201 层写 `max_depth` 截断。

**规则二：`child_limit = 499`**

```
0x1d7be  cmp r12d, 0x1f3
0x1d7c5  jbe 0x14001d900          ; <=499 继续
0x1d7ee  mov qword ptr [rsi + 0xe8], 0xb    ; 长度 11
0x1d7d8  lea rax, [rip + 0x115d49]          ; "child_limit"
0x1d7f9  mov qword ptr [rsi + 0xf0], r12    ; omitted = 子节点数
```

超过 499 个子节点，整层截断成一行，`omitted` 处填实际子节点数。

**`0x1d575` 的 101 是「子节点多时先做边界框去重」的开关阈值**（早期版本把它列为未决项，结论已更正）：

```
0x1d4d1  xor r12d, r12d          ; 循环前清零
0x1d470  mov rcx, r14
0x1d473  call 0x21e65            ; 取下一个子元素 → rax
0x1d478  test rax, rax
0x1d47b  je   0x1d4b6            ; 取完了 → 跳出
0x1d480  cmp  r12, qword ptr [rsp+0x110]   ; 超出预留容量？
0x1d48a  call 0x21eb7            ; 是 → 扩容
0x1d49a  mov  [rbx + r12*8], r15 ; 存入数组
0x1d49e  inc  r12                ; 数组长度（元素个数，不是字节）
0x1d4a9  jmp  0x1d470            ; 无条件继续取
```

`r12` 是**元素个数**。`0x21e65` 循环没有计数上界，一直取到 `null`，所以一个节点有 3000 个子元素时数组就会有 3000 项。随后：

```
0x1d575  cmp r12d, 0x65          ; 子节点数 >= 101 ?
0x1d579  jge  0x1d7be            ; 是 → 先过 child_limit 判定
0x1d57f  ...                     ; 否 → 逐个子节点产出
```

`0x1d57f` 起是产出循环：每个子节点算一条 0x18 字节记录（`0x1d5a5 imul rcx, rsi, 0x18`），
`0x1d5ee` 深度 `inc`，`0x1d62d` 把深度放进 `r9` 递归，`0x1d696` 每轮 `add r12, -8`
（此时 r12 已被 `0x1d5cd shl r12, 3` 换成字节长度）。

`>= 101` 时不直接进产出循环，而是先到 `0x1d900`：

```
0x1d7be  cmp r12d, 0x1f3         ; >= 499 ?
0x1d7c5  jbe 0x1d900             ; 否 → 去重
0x1d900  cmp dword ptr [rsp+0x378], 1   ; 当前节点有边界框？
0x1d908  jne 0x1d57f             ; 没有 → 跳过去重，直接产出
```

`[rsp+0x378]` 是「有边界框」判定：`0x1c4a3 test byte ptr [rsp+0x378], 1` 为真时，
紧接着从 `0x37c`/`0x380`/`0x384`/`0x388` 读四个 int 当作父节点矩形。

去重循环（`0x1d93a..0x1d9ab`）对每个子元素取 bounds，与父矩形比较，完全落在父矩形
内且四边缩进都不超过 1px 的丢弃（`0x1d99c` 释放），其余写入保留数组。循环结束
`0x1da12 sub r12, r15; shr r12, 3` 把 r12 换成保留个数，再跳回 `0x1d57f` 产出。

也就是三级：

| 子节点数 | 行为 |
|---|---|
| ≤ 100 | 直接产出，不做边界框去重 |
| 101 ~ 498 | 先做边界框去重（仅当父节点有 bounds），再产出幸存者 |
| ≥ 499 | 整层折叠成一行 `(truncated: child_limit, omitted <n> children)` |

去重只在子节点多的时候跑，是为了「一个 300 项的列表里剔除 200 个纯容器」这种
情况——少量子节点时逐项比较没有收益。

**规则三：`cycle`（环检测）**

```
0x1d55e  lea rcx, [r13 + 0xf0]
0x1d565  mov rdx, rsi
0x1d568  call 0x140021adb         ; 祖先链成员判定
0x1d56d  test al, al
0x1d56f  je 0x14001d6a4           ; 命中 → cycle 截断
0x1d6a4  mov eax, 5               ; 长度 5
0x1d6a9  lea rcx, [rip + 0x115e73]  ; "cycle"
```

即维护一条祖先链（`[r13+0xf0]` 起的容器），递归前检查当前节点是否已在链上。命中记 `cycle`。

### 7.4 「产出上限 101」：三个直接子节点以内不再深入

```
0x1d575  cmp r12d, 0x65
0x1d579  jge 0x1d7be              ; >=101 走 child_limit 分支
```

`r12` 是**子节点个数**（`0x1d4d1` 清零、`0x1d49e` 每次 `inc`、`0x1d699` 每个降序循环减 8）。`0x1d47b` 的循环到 `null` 为止，没有上界，所以「13」的旧说法不成立。

语义是三级：

- `r12 < 101`：正常逐个子节点产出。
- `101 <= r12 < 499`：走 `0x1d7be` 判定不折叠，但后面 `0x1d900` 的去重循环用 `r12` 作字节偏移，每轮减 8——**实际只保留前 100 个**，其余计数。
- `r12 >= 499`：整层折叠成 `(truncated: child_limit, omitted <n> children)` 一行。

### 7.5 子节点边界框过滤（已确证行为，用途推断）

`0x1d900` 起始的一段对每个子节点做四边比较：

```
child.x1 + 1 >= parent.x1 ?
child.y1 - 1 <= parent.y1 ?
child.x2 + 1 >= parent.x2 ?
child.y2 - 1 >  parent.y2 ?
```

四条全部满足才保留（`0x1d9a7` 写入结果数组），否则丢弃并释放元素（`0x1d99f`）。

含义：**完全落在父节点矩形内、且没有向内缩进超过 1px 的子节点被丢弃。** 这是「无意义容器不产生额外节点」的实现方式。

该分支由 `cmp dword ptr [rsp + 0x378], 1; jne` 守卫，即仅当某个标志为 1 时启用。标志来源未追。

### 7.6 结论

**树压缩规则不再是黑盒。** 三条截断规则（`max_depth=199` / `child_limit=499` / `cycle`）与一条边界框去重规则都已从控制流读出。

仍未确定的只有 101 那个阈值的语义。与「参数值和逻辑都查不到」相比，这是可用的进展。

### 7.7 与 Linux 侧格式化器的关系

Linux 侧 `accessibility_tree.js`（完全可读）实现的是**同一类问题的另一套解法**：它不做深度/子数硬截断，而是按「角色白名单 + 状态重要性 + 文本包含」做语义剪枝。

两套规则可以叠加：Windows 侧的硬截断是防爆保护，Linux 侧的语义剪枝是压缩质量。luna-cua 需要两者都有——先语义剪枝，再硬截断兜底。下一节是 Linux 侧的完整规则。

## 八、Linux 侧格式化器：可读的参考实现

`accessibility_tree.js` 只有 3807 字节，完整实现了「原始无障碍树 → 紧凑文本」的转换。它的规则可以直接搬给 Windows 侧。

### 8.1 保留判定

```js
function c(node) {           // 节点是否有意义
  return i(node) || node.children.some(c)
}
function i(node) {           // 节点自身是否有意义
  return hasAction(node) || hasImportantState(node) || ROLE_WHITELIST.includes(node.role)
}
```

`ROLE_WHITELIST`：

```
push button, button, toggle button, check box, radio button, entry,
password text, link, menu item, check menu item, radio menu item,
combo box, slider, spin button, scroll bar, scroll pane, viewport
```

`hasAction` 排除纯展示性动作：

```
排除: dodefault, clickancestor, showcontextmenu, scrolltovisible
```

`hasImportantState`：

```
focusable, focused, editable, selected, checkable, checked,
indeterminate, expanded
```

### 8.2 剪枝：无意义容器单子提升

```js
if (!hasText(node) && !hasAction(node) && isContainer(node)) {
  if (children.length === 1) return children[0]      // 单子直接提升
  node.children = children.flatMap(c =>
    c.role !== node.role || isInteractive(c) || hasText(c) ? [c] : c.children)
}
```

`isContainer` = `group | panel | filler | section | generic`

### 8.3 重复文本合并

```js
while (changed) {
  changed = false
  node.children = node.children.flatMap(c => {
    const texts = textParts(c)
    if (isText(c) && texts.length > 0 && texts.every(t => parentTexts.some(p => p.includes(t))))
      { changed = true; return c.children }     // 文本已被父节点包含 → 丢掉
    return [c]
  })
}
```

### 8.4 相邻文本合并

```js
let run = []
for (const c of node.children) {
  if (isText(c) && !isInteractive(c) && c.children.length === 0) run.push(c)
  else { flush(); out.push(c) }
}
// flush: 单个直接保留，多个合成一个 role="text" 节点，value 为拼接
```

### 8.5 输出格式

```js
`${"\t".repeat(depth)}${node.id} ${role} (${states.join(", ")}) ${fields}`
```

其中 `fields` 来自 name / description / value，去重后拼接；`Secondary Actions: a, b` 只在有多于一个非默认动作时输出。

转义：`\r`→`\\r`，`\n`→`\\n`，`\t`→`\\t`。

### 8.6 与 Windows 侧的差异

Windows 侧多了 `ID:` 字段（`AutomationId`）。Linux 的 AT-SPI 没有等价物，所以 Linux 格式化器不需要它。

Windows 侧的状态词表比 Linux 多 `settable` 与 `partially expanded`，少了 `focused` 之外的部分。具体取舍不明。

## 九、元素寻址：此前的结论需要更正

此前文档写的是：

> window2 的 `element_index` 是纯文本里的位置数字，树一变就静默点错。

**这个判断不完整。** 二进制里有完整的一组元素身份校验文案：

```
element <id> no longer exists in <window>
element <id> is not available in cached app state for <window>
element <id> has no cached bounds
element <id> no longer matches the cached target in <window>
element <id> no longer matches the cached runtime ID
element <id> no longer belongs to the cached target process
accessibility element ID space exhausted
```

这说明 helper 内部维护了一张 **element id → UIA 元素句柄**的注册表，并在每次按 id 操作时做**三重校验**：

1. `cached runtime ID` —— UIA 的 `RuntimeId`（跨进程唯一的元素身份）是否一致
2. `cached target process` —— 元素属主的进程是否没变
3. `cached target in <window>` —— 元素是否还挂在同一个父节点下

配合 `refresh UIA element target window` + `refresh UIA element target snapshot` 两条文案，可以还原出动作流程：

```
element_index 输入
  → 查注册表拿缓存的 UIA 句柄
  → refresh UIA element target window     （重新取窗口）
  → refresh UIA element target snapshot   （在窗口里重新找该 RuntimeId 的元素）
  → 校验 runtime ID / 进程 / 父节点
  → 都通过 → 执行动作
  → 任一失败 → 报 "no longer matches ..."，不执行
```

**所以 Sky 的 `element_index` 有运行时校验，会硬失败，不会静默点错。** 这与 full-desktop 的 `element_id` 是同一个模型，只是命名不同。

### 9.1 注册表里缓存的是什么：元素，不是坐标

`element <id> has no cached bounds` 这条文案容易被误读成「按 id 查坐标再点击」。**不是。** 缓存的是 UIA 元素句柄（元素对象本身），bounds 是从元素上现取的属性；报错的意思是「这个句柄取不到 BoundingRectangle」，不是「没有存下坐标」。

这一点由另外两条证据交叉确认：

**证据一：`InvokePattern` / `TogglePattern` / `SelectionItemPattern` 在二进制里出现 0 次。**

```
Invoke         ascii=0  utf16=0
ValuePattern   ascii=0  utf16=0
TogglePattern  ascii=0  utf16=0
SelectionItem  ascii=0  utf16=0
AutomationElement ascii=0 utf16=0
```

若 `click_element` 走 `InvokePattern.Invoke()`，这些 pattern 名必然以 COM 接口名形式出现在文件或其他错误文案里。它们完全缺席，说明 `click_element` **不走 pattern**。

**证据二：只有两个 pattern 被显式提到，且都是在「校验失败」的语境。**

```
element no longer exposes ScrollPattern
element no longer exposes ExpandCollapsePattern
```

配合次动作词典：

```
Raise / Scroll Up / Scroll Down / Scroll Left / Scroll Right / Expand / Collapse
unsupported secondary action: <x>; expected Raise, Scroll Up, Scroll Down,
  Scroll Left, Scroll Right, Expand, or Collapse
```

只有 `scroll_element` 与 `perform_secondary_action` 用 pattern。

### 9.2 因此 `click_element` 的实际路径是「元素 → 坐标 → SendInput」

```
element_index
  → 注册表查 UIA 元素句柄
  → 三重校验（runtime ID / 进程 / 父节点）
  → 从元素取 BoundingRectangle（失败则 "has no cached bounds"）
  → 校验该点落在目标窗口上（WindowFromPoint）
  → SendInput 在该坐标点击
```

这与 `set_value` 走 `ValuePattern.SetValue` / `RangeValuePattern.SetValue`（文案 `read UIA value read-only state`、`set UIA value`、`Cannot set a value for an element that is not settable`、`focus element before setting value`）形成对比：**`set_value` 是纯 UIA，`click_element` 是 UIA 定位 + 真实输入。**

这个设计有一个直接后果：**`click_element` 会抢焦点**，因为终点是 `SendInput`。它与 Sky 唯一可用的输入通道一致——整个 helper 只有 `SendInput`，所以任何「点」都是真实鼠标事件。

对我们的影响：如果按 ZCode 的三级阶梯做，`click_element` 可以走 `InvokePattern` 而不抢焦点，这是 ZCode 相对 Sky 的真实优势。但代价是 `InvokePattern` 的覆盖率不确定（本机实测各窗口都有 invoke，但 Chromium 内容区经常只有 `LegacyIAccessible`）。这条进 [parity-matrix](../02-design/parity-matrix.md) 作为「改」而不是「建」。

我此前把它和 `element_id` 对立起来是错误的。正确的对比是：

| | window2 `element_index` | full-desktop `element_id` |
|---|---|---|
| 绑定窗口 | 是（`window` 参数在每次调用里都带） | 是 |
| 运行时校验 | **有，三重**（runtime ID / 进程 / 父节点） | 有，未知即抛错 |
| 失效表现 | 硬失败，带明确文案 | 硬失败 |
| 真正的问题 | **id 的作用域是「最近一次 state」，但校验只保证「元素还是那个元素」，不保证「还是用户看到的那个状态」** | 无此问题（显式绑定） |

真正的差别在于：window2 的校验是「元素身份还在」，不是「你基于的观察还有效」。元素可能仍在同一位置、同一 RuntimeId，但界面语义已经变了（比如列表滚动后同一个按钮对应的行不同了）。这一层 Sky 没有防，靠 SKILL 里的「动作后重新观察」纪律来约束。

这正是我们在 `lunacua-protocol` 里设计 `observationId` 的原因：**把「你基于哪次观察」变成可校验的显式参数**。这不是推翻 Sky 的做法，是在它的基础上补上它缺的那一环。

## 十、输入路径

### 10.1 键名是多别名的一张表

二进制里有一段 1810 字节的别名串（无分隔符拼接）。别名是**同一个键的多种写法**，不是 `keysym → VK` 的两列表——VK 码是整数常量，不在字符串里。例如：

```
CONTROL / CTRL / CTRL_L / CONTROL_L / CTRL_R / CONTROL_R
SHIFT / SHIFT_L / SHIFT_R
ALT / OPTION / ALT_L / OPTION_L / ALT_R / OPTION_R
WIN / WINDOWS / META / COMMAND / CMD / SUPER / OS
KP_0 / KP0 / NUMPAD_0 / NUMPAD0 / NUM_0 / NUM0
F1 … F20
```

完整的键名清单（按串内顺序）：

```
CONTROL CTRL_L CONTROL_L CTRL_R CONTROL_R
SHIFT SHIFT_L SHIFT_R
ALT OPTION ALT_L OPTION_L ALT_R OPTION_R
WIN WINDOWS META COMMAND CMD SUPER OS
WIN_L WINDOWS_L META_L COMMAND_L CMD_L SUPER_L OS_L
WIN_R WINDOWS_R META_R COMMAND_R CMD_R SUPER_R OS_R
ENTER RETURN LINE FEED KP_ENTER NUMPAD_ENTER NUMPADENTER NUM_ENTER NUMENTER
TAB CLEAR SPACE ESC ESCAPE BACKSPACE DELETE DEL INSERT HOME BEGIN END
PRIOR PAGE_UP NEXT PAGE_DOWN UP DOWN LEFT RIGHT
MENU HELP SELECT PRINT SYS_REQ EXECUTE CANCEL BREAK
MODE_SWITCH SCRIPT_SWITCH PAUSE SCROLL_LOCK NUM_LOCK CAPS_LOCK SHIFT_LOCK
KP_DELETE NUMPAD_DELETE NUMPADDELETE NUM_DELETE NUMDELETE
PLUS EQUAL EQUALS MINUS HYPHEN UNDERSCORE COMMA LESS PERIOD DOT
FULL_STOP GREATER SLASH FORWARD_SLASH QUESTION SEMICOLON COLON
APOSTROPHE QUOTE SINGLE_QUOTE DOUBLE_QUOTE GRAVE BACKTICK TILDE
BRACKETLEFT BRACKET_LEFT LEFTBRACKET LEFT_BRACKET
BRACELEFT BRACE_LEFT LEFTBRACE LEFT_BRACE
BRACKETRIGHT … BACKSLASH BACK_SLASH BAR PIPE ; ` ~
KP_EQUAL NUMPAD_EQUAL … KP_MULTIPLY KP_STAR … KP_ADD KP_PLUS …
KP_SUBTRACT KP_MINUS … KP_DECIMAL KP_PERIOD KP_DOT …
KP_DIVIDE KP_SLASH … KP_0..KP_9 KP_SEPARATOR NUMPAD_SEPARATOR
F1..F20
```

解析在 **JS 层**只做 `split("+")` + trim（`E(i)` 与 `j(e)` 两个函数，后者是恒等函数），名字的归一化在 helper 里完成。

错误文案：`unsupported key: <name>`、`key is required`。

（`strings` 输出里会看到 `_Lkey is required`，多出的 `_L` 是常量池里相邻字面量的粘连，不是文案的一部分。原始字节确认字面量起点在 `key is required`。）

### 10.2 文本输入

`type_text` 走 `SendInput` 的 `KEYEVENTF_UNICODE` 路径（没有 `WM_CHAR`，没有 `PostMessage`）。UTF-16 转换的痕迹：

```
invalid utf-16: lone surrogate found
invalid utf-16: odd number of bytes
Windows stdin in console mode does not support non-UTF-16 input; encountered unpaired surrogate
" lies between surrogate codepoints
```

第三条是关键：它说明 **JS 侧的 NDJSON 传输要求字符串是合法 UTF-16**，孤立代理对会被拒绝在传输层，到不了 helper。

### 10.3 坐标输入的前置校验

坐标类动作（click/scroll/drag）在派发前有一整套校验：

```
read current window bounds before input
window bounds changed before coordinate input
window changed before coordinate input
coordinate input target is unavailable
window id no longer resolves to the requested coordinate input target
read restored window bounds before coordinate input
coordinate input geometry is unavailable
（<x>, <y>) is outside viewport { originX: <>, originY: <>, width: <>, height: <> }
（<x>, <y>) is outside window bounds { originX: 0, originY: 0, width: <>, height: <> }
（<x>, <y>) is over <app>, not target window <app>
failed to position cursor for <...> overlay: <...>
```

最后一条是**点击前用 `WindowFromPoint` 确认那个坐标点属于目标窗口**。若属于别的窗口（比如开始菜单弹出来了），拒绝执行并提示 `activate the target or take a fresh screenshot before retrying`。

这是「显示位置 = 投递位置」的运行时保证：覆盖层显示光标在 (x,y)，实际点击也在 (x,y)，且那个点确实在目标窗口上。

### 10.4 截图前置

坐标输入可以带 `screenshotId`。带了这个参数时：

```
unknown screenshotId <id>
no screenshots captured for <window>
no screenshot targets found for <window>
```

说明截图也是注册表管理的，并且**截图时的窗口几何信息会被缓存下来与动作时比对**（这就是 `window bounds changed before coordinate input` 的来源）。

## 十一、UIA 线程模型

`src\accessibility\monitor.rs` 是一个**专用 STA 线程**，负责全部 UIA 操作。主线程通过消息与它交互：

```
send element target request to accessibility monitor
wait for accessibility element target
send set value request to accessibility monitor
wait for accessibility set value
send secondary action request to accessibility monitor
wait for accessibility secondary action
request accessibility app window refresh
send window capture request / window capture timed out
```

它同时承担**无障碍结构变化**的观测，用于：

- 结构变化检测（判定 `window state changed`）
- 窗口打开事件（`accessibility window-opened`）

**它不负责用户输入检测。** 那件事由 2.2.1 节描述的「已知元素集合比对」完成，与这个线程无关。

此前本文写「事件通过 `SetWinEventHook` + `UiaRaise*` 拿到」是错的：`SetWinEventHook` 全二进制只有一个调用点，在覆盖层函数里订阅 `EVENT_SYSTEM_FOREGROUND`。这个 monitor 线程的观测来源只能是 UIA 客户端侧的事件（`IUIAutomation::AddAutomationEventHandler` 一类 COM 调用，不经过导出函数，因此导入表里看不到），或定期重读。二者无法从二进制区分。

启动失败的分级文案：

```
accessibility monitor did not start
accessibility window-opened handler did not become ready
accessibility monitor did not start
computer-use accessibility monitor failed: <err>
```

锁名：`accessibility cache revision lock`、`accessibility cache lock`、`accessibility window-opened lock`、`accessibility window-opened readiness lock`。

## 十二、系统光标管理器：一个独立进程

这是二进制里最精密的一块，`src\overlay\system_cursor_manager.rs`。

### 12.1 为什么需要独立进程

`SetSystemCursor` 是**全局**修改，改的是当前登录会话的系统光标。如果 helper 崩溃，光标就永久消失了。所以 Sky 把「抑制光标」这件事**外包给一个子进程**：

```
resolve helper exe path
--system-cursor-manager        ← 同一个 exe 的自调用参数
start system cursor manager
system cursor manager did not become ready
```

### 12.2 事件协议

用命名事件同步，前缀 `Local\CodexComputerUseSystemCursorManager-<pid>`：

```
-suppress       父进程 → 子进程：请抑制光标
-restore        父进程 → 子进程：请恢复光标
-shutdown       父进程 → 子进程：请退出
-ready          子进程 → 父进程：我起来了
-ack            子进程 → 父进程：收到并完成
```

错误文案：

```
missing parent pid
missing system cursor manager parent pid
missing system cursor manager suppress event
missing system cursor manager restore event
missing system cursor manager shutdown event
missing system cursor manager ready event
missing system cursor manager ack event
system cursor manager exited with <code> before acking <op>
system cursor manager did not ack <op>
system cursor manager did not become ready
system cursor manager did not exit after shutdown
failed to shut down system cursor manager: <err>
```

### 12.3 保活机制

```
create cursor overlay singleton mutex     ← CreateMutexW，防止多开
--parent-pid <PID>                        ← 父进程身份
```

子进程保持一个句柄指向父进程，父进程一死，句柄变成 signaled，子进程立刻 `restore system cursor on exit`。这就是「helper 崩溃后光标能回来」的保证。

另有 `GetModuleHandleW failed` 与 `resolve helper exe path`：子进程用自身 exe 路径重新启动，不需要额外的二进制。

### 12.4 恢复的完整性

```
reset system cursors from active Windows cursor schemes
system cursor restores
failed to re-suppress system cursor after display change: 
recreate cursor overlay window
after destroying stale cursor overlay window
```

**可确定的部分**：`SystemParametersInfoW` 在导入表里，`SetSystemCursor` 与 `CreateCursor` 也在（`replace system cursor <n>`、`create blank cursor <n>`）。第一条文案明确说「从当前活动方案重置系统光标」，这对应 `SPI_SETCURSORS`——一次调用恢复全部光标，不需要逐个保存原句柄。

**不可确定的**：`SPI_SETCURSORS` 这个常量名（`0x0057`）不在字符串里，因为是整数常量。「从方案重置」与「逐个保存后再 SetSystemCursor 回去」都能产生上述效果，前者更符合文案措辞。这条按**推断**对待。

`display configuration changed` / `system resumed:` 说明它订阅了显示器配置变化与电源恢复事件，这两种情况下系统光标会被 Windows 重置，需要重新抑制。

## 十三、覆盖层的设备丢失恢复

```
_cursor overlay rendering operation failed after likely device loss; recreating overlay window: <err>
retry cursor overlay rendering operation after recreate: <err>
recreate cursor overlay after <n>
```

D3D 设备丢失（TDR、驱动更新、远程桌面切换）会让整个 DirectComposition 树失效。Sky 的做法是**销毁整个覆盖层窗口并重建**，然后重试那次渲染操作。这条路径有明确的失败处理，说明它是被真实故障逼出来的。

配合 `DwmFlush`（在每次绘制后调用，确保合成完成）：

```
DwmFlush <status>
```

WARP 软件渲染回退：

```
hardware
WARP
unknown
CODEX_CUA_CURSOR_FORCE_WARP    ← 强制 WARP 的环境变量
```

`D3D11CreateDevice` 失败时退回 WARP。这解释了为什么 `CODEX_CUA_CURSOR_FORCE_WARP` 这个调试开关存在。

## 十四、会话与预算

```
SessionCacheEnvelope { session_id, turn_id }
x-oai-cua-request-budget-ms
computer-use request budget exhausted
window id out of range: <n>
```

`x-oai-cua-request-budget-ms` 既是 JS 传输层加的 meta 键，也是 helper 侧读的预算值。每个请求带自己的超时预算，超了报 `computer-use request budget exhausted`。

`window id out of range` 说明 window id 也是注册表分配的序号，不是 HWND 直接转换——有范围检查。

## 十五、中断机制

三层：

```
1. 键盘钩子检测物理 Escape
   → src\input\interruption.rs
   → failed to install keyboard hook

2. 回合结束事件
   → Local\CodexComputerUseTurnEnded-<session>
   → signal computer-use turn-ended event

3. 中断标记文件
   → <CODEX_HOME>/cache/computer-use/interrupts/<conversation>/<turn>/
   → create computer-use interrupt marker directory
   → write computer-use interrupt marker
```

退出码 `130` 是中断的标准退出码（`helper_transport.js` 里判定）。JS 层收到 130 时会把所有待处理请求 reject 成那条固定的长文案。

## 十六、协议参数的权威来源

binary 里的 serde 结构体清单就是 wire 格式的定义：

```
Request                  { id, method, params, meta }
WindowApiWindow          { app, id, title }             ← 3 个字段
GetWindowStateParams     { window, include_text, include_screenshot }
WindowParams             { window }
WindowLookupParams       { app?, id }
LaunchAppParams          { app }
PerformSecondaryActionParams { window, element_index, action }
SetValueParams           { window, element_index, value }
ElementClickParams       { window, element_index, click_count, mouse_button }
ElementScrollParams      { window, element_index, direction, pages }
ScrollParams             { window, x, y, scrollX, scrollY, screenshotId? }
DragParams               { window, from_x, from_y, to_x, to_y, screenshotId? }
PressKeyParams           { window, key }
TypeTextParams           { window, text }
StartAudioRecordingParams{ max_duration_ms }
```

方法名全表（`.rdata` 里是一段连续无分隔符的字符串，此处按可读边界断开）：

```
start_audio_recording  stop_audio_recording  get_window_state  list_apps
launch_app  list_windows  get_window  diagnostic_state  activate_window
perform_secondary_action  set_value  click_element  scroll_element
click  drag  scroll  type_text  press_key  close  end_turn
```

字符串的物理先后顺序不等于分发顺序（无分隔符，无法从二进制确定）。与 JS 层 `computer_use_client_base.js` 的方法调用逐条比对，20 个全部对应，无缺漏。

`unsupported method: <name>` 是未知方法的响应。

`right double click is not supported` 说明 `click_count=2 + mouse_button=right` 这个组合被显式拒绝。

## 十七、诊断状态

`diagnostic_state` 方法返回的字段集（从字符串表还原）：

```
app, title, windows, screenshots, accessibility,
cacheDiagnostics: {
  zIndex, url, originX, originY, width, height, appId, processId,
  rootHwnd, inputHwnd, processName, bounds,
  snapshotRevision, accessibilityRevision, accessibilitySnapshotCount,
  captureCachedSessionCount, lastCaptureInvalidationReason
}
```

这组字段本身就是一份**设计清单**：helper 认为值得观测的东西，就是它需要维护的状态。其中几条值得直接借鉴：

| 字段 | 含义 |
|---|---|
| `rootHwnd` vs `inputHwnd` | 窗口的根句柄与实际接收输入的句柄分开记录（UWP / 多进程窗口） |
| `snapshotRevision` vs `accessibilityRevision` | 截图与无障碍树有各自的版本号，不是一个 |
| `captureCachedSessionCount` | 有多少个缓存的截图会话 |
| `lastCaptureInvalidationReason` | 上次截图缓存失效的原因 |

`captureCachedSessionCount` 与 `computer-use cached capture session failed` 证明**截图会话是缓存的**，不是每次都新建 WGC 会话。这与 `FrameArrived timed out` 一起说明：它订阅 `FrameArrived` 事件等新帧，而不是轮询 `TryGetNextFrame`。

## 十八、对我们实现的影响

### 18.1 必须更正的旧结论

| 旧结论 | 事实 |
|---|---|
| Sky 输入走 UIA → PostMessage → SendInput 三级阶梯 | **只有 SendInput**。PostMessage 在导入表里不存在 |
| Sky 的 `element_index` 无校验、静默漂移 | **有三重运行时校验**（runtime ID / 进程 / 父节点），会硬失败 |
| 用户输入检测靠全局输入钩子 | **不是钩子也不是事件**。是「当前元素集合 vs 上次观察记录的集合」的比对（已反汇编确证） |
| `click_element` 走 `InvokePattern` | **不走 pattern**。二进制里 `InvokePattern` 出现 0 次；元素只用来取 bounds |
| `stdin line exceeded 1 MiB` 是 window2 的限制 | 属于 **Swift helper**（`windows_desktop`），Rust helper 无对应文案 |

### 18.2 可以直接照搬的设计

| 机制 | 价值 | 证据等级 |
|---|---|---|
| 树遍历的三条硬截断（`max_depth=199` / `child_limit=499` / `cycle`） | 防爆保护的现成参数 | 反汇编确证 |
| 子节点边界框去重（完全被父包含则丢弃） | 免去无意义容器节点 | 反汇编确证 |
| 「已知元素集合」比对的失效检测 | 无需全局钩子，纯 UIA 数据，跨进程安全 | 反汇编确证 |
| `SendInput` 返回数校验 + `sizeof(INPUT)=40` | 静默失败的唯一检测手段 | 反汇编确证 |
| 截图会话缓存 + `FrameArrived` 订阅 | 避免每次重建 WGC 会话 | 字符串 |
| `WindowFromPoint` 点击前校验 | 「显示位置 = 投递位置」的运行时保证 | 字符串 |
| 剪贴板写后读回校验 | 防剪贴板抢占，成本极低 | 字符串 |
| 系统光标管理器独立进程 + 命名事件 + 父进程句柄 | 崩溃安全的正解 | 字符串 |
| 元素三重校验 | 比单纯的 id 映射可靠 | 字符串 |
| UWP 下钻子窗口（`EnumChildWindows`） | 解决单应用多进程的窗口归属 | 导入表 + 字符串 |
| 窗口枚举按类名 + 进程名双过滤 | 噪声窗口是窗口级，不是进程级 | 字符串 |
| 元素 → bounds → 坐标 的统一路径 | `elementIndex` 与 `x/y` 两条入口最终走同一条校验与派发 | 反汇编确证 |
| `SetWindowDisplayAffinity` 让覆盖层不被自己截到 | 免去截图时剔掉自绘内容的麻烦 | 导入表 + 调用点 |

### 18.2.1 关于「已知元素集合」这条要谨慎

照搬它有前提：**必须能可靠地枚举「当前所有可访问元素」**。Sky 用 `0x6029e` 把元素转成键，具体键是什么（RuntimeId？名称+位置哈希？）还没追出来。

如果键包含位置，那么窗口被拖动或滚动都会触发误报；如果键只有 RuntimeId，那么用户打开新菜单能被发现、用户改已有元素内容则发现不了（这正是 2.2.1 分析的局限）。

luna-cua 要做这条，必须先定义清楚「什么算界面被改动」。Sky 的语义是「出现了不认识的新元素」，我们至少要做到同样精确，并且比它多覆盖「同一元素内容被改」这一类。

### 18.3 我们不做的部分

```
policy\auth.rs          Codex 鉴权
policy\managed.rs       远程策略
policy\url_policy.rs    浏览器 URL 黑白名单
codex\notify_config.rs  Codex 配置写入
audio.rs                WASAPI 录音
overlay\                本期不做
```

若不做 overlay，`src\overlay\system_cursor_manager.rs` 也没有意义——光标抑制的唯一目的是让自绘光标可见。两者在 luna-cua 都已实现。

## 十八点五、实现补完：实现过程中实测出的行为（Sky 二进制里没有的部分）

Sky 的源码不可得，所以它是怎么处理下面这些情况的无法从二进制读出。本实现
遇到并解决了，结论与证据一并记在这里，作为对 Sky 行为的**补充**而不是复现。

### A. 代理对必须按「双下双上」顺序发送

`KEYEVENTF_UNICODE` 输入 emoji 时，高代理与低代理的 keydown 必须连续：

```
down(0xD83D) down(0xDE00) up(0xDE00) up(0xD83D)
```

按 `down(hi) up(hi) down(lo) up(lo)` 发送，Win32 `EDIT` 控件里存成两个
U+FFFD。

**判据**：Win+R 运行对话框（原生 `EDIT`）输入 `abc 中文 😀`，两种顺序各三轮。
改正后每次都是 `abc 中文 😀`。

### B. `IWICStream::InitializeFromMemory` 的 `Stat().cbSize` 是容量不是长度

用 `Stat` 取 JPEG 字节数会拿到预分配缓冲区大小（等于容量），读出来是「JPEG
头 + 一大段零」。正确的是 `Seek(0, STREAM_SEEK_CUR)` 的返回位置。诊断现象：
`file` 报 `JPEG image data` 但解码失败，长度恰好是容量。

### C. WIC 的 `ImageQuality` 是 0.0~1.0

传 80（常见的「质量 80」写法）会让 `IWICBitmapFrameEncode::Initialize` 返回
`WINCODEC_ERR_VALUEOUTOF_RANGE` (0x88982F05)，错误信息不含取值范围提示。

### D. `PROPBAG2.dwType` 必须是 `PROPBAG2_TYPE_DATA`(1)

填 0 时，`IPropertyBag2::Write` 返回成功，但随后
`IWICBitmapFrameEncode::Initialize` 报同一个 `0x88982F05`。错误点在两步之外，
从报错位置看不出是属性包的问题。

### E. JPEG 编码器只接受 24bppBGR

32bppBGR 源必须过一次 `IWICFormatConverter`。`SetPixelFormat` 会**静默改写**
传入的 GUID 为它支持的格式，把返回的 GUID 与请求的比较就能发现；不比较就会
在下一次 `WriteSource` 得到一张错色的图。

### F. `ShowWindow(SW_RESTORE)` 不能恢复所有「最小化」窗口

Windows Terminal 处于「被移到屏幕外 + 最小化」的混合状态：`IsIconic` 为 true，
`ShowWindow(SW_RESTORE)` 后仍为 true，几何还在 `(-31992,-32000)`。只能
`SetWindowPos` 移到工作区内。

### G. 「最小化-还原」不能用来绕过焦点窃取防护

先 `SW_MINIMIZE` 再 `SW_RESTORE` 确实能让 `SetForegroundWindow` 成功，但它
**改变了窗口的显示状态**：最大化的窗口还原成普通尺寸；本机实测还把同一
显示器上的其他可见窗口一并带离了桌面。

正确的做法是 `AttachThreadInput` 到当前前台线程：

```
foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), null)
AttachThreadInput(GetCurrentThreadId(), foreground_thread, true)
SetForegroundWindow(target)
AttachThreadInput(..., false)          // 必须解除
```

这条路径不改变任何窗口的显示状态。

### H. UIA 的 `TextPattern` 不在窗口根元素上

`DocumentRange()` 在笔记本、编辑器的**文档元素**上，不在窗口根元素上。
用 `FindFirst(TreeScope_Descendants, IsTextPatternAvailable=true)` 找到持有者，
再对它取 pattern。对根元素直接取会得到「不支持该 pattern」。

### I. 显示器级截图必须先把目标激活

WGC 抓的是屏幕上实际合成出来的画面。目标被别的窗口盖住时，按它的矩形裁剪
得到的是那个窗口。截图前必须 `activate`，并丢弃缓存的 WGC 会话——焦点切换
后新的一帧要等合成器推进，复用旧会话会拿到切换前的画面。

### J. `FindAll` 与 `FindAllBuildCache`

UIA 的 `FindAll` 返回的元素**不带缓存**，随后读 `CachedXxx` 全部返回空。
必须用 `FindAllBuildCache`，缓存请求才会应用到返回的每个子元素上。
（这一点在 7 节已记录，此处作为同类陷阱的汇总。）

## 十九、仍不可恢复的部分

三项旧缺口已在下面「十九点五」一节闭合。当前仍未取出的：

| 项 | 为什么 | 能不能再挖 |
|---|---|---|
| UIA 超时值 | COM 调用通过虚表，超时是 `IUIAutomation2` 上的 `SetConnectionTimeout` 实参 | 可能 |
| JPEG 质量值 | `BitmapTypedValue.Create` 的实参 | 可能 |
| 键名 → VK 映射表 | 表在 `.rdata` 里是数据，可逐项解 | 可能，工作量大 |
| 应用词典的引用点 | 三份词典只有本体，使用处没有文案 | 难 |

**方法论**：`.pdata` + 反汇编这条路对剩下的项都适用。只要是对固定数据的比较，立即数就在代码里。真正不可恢复的只有「需要跑起来才知道」的行为，比如某个应用会不会真的暴露无障碍元素。

这些需要我们自己定，并用实测调整。

## 十九点五、三项旧缺口的结论

### 已知元素集合的键：RuntimeId，经 SipHash 哈希

`0x6029e` 被判定为 SipHash——Rust 默认 `Hasher` 的实现，常量可以直接认：

```
0x736f6d6570736575  "somepseudo"
0x646f72616e646f6d  "dorandom"
0x6c7967656e657261  "lygenera"
0x7465646279746573  "tedbytes"
```

它被 hashbrown 当 `BuildHasher` 用，map 布局是 SSO 变体（`+0` bucket 指针、
`+8` mask、`+0x18` 长度），条目步长 `0x28`（`0x41514` 的
`imul rax, r11, 0x28`）。

键是什么由调用点确定：

| 调用点 | 操作 |
|---|---|
| `0x6248d` | 插入 |
| `0xa8861` | 变更检测时查表 |
| `0xaa0c9` | 删除 |

`0xaa0c9` 遍历一个 **RuntimeId 数组**，逐项从 `+0x278` 处的 map 里删除。被删
的键来自 `GetRuntimeId()` 的返回值——**集合的键就是 RuntimeId**。

`0x9b635` 的插入点按 `add rsi, 0x38` 步进元素结构，键是该结构的第一个字段，
与前面的 RuntimeId 结论一致。value 是 40 字节。

这条结论的含义：**键不含位置和名称**。窗口被拖动、元素被移到别处都不算「界面
被改动」；只有 RuntimeId 集合本身变化（新元素出现、旧元素消失）才触发。这与
2.2.1 的分析一致，也确认了那条局限是设计选择而非实现缺陷。

### 子节点阈值：101 是取出上限，499 是折叠阈值

见 7.3 节「规则二」的更正。`r12` 是**元素个数**而非字节长度，三级语义为
`≤100 全收 / 101~498 收前 100 / ≥499 整层折叠`。

### `CaptureCache` 失效策略：失败即丢弃，无 TTL，无版本比较

入口是 `0x3d3f6`（`capture_window`）。它不碰任何时间源——整个函数、缓存查
找 `0x3ef0f`、会话构造 `0x3f945` 内没有 `QueryPerformanceCounter`、
`GetTickCount*`、`Sleep`、`Wait*`。**缓存没有过期时间。**

失效只由两条路径触发：

1. **`0x3f945` 内的帧池重建**。缓存命中后先取 `GraphicsCaptureItem.Size`
   （`0x3f97f` 调 `0x3fd0b`），与缓存货的 `+0x18`/`+0x1c` 两个 int 比较
   （`0x3f9b2`）。不等时调 `Direct3D11CaptureFramePool::Recreate`（虚表
   `+0x30`，错误串 `Direct3D11CaptureFramePool.Recreate failed`），成功后把新
   尺寸写回 `+0x18`/`+0x1c`。**尺寸变化只重建帧池，会话继续用。**
2. **任何一步失败就整条丢掉**。`0x3da28` 打日志
   `computer-use cached capture session failed: ` 之后，`0x3db03` 起把整个
   `CaptureSession` 重新构造一遍（`GraphicsCaptureItem` →
   `CreateForMonitor` → `Direct3D11CaptureFramePool.CreateFreeThreaded` →
   `CreateCaptureSession`），旧对象在 `0x3daf5` 的 `call [rax]`（Release）处释放。

调用方 `0x3d3f6` 里那条路径（`0x3d9f0 cmp qword [rsp+0x170], -1; jne 0x3e2fc`）
的语义是「缓存返回了 Ok 或 Err，两者都走同一段收尾」。缓存未命中时（`0x3ef0f`
返回 `-1`）直接跳到 `0x3dafa` 的新建路径。

**结论：失效原因是「上一次取帧失败」，不是「会话变旧」。** 没有基于时间的过期，
也没有版本号比较。`lastCaptureInvalidationReason` 的写入点没有定位到具体函数，
但从「唯一会丢弃整条会话的路径就是失败日志」这一点看，它记录的只能是失败原因。

luna-cua 的 `Capturer::invalidate()` 是显式调用（`observe` 里激活窗口后调
一次），比 Sky 保守：Sky 只在失败后重建，我们额外在每次观察前主动丢弃，因为
焦点切换后旧会话的第一帧可能是切换前的画面（18 点五 I 条的实测结论）。

## 二十、反汇编工具链

复现上述结论的最小工具集（无需 Ghidra/IDA），在本机实测跑通：

```python
# 1. 解析 PE 段表，拿到 RVA → 文件偏移
# 2. 读 .pdata：每 12 字节是 (RVA_BEGIN, RVA_END, UNWIND_INFO_RVA)
#    共 2827 项 → 全部函数边界
# 3. capstone 线性反汇编每个函数的 [begin, end) 区间
# 4. 对每个 lea reg, [rip+disp] 解出目标 RVA，按长度前缀解码字面量
```

关键细节：

- **字符串常量池使用长度前缀编码**，`0x0B` + 11 字节 = `"child_limit"`。`lea` 给出指针、紧随其后的 `mov r8d, N` 给出长度，两者结合才是完整字面量。`strings` 输出里看到的粘连正是这个原因。
- **Win32 调用走 `jmp [rip+disp]` 跳板**，共 302 个，散布在 `.text` 尾部。跳板本身不在任何 `.pdata` 覆盖的函数里，所以按函数边界扫描找不到它们。要线性扫整个 `.text` 找 `FF 25` + disp32。
- **符号表为空**，所有名字都要靠字符串引用或导入表反查。

函数定位技巧：先按「引用了哪批字面量」筛选函数，再逐个反汇编。引用树格式字面量的函数只有两个，一步就能定位到遍历器和格式化器。

反查调用关系时注意：`capstone` 在 `CS_MODE_64` 下对 `jmp [rip+disp]` 的 `disp` 是从**指令末尾**起算的（`ins.address + ins.size + disp`），不是从指令起始。这一点搞错会漏掉全部导入调用。

## 相关文档

- [sky-anatomy.md](sky-anatomy.md) —— 整体结构
- [sky-api-surface.md](sky-api-surface.md) —— 四种 client 的方法清单
- [../03-protocol/sky-transport.md](../03-protocol/sky-transport.md) —— 传输协议
- [../04-platform/windows-native.md](../04-platform/windows-native.md) —— 我们自己的 Windows 实测数据