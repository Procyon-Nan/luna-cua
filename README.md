# luna-cua

luna-cua 是 Node.js 的本机桌面自动化 SDK。它可以列出应用和窗口，读取控件和截图，按观察结果点击、输入或拖动。可以直接调用 TypeScript API，也可以在持久的 QuickJS 环境中分步执行脚本。

当前提供 **Windows x64** 原生执行器和 npm 平台包。桌面操作发生在运行执行器的交互式 Windows 会话中。两份可执行文件依赖 `VCRUNTIME140.dll`；系统缺少该 DLL 时，安装 [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)。macOS 后端尚未提供。

## 安装与使用

Windows x64 用户安装核心包时保留 npm 可选依赖，npm 会安装同版本的原生执行器：

```sh
npm install --include=optional @lunacua/core@^0.4.0
```

以下 ESM 示例在交互式 Windows 会话中列出已打开的窗口并释放执行器：

```js
import { Session, resolveHelperPath } from '@lunacua/core'

const session = new Session({ binaryPath: resolveHelperPath(), parentPid: process.pid })
try {
  await session.start()
  for (const win of await session.windows()) {
    console.log(win.windowId, win.title)
  }
} finally {
  await session.dispose()
}
```

需要让脚本分多次观察、操作和读回时，使用 `@lunacua/core/runtime`。窗口模式以应用目录和窗口为入口，支持控件树和截图；桌面模式适合操作开始菜单、任务栏和跨窗口界面。运行时返回文本或图像数据，由宿主决定如何展示，并管理授权与任务生命周期。完整示例见 [SDK 使用说明](packages/core/README.md)。

**从 0.1.x 迁移：** 直接使用协议 SDK 的宿主继续从 `@lunacua/core` 导入。原有 ChatLuna 工具适配由 LivingFairy 提供；0.2.0 起核心包只提供协议 SDK 和通用脚本运行时。

## 多屏观察与引导

`desktop.observe()` 首次返回鼠标所在屏幕的截图，多屏时还会附上其他屏幕的编号概览。`desktop.observe({ display: 2 })` 切换观察对象，`desktop.observe({ display: "all" })` 查看完整虚拟桌面。坐标始终取自最新主图。

普通观察补足输入结束后的 500 毫秒刷新间隔。局部状态更新可用 `await desktop.observe({ delay: 1500 })` 延迟取图。等待启动页切换等大范围变化可用 `await desktop.observe({ waitForChange: 15000 })`，画面明显变化时提前回图，超时返回最新画面。

同一回合内，窗口、桌面和缩略图截图共用 D3D11 设备，按显示器复用捕获对象。每次观察单独创建并关闭 WGC 会话和帧池，两次观察之间停止采集。回合结束时释放设备与捕获对象。

