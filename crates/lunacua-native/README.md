# lunacua-native

`lunacua-native` 为 Windows 执行器提供应用与窗口枚举、UI Automation 观察、截图和键鼠输入。helper 将这些接口暴露给 TypeScript SDK；在 ChatLuna 中使用时，参见[项目使用说明](../../README.md)。

## 接口与坐标

| 模块 | 用途 |
| --- | --- |
| `win::apps`、`win::window` | 合并应用目录来源，关联窗口，读取窗口身份、边界及前台状态。 |
| `win::tree`、`win::uia` | 在专用 STA 线程读取 UIA 树、文本、选区和焦点。调用方按超时返回。 |
| `win::capture` | 通过 Windows Graphics Capture 获取显示器画面，按目标矩形裁剪并编码 JPEG。 |
| `win::action`、`win::desktop`、`win::input` | 校验输入目标、派发鼠标与键盘事件，返回派发状态。 |
| `win::policy`、`win::url_policy` | 判断应用和浏览器 URL 是否符合本地策略。 |
| `win::cursor_manager`、`win::overlay` | 管理系统光标的隐藏与恢复，并向独立覆盖层发送绘制指令。 |
| `win::audio` | 采集默认回放设备上的混音，输出 24 kHz、16 位、双声道 WAV。 |

窗口边界使用屏幕物理像素；窗口相对坐标以窗口左上角为原点。截图记录保留捕获区域和实际编码尺寸，供输入时把图像像素换算为屏幕位置。窗口截图取自显示器的可见画面：覆盖窗口的菜单或弹窗也会出现在截图中。

## 构建与验证

在 Windows 的仓库根目录运行：

```powershell
cargo test -p lunacua-native --lib
cargo run -p lunacua-native --example probe
```

`probe` 列出当前桌面的窗口。[examples](examples) 还包含按能力划分的诊断程序，例如用 `treeprobe` 检查 UIA 树，用 `desktopprobe` 查看截图几何信息，用 `inputprobe` 在交互桌面上验证点击、输入和剪贴板。输入类示例会操作真实窗口，运行前先查看对应示例的目标选择和参数。
