# ZCode 的设计参考

智谱 ZCode 的 Computer Use 实现。本机 ZCode **已卸载**（只剩 `AppData\Local\@zcodedesktop-updater\pending\ZCode-3.14.3-win-x64.exe` 一个更新包），因此本文件全部来自公开仓库文档。

## 开源边界

**ZCode 本身开源，但 Computer Use 的核心执行器没有开源。**

官方仓库说明【读到 `docs/desktop/computer-use-producer-detection.md`】：公开仓库里的 `@zcode/zcode-cua` 是**占位实现**，调用返回不可用。真正的执行器只随产品打包。

`npm install @zcode/zcode-cua` 这条旧文档虽存在，但公共 registry 对该包返回 **404**。

因此：**可以借鉴它的接口设计与踩坑记录，不能靠编译公开仓库得到能用的驱动。**

## 值得借的三件事

### 1. 回执三态：区分「已发出」与「已办成」

这是 ZCode 最有价值的设计，Sky 没有。

依据 `docs/cua/producer/cua-receipt-observation-contract.md`：

| 状态 | 含义 | 调用方应该做什么 |
|---|---|---|
| 已发送（sent） | 确定送达 | 重新观察以确认结果 |
| 可能已发送（possibly sent） | 不确定 | **不能重试**，先观察 |
| 未发送（not sent） | 确定未执行 | 可以安全重试 |

**为什么「可能已发送」时重试是错的**：重试会导致动作执行两次。例如向编辑器输入一句话，重试就会写两遍。

Sky 在这一点上更粗糙——它用 `WINDOWS_PASTE_OUTCOME_UNKNOWN` 这样的错误码表达不确定性（见 [../05-operations/error-messages.md](../05-operations/error-messages.md)），但没有把三态做成协议的一等公民。

**luna-cua 应当采纳三态回执**，因为这是「能让模型自己判断该不该重试」的唯一可靠依据。

### 2. 多会话光标：展示的隔离

依据 `docs/cua/producer/multi-session-cursor-overlay-spec.md`：

- 给不同会话分配**不同颜色的光标**
- 光标旁可显示当前动作
- 操作结束后隐藏

这和你设想的「展示自己的行为」很接近：即使没有 Live2D，用户也能看见角色正移向哪里、准备做什么。

**同时它记录了一个真实的失败**：

> 每个新的视觉 fire 承载路径都要同时接三层——scope 名单（TS）+ 入队拷贝（若有异步边界）+ 显式 session 变体（native fire 点）

他们漏了第三层，屏幕上冒出第二个默认蓝光标。

这条教训直接决定了 luna-cua 的展示总线设计：**事件必须在动作真正投递的那一刻由执行层产生**，不能由上层事后补发。

### 3. Windows 输入三级阶梯

依据 `docs/cua/2026-10-13-windows-input-delivery-spec.md`：

```
UIA patterns → PostMessage(WM_*) → 前台 SendInput
```

并且明确写着：**`S_OK` 只证明调用被接受，不证明业务生效**。对 Chromium 结构性不信任 UIA。

这与我们自己的实测完全吻合（见 [../04-platform/windows-native.md](../04-platform/windows-native.md)）。

**这条路线是 ZCode 独有的。** Sky 的 Windows helper 导入表里既没有 `PostMessageW` 也没有 `SendMessageW`，输入只有 `SendInput` 一条通道（见 [sky-helper-internals.md](sky-helper-internals.md) 第二节）。三家对比：

| | 输入通道 |
|---|---|
| Sky | 仅 `SendInput`（导入表实证） |
| ZCode | UIA pattern → PostMessage → SendInput 三级 |

## 可直接复用的踩坑清单

ZCode 维护的框架兼容性问题，省了我们大量实验：

| 问题 | 影响 |
|---|---|
| WPF 忽略 post 的指针消息，除非真实光标在窗口上 | 后台点击对 WPF 无效 |
| WPF/XAML 只从系统输入队列取键盘 | `PostMessage(WM_CHAR)` 对 WPF 无效 |
| `WM_KEYDOWN` 无法表达 Ctrl/Shift 组合，也不更新 `GetKeyState` | 组合键必须降级到前台 |
| VCL 丢弃拖拽 | Delphi 应用不支持后台拖拽 |
| WinForms TrackBar 控件级丢弃 | 单个控件不支持 |
| GTK3 无 atk-bridge | 结构上不可用 |

**滚动探针结论**（35 组合）：

