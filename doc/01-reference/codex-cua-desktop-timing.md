# Windows Swift helper 全桌面截图时序

分析样本：`tmp/codex-cu/helper-swift.exe`。本文为离线静态逆向，未运行样本、未联网、未测真实墙钟耗时。地址均为 RVA（`VA = 0x140000000 + RVA`；`.text` 文件偏移 = RVA - `0xa00`）。

## 直接回答

1. **操作后多久截图**：没有固定值。全桌面 `desktop_get_screenshot` 的匹配分支固定把等待闭包标志写为 1（`0xac771`），采集前依次经历：A. 输入等待：先等未完成输入队列清空（10 ms 轮询，上限 10 s），队列空后再按最后一条输入记录的 `finished_ms` 补足 500 ms；B. 采集等待：在 8 s 总 deadline 内等待一帧 `SystemRelativeTime` 严格大于 `max(请求开始 QPC 100ns, 最后输入完成 QPC 100ns)` 的新帧，之后做 readback/编码；C. 包装等待：`0xac9d0` 经 `0x23e190` 传入 `edx=0x2710`（10000 ms）并引用 `perform(timeoutMilliseconds:operation:)` 符号，仅证实该参数传参与符号，内部超时实现未展开。因此 500 ms 属于截图前的输入静默门槛，起算点是最后输入记录的完成时间戳；无输入记录时跳过 500 ms 补足。实际响应时间还包含调度、帧等待、readback 与编码。
2. **是否等待界面稳定**：已追踪的采集层路径中未见按像素或帧间画面差异做稳定性比较；可见检查为 `SystemRelativeTime` 阈值过滤（丢弃不新于阈值的帧）、帧 `ContentSize` 与显示器尺寸校验，以及采集前后虚拟桌面矩形/显示器枚举一致性校验。500 ms 等待基于输入完成时间戳，不能证明界面已完成渲染。
3. **`full_desktop_timing_v1` / `full_desktop_timing_v2` 的含义**：样本中两者是能力声明字符串，随 `SKY_WINDOWS_FULL_DESKTOP=1` 与 `full_desktop_v1`、`full_desktop_pointer_v1` 一起追加到能力数组（`0x34210f0`，追加点 `0xc3b6e`）。Swift 代码没有读取、比较或解析这两个标识；本地 JS 客户端不读取 capabilities 或响应 timing 字段；截图响应在 `0xacd20` 无条件构造 timing 诊断字段。两者未参与等待或延时逻辑；**现有证据无法区分 v1 与 v2 各自的字段归属或版本差异**。
4. **证据边界**：实际样本对应 `package.json` 标注的 `@oai/sky@0.8.6`，文件哈希 `c67683f2...`，其 `.text` 指纹见第 1 节；`doc/01-reference/codex-cua-helper-swift.md` 与重建源码对应 0.8.8 样本 `425f45a1...`，同目录 `manifest.json` 记录 `02fa13d3...`，三者按出处分开记录。重建源码 `WindowsCapture.swift` 中 `captureDisplays` 返回 `[]` 为占位，二进制 `0x1bfc60` 为完整实现。

## 1. 样本、版本与指纹

| 项目 | 值 |
| --- | --- |
| 样本 | `tmp/codex-cu/helper-swift.exe`（与 `tmp/codex-cu/oai/sky/bin/windows/swift/x64/codex-computer-use-swift.exe` 相同） |
| 大小 / SHA-256 | `56,674,608` 字节 / `c67683f2ef91943aba313afe058307b2b5c921430d723ea51c0a803e44165598` |
| `.text` | RVA `0x1000`，文件偏移 `0x600`，VSize `0xf86ff6`，RawSize `0xf87000` |
| `.text` SHA-256（VSize，不含文件补齐） | `83c014a5511d57622d8815f90344b89a77a273070d843e45989c98de2112cdf8` |
| `.text` SHA-256（RawSize，含补齐） | `63b97f50316b308fdf2cf8893e5c082147073080a26f0933b11b0fdf0c54c000` |
| 版本出处 | `tmp/codex-cu/oai/sky/package.json` 为 `@oai/sky@0.8.6`；同目录 `manifest.json` 记录的 exe 哈希与实际文件不符 |
| 本机比对记录 | Codex `26.1218.6710.0` 携带的 `@oai/sky 0.8.8` Swift helper 文件 SHA-256 为 `84ae85fd5da0bb6612bf8ce8ce54dc361c4d6728c0aec3e5d9c3e812292c195e`。按 RawSize 计算，两份样本的 `.text` 代码段 SHA-256 相同，整文件 SHA-256 不同。 |

