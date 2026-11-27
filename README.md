# luna-cua

luna-cua 让 ChatLuna 的模型直接操作宿主所在的 Windows 电脑。它可以从应用目录打开程序，读取窗口中的文字和控件，按截图点击、输入或拖动。例如，在窗口模式下，模型可以打开计算器、按下数字键，再读取计算结果。也可以在 Node.js 中单独使用 TypeScript SDK。

当前提供 **Windows x64** 原生执行器和 npm 平台包。桌面操作发生在运行执行器的交互式 Windows 会话中。两份可执行文件依赖 `VCRUNTIME140.dll`；系统缺少该 DLL 时，安装 [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist)。macOS 后端尚未提供。

## 接入 ChatLuna

宿主需要 ChatLuna v2 的工具与权限服务，以及 `@lunacua/core`。Windows 执行器随同版本的可选依赖 `@lunacua/win32-x64` 安装，请保留 npm 可选依赖。使用本地发布包的安装方式见下文。

在宿主插件的 `apply(ctx)` 中注册：

```ts
import * as computerUse from '@lunacua/core/chatluna'
import type { Context } from 'cordis'

export function apply(ctx: Context) {
  ctx.plugin(computerUse)
}
```

注册后，模型通过 `computer_run({ code })` 执行 JavaScript。同一回合可以复用窗口引用和脚本变量。ChatLuna 通过 `tool:computer_run` 授权；工具访问的是本机桌面，管理员可用 `enableWrites: false` 将操作限制为观察。

## 选择操作模式

宿主在注册时选择模式，默认按窗口操作。

| 模式 | 适用场景 | 如何确认操作结果 |
| --- | --- | --- |
| `window` | 打开指定应用，在窗口中读取控件、填写表单或点击按钮 | 从 `computer.apps()` 匹配应用，选择或打开窗口。`win.observe()` 自动将窗口截图附在工具结果中；传入 `{ tree: true }` 可同时读取控件树。 |
| `desktop` | 从桌面图标启动程序、操作开始菜单或跨应用拖动 | 用 `desktop.get_screenshot()` 捕获整个桌面，通过 `nodeRepl.emitImage()` 展示。可在一次工具调用中连续执行点击、截图和展示。 |

例如，宿主可以用 `ctx.plugin(computerUse, { mode: 'desktop', cursorStyle: 'highlight' })` 启用全桌面模式，并在截图上标出指针热点。两种模式都返回原始像素尺寸的截图，并向模型适配器请求 `original` 图像精度。全桌面坐标以最近截图的左上角为原点；键盘输入发往当前焦点。Windows 管理策略设有应用或 URL 拒绝规则时，全桌面模式会拒绝启动。

[SDK 使用说明](packages/core/README.md) 包含两种模式的脚本示例、只读配置、光标选项及独立 SDK 接口。

## 从源码构建与测试

在 Windows x64 上准备 Node.js（本仓库使用 Node.js 24 验证）、npm、Rust 1.87 或更高版本，以及 MSVC C++ 构建工具和 Windows SDK。从仓库根目录安装开发依赖：

```powershell
npm ci
```

编译和测试 ChatLuna 适配器需要模板分发的宿主包。已配置宿主依赖的开发环境可直接执行后续检查。对于干净检出，在 PowerShell 中从模板的 `vendor` 目录加载依赖；Cordis 由 `npm ci` 安装：

```powershell
./scripts/ci-host.ps1 -VendorDirectory C:/path/to/boilerplate/vendor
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

在一个空的 npm 项目中安装这两个 `.tgz`（以下以 0.1.0 为例，将路径替换为实际产物目录）：

```powershell
npm install --ignore-scripts C:/path/to/packages/lunacua-win32-x64-0.1.0.tgz C:/path/to/packages/lunacua-core-0.1.0.tgz
```

将[安装验收脚本](scripts/probe-installed.mjs)复制到该项目根目录。在空闲的交互式 Windows 桌面上，清除 `LUNA_HELPER_BIN` 和 `NODE_PATH` 后运行 `node probe-installed.mjs`。脚本使用安装包中的执行器握手、枚举窗口，并启动和关闭覆盖层。

## 发布到 npm

| 发布顺序 | 包 | 发布内容 |
| --- | --- | --- |
| 1 | `@lunacua/win32-x64` | Windows x64 的 helper、覆盖层、包清单、项目许可证，以及 Cargo 依赖和 Rust 标准库声明 |
| 2 | `@lunacua/core` | 独立 SDK 与 ChatLuna 适配器的 JavaScript、TypeScript 声明、包清单、SDK README 和项目许可证 |

[发布工作流](.github/workflows/release.yml) 在推送到 `main` 时比较推送前后的版本。首次建立分支和版本未变的推送跳过发布；稳定版发布为 `latest`，预发布版（如 `0.2.0-beta.1`）发布为 `next`。

### 首次配置

1. 分别进入 npm 上 [core](https://www.npmjs.com/package/@lunacua/core/access) 和 [win32-x64](https://www.npmjs.com/package/@lunacua/win32-x64/access) 的包设置，添加 **Trusted Publisher → GitHub Actions**。Owner 填 `Procyon-Nan`，Repository 填 `luna-cua`，Workflow filename 填 `release.yml`；Environment 留空，并允许直接发布（`npm publish`）。工作流使用 GitHub OIDC，不需要 npm token。
2. 在 [仓库的 Actions secrets](https://github.com/Procyon-Nan/luna-cua/settings/secrets/actions) 创建 `CHATLUNA_VENDOR_TOKEN`。使用对 `ChatLunaLab/boilerplate` 有 **Contents: Read** 的细粒度 GitHub token；组织要求批准时，先完成批准。这个凭据只用于 Windows 构建作业读取指定提交的 `vendor/`。发布作业仅接收两个已验收的压缩包。

### 更新版本

在仓库根目录安装开发依赖后，传入要发布的新版本：

```sh
npm run release:version -- 0.1.1
```

命令同步更新 npm 工作区与两个包的版本、core 对平台包的精确依赖、Cargo 工作区版本和两份锁文件。更新 [CHANGELOG](CHANGELOG.md)，提交并推送 `main` 即可，无需打 Git 标签或本地运行 `npm publish`。一次推送发布最终提交中的版本。

Windows 构建作业执行类型检查、SDK 和 Rust 测试，并从打好的 tarball 验证安装与 helper 握手。独立的发布作业先发平台包，待公开 registry 返回与本地 tarball 一致的 SHA-512 后再发 core；最后一个 Windows 作业只从 npm 安装 core，验证它能自动装上平台包并启动执行器。

如果 npm 已接受上传但版本仍在处理中，可在 GitHub Actions 对原运行选择 **Re-run failed jobs**。发布作业复用该次构建产物：已发布且校验值一致的包跳过，不一致时停止。

## 更多资料

- [窗口操作与双窗口测试夹具](doc/05-operations/fixtures/README.md)
- [协议说明](doc/03-protocol/lunacua-protocol.md)
- [平台验收矩阵](doc/05-operations/computer-use-acceptance.md)
- [版本记录](CHANGELOG.md)
- [MIT 许可证](LICENSE)
