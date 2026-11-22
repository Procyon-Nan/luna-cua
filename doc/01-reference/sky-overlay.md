# Sky 的覆盖层：桌宠可视化的参考实现

从 `codex-computer-use.exe` 的 strings 逆向出的覆盖层系统。这是**桌宠「展示行为」的现成范本**——Sky 已经把结构验证过了。

## 结论

Sky 的做法是：**隐藏真实系统光标，绘制自己的光标覆盖层**，并附带状态提示条、呼吸边框、流光效果、挤压动画。

这解释了为什么用 Codex 时能看到「它正在操作哪个窗口」——**那是一个透明的置顶叠加窗口**，不是系统光标。

## 组成

### 1. 光标覆盖层窗口

```
CodexComputerUseCursorOverlay        ← 窗口类名
create cursor overlay singleton mutex
open system cursor suppress event     ← 隐藏真实光标
restore system cursor                 ← 恢复
reset system cursors from active Windows cursor schemes
open system cursor manager
```

Cursor 覆盖层是**独立线程 + 单例互斥锁**：

```
create cursor overlay thread
wake cursor overlay thread
cursor overlay thread failed:
cursor overlay thread exited before initialization
cleaned up stale cursor overlay owner
```

### 2. 状态条（pill）

```
create display overlay root
size display overlay root
set initial display overlay opacity
cast display overlay compositor desktop interop    ← DWM 合成
set display overlay composition root
create status text surface
create status text brush
stretch status text brush
create status text visual
create pill rounded geometry / set pill size / set pill radius
create pill shadow mask surface / set pill shadow blur / color / offset
create separator geometry / set separator center / radius
```

状态条文案常量：

```
Codex is using your computer
Esc to cancel
```

**这两行直接说明了设计意图**：常驻提示「谁在用电脑」，并给出退出方式。

### 3. 动画

```
create border size breath animation    ← 呼吸边框
set border size breath durations
repeat border size breath
border size breath keyframeSize

create shimmer progress properties     ← 流光
create shimmer mask offset expression
StartX + TravelX * shimmer.Progress
bind shimmer start offset / travel offset
create shimmer mask gradient

create border pulse easing
repeat border pulse
start border opacity pulse
start display overlay enter animation
start display overlay exit animation
```

### 4. 动作反馈

```
raise cursor overlay before press visual     ← 点击前的按压视觉
animate cursor pressed state
move cursor overlay
snap cursor overlay
start cursor motion animation
start sampled cursor motion animation
schedule cursor press release
raise cursor overlay before cursor move
raise cursor overlay before cursor position
```

### 5. DPI 与多显示器

```
resize cursor overlay for target DPI
resize cursor overlay for DPI
resize overlay windows for virtual desktop
resize overlay bounds
resize overlay windows
raise resized overlay windows
after destroying stale cursor overlay window
recreate cursor overlay window
```

### 6. 防御性重建

```
_cursor overlay rendering operation failed after likely device loss; recreating overlay window:
retry cursor overlay rendering operation after recreate:
after destroying stale cursor overlay window
recreate cursor overlay window
recreate cursor overlay after
recreating cursor overlay window after
timed out waiting for stale cursor overlay process
```

**设备丢失后重建**是必要的——D3D 设备会因为驱动更新、显示器插拔、TDR 而丢失。桌宠必须能自愈。

### 7. 截图中排除自己

```
exclude display overlay from captures
show cursor overlay windows
raise display overlay
raise cursor overlay
```

**截图时必须排除自己的覆盖层**，否则模型会看到自己的光标画在截图里，造成「我已经点了」的错觉。这是个很容易漏掉的细节。

## 对 luna-cua 的启示

| Sky 的做法 | luna-cua 的取舍 |
|---|---|
| 自绘光标覆盖层 | **采纳**，但换成桌宠形象 |
| 状态条「Codex is using your computer / Esc to cancel」 | **采纳文案结构**，主语换成 LivingFairy 的角色 |
| 呼吸边框 + 流光 | 可选，取决于桌宠的美术风格 |
| 按压视觉 + 移动动画 | **采纳**——这是「让用户看见它在动」的核心 |
| DPI 重设 + 重建设备 | **必须采纳**，不是可选项 |
| 截图排除自己 | **必须采纳** |

## 架构建议：展示总线的位置

关键设计约束：**事件必须在动作真正投递的那一刻产生**，不能由上层协议层事后补发。

原因：ZCode 踩过这个坑。他们的多会话光标文档记录：

> 每个新的视觉 fire 承载路径都要同时接三层——scope 名单（TS）+ 入队拷贝（若有异步边界）+ 显式 session 变体（native fire 点）

他们漏了第三层，结果屏幕上冒出第二个默认蓝光标。

**因此**：`dispatched` 事件由执行层（L2）在调用 OS 输入 API 的那一刻写入同一条 stdio 连接（作为事件通知帧），协议层（L3）只做转发。

这样「显示位置 = 投递位置」不是一条文档约定，而是结构保证。

## 未解的问题

Sky 的覆盖层是**独立的 Swift 二进制**（`codex-computer-use-swift.exe`，57 MB，段名 `.sw5*`），与 Rust 的 window2 helper 分开运行。

这意味着 Sky 的覆盖层与输入是两个进程。**为什么要分开**，从二进制看不出来。

可能的理由【推断】：

1. 覆盖层需要 D3D/D2D 与独立消息循环，放进 helper 会阻塞请求处理
2. 覆盖层崩溃不应影响输入能力
3. Swift 有现成的 CoreAnimation 等价物（Windows 上的 Composition API 封装）

luna-cua 的选择需要单独定：是放进 helper 同一进程（简单，但风险共担），还是独立进程（隔离，但多一层 IPC）。

## 证据来源

全部来自 `strings -n 8 bin/windows/codex-computer-use.exe` 的过滤结果。

注意：这些是**字符串常量**，不代表确切的调用顺序或 API 名称。D2D/DWM 的实际调用名在 COM vtable 里，不产生 ASCII 字符串。

因此本文件的每一条都是【读到】，但由字符串推出的**行为**是【推断】。