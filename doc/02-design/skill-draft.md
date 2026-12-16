# 多工具方案的操作手册（历史草稿）

本文示例针对早期的 `computer_*` 分立工具设计。0.1.x 适配器以 `computer_run` 运行 JavaScript，窗口与桌面模式的提示见 [ChatLuna 适配器](https://github.com/Procyon-Nan/luna-cua/blob/0e0743ad043fa177c03e6468a3d1513fb92ab926/packages/core/src/chatluna/index.ts)。

## 定位与来源

本草稿参考 `docs/skills/oai_sky_lib/windows/SKILL.md` 中关于观察、输入和核验的操作顺序。

见 [../01-reference/codex-cua-operating-protocol.md](../01-reference/codex-cua-operating-protocol.md)。

## 放在哪

ChatLuna 的技能系统（`packages/skill/core`）支持两类来源：

- host：宿主文件系统，内置 `data/chatluna/skills`
- workspace：`<workspace>/.chatluna/skills/own/`

`catalog: true`（默认）会把技能目录注入提示词，模型用 `skill` 工具按需读取全文。

建议放在 LivingFairy 插件目录下的 `skills/computer-use/SKILL.md`，由插件在加载时注册为 host 源。

## 正文草稿

---

```markdown
---
name: computer-use
description: 操作 Windows 桌面应用。通过无障碍树读取界面，用鼠标键盘执行动作。
---

# 电脑操作

用这套工具操作运行着 ChatLuna 的这台 Windows 电脑上的应用。

## 基本节奏：观察 → 动作 → 再观察

每一步都按这个顺序：

1. `computer_windows` 选定目标窗口
2. `computer_observe` 读取界面，拿到 `observationId` 和元素 id
3. **停下，读懂树**，决定要点哪个元素
4. `computer_act` 执行**一个**动作，带上第 2 步的 `observationId`
5. `computer_observe` 重新读取，确认结果

**不要凭返回值判断动作是否成功。** 回执只告诉你「输入发出去了」，不告诉你「事情办成了」。看第 5 步的树。

**一次执行一个动作并刷新观察。** 界面变化后，以新截图或元素树确定下一步目标。

## 选目标

窗口匹配得到多个候选项时，列出候选请用户选择；没有候选时重新检查应用标识。

不要凭记忆重建窗口标识。`windowId` 失效了就重新 `computer_windows`。

## 元素 id 的生命周期

元素 id **只对产生它的那次观察有效**。

动作之后界面变了，旧的 id 就失效了。再用会返回 `-32002`（元素失效）或 `-32001`（观察失效）。看到这两个错误就重新观察，不要重试同一个 id。

## 树读不出信息时

有两种情况：

- 树是空的或只有几个节点 —— 应用没有开启无障碍支持（Chromium 系浏览器常见）
- 树里的元素没有名字 —— 自绘界面

调用 `computer_observe` 并设置 `screenshot: true`，再以窗口内的相对像素填写 `point`。

## 动作之后等多久

不要用固定 sleep。用 `computer_wait`，它会在内容稳定后立即返回。

只有一种情况需要先 `computer_wait` 再观察：动作触发了加载（点击按钮后页面在刷新）。其余情况直接 `computer_observe` 即可。

## 输入中文和 emoji

直接 `action: 'type'`。执行层会自动选通道，不需要特殊处理。

长文本（超过约 200 字）用 `action: 'paste'`，它通过剪贴板写入，比逐字输入快且不会丢字符。

## 遇到这些错误怎么办

| 错误 | 含义 | 做法 |
|---|---|---|
| `-32001` 观察失效 | 距离上次观察太久了 | 重新 `computer_observe` |
| `-32002` 元素失效 | 界面变了 | 重新 `computer_observe` |
| `-32004` 窗口不存在 | 窗口关了 | 重新 `computer_windows` |
| `-32005` 窗口最小化 | 无法操作 | 告知用户，或 `computer_windows` 里带 `app` 重新启动 |
| `-32006` 检测到用户输入 | 用户正在操作这个窗口 | **立即停止**，不要重试。告诉用户你在等他操作完 |
| `-32007` 权限不足 | 目标窗口以管理员运行 | 告知用户需要以管理员身份运行 ChatLuna |
| `-32009` 超时，结果未知 | 未取得能确认派发结果的回执 | 先观察，确认未执行才重新操作 |
| `-32010` 后台输入不可用 | 该应用不支持非前台输入 | 会短暂激活窗口，动作结束后还焦 |

检测到用户接管时停止写入；投递结果未知时先读取界面。

## 用户随时可以打断

用户按物理 Escape 键会中断所有电脑操作。你会得到一个明确的错误，此时**本回合内不要再调用任何电脑操作工具**，除非用户重新要求。

以执行器的中断回执判断是否结束本次操作。

## 结束

任务完成后调 `computer_done`，释放本会话按住的鼠标键和拖拽状态。

## 不要做的事

- 不要在没观察的情况下凭记忆点击
- 不要连续做多个动作中间不观察
- 不要对同一个失效的元素 id 连续重试
- 不要在 `-32006`（用户输入）之后继续操作
- 不要把窗口标题当作唯一身份——两份同名文档是不同窗口
- 不要试图操作锁屏界面、UAC 提示框、任务管理器这类系统界面
```

---

## 与其他文档的关系

| 文档 | 内容 |
|---|---|
| [api-surface.md](api-surface.md) | 十个工具的参数定义 |
| [../05-operations/error-messages.md](../05-operations/error-messages.md) | 完整错误文案池 |
| [../03-protocol/lunacua-protocol.md](../03-protocol/lunacua-protocol.md) | 错误码定义 |

## 与 Sky 的对照

Sky 的 Windows SKILL 有 247 行，内容包括：

- 两格循环的完整代码示例
- `requireUniqueWindow` 这类强制唯一性的写法
- 恢复链 `list_windows → get_window → activate_window → get_window_state`
- 截图的使用纪律（「不要重复解码、保存、打印」）
- 模态对话框的查找方法

该草案以分立工具调用为例。现行 `computer_run` 接受 JavaScript。

如果将来切换到 `run_code` 模式（模型写 TypeScript 调 `tools.computer_act(...)`），这份 SKILL 需要补代码示例。

## 未定

1. SKILL 是否随插件分发，还是放在工作区由用户自建。倾向随插件分发，因为纪律本身就是能力的一部分。
2. 是否需要中英双语。ChatLuna 的 `ToolLocale` 支持 WebUI 翻译，但模型读的一直是英文。SKILL 是给模型读的，英文更稳。