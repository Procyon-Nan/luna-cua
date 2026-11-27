# Windows 构建环境

Windows x64 平台包使用 Rust 的 `x86_64-pc-windows-msvc` 目标构建 helper 和覆盖层。TypeScript SDK 使用 Node.js 与 npm；宿主通过标准输入输出与 helper 通信。具体命令见[构建与使用说明](../../README.md)，平台包的构建参数见 [prepack.mjs](../../packages/win32-x64/scripts/prepack.mjs)。

## 已验证的工具组合

下表记录 Windows 构建探针使用的版本，供复现时对照。

| 工具 | 测试版本 |
| --- | --- |
| Rust / Cargo | 1.87.0；`x86_64-pc-windows-msvc` |
| Visual Studio / MSVC 工具集 | Community 2022 17.14.37216.2 / 14.44.35207 |
| Windows SDK | 10.0.26100.0 |
| Node.js / npm | 24.15.0 / 11.12.1 |
| PowerShell | Windows PowerShell 5.1 |

Rust 测试程序成功链接并运行。C++ 探针使用 `cl /EHsc` 和 `UIAutomationCore.lib`，创建 UI Automation 客户端后返回 `uia_hr=0x00000000`，该次枚举读到 10 个顶层子节点。

## 平台范围

构建记录覆盖 Windows x64。其他架构需要相应的工具链、平台包及安装验收。macOS 需要原生后端、macOS SDK 和桌面权限验收；验收用例见[双平台矩阵](computer-use-acceptance.md)。
