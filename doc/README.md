# luna-cua 文档

luna-cua 是独立于 Codex App 与 ZCode 的跨平台桌面执行器。以 `@oai/sky`（Codex App 内置）与 `@zcode/zcode-cua`（智谱 ZCode 内置）为能力基准，用自有实现达成同等能力，最终供 ChatLuna v2 插件 LivingFairy 使用。终端用户只安装插件，不安装 Codex，也不安装 ZCode。

## 当前设计与实现范围

[本机 Computer Use 设计](02-design/computer-use.md)定义 LivingFairy 的目标：Windows 和 macOS 使用同一套窗口与观察接口，通过持久 JS 完成跨窗口任务。[改造清单](02-design/luna-cua-rework.md)对应现有模块；[验收矩阵](05-operations/computer-use-acceptance.md)区分 Windows 实机验收和 macOS 无设备条件下的设计核查。

仓库现有原生实现为 Windows；此前的十工具方案、Windows 阶段目标和逆向资料保留作实现背景。当前差距见[Windows 本机审查记录](05-operations/2026-11-22-cua-findings.md)。

## 文档分类

| 目录 | 内容 |
|---|---|
| [01-reference/](01-reference/) | 事实调查：对标产品的能力、协议、实现。只记录证据与推断，不含设计主张 |
| [02-design/](02-design/) | 设计决策：架构、API 表面、能力取舍、待定分叉点 |
| [03-protocol/](03-protocol/) | 通信协议规范：帧格式、消息信封、方法全集、错误语义 |
| [04-platform/](04-platform/) | 平台实现细节：Windows 原生能力、实测数据、坑 |
| [05-operations/](05-operations/) | 开发与运维：环境、构建、验证、风险 |

## 证据标记约定

贯穿全部文档：

- **【读到】** —— 实际打开了文件或二进制，直接看到代码、字符串或配置
- **【实测】** —— 在本机执行并读到结果（探针脚本与日志见 [05-operations/environment.md](05-operations/environment.md)）
- **【推断】** —— 由结构或间接证据推出，未运行验证
- **【未决】** —— 存在矛盾证据或无法证实

## 主语约定

本文档中「Sky」指 `@oai/sky` 包及其原生 helper，「Codex」指 OpenAI 的桌面应用产品层（鉴权、远程策略、app-server）。两者边界是 [01-reference/sky-architecture.md](01-reference/sky-architecture.md) 的核心内容，请勿混用。
