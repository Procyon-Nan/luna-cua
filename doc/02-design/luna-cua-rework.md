# luna-cua 改造清单

对应[会话与操作契约](computer-use.md)。保留现有 Windows 原生能力和 stdio 传输，重做执行器中管理任务、观察和输入的部分。LivingFairy 继续加载 `@lunacua/core/chatluna`，模型侧改为一个 `computer_run` 入口。实施顺序按依赖排列。

2026-11-22：Windows 的持久 JS 已接通枚举、显式切窗、观察、点击、文字输入、按键、滚动、拖动和读回。真实 helper 已核对能力握手、跨进程独占和无效输入拒绝；四类新增动作的 JS 调用、参数及读回由协议夹具验证。真实 Windows 控件写入与跨窗业务验收、整屏动作迁移、macOS 后端及平台分发尚待完成。

2026-11-23：Windows x64 已建立独立 npm 平台包，见[安装验收记录](../05-operations/implementation-status.md)。双窗口登记与草稿读回已通过脚本验收；另有一次 ChatLuna 模型回合完成从桌面经启动器打开应用，详见[验收记录](../05-operations/computer-use-acceptance.md)。双窗口登记的模型回合、整屏动作迁移和 macOS 后端仍待完成。

| 顺序 | 改哪里 | 具体改动及交付条件 |
|---|---|---|
| 1. 协议与平台边界 | [helper 协议](../../crates/lunacua-helper/src/protocol.rs)、[TS 协议类型](../../packages/core/src/types.ts)、[会话客户端](../../packages/core/src/session.ts) | 从直接导入 HWND、UIA 和 Windows 截图器的 RPC 方法里拆出与操作系统无关的会话、窗口引用、观察、动作回执。规定 helper 握手返回协议版本与能力，版本不匹配在首次输入前失败。保留 [transport.ts](../../packages/core/src/transport.ts) 的帧传输。交付一组两端共用的协议样例：同一观察的树/图、过期观察、投递前拒绝、部分输入后断连。 |
| 2. 执行器所有权与原生输入 | [helper 入口](../../crates/lunacua-helper/src/main.rs)、[窗口动作](../../crates/lunacua-native/src/win/action.rs)、[观察注册表](../../crates/lunacua-native/src/win/registry.rs)、[桌面动作](../../crates/lunacua-native/src/win/desktop.rs) | 由 helper 取得本机交互桌面的独占权，所有输入入口统一检查所有者、世代、观察及实际目标。将隐式抢前台改成显式切窗；将捕获矩形、返回图像尺寸及转换关系登记在同一观察中。原生窗口枚举、UIA、截图、输入等底层方法逐条接入。用旧观察、第二个 helper、截断的写入验证：不串窗、不重放、能区分未发送和结果未知。 |
| 3. TS 桌面 SDK | [service.ts](../../packages/core/src/service.ts)、[session.ts](../../packages/core/src/session.ts)、[index.ts](../../packages/core/src/index.ts) | 把共享 service 的“串行执行一条 RPC”改为“显式取得并持有任务会话”。对模型提供 `windows()`、`window.activate()`、`window.observe()`、`view.click/type/drag`；只允许从返回对象发起操作。句柄销毁和取消在宿主生效；迟到的 Promise 不能恢复所有权。验证两个窗口可复用，两个任务不共享窗口引用。 |
| 4. ChatLuna 与 JS | [适配器入口](../../packages/core/src/chatluna/index.ts)、[回合管理](../../packages/core/src/chatluna/turns.ts)、[旧十工具定义](../../packages/core/src/tools.ts) | 用一个直接注册的 `computer_run` 替换面向模型的十工具入口，不做“JS 调旧工具”的套壳。按 `call.turn` 创建受限 JS 上下文；宿主只注入桌面 SDK 和 `show`。单次调用可执行动作再观察，跨调用保留 JS 变量；截图经工具结果进入下一次模型请求。实测正常、失败、停止及卸载出口都能终止执行。切换后移除只服务旧入口的 schema 和包装。 |
| 5. macOS 后端 | [native crate 入口](../../crates/lunacua-native/src/lib.rs)、[协议层](../../crates/lunacua-helper/src/protocol.rs) | 将 crate 根的 `cfg(windows)` 下移到平台模块，公共协议不得泄漏 Win32 句柄或全局物理像素。macOS 使用 ScreenCaptureKit 定位与捕获窗口、Accessibility 查询元素与焦点、Core Graphics 投递输入。分别记录最低系统版本、捕获/辅助功能授权、AX 与捕获窗口的关联证据、点与像素换算、拒绝和部分投递的处理。两个同标题窗口无法唯一关联时禁止猜测。 |
| 6. 安装与分发 | [package.json](../../packages/core/package.json)、[locate.ts](../../packages/core/src/locate.ts) | 现有 npm 清单只列 `lib`。按系统和架构分发 helper；Windows 包同时包含实际启动依赖的组件；macOS 清单明确可执行文件、架构、最低系统版本和签名身份。生产定位只接受已安装且协议兼容的后端，开发目录查找仅作显式调试入口。Windows 做干净安装；macOS 核对构建配置和包清单，有产物时核对架构与签名信息。 |

**第一笔代码改动**：选“枚举窗口 → 观察 → 点击 → 再观察”一条路径，在新协议下跑通现有 Windows helper。把输入前的目标校验、图像坐标和丢失回执与正常路径一起实现；用假后端在投递前后分别断连，用 Windows 夹具读回真实结果。之后让持久 JS 直接调用这条路径，再按相同契约迁移输入、滚动、拖动和整屏动作。这样能提前发现协议是否足够表达 macOS 差异，也不会先投入重写已经能用的捕获和 UIA 代码。

**验证口径**：Windows 承担[真实桌面验收](../05-operations/computer-use-acceptance.md)。macOS 在没有设备的条件下，以 Apple API 和 SDK 可用性核查、平台模块审查、在 Windows 可运行的坐标与协议样例为本轮依据。若取得 macOS 构建环境，可另外记录编译和打包结果；无论是否编译，TCC 授权、签名后首次启动、Retina 落点、Space 与模态窗口行为均标注“未实机验证”，不作为 Windows 工作或本轮设计完成的前置条件。
