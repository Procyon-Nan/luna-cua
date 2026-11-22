# 错误文案池

从两个 helper 二进制与 JS 传输层提取。**这些是给模型读的英文指令，不是给人看的错误提示**，不要改成人类向措辞，也不要翻译。

## 中断与回合

```
Computer Use was stopped by the user with the physical Escape key. Stop your work, do not call further Computer Use tools in this turn, and send a final message noting that the user stopped Computer Use.
Computer Use is no longer available in this turn because the turn has ended. Do not call further Computer Use tools in this turn.
Computer Use requires approval to use 
Computer Use was not approved to use 
```

## 观察失效（window2 核心不变量）

```
call get_window_state before using this window
window changed; call get_window_state before using this window
window changed before coordinate input
window bounds changed; call get_window_state before using this window
window bounds changed before coordinate input
window state changed; call get_window_state before retrying
call get_window_state before issuing coordinate input
window bounds changed; take a fresh window state before retrying
window changed; discover the window again
window is unavailable; discover the window again
verify current window before using captured target
read restored window bounds before coordinate input
window id no longer resolves to the requested coordinate input target
coordinate input target is unavailable
accessibility element changed; call get_window_state before retrying
element no longer exposes ScrollPattern
element no longer exposes ExpandCollapsePattern
```

## 界面改动检测

```
user input was detected in this window; call get_window_state before continuing
user input monitor unavailable; guarded input cannot continue
```

第一行触发于「当前窗口出现了上次观察时没有的元素」，不是「检测到键入事件」。反汇编依据见 [../01-reference/sky-helper-internals.md](../01-reference/sky-helper-internals.md) 第 2.2 节。重新观察会把新元素加进已知集合，错误自然消失。

第二行是已知元素集合未建立时的降级（内部哨兵值 `-1`）——此时**拒绝输入**而不是假装没事。

**保留原文案。** 这两句是给模型读的，措辞已经把「该做什么」写在里面了（`call get_window_state before continuing`）。

## 窗口状态异常

```
window is minimized; call activate_window, refresh with get_window, then retry get_window_state
window is not a usable app window
activate the target or take a fresh screenshot before retrying
failed to activate captured window
Windows desktop is locked (input desktop is 
```

## 截图

```
Desktop geometry changed; take another screenshot
Take a new desktop screenshot before sending input
Windows window-state operation exceeded its time limit
```

## 输入状态机

```
Release the held mouse button first
A mouse button is already held
The drag is no longer active
Another desktop operation is in progress
A previous desktop input is still running
Desktop input is still running
Desktop operation was cancelled before it started
background drag cannot cross application and frame-host processes
```

## 输入参数校验

```
click_count must be between 1 and 3
right double click is not supported
unsupported mouse_button: 
unsupported secondary action: 
unsupported scroll direction: 
pages must be a finite number between 0 and 10
text is too large for guarded input
key chord is too large for guarded input
key is required
text is required
value is required
action is required
```

## 剪贴板与粘贴

```
verify clipboard text before paste
clipboard did not contain requested text after setting it
clipboard contained invalid UTF-16 data
GlobalLock returned a null pointer while reading clipboard
GlobalLock returned a null pointer
GlobalAlloc returned an invalid handle
failed to decode shell string
HTML paste to an inactive Chromium page is not supported without activating its window.
native paste exceeded its time limit; inspect the app before retrying
```

`verify clipboard text before paste` 与 `clipboard did not contain requested text after setting it` 说明 Sky 的粘贴是**写后读回校验**的。这个必须抄。

## 错误码常量

```
WINDOWS_ACCESSIBILITY_UNAVAILABLE
WINDOWS_ACCESSIBILITY_INTERRUPTED
WINDOWS_ACCESSIBILITY_TIMEOUT
WINDOWS_PASTE_NOT_STARTED
WINDOWS_PASTE_VERIFICATION_FAILED
WINDOWS_PASTE_OUTCOME_UNKNOWN
```

三态设计值得注意：`NOT_STARTED`（确定没发）、`VERIFICATION_FAILED`（发了但没验证到）、`OUTCOME_UNKNOWN`（不知道发没发）。

**`OUTCOME_UNKNOWN` 时不能重试**——这正是 ZCode 回执三态解决的问题（见 [../01-reference/zcode-design.md](../01-reference/zcode-design.md)）。

## 权限与完整性

```
Accessibility is limited because the target window has higher Windows integrity than the Computer Use helper.
app policy requires a resolved executable path
app policy requires an executable launch target
app policy requires an absolute executable path
app catalog identity changed before launch
executable path changed while resolving it
executable path could not be resolved
```

第一条证明 Sky **承认 UIPI 会限制能力**，而不是静默失败。

## 应用与窗口发现

```
launch_app requires an installed app id from list_apps or a launchable executable identifier
launch_app does not support pid app identifiers
app is required
app app is required
window id is required
window.app is required
window.app must be a non-empty string and window.id must be an integer >= 0
no packaged app child window found
app policy requires a registered packaged app
app package is not in a valid state
app package is not signed
registered app identity does not match the launch target
failed to activate the verified packaged app
app catalog entry has no canonical ID
app catalog entry is not launchable
failed to launch the verified app catalog item
app catalog item has no launch identifier
failed to resolve the current app catalog entry
failed to launch app (ShellExecuteW returned 
```

## 可执行路径解析

```
resolve Windows Computer Use executable path
create Codex config directory
write Codex notify config
```

## 传输层

```
computer-use helper exited with exit code <n>
computer-use helper exited with signal <s>
computer-use helper emitted invalid JSON: 
computer-use request timed out: 
computer-use request budget exhausted
Computer Use native pipe is unavailable: 
Computer Use native pipe connection timed out
Computer Use native pipe frame is too large: 
Computer Use native pipe closed before response
Computer Use native pipe startup failed
Computer Use returned an invalid JSON-RPC response
Computer Use API version mismatch: client=<a> server=<b>
Windows desktop sessions require the direct Swift helper transport
Computer Use requires app approval but elicitations are unavailable
Computer Use native pipe path is unavailable
Computer Use app approval UI is unavailable outside trusted node_repl
Windows desktop helper exited without confirming cleanup
Full desktop is not enabled
Full desktop is not enabled by this backend
Full desktop is closed
Unsupported desktop method: 
```

## 服务端容量限制

```
computer use stdin line exceeded 1 MiB
computer use stdin queue exceeded 64 requests
computer use stdout queue exceeded 16 MiB
computer use request queue exceeded 64 requests
computer use window event exceeded 128 KiB
computer use hotkey event exceeded 1 KiB
```

## 系统噪声窗口黑名单

这些必须从窗口枚举中过滤，否则树里全是垃圾：

```
Backstop Window
Default IME
Input Occlusion Window
MSCTFIME UI
Program Manager
Taskbar
```

UWP 特判：

```
ApplicationFrameHost.exe
Windows.UI.Core.CoreWindow
Windows.UI.Core.AppWindow
default ime
ctfmon
inputapp
LockApp.exe
```

## 覆盖层

```
Codex is using your computer
Esc to cancel
```

## 关于 luna-cua 的取舍

这些文案是 Sky 的**产品措辞**，其中「Computer Use」是 Codex 的产品名。luna-cua 需要替换主语，但**必须保留句式与信息量**：

| Sky | luna-cua |
|---|---|
| `Computer Use was stopped by the user with the physical Escape key.` | `Luna was stopped by the user with the physical Escape key.` |
| `call get_window_state before using this window` | **原样保留**——这是给模型的指令，不是产品文案 |

判断标准：**含产品名的换，纯技术指令的留**。