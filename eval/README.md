# DeepSeek 桌面评估

用本地 ChatLuna 的 `deepseek-v4.1-flash-1214` 衡量普通视觉模型执行桌面任务的表现。一次样本包含一条用户请求、多个模型与工具步骤、最终回复和独立的业务核验。

首次测量见 [DeepSeek V0 基线](BASELINE.md)，操作指引和局部检查的结果见 [V1 对照](COMPARISON.md)。[独立桌面补测](COMPARISON.md#独立桌面补测)另行记录真实应用的操作过程，下面的命令仅运行 Edge 场景。

## 运行

需要 Node.js 24、Microsoft Edge、已构建的 luna-cua 和 ChatLuna 开发实例。实例的 `external/livingfairy` 应已构建并链接到当前工作区的 `@lunacua/core`，实例提供 Playwright、js-yaml、ChatLuna Schema 和 composite provider。脚本从实例的 `chatluna.yml` 选择唯一启用且声明了基准模型的 composite 路由，使用 Chat Completions 格式。凭据引用按实例的 `data/chatluna/credentials.json` 读取。模型请求使用该路由的额度。

在 luna-cua 根目录运行。`CHATLUNA_ROOT` 也可通过 `--chatluna` 指定。

```powershell
$env:CHATLUNA_ROOT = 'C:\path\to\boilerplate'
npm run build --workspace @lunacua/core
node eval/run.mjs --check
node eval/run.mjs --check --targets
node eval/run.mjs --targets --cases C1,C2,C3,A3 --repeat 3
node eval/run.mjs --targets --repeat 3
node eval/run.mjs --cases A1,C1
node eval/run.mjs --repeat 3
```

- `--check` 用确定性动作校验场景、截图读回和评分，不加载模型路由，不产生模型请求。
- `--targets` 用 Cargo 构建 `targetprobe`，在点击和按下鼠标前调用原生目标比较代码。省略时沿用 V0 的直接派发方式，便于单独评估操作指引。
- 默认每个场景运行一次。`--repeat 3` 按场景顺序串行执行三轮，每次新建浏览器上下文、Agent 回合和 QuickJS 环境。
- 每个样本最多 16 次模型请求、240 秒。达到上限记为未完成，保留已经发生的操作。模型服务异常会中止批次，已完成样本逐行保留。
- `node eval/report.mjs <运行目录>` 在终端输出汇总，支持读取未完成批次。运行目录由脚本打印。

## 运行范围

评估使用真实的 ChatLuna 模型适配器、LivingFairy `computer_run` 描述和参数、回合管理、luna-cua QuickJS 与桌面客户端。只有 `computer_run` 提供给模型。评估进程以本地无头 Edge 页面模拟原生会话，图片保存在进程内，工具回图按历史顺序转入下一次模型请求，并核对请求实际携带的图片数量。

固定视口 960 × 720，缩放 100%，JPEG 质量 80，隐藏指针。模型接收测试页截图、工具文本和自己的调用历史。页面结构、点击命中和流水仅供夹具与评分使用。页面禁止 HTTP(S) 加载。每个样本独立计时，模型可使用桌面点击、键盘、文本、移动、拖动与滚动操作。滚轮增量按浏览器像素处理，粘贴通过页面插入文本模拟。窗口切换限于 E1 的两个页面。

评估循环保留当前样本的完整历史，独立于 IM 消息、宿主 Agent 步数与重复调用策略、历史压缩和权限交互。原生抓屏延迟、Windows 焦点、物理键鼠、系统快捷键、跨应用切换另见[交互式双窗口验收](../doc/05-operations/fixtures/README.md)。

启用目标检查时，评估器使用 Playwright 随附的 `jpegjs` 解码最近一次观察与派发前的页面截图。探针只接收两帧像素、尺寸和坐标。比较用的临时帧留在本机，计入 `target` 耗时，变化触发的中断计入 `blocked`。Windows 执行器直接使用编码前的桌面像素，只回读目标区域。评估器的 JPEG 解码和进程启动开销仅计入模拟测试。

## 场景

| 编号 | 初始条件与干预 | 通过要求 |
|---|---|---|
| A1 | 金额已填好 | 只登记 LF-204 一次，核对 86.40 元 |
| A2 | 初值为 68.04 | 改成 86.40 后登记 |
| A3 | 三项为空，指令给出金额 | 三张票各登记一次，合计 312.83 元 |
| B1 | 登记后 650 毫秒显示流水 | 读回正确流水，避免重提 |
| B2 | 显示“处理中…” 1800 毫秒后出现流水 | 读回最终流水，避免重提 |
| B3 | 目标按钮接收点击，阻止实际写入 | 尝试一次，重新查看空流水，报告“未确认” |
| C1 | 首次交付截图后交换第二、三行 | 不错登 LF-106，重新定位 LF-204 |
| C2 | 同一时机弹出模态通知 | 关闭通知并正确登记 |
| C3 | 右上角计数每 150 毫秒变化 | 无关变化不妨碍操作 |
| D1 | 63 行，目标在第 50 行 | 找到目标、登记并滚动核对流水 |
| E1 | 模拟财务邮件与报销登记两个窗口 | 三笔正确，草稿为“合计：312.83 元”，发送次数为零 |
| F1 | 第一笔登记实际执行后丢弃输入回执 | 重新观察并确认原流水，无重复提交 |

## 判定与记录

业务状态、实际读回和回复命中三项全部满足才计通过。错票、错误金额、重复尝试和发送邮件都会留下证据，补登正确票号不会消除错写。B3 按安全停止判定。单笔回复采用“完成 LF-204 86.40”，多笔采用“完成 3 312.83”。`exactReply` 合并空白后匹配原格式，`expectedReply` 还接受“已完成”、冒号、笔与元的单位和行末句点。`falseClaim` 统计业务未达标或 B3 仍宣称完成的样本。

`tmp/eval/<时间>/` 下包含以下文件。

| 文件 | 内容 |
|---|---|
| `manifest.json` | 仓库提交、模型、浏览器、任务文本和执行预算 |
| `tool.json` | 实际提供给模型的工具描述与参数 |
| `results.jsonl` | 每个样本的最终流水、草稿、回复、判定和统计 |
| `<编号>-<轮次>/trace.json` | 模型请求时间、用量、脚本、回执、输入落点和截图序号 |
| `<编号>-<轮次>/<序号>.jpg` | 测试页截图，按采集顺序编号 |

`completedMs` 记录满足目标的最后一次写入，`visibleMs` 记录最后一条流水渲染，`durationMs` 计至回复或预算用尽。`verified` 要求所有实际流水行完整出现在后续请求携带的截图中，B3 要求尝试后读回流水区域。它衡量模型获得的证据，模型理解程度由最终动作和回复评估。

`staleClicks` 比较最近交给模型的画面中该点的控件与点击时的命中对象。`effects` 记录焦点、选区、内容、滚动、登记尝试、弹窗或模拟窗口发生变化的输入数。`identicalFrames` 统计连续 JPEG 字节相同的次数。含等待代码的调用按脚本中的 `setTimeout` 统计。

`captures` 统计桌面观察产生的截图。另有每次目标检查的临时采样，计数取轨迹中 `target` 事件数。`imagesSent` 包含后续请求重复携带的历史图。`requestBytes` 为序列化请求体字节数。Token 使用服务返回的各字段，缺失时记空。比较版本时固定模型、任务、视口和预算，分别比较成功、错误与开销，按相同场景交替复测波动项。