脚本可用 `desktop.highlight()` 或 `view.highlight()` 标注目标。需要用户亲自操作时，宿主调用 `cell.guide({}, signal)` 进入只读引导。每步显示说明，等待用户交互，随后清除标注并重新截图。详细参数见 [脚本与引导接口](packages/core/README.md#桌面标注与用户引导)。

## 自主操作时的用户介入与重新观察

脚本运行时要求 Windows helper 声明 `inputInterruption`。键鼠监控随桌面租约开启和关闭。指针从基准点沿任一轴移动至少 6 个物理像素后，当前观察失效。指针停止移动 300 毫秒后，单独执行一次只读观察，让模型核对画面再决定下一步。脚本捕获异常也无法继续本次操作。

用户点击、滚动、按键或介入拖动时，执行器释放持有的键鼠，本回合停止操作。物理 Escape 立即结束执行器。宿主应拦截受影响回复中的剩余调用，保留已派发和结果未知的回执，不自动重放输入。

## 从源码构建与测试

在 Windows x64 上准备 Node.js（本仓库使用 Node.js 24 验证）、npm、Rust 1.87 或更高版本，以及 MSVC C++ 构建工具和 Windows SDK。从仓库根目录安装开发依赖：

```powershell
npm ci
```

运行以下命令检查 TypeScript、测试 SDK 并构建原生执行器：

```powershell
npm run typecheck --workspace @lunacua/core
npm test --workspace @lunacua/core
cargo build --locked --release
cargo test --locked --workspace
```

核心包测试会先编译到 `packages/core/lib/`。Cargo 构建生成 `target/release/lunacua-helper.exe` 和 `lunacua-overlay.exe`，两者放在同一目录。要让宿主使用本次构建，可将 `LUNA_HELPER_BIN` 设置为 helper 的绝对路径。

## 本地打包和安装验收

在仓库根目录执行。平台包在打包时会针对 `x86_64-pc-windows-msvc` 编译两个可执行文件，核心包会重新编译 TypeScript：

```powershell
New-Item -ItemType Directory -Force target/npm/packages | Out-Null
npm pack --workspace @lunacua/win32-x64 --pack-destination target/npm/packages --json
npm pack --workspace @lunacua/core --pack-destination target/npm/packages --json
```

在一个空的 npm 项目中安装这两个 `.tgz`（以下以 0.2.0 为例，将路径替换为实际产物目录）：

```powershell
npm install --ignore-scripts C:/path/to/packages/lunacua-win32-x64-0.2.0.tgz C:/path/to/packages/lunacua-core-0.2.0.tgz
```

将[安装验收脚本](scripts/probe-installed.mjs)复制到该项目根目录。在空闲的交互式 Windows 桌面上，清除 `LUNA_HELPER_BIN` 和 `NODE_PATH` 后运行 `node probe-installed.mjs`。脚本使用安装包中的执行器握手、枚举窗口，并启动和关闭覆盖层。

## 发布到 npm

| 发布顺序 | 包 | 发布内容 |
| --- | --- | --- |
| 1 | `@lunacua/win32-x64` | Windows x64 的 helper、覆盖层、包清单、项目许可证，以及 Cargo 依赖和 Rust 标准库声明 |
| 2 | `@lunacua/core` | 协议 SDK 与脚本运行时的 JavaScript、TypeScript 声明、包清单、SDK README 和项目许可证 |

[发布工作流](.github/workflows/release.yml) 在推送到 `main` 时比较推送前后的版本。首次建立分支和版本未变的推送跳过发布；稳定版发布为 `latest`，预发布版（如 `0.2.0-beta.1`）发布为 `next`。

### 首次配置

分别进入 npm 上 [core](https://www.npmjs.com/package/@lunacua/core/access) 和 [win32-x64](https://www.npmjs.com/package/@lunacua/win32-x64/access) 的包设置，添加 **Trusted Publisher → GitHub Actions**。Owner 填 `Procyon-Nan`，Repository 填 `luna-cua`，Workflow filename 填 `release.yml`；Environment 留空，并允许直接发布（`npm publish`）。工作流使用 GitHub OIDC，不需要 npm token。

### 更新版本

在仓库根目录安装开发依赖后，传入要发布的新版本：

```sh
npm run release:version -- 0.2.1
```

命令同步更新 npm 工作区与两个包的版本、core 对平台包的精确依赖、Cargo 工作区版本和两份锁文件。更新 [CHANGELOG](CHANGELOG.md)，提交并推送 `main` 即可，无需打 Git 标签或本地运行 `npm publish`。一次推送发布最终提交中的版本。

Windows 构建作业执行类型检查、SDK 和 Rust 测试，再安装两个 tarball，通过脚本运行时枚举窗口。发布作业先发平台包，待公开 registry 返回与本地 tarball 一致的 SHA-512 后再发 core。最后一个 Windows 作业从 npm 安装 core，确认自动安装的平台包也能完成同一项验收。

如果 npm 已接受上传但版本仍在处理中，可在 GitHub Actions 对原运行选择 **Re-run failed jobs**。发布作业复用该次构建产物：已发布且校验值一致的包跳过，不一致时停止。

## 更多资料

- [使用 ChatLuna 的 DeepSeek 路由评估电脑操作](eval/README.md)
- [窗口操作与双窗口测试夹具](doc/05-operations/fixtures/README.md)
- [协议说明](doc/03-protocol/lunacua-protocol.md)
- [平台验收矩阵](doc/05-operations/computer-use-acceptance.md)
- [版本记录](CHANGELOG.md)
- [MIT 许可证](LICENSE)
