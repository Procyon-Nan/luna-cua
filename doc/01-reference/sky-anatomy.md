# Sky 完整拆解

`@oai/sky@0.7.17` 的全貌：结构、能力、协议、以及重写它需要做什么。

这份文件是把散在各篇的逆向结论汇总成一张图。细节各自见对应文档。

## 一、它是什么

一个 Windows/macOS/Linux 桌面自动化执行器，以 npm 包形式分发，作为 Codex App 的组件运行。

**不是一个独立可用的库。** helper 启动后必须先连上 Codex app-server 拿 auth token，连不上就失败（实测 `failed to launch codex app-server: program not found`）。

## 二、物理组成

```
cua_node/                                     MSIX 安装包里的运行时根
├── manifest.json                             node 24.22.1-cua.1 / windows-x64
├── bin/
│   ├── node.exe            93 MB            定制 Node 运行时
│   ├── node_repl.exe       39 MB            持久化 JS 环境（Codex 用它给模型跑代码）
│   └── node_modules/%40oai/sky/
│       ├── package.json                     main/exports 用反斜杠，目录名百分号编码
│       ├── dist/            368 KB          65 个 .js + 161 个 .d.ts，全部可读
│       │   ├── project/cua/sky_js/src/     我们的接口层 + 三平台传输层
│       │   └── lib/js/oai_js*/             tslib、mirror_map 等内部工具
│       ├── docs/             76 KB          3 份 API 文档
│       │   └── skills/oai_sky_lib/         5 份 SKILL 手册（给模型读的操作纪律）
│       └── bin/windows/
│           ├── codex-computer-use.exe       15 MB  Rust，window2 后端
│           └── swift/x64/
│               └── codex-computer-use-swift.exe  57 MB  Swift，全桌面 + 覆盖层
│                   ├── MSVCP140.dll
│                   ├── VCRUNTIME140.dll
│                   └── VCRUNTIME140_1.dll
```

macOS 那份不在这个目录，是独立的 `Codex Computer Use.app`（bundle id `com.openai.sky.CUAService`），通过 Unix domain socket 通信。

## 三、四种 client

`process.platform` 决定拿哪套（`load_options.js`）。

| client | target | 平台 | 方法数 | 定位模型 |
|---|---|---|---|---|
| window | `"mac"` | macOS | 13 | 仅 app 字符串 |
| window2 | `"windows"` | Windows | 14 | `Window{app, id, title?}` |
| full-desktop | `"linux"` | Linux | 24 | `Window{id, app, x, y, w, h, focused, modal}` |
| windows_desktop | `"windows_desktop"` | Windows | 11 | 纯坐标，无窗口 |

第四个不走 `sky` 入口，走 `@oai/sky/client`，所以 `SkyClient` 这个 union 类型里没有它。

**三平台的方法集不对齐**：交集只有 7 个（`list_apps` / `click` / `press_key` / `type_text` / `scroll` / `drag` / `perform_secondary_action`）。`paste` 只有 mac 和 desktop 有，`set_value` 只有 mac 和 windows 有，`select_text` 只有 mac 有。

## 四、Rust helper 的内部结构

从二进制的源码路径字符串还原：

```
src/
├── main.rs / app.rs                         入口与应用目录
├── accessibility.rs                          UIA 树遍历与格式化
├── accessibility/monitor.rs                  UIA 事件监听（结构变化）
├── capture/image.rs                          WGC 截图与 JPEG 编码
├── dpi.rs                                    DPI 感知
├── document.rs                               文档文本提取
├── audio.rs                                  电脑音频录制
├── input/
│   ├── initial_cursor.rs                     指针初始位置
│   └── interruption.rs                       物理 Escape 中断检测
├── overlay/
│   ├── mod.rs                                D2D/DWM 合成层
│   ├── color.rs                              配色
│   ├── cursor/motion.rs                      光标移动动画
│   └── system_cursor_manager.rs              隐藏/恢复系统光标
├── policy/
│   ├── auth.rs                               Codex 鉴权          ← 砍掉
│   ├── managed.rs                            远程策略下发         ← 砍掉
│   └── url_policy.rs                         浏览器 URL 黑白名单  ← 砍掉
├── shell/
│   ├── app_catalog.rs                        应用目录（shell-apps.json）
│   ├── process.rs                            进程信息
│   └── registry.rs                           注册表读取
└── codex/notify_config.rs                    回合结束钩子          ← 砍掉
```

