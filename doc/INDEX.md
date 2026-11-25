# 文档索引

## 01-reference — 事实调查

只记录证据与推断，不含设计主张。

| 文档 | 内容 |
|---|---|
| [sky-architecture.md](01-reference/sky-architecture.md) | Sky 的三层边界、两份原生 helper、我们砍掉与保留的部分 |
| [sky-anatomy.md](01-reference/sky-anatomy.md) | 全景拆解：物理组成、四种 client、helper 模块清单、能力与工作量 |
| [sky-helper-internals.md](01-reference/sky-helper-internals.md) | 二进制逆向：导入表、反汇编还原的树压缩规则、输入路径、元素校验、界面改动检测、光标管理器 |
| [sky-api-surface.md](01-reference/sky-api-surface.md) | 四种 client 的完整方法清单、三种定位模型、跨调用状态依赖、文档与实现的冲突 |
| [sky-operating-protocol.md](01-reference/sky-operating-protocol.md) | SKILL.md 里的操作纪律：两格循环、选目标铁律、恢复链、重试策略 |
| [sky-overlay.md](01-reference/sky-overlay.md) | 光标覆盖层的逆向结果：桌宠可视化的现成范本 |
| [zcode-design.md](01-reference/zcode-design.md) | 回执三态、多会话光标、Windows 输入三级阶梯、可复用的踩坑清单 |
| [cua-driver.md](01-reference/cua-driver.md) | 开源竞品的契约设计，哪些借鉴、哪些不学 |

## 02-design — 设计决策

LivingFairy 的当前目标见[本机 Computer Use：会话与操作契约](02-design/computer-use.md)，实施顺序见[luna-cua 改造清单](02-design/luna-cua-rework.md)。下表是既有实现及历史方案的设计资料。

| 文档 | 内容 |
|---|---|
| [architecture.md](02-design/architecture.md) | 四层架构、进程模型、帧格式选择、元素寻址、观察与动作的契约 |
| [api-surface.md](02-design/api-surface.md) | 对模型暴露的 10 个 ChatLuna 工具、参数 schema、权限映射、接缝约束 |
| [skill-draft.md](02-design/skill-draft.md) | 给模型读的操作手册草稿：观察→动作→再观察、错误处置、禁忌 |
| [parity-matrix.md](02-design/parity-matrix.md) | 逐条对标：Sky / cua-driver / ZCode 各能力在我们的取舍 |
| [critique.md](02-design/critique.md) | 三个独立视角的对抗性审查，三份都是 Go with changes，含 3 条必须先改 |
| [open-decisions.md](02-design/open-decisions.md) | 8 个待定分叉点，每条的选项、后果、倾向 |

## 03-protocol — 通信协议

| 文档 | 内容 |
|---|---|
| [sky-transport.md](03-protocol/sky-transport.md) | Sky 的两套传输、帧格式、消息信封、方法全集、回合语义、审批、中断、超时 |
| [lunacua-protocol.md](03-protocol/lunacua-protocol.md) | luna-cua 自己的协议：统一的 u32 LE 帧、JSON-RPC 2.0、错误码、进程契约 |

## 04-platform — 平台实现

| 文档 | 内容 |
|---|---|
| [windows-native.md](04-platform/windows-native.md) | 输入通道能力矩阵、UIA 性能实测、截图、中文输入、DPI、剪贴板、权限 |

## 05-operations — 开发与运维

当前设计的验证入口：[双平台验收矩阵](05-operations/computer-use-acceptance.md) · [离线双窗口验收夹具](05-operations/fixtures/README.md)。

| 文档 | 内容 |
|---|---|
| [environment.md](05-operations/environment.md) | 工具链实际状态（含一处更正）、已实测编译通过的组合、技术栈判断 |
| [milestones.md](05-operations/milestones.md) | 验收标准建议、阶段划分、每阶段的必须做对的事 |
| [risks.md](05-operations/risks.md) | 20 条风险，按「别人做了很久才做对」排序 |
| [implementation-status.md](05-operations/implementation-status.md) | 实现状态：构建产物、端到端验证记录、模块清单、与 Sky 的差异 |
| [Windows 本机测试与项目审查记录](05-operations/2026-11-22-cua-findings.md) | 画图回合、已复现故障、源码发现及各项验收条件 |
| [ChatLuna 工具结果转存交接](05-operations/2026-11-24-chatluna-tool-spill-handoff.md) | 图片超限后只剩文本的复现与宿主验收条件 |
| [Windows helper 与 Sky 对照验收](05-operations/2026-11-25-helper-sky-verification.md) | 原始坐标、截图光标和 Alt 组合键的本机验证 |
| [error-messages.md](05-operations/error-messages.md) | 从二进制提取的完整错误文案池——这些是给模型读的指令，不要改成人类向措辞 |

## 关键结论速查

| 问题 | 答案 | 详见 |
|---|---|---|
| 闭源的到底是什么 | 只有原生 helper（Rust 15MB + Swift 57MB），JS 层全可读 | [sky-architecture](01-reference/sky-architecture.md) |
| 能不能直接用 Sky 的 helper | 不能，它拉起 Codex app-server 拿 auth token 与远程策略 | [sky-architecture](01-reference/sky-architecture.md) |
| 能不能不抢焦点输入 | **不能**，Windows 与 macOS 都不行 | [windows-native](04-platform/windows-native.md) |
| Sky 的输入走什么通道 | **只有 SendInput**，导入表里没有 PostMessage | [sky-helper-internals](01-reference/sky-helper-internals.md) |
| Sky 的 element_index 能复用吗 | 能。它有三重运行时校验（runtime ID / 进程 / 父节点），会硬失败。真正的缺口是无 observation 绑定 | [sky-helper-internals](01-reference/sky-helper-internals.md) |
| 用户输入检测怎么实现 | **不是钩子也不是事件**。是「当前元素集合 vs 上次观察记录的集合」比对，有反汇编实证 | [sky-helper-internals](01-reference/sky-helper-internals.md) |
| 树压缩规则是什么 | `max_depth=199` / `child_limit=499` / 环检测，外加边界框去重。全部反汇编确证 | [sky-helper-internals](01-reference/sky-helper-internals.md) |
| 桌宠可视化怎么做 | Sky 已有完整实现：自绘光标 + 状态条 + 呼吸边框 | [sky-overlay](01-reference/sky-overlay.md) |
| 怎么检测用户中途改了界面 | `user input was detected in this window`，但只抓结构变化，抓不到同一元素内容变化 | [risks](05-operations/risks.md) |
| 本机有什么工具链 | Rust 1.87 + MSVC 14.44 + Win SDK 26100，均已实测编译通过 | [environment](05-operations/environment.md) |
| 最大风险是什么 | 无真后台输入；通道分裂；元素寻址失效 | [risks](05-operations/risks.md) |
| 现在能跑吗 | 能。`cargo build --release` 产出 1000 KB helper，十个工具端到端验证通过 | [implementation-status](05-operations/implementation-status.md) |
| 怎么验证 | `cargo test --workspace`、`npm run probe`、`npm run probe:tools` 三个探针 | [implementation-status](05-operations/implementation-status.md) |