- `WM_MOUSEWHEEL` 在 10 个场景**全失败**
- 只有 WPF/WinUI3 在**根窗口**接受 `SB_*` codes
- WinForms / Qt6 / GTK3 全忽略

**已知未测**：21 处文本路径焦点违规未解释；高完整性 UIPI **未做真实测试**。

## Windows 运行时架构

依据 `docs/cua/windows-product-runtime.md`：

```
Windows Helper (Node, ELECTRON_RUN_AS_NODE=1 fork windows-helper.js)
  └─ ax_native.node  (node-gyp 编译的 N-API addon, C/C++)
Broker: 命名管道 + bearer token + PID 复核
截图: WGC（display / window），不承诺 HDR/ICC
```

**为什么不学 Sky 交付一个独立 `.exe`**：ZCode 复用 Electron 内置的 Node 运行时，省掉一份运行时体积与打包复杂度，代价是必须依赖 Electron 宿主。

对 luna-cua 的启示：我们没有 Electron 宿主，这条不适用。但**命名管道 + bearer token + PID 复核**这个 broker 模式值得考虑——比 stdio 更强的隔离，代价是复杂度。

## macOS 后台输入

依据 `docs/cua/producer/macos-background-input-mode.md`：

- 方案是 `SLEventPostToPid`（**私有 SkyLight ABI**）+ `CGEventPostToPid`，配合「合成焦点」
- AX 优先
- **`foreground_required` 在真机上 7 次调用失败 6 次**——用户一动鼠标就崩
- `NSOpenPanel` 直接忽略窗口级键盘事件

**这是 macOS 后台输入不可行的直接证据。** 我们首版只做 Windows，这条不影响当下，但决定了 macOS 版的产品承诺必须更低。

## AX 树预算

依据 `docs/cua/producer/ax-tree-optimization-design.md`：

- Calculator：58 元素 ≈ 9435 字符
- 11 次快照共 112k 字符
- Chrome 搜索页：80 元素里 56 个是 `AXGroup`、75 个无 name/value 且被 `truncated=true` 截断
- 提出 `state_id + node_id + index` 三件套 + **<40% 的 diff 预算**

对我们自己的实测（见 [../04-platform/windows-native.md](../04-platform/windows-native.md)）对照：Edge 191 节点 / 30ms、ChatGPT webview 378 节点 / 41ms，比 macOS 的 AX 好得多。但**字符预算是通用需求**——不能按节点数限制，要按字符数。

## 与 Sky 的对比

| 维度 | Sky | ZCode |
|---|---|---|
| 开源 | 只有 JS 层可读 | 只有文档与设计公开，执行器闭源 |
| 定位模型 | `Window{app,id,title?}` | 官方文档未完整公开 |
| 元素寻址 | `element_index`，helper 三重校验（runtime ID / 进程 / 父节点） | `state_id + node_id + index`（拒绝 stale） |
| 回执 | 有 `OUTCOME_UNKNOWN` 错误码，非一等公民 | **三态回执，一等公民** |
| 展示 | 自绘光标 + 状态条（Swift 独立进程） | 多会话彩色光标 |
| Windows 输入 | 激活 + SendInput（单通道） | 三级阶梯（UIA → PostMessage → SendInput） |
| 后端传输 | stdio NDJSON / u32LE 帧 | 命名管道 + bearer token + PID 复核 |
| 权限 | 应用级审批 + 持久化 | 未公开 |
| 已知缺陷 | 元素校验只保证身份不变，不保证观察语义仍有效 | 浏览器自动化与 CUA 是两套，易混 |

**luna-cua 的定位**：取 Sky 的 API 表面（成熟、有文档、有 SKILL 手册），取 ZCode 的回执三态与元素寻址严格性。

## 来源

- https://github.com/zai-org/ZCode
- https://github.com/zai-org/ZCode/blob/main/docs/cua/2026-08-27-computer-use-unsupported-environment-ui-spec.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/windows-product-runtime.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/2026-10-13-windows-input-delivery-spec.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/2026-10-19-scroll-postmessage-probe-report.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/producer/multi-session-cursor-overlay-spec.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/producer/cua-receipt-observation-contract.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/producer/macos-background-input-mode.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/producer/ax-tree-optimization-design.md
- https://github.com/zai-org/ZCode/blob/main/docs/cua/producer/windows-helper-transport-ready.md
- https://github.com/zai-org/ZCode/blob/main/docs/desktop/computer-use-producer-detection.md