# Windows helper 与 Sky 对照验收

日期：2026-11-25。参考本机 `@oai/sky@0.7.17` 包，平台为 Windows x64。

## 修复

`keys.rs` 将 Alt/Option 解析为 `VK_MENU`（0x12），但修饰键校验漏掉该值，导致 `Alt+F4` 等组合键在派发前失败。校验改用命名的 Windows 常量，加入通用 Alt，同时保留左右 Alt。新增回归测试覆盖 Alt、alt、Option、Alt_L、Alt_R 以及错误的非修饰键。

## 加载产物

以模板实例的 LivingFairy 包为起点解析 `@lunacua/core` 与 `lunacua-helper.exe`；实际子进程与解析结果一致。用原生包的 `prepack.mjs` 执行 locked release 构建，并按 SHA-256 核对构建目录、原生包和实例安装副本中的 helper、overlay。

## 与 Sky 对照

| 项目 | Sky 0.7.17 的证据 | luna-cua |
| --- | --- | --- |
| 全桌面点击 | `desktop_client.js` 原样传 x/y 给 `desktop_click`；Swift helper RVA 0xAEA13、0xAEA2B 将截图坐标加桌面原点 | `desktop_point` → `RecordedScreenshot::screen_point` 映射截图像素到屏幕坐标；本机原尺寸截图比例为 1 |
| 截图触发 | click 只等待输入 RPC；get_screenshot 与 emitImage 由调用脚本执行 | 同样显式截图；输入回执不承诺应用加载完成 |
| 系统光标 | Swift helper 三处调用在 0x1DB6DE、0x1DB723、0x1DC17B 传 false，经过 0x1BD080 → 0x1BE450，最终在 0x1BE591 调用 Session2 的光标采集 setter | 默认隐藏；仅 `system` 开启 WGC 的光标采集，`highlight` 在截图上按系统热点绘制标记 |
| 操作覆盖层 | Swift helper 0x13753C 传 0x11，0x137541 调用 `SetWindowDisplayAffinity`；失败文案标明 Computer Use overlay | `overlay/renderer.rs` 使用 `WDA_EXCLUDEFROMCAPTURE` |
| Alt | Sky JS 原样传递 press_key 参数；本次未完整还原 Swift 键盘解析函数 | 已修复通用 Alt 修饰键校验，并验证真实输入 |

Sky 的系统光标和操作覆盖层均不进入上述截图路径。模型可看到应用产生的悬停高亮、提示框，光标本体不在截图中。当前 ChatLuna DesktopCell 也未自动启动可选覆盖层。

## 验收

- `cargo test --locked -p lunacua-native --lib win::keys::tests`：6 项通过。
- 原生包的 locked release 构建通过。
- 经 LivingFairy 实际依赖入口创建桌面会话，使用专用 WinForms 测试窗口验证：
  - 点击 (929,533)，测试按钮收到 Click 事件。
  - 移动至 (1109,678)、(1259,678)，窗口收到的屏幕坐标与输入逐点一致。
  - 两次截图中覆盖上述位置的白色区域像素完全相同，RGB 全为 255，光标未被捕获。
  - `Alt+F4` 返回 sent，测试窗口收到 FormClosed 事件。
- 测试会话正常关闭，无遗留 helper 或 overlay 进程。

本记录覆盖本机单屏原尺寸坐标、截图光标排除、Alt 修饰键及产物加载。Sky 原生点击函数的全部内部等待、多屏布局和其他平台未在本轮重新验收。