## 2. 三类等待分开看

- **操作/输入记录侧**：`0x171e90` 向输入历史表追加 72 字节记录（步长 `0x48`），写入 `+0x18 started_ms`、`+0x20 finished_ms`（`0x171f0d GetTickCount64`）、`+0x38 finished_qpc_100ns`（`0x171f2c -> 0x172360`）、`+0x40 finished_qpc 缺席/失败标志`、`+0x41 succeeded`；`0x171a60` 按该布局转 JSON。记录 `+0x08..+0x17` 为 method String（JSON 字段 `method`）。
- **输入等待（截图前）**：`0xb0750`/`0xb09f0` 使用 `finished_ms` 做 500 ms 静默门槛；`GetTickCount64` 毫秒与 QPC 100 ns 是两条独立时间线。
- **采集等待**：`0x1bfc60` 内 8 s 总 deadline、帧事件等待与表示等待；阈值使用 `finished_qpc_100ns`。
- **包装等待**：`0xac9d0 -> 0x23e190` 的 `edx=10000` 传参，位于输入等待之后、采集调用外层。

## 3. 截图前输入等待与 500 ms 生效条件（已证实）

调用链：

```text
0xaab50 handler
  └─ 非 desktop_mouse_up 路径进入 0xab3fc 预等待（flag = bl & 1，0xab42b）
       └─ 0xb0750 -> 成功后续 0xabb00 -> 启动 0xac640
0xac640（按方法名比较 desktop_get_screenshot：0xac6cc/0xac6da，长度 0x16）
  └─ 相等 -> 0xac714..0xac78e：0xac771 固定写 closure [rax+0x50]=1
       0xac775 -> 0xb0750，成功后续 0xac970 -> 启动 0xac9d0
0xac9d0 -> 0x23e190（edx=0x2710=10000 ms，op=0xb2160）
         -> 0xb2160 -> 0xb3be0 -> 0x1bf310 -> 0x1bf450 -> 0x1bfc60
```

`0xb0750` 与续体 `0xb09f0`：

```text
deadline = now + 10 s                     // 0xb0767: 0x8ac7230489e80000 attoseconds
loop:
    lock 状态对象；pending = 未完成输入数；list = 输入历史表
    if pending != 0:                      // 0xb07e3 / 0xb0a52 不跳转
        if now >= deadline:               // 0xb0803 / 0xb0a72
            throw "A previous desktop input is still running"   // 0xb08b7 / 0xb0b26
        sleep 10 ms                       // 0xb093f: 0x2386f26fc10000 attoseconds
        continue
    if flag[closure+0x50] != 1: return success      // 0xb084e/0xb0853, 0xb0abd/0xb0ac2
    if list.count == 0: return success              // 0xb0859..0xb0860
    last_finished_ms = list.last[+0x20]             // 0xb0866..0xb086a
    elapsed = GetTickCount64() - last_finished_ms   // 0xb0877..0xb087d / 0xb0ae6
    if elapsed > 499: return success                // 0xb0886 cmp 0x1f3; 0xb088c ja
    sleep_ms = min(10, 500 - elapsed)               // 0xb0892..0xb08a3 / 0xb0b01..0xb0b12
    sleep(sleep_ms)                                 // 0xb0ba0: sleep_ms * 0x38d7ea4c68000 = ms
    continue
```

适用条件与边界：

- 全桌面 `desktop_get_screenshot` 的匹配分支在 `0xac771` 固定置闭包 `[ctx+0x50]=1`，该分支内无绕过该等待的条件跳转。handler 层预等待的 `bl&1` 只影响那一次预等待。
- 500 ms 按最后一条输入记录的 `finished_ms` **补足**，每轮最多睡 10 ms 后重查；期间有新输入则读取新的最后记录重算。无输入记录直接完成。
- 10 s 截止只出现在未完成输入队列非空轮询分支；队列清空后的 500 ms 补足循环没有该 10 s 检查。
- 输入记录追加在 `0x171e90` 内按参数与内容有条件执行；未写入记录时没有该条时间戳。
- 截图完成后续体 `0xacd20` 在 `0xace6d` 还有一处 `flag=1` 的 `0xb0750`，成功后经 `0xadb30` 回到 `0xac9d0` 重试；该后段完整触发/退出条件未闭合。

