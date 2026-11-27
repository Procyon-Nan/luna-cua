# Sky 的覆盖层：桌宠可视化的参考实现

本文按二进制字符串整理覆盖层相关组件，并在末节说明证据范围。

## 结论

Sky 的做法是：**隐藏真实系统光标，绘制自己的光标覆盖层**，并附带状态提示条、呼吸边框、流光效果、挤压动画。

透明置顶窗口绘制提示条与光标图案。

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

捕获时排除覆盖层可保留目标应用的原始画面。

## 对 luna-cua 的参考价值

覆盖层涉及三条独立的数据路径：鼠标输入的实际坐标、展示层绘制的位置、捕获工具返回的像素。验收时分别核对这三项，并在 DPI 变化和渲染设备重建后重复测试。

ZCode 的多会话记录描述了遗漏会话标识后出现第二个默认光标的案例。派发事件应携带目标会话和实际位置，使渲染进程能选择对应的展示实例。

`codex-computer-use-swift.exe`（57 MB，段名 `.sw5*`）独立于 Rust window2 helper。分进程的设计动机未公开。

## 证据来源

全部来自 `strings -n 8 bin/windows/codex-computer-use.exe` 的过滤结果。

字符串可确认常量内容。调用顺序和 D2D/DWM 方法需要结合调用点验证；仅依常量解释的行为在此作为推断。