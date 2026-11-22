# 能力对标矩阵

标记：**建** = 实现；**改** = 实现但改语义；**舍** = 明确不做；**借** = 用第三方。

## Sky window2（Windows 主路径）

| Sky 能力 | luna-cua | 理由 |
|---|---|---|
| `list_windows` / `get_window` / `list_apps` / `launch_app` / `activate_window` | **建** | 应用发现与窗口水化是 Sky 最强的部分。`(app,id)` 复合身份 + 重新水化必须保留 |
| 应用目录（`shell:AppsFolder` + 执行别名 + `App Paths` + `Uninstall` 三视图 + `UserAssist` + 包仓库） | **建** | 六条全做，另加「已运行进程」并排除 15 个外壳宿主进程。`%LOCALAPPDATA%\Microsoft\WindowsApps` 的执行别名是关键一条：`wt`、`mspaint`、`notepad`、`winget` 只在这里出现，别的来源都给不出。包仓库不是 `shell:AppsFolder` 的替代而是互补：shell 给 AUMID 与显示名，包仓库给包目录与可执行文件路径，后者是启动前身份校验的输入。`Uninstall` 三视图补的是「装了但不在 `App Paths`、也不是现成快捷方式」那一段，可执行文件取 `DisplayIcon`，与 `UninstallString` 相同者判为卸载器跳过 |
| 应用分类词典（终端 / 密码管理器 / 安全软件 / 浏览器） | **建** | `win/classify.rs`。四份词表从 window2 helper 逐条解码：终端 34 条、密码管理器 20 条、安全软件 104 条、浏览器 6 条。风险等级只有 `low` / `high` 两档，密码管理器与安全软件为 `high` |
| `launch_app` 前的身份校验（`shell/app_identity/native.rs`） | **建** | 版本资源 `ProductName` + `WinVerifyTrust` 签名主体。另加 **catalog 签名**：`notepad.exe`、`calc.exe` 与全部 `WindowsApps` 应用的可执行文件本身不带签名，签名记在系统 `.cat` 里，只做内嵌签名会把整个系统应用集判成未签名 |
| 策略（`policy/managed.rs`） | **改** | 键名与判定顺序相同（`enabled` / `defaultAppAccess` / `aumids.allow·deny` / `allowBrowserAndComputerUse` / `allowPersistentApproval`）。来源从 Codex app-server 换成本地 `policy.json` 与 `policy.set` |
| 鉴权（`policy/auth.rs`） | **舍** | auth token 证明「请求来自已登录账号」。本地部署里能启动 helper 的进程本来就在同一用户会话，这个证明没有对象。换成**审批票据**（`persistent` / `once`） |
| 浏览器 URL 黑白名单（`policy/url_policy.rs`） | **建** | 本地规则表；拒绝优先、`*.host` 通配、默认判定的语义与 Sky 相同。当前 URL 从 `document`（`RootWebArea`）的 `Value` 读，退回地址栏 |
| 回合结束钩子（`codex/notify_config.rs`） | **改** | 显式 `turn.start` / `turn.end` + 5 分钟空闲超时。Codex 的 `notify` 钩子与命名事件解决的是「回合在客户端毫无察觉时结束」，本地没有 Codex 这个触发源 |
| `get_window_state` 严格形状校验 | **建** | 校验 `accessibility.tree` 必须是 string，这个做法对 |
| `get_window_state` 默认值（text:false, screenshot:true） | **改** | 反转为 `tree:true, screenshot:false`。桌宠的主要成本是 token，图默认不要 |
| `get_window_state` 主动 `emitImage` | **舍** | 有副作用的 getter。展示归 LivingFairy |
| `click` / `click_element` 两个 RPC | **改** | 合并成一个动作，按 target 类型路由。对外不暴露「坐标点击 vs 元素点击是两个 RPC」。**注意 Sky 的 `click_element` 也走 `SendInput`**（二进制里 `InvokePattern` 出现 0 次，元素只用来取 BoundingRectangle），所以它同样抢焦点。我们要在此基础上加 `InvokePattern` 一级，见 [sky-helper-internals](../01-reference/sky-helper-internals.md) 第 9.2 节 |
| `scroll`（`x/y` 必填 + 像素增量） | **改** | 方向 + 量为主。`WM_MOUSEWHEEL` 后台在 10 个场景全失败，像素增量对后台通道更不友好 |
| `drag`（单段 from/to） | **建** | 加 `durationMs`，不需要 `drag_handle` 状态机 |
| `press_key`（`+` 分隔 chord） | **改** | `key + modifiers` 为主，chord 字符串兼容 |
| `type_text` | **建** | 单一入口 |
| `set_value` | **改** | 必须承认它会**间歇抢焦点**（实测），写后校验 `GetForegroundWindow`，抢了就恢复 |
| `perform_secondary_action`（标签字符串） | **改** | 树里单列 `actions`，模型不用从自由文本抄标签。输入仍接受 label |
| `paste`（**类型里不存在**，但 SKILL 文档教用户调） | **建** | 文档与代码的直接冲突。中文/emoji 长文本只能靠剪贴板。照 ZCode 做法做成 helper 原生单步，并加写后读回校验 |
| `select_text`（仅 mac 有） | **舍** | 选区已经通过 `TextPattern.GetSelection` 的 `selectedText` / `selectedElements` 读出；「选中」这个动作由 `click` + `press_key`（`Control+a` / `Shift+End`）组合完成，单独一个方法只是多一条不可靠的路径 |
| `start/stop_audio_recording` | **建** | WASAPI loopback，不需要麦克风权限（录的是渲染混音）。输出 24 kHz / 16 位 / 双声道 WAV，`silent` 标记端点无播放的情况。工具层给 `dangerous` 风险级 |
| 截图会话缓存 + `FrameArrived` 订阅 | **建** | Sky 的 `captureCachedSessionCount` / `lastCaptureInvalidationReason` / `computer-use cached capture session failed` 证明它按会话缓存而非每次新建 WGC 会话。WGC 首帧 1~2s，不缓存则每次观察都等 |
| 坐标输入前 `WindowFromPoint` 校验 | **建** | Sky 的 `(<x>, <y>) is over <app>, not target window <app>`。这是「显示位置 = 投递位置」唯一的运行时保证 |
| 元素三重校验（runtime ID / 进程 / 父节点） | **建** | 见 [sky-helper-internals](../01-reference/sky-helper-internals.md) 第九节。补上 `observationId` 校验 |
| 诊断字段集 | **建（子集）** | 取 `rootHwnd` / `inputHwnd` / `snapshotRevision` / `accessibilityRevision` / `lastCaptureInvalidationReason`，其余字段需要时再加 |
| `diagnostic_state` 作为正式方法 | **改** | 不对外暴露成工具，作为 helper 内部诊断，插件侧仅在日志里用 |

