# 环境与工具链

## 更正：Rust 与 MSVC 都已安装

上一轮我查错了路径，得出「没有 Rust、没有 MSVC」的结论。**这是错的。**

它们装在非标准位置 `C:\Users\31899\work\VisualStudio`，不在 `Program Files`。

## 实际状态（已核实）

| 工具 | 版本 | 路径 |
|---|---|---|
| Rust | **cargo 1.87.0 / rustc 1.87.0** | `C:\Users\31899\.cargo\bin\` |
| rustc 已装 target | `x86_64-pc-windows-msvc` | 无 `aarch64-pc-windows-msvc`，无 apple target |
| MSVC | **VS Community 2022 17.14.37216.2** | `C:\Users\31899\work\VisualStudio` |
| MSVC toolset | 14.44.35207 | `VC\Tools\MSVC\14.44.35207` |
| `cl.exe` | 齐全 | `bin\Hostx64\x64\cl.exe` |
| Windows SDK | 10.0.26100.0 | `C:\Program Files (x86)\Windows Kits\10` |
| .NET SDK | 9.0.313 | `C:\Program Files\dotnet\sdk` |
| .NET Runtime | 6 / 8 / 9 / 10 + WindowsDesktop | — |
| PowerShell | 5.1.26100.7019 | 无 PowerShell 7 |
| Node（Windows） | v24.15.0，N-API 10 | **`C:\Users\31899\work\node\node.exe`**（非 `Program Files`） |
| npm（Windows） | 11.12.1 | — |
| node-gyp | 13.0.1（全局） | `AppData\Roaming\npm` |
| Git | 2.52.0.windows.1 | — |

WSL 侧：Node v24.15.0 / npm 11.12.1（nvm），python3（miniconda），git。

**wsl 侧没有**：cargo、rustc、swift、clang、cmake、make、ninja。

## 已实测编译通过

- Rust 编译并运行 `hello.exe` → **MSVC 链接链路可用**
- `cl /EHsc` + `UIAutomationCore.lib` 编译 UIA 客户端 → 运行输出 `uia_hr=0x00000000`、`top_level_children=10` → **C++ 原生层可行**

Windows SDK 关键文件均已确认存在：`UIAutomationCore.h`、`UIAutomationCore.lib`、`Windows.Graphics.Capture.h`、`cppwinrt/winrt/`（345 个头）、`dwmapi.lib`、`shcore.lib`。

## 关键约束

**这台机器只能产出 Windows x64 原生产物。**

- 无 apple target、无 macOS SDK → macOS 二进制必须在 Mac 或 macOS CI runner 上构建
- 无 `aarch64-pc-windows-msvc` target → Windows ARM64 需要先补装

## 网络

| 从哪 | 到哪 | 状态 |
|---|---|---|
| Windows | crates.io | 200 |
| Windows | registry.npmjs.org | 200 |
| WSL | crates.io | 403（走代理） |
| WSL | registry.npmjs.org | 200 |

**从 WSL 编译 Rust 会遇到 crates.io 403**，需在 Windows 侧编译或在 WSL 配置代理。

## 技术栈判断

**前置说明**：工具链不是决定因素。需要什么就装什么。

但既然已有工具链齐备，下面的对比只讨论技术适配度，不讨论「有没有装」。

| 方案 | 适配度 | 说明 |
|---|---|---|
| **Rust + napi-rs** | 高 | 一套代码 + `#[cfg(target_os)]` 两个后端；COM/WinRT 有 `windows` crate，ObjC 有 `objc2`。Sky 的 Windows helper 是 Rust（crate 清单 `windows-0.61.3` 等），cua-driver 核心也是 Rust |
| C++ + node-addon-api | 中 | Windows 用 `windows.h` + WRL，macOS 要另写 ObjC++ → **两套代码** |
| Swift + C# 各一套 | 低 | 完全两套，维护成本最高 |
| 纯 Node + FFI（koffi） | 中 | UIA/WGC 要走 COM/WinRT vtable + `IAsyncOperation`，FFI 表达成本高。**仅适合 MVP 原型** |

### 为什么 Rust 而不是纯 Node

1. WGC 需要 D3D11 device + MTA 线程 + free-threaded frame pool，FFI 表达成本远高于原生
2. `IUIAutomationCacheRequest` 是性能关键，需要精细控制 COM 生命周期
3. macOS 侧无 Node 绑定可用（`CGEventPostToPid`、`SCStream`、AX 全套只有 Swift/ObjC 与 Rust crate 两条路）
4. 生态已被证明可行：`uiautomation 0.25.1`、`windows 0.61`、`windows-capture 2.0.1`、`accessibility 0.2.0`、`core-graphics 0.25.0`、`objc2 0.6.5`、`screencapturekit 11.1.2` 均在 crates.io 可用

### 已核实的 crate 版本

```
napi 3.16.2 / napi-derive 3.7.1 / napi-build 2.6.0
@napi-rs/cli 3.10.12   (npm)
uiautomation 0.25.1
windows 0.61 / windows-core 0.61.2 / windows-strings 0.4.2
windows-capture 2.0.1
xcap 0.9.10
accessibility 0.2.0
core-graphics 0.25.0
objc2 0.6.5
screencapturekit 11.1.2
koffi 3.3.8
```

## 为什么还要保留 stdio 子进程模式

Sky 与 cua-driver 都这么做：

- **macOS**：TCC 必须由签名二进制自己持有
- **Windows**：崩溃隔离与「用户按 Esc 中断」

设计上让 core 同时支持 `#[napi]` 导出与 `--stdio-daemon` 入口，共用同一份 dispatcher。

## 探针产物位置

`C:\Users\31899\AppData\Local\Temp\probe_luna\`

- 32 个 `probe*.ps1`
- `cs/` 下的 C# 编译实验（`build*.bat`、`run_cap2.bat`、`cap_stdout.txt`）
- `printwindow.png`

这些是调研产物，不是项目文件。可以删除。

## 待补的工具链

| 需要什么 | 什么时候 | 怎么装 |
|---|---|---|
| `aarch64-pc-windows-msvc` | Windows ARM64 版 | `rustup target add aarch64-pc-windows-msvc` |
| macOS CI runner | macOS 后端 | GitHub Actions `macos-14`，或真机 |
| `@napi-rs/cli` 可用性 | 若选 napi-rs | 本机 `npx @napi-rs/cli` 实测失败（`could not determine executable to run`），原因未查明，需先解决 |
| WSL 侧 crates.io 可达 | 若在 WSL 编译 | 配置代理，或改在 Windows 侧编译 |