# luna-cua

给 ChatLuna 的 bot 提供 computer use 能力：读窗口、点元素、输入、截图。

[当前目标设计](doc/02-design/computer-use.md) · [Windows / macOS 验收矩阵](doc/05-operations/computer-use-acceptance.md) · [离线双窗口测试页面](doc/05-operations/fixtures/README.md)。下文构建和使用说明对应现有 Windows 实现。

实现取自对 OpenAI Sky 包（闭源）的逆向：导入表、反汇编、字符串常量池、
以及在本机真实桌面上的行为实测。Sky 的源码不可得，本仓库是按它的**可观测
行为**重新实现的一份，并补上它缺的两处（观察世代绑定、更完整的界面改动检测）。

## 组成

```
packages/core (TypeScript)      协议 + 会话 + ChatLuna 工具适配
        │ stdio JSON-RPC 2.0 (u32 LE 帧)
        ▼
crates/lunacua-helper (Rust)    执行器进程
        │                    ├─ 子进程：系统光标管理器（--system-cursor-manager）
        ▼                    └─ 子进程：lunacua-overlay（自绘光标与状态条）
crates/lunacua-native (Rust)    UIA / WGC / SendInput / WASAPI / DComp
```

## 构建

```bash
cargo build --release
npm ci
# 在已安装 ChatLuna v2 的开发环境中，让 packages/core 可解析下述宿主依赖，再运行：
npm run build --workspace @lunacua/core
```

`npm run build` 产出 `packages/core/lib/`，这是其他包依赖本包的入口。Rust
产物：`target/release/lunacua-helper.exe`、`target/release/lunacua-overlay.exe`
（覆盖层与 helper 同目录，helper 按相对路径拉起它）。

从源码构建核心包时，需要可解析的 ChatLuna v2 `@chatluna/agent`、`@chatluna/tool`、`@chatluna/schema` 和 `cordis`。本地模板项目使用开发链接提供这些类型；消费已打好的协议 SDK 不需要安装 ChatLuna。

## Windows x64 安装包

在 Windows 的仓库根目录打包：

```bash
mkdir -p target/npm/packages
npm pack --workspace @lunacua/win32-x64 --pack-destination target/npm/packages
npm pack --workspace @lunacua/core --pack-destination target/npm/packages
```

平台包按固定的 MSVC x64 目标和 Cargo.lock 构建，包含同目录的 helper 和覆盖层。核心包通过精确版本的可选依赖选取平台包；发布顺序是先平台包，后核心包。Windows x64 用户安装核心包时保留 npm 可选依赖即可。开发时可显式设置 `LUNA_HELPER_BIN`；路径无效会报错。macOS 尚无平台包。

在仓库外新建 npm 项目，用 `npm install --ignore-scripts` 安装两个本地 tarball。将[安装验收脚本](scripts/probe-installed.mjs)复制到该项目，清除 `LUNA_HELPER_BIN` 与 `NODE_PATH` 后运行 `node probe-installed.mjs`。脚本核对握手和窗口枚举，短暂取得桌面租约，由 helper 启停覆盖层并检查子进程已退出。请在桌面未被其他回合占用时运行。

## 验证

```bash
cargo test --workspace
cd packages/core
LUNA_HELPER_BIN=../../target/release/lunacua-helper.exe npm run probe        # 协议层
LUNA_HELPER_BIN=../../target/release/lunacua-helper.exe npm run probe:tools  # 工具层
```

## 在 ChatLuna 里使用

适配层在 `@lunacua/core/chatluna` 子路径，宿主把它当子插件注册：

```ts
import * as computerUse from '@lunacua/core/chatluna'

ctx.plugin(computerUse)
```

`@chatluna/tool` 与 `@chatluna/schema` 是 optional peer 依赖。只用协议层的
宿主 `import '@lunacua/core'` 即可，不会加载适配层。

## 模型入口

ChatLuna 注册一个 `computer_run({code})`。同一回合内，窗口和观察可跨调用复用。先用 `computer.windows()` 选窗，目标在后台时才调用 `activate()`。用 `var view = await win.observe(); show(view)` 返回画面，等模型看过后选择目标。下一次调用中连续执行动作和刷新，例如 `await view.click({x,y}); view = await win.observe(); show(view)`。这样模型下一步直接看到点击后的窗口，并能基于同一张图继续操作。

先截图观察当前界面。需要操作桌面图标且图标尚未显示时，按 `Win+D` 并在同一次调用中截图；看到图标后再双击。使用「运行」打开应用时，可从当前界面直接按 `Win+R`。界面仍在切换时，再截图确认。

启动器窗口内按预期应用双击后，如果还要操作新应用，在**执行双击的同一次调用**里按回执的 `handoffWindowId` 查找仍在前台的窗口，并观察该窗口。只要求打开应用时，已核验的前台回执就足够。未确认交接时先看窗口列表；后台候选需要显式激活，不能仅凭 `sent` 重复双击。

Windows 模型入口支持枚举、切窗、观察、点击、文字输入、按键、滚动和拖动。窗口模式下，键盘操作绑定观察时的焦点，滚动和拖动使用当前窗口截图上的像素。整桌面模式支持合成截图、按键、输入、粘贴、滚轮与路径拖动，可从系统界面打开应用并在画布绘制。管理员在 `%LOCALAPPDATA%/luna-cua/policy.json` 配置允许操作的应用。helper 需要同时支持 `desktopLease` 与 `observedActions`。见 [SDK 使用说明](packages/core/README.md)。

## 文档

从 [doc/INDEX.md](doc/INDEX.md) 开始。要看当前实现状态与验证记录，直接看
[doc/05-operations/implementation-status.md](doc/05-operations/implementation-status.md)。

## 关键设计

**动作必须带 `observationId`**。元素 id 形如 `obs-3-12`，携带产生它的观察
序号。旧观察的元素 id 会被服务端硬拒绝，而不是静默点到别的位置。

**回执三态**。`sent` / `possibly_sent` / `not_sent`。`possibly_sent` 意味着
动作可能已经生效，调用方不能重试，必须先重新观察。

**派发事件在调用 OS API 的那一刻产生**，作为协议通知发给宿主。桌宠据此渲染
光标动作，因此「显示位置 = 投递位置」是结构保证而不是文档约定。

**访问策略在每个动作前判定**。`defaultAppAccess` / `aumids.allow·deny` /
浏览器开关 / URL 规则在派发前生效，拒绝返回 `-32011`。ChatLuna 通过
`tool:computer_run` 统一授权；独立 SDK 宿主使用原生审批策略时，`-32012` 返回待批准的应用与风险等级。

**不做真后台输入**。Windows 上 `SendInput` 只进焦点窗口，这是平台限制。
写操作会短暂激活目标窗口，回执里用 `warning` 明确告知。

**全桌面坐标动作必须先截图**。窗口级动作能把点交给 `WindowFromPoint` 校验
归属，全桌面动作没有这个问题可问，所以把「坐标出自哪张图」做成必填参数：
`screenshotId` 必须来自最近 8 张桌面截图，且坐标必须落在它覆盖的区域内。

**覆盖层与光标抑制都是独立进程**。覆盖层（`lunacua-overlay.exe`）崩溃不影响
输入能力；系统光标抑制放在专职子进程里，父进程消失时子进程立刻复原——helper
崩溃不会让用户的光标永久消失。
