# SKILL 草稿

给模型读的操作手册。工具定义说「怎么调」，这里说「为什么这样调」。

## 定位与来源

Sky 的包里有一整套 `SKILL.md`（`docs/skills/oai_sky_lib/windows/SKILL.md` 247 行），是给模型读的操作纪律，不是 API 参考。本文件的结构与它就高度一致，因为那套纪律是从真实使用中迭代出来的。

见 [../01-reference/sky-operating-protocol.md](../01-reference/sky-operating-protocol.md)。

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

**一次只做一个动作。** 连续做多个动作而不观察，第二个动作很可能作用在已经变化的界面上。

## 选目标

候选窗口不是恰好一个时，把候选列出来问用户，不要猜。

不要凭记忆重建窗口标识。`windowId` 失效了就重新 `computer_windows`。

## 元素 id 的生命周期

元素 id **只对产生它的那次观察有效**。

动作之后界面变了，旧的 id 就失效了。再用会返回 `-32002`（元素失效）或 `-32001`（观察失效）。看到这两个错误就重新观察，不要重试同一个 id。

## 树读不出信息时

有两种情况：

- 树是空的或只有几个节点 —— 应用没有开启无障碍支持（Chromium 系浏览器常见）
- 树里的元素没有名字 —— 自绘界面

这时用 `computer_observe` 的 `screenshot: true` 拿截图，按图上的位置用 `point` 指定坐标。坐标是**窗口内相对坐标**，不是屏幕坐标。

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
| `-32009` 超时，结果未知 | 动作可能已经生效 | **不要重试**，先观察。重试会执行两次 |
| `-32010` 后台输入不可用 | 该应用不支持非前台输入 | 会短暂激活窗口，动作结束后还焦 |

**`-32006` 和 `-32009` 最重要。** 前者意味着用户的鼠标正在那个窗口上，继续操作会和他抢；后者意味着你可能会做两次同样的事。

## 用户随时可以打断

用户按物理 Escape 键会中断所有电脑操作。你会得到一个明确的错误，此时**本回合内不要再调用任何电脑操作工具**，除非用户重新要求。

如果看到光标或提示条消失，大概率也是被中断了。

## 结束

任务完成后调 `computer_done`，释放可能仍按着的鼠标键和进行中的拖拽。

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

我们的 SKILL 少了代码示例这一大块，因为 ChatLuna 的工具调用不需要模型写代码。这是 `native` 模式与 `run_code` 模式的差别。

如果将来切换到 `run_code` 模式（模型写 TypeScript 调 `tools.computer_act(...)`），这份 SKILL 需要补代码示例。

## 未定

1. SKILL 是否随插件分发，还是放在工作区由用户自建。倾向随插件分发，因为纪律本身就是能力的一部分。
2. 是否需要中英双语。ChatLuna 的 `ToolLocale` 支持 WebUI 翻译，但模型读的一直是英文。SKILL 是给模型读的，英文更稳。