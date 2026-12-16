# 错误文案池

本页保存参考产品的两个 helper 二进制与 JS 传输层中的英文诊断原文，供对照触发条件和恢复动作。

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

第一行表示当前窗口出现上次观察集合以外的元素，处理方式是重新观察。第二行表示已知集合尚未建立（内部哨兵值 `-1`），执行器拒绝输入。见[用户输入与中断分析](../01-reference/codex-cua-helper-rust.md)。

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

`verify clipboard text before paste` 与 `clipboard did not contain requested text after setting it` 说明 Sky 的粘贴是**写后读回校验**的。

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

第一条说明目标窗口的完整性级别高于 helper 时，无障碍访问受限。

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

参考实现过滤的系统辅助窗口包括：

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

## 用于诊断时

引用上面的文案时，同时记录工具名、触发条件和下一步操作。对 luna-cua 的错误应使用当前 SDK 暴露的方法名，让调用方能直接执行恢复动作。
