# Sky 架构：三层边界与两个 helper

## 结论先行

`@oai/sky` 的 npm 包**只有原生 helper 是闭源的**。其余全部可读：161 个 `.d.ts`、65 个压缩但可读的 `.js`、3 份官方 API 文档，以及 5 份 `SKILL.md` 操作手册。

原生 helper 内部混了两样东西：能力层（UIA / 截图 / 输入 / 覆盖层）与策略层（鉴权、远程配置下发）。策略层的**判定语义**可以照搬，只有「配置从 Codex app-server 来」这一点需要换成本地来源。见下文「策略层的处理」。

**`@oai/sky` 不能作为依赖直接使用，已实测证实。** 见下节。

## 实测：不能直接 import 作为插件依赖

在 Linux 上对 MSIX 安装包里的 `cua_node/bin/node_modules/%40oai/sky` 做了三层验证。

### 第一层：目录名被 URL 编码

安装包里整个 `node_modules` 的路径做了百分号编码：

```
%40oai/sky                    → 应为 @oai/sky
%24_StatsigGlobal.js          → 应为 $_StatsigGlobal.js
```

修正这两处之后 `import { sky } from '@oai/sky'` 成功返回。未修正时报 `ERR_MODULE_NOT_FOUND`。

### 第二层：`exports` 用反斜杠

```json
"exports": {
  ".": "./dist\\project\\cua\\sky_js\\src\\index.js",
  "./service": "./dist\\project\\cua\\sky_js\\src\\service.js",
  "./client": "./dist\\project\\cua\\sky_js\\src\\client.js"
}
```

Windows 分隔符写死在 `exports` 里。任何子路径导入（如 `@oai/sky/.../create_client.js`）会被 `exports` 白名单拒绝。

### 第三层：必须有 Codex app-server（决定性）

绕过 exports 直接导入 window2 client 并构造：

```
constructed, target = windows
call FAILED: Error | failed to launch codex app-server: program not found
```

**`@oai/sky` 是 Codex 的组件，不是独立执行器。** helper 启动后第一件事是拉起 `codex app-server` 获取 auth token 与远程策略配置，拉不到即失败。

即使把整个 `cua_node/` 拷进插件，用户机器上没有 Codex 时这条调用必然失败。

### 结论

| 可以拿 | 不可以拿 |
|---|---|
| 协议设计（帧格式、方法名、参数、错误文案） | 原生 helper `.exe` |
| API 表面（161 个 `.d.ts`） | 任何依赖 app-server 的运行时路径 |
| `SKILL.md` 的操作纪律 | `@oai/sky` 这个 npm 包本体 |

这与项目既定路线一致：逆向实现，不复用 Sky 的任何运行时。

### 打包参考

若 luna-cua 需要分发原生 addon 或 helper 可执行文件，**不要使用会做 URL 编码的打包链**——本例中 `@scope/pkg` 与含 `$` 的文件名都被写坏。

## 三层结构

```
┌─ Codex 桌面应用层（我们没有，也不要）─────────────────────────┐
│  app-server / auth token / 远程配置下发 / notify 钩子          │
└──────────────────────────────────────────────────────────────┘
        ↑ 只有 Rust helper 会拉起它
┌─ Sky JS 层（可读，不可独立运行）─────────────────────────────┐
│  types/**  .d.ts        161 个，完整 API 表面                 │
│  targets/windows/**  JS  可读的传输层与参数映射                │
│  docs/**  .md            3 份 API 文档 + 5 份 SKILL 手册       │
└──────────────────────────────────────────────────────────────┘
        ↑ NDJSON over stdio（Windows）/ u32-LE 帧（macOS）
┌─ 原生 helper（闭源）────────────────────────────────────────┐
│  Windows: codex-computer-use.exe        Rust   15 MB          │
│  Windows: codex-computer-use-swift.exe  Swift  57 MB          │
│  macOS:   Codex Computer Use.app        —      —              │
└──────────────────────────────────────────────────────────────┘
```

### 证据

| 项 | 值 | 来源 |
|---|---|---|
| npm 包版本 | `0.7.17` | `package.json:2-4` |
| 入口 | `dist/project/cua/sky_js/src/index.js`，ESM | `package.json:5,9-13` |
| `.d.ts` 数 | 161 | `find -name "*.d.ts" \| wc -l` |
| `.js` 数 | 65（全部单行压缩） | `find -name "*.js" \| wc -l` |
| Rust helper | PE32+ x86-64，1.5 MB（磁盘 1,548,592 B） | `file` + `ls -l` |
| Swift helper | PE32+ x86-64，56.6 MB，段名 `.sw5acfn`/`.sw5asty`/`.sw5bltn` | `file` + `objdump -h` |

两份 helper 的用途不同，不是新旧版本：

- Rust 那份（`bin/windows/codex-computer-use.exe`）服务 **window2** 客户端，`target: "windows"`
- Swift 那份（`bin/windows/swift/x64/codex-computer-use-swift.exe`）服务 **full desktop** 客户端，`target: "windows_desktop"`

