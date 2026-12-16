# Windows 原生能力实测

本文记录 Windows Build 26100、非管理员交互会话、单显示器 2560×1440、120 DPI 条件下的探针结果。表中行为按测试通道区分：`SendInput` 投递给前台，部分控件另有 UI Automation 或窗口消息入口。

## 输入通道能力矩阵

| 通道 | 能否后台 | 实测结果 |
|---|---|---|
| `SendInput`（含 `KEYEVENTF_UNICODE`） | **完全不能** | A/B 双窗口测试：A 在前台 → 文本落 A；B 切前台 → 落 B。SendInput 无 target 概念 |
| `PostMessage(WM_CHAR)` 到具体子窗 | **能** | WinUI3 记事本 `RichEditD2DPT` 子窗，前台在别处，ASCII/CJK/emoji 全部落地（hex 校验 `e4b8ad e69687 f09f9880`），前台不变 |
| `PostMessage(WM_LBUTTONDOWN/UP)` | **能**（视框架） | WinForms 按钮后台点击生效（`clicks=1`），前台不变 |
| `UIA ValuePattern.SetValue` | **不稳定** | 后台可写入并读回，但**两次采样中 1 次抢走前台**（probe42：run1 stole=False，run2 stole=True；probe18 也 stole=True） |
| `UIA InvokePattern/TogglePattern` | WinForms 样本保持前台 | WinForms 按钮 `Invoke()` 生效且前台不变 |
| `WM_MOUSEWHEEL` | 测试样本均失败 | ZCode 35 组合探针：10 个场景**全失败**；只有 WPF/WinUI3 根窗接受 `SB_*` |

### 前台激活条件

非前台进程对记事本调用 `SetForegroundWindow` 返回 `False`，前台保持不变；对 shell 窗口调用成功。

在另一次探针中，`SetForegroundWindow` 成功改变了前台窗口。动作层须在激活后读取 `GetForegroundWindow` 核对实际目标。

## UIA 树性能实测

| 目标 | 节点数 | 耗时 |
|---|---|---|
| Notepad | 36~37 | 13~18 ms |
| Edge（ChatLuna 页面） | 191 | 30 ms |
| ChatGPT webview | 378 | 41 ms |
| **VS Code** | **13** | — |
| **QQ** | **2** | — |

顶层窗口枚举：55 ms / 13 窗。

### Chromium / Electron 暴露的节点数量

在上述样本中，VS Code 和 QQ 分别暴露了 13 个和 2 个节点；一个 Edge 窗口在探测前后从 37 个增至 191 个。复测的起止计数均为 191，记录不足以确定 `WM_GETOBJECT(-25)` 与首次变化的因果关系。自绘区域可用窗口截图观察。

### RuntimeId 的稳定性

两次快照 **37/37 完全一致**，但只有 **8/37** 元素有非 0 的 `NativeWindowHandle`。

这两次快照支持在同一次观察内用 RuntimeId 比对元素。样本没有覆盖进程重启及新会话。

## 截图

| 方式 | 结果 |
|---|---|
| `IGraphicsCaptureItemInterop::CreateForWindow` | 成功，`item.Size=1484×824`，2.5s 内拿到帧 |
| 被完全遮挡时 | **仍能拿到帧**（前景是终端，仍 `frames_in_2.5s=1`） |
| 最小化时 | `item.Size` 塌成 185×27，**0 帧** |
| `PrintWindow(PW_RENDERFULLCONTENT=2)` | 对被遮挡的 WinUI3 记事本也成功（非白采样点 4351） |

显示器捕获后按边界裁剪与按窗口捕获是两条路径。本次 `CreateForWindow` 探针在遮挡时仍返回窗口帧。

Sky 的完整截图链路（二进制取证，见 [../01-reference/codex-cua-helper-rust.md](../01-reference/codex-cua-helper-rust.md) 截图与帧缓存一节）：