## 4. 阈值、控制位、8 s 总预算与 wait API

### 4.1 0xb3be0 的两个时间来源（已证实）

- base：`0xac9d0` 在 `0xac9f7` 调用 `0x172360` 取得请求开始 QPC 时间，写入 `async+0x470` 与闭包 `ctx+0x20`。`0x172360` 使用 `QueryPerformanceCounter`/`QueryPerformanceFrequency`（`0x17238b`/`0x1723a1`），乘 `0xfa2a78 = 10000000.0` 后除频率并 `ceil`（`0x1723dd`），单位为 100 ns；失败 `dl=1` 时 `0xaca03/0xaca06` 走 `Unable to timestamp the desktop capture request` 错误。
- cand：`0xac9d0` 加锁读取输入历史表最后一条记录（`0xaca52..0xacacb`，复制到 `[r14+0xf8..+0x13a]`）的 `+0x38 finished_qpc_100ns`。若 `record+0x40 == 1`（QPC 失败/缺席），`0xacade/0xacae6` 报 `Unable to timestamp desktop input for capture`。
- `0xb3be0`：

```text
base = request_started_qpc_100ns                       // ctx+0x20
a    = record[+0x10]                                   // ctx+0x38 = method String 第 2 个机器字
b    = record[+0x40]                                   // ctx+0x68 低字节 = finished_qpc 缺席标志
c    = record[+0x38]                                   // ctx+0x60 = finished_qpc_100ns
cand = (a != 0 && b != 1) ? c : 0
threshold = unsigned_max(base, cand)                   // 0xb3c22 cmp; 0xb3c25 cmova
```

阈值只取上述两个来源；500 ms 与 8 s 窗口不直接写入阈值。

### 4.2 控制位与帧接受条件（已证实）

- `0xb3be0` 在 `0xb3c2e` 执行 `xor r8d, r8d` 后调用 `0x1bf310`。
- `0x1bf310` 将阈值/控制位写入上下文（`0x1bf36a`/`0x1bf36f`），经 `0x251a20` 调 `0x1bf450`；`0x1bf450` 从 `[r13+0x10]`/`[r13+0x18]` 取阈值/控制位后 `0x1bf45d call 0x1bfc60`。
- 全 `.text` 中 `0x1bf310` 仅 `0xb3c31` 一个直接调用点，`0x1bf450` 仅 `0x1bf374` 引用，`0x1bfc60` 仅 `0x1bf45d` 直接调用点；已追踪路径进入 `0x1bfc60` 的控制位恒为 0。函数内“控制位=1 跳过阈值比较”的分支存在但该路径不可达。
- 帧接受条件（`0x1c024b..0x1c026e`）：`control == 1 || threshold < frame.SystemRelativeTime`（`cmp; setb`，严格无符号小于）时接受并取 Surface；否则跳 `0x1c060d` 丢帧继续。阈值槽 `[rsp+0x1b8]` 全程不更新。
- 单位：阈值一侧为 100 ns QPC 刻度（已证实）；`SystemRelativeTime` 按 WGC 契约为同刻度 QPC 时间（API 契约层面的推断），比较前代码不做换算。

### 4.3 8 s 是单次调用的总预算（已证实）

- `0x1bfc60` 入口在显示器循环之前只创建一次 deadline：`0x1bfd20` 取当前时钟，`0x1bfd25` 加 `0x6f05b59d3b200000`（8e18 attoseconds = 8 s），`0x1bfd35` 调 128 位加法；全函数仅此一处 8 s 常量与创建点。
- 同一 deadline 用于：每个显示器开始前（`0x1c0051`）、空帧等待循环（`0x1c02b6`、`0x1c049f`）、丢弃旧帧后（`0x1c05fb`）、readback 检查（`0x1c0a54 -> 0x1d3850`，reserve=0）。表示等待 `0x1c6780` 接收同一 deadline 的剩余毫秒（`0x1c0b19/0x1c0b21`）。
- 因此 8 s 是单次 `0x1bfc60` 调用覆盖所有显示器与重试的总预算，不按显示器或帧重置。外层另有 `0xac9d0 -> 0x23e190` 的 `edx=0x2710`（10000 ms）传参与 `perform(timeoutMilliseconds:operation:)` 符号（`0xfd4980`）；仅证实传参与符号对应关系，内部超时/取消实现未展开。

