# 文档索引

## 01-reference — 事实调查

只记录证据与推断，不含设计主张。

| 文档 | 内容 |
|---|---|
| [sky-architecture.md](01-reference/sky-architecture.md) | 宿主、客户端与原生 helper 的职责 |
| [sky-anatomy.md](01-reference/sky-anatomy.md) | 包结构、四种 client、helper 模块清单、能力与工作量 |
| [sky-helper-internals.md](01-reference/sky-helper-internals.md) | 二进制逆向：导入表、反汇编还原的树压缩规则、输入路径、元素校验、界面改动检测、光标管理器 |
| [sky-api-surface.md](01-reference/sky-api-surface.md) | 四种 client 的完整方法清单、三种定位模型、跨调用状态依赖、文档与实现的冲突 |
| [sky-operating-protocol.md](01-reference/sky-operating-protocol.md) | SKILL.md 里的操作顺序：观察、目标选择、恢复、重试策略 |
| [sky-overlay.md](01-reference/sky-overlay.md) | 光标、边框与状态条的绘制方式 |
| [zcode-design.md](01-reference/zcode-design.md) | 回执三态、多会话光标、Windows 输入三级阶梯、已记录的输入限制 |
| [cua-driver.md](01-reference/cua-driver.md) | 开源执行器的接口契约与平台约束 |

## 02-design — 设计决策

现行 0.2.x 的公开接口和宿主职责见 [SDK 指南](../packages/core/README.md)。[会话与操作契约](02-design/computer-use.md)及[改造清单](02-design/luna-cua-rework.md)记录 0.1.x 在 LivingFairy 中的设计与验收。

| 文档 | 内容 |
|---|---|
| [architecture.md](02-design/architecture.md) | 四层架构、进程模型、帧格式选择、元素寻址、观察与动作的契约 |
| [api-surface.md](02-design/api-surface.md) | 早期十工具接口方案、参数 schema、权限映射、接缝约束 |
| [skill-draft.md](02-design/skill-draft.md) | 给模型读的操作手册草稿：观察→动作→再观察、错误处置、禁忌 |
| [parity-matrix.md](02-design/parity-matrix.md) | 参考产品的能力对照与方案取舍 |
| [critique.md](02-design/critique.md) | 早期架构的审查记录与修改条件 |
| [open-decisions.md](02-design/open-decisions.md) | 早期设计问题、备选方案与影响 |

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
| [environment.md](05-operations/environment.md) | Windows x64 构建工具和验证版本 |
| [milestones.md](05-operations/milestones.md) | 早期 Windows 实施计划与阶段验收条件 |
| [risks.md](05-operations/risks.md) | 平台限制、触发条件与验证方式 |
| [implementation-status.md](05-operations/implementation-status.md) | 实现状态：构建产物、端到端验证记录、模块清单、与 Sky 的差异 |
| [Windows 本机测试与项目审查记录](05-operations/2026-11-22-cua-findings.md) | 画图回合、已复现故障、源码发现及各项验收条件 |
| [ChatLuna 工具结果转存交接](05-operations/2026-11-24-chatluna-tool-spill-handoff.md) | 图片超限后只剩文本的复现与宿主验收条件 |
| [Windows helper 与 Sky 对照验收](05-operations/2026-11-25-helper-sky-verification.md) | 原始坐标、截图光标和 Alt 组合键的本机验证 |
| [error-messages.md](05-operations/error-messages.md) | 从二进制提取的参考产品的诊断与恢复指令原文 |
