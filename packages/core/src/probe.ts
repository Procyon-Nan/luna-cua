/**
 * 端到端探针：TypeScript 客户端 ↔ helper。
 *
 * 覆盖：能力查询、窗口枚举、观察、稳定等待、点击、派发事件、错误路径。
 * 运行：`npm run probe`（先 `cargo build` 生成 helper）
 */

import { Session, ErrorCode, resolveHelperPath } from './index.js'

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(`assertion failed: ${message}`)
}

function line(label: string, value: unknown): void {
  console.log(`${label.padEnd(24)} ${typeof value === 'string' ? value : JSON.stringify(value)}`)
}

const binaryPath = resolveHelperPath()
line('helper', binaryPath)

const session = new Session({ binaryPath, args: [], parentPid: process.pid })
const dispatches: unknown[] = []
session.onDispatch((event) => {
  dispatches.push(event)
  line('  event.dispatch', event)
})

try {
  const caps = await session.capabilities()
  line('capabilities', caps)

  await session.start('probe')
  line('session.start', 'ok')

  // 默认策略是审批制。前面的块验证的是动作通道本身，先放行；策略块再切回
  // 审批制单独验证。
  await session.setPolicy({ defaultAppAccess: 'allow' })
  line('policy', 'defaultAppAccess=allow')

  const windows = await session.listWindows()
  line('windows', windows.length)
  for (const w of windows) {
    line('  window', `${w.windowId} ${w.app} ${w.title.slice(0, 50)}`)
  }
  assert(windows.length > 0, 'at least one window must be visible')

  // 找一个能读出树的窗口。
  const target = windows.find((w) => w.title.length > 0) ?? windows[0]!
  const observation = await session.observe({
    windowId: target.windowId,
    includeTree: true,
    includeDocumentText: true,
  })
  line('observe', observation.observationId)
  line('  elements', Object.keys(observation.elements).length)
  line('  elapsedMs', observation.elapsedMs)
  line('  truncated', observation.truncated)
  line('  documentText', (observation.documentText ?? '').slice(0, 60))
  const treeLines = observation.tree.trim().split('\n')
  line('  tree lines', treeLines.length)
  console.log(treeLines.slice(0, 8).map((l) => `    ${l}`).join('\n'))

  const stability = await session.waitForStable({
    windowId: target.windowId,
    timeoutMs: 4000,
    stableSamples: 2,
  })
  line('wait_for_stable', stability)

  // 坐标点击：窗口中心。
  const receipt = await session.click({
    observationId: observation.observationId,
    point: {
      x: Math.floor(target.bounds.width / 2),
      y: Math.floor(target.bounds.height / 3),
    },
  })
  line('click', receipt)
  assert(receipt.dispatched === 'sent', 'click must report sent')
  assert(receipt.route === 'send_input', 'point click must use send_input')

  // 派发事件必须与回执一一对应。
  await new Promise((r) => setTimeout(r, 100))
  assert(dispatches.length === 1, 'exactly one dispatch event is expected')
  const event = dispatches[0] as { kind: string; windowId: string }
  assert(event.kind === 'click', 'event kind must be click')
  assert(event.windowId === target.windowId, 'event must name the target window')

  // 旧观察必须被拒。
  const second = await session.observe({ windowId: target.windowId })
  line('reobserve', second.observationId)
  let staleCode = 0
  try {
    await session.click({ observationId: observation.observationId, point: { x: 10, y: 10 } })
  } catch (error) {
    staleCode = (error as { code?: number }).code ?? 0
  }
  line('stale click code', staleCode)
  assert(staleCode === ErrorCode.ObservationStale, 'stale observation must map to -32001')

  // 越界坐标必须被拒。
  let outsideCode = 0
  try {
    await session.click({ observationId: second.observationId, point: { x: 99_999, y: 5 } })
  } catch (error) {
    outsideCode = (error as { code?: number }).code ?? 0
  }
  line('outside point code', outsideCode)
  assert(outsideCode === ErrorCode.InvalidParams, 'outside point must be rejected')

  // 不存在的窗口。
  let missingCode = 0
  try {
    await session.getWindow('win32:0xdeadbeef@1')
  } catch (error) {
    missingCode = (error as { code?: number }).code ?? 0
  }
  line('missing window code', missingCode)
  assert(missingCode === ErrorCode.WindowNotFound, 'missing window must map to -32004')

  // --- 截图几何 ---
  const shot = await session.observe({
    windowId: target.windowId,
    includeTree: true,
    includeScreenshot: true,
    maxWidth: 800,
  })
  const image = shot.screenshots?.[0]
  line('screenshot', image ? `${image.bytes} bytes` : 'none')
  assert(image !== undefined, 'screenshot must be present')
  assert(image.url?.startsWith('data:image/jpeg;base64,'), 'screenshot url must be a data URL')
  assert(image.width !== undefined && image.width <= 800, 'screenshot must respect maxWidth')
  line('  geometry', {
    originX: image.originX,
    originY: image.originY,
    width: image.width,
    height: image.height,
    sourceWidth: image.sourceWidth,
    sourceHeight: image.sourceHeight,
  })
  // 只有真的被缩小的时候才应同时报出原始与输出宽度；窄于 maxWidth 的窗口
  // 不缩放，两个值相等是正确结果。
  assert(
    image.sourceWidth !== undefined && image.width !== undefined,
    'screenshot must report both source and output width',
  )

  // screenshotId 必须属于产生它的那次观察。
  let wrongShotCode = 0
  try {
    await session.click({
      observationId: shot.observationId,
      point: { x: 10, y: 10 },
      screenshotId: 'shot-does-not-exist',
    })
  } catch (error) {
    wrongShotCode = (error as { code?: number }).code ?? 0
  }
  line('wrong screenshotId code', wrongShotCode)
  assert(wrongShotCode !== 0, 'a screenshotId that does not match must be rejected')

  // --- 任意量滚动 ---
  const scrollReceipt = await session.scroll({
    observationId: shot.observationId,
    scrollY: 25,
    screenshotId: image.id,
  })
  line('scroll delta', scrollReceipt)
  assert(scrollReceipt.dispatched !== 'not_sent', 'scroll must report dispatched input')

  // --- 整桌面截图 ---
  const desktop = await session.captureDesktop({ maxWidth: 1024 })
  line('desktop', `${desktop.width}x${desktop.height} ${desktop.bytes} bytes`)
  assert(desktop.mediaType === 'image/jpeg', 'desktop screenshot must be JPEG')
  assert(desktop.width !== undefined && desktop.width <= 1024, 'desktop must respect maxWidth')
  assert(desktop.originX !== undefined, 'desktop screenshot must report its screen origin')

  // --- 桌面级坐标动作 ---
  // 前置：必须先有桌面截图。未知 id 一律被拒绝。
  let desktopNoShotCode = 0
  try {
    await session.desktopClick({ point: { x: 10, y: 10 }, screenshotId: 'x' })
  } catch (error) {
    desktopNoShotCode = (error as { code?: number }).code ?? 0
  }
  line('desktop action with an unknown screenshot', desktopNoShotCode)
  assert(desktopNoShotCode === ErrorCode.InvalidParams, 'an unknown screenshotId must be rejected')

  const moved = await session.desktopMove({
    point: { x: 100, y: 100 },
    screenshotId: desktop.id,
  })
  line('desktop move', moved)
  assert(moved.dispatched === 'sent', 'desktop move must report dispatched input')

  // 超出截图覆盖范围的点必须被拒绝。
  let outsideShotCode = 0
  try {
    await session.desktopClick({
      point: { x: 10_000, y: 10 },
      screenshotId: desktop.id,
    })
  } catch (error) {
    outsideShotCode = (error as { code?: number }).code ?? 0
  }
  line('desktop point outside shot', outsideShotCode)
  assert(
    outsideShotCode === ErrorCode.InvalidParams,
    'a point outside the shot must be rejected',
  )

  // --- 桌面原语：按下/抬起、路径拖拽、按钮别名 ---
  // 按下与抬起分开，是为了让「拖到一半截图」成为可能。这里只验证它们各自
  // 派发了，不验证拖拽效果——那取决于桌面上的东西。
  const down = await session.desktopMouseDown({
    point: { x: 100, y: 100 },
    screenshotId: desktop.id,
  })
  assert(down.dispatched === 'sent', 'mouse down must be dispatched')
  const up = await session.desktopMouseUp()
  assert(up.dispatched === 'sent', 'mouse up must be dispatched')
  line('desktop mouse down/up', `${down.dispatched} / ${up.dispatched}`)

  // 单字母按钮别名是 Sky 的正式取值。
  const aliasDown = await session.desktopMouseDown({
    point: { x: 100, y: 100 },
    screenshotId: desktop.id,
    button: 'l',
  })
  assert(aliasDown.dispatched === 'sent', 'the "l" alias must be accepted')
  await session.desktopMouseUp({ button: 'l' })

  // 一个点的拖拽没有意义，必须在客户端就被拒绝。
  let shortPathCode = 0
  try {
    await session.desktopDrag({ path: [{ x: 100, y: 100 }] })
  } catch (error) {
    shortPathCode = (error as { code?: number }).code ?? 0
  }
  line('desktop drag with one point', shortPathCode)
  assert(shortPathCode === ErrorCode.InvalidParams, 'a one-point drag must be rejected')

  // 路径拖拽：走一段再回来，落点与起点相同，不影响桌面状态。
  const dragged = await session.desktopDrag({
    path: [
      { x: 100, y: 100 },
      { x: 140, y: 100 },
      { x: 100, y: 100 },
    ],
    screenshotId: desktop.id,
  })
  assert(dragged.dispatched === 'sent', 'a path drag must be dispatched')
  line('desktop path drag', dragged.dispatched)

  // --- 选中元素 ---
  // 记事本没有选区；只有桌面上存在多选控件时才断言。构造一个测试窗口：
  //   powershell -c "Add-Type -AssemblyName System.Windows.Forms; ..."
  // 见 `doc/05-operations/implementation-status.md` 的选中元素一节。
  const selectionWindow = windows.find((w) => w.title.includes('luna selection test'))
  if (selectionWindow) {
    const sel = await session.observe({
      windowId: selectionWindow.windowId,
      includeTree: true,
      includeDocumentText: true,
    })
    line('selection window', selectionWindow.title)
    line('  selectedElements', sel.selectedElements)
    assert(
      (sel.selectedElements?.length ?? 0) > 0,
      'a multi-select list must report selected elements',
    )
  }

  // --- 音频 ---
  // 音频默认关闭（`LUNA_ENABLE_AUDIO=1` 才开），与 Sky 的 `SKY_ENABLE_AUDIO`
  // 同理。端点在没播放时 loopback 不产生数据包，真实采样由
  // `cargo run --example audioprobe` 在有声源时验证。
  const audioCap = (await session.capabilities()).audio === true
  line('audio capability', audioCap)
  if (audioCap) {
    const started = await session.startAudioRecording({ maxDurationMs: 400 })
    line('audio start', started)
    assert(started.recording === true, 'recording must start')
    await new Promise((r) => setTimeout(r, 450))
    const audio = await session.stopAudioRecording()
    line('audio stop', `${audio.bytes} bytes, silent=${audio.silent}`)
    assert(audio.mediaType === 'audio/wav', 'audio must be a WAV')
    assert(audio.dataUrl.startsWith('data:audio/wav;base64,'), 'audio data URL must be a WAV URL')
    assert(audio.bytes >= 44, 'WAV must at least contain its header')

    // 没有进行中的录制时，stop 必须报参数错误。
    let noRecordingCode = 0
    try {
      await session.stopAudioRecording()
    } catch (error) {
      noRecordingCode = (error as { code?: number }).code ?? 0
    }
    line('stop without recording', noRecordingCode)
    assert(noRecordingCode === ErrorCode.InvalidParams, 'stop without recording must be -32602')
  } else {
    let disabledCode = 0
    try {
      await session.startAudioRecording({ maxDurationMs: 400 })
    } catch (error) {
      disabledCode = (error as { code?: number }).code ?? 0
    }
    line('audio disabled code', disabledCode)
    assert(disabledCode !== 0, 'audio must be refused when not enabled')
  }

  // --- 覆盖层 ---
  // 独立进程，画自绘光标与状态条。验证协议往返与生命周期；
  // 逐帧渲染由 `cargo run --example overlayprobe` 验证。
  const overlayCap = (await session.capabilities()).overlay === true
  line('overlay capability', overlayCap)
  if (overlayCap) {
    const started = await session.startOverlay()
    line('overlay start', { pid: started.pid, bounds: started.bounds })
    assert(started.overlay === true, 'overlay must report it started')
    assert(started.bounds.width > 0, 'overlay must cover a positive-width desktop')

    const moved = await session.overlayCursor({ x: 200, y: 200, pulse: true })
    line('overlay cursor', moved)
    assert(moved.overlay === true, 'overlay cursor must be accepted while running')

    const pill = await session.overlayPill({ text: 'Luna is using your computer' })
    line('overlay pill', pill)
    assert(pill.visible === true, 'overlay pill must report visibility')

    const stopped = await session.stopOverlay()
    line('overlay stop', stopped)
    assert(stopped.overlay === false, 'overlay must report it stopped')

    // 停止后移动光标是空操作，不报错。
    const afterStop = await session.overlayCursor({ x: 10, y: 10 })
    assert(afterStop.overlay === false, 'overlay cursor must be a no-op when stopped')
  }

  // --- 系统光标抑制 ---
  // 抑制由 helper 的专职子进程持有；这里只验证协议往返与幂等性。真实的
  // 「光标变透明」由 `cargo run --example cursorprobe` 用图标掩码验证。
  const cursorCap = (await session.capabilities()).systemCursor === true
  line('system cursor capability', cursorCap)
  if (cursorCap) {
    const hidden = await session.suppressSystemCursor()
    line('cursor hide', hidden)
    assert(hidden.suppressed === true, 'suppress must report success')
    assert(typeof hidden.childPid === 'number', 'suppress must report the manager pid')

    // 幂等：重复抑制不报错，也不再起第二个子进程。
    const again = await session.suppressSystemCursor()
    assert(again.suppressed === true, 'suppress must be idempotent')

    const shown = await session.restoreSystemCursor()
    line('cursor restore', shown)
    assert(shown.suppressed === false, 'restore must report the cursor is visible')
    // 没抑制过时复原是空操作。
    await session.restoreSystemCursor()
  }

  // --- 访问策略 ---
  // 默认策略是审批制。动作必须被拒绝一次（-32012），审批后放行，
  // 策略改 deny 后被拒绝（-32011）。三条路径都走真实协议。
  const initial = await session.getPolicy()
  line('policy initial', {
    defaultAppAccess: initial.policy.defaultAppAccess,
    allowPersistentApproval: initial.policy.allowPersistentApproval,
  })
  // 前面已把它设成 allow；这里没写过的字段必须保持默认值。
  assert(
    initial.policy.allowPersistentApproval === false,
    'persistent approval must be off by default',
  )
  assert(
    initial.policy.allowBrowserAndComputerUse === true,
    'browsers must be allowed by default',
  )

  const approvalWindow = (await session.listWindows())[0]
  assert(approvalWindow, 'a window is needed for the policy block')
  const approvalObs = await session.observe({ windowId: approvalWindow.windowId })

  await session.setPolicy({ defaultAppAccess: 'approve' })
  let approvalCode = 0
  let approvalApp = ''
  try {
    await session.click({
      observationId: approvalObs.observationId,
      point: { x: 200, y: 200 },
    })
  } catch (error) {
    const e = error as { code?: number; data?: { approvalRequest?: { app: string } } }
    approvalCode = e.code ?? 0
    approvalApp = e.data?.approvalRequest?.app ?? ''
  }
  line('unapproved click', { code: approvalCode, app: approvalApp })
  assert(approvalCode === -32012, 'an unapproved app must return approval_required')
  assert(approvalApp.length > 0, 'the approval request must name the app')

  const granted = await session.approveApp(approvalApp, true)
  line('approve', granted)
  // 默认策略 `allowPersistentApproval = false`，请求持久审批会被降级。
  assert(granted.downgraded === true, 'persistent approval must be downgraded by default')

  const afterApproval = await session.click({
    observationId: approvalObs.observationId,
    point: { x: 200, y: 200 },
  })
  line('click after approval', afterApproval.dispatched)
  assert(afterApproval.dispatched === 'sent', 'an approved app must be allowed through')

  await session.setPolicy({ defaultAppAccess: 'deny' })
  let deniedCode = 0
  try {
    await session.click({
      observationId: approvalObs.observationId,
      point: { x: 200, y: 200 },
    })
  } catch (error) {
    deniedCode = (error as { code?: number }).code ?? 0
  }
  line('policy deny code', deniedCode)
  assert(deniedCode === -32011, 'a denied policy must return policy_denied')

  await session.setPolicy({ enabled: false })
  let disabledCode = 0
  try {
    await session.click({
      observationId: approvalObs.observationId,
      point: { x: 200, y: 200 },
    })
  } catch (error) {
    disabledCode = (error as { code?: number }).code ?? 0
  }
  line('policy disabled code', disabledCode)
  assert(disabledCode === -32011, 'a disabled policy must refuse every action')
  await session.setPolicy({ defaultAppAccess: 'allow' })

  // --- 回合 ---
  const turn = await session.startTurn('probe-turn')
  line('turn.start', turn)
  assert(turn.turnId === 'probe-turn', 'turn.start must echo the id')
  const ended = await session.endTurn()
  line('turn.end', ended)
  assert(ended.wasActive === true, 'turn.end must report the turn was active')
  const endedAgain = await session.endTurn()
  assert(endedAgain.wasActive === false, 'turn.end must be idempotent')

  await session.end()
  line('session.end', 'ok')
  console.log('\nall probes passed')
} finally {
  await session.dispose()
}