### 4.4 wait API 实际参数（已证实）

`0x1c038d` 把 `r14d`（毫秒）送入 `0x1c0393 call 0x1d8510`：

```text
0x1c02a2  取 now，与 r15:rbp（waitUntil）比较            // 0x1c02b6
0x1c02dc  waitUntil - now（128 位减）                    // 0x4e3720
0x1c02e4  转秒/阿秒（0x4e2380）并换算为剩余毫秒           // 0x1c02e4..0x1c0346
0x1c034c  if ms < 2: ms = 1                               // 最小 1 ms
0x1c035b  高 32 位非 0 -> 0x1c04b1: r14d = 0xffffffff     // 饱和
0x1c038d  mov ecx, r14d
0x1c0393  call 0x1d8510(ecx = timeout_ms)
0x1d8565  call 0x2517c0(handle = [r13+0x10], timeout_ms)
0x2517fa  call WaitForSingleObject(handle, timeout = edx)
```

- `waitUntil` 由 `0x1c0107..0x1c0133` 用“从 8 s deadline 算出的剩余毫秒”乘 `0x38d7ea4c68000`（1e15 att/ms）加当前时刻生成；每轮等待重算到 `waitUntil` 的剩余毫秒。传给 `WaitForSingleObject` 的是距该 8 s deadline 派生等待点的剩余毫秒。
- `0x2517c0` 将超时值高位模式 `0x100000000` 映射为 `0xffffffff`（INFINITE）；本路径传入 `0xffffffff` 时第二个实参为 `0xffffffff`。`WAIT_TIMEOUT` 映射为 0，`0x1c03b7` 随后走 `0x1c0893` 抛 `0x800705b4 wait for Direct3D11CaptureFrame`。
- 500 ms 静默等待使用 `GetTickCount64` + Swift 定时器睡眠（`0xb0ba0`），与 `WaitForSingleObject` 属于两个机制。`0x1c6780` 接收剩余毫秒作为超时，内部为间接虚调用与单次 ≤50 ms 的 Date 分片（推断，见未决）。

## 5. full_desktop_timing_v1/v2 与响应 timing 字段

- 能力字符串数据：`full_desktop_timing_v1` @ `0xf94570`，`full_desktop_timing_v2` @ `0xf94590`（指针槽 `0xf94550`/`0xf94570`；Swift 长字符串按 taggedPtr+0x20 取数据）。静态数组 `0x34210f0` 含 `full_desktop_v1`、`full_desktop_pointer_v1`、`full_desktop_timing_v1`、`full_desktop_timing_v2`，由 `0xc3340` 在 `0xc3b6e` 按 `SKY_WINDOWS_FULL_DESKTOP=="1"` 条件追加。
- 全 `.text` 未发现对这些能力字符串指针槽的引用；`0xc4361 lea -> 0xf94590` 指向 `Codex Appshot process cache` 的字符串指针槽（数据 `0xf945b0`），与 timing 能力无关。
- 响应侧：`0xacd20` 构造 `timing` 诊断字段，键数据为 `request_started_qpc_100ns`（`0xad1b1 -> 0xf91a40`）、`windows_uptime_ms`（`0xad291 -> 0xf91a60`）、`read_finished_ms`（`0xad308 -> 0xf91a80`）、`frame_times_qpc_100ns`（`0xad35a -> 0xf91aa0`）、`frame_display_ids`（`0xad481 -> 0xf91ac0`）等；未发现按 `timing_v1/v2` 选择的分支。
- 本地 `oai/sky` 0.8.6 的 JS（`desktop_client`、`helper_transport` 等）不调用 `service_info`、不读 capabilities，也不含这些 timing 字段名。结论：两者只证实为能力声明，无法从现有证据区分 v1/v2 的字段归属或版本差异；它们与截图等待/延时无直接关系。

## 6. 证据等级与局限

