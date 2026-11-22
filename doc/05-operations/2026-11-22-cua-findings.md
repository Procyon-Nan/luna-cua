# 2026-11-22：Windows 本机测试与项目审查记录

范围：当前 Windows helper、TypeScript 客户端、ChatLuna 适配与发布清单。下列条目记录发现及验收条件，状态均为待处理。

## 画图回合

【实测】本地测试会话 `route:r-03b4d757b5b6:r6107de30` 第 5 回合：第 7 步读到“心形”按钮，第 8 步按元素点击被拒绝；随后切换到整屏坐标操作。最后一张图能看到心形轮廓，内部仍是白色，最终回复称已经填色。相同参数的截图请求触发了 ChatLuna 的重复调用保护，模型随后生成了回复；本回合没有出现此前的上游 400。以下条目中，只有第 1 项被直接定位为第 8 步的失败原因。

| 编号 | 证据与位置 | 影响与验收条件 |
|---|---|---|
| 1 | 【实测】[ChatLuna 参数适配](../../packages/core/src/chatluna/tools.ts) 将缺省的可选坐标解析成空对象；[动作处理](../../packages/core/src/tools.ts) 在选择动作分支前读取它。 | 合法的元素点击、按键、粘贴和窗口拖动均可报坐标错误。用同一输入走实际的参数解析、工具执行两步，确认到达正确的 service 方法；[现有探针](../../packages/core/src/probe-tools.ts) 直接调用 handler。 |
| 2 | 【读到】[桌面截图](../../crates/lunacua-helper/src/protocol.rs) 登记原屏范围，返回缩放后的图像尺寸；[桌面动作](../../crates/lunacua-native/src/win/desktop.rs) 按物理屏幕坐标投递。 | 目标位于半宽截图时，按图读取的位置不能直接传给动作。验收缩放、非零原点及左侧副屏，让已知图上位置命中同一真实目标。 |
| 3 | 【读到】[filter_tree](../../crates/lunacua-helper/src/protocol.rs) 回溯时保留前面所有深度较小的行，直到根。 | 查询夹带旁支；本轮查询“颜色 1”返回 28 行，仅 1 行命中。用同深度的相邻分支验证只保留命中子树及其真实祖先。 |

## 项目审查

| 编号 | 证据与位置 | 影响与验收条件 |
|---|---|---|
| 4 | 【读到】[UIA 构树与实时定位](../../crates/lunacua-native/src/win/tree.rs) 会过滤子节点；[元素路径登记](../../crates/lunacua-native/src/win/registry.rs) 使用过滤后的兄弟序号。 | 实时查找原始树时序号会漂移。让目标前存在一个被过滤的兄弟，确认执行时仍定位到原目标，身份变化则拒绝。 |
| 5 | 【读到】[helper 输入入口](../../crates/lunacua-helper/src/protocol.rs) 的窗口与整屏输入对目标应用、URL 的检查不同。 | 明确整屏操作授权的适用范围，并验证切换输入方式后，目标应用的策略仍然生效。 |
| 6 | 【读到】[插件入口](../../packages/core/src/chatluna/index.ts) 共享同一 service；[适配层](../../packages/core/src/chatluna/tools.ts) 没有关联真实回合；[service](../../packages/core/src/service.ts) 串行化单次调用。 | 两个回合能交错使用同一桌面。验收两项并发任务的所有权，以及完成、取消、模型报错后输入状态的释放。 |
| 7 | 【读到】[helper 退出路径](../../crates/lunacua-helper/src/main.rs) 中断与父进程失联时直接退出，跳过正常循环后的鼠标释放。 | 跨调用拖动未抬键时缺少对应清理。验证各退出路径均释放执行器持有的输入。 |
| 8 | 【读到】[观察注册表](../../crates/lunacua-native/src/win/registry.rs) 从 1 分配 ID；[协议编码与会话结束](../../crates/lunacua-helper/src/protocol.rs) 使用不含世代的编号，结束时的 prune 保留各窗口最新记录。 | 用不同世代、相同序号验证旧句柄必定失效；会话结束后不能继续消费该会话的观察。 |
| 9 | 【读到】[桌面动作](../../crates/lunacua-helper/src/protocol.rs) 更新本地覆盖层，未产生窗口动作已有的派发事件；[工具探针](../../packages/core/src/probe-tools.ts) 对事件数的断言允许零条。 | 宿主订阅不到部分实际动作。分别对窗口和整屏动作核对事件数量、目标及落点，覆盖点击和拖动。 |
| 10 | 【读到】[service 启动握手](../../packages/core/src/service.ts) 完成后才接管 Session。 | 握手失败或期间卸载时，在途 helper 缺少统一回收。验收失败、重试及卸载路径均无遗留进程。 |
| 11 | 【实测】[npm 清单](../../packages/core/package.json) 试打包包含 20 个文件、0 个 exe；[默认定位](../../packages/core/src/locate.ts) 查包内 bin 或仓库 target。【读到】[锁文件](../../packages/core/package-lock.json) 与当前清单依赖声明不同。 | 以不共享开发机链接、target 或 node_modules 的干净安装为准，验证编译、helper 和 overlay 启动。 |

**平台范围。** [native crate](../../crates/lunacua-native/src/lib.rs) 仅在 Windows 编译，与项目的 Windows 首版范围一致。LivingFairy 的双平台目标仍需 macOS 后端及单独验收。

**验证范围。** 审查时执行了适配层与直接 handler 的对照、TypeScript 类型检查、11 项桌面模块单元测试及 npm 打包清单检查，并核对既有画图轨迹与最终截图。其余标为【读到】的风险来自源码调用链，未逐项进行实机故障复现。
