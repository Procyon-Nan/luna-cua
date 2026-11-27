# luna-cua

luna-cua 是面向本机桌面操作的 TypeScript SDK 和 Rust 执行器。ChatLuna v2 通过 `@lunacua/core/chatluna` 注册 `computer_run`；其他 Node.js 宿主可直接使用 SDK。当前原生后端和平台包支持 Windows x64。

## 项目规范
- 通用协作规则保留在本文件，使用说明放在 `README.md`，设计决策放在 `doc/02-design/`。
- 除受控配置之外不在源码中写密钥；本地环境信息、上传数据、依赖目录、构建输出和临时文件不进入交付源码包。
- 临时文件、脚本、截图与验证产物统一放入 `tmp/`。交付前执行构建、类型检查和针对主要业务闭环的集成验证，按实际结果更新交付文档。

## 代码与设计

- 拒绝防御性编程和防御性设计。围绕已确认的需求、类型和接口契约实现，不为假设中的异常叠加判空、兜底、重试、兼容分支或抽象层。
- 在实际输入边界处理明确的校验和失败场景；内部代码遵循已建立的契约，不重复检查同一条件。契约被破坏时暴露具体错误，修复问题来源，不用默认值、空结果或静默捕获掩盖问题。
- 禁止大块、多重嵌套的三元表达式，尤其是 JSX 中连续嵌套的条件渲染。多分支使用清晰的 `if`、提前返回、具名函数或职责明确的组件；简单二选一可以使用单层三元表达式。
- 优先保证代码可读性。变量、分支和组件应直接表达业务含义，不为压缩行数将多个判断和操作挤在一起。

## 说明与表达

以下约定适用于用户沟通、项目文档、代码注释与界面文字。

- 直接陈述实现、行为、结果和依据。禁止使用“这不是……”“这不代表……”等防御性、甩锅式说明，不添加与当前问题无关的免责声明。
- 需要说明能力范围时，用具体事实表达，例如“任务在当前页面内计时，关闭页面后暂停”，避免用免责式否定句代替行为说明。
- 不使用“可能”“大概”“也许”“未必”等模糊措辞替代核实。技术结论应以源码、文档、运行记录或实际验证为依据。
- 尚未核实的内容必须核实清楚，如果无法查证应当及时汇报；需要用户决定的需求直接提出问题。不得把推测写成确定结论。

## 变更记录

- CHANGELOG.md 的提交哈希仅在版本更新提交时统一回填。日常提交保留 `pending`，不要每次提交后回填，也不要为回填单独创建提交。

## 代码结构

```text
luna-cua/
├── .github/workflows/release.yml # main 版本更新后的构建、npm 发布和安装验收
├── crates/                      # Cargo 工作区
│   ├── lunacua-native/          # Windows 窗口、UI 自动化、输入、截图、策略和覆盖层实现
│   │   ├── src/win/             # Win32 后端；overlay/ 包含渲染、客户端和消息协议
│   │   └── examples/            # 各项 Windows 原生能力的独立探针
│   ├── lunacua-helper/          # 通过标准输入输出处理 SDK 请求的进程
│   │   ├── src/                 # 帧编解码、协议分派、窗口请求和中断处理
│   │   └── tests/               # 桌面租约集成测试
│   └── lunacua-overlay/         # 独立覆盖层进程入口
├── packages/                    # npm 工作区
│   ├── core/
│   │   ├── src/                 # TypeScript 协议、传输、会话、窗口 SDK 和工具定义
│   │   │   └── chatluna/        # computer_run 注册、回合管理、QuickJS 环境及桌面客户端
│   │   ├── scripts/             # 发布前清理编译输出并复制许可证
│   │   └── test/                # SDK 和 ChatLuna 适配器测试、协议夹具
│   └── win32-x64/               # Windows 平台包；scripts/prepack.mjs 构建并收集可执行文件
├── scripts/                     # 版本更新、CI 构建与发布、安装和交互式桌面验收
├── tools/re/                    # PE 文件与反汇编研究工具
├── doc/
│   ├── 01-reference/            # 参考实现的研究记录
│   ├── 02-design/               # 架构、接口和设计决策
│   ├── 03-protocol/             # 协议和传输格式
│   ├── 04-platform/             # Windows 平台实现说明
│   └── 05-operations/           # 验收步骤、运行记录和离线测试页面
├── Cargo.toml / Cargo.lock      # Rust 工作区和依赖锁
├── package.json / package-lock.json
├── README.md                    # 安装、接入、构建和打包
├── AGENTS.md                    # 协作规范及目录职责
├── LICENSE                      # 项目 MIT 许可证，打包时复制到两个 npm 包
└── CHANGELOG.md                 # 版本变更记录
```

目录树列出受版本控制的主要入口和模块。入口、目录或职责调整时同步更新本节。

## 文档索引

| 文档 | 内容 |
| --- | --- |
| [README.md](README.md) | 项目介绍、使用说明与开发说明 |
| [CHANGELOG.md](CHANGELOG.md) | 各版本的变更记录 |
| [packages/core/README.md](packages/core/README.md) | SDK 接口、操作示例与 ChatLuna 配置 |
| [doc/INDEX.md](doc/INDEX.md) | 设计、协议和验收资料 |
