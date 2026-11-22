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
cd packages/core && npm install && npm run build
```

`npm run build` 产出 `packages/core/lib/`，这是其他包依赖本包的入口。Rust
产物：`target/release/lunacua-helper.exe`、`target/release/lunacua-overlay.exe`
（覆盖层与 helper 同目录，helper 按相对路径拉起它）。

## 验证

```bash
cargo test --workspace                          # 92 个单元测试
cd packages/core
LUNA_HELPER_BIN=../../target/release/lunacua-helper.exe npm run probe        # 协议层
LUNA_HELPER_BIN=../../target/release/lunacua-helper.exe npm run probe:tools  # 工具层
```

## 在 ChatLuna 里使用

适配层在 `@lunacua/core/chatluna` 子路径，宿主把它当子插件注册：

```ts
import * as computerUse from '@lunacua/core/chatluna'

ctx.plugin(computerUse, { binaryPath: '/path/to/lunacua-helper.exe' })
```

`@chatluna/tool` 与 `@chatluna/schema` 是 optional peer 依赖。只用协议层的
宿主 `import '@lunacua/core'` 即可，不会加载适配层。

## 十个工具

| 工具 | 作用 |
|---|---|
| `computer_windows` | 列出窗口与应用，或启动应用（启动前校验版本资源与签名） |
| `computer_policy` | 读改访问策略，或给应用记一次审批 |
| `computer_observe` | 读无障碍树（可选截图、文档文本、选区元素；浏览器窗口附带当前 URL） |
| `computer_act` | 执行一个动作：click / type / key / scroll / setValue / drag / paste |
| `computer_wait` | 等窗口内容稳定 |
| `computer_desktop` | 全桌面会话：截图，或按 `screenshotId` 点击 / 移动 / 滚动 / 拖拽 |
| `computer_pointer` | 隐藏或复原系统光标 |
| `computer_overlay` | 控制自绘光标与状态条覆盖层 |
| `computer_audio` | 录制系统音频（WASAPI loopback） |
| `computer_done` | 释放物理状态（鼠标键、覆盖层、系统光标） |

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
浏览器开关 / URL 规则，拒绝返回 `-32011`，需要审批返回 `-32012` 并给出应用与
风险等级。判定在派发之前，被拒绝的动作没有发生。

**不做真后台输入**。Windows 上 `SendInput` 只进焦点窗口，这是平台限制。
写操作会短暂激活目标窗口，回执里用 `warning` 明确告知。

**全桌面坐标动作必须先截图**。窗口级动作能把点交给 `WindowFromPoint` 校验
归属，全桌面动作没有这个问题可问，所以把「坐标出自哪张图」做成必填参数：
`screenshotId` 必须来自最近 8 张桌面截图，且坐标必须落在它覆盖的区域内。

**覆盖层与光标抑制都是独立进程**。覆盖层（`lunacua-overlay.exe`）崩溃不影响
输入能力；系统光标抑制放在专职子进程里，父进程消失时子进程立刻复原——helper
崩溃不会让用户的光标永久消失。