**`policy/` 和 `codex/` 三个模块是 Codex 专有的，我们不做。** 剩余部分就是 luna-cua 要重写的东西。

## 五、协议（要重写的核心）

### 帧格式两套

| | Windows（默认） | macOS / 建议统一 |
|---|---|---|
| 帧 | NDJSON，`\n` 分隔 | `u32 LE` 长度前缀 |
| 信封 | `{id, method, params, meta?}` | JSON-RPC 2.0 |
| 响应 | `{id, ok, result\|error\|approvalRequest}` | `{id, jsonrpc, result\|error}` |

Windows 那套不是 JSON-RPC，是自定义信封。

选 u32 LE 而非 NDJSON 的理由：NDJSON 必须把整条消息压成一行并做 `JSON.parse`，字符串拷贝与解析成本随截图大小线性增长；u32 LE 前缀可以先读长度、再按长度取字节，带二进制帧也天然可行。Sky 自己在 macOS 上就用 u32 LE。

需要澄清一处：`computer use stdin line exceeded 1 MiB` 等限制属于 **Swift helper**（`windows_desktop` 全桌面会话），Rust helper（window2）里没有对应文案，其上限未知。见 [../03-protocol/sky-transport.md](../03-protocol/sky-transport.md)。

### 从 JS 层能完整读到的

- 方法名与参数结构（`computer_use_client_base.js` 逐字段映射）
- 帧编解码（`helper_transport.js` 的 `q`/`P` 函数）
- 超时策略（`desktop_get_screenshot`/`desktop_type_text`/`desktop_paste`/`launch_app` = 15s，其余 10s）
- 回合语义（`end_turn` 三处触发）
- 审批流程（`approvalRequest` + 重发带 `x-oai-cua-approved-app`）
- 中断（退出码 130 / 标记文件 / 错误文案）

细节见 [../03-protocol/sky-transport.md](../03-protocol/sky-transport.md)。

### 只能从二进制读到的

这些是 helper 的**行为契约**，以错误文案的形式存在于二进制里：

```
call get_window_state before using this window
window changed; call get_window_state before using this window
window bounds changed before coordinate input
user input was detected in this window; call get_window_state before continuing
window is minimized; call activate_window, refresh with get_window, then retry get_window_state
verify current window before using captured target
```

完整文案池见 [../05-operations/error-messages.md](../05-operations/error-messages.md)。

**这些文案就是规格。** 它们精确描述了 helper 会拒绝哪些请求、前置条件是什么。重写时逐条实现这些拒绝，就得到了对等的行为。

## 六、能力清单（要重写的）

| 能力 | Sky 的做法 | 难度 |
|---|---|---|
| 窗口枚举 | `EnumWindows` + `DWMWA_CLOAKED` + `DWMWA_EXTENDED_FRAME_BOUNDS` + 噪声过滤 | 中 |
| 应用目录 | `shell-apps.json` 缓存 + AUMID 解析 + 注册表 | 中 |
| UIA 树 | COM `IUIAutomation` + `CacheRequest` + 专用 STA 线程 + 结构压缩成文本 | **高** |
| 截图 | WGC 显示器级 + 裁剪，D3D11 free-threaded frame pool | 中 |
| 输入 | `SendInput` + `SetForegroundWindow` + `AttachThreadInput` | 高（通道选择） |
| 中文输入 | `KEYEVENTF_UNICODE` | 中（`INPUT` 结构体 40 字节坑） |
| 剪贴板 | 写 → 读回校验 → `Ctrl+V` | 中 |
| 界面改动检测 | 「已知元素集合」比对（非钩子、非事件） | 中 |
| 中断 | 物理 Escape → 退出码 130 + 标记文件 | 低 |
| 覆盖层 | D2D/DWM 合成 + 动画 + 系统光标抑制 | 中（本期不做） |
| 音频 | WASAPI 采集 | 不做 |