```
MonitorFromWindow → GetMonitorInfoW → CreateForMonitor
  → Direct3D11CaptureFramePool.CreateFreeThreaded → FrameArrived
  → SoftwareBitmap.CreateCopyFromSurfaceAsync
  → BitmapEncoder.CreateAsync("image/jpeg") + Insert("ImageQuality", ...)
  → BitmapEncoder.BitmapTransform（按窗口矩形裁剪）
  → InMemoryRandomAccessStream → DataReader → base64
```

输出 **JPEG**（`image/jpeg` 出现，`image/png` 不出现），编码时带 `ImageQuality` 属性。

参考 helper 的诊断字符串包含 `captureCachedSessionCount`、`lastCaptureInvalidationReason` 和 `FrameArrived timed out`。本次窗口级探针在 2.5 秒内取得一帧；最小化后测试期间没有帧。首帧的具体到达时间未记录。

## 文本输入：中文 / emoji

| 路径 | 结果 |
|---|---|
| `SendInput` + `KEYEVENTF_UNICODE` | **实测** CJK+emoji 完整落地（`Chinese中文 Test 😀`，18 UTF-16 单位，36 次 SendInput 全部返回） |
| `PostMessage(WM_CHAR, wParam=codeunit)` | **实测** CJK 与**代理对 emoji 都成功**（分两个 WM_CHAR 发 `0xD83D`、`0xDE00`） |
| 剪贴板 + `Ctrl+V` | Sky 的做法，带写后读回校验 |

### `INPUT` 结构体大小

**Win32 的 `INPUT` 在 x64 是 40 字节**。用 28 字节的旧定义会让 `SendInput` 返回 0 **且 `GetLastError() == 0`**；此时返回值是判断投递结果的依据。

C# 里必须用显式布局：

```csharp
[StructLayout(LayoutKind.Explicit)]
struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MOUSEINPUT mi; ... }
```

### IME

探针直接投递 Unicode。输入法的候选窗和组字窗使用独立顶层窗口（`Default IME`、`MSCTFIME UI`、`InputSiteWindowClass`），窗口枚举时需辨别这些辅助窗口。

### 框架矩阵

以下为 ZCode 样本记录的通道限制：

- Chromium/Electron 内容区不接收 `WM_CHAR`，需要前台 SendInput
- WPF 忽略 post 的指针消息除非真实光标在窗口上
- WPF/XAML 在对应测试中只响应系统输入队列的键盘事件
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

### 窗口矩形差异的两个来源

**来源一：DPI 虚拟化（大差异）**

```
GetWindowRect              = (320,320)-(1518,985)   宽 1198
DWMWA_EXTENDED_FRAME_BOUNDS = (407,400)-(1891,1224)  宽 1484
```

`1484 / 1198 = 1.2387 ≈ 1.25`

该进程未声明 DPI 感知，`GetWindowRect` 返回虚拟化坐标，DWM 返回物理像素。`1198 × 1.25 = 1497.5`；剩余差值还包括边框。

**来源二：不可见的调整边框（小差异）**

在 DPI 感知已声明的前提下重新测同一类窗口：

```
GetWindowRect              宽 420
DWMWA_EXTENDED_FRAME_BOUNDS 宽 404
差 16 px
```

该样本在相同坐标系中相差 16 个像素。

### 因此正确的处理顺序是

1. **先声明 DPI 感知**（`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`）
2. **再用 `DWMWA_EXTENDED_FRAME_BOUNDS`** 取窗口真实可见边界

窗口与屏幕指标须使用同一坐标系；可见边界从 DWM 读取。边框随窗口和缩放而变，固定像素偏移不能用于校正。

### `DWMWA_CLOAKED` 的值

- `1` (`DWM_CLOAKED_APP`)：应用隐藏窗口。
- `2` (`DWM_CLOAKED_SHELL`)：系统外壳隐藏窗口。
- `4` (`DWM_CLOAKED_INHERITED`)：窗口继承所属窗口的隐藏状态。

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

