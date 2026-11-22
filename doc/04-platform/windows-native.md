# Windows 原生能力实测

本机实测数据。环境：Windows 10 Pro for Workstations 24H2 / Build 26100，Session 1，非管理员，单显示器 2560×1440@120DPI，WSL2。

探针脚本与日志：`C:\Users\31899\AppData\Local\Temp\probe_luna\`（32 个 `probe*.ps1` + `cs/` 下的 C# 实验）。

## 结论先行

**「不抢前台焦点」在 Windows 与 macOS 都不成立。** 这是本次调研最重要的产品结论。

- Sky 在 Windows 上就是**激活后 SendInput**（证据见下）
- cua-driver 的注释自己承认 `background` 只在 Linux 生效（`cua_driver_contract.d.ts:1113`）
- ZCode 的三级阶梯里，后台档对 Chromium / WinForms / Qt / GTK 结构上不可用

产品承诺必须相应下调为「**读操作不打扰，写操作可短暂激活并还焦**」。

## 输入通道能力矩阵

这是整个项目最关键的判定表。

| 通道 | 能否后台 | 实测结果 |
|---|---|---|
| `SendInput`（含 `KEYEVENTF_UNICODE`） | **完全不能** | A/B 双窗口测试：A 在前台 → 文本落 A；B 切前台 → 落 B。SendInput 无 target 概念 |
| `PostMessage(WM_CHAR)` 到具体子窗 | **能** | WinUI3 记事本 `RichEditD2DPT` 子窗，前台在别处，ASCII/CJK/emoji 全部落地（hex 校验 `e4b8ad e69687 f09f9880`），前台不变 |
| `PostMessage(WM_LBUTTONDOWN/UP)` | **能**（视框架） | WinForms 按钮后台点击生效（`clicks=1`），前台不变 |
| `UIA ValuePattern.SetValue` | **不稳定** | 后台可写入并读回，但**两次采样中 1 次抢走前台**（probe42：run1 stole=False，run2 stole=True；probe18 也 stole=True） |
| `UIA InvokePattern/TogglePattern` | 一般能，不抢焦点 | WinForms 按钮 `Invoke()` 生效且前台不变 |
| `WM_MOUSEWHEEL` | **基本不能** | ZCode 35 组合探针：10 个场景**全失败**；只有 WPF/WinUI3 根窗接受 `SB_*` |

### `SetForegroundWindow` 的现实

非前台进程调用 `SetForegroundWindow(目标)` 会返回 `False` 且前台不变（对记事本实测失败，对 shell 窗口成功）。

这是 Windows 的焦点窃取防护。绕过方式（`AttachThreadInput` 等）都存在副作用，Sky 用了这个 API 但同样受限于系统策略。

**因此「后台静默输入」不是工程难点，是平台不允许。** 不要在文档或产品承诺里写「不抢焦点地输入」。

## UIA 树性能实测

| 目标 | 节点数 | 耗时 |
|---|---|---|
| Notepad | 36~37 | 13~18 ms |
| Edge（ChatLuna 页面） | 191 | 30 ms |
| ChatGPT webview | 378 | 41 ms |
| **VS Code** | **13** | — |
| **QQ** | **2** | — |

顶层窗口枚举：55 ms / 13 窗。

### 关键发现：Chromium/Electron 默认不暴露渲染树

VS Code 只有 13 个节点、QQ 只有 2 个节点，是因为渲染进程的无障碍**默认关闭**。

Chromium 侧是在收到 `WM_GETOBJECT` 且 `UiaRootObjectId = -25` 后才建树。实测某 Edge 窗口在被探过后从 37 节点涨到 191 节点，但复测时 before/after 都是 191（激活已持久化），因果链未被严格控制变量隔离 → **【推断】**。

工程含义：首次访问 Chromium 系应用前要主动发 `WM_GETOBJECT(-25)` 激活其无障碍树，否则拿到的树没用。兜底是截图 + OCR（本机 Windows OCR 可用：`zh-Hans-CN`/`en-US`/`en-GB`，`MaxImageDimension=10000`）。

### RuntimeId 的稳定性

两次快照 **37/37 完全一致**，但只有 **8/37** 元素有非 0 的 `NativeWindowHandle`。

含义：可以用 RuntimeId 做一次观察内的 key，但**不能做跨会话的持久主键**——大多数元素根本没有稳定的原生句柄。

Sky 的用法与此并不冲突：它在**同一次观察的存活期内**用 RuntimeId 重新定位元素并比对，只回答「这个元素是否还活着」。这正好落在「一次观察内」的稳定范围内。跨进程重启、跨会话的持久身份 Sky 也没有尝试用 RuntimeId 提供。

## 截图

| 方式 | 结果 |
|---|---|
| `IGraphicsCaptureItemInterop::CreateForWindow` | 成功，`item.Size=1484×824`，2.5s 内拿到帧 |
| 被完全遮挡时 | **仍能拿到帧**（前景是终端，仍 `frames_in_2.5s=1`） |
| 最小化时 | `item.Size` 塌成 185×27，**0 帧** |
| `PrintWindow(PW_RENDERFULLCONTENT=2)` | 对被遮挡的 WinUI3 记事本也成功（非白采样点 4351） |

**重要更正**：Sky 用的是显示器级 WGC + 裁剪（二进制里只有 `CreateForMonitor` 的错误串，没有 `CreateForWindow`）。但这不代表窗口级不可行——独立探针证明 `CreateForWindow` 在本机可用且**抗遮挡**，这比显示器级裁剪更好。

Sky 的完整截图链路（二进制取证，见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第 2.4 节）：

```
MonitorFromWindow → GetMonitorInfoW → CreateForMonitor
  → Direct3D11CaptureFramePool.CreateFreeThreaded → FrameArrived
  → SoftwareBitmap.CreateCopyFromSurfaceAsync
  → BitmapEncoder.CreateAsync("image/jpeg") + Insert("ImageQuality", ...)
  → BitmapEncoder.BitmapTransform（按窗口矩形裁剪）
  → InMemoryRandomAccessStream → DataReader → base64