## 七、重写的现实约束

### 已经实测确认的难点

| 坑 | 数据 |
|---|---|
| UIA 缓存会爆炸 | 某 Chrome 窗口 Walker 11 节点 / 2.4s，CacheRequest 1980 节点 / **182s** |
| `SetProcessDpiAwarenessContext` 非幂等 | 第二次调用返回 `ERROR_ACCESS_DENIED` |
| `INPUT` 结构体是 40 字节 | 用 28 字节旧定义会静默失败（`SendInput` 返回 0 且 `GetLastError()==0`） |
| `GetWindowRect` 不是真实边界 | 未声明 DPI 时差 1.25×，声明后差 16px |
| `SendInput` 不能后台 | 只进焦点窗口 |
| Chromium 无障碍默认关闭 | VS Code 只有 13 节点、QQ 只有 2 节点 |
| UIA 可能被挂住的 provider 拖死 | 实测 390 秒不返回、不抛异常 |

### 工作量

| 阶段 | 内容 | 天 |
|---|---|---|
| M1 | 窗口枚举 + DPI + 边界 | 3~4 |
| M2 | UIA 树 + 格式化 + 压缩 | 7~10 |
| M3 | 输入通道阶梯 | 10~15 |
| M4 | 截图 | 5 |
| M5 | 协议层 + ChatLuna 集成 | 5 |
| M6 | 界面改动检测 | 3~5 |
| M7 | 覆盖层（本期不做） | — |

约 35~45 工作日到可用。

## 八、哪些是真正难的部分

按「别人做了很久才做对」排序：

1. **UIA 树的压缩与呈现**。原始树有几百到几千节点，要压到模型能读的几 KB，同时保留定位能力。Sky 的 `accessibility_tree.js`（Linux 侧，可读）展示了压缩规则：剪枝、单子容器提升、同 role 链扁平化、相邻 text 合并。Windows 侧的规则在二进制里，要自己设计。
2. **输入通道选择**。哪个应用吃 `WM_CHAR`、哪个只吃 `SendInput`、哪个需要 UIA pattern，是无穷尽的框架矩阵。ZCode 为此维护了一张 class-name 表并靠 fixture 证据才敢加条目。
3. **界面改动检测与抢占协调**。这是「敢让它在桌面上动手」的分界线。Sky 的做法是集合比对，抓不到「同一元素内容被改」，我们要补上。
4. **DPI 与坐标一致性**。所有坐标必须同源，否则「显示位置 = 投递位置」失效且自检不出。
5. **窗口身份**。HWND 会被复用，一个应用可能横跨多个进程（UWP 双进程实测）。

## 九、不需要做的

| 不做 | 理由 |
|---|---|
| `policy/auth.rs` | 没有账号体系 |
| `policy/managed.rs` | 不需要远程策略 |
| `policy/url_policy.rs` | 不需要浏览器黑白名单 |
| `codex/notify_config.rs` | 回合由 ChatLuna 驱动 |
| 音频录制 | 桌宠不需要 |
| 覆盖层 | 桌宠独立功能，本期不做 |
| `windows_desktop` 全桌面会话 | 窗口级够用 |
| macOS 后端 | 首版只做 Windows |

## 十、一句话总结

Sk y 的 JS 层是一份**完整可读的协议规格**，二进制里是一份**以错误文案形式存在的行为规格**。重写它是「按已知规格实现」，不是「猜黑盒」。

最大的不确定性不在协议，在 UIA 树的压缩策略与输入通道矩阵——这两块 Sky 的实现细节在二进制里，需要我们自己设计并实测。