Sky 内置的名单（二进制取证，见 [../01-reference/codex-cua-helper-rust.md](../01-reference/codex-cua-helper-rust.md) 窗口过滤一节）与上面高度重合，但多两条：

```
Windows.UI.Core.CoreWindow
Windows.UI.Core.AppWindow
```

这两个名称标识 WinRT 类。

Sky 还按进程名过滤：

```
LockApp.exe                 ← 锁屏
ApplicationFrameHost.exe    ← UWP 宿主
_proxy.exe
```

### UWP 的双进程问题

实测：外层 `ApplicationFrameWindow` pid=29940，内层 `Windows.UI.Core.CoreWindow` pid=20836。

该样本的框架窗口与内容窗口属于不同进程。操作目标需要区分应用标识与具体窗口。

参考 helper 的导入表包含 `EnumChildWindows`，诊断信息含 `no packaged app child window found`。这两项证据与搜索打包应用子窗口的路径一致。

框架窗口与子窗口需分别判定操作资格。

## 高 DPI 下的屏幕指标

**实测**：同一台机器，DPI-unaware 的 PowerShell 看到 `SM_CXSCREEN=2048, SM_CYSCREEN=1152`；调用 `SetProcessDpiAwareness(2)`（PER_MONITOR_AWARE）之后变成 `2560×1440`，`GetDpiForSystem()=120`。

**1.25× 的静默偏差。**

- `GetDpiForWindow` 对记事本返回 **120**（125% 缩放）
- `GetDpiForMonitor(MDT_EFFECTIVE_DPI)` 在未声明感知时返回 96
- **同一个 API 返回 96 还是 120，取决于进程调用时的 DPI 感知状态**

### 处理规则

1. helper 进程启动**第一件事**：`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`
2. **不要用 `SetProcessDPIAware`** —— 它在混合 DPI 多屏下是错的
3. 之后所有坐标统一为**物理像素**，对外 API 显式标注
4. 截图（WGC）天然是物理像素

参考客户端分别记录逻辑坐标和位图尺寸，换算时需明确两者的单位。

## 剪贴板

**实测**多格式往返成功：

```
clip_formats = Bitmap, Bitmap, Rich Text Format, System.String, UnicodeText, Text
→ 换成 REPLACEMENT
→ 恢复后 restored_text=ORIGINAL_TEXT, has_rtf=True, has_image=True
```

复制与恢复时的约束：

1. 剪贴板是**延迟渲染**的：读取仍依赖数据提供方。提供方退出前，应将待恢复的格式具体化或复制到本进程
2. `CF_HDROP`、私有格式复制成本高
3. 被别的进程打开时 `OpenClipboard` 失败要重试
4. Sky 的做法是「先写 → 读回校验 → Ctrl+V」。二进制取证确认了完整链路：`OpenClipboard` + `EmptyClipboard` + `GlobalAlloc` + `GlobalLock` + `SetClipboardData`，然后用 `GetClipboardData` 读回比对，不匹配报 `clipboard did not contain requested text after setting it`，匹配才发 `CTRLV`。见 [../01-reference/codex-cua-helper-rust.md](../01-reference/codex-cua-helper-rust.md) 输入与剪贴板一节。
5. 写入到恢复之间，其他进程可以读到临时内容
6. 恢复前校验 `GetClipboardSequenceNumber` 未变，变了就放弃恢复

## 权限

| 需要什么 | 情况 |
|---|---|
| TCC | 无此概念 |
| 约束 | **UIPI**（完整性级别）与 **UAC** |
| 检测 | `OpenProcessToken` + `GetTokenInformation(TokenIntegrityLevel)` 比较目标/自身 IL |
| 锁屏检测 | `OpenInputDesktop` 失败即锁屏/安全桌面（实测成功返回句柄 2460） |

`SendInput` 受 Windows 完整性级别约束。该轮探针仅取得中完整性进程信息，高完整性目标与安全桌面需要独立验收。

## UIA 遍历成本：定量对比

编译版 C++ UIA 客户端实测（`PMv2` 感知已声明）。