```

输出 **JPEG**（`image/jpeg` 出现，`image/png` 不出现），编码时带 `ImageQuality` 属性。

会话是**缓存复用**的：诊断字段里有 `captureCachedSessionCount` 与 `lastCaptureInvalidationReason`，错误文案有 `computer-use cached capture session failed`、`FrameArrived timed out`。说明它订阅 `FrameArrived` 等新帧，而不是轮询 `TryGetNextFrame`，并且不每次观察都重建会话。

【推断】Sky 选显示器级可能是因为多显示器/跨屏窗口的裁剪逻辑更统一，而非窗口级不可用。

### 坑

1. WGC 必须 MTA 线程 + D3D11 device，`FrameArrived` 要 `CreateFreeThreaded` 才不会死锁
2. 首帧可能 1~2s（实测 2.5s 内只到 1 帧）→ 需要帧缓存/复用 session（Sky 实测有此机制：`captureCachedSessionCount`）
3. 最小化必然失败，要显式拒绝或先 `SW_RESTORE`
4. DPI：WGC 给**物理像素**，UI 坐标要**逻辑像素**
5. Win10 1809 以下 `SetIsBorderRequired` 不存在，要 `ApiInformation.IsWriteablePropertyPresent` 守（Sky 确实这么做）

## 文本输入：中文 / emoji

| 路径 | 结果 |
|---|---|
| `SendInput` + `KEYEVENTF_UNICODE` | **实测** CJK+emoji 完整落地（`Chinese中文 Test 😀`，18 UTF-16 单位，36 次 SendInput 全部返回） |
| `PostMessage(WM_CHAR, wParam=codeunit)` | **实测** CJK 与**代理对 emoji 都成功**（分两个 WM_CHAR 发 `0xD83D`、`0xDE00`） |
| 剪贴板 + `Ctrl+V` | Sky 的做法，带写后读回校验 |

### 必踩的坑：`INPUT` 结构体大小

**Win32 的 `INPUT` 在 x64 是 40 字节**。用 28 字节的旧定义会让 `SendInput` 返回 0 **且 `GetLastError() == 0`**——静默失败，最难查。

C# 里必须用显式布局：

```csharp
[StructLayout(LayoutKind.Explicit)]
struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MOUSEINPUT mi; ... }
```

### IME

**不要试图驱动 IME。** 中文没有键盘布局问题（Unicode 直投绕开布局），但输入法的候选窗/组字窗是独立顶层窗口（`Default IME`、`MSCTFIME UI`、`InputSiteWindowClass`），会污染窗口枚举和截图。

### 框架矩阵

哪些应用不吃哪条通道是**无穷尽的**。ZCode 维护一张 class-name 表并靠 fixture 证据才加条目。可复用的结论：

- Chromium/Electron 内容区不吃 `WM_CHAR`，需要前台 SendInput
- WPF 忽略 post 的指针消息除非真实光标在窗口上
- WPF/XAML 只从系统输入队列取键盘
- `WM_KEYDOWN` 无法表达 Ctrl/Shift 组合，也不更新 `GetKeyState` → 组合键必须降级到前台
- VCL 丢弃拖拽；WinForms TrackBar 控件级丢弃
- GTK3 无 atk-bridge，结构上不可用

## 窗口枚举

| 项 | 实测 |
|---|---|
| `EnumWindows` 结果 | 328 个顶层窗 |
| 可见 | 29 |
| cloaked | 16 |
| 最小化 | 4 |

### 必须用的 API

```c
EnumWindows + IsWindowVisible + GetWindowThreadProcessId
GetWindowLongPtrW(GWL_EXSTYLE)
DwmGetWindowAttribute(DWMWA_CLOAKED = 14)              // 区分虚拟桌面 vs shell 隐藏
DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS = 9) // 真实边框
```

### 更正：`GetWindowRect` 与 `DWMWA_EXTENDED_FRAME_BOUNDS` 的差异有两个来源

第一版记「实测差 87 px」，把两个不同原因混成了一个。核实后的正确结论：

**来源一：DPI 虚拟化（大差异）**

```
GetWindowRect              = (320,320)-(1518,985)   宽 1198
DWMWA_EXTENDED_FRAME_BOUNDS = (407,400)-(1891,1224)  宽 1484
```

`1484 / 1198 = 1.2387 ≈ 1.25`

这不是边框差，是**进程没有声明 DPI 感知时，`GetWindowRect` 返回被虚拟化（1/1.25）的坐标，而 DWM 返回物理像素**。换算是 `1198 × 1.25 = 1497.5`，接近 1484（差值是真实边框）。

**来源二：不可见的调整边框（小差异）**

在 DPI 感知已声明的前提下重新测同一类窗口：

```
GetWindowRect              宽 420
DWMWA_EXTENDED_FRAME_BOUNDS 宽 404
差 16 px
```

这才是纯粹的边框差。

### 因此正确的处理顺序是

1. **先声明 DPI 感知**（`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`）
2. **再用 `DWMWA_EXTENDED_FRAME_BOUNDS`** 取窗口真实可见边界

两件事都不能省。只做第 2 条而不做第 1 条，得到的是物理像素的边框，但你在别处用 `GetSystemMetrics` 拿到的还是虚拟坐标——**坐标系会分裂**。

只做第 1 条而不做第 2 条，边界会多出 16px 的透明调整边框，坐标点击会偏。

**这条错误的影响**：如果按「边框差 87px，减掉就好」去实现，在 100% DPI 的机器上会偏 87px，在 125% 机器上会恰好看起来对——**这个 bug 只在别人的机器上出现**。

### `DWMWA_CLOAKED` 的值

- `1` = 在另一个虚拟桌面
- `2` = shell 隐藏

### 必须过滤的噪声窗口

本项目实测的名单：

```
DummyDWMListenerWindow
ThumbnailDeviceHelperWnd
IME
MSCTFIME UI
Default IME
Input Occlusion Window
Backstop Window
Program Manager
Taskbar
```

Sky 内置的名单（二进制取证，见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第三节）与上面高度重合，但多两条：

```
Windows.UI.Core.CoreWindow
Windows.UI.Core.AppWindow
```

这两条是 **WinRT 类名**，不是窗口标题。Sky 的过滤逻辑同时匹配 Win32 类名与 WinRT 类名，两者都要。

Sky 还按进程名过滤：

```
LockApp.exe                 ← 锁屏
ApplicationFrameHost.exe    ← UWP 宿主
_proxy.exe
```

### UWP 的双进程问题

实测：外层 `ApplicationFrameWindow` pid=29940，内层 `Windows.UI.Core.CoreWindow` pid=20836。

**一个应用可能横跨多个进程**——所以不能用 `app` 做窗口身份，必须用 `(app, window_id)` 复合键。

Sky 的解法（二进制取证）：导入表里有 `EnumChildWindows`，错误文案有 `no packaged app child window found`。即枚举到 `ApplicationFrameHost.exe` 的窗口后，**下钻到子窗口找到真正的内容窗口**，用子窗口而不是外层框架窗口作为操作目标。

这解释了为什么 `ApplicationFrameHost.exe` 在进程黑名单里而 UWP 应用仍可操作：被排除的是「框架窗口作为目标」，不是「这个进程的所有窗口」。

## 高 DPI（最容易被低估的坑）

**实测**：同一台机器，DPI-unaware 的 PowerShell 看到 `SM_CXSCREEN=2048, SM_CYSCREEN=1152`；调用 `SetProcessDpiAwareness(2)`（PER_MONITOR_AWARE）之后变成 `2560×1440`，`GetDpiForSystem()=120`。

**1.25× 的静默偏差。**

- `GetDpiForWindow` 对记事本返回 **120**（125% 缩放）
- `GetDpiForMonitor(MDT_EFFECTIVE_DPI)` 在未声明感知时返回 96
- **同一个 API 返回 96 还是 120，取决于你有没有先声明 DPI 感知**

### 处理规则

1. helper 进程启动**第一件事**：`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`
2. **不要用 `SetProcessDPIAware`** —— 它在混合 DPI 多屏下是错的
3. 之后所有坐标统一为**物理像素**，对外 API 显式标注
4. 截图（WGC）天然是物理像素

Sky 的 `Screenshot` 结构区分了 `originX/originY/width/height`（注释写 logical pixels）与真实位图尺寸 → 说明它也踩过这个坑。

## 剪贴板

**实测**多格式往返成功：

```
clip_formats = Bitmap, Bitmap, Rich Text Format, System.String, UnicodeText, Text
→ 换成 REPLACEMENT
→ 恢复后 restored_text=ORIGINAL_TEXT, has_rtf=True, has_image=True
```

坑：

1. 剪贴板是**延迟渲染**的：拿 `IDataObject` 的格式时对方进程可能已退出，必须立刻 `OleFlushClipboard` 或深拷贝
2. `CF_HDROP`、私有格式复制成本高
3. 被别的进程打开时 `OpenClipboard` 失败要重试
4. Sky 的做法是「先写 → 读回校验 → Ctrl+V」，**这个校验必须抄**。二进制取证确认了完整链路：`OpenClipboard` + `EmptyClipboard` + `GlobalAlloc` + `GlobalLock` + `SetClipboardData`，然后用 `GetClipboardData` 读回比对，不匹配报 `clipboard did not contain requested text after setting it`，匹配才发 `CTRLV`。见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第 2.6 节。
5. 恢复不是原子的：中间有窗口期，用户可能感知
6. 恢复前校验 `GetClipboardSequenceNumber` 未变，变了就放弃恢复

## 权限

| 需要什么 | 情况 |
|---|---|
| TCC | 无此概念 |
| 约束 | **UIPI**（完整性级别）与 **UAC** |
| 检测 | `OpenProcessToken` + `GetTokenInformation(TokenIntegrityLevel)` 比较目标/自身 IL |
| 锁屏检测 | `OpenInputDesktop` 失败即锁屏/安全桌面（实测成功返回句柄 2460） |

**UIPI 无法用提权绕过**：

- 提权后 `SendInput` 到普通窗口可以，但会破坏 UAC 体验且被 AV 标记
- 提权进程与非提权进程不能共享命名管道/剪贴板语义
- Windows 10/11 的 `LockApp.exe` 输入桌面禁止注入（Sky 显式检测并拒绝）

Sky 的文案直接承认这一点：`Accessibility is limited because the target window has higher Windows integrity than the Computer Use helper.`

## UIA 遍历成本：定量对比

编译版 C++ UIA 客户端实测（`PMv2` 感知已声明）。这是选型的核心数据。

### 逐窗口对比（Walker 逐节点取属性 vs CacheRequest 批量）

| 窗口类 | Walker 节点数 | Walker 耗时 | Cached 耗时 | 加速比 |
|---|---|---|---|---|
| `LunaRawWin32` | 12 | 74 ms | 13 ms | **5.7×** |
| `Chrome_WidgetWin_1`（315 节点） | 315 | 2046 ms | 365 ms | **5.6×** |
| `Chrome_WidgetWin_1`（11 节点） | 11 | 2423 ms | 181964 ms（1980 节点） | **0×（灾难）** |
| `Notepad` | 43 | 279 ms | 133 ms | 2.1× |
| `CASCADIA_HOSTING_WINDOW_CLASS` | 43 | 192 ms | 118 ms | 1.6× |

### 结论

**`IUIAutomationCacheRequest` 是必须的，但它不是万能药。**

- 小树（12~43 节点）加速 1.6~5.7 倍，值得做
- 中树（315 节点）加速 5.6 倍，从 2 秒降到 0.37 秒，是**决定性**的
- **大树 + 缓存会爆炸**：第一个 `Chrome_WidgetWin_1` 用缓存遍历出 1980 个节点、耗时 **182 秒**。同一窗口用 Walker 只有 11 个节点、2.4 秒

最后一行是我们自己会踩的坑：**必须先限制遍历深度和节点数，再开缓存**。否则缓存会把整棵懒加载的树全部实体化。

另外注意同一个 `Chrome_WidgetWin_1` 类在不同 pid 下表现完全不同（11 节点 vs 315 节点 vs 379 节点）——说明节点数取决于那个 WebView 里加载了什么，不能按窗口类预估预算。

### 各窗口的可用 pattern 分布

同一批实测里统计了前 N 个节点的 pattern 可用性：

| 窗口 | invoke | value | text | toggle |
|---|---|---|---|---|
| `LunaRawWin32` | 6 | 0 | 1 | 0 |
| `Chrome_WidgetWin_1`（315 节点） | 91 | 24 | 47 | 3 |
| `CASCADIA_HOSTING_WINDOW_CLASS` | 14 | 0 | 7 | 0 |
| `Notepad` | 12 | 1 | 8 | 5 |

含义：**`InvokePattern` 是最可用的通道**（每个窗口都有），`ValuePattern` 很少（记事本只有 1 个）。这支持了我们的通道阶梯设计：UIA pattern 优先，但覆盖率不足时必须降级。

注意这张表统计的是**前 N 个节点里各 pattern 的可用数量**，不是「覆盖率」。`invoke=6` 对一个 12 节点的窗口意味着前 12 个里有 6 个可 invoke，**其余 6 个不可 invoke**。所以阶梯必须有降级，不能假设 pattern 总是可用。

Sky 的做法是不用 pattern 点击（见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第 9.2 节），一律 `SendInput`。我们采纳阶梯：`InvokePattern` → 坐标 `SendInput`。这样在同一台机器上，Sky 会抢焦点的点击，我们有一部分能不抢。

## DPI：`SetProcessDpiAwarenessContext` 不是幂等的

实测：

```
awareness0=0  vsW=2048
SetPMv2 call#1  ok=True   err=0    awareness=2
SetPMv2 call#2  ok=False  err=5    (ERROR_ACCESS_DENIED)
SetSYSTEM_AWARE after  ok=False  err=5
vsW now=2560
```

两条结论：

1. **第一次调用成功后，第二次会返回 `ERROR_ACCESS_DENIED`（5）**。这不是失败——是「已经设置过了，不能再改」。helper 必须容忍这个返回值，不能当错误处理。
2. 成功声明后 `SM_CXSCREEN` 从 2048 变成 2560。**1.25× 的差别是这个 API 造成的**，不声明就一直错。

## 其他实测更正

### `GetWindowRect` vs `DWMWA_EXTENDED_FRAME_BOUNDS`

```
GetWindowRect              = [60,60,480,320]   w=420
DWMWA_EXTENDED_FRAME_BOUNDS = [68,60,472,312]  w=404
dwmHr = 0
```

差 **16 像素**（不是之前记的 87，那是另一个窗口）。结论不变：**必须用 `DWMWA_EXTENDED_FRAME_BOUNDS`**，但差值大小因窗口而异，不能按固定值修正。

### `SetForegroundWindow` 有时成功

之前记的是「非前台进程调用返回 False」。补充实测：

```
TESTI_SETFOREGROUNDWINDOW  returned=True  lastErr=0  actuallyChanged=True
TESTG_foreground           force=1  fg=1051304  f1=1051304  isF1=True
```

**它有时确实会成功**——Windows 的焦点窃取防护是有条件的（例如调用方是最近一次前台窗口的所属进程、或系统在前台切换宽限期内）。所以不能依赖它失败，也不能依赖它成功，只能**调用后校验 `GetForegroundWindow`**。

### 遮挡检测与点击

```
TESTH_OCCLUDED_CLICK  clicksBefore=0  clicksAfter=1  delta=1
                      fgAfter=1051304  (f1=1051304, f3=1116918)
