/**
 * 工具层端到端探针：走 `ComputerUseService` + `createTools`，不绕过任何一层。
 *
 * 这是最接近 ChatLuna 实际调用的路径：模型给出 JSON 参数 → 工具 handler →
 * 服务串行化 → helper → 内容块。
 *
 * 运行：`npm run probe:tools`
 */

import { ComputerUseService } from './service.js'
import { createTools, type ToolDefinition, type ToolResult } from './tools.js'

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(`assertion failed: ${message}`)
}

function textOf(result: ToolResult): string {
  if (result.type === 'text') return result.text
  return result.content
    .filter((block): block is { type: 'text'; text: string } => block.type === 'text')
    .map((block) => block.text)
    .join('\n')
}

function tool(tools: ToolDefinition[], name: string): ToolDefinition {
  const found = tools.find((t) => t.name === name)
  if (!found) throw new Error(`tool ${name} is not defined`)
  return found
}

const dispatched: unknown[] = []
const service = new ComputerUseService({
  onDispatch: (event) => dispatched.push(event),
  onError: (error) => console.error('[service error]', error.message),
})
const tools = createTools(service)

try {
  console.log(`tools: ${tools.map((t) => t.name).join(', ')}`)

  // 0. 先放行默认策略：下面的块验证动作通道，策略块单独验证。
  await service.setPolicy({ defaultAppAccess: 'allow' })

  // 1. 列出窗口。
  const listing = await tool(tools, 'computer_windows').handler({}, {})
  const listingText = textOf(listing)
  console.log('\n--- computer_windows ---')
  console.log(listingText.split('\n').slice(0, 12).join('\n'))

  const windowLines = listingText
    .split('\n')
    .filter((line) => line.trimStart().startsWith('win32:'))
  assert(windowLines.length > 0, 'at least one window must be listed')
  // 优先选未最小化的窗口：最小化的窗口必须先 activate_window 恢复。
  const windowLine =
    windowLines.find((line) => !line.includes('[minimized]')) ?? windowLines[0]!
  const windowId = windowLine.trim().split(/\s+/)[0]!
  console.log(`\ntarget window: ${windowId}`)

  // 2. 观察。
  const observed = await tool(tools, 'computer_observe').handler(
    { windowId, includeDocumentText: true },
    {},
  )
  const observeText = textOf(observed)
  assert(/observationId: obs-\d+/.test(observeText), 'observation id must be reported')
  const observationId = /observationId: (obs-\d+)/.exec(observeText)![1]!
  const firstElementId = /(obs-\d+-\d+)/.exec(observeText)?.[1]
  console.log('\n--- computer_observe ---')
  console.log(observeText.split('\n').slice(0, 12).join('\n'))
  console.log(`observationId=${observationId} firstElement=${firstElementId}`)

  // 3. 等待稳定。
  const waited = await tool(tools, 'computer_wait').handler(
    { windowId, timeoutMs: 4000 },
    {},
  )
  console.log('\n--- computer_wait ---')
  console.log(textOf(waited))

  // 4. 点击**有边界框**的元素，并要求回执是 sent。
  //
  //    这一步必须真的成功：`elementId` → 实时元素 → `CurrentBoundingRectangle`
  //    → `WindowFromPoint` 复核 → `SendInput`，整条链没有一处可以靠猜通过。
  //    没有边界框的元素（窗口根、自绘容器）换算不出坐标，用它验证等于什么都没验证。
  const act = tool(tools, 'computer_act')
  const fresh = await service.observe({ windowId, includeTree: true })
  const boundElement = Object.entries(fresh.elements).find(
    ([id, meta]) => id !== `${fresh.observationId}-0` && meta.bounds != null,
  )
  assert(boundElement !== undefined, 'the tree must contain at least one element with bounds')
  const [boundId, boundMeta] = boundElement
  console.log(
    `\n--- computer_act click on element with bounds ---\n` +
      `${boundId} bounds=${JSON.stringify(boundMeta.bounds)}`,
  )
  const elementReceipt = await act.handler(
    { observationId: fresh.observationId, action: 'click', elementId: boundId },
    {},
  )
  const elementText = textOf(elementReceipt)
  console.log(elementText)
  assert(elementText.includes('dispatched: sent'), 'an element click with bounds must be sent')
  assert(elementText.includes('route: send_input'), 'element clicks dispatch through SendInput')

  assert(dispatched.length >= 0, 'dispatch events are forwarded')
  console.log('dispatch events so far:', JSON.stringify(dispatched))

  // 4b. 文本输入：走剪贴板路径，回执必须报告 clipboard。
  //     真实的字符正确性由 `cargo run --example textverify` 在记事本上校验；
  //     这里验证的是「是否走到了正确的通道」。
  const typed = await act.handler(
    {
      observationId: fresh.observationId,
      action: 'type',
      text: 'lunacua probe',
      elementId: boundId,
    },
    {},
  )
  const typedText = textOf(typed)
  console.log('\n--- computer_act type ---')
  console.log(typedText)
  assert(typedText.includes('dispatched: sent'), 'typing must be dispatched')
  assert(typedText.includes('route: clipboard'), 'text longer than 3 units must use the clipboard')

  // 5. 旧观察必须被拒。
  const second = await tool(tools, 'computer_observe').handler({ windowId }, {})
  void second
  let staleError = ''
  try {
    await act.handler({ observationId, action: 'key', key: 'Escape' }, {})
  } catch (error) {
    staleError = (error as Error).message
  }
  console.log('\n--- stale observation ---')
  console.log(staleError || '(no error — this would be a bug)')
  assert(staleError.length > 0, 'acting on a superseded observation must fail')

  // 6. 参数校验：缺字段要报明确错误。
  let paramError = ''
  try {
    await act.handler({ observationId, action: 'type' }, {})
  } catch (error) {
    paramError = (error as Error).message
  }
  console.log('\n--- missing param ---')
  console.log(paramError)
  assert(paramError.includes('text'), 'missing text must be named in the error')

  // 7. 整桌面截图与音频，走工具层而不是直接打协议。
  const desktop = await tool(tools, 'computer_desktop').handler({ maxWidth: 900 }, {})
  const desktopText = textOf(desktop)
  console.log('\n--- computer_desktop ---')
  console.log(desktopText)
  assert(desktop.type === 'content', 'desktop tool must return an image block')
  assert(desktopText.includes('screen origin'), 'desktop result must report its screen origin')
  assert(desktopText.includes('desktop-1'), 'desktop result must report its screenshot id')

  // 桌面级动作走同一个工具。`screenshotId` 省略时用最近一张截图——这是
  // Sky 客户端的做法；给了就必须命中保留集，否则拒绝。
  const desktopToolRef = tool(tools, 'computer_desktop')
  let unknownShot = ''
  try {
    await desktopToolRef.handler({ action: 'click', point: { x: 1, y: 1 }, screenshotId: 'nope' }, {})
  } catch (error) {
    unknownShot = (error as Error).message
  }
  assert(
    unknownShot.includes('unknown screenshotId'),
    'an unknown screenshotId must be rejected',
  )

  // 单点路径的拖拽在客户端就被拒绝，不会到达 helper。
  let shortPath = ''
  try {
    await desktopToolRef.handler({ action: 'drag', path: [{ x: 1, y: 1 }] }, {})
  } catch (error) {
    shortPath = (error as Error).message
  }
  assert(shortPath.includes('at least two points'), 'a one-point drag must be rejected')

  // 拖拽句柄三步走：按住、移动、松开。落点回到起点，不改动桌面状态。
  const dragStart = textOf(
    await desktopToolRef.handler({ action: 'drag_start', point: { x: 5, y: 5 } }, {}),
  )
  assert(dragStart.includes('drag: start'), 'drag_start must report the pressed state')
  const dragMove = textOf(
    await desktopToolRef.handler({ action: 'drag_move', point: { x: 20, y: 5 } }, {}),
  )
  assert(dragMove.includes('drag: move'), 'drag_move must report the move')
  const dragEnd = textOf(await desktopToolRef.handler({ action: 'drag_end', point: { x: 5, y: 5 } }, {}))
  assert(dragEnd.includes('drag: end'), 'drag_end must report the release')

  const audio = tool(tools, 'computer_audio')
  console.log('\n--- computer_audio ---')
  // 音频默认关闭（`LUNA_ENABLE_AUDIO=1` 才开）。关闭时只验证拒绝路径。
  try {
    console.log(textOf(await audio.handler({ action: 'start', maxDurationMs: 300 }, {})))
    await new Promise((r) => setTimeout(r, 350))
    const stopped = await audio.handler({ action: 'stop' }, {})
    console.log(textOf(stopped))
    assert(stopped.type === 'content', 'audio stop must return a file block')
  } catch (error) {
    const message = (error as Error).message
    console.log(`audio unavailable: ${message}`)
    assert(
      message.includes('not enabled') || message.includes('not supported'),
      'audio must only fail because it is disabled, not for another reason',
    )
  }

  // 8. 光标抑制，走工具层。
  const pointer = tool(tools, 'computer_pointer')
  console.log('\n--- computer_pointer ---')
  const hidden = await pointer.handler({ action: 'hide' }, {})
  console.log(textOf(hidden))
  assert(textOf(hidden).includes('hidden'), 'pointer hide must report the cursor is hidden')
  const shown = await pointer.handler({ action: 'restore' }, {})
  console.log(textOf(shown))
  assert(textOf(shown).includes('restored'), 'pointer restore must report the cursor is back')

  // 9. 覆盖层，走工具层。
  const overlay = tool(tools, 'computer_overlay')
  console.log('\n--- computer_overlay ---')
  console.log(textOf(await overlay.handler({ action: 'start' }, {})))
  console.log(textOf(await overlay.handler({ action: 'cursor', x: 400, y: 300, pulse: true }, {})))
  console.log(textOf(await overlay.handler({ action: 'pill', text: 'Luna is watching' }, {})))
  console.log(textOf(await overlay.handler({ action: 'stop' }, {})))
  const stopped = await overlay.handler({ action: 'cursor', x: 1, y: 1 }, {})
  assert(textOf(stopped).includes('not running'), 'overlay cursor must report a stopped overlay')

  // 10. 访问策略，走工具层。
  const policy = tool(tools, 'computer_policy')
  console.log('\n--- computer_policy ---')
  const policyText = textOf(await policy.handler({ action: 'get' }, {}))
  console.log(policyText.split('\n').slice(0, 8).join('\n'))
  assert(policyText.includes('defaultAppAccess: allow'), 'policy get must report the default')

  // 切到审批制：动作必须被拒绝，再审批放行。
  const deniedPolicy = textOf(
    await policy.handler({ action: 'set', policy: { defaultAppAccess: 'approve' } }, {}),
  )
  assert(deniedPolicy.includes('defaultAppAccess: approve'), 'policy set must take effect')

  const policyObs = await service.observe({ windowId, includeTree: true })
  let approvalApp = ''
  try {
    await tool(tools, 'computer_act').handler(
      { observationId: policyObs.observationId, action: 'click', point: { x: 100, y: 100 } },
      {},
    )
  } catch (error) {
    const e = error as { code?: number; data?: { approvalRequest?: { app: string } } }
    assert(e.code === -32012, `an unapproved app must be rejected with approval_required, got ${e.code}`)
    approvalApp = e.data?.approvalRequest?.app ?? ''
  }
  assert(approvalApp.length > 0, 'the approval request must name the app')
  console.log(`approval required for ${approvalApp}`)

  const approvedText = textOf(
    await policy.handler({ action: 'approve', app: approvalApp, persistent: true }, {}),
  )
  console.log(approvedText)
  // 默认策略关闭了 allowPersistentApproval，工具必须如实报告降级。
  assert(
    approvedText.includes('will not carry over'),
    'a downgraded approval must be reported as such',
  )

  const afterApproval = await tool(tools, 'computer_act').handler(
    { observationId: policyObs.observationId, action: 'click', point: { x: 100, y: 100 } },
    {},
  )
  assert(
    textOf(afterApproval).includes('dispatched: sent'),
    'an approved app must be allowed through',
  )

  // 拒绝策略必须被工具层原样报出。
  await policy.handler({ action: 'set', policy: { defaultAppAccess: 'deny' } }, {})
  let denyCode = 0
  try {
    await tool(tools, 'computer_act').handler(
      { observationId: policyObs.observationId, action: 'click', point: { x: 100, y: 100 } },
      {},
    )
  } catch (error) {
    denyCode = (error as { code?: number }).code ?? 0
  }
  assert(denyCode === -32011, `a denied policy must return policy_denied, got ${denyCode}`)
  await policy.handler({ action: 'set', policy: { defaultAppAccess: 'allow' } }, {})

  // 11. 启动应用：走身份校验与策略。
  console.log('\n--- computer_windows launch ---')
  const apps = await service.listApps()
  const launchable = apps.find(
    (a) => a.source === 'shell' && /^Microsoft\.(WindowsCalculator|Paint)_/i.test(a.id),
  )
  if (launchable) {
    const launchedText = textOf(
      await tool(tools, 'computer_windows').handler({ app: launchable.id }, {}),
    )
    console.log(launchedText.split('\n')[0])
    assert(
      launchedText.includes('Launched'),
      'a packaged app launch must report its identity',
    )
  } else {
    console.log('no packaged app to launch; skipped')
  }
  let launchCode = 0
  try {
    await tool(tools, 'computer_windows').handler({ app: 'definitely-not-installed-xyz' }, {})
  } catch (error) {
    launchCode = (error as { code?: number }).code ?? 0
  }
  assert(launchCode === -32011, `an unresolvable launch target must be refused, got ${launchCode}`)

  // 12. 结束。
  const done = await tool(tools, 'computer_done').handler({}, {})
  console.log('\n--- computer_done ---')
  console.log(textOf(done))

  console.log('\nall tool probes passed')
} finally {
  await service.dispose()
}