### 逐窗口对比（Walker 逐节点取属性 vs CacheRequest 批量）

| 窗口类 | Walker 节点数 | Walker 耗时 | Cached 耗时 | 加速比 |
|---|---|---|---|---|
| `LunaRawWin32` | 12 | 74 ms | 13 ms | **5.7×** |
| `Chrome_WidgetWin_1`（315 节点） | 315 | 2046 ms | 365 ms | **5.6×** |
| `Chrome_WidgetWin_1`（11 节点） | 11 | 2423 ms | 181964 ms（1980 节点） | 遍历节点数不同 |
| `Notepad` | 43 | 279 ms | 133 ms | 2.1× |
| `CASCADIA_HOSTING_WINDOW_CLASS` | 43 | 192 ms | 118 ms | 1.6× |

### 结论

小树中缓存读取缩短了耗时；315 节点的样本从 2046 ms 降至 365 ms。另一 Chromium 窗口的两种遍历分别取得 11 个和 1980 个节点，后者耗时 182 秒，不能直接按耗时比比较同一工作量。遍历预算应同时限制深度、节点数和时间。

### 各窗口的可用 pattern 分布

同一批实测里统计了前 N 个节点的 pattern 可用性：

| 窗口 | invoke | value | text | toggle |
|---|---|---|---|---|
| `LunaRawWin32` | 6 | 0 | 1 | 0 |
| `Chrome_WidgetWin_1`（315 节点） | 91 | 24 | 47 | 3 |
| `CASCADIA_HOSTING_WINDOW_CLASS` | 14 | 0 | 7 | 0 |
| `Notepad` | 12 | 1 | 8 | 5 |

表格统计采样到的节点数。四个窗口均暴露 `InvokePattern`，记事本只有一个节点暴露 `ValuePattern`。选择动作时需查询目标节点自身支持的模式。

## 重复设置进程 DPI 上下文

实测：

```
awareness0=0  vsW=2048
SetPMv2 call#1  ok=True   err=0    awareness=2
SetPMv2 call#2  ok=False  err=5    (ERROR_ACCESS_DENIED)
SetSYSTEM_AWARE after  ok=False  err=5
vsW now=2560
```

两条结论：

1. **第一次调用成功后，第二次会返回 `ERROR_ACCESS_DENIED`（5）**。此时应读取已有的 DPI 上下文以确认生效设置。
2. 成功声明后 `SM_CXSCREEN` 从 2048 变成 2560。**1.25× 的差别是这个 API 造成的**，未声明时读到的是虚拟化尺寸。

## 补充实测

### `GetWindowRect` vs `DWMWA_EXTENDED_FRAME_BOUNDS`

```
GetWindowRect              = [60,60,480,320]   w=420
DWMWA_EXTENDED_FRAME_BOUNDS = [68,60,472,312]  w=404
dwmHr = 0
```

本窗口的两个矩形相差 16 像素；应按 DWM 提供的可见边界换算。

### `SetForegroundWindow` 有时成功

一次成功切换前台的实测：

```
TESTI_SETFOREGROUNDWINDOW  returned=True  lastErr=0  actuallyChanged=True
TESTG_foreground           force=1  fg=1051304  f1=1051304  isF1=True
```

此样本切换成功，前述记事本样本切换失败。调用后须检查 `GetForegroundWindow`。

### 遮挡检测与点击

```
TESTH_OCCLUDED_CLICK  clicksBefore=0  clicksAfter=1  delta=1
                      fgAfter=1051304  (f1=1051304, f3=1116918)
TESTH  buttonScreenPoint=99,128  windowAtPoint=198092  f1=1051304  f3=1116918
```

含义：即使窗口被遮挡（`WindowFromPoint` 返回的是别的窗口），**点击仍然落到了目标**。这支持 `PostMessage` 后台通道的实际可行性。

该结果适用于本次控件消息通道。是否有其他用户输入需单独检查。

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

该样本确认十个事件均已投递，但未从控件读回预期文本，应用最终内容未得到验证。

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