TESTH  buttonScreenPoint=99,128  windowAtPoint=198092  f1=1051304  f3=1116918
```

含义：即使窗口被遮挡（`WindowFromPoint` 返回的是别的窗口），**点击仍然落到了目标**。这支持 `PostMessage` 后台通道的实际可行性。

但注意这与 Sky 的错误文案 `user input was detected in this window` 是互补的：后台通道能用，不等于用户没在同时操作。

**Sky 自己不使用 `PostMessage` 通道**（导入表实证，见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第二节）。这台机器上的后台输入实测结论属于我们自己的可行性验证，与 Sky 的实现选择无关。

### 完整性级别实测

```
TESTK_INTEGRITY self=MEDIUM(2000)
TESTK_INTEGRITY pid=10800 ChatGPT=MEDIUM(2000)
TESTK_INTEGRITY pid=18144 Code=MEDIUM(2000)
TESTK_INTEGRITY pid=8756  explorer=MEDIUM(2000)
TESTK_INTEGRITY pid=19880 easytier-gui=OPENPROC_FAIL
```

**`OpenProcess` 对某些进程直接失败**（`OPENPROC_FAIL`）。所以完整性级别检测本身就要处理「查不到」的情况，不能假设总能拿到。

### Unicode 输入的一个失败案例

```
TESTG_SENDINPUT_UNICODE_FOCUSED  sent=10/10  err=203  tb1=[]  expected=[G中文😀]  match=False
TESTG_codepoints=(空)
```

`SendInput` 报告 10/10 全部成功、错误码 203（`ERROR_ENVVAR_NOT_FOUND`，无关），但**读回是空**。

这是被测试的目标控件不暴露文本（`tb1=[]`），不是输入失败。**提醒：不能只看 `SendInput` 返回值判断成功，必须读回验证。**

## 未验证项

| 项 | 原因 |
|---|---|
| macOS 全部结论 | 本机无 Mac、无 Swift、无 macOS SDK |
| UIPI 真实行为 | 本机非提权，无法构造高完整性目标（实测所有可读进程都是 MEDIUM） |
| 多显示器 + 混合 DPI | 只枚举到 1 个显示器（`65537:0,0,2048,1152`） |
| `aarch64-pc-windows-msvc` | 未装 target |
| node-gyp 实编 N-API addon | 需下载 node 头文件，未执行 |
| IME 真实组字路径（拼音候选窗选词） | 只验证了绕过 IME 的 Unicode 直投 |
| Chromium a11y 激活的严格因果 | 复测时已持久化，无法隔离变量 |