**已证实**
- 样本/段指纹、字符串地址、关键 RVA 分支；
- `desktop_get_screenshot` -> `0xb0750`（固定 `flag=1`）-> `0xac9d0` -> `0x23e190`（10000 ms 传参）-> `0xb2160` -> `0xb3be0` -> `0x1bf310` -> `0x1bf450` -> `0x1bfc60` 调用链；
- 500 ms 补足的字段（`GetTickCount64`/记录 `+0x20`）、条件（`flag==1`、有记录、`elapsed>499`）、`min(10, 500-elapsed)` 睡眠与 10 s pending 上限；
- `0xb3be0` 两时刻来源与 `unsigned_max`、控制位恒 0、阈值槽不更新；
- 单次 8 s 总 deadline 及复用点、外层 10000 ms 参数与符号；
- `0x1c0393 -> 0x1d8510 -> 0x2517c0 -> WaitForSingleObject` 的参数来源与剩余毫秒换算；
- 帧接受条件与 `SystemRelativeTime` 来源；已追踪采集层路径未见像素比较，采集后做显示几何/枚举一致性检查；
- 响应 timing 字段地址、无 `timing_v1/v2` 分支、能力声明仅在静态数组。

**推断**
- `SystemRelativeTime` 与 `0x172360` 输出同源 100 ns QPC；
- `0x23e190` 的内部超时/取消语义（仅参数与符号支持，内部未展开）；
- `0x1c6780` 单次 Date 等待分片 ≤50 ms（`0x1c68aa..0x1c68bb` 与 `0x7c0d20` 构造 `now+seconds` 支持，虚方法内部未解析）；
- 输入记录表 holder 与 `0x171e90` 调用方为同一对象（锁/数组/计数偏移与字段布局一致）。

**未决**
- `0xacd20` 截图后重试的完整判定条件与 `0xb21f0` 作用；
- `0x1c6780` 的间接虚方法对象与内部等待原语；
- `full_desktop_timing_v1`/`v2` 各自精确契约与字段归属；
- handler 预等待 `bl&1` 对应请求变体语义；
- 未运行样本，实际墙钟耗时、调度/锁竞争开销未知；
- 全桌面与正常输入以外路径（窗口抓屏、Appshot、`desktop_prepare_input` 等）不在本文范围。

## 7. 可复核命令（仓库根目录，仅用现有 `tools/re`）

```bash
python - <<'PY'
import hashlib, struct, sys
sys.path.insert(0, 'tools/re')
from pe import PE
from disasm import Re
p = 'tmp/codex-cu/helper-swift.exe'
pe = PE(p); r = Re(p); d = pe.data
t = next(s for s in pe.sections if s['name'] == '.text')
v = d[t['raddr']:t['raddr']+t['vsize']]
raw = d[t['raddr']:t['raddr']+t['rsize']]
print('sample', len(d), hashlib.sha256(d).hexdigest())
print('.text vsize_sha256', hashlib.sha256(v).hexdigest())
print('.text rawsize_sha256', hashlib.sha256(raw).hexdigest())
print('100ns_mul', struct.unpack('<d', pe.read(0xfa2a78, 8))[0])
def show(a):
    i = list(r.disas(a, a+16))[0]
    rt = r.rip_target(i)
    ct = r.call_target(i)
    print(hex(a), i.mnemonic, i.op_str, hex(rt) if rt else '', ct)
for a in [0xac6cc, 0xac771, 0xac775, 0xb084e, 0xb0877, 0xb0886, 0xb0892,
          0xb3c25, 0xb3c2e, 0x1bfd25, 0x1c024b, 0x1c0256, 0x1c0393,
          0x1d8565, 0x2517fa, 0xad1b1, 0xad291, 0xad308, 0xad35a, 0xad481]:
    show(a)
for rva in [0xf915b0, 0xf919a0, 0xf919d0, 0xf91a40, 0xf91a60, 0xf91a80,
            0xf91aa0, 0xf91ac0, 0xf94570, 0xf94590, 0xfb62f0]:
    b = pe.read(rva, 80); print(hex(rva), b.split(b'\0')[0].decode())
PY
```

本次已从本文第 7 节提取原代码实际执行，退出码 0，输出保存在 `tmp/codex-cu/research/2026-12-27-desktop-timing/review/report_command_output.txt`；完整逐项检查见同目录 `verify.py`/`verify_output.txt`（`FAILED: 0`）。