## Sky window（macOS）

首版不做，但接口要对齐以便后续接入。

| Sky 能力 | 决定 |
|---|---|
| `list_apps` / `get_app_state`（默认 diff + 首次注入 app 指引） | **改**：语义保留，但**默认全量**，diff 由显式 `since` 触发；app 指引注入整段砍掉（那是 Codex 的产品行为） |
| `click` / `press_key` 的 `duration` 单位是**秒** | **改**：统一毫秒 |
| `paste`（format: text/md/html） | **建** |
| `select_text` | **舍**（同 Windows 侧理由） |
| 仅 `app` 字符串的定位模型 | **拒绝**，统一用 `(windowId, app)` |

## Sky full-desktop（Linux）

| Sky 能力 | luna-cua | 理由 |
|---|---|---|
| `element_id` 注册表 + 未知 id 硬失败 | **建（改进）** | 唯一显式失败的模型。补上「绑定 helper 世代」 |
| 树文本格式化规则 | **建** | `<id> <role> (<states>) <attrs>`，role 归一，`Secondary Actions:` 附加 |
| 树结构压缩（剪枝/单子提升/同 role 扁平化/text 合并） | **建** | 不压缩的话树会大到无法给模型 |
| `ActionSettler` 节流（默认 100ms） | **改** | 改为 `waitForStable`，语义从「固定等待」变为「轮询到稳定」 |
| `move` / `move_relative` | **舍** | 全桌面模式才需要 |
| `key_down` / `key_up` | **舍** | 桌宠用不到跨动作按住 |
| `clipboard_read`/`write`/`release` | **舍** | 只要 `paste` 够用 |
| `drag_handle` 状态机 | **舍** | 给「拖拽中途要观察」的场景 |
| `type_characters` | **舍** | 与 `typeText` 重叠 |
| `get_screenshot()`（全桌面） | **建** | `capture_desktop` + `computer_desktop`：整显示器捕获，坐标是屏幕坐标 |
| `follow_focused_modal` / `WindowState.focused_modal` | **建** | 分辨「主窗 + 对话框」的关键 |
| `query` 树过滤 | **建** | 大树的必要工具 |
| `ax_tree_source: "x11"` 只读标记 | **建议** | Windows 上对应「UIA 降级到 MSAA」时标记只读 |

## windows_desktop（全桌面会话）

对照对象是随桌面应用发布的 `@oai/sky` 构建产物：`types/Desktop.d.ts` 的
`Client`、`targets/windows/desktop_client.js` 与 `bin/windows/swift/x64/`
里的 helper。方法集合与它一一对应。

