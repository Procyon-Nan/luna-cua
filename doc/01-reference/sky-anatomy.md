# Sky 完整拆解

本文汇总 `@oai/sky@0.7.17` 的交付物、传输协议和 Windows 行为记录。各节区分已读取的接口、二进制证据与本机测试。

## 一、它是什么

一个 Windows/macOS/Linux 桌面自动化执行器，以 npm 包形式分发，作为 Codex App 的组件运行。

本机单独启动 helper 时返回 `failed to launch codex app-server: program not found`。该路径依赖 Codex app-server。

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
│       │   ├── project/cua/sky_js/src/     JS 客户端与各平台传输层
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

`policy/` 与 `codex/` 记录 Codex 的授权和宿主集成。luna-cua 使用自己的宿主入口和本地执行器。

## 五、协议（要重写的核心）

### 帧格式两套

| | Windows（默认） | macOS / 建议统一 |
|---|---|---|
| 帧 | NDJSON，`\n` 分隔 | `u32 LE` 长度前缀 |
| 信封 | `{id, method, params, meta?}` | JSON-RPC 2.0 |
| 响应 | `{id, ok, result\|error\|approvalRequest}` | `{id, jsonrpc, result\|error}` |

Windows spawn 传输采用自定义消息信封。

u32 LE 前缀给出载荷的字节长度，读取端可直接按长度读取。本文涉及的 JSON 载荷仍需 UTF-8 解码和 JSON 解析。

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
| 中文输入 | `KEYEVENTF_UNICODE` | 核对 x64 `INPUT` 结构大小 |
| 剪贴板 | 写 → 读回校验 → `Ctrl+V` | 中 |
| 界面改动检测 | 「已知元素集合」比对（非钩子、非事件） | 中 |
| 中断 | 物理 Escape → 退出码 130 + 标记文件 | 低 |
| 覆盖层 | D2D/DWM 合成 + 动画 + 系统光标抑制 | 中（本期不做） |
| 音频 | WASAPI 采集 | 不做 |

## 七、重写的现实约束

### 已经实测确认的难点

| 测试条件 | 结果 |
|---|---|
| UIA 缓存会爆炸 | 某 Chrome 窗口 Walker 11 节点 / 2.4s，CacheRequest 1980 节点 / **182s** |
| `SetProcessDpiAwarenessContext` 非幂等 | 第二次调用返回 `ERROR_ACCESS_DENIED` |
| `INPUT` 结构体是 40 字节 | 用 28 字节旧定义会静默失败（`SendInput` 返回 0 且 `GetLastError()==0`） |
| `GetWindowRect` 与可见边界 | 未声明 DPI 时测得 1.25× 差异，声明后仍相差 16 px |
| `SendInput` 不能后台 | 只进焦点窗口 |
| Chromium 无障碍默认关闭 | VS Code 只有 13 节点、QQ 只有 2 节点 |
| UIA 调用阻塞 | 冻结 provider 后，调用历时约 390 秒才返回 |

## 八、需要分别验证的机制

1. **UIA 树的压缩与呈现**。原始树有几百到几千节点，要压到模型能读的几 KB，同时保留定位能力。Sky 的 `accessibility_tree.js`（Linux 侧，可读）展示了压缩规则：剪枝、单子容器提升、同 role 链扁平化、相邻 text 合并。Windows 侧的规则在二进制里，要自己设计。
2. **输入通道选择**。ZCode 为不同窗口类记录了 `WM_CHAR`、`SendInput` 和 UIA pattern 的适用条件。新增规则需要控件级测试。
3. **界面改动检测**。元素集合比对可发现新增节点；同一元素的内容变化需要另外观察。
4. **DPI 与坐标一致性**。所有坐标必须同源，否则「显示位置 = 投递位置」失效且自检不出。
5. **窗口身份**。HWND 可被复用；测试中一个 UWP 应用关联了两个进程。

## 参考范围

以上证据用于比较客户端接口与平台机制。luna-cua 当前可用的功能见[项目 README](../../README.md)。