设置 `SKY_CUA_NATIVE_PIPE=1` 时，生成桌面会话会直接抛 `Windows desktop sessions require the direct Swift helper transport`【读到 `computer_use_client.js:1`】。

## 第四种 client：`windows_desktop`

Sky 实际有**四种** client，不是三种【读到 `types/Desktop.d.ts:12-24`】：

| client | target | 入口 | 定位模型 |
|---|---|---|---|
| window | `"mac"` | `sky` | 仅 app 字符串 |
| window2 | `"windows"` | `sky` | `Window{app,id,title?}` |
| full-desktop | `"linux"` | `sky` | `Window{id,app,x,y,w,h,focused,modal,window_type?}` |
| windows_desktop | `"windows_desktop"` | `@oai/sky/client` | 全桌面坐标，无窗口概念 |

`SkyClient` 这个 union 类型只包含前三个（`types/SkyClient.d.ts:7`），第四个单独导出。这解释了为什么按类型写代码的人会漏掉它。

默认 target 由 `process.platform` 决定【读到 `load_options.js:1`】：

```js
case "darwin": return { target: "mac" }
case "linux":  return { target: "linux" }
case "win32":  return { target: "windows" }
```

即 Windows 上 `import { sky }` 拿到的**就是 window2**。

## 策略层的处理

Rust helper 的 strings 里有一整条 Codex 专有链路：

```
CODEX_CLI_PATH
failed to launch codex app-server
codex app-server did not return an auth token
config/read、configRequirements/read、getAuthStatus
Computer Use is disabled by policy
Computer Use is not allowed on this app by policy
x-codex-browser-use-security-mode
```

对应源码路径【读到，二进制字符串】：`src\policy\auth.rs`、`src\policy\managed.rs`、`src\policy\url_policy.rs`。

helper 启动后会拉起 Codex app-server，通过它拿 auth token 与远程配置（`featureRequirements`、`allowBrowserAndComputerUse`、`defaultAppAccess`、`aumids.allow/deny`、`allow_persistent_approval`），再据此判定哪些应用允许操作。

**要分开看「判定语义」与「配置来源」两件事。**

判定语义是可以照搬的，而且必须照搬——下面这些行为不是实现细节，是安全边界：

| Sky 的行为 | 照搬 | 位置 |
|---|---|---|
| 拒绝优先于允许 | 是 | `win/policy.rs` `Policy::decide` |
| 浏览器独立开关（`allowBrowserAndComputerUse`） | 是 | 同上 |
| 按 AUMID / 路径 / 进程名匹配 | 是 | `Target::identifiers` |
| 浏览器 URL 规则（拒绝优先、`*.host` 通配） | 是 | `win/url_policy.rs` |
| 应用分类与风险分级（终端 / 密码管理器 / 安全软件） | 是 | `win/classify.rs` |
| 启动前核对可执行文件身份 | 是 | `win/app_identity.rs` |
| 审批票据（`allowPersistentApproval` 决定能否跨调用） | 是 | `win/policy.rs` `Approvals` |

换掉的只有配置来源：

| Sky | luna-cua | 理由 |
|---|---|---|
| Codex app-server 下发 | 本地 `policy.json` 或 `policy.set` | 同一台机器上的本部署没有中心配置源 |
| auth token | 审批票据 | token 证明「请求来自已登录账号」。能启动 helper 的进程本来就在同一用户会话，这个证明没有对象 |
| `notify` 钩子触发回合结束 | `turn.start` / `turn.end` + 空闲超时 | 没有 Codex 这个触发源 |

## 我们保留的部分

从同一份二进制字符串读出的能力清单：

| 模块 | 证据字符串 |
|---|---|
| UI Automation | `IUIAutomation`、`create UIA cache request`、`refresh UIA element target snapshot`、`initialize COM for UI Automation` |
| 截图 | `IGraphicsCaptureItemInterop.CreateForMonitor`、`D3D11CreateFramePool.CreateFreeThreaded`、`SetIsCursorCaptureEnabled`、`SetIsBorderRequired` |
| 输入 | `SendInput`、`SetForegroundWindow`、`AttachThreadInput`、`keybd_event`、`SetCursorPos` |
| 覆盖层 | `CodexComputerUseCursorOverlay`、`create display overlay root`、`create text shimmer`、`open system cursor suppress event` |
| 应用目录 | `shell-apps.json`、`computer-use-app-catalog`、AUMID 解析 |
| 输入监控 | `user input was detected in this window`、`user input monitor unavailable` |
| 中断 | `computer-use-escape-stop`、`Local\CodexComputerUseTurnEnded-` |

覆盖层的实现细节见 [sky-overlay.md](sky-overlay.md)。

## 相关文档

- 各 client 的完整方法清单：[sky-api-surface.md](sky-api-surface.md)
- 传输协议：[../03-protocol/sky-transport.md](../03-protocol/sky-transport.md)
- 业务协议 spec：[sky-business-protocol.md](sky-business-protocol.md)