| Sky 能力 | luna-cua | 理由 |
|---|---|---|
| `get_screenshot()` | **建** | `capture_desktop`，返回 `desktop-<n>` 作为坐标动作的凭据 |
| `start/stop_audio_recording` | **建** | 同名方法 |
| `desktop_click` / `desktop_move` / `desktop_scroll` | **建** | 与窗口级动作走同一条 `SendInput` 通道；`120` 是一格 |
| `desktop_mouse_down` / `desktop_mouse_up` | **建** | 分开的原语，按下与抬起之间允许插入截图 |
| `desktop_type_text` / `desktop_press_key` / `desktop_paste` | **建** | `paste` 走剪贴板，中文与 emoji 长文本只能靠它 |
| `desktop_cancel` / `desktop_close` | **建** | 松开可能按着的鼠标键、关闭会话；`close` 回报 `stopped` |
| `drag(path: Point[])` | **建** | 首点按下、中间点逐个移动、末点抬起；少于两点拒绝 |
| `drag_handle()`（`start`/`move_to`/`end`） | **建** | 与 Sky 相同，是**客户端**状态机，helper 只有三个鼠标原语 |
| `MouseButton` 单字母别名 `l`/`r`/`m` | **建** | Sky 的正式取值 |
| 「必须先截图才能输入」 | **建，且更严** | 窗口级动作能把点交给 `WindowFromPoint` 校验；全桌面动作没有这个问题可问，所以把前置检查做成硬约束：至少截过一次图，且坐标必须落在引用的那张截图的屏幕区域内。错误文案逐字沿用 Sky 的 `Take a new desktop screenshot before sending input` 与 `(<x>, <y>) is outside screenshot bounds` |
| `desktop_prepare_input` / `desktop_cleanup_mouse_up` / `desktop_pointer_v1` / `desktop_timing_v1·v2` | **舍** | helper 内部的协议版本协商与「输入前准备」队列。Sky 的 Swift helper 需要它们来串行化并发输入与光标动画；我们的 helper 单线程顺序处理请求，这些状态没有对象。并发保护改为请求超时与 `desktop_cancel` |

## cua-driver

| 能力 | luna-cua |
|---|---|
| `pid + window_id` 精确定位 | **借思路**。我们用 `windowId` 字符串带平台前缀，不用 bigint |
| `verifyState` 谓词系统 | **舍**，改为 `waitForStable`。谓词语言会不断膨胀（元素 5 字段、窗口 2 字段，`MultiMatch` 直接不支持） |
| `stableSamples` | **建** |
| Agent cursor（`SetAgentCursorTheme` / `CursorMotionStyle`） | **借思路**。这是桌宠可视化的钩子，我们做成 `Presenter` 接口 |
| Session 模型（implicit session / 5 分钟空闲过期） | **建** |
| `executionMode`（embedded / daemon） | **建**，但默认 daemon |
| `listToolsJson`（MCP 工具清单） | **建**，便于将来接 MCP |
| UniFFI bigint 泄漏到 JS | **避免** |

## ZCode

| 设计 | luna-cua |
|---|---|
| 回执三态（sent / possibly_sent / not_sent） | **建**。这是「模型能否自己判断该不该重试」的唯一可靠依据 |
| 多会话彩色光标 | **建**，做成 `Presenter` 的参考实现 |
| 输入三级阶梯（UIA → PostMessage → SendInput） | **建**。注意这是 ZCode 的路线，不是 Sky 的：Sky 的 Windows helper 只有 `SendInput`，导入表里没有 `PostMessage`（见 [sky-helper-internals](../01-reference/sky-helper-internals.md) 第二节） |
| 命名管道 + bearer token + PID 复核 | **暂不**。stdio + 父进程 pid 监视够用，后续按需 |
| AX 树字符预算（而非节点数） | **建** |
| `state_id + node_id + index` 三件套 | **建**，映射为我们的 `observationId + elementId` |

## 汇总：Sky 有而我们不做的

| 能力 | 理由 |
|---|---|
| 四种 client 模式 | 只要一种：窗口级 |
| Codex app-server 鉴权（`auth token`） | 没有账号体系；用审批票据代替，作用相同 |
| 远程策略下发 | 不需要运维控制；用本地 `policy.json` 与 `policy.set` 代替，**判定语义照搬** |
| `notify` 钩子式回合影射 | 用显式 `turn.start` / `turn.end` 与空闲超时 |
| 按环境变量删除方法 | 反模式，改用 `capabilities` |
| `get_window_state` 自动 emit 图 | 有副作用的 getter |
| diff 树默认输出 | 需要维护「上一次树」状态，易错 |

## 汇总：我们做而 Sky 不做的

| 能力 | 理由 |
|---|---|
| `paste` 作为正式方法 | Sky 文档教用户调但类型里没有 |
| `selectText` | Sky 只有 mac 有 |
| 元素 id 绑定观察世代 | Sky 的 index 只校验元素身份，无法校验「你基于的观察是否还有效」 |
| 元素 id 绑定 helper 进程世代 | Sky 的注册表进程重启后不清空 |
| 回执三态 | Sky 只有 `OUTCOME_UNKNOWN` 错误码，非一等公民 |
| 显式 `waitForStable` | Sky 是隐式 1s/5s |
| `Presenter` 总线 | Sky 的覆盖层与执行逻辑焊死 |
| `capabilities` 表 | Sky 用 `deleteProperty` |