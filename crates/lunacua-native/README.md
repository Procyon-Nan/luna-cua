# lunacua-native

Windows 原生能力层。只依赖 `windows` crate，不引入任何 UIA/截图封装库。

对上层暴露窄接口：窗口枚举、无障碍树、截图、输入、剪贴板、进程与完整性级别。

所有坐标在离开本 crate 之前统一为**物理像素、屏幕坐标**；窗口相对坐标的换算
在 `Rect::to_screen` / `Rect::to_local`。

## 模块

| 模块 | 职责 |
|---|---|
| `error` | 21 个可区分错误变体 + JSON-RPC 错误码映射 + 给模型读的英文文案 |
| `win::dpi` | DPI 感知声明（幂等）、窗口/系统 DPI、逻辑↔物理换算、显示器工作区 |
| `win::process` | 进程名、镜像路径、完整性级别、是否提升 |
| `win::window` | 窗口枚举与噪声过滤、DWM 扩展边框、身份复核、最小化恢复、UWP 子窗口下钻、锁屏检测 |
| `win::tree` | UIA 遍历（`FindAllBuildCache`）、压缩、格式化、`TextPattern` |
| `win::uia` | 专用 STA 线程 + `recv_timeout`，挂住的 provider 不会拖死主线程 |
| `win::keys` | 键名别名表（X11 风格多别名）→ 虚拟键码 |
| `win::input` | `SendInput` 鼠标键盘、焦点建立、剪贴板读写与校验 |
| `win::capture` | WGC 显示器级捕获 → D3D11 回读 → WIC 裁剪缩放 → JPEG |
| `win::registry` | 观察世代、元素注册表、过期判定 |
| `win::guard` | 三层界面改动检测（身份集合 / 带值集合 / 结构形状） |
| `win::action` | 动作阶梯、坐标复核、派发观察者 |
| `win::settle` | 稳定性等待、观察记录 |
| `win::apps` | 应用目录（`shell:AppsFolder` + `App Paths` + 运行中进程）、shell 启动 |
| `win::shell_apps` | `shell:AppsFolder` 枚举：AUMID 与显示名 |
| `win::audio` | WASAPI loopback → 24 kHz / 16 位 / 双声道 WAV |
| `win::user_assist` | `UserAssist` 使用次数与最近使用时间（ROT13 值名、FILETIME） |
| `win::cursor_manager` | 系统光标抑制：自调用子进程 + 命名事件 + `SPI_SETCURSORS` 复原 |
| `win::overlay` | 覆盖层：协议、控制端、DirectComposition 渲染器 |
| `win::desktop` | 桌面级坐标输入 + 截图引用校验 |

## 示例

| 示例 | 用途 |
|---|---|
| `probe` | 窗口枚举冒烟测试 |
| `treeprobe` | UIA 树与耗时 |
| `inputprobe` | 激活 → 点击 → 输入 → 观察 → 剪贴板 |
| `captureprobe` | 截图三种缩放下的大小与合法性 |
| `captureall` | 逐个窗口截图并落盘 |
| `windowdiag` | 逐条打印窗口过滤判据，诊断「为什么这个窗口不在列表里」 |
| `editprobe` | 用 Win32 `EDIT` 对照代理对事件顺序 |
| `longtype` | 长文本单次输入的可靠性 |
| `pastetest` | 剪贴板粘贴的可靠性 |
| `typingtest` | 分块输入策略对比 |
| `typematrix` | 批次大小 × 间隔的正确率矩阵 |
| `typeverify` | 物理逐字输入 9 类文本的回归测试 |
| `textverify` | 剪贴板输入路径 8 类文本的端到端验证 |
| `unicodeprobe` | Unicode 输入与剪贴板回读 |
| `clipread` | 读当前剪贴板并打印码位 |
| `appsprobe` | 三条来源的应用目录计数与样本 |
| `audioprobe` | 2 秒 loopback 录制，校验 WAV 格式与时长 |
| `desktopprobe` | 整显示器截图，校验几何字段与 JPEG |
| `selectionprobe` | 多选控件的 `selected_elements` |
| `cursorprobe` | 系统光标抑制：抑制生效、父进程崩溃后自动复原 |
| `overlayprobe` | 覆盖层：窗口建立、截图排除、多帧绘制、干净退出 |

## 关键不变量

- `sizeof(INPUT) == 40`（x64）。28 字节的旧定义会让 `SendInput` 静默返回 0。
- 代理对的四个事件必须连续（`down(hi) down(lo) up(lo) up(hi)`）。
- UIA 的 `FindAll` 不应用缓存请求，必须用 `FindAllBuildCache`。
- 截图是显示器级捕获，抓到的永远是屏幕上可见的合成结果。
- loopback 端点没有播放内容时不产生数据包：录到的是空 WAV，不是失败。
- `App Paths` 的可执行路径在键的默认值（空串名）里，不是名为 `Default` 的值。
- WinUI 的文本管线要求逐字符间隔 30 ms 才不丢字；`type_text` 因此默认走剪贴板。
- `SetSystemCursor` 会**销毁**传入的句柄，每个被替换的光标都要一个新副本；
  复原用 `SPI_SETCURSORS` 一次完成。
- `IDCompositionSurface::BeginDraw` 返回的 D2D 上下文**不能**调 `EndDraw`：
  这一帧由 `surface.EndDraw` 收尾。多调一次会让设备进入
  `D2DERR_WRONG_STATE` (0x88990001)，第三帧起全部失败。
- 覆盖层窗口不能用 `WS_EX_LAYERED`——分层窗口不能作为 DirectComposition 目标。