/**
 * 11 个 ChatLuna 工具。参数定义见 `doc/02-design/api-surface.md`。
 *
 * 这一层只做两件事：把工具参数翻译成协议调用，把协议结果翻译成模型能读的
 * 内容块。它不持有 helper 进程——生命周期由 `ComputerUseService` 管。
 *
 * 工具合并的依据：ChatLuna 的工具是 `native` 模式直接进上下文的，7 个动作
 * 拆成 7 个工具会让每个都重复「必须带 observationId」「动作后再观察」这些
 * 共性说明，总量反而更大。
 */

import type { ComputerUseService } from './service.js'
import type { MouseButton, Observation, Policy, Receipt, WindowSummary } from './types.js'

/** 审批风险等级，与 ChatLuna 的 `Risk` 取值一致。 */
export type ToolRisk = 'review' | 'dangerous' | 'critical'

/** ChatLuna 的工具 schema 是 JSON Schema 的超集；这里只依赖标准部分。 */
export interface ToolDefinition {
  name: string
  description: string
  /** JSON Schema（ChatLuna 的 `Schema.object` 等价物）。 */
  parameters: Record<string, unknown>
  traits?: Record<string, unknown>
  permission?: { name: string; risk?: ToolRisk }
  handler: (args: Record<string, unknown>, context: ToolContext) => Promise<ToolResult>
}

export interface ToolContext {
  /** 对话回合。切换回合时服务会释放物理状态。 */
  turnId?: string
  /** 中止信号。helper 的 interrupt 与它联动。 */
  signal?: AbortSignal
}

export type ToolResult =
  | { type: 'text'; text: string }
  | { type: 'content'; content: ContentBlock[] }

export type ContentBlock =
  | { type: 'text'; text: string }
  | { type: 'file'; mediaType: string; data: { type: 'data'; data: string } }

const ACTION_VALUES = [
  'click',
  'type',
  'key',
  'scroll',
  'setValue',
  'drag',
  'paste',
] as const

type ActionName = (typeof ACTION_VALUES)[number]

/** 每个动作必须提供的字段。缺哪个就报哪个，不做静默兜底。 */
const REQUIRED_FIELDS: Record<ActionName, readonly string[]> = {
  click: [],
  type: ['text'],
  key: ['key'],
  scroll: [],
  setValue: ['elementId', 'value'],
  drag: ['from', 'to'],
  paste: ['text'],
}

/**
 * 工具定义工厂。`service` 在插件加载时注入，工具本身不感知进程管理。
 */
export function createTools(service: ComputerUseService): ToolDefinition[] {
  return [
    windowsTool(service),
    policyTool(service),
    observeTool(service),
    actTool(service),
    waitTool(service),
    desktopTool(service),
    audioTool(service),
    pointerTool(service),
    overlayTool(service),
    doneTool(service),
  ]
}

// ------------------------------------------------------------------ 1. windows

function windowsTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_windows',
    description:
      'List the applications and windows on this Windows desktop, or launch an application. ' +
      'Use it to pick a target window before touching the desktop. Omit app to only list.',
    parameters: {
      type: 'object',
      properties: {
        app: {
          type: 'string',
          description:
            'Application to launch: executable name, AUMID, or a full .exe path. Omit to only list.',
        },
      },
      additionalProperties: false,
    },
    traits: { effect: 'read', parallel: true },
    permission: { name: 'tool:computer_windows' },
    async handler(args) {
      let launched: string | undefined
      if (typeof args.app === 'string' && args.app.length > 0) {
        const receipt = await service.launchApp(args.app)
        launched = `${receipt.displayName} (${receipt.productName} ${receipt.version ?? '?'}` +
          `${receipt.signer ? `, signed by ${receipt.signer}` : ', unsigned'})`
      }
      const [windows, apps] = await Promise.all([service.listWindows(), service.listApps()])
      return { type: 'text', text: formatWindows(windows, apps, launched) }
    },
  }
}

// ------------------------------------------------------------------ 1.5 policy

/**
 * 访问策略与审批。
 *
 * 背景：动作不是无条件的。helper 在每次动作前做一次策略判定，可能返回
 * `-32012`（需要审批）或 `-32011`（被策略拒绝）。这个工具是这两条路径的出口：
 * 模型先看策略，被要求审批时请用户决定，再由用户侧（或模型代劳）调用
 * `approve` 记一次批准。
 *
 * `approve` 的 `persistent` 只有在策略允许「一直允许」时才生效，否则票据只
 * 覆盖一次调用。这一点在返回值里如实报告，不做静默降级。
 */
function policyTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_policy',
    description:
      'Read or change the computer-use access policy, or approve an application. ' +
      'Actions can be refused with "approval required" (approve then retry) or ' +
      '"not allowed by policy" (changing the policy is the only way through).',
    parameters: {
      type: 'object',
      properties: {
        action: {
          type: 'string',
          enum: ['get', 'approve', 'set'],
          description: 'get reads the policy, approve records one approval, set replaces it.',
        },
        app: {
          type: 'string',
          description: 'Target of "approve": the "app" field from the approval request.',
        },
        persistent: {
          type: 'boolean',
          description: 'For "approve": keep the approval for later calls. Only honored when the policy allows it.',
        },
        policy: {
          type: 'object',
          description:
            'For "set": { enabled, defaultAppAccess: allow|approve|deny, ' +
            'aumids: {allow, deny}, allowBrowserAndComputerUse, allowPersistentApproval, ' +
            'browserUrlPolicy: {default, rules:[{action, host, port, path, scheme}]} }.',
        },
      },
      required: ['action'],
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false },
    permission: { name: 'tool:computer_policy', risk: 'dangerous' },
    async handler(args) {
      const action = args.action
      if (action === 'get') {
        return { type: 'text', text: formatPolicy(await service.getPolicy()) }
      }
      if (action === 'approve') {
        const app = requireString(args, 'app')
        const result = await service.approveApp(app, args.persistent === true)
        if (result.downgraded) {
          return {
            type: 'text',
            text:
              `Approved ${app} for one call. The policy has allowPersistentApproval ` +
              `disabled, so the approval will not carry over.`,
          }
        }
        return {
          type: 'text',
          text: result.persistent
            ? `Approved ${app}. The approval stays until the policy changes.`
            : `Approved ${app} for one call.`,
        }
      }
      if (action !== 'set') {
        throw new Error('"action" must be "get", "approve", or "set"')
      }
      const policy = args.policy
      if (typeof policy !== 'object' || policy === null) {
        throw new Error('"policy" must be an object')
      }
      return {
        type: 'text',
        text: formatPolicy(await service.setPolicy(policy as Policy)),
      }
    },
  }
}

function formatPolicy(state: {
  policy: Policy
  approvals: Record<string, 'persistent' | 'once'>
  turn: { id: string | null; active: boolean }
}): string {
  const policy = state.policy
  const lines: string[] = []
  lines.push(`enabled: ${policy.enabled !== false}`)
  lines.push(`defaultAppAccess: ${policy.defaultAppAccess ?? 'approve'}`)
  const allow = policy.aumids?.allow ?? []
  const deny = policy.aumids?.deny ?? []
  lines.push(`aumids.allow: ${allow.length ? allow.join(', ') : '(none)'}`)
  lines.push(`aumids.deny: ${deny.length ? deny.join(', ') : '(none)'}`)
  lines.push(`allowBrowserAndComputerUse: ${policy.allowBrowserAndComputerUse !== false}`)
  lines.push(`allowPersistentApproval: ${policy.allowPersistentApproval === true}`)
  const urlPolicy = policy.browserUrlPolicy
  if (urlPolicy) {
    const rules = urlPolicy.rules ?? []
    lines.push(
      `browserUrlPolicy: default=${urlPolicy.default ?? 'allow'}, ` +
        `${rules.length} rule(s)` +
        (rules.length
          ? `\n${rules.map((r) => `  ${r.action} ${r.scheme ?? '*'}://${r.host ?? '*'}`).join('\n')}`
          : ''),
    )
  }
  const approvals = Object.entries(state.approvals)
  lines.push(
    `approvals: ${approvals.length ? approvals.map(([id, kind]) => `${id} (${kind})`).join(', ') : '(none)'}`,
  )
  lines.push(`turn: ${state.turn.active ? (state.turn.id ?? 'active') : '(ended)'}`)
  return lines.join('\n')
}

function formatWindows(
  windows: WindowSummary[],
  apps: Array<{ id: string; displayName: string; executable?: string }>,
  launched?: string,
): string {
  const lines: string[] = []
  if (launched) lines.push(`Launched ${launched}.`, '')

  lines.push(`Windows (${windows.length}):`)
  if (windows.length === 0) {
    lines.push('  (none)')
  }
  for (const w of windows) {
    const flags: string[] = []
    if (w.focused) flags.push('focused')
    if (w.minimized) flags.push('minimized')
    const suffix = flags.length > 0 ? ` [${flags.join(', ')}]` : ''
    const title = w.title.length > 0 ? w.title : `(untitled ${w.className ?? 'window'})`
    lines.push(
      `  ${w.windowId}  ${w.app}  ${w.bounds.width}x${w.bounds.height} at ` +
        `(${w.bounds.x},${w.bounds.y})  ${title}${suffix}`,
    )
  }

  if (apps.length > 0) {
    lines.push('', `Installed applications (${apps.length}, launchable by id):`)
    for (const app of apps.slice(0, 40)) {
      lines.push(`  ${app.id}  ${app.displayName}`)
    }
    if (apps.length > 40) {
      lines.push(`  ... and ${apps.length - 40} more`)
    }
  }
  return lines.join('\n')
}

// ------------------------------------------------------------------ 2. observe

function observeTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_observe',
    description:
      'Read a window as an accessibility tree. Every element in the tree carries an id that ' +
      'the next action uses as elementId. The result is only valid until the next action; ' +
      'observe again after acting. Set screenshot when the tree cannot describe the window.',
    parameters: {
      type: 'object',
      properties: {
        windowId: {
          type: 'string',
          description: 'Window identifier from computer_windows.',
        },
        screenshot: {
          type: 'boolean',
          default: false,
          description:
            'Attach a JPEG screenshot. Only needed when the tree is empty or unnamed; ' +
            'screenshots cost a lot of context.',
        },
        includeDocumentText: {
          type: 'boolean',
          default: false,
          description: 'Also read the document text through the accessibility TextPattern.',
        },
        query: {
          type: 'string',
          description: 'Keep only subtrees whose name or role matches this keyword.',
        },
      },
      required: ['windowId'],
      additionalProperties: false,
    },
    traits: { effect: 'read', parallel: false },
    permission: { name: 'tool:computer_observe' },
    async handler(args) {
      const observation = await service.observe({
        windowId: requireString(args, 'windowId'),
        includeTree: true,
        includeScreenshot: args.screenshot === true,
        includeDocumentText: args.includeDocumentText === true,
        query: typeof args.query === 'string' ? args.query : undefined,
      })
      return observeResult(observation)
    },
  }
}

function observeResult(observation: Observation): ToolResult {
  const header: string[] = [
    `observationId: ${observation.observationId}`,
    `window: ${observation.window.app} — ${observation.window.title || '(untitled)'}`,
  ]
  if (observation.truncated) {
    header.push(
      'tree truncated: use the query argument to narrow it, or act on the visible part',
    )
  }
  if (observation.degraded) {
    header.push(`degraded: ${observation.degraded}`)
  }
  if (observation.focusedElement) {
    header.push(
      `focused element: ${observation.focusedElement.role} ${observation.focusedElement.name}`,
    )
  }
  if (observation.selectedText) {
    header.push(`selected text: ${observation.selectedText}`)
  }
  if (observation.selectedElements && observation.selectedElements.length > 0) {
    header.push(
      'selected elements: ' +
        observation.selectedElements.map((e) => `${e.role} ${e.name}`).join(', '),
    )
  }
  if (observation.documentText) {
    // 文档全文单独成段，避免和树混在一起被模型当成树的一部分。
    header.push('', 'document text:', observation.documentText)
  }
  header.push('', 'tree:', observation.tree)

  const shot = observation.screenshots?.[0]
  if (shot) header.push('', `screenshotId: ${shot.id} (${shot.width} × ${shot.height} image pixels)`)
  const text = header.join('\n')
  if (!shot) return { type: 'text', text }

  return {
    type: 'content',
    content: [
      { type: 'text', text },
      {
        type: 'file',
        mediaType: shot.mediaType,
        data: { type: 'data', data: shot.data },
      },
    ],
  }
}

// ------------------------------------------------------------------ 3. act

function actTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_act',
    description:
      'Perform exactly one action on a window. Requires the observationId from the latest ' +
      'computer_observe. Observe again afterwards — the receipt only reports that input was ' +
      'dispatched, not that the action worked.',
    parameters: {
      type: 'object',
      properties: {
        observationId: {
          type: 'string',
          description: 'Identifier returned by computer_observe.',
        },
        action: {
          type: 'string',
          enum: [...ACTION_VALUES],
          description: 'Action to perform.',
        },
        elementId: {
          type: 'string',
          description:
            'Target element id from the tree. Required for setValue; preferred for click and ' +
            'scroll. Mutually exclusive with point.',
        },
        point: pointSchema('For click: a pixel in the returned screenshot. Pass its screenshotId.'),
        text: {
          type: 'string',
          description: 'Text for type and paste.',
        },
        key: {
          type: 'string',
          description: 'Key or chord for key, e.g. "Control+a", "Return", "F5".',
        },
        direction: {
          type: 'string',
          enum: ['up', 'down', 'left', 'right'],
          description: 'Page-wise scroll direction. Ignored when scrollX/scrollY are given.',
        },
        amount: {
          type: 'integer',
          minimum: 1,
          description: 'Scroll amount, in wheel notches. Defaults to 3.',
        },
        scrollX: {
          type: 'number',
          minimum: -100,
          maximum: 100,
          description:
            'Horizontal scroll as a percentage of the scrollable range. Negative scrolls left.',
        },
        scrollY: {
          type: 'number',
          minimum: -100,
          maximum: 100,
          description:
            'Vertical scroll as a percentage of the scrollable range. Negative scrolls up.',
        },
        screenshotId: {
          type: 'string',
          description:
            'Screenshot the coordinates came from. Required to be the id an observation returned; ' +
            'omit for element-based actions.',
        },
        value: {
          type: 'string',
          description: 'Replacement value for setValue.',
        },
        from: pointSchema('Drag start, window-relative physical pixels.'),
        to: pointSchema('Drag end, window-relative physical pixels.'),
        button: {
          type: 'string',
          enum: ['left', 'right', 'middle'],
          default: 'left',
          description: 'Mouse button for click and drag.',
        },
      },
      required: ['observationId', 'action'],
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false, timeout: 30_000 },
    permission: { name: 'tool:computer_act', risk: 'dangerous' },
    async handler(args) {
      const action = requireAction(args)
      for (const field of REQUIRED_FIELDS[action]) {
        if (args[field] === undefined) {
          throw new Error(`computer_act ${action} requires "${field}"`)
        }
      }

      const observationId = requireString(args, 'observationId')
      const elementId = typeof args.elementId === 'string' ? args.elementId : undefined
      const point = readPoint(args.point)

      if (elementId && point) {
        throw new Error('computer_act takes either elementId or point, not both')
      }

      let receipt: Receipt
      switch (action) {
        case 'click':
          if (!elementId && !point) {
            throw new Error('computer_act click requires elementId or point')
          }
          receipt = await service.click({
            observationId,
            elementId,
            point,
            button: readButton(args.button),
            clickCount: typeof args.clickCount === 'number' ? args.clickCount : 1,
            screenshotId: readScreenshotId(args),
          })
          break
        case 'type':
          receipt = await service.typeText({
            observationId,
            text: requireString(args, 'text'),
            elementId,
          })
          break
        case 'key':
          receipt = await service.pressKey({
            observationId,
            key: requireString(args, 'key'),
          })
          break
        case 'scroll': {
          const scrollX = typeof args.scrollX === 'number' ? args.scrollX : undefined
          const scrollY = typeof args.scrollY === 'number' ? args.scrollY : undefined
          if (scrollX === undefined && scrollY === undefined && args.direction === undefined) {
            throw new Error('computer_act scroll requires scrollX/scrollY or direction')
          }
          receipt = await service.scroll({
            observationId,
            direction:
              scrollX === undefined && scrollY === undefined
                ? requireDirection(args)
                : undefined,
            scrollX,
            scrollY,
            amount: typeof args.amount === 'number' ? args.amount : 3,
            elementId,
            screenshotId: readScreenshotId(args),
          })
          break
        }
        case 'setValue':
          receipt = await service.setValue({
            observationId,
            elementId: requireString(args, 'elementId'),
            value: requireString(args, 'value'),
          })
          break
        case 'drag': {
          const from = readPoint(args.from)
          const to = readPoint(args.to)
          if (!from || !to) throw new Error('computer_act drag requires from and to')
          receipt = await service.drag({
            observationId,
            from,
            to,
            button: readButton(args.button),
            screenshotId: readScreenshotId(args),
          })
          break
        }
        case 'paste':
          receipt = await service.paste({
            observationId,
            text: requireString(args, 'text'),
          })
          break
      }

      return { type: 'text', text: formatReceipt(action, receipt) }
    },
  }
}

function formatReceipt(action: string, receipt: Receipt): string {
  const lines = [
    `action: ${action}`,
    `dispatched: ${receipt.dispatched}`,
    `route: ${receipt.route}`,
    `elapsedMs: ${receipt.elapsedMs}`,
  ]
  if (receipt.warning) lines.push(`warning: ${receipt.warning}`)
  if (receipt.dispatched === 'possibly_sent') {
    lines.push(
      '',
      'The input may or may not have reached the window. Observe before doing anything else; ' +
        'retrying here can perform the action twice.',
    )
  }
  lines.push('', 'This is not a success report. Observe the window to see what changed.')
  return lines.join('\n')
}

// ------------------------------------------------------------------ 4. wait

function waitTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_wait',
    description:
      'Wait until the window content stops changing (consecutive identical samples). ' +
      'Use it right after an action that starts loading, before observing again. ' +
      'It does not judge whether the action succeeded.',
    parameters: {
      type: 'object',
      properties: {
        windowId: { type: 'string', description: 'Window identifier from computer_windows.' },
        timeoutMs: {
          type: 'integer',
          minimum: 100,
          default: 5000,
          description: 'Maximum time to wait, default 5 seconds.',
        },
        stableSamples: {
          type: 'integer',
          minimum: 2,
          default: 2,
          description: 'How many consecutive identical samples count as stable.',
        },
      },
      required: ['windowId'],
      additionalProperties: false,
    },
    traits: { effect: 'read', parallel: false, timeout: 15_000 },
    permission: { name: 'tool:computer_wait' },
    async handler(args) {
      const result = await service.waitForStable({
        windowId: requireString(args, 'windowId'),
        timeoutMs: typeof args.timeoutMs === 'number' ? args.timeoutMs : 5000,
        stableSamples: typeof args.stableSamples === 'number' ? args.stableSamples : 2,
      })
      return {
        type: 'text',
        text:
          `stable: ${result.stable}\n` +
          `elapsedMs: ${result.elapsedMs}\n` +
          `samples: ${result.samples}` +
          (result.stable ? '' : '\nThe window was still changing when the timeout expired.'),
      }
    },
  }
}

// ------------------------------------------------------------------ 5. desktop

/**
 * 整桌面截图。
 *
 * 与 `computer_observe` 的区别：那条路径要求先选窗口；全桌面会话不需要——
 * 用于「屏幕上有东西但你说不出在哪个窗口」或者关闭窗口后就消失的情况。
 * 坐标语义与 Sky 的 `windows_desktop` 一致：**屏幕坐标**，不是窗口相对坐标。
 */
function desktopTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_desktop',
    description:
      'Work on the whole desktop rather than one window. Omitting action takes a screenshot. ' +
      'Use it when the target is not inside one known window, or when a tree cannot describe ' +
      'what is on screen. Coordinates are screen coordinates. Any action other than taking a ' +
      'screenshot must pass the screenshotId of a desktop screenshot: without it the helper ' +
      'cannot confirm your coordinates match the current screen.',
    parameters: {
      type: 'object',
      properties: {
        action: {
          type: 'string',
          enum: ['screenshot', 'click', 'move', 'scroll', 'drag', 'drag_start', 'drag_move', 'drag_end', 'type', 'paste', 'key'],
          description:
            'Omit or "screenshot" to capture the desktop. "drag_start"/"drag_move"/"drag_end" hold ' +
            'the mouse button across calls so you can inspect a screenshot mid-drag.',
        },
        maxWidth: {
          type: 'integer',
          minimum: 0,
          default: 1600,
          description: 'Downscale to this width when taking a screenshot; 0 keeps the original.',
        },
        screenshotId: {
          type: 'string',
          description:
            'Pin the coordinates to a specific desktop screenshot. Omit to use the latest one.',
        },
        point: pointSchema('Screen coordinates. Required for click, move, scroll and the drag handle.'),
        path: {
          type: 'array',
          minItems: 2,
          items: pointSchema('One drag waypoint, screen coordinates.'),
          description: 'Drag waypoints; the first is pressed, the last is where the button is released.',
        },
        button: {
          type: 'string',
          enum: ['left', 'right', 'middle', 'l', 'r', 'm'],
          default: 'left',
        },
        clickCount: { type: 'integer', minimum: 1, maximum: 3, default: 1 },
        deltaX: { type: 'integer', description: 'Horizontal wheel units; 120 is one notch.' },
        deltaY: { type: 'integer', description: 'Vertical wheel units; positive scrolls down.' },
        text: { type: 'string', description: 'Text to type or paste. Required for type and paste.' },
        key: {
          type: 'string',
          description: 'Key or `+`-separated chord, e.g. "Return", "Control+a". Required for key.',
        },
      },
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false, timeout: 30_000 },
    permission: { name: 'tool:computer_desktop', risk: 'dangerous' },
    async handler(args) {
      const action = typeof args.action === 'string' ? args.action : 'screenshot'
      if (action.startsWith('drag_')) {
        return runDragHandle(service, action.slice('drag_'.length), args)
      }
      if (action !== 'screenshot') {
        return runDesktopAction(service, action, args)
      }
      const shot = await service.captureDesktop({
        maxWidth: typeof args.maxWidth === 'number' ? args.maxWidth : 1600,
      })
      const geometry =
        shot.originX !== undefined
          ? `\nscreen origin: (${shot.originX}, ${shot.originY})\nimage: ${shot.width}x${shot.height}`
          : ''
      return {
        type: 'content',
        content: [
          {
            type: 'text',
            text:
              `desktop screenshot ${shot.id} (${shot.bytes} bytes, ${shot.mediaType})${geometry}\n` +
              'Pass this id as screenshotId to click, move, scroll or drag.',
          },
          { type: 'file', mediaType: shot.mediaType, data: { type: 'data', data: shot.data } },
        ],
      }
    },
  }
}

/**
 * 桌面级动作。所有路径都要求至少截过一次图——helper 用它确认坐标与当前屏幕
 * 属于同一套坐标系，并检查点是否落在那张截图覆盖的区域内。
 */
async function runDesktopAction(
  service: ComputerUseService,
  action: string,
  args: Record<string, unknown>,
): Promise<ToolResult> {
  const screenshotId = typeof args.screenshotId === 'string' ? args.screenshotId : undefined
  const button = readButton(args.button)
  const clickCount = typeof args.clickCount === 'number' ? args.clickCount : 1

  if (action === 'drag') {
    const path = readPointPath(args.path)
    if (!path) throw new Error('desktop drag requires "path": [{x, y}, {x, y}, ...]')
    const receipt = await service.desktopDrag({ path, screenshotId, button })
    return {
      type: 'text',
      text: `action: drag\ndispatched: ${receipt.dispatched}\npoints: ${path.length}`,
    }
  }

  if (action === 'type') {
    const text = requireString(args, 'text')
    return { type: 'text', text: `action: type\ndispatched: ${(await service.desktopTypeText({ text })).dispatched}` }
  }
  if (action === 'paste') {
    const text = requireString(args, 'text')
    const receipt = await service.desktopPaste({ text })
    return { type: 'text', text: `action: paste\ndispatched: ${receipt.dispatched}` }
  }
  if (action === 'key') {
    const receipt = await service.desktopPressKey({ key: requireString(args, 'key') })
    return { type: 'text', text: `action: key\ndispatched: ${receipt.dispatched}` }
  }

  const point = readPoint(args.point)
  if (!point) throw new Error(`desktop ${action} requires "point"`)

  if (action === 'click') {
    const receipt = await service.desktopClick({ point, screenshotId, button, clickCount })
    return { type: 'text', text: `action: click\ndispatched: ${receipt.dispatched}` }
  }
  if (action === 'move') {
    const receipt = await service.desktopMove({ point, screenshotId, button })
    return { type: 'text', text: `action: move\ndispatched: ${receipt.dispatched}` }
  }
  if (action === 'scroll') {
    const receipt = await service.desktopScroll({
      point,
      screenshotId,
      deltaX: typeof args.deltaX === 'number' ? args.deltaX : undefined,
      deltaY: typeof args.deltaY === 'number' ? args.deltaY : undefined,
    })
    return { type: 'text', text: `action: scroll\ndispatched: ${receipt.dispatched}` }
  }
  throw new Error('"action" must be one of: screenshot, click, move, scroll, drag, type, paste, key')
}

/**
 * 拖拽句柄：`start` → 若干次 `move` → `end`。
 *
 * 与一次 `drag` 的唯一区别是中间可以截图。状态保存在 helper 的鼠标键上，
 * 这里只在客户端记录「当前处于哪一步」。
 */
async function runDragHandle(
  service: ComputerUseService,
  op: string,
  args: Record<string, unknown>,
): Promise<ToolResult> {
  const button = readButton(args.button)
  const point = readPoint(args.point)
  if (!point) throw new Error(`desktop_drag_handle "${op}" requires "point"`)
  const screenshotId = typeof args.screenshotId === 'string' ? args.screenshotId : undefined

  if (op === 'start') {
    const receipt = await service.desktopMouseDown({ point, screenshotId, button })
    return { type: 'text', text: `drag: start\ndispatched: ${receipt.dispatched}\nTake a screenshot if you need to check the position before releasing.` }
  }
  if (op === 'move') {
    const receipt = await service.desktopMove({ point, screenshotId, button })
    return { type: 'text', text: `drag: move\ndispatched: ${receipt.dispatched}` }
  }
  const receipt = await service.desktopMouseUp({ button })
  return { type: 'text', text: `drag: end\ndispatched: ${receipt.dispatched}` }
}

// ------------------------------------------------------------------ 6. audio

/**
 * 录制系统音频。
 *
 * 录的是机器上所有正在播放的声音（WASAPI loopback），不是某个应用的。
 * 时长上限硬性限制在 300 秒，避免模型一次性拿到几分钟的 WAV。
 */
function audioTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_audio',
    description:
      'Record the system audio output (everything the machine is playing) and return a WAV ' +
      'file. Recording runs in the background while you take other actions.',
    parameters: {
      type: 'object',
      properties: {
        action: {
          type: 'string',
          enum: ['start', 'stop'],
          description: 'start begins recording, stop finishes and returns the audio.',
        },
        maxDurationMs: {
          type: 'integer',
          minimum: 1,
          maximum: 300000,
          default: 60000,
          description: 'Upper bound for the recording, default 60 seconds.',
        },
      },
      required: ['action'],
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false, timeout: 320_000 },
    permission: { name: 'tool:computer_audio', risk: 'dangerous' },
    async handler(args) {
      const action = args.action
      if (action === 'start') {
        const result = await service.startAudioRecording({
          maxDurationMs:
            typeof args.maxDurationMs === 'number' ? args.maxDurationMs : undefined,
        })
        return {
          type: 'text',
          text:
            `Recording started (limit ${result.maxDurationMs} ms). ` +
            'It keeps running while you do other things; call computer_audio with ' +
            'action "stop" to get the WAV.',
        }
      }
      if (action !== 'stop') {
        throw new Error('"action" must be "start" or "stop"')
      }
      const audio = await service.stopAudioRecording()
      const note = audio.silent
        ? '\nNothing was playing during the recording, so the WAV has no audio samples.'
        : ''
      return {
        type: 'content',
        content: [
          {
            type: 'text',
            text:
              `recorded ${(audio.elapsedMs / 1000).toFixed(2)}s, ` +
              `${audio.bytes} bytes (${audio.mediaType})${note}`,
          },
          { type: 'file', mediaType: audio.mediaType, data: { type: 'data', data: audio.data } },
        ],
      }
    },
  }
}

// ------------------------------------------------------------------ 6. pointer

/**
 * 系统光标抑制。
 *
 * 桌宠自己画指针时，系统指针还在屏幕上，用户会看到两个指针。抑制后系统指针
 * 变成完全透明的光标，屏幕上只剩展示层画的那一个。复原从当前活动的 Windows
 * 光标方案重新加载，一次调用恢复全部。
 *
 * 抑制由 helper 的专职子进程持有：helper 崩溃时子进程立刻复原。
 */
function pointerTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_pointer',
    description:
      'Hide or restore the Windows system cursor. Use "hide" while presenting your own pointer ' +
      'so the screen shows only one; use "restore" when the session ends.',
    parameters: {
      type: 'object',
      properties: {
        action: {
          type: 'string',
          enum: ['hide', 'restore'],
          description: 'hide suppresses the system cursor, restore brings it back.',
        },
      },
      required: ['action'],
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false, timeout: 15_000 },
    permission: { name: 'tool:computer_pointer' },
    async handler(args) {
      const action = args.action
      if (action === 'hide') {
        const result = await service.suppressSystemCursor()
        return { type: 'text', text: `System cursor hidden (manager pid ${result.childPid}).` }
      }
      if (action !== 'restore') {
        throw new Error('"action" must be "hide" or "restore"')
      }
      await service.restoreSystemCursor()
      return { type: 'text', text: 'System cursor restored.' }
    },
  }
}

// ------------------------------------------------------------------ 7. overlay

/**
 * 自绘覆盖层。
 *
 * 背景：Windows 只有一个系统光标，隐藏它之后屏幕上需要一个替代品。这个工具
 * 控制那个替代品：隐身时系统光标消失，屏幕只剩覆盖层画的那一个。
 *
 * 覆盖层是独立进程。它挂掉不影响动作执行，只影响可见性。
 */
function overlayTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_overlay',
    description:
      'Control the on-screen overlay that draws the agent pointer and a status bar. ' +
      'Start it before acting so the user can see what is happening; stop it when done.',
    parameters: {
      type: 'object',
      properties: {
        action: {
          type: 'string',
          enum: ['start', 'stop', 'cursor', 'pill'],
          description:
            'start launches the overlay for the whole desktop; stop closes it; ' +
            'cursor moves the drawn pointer; pill sets the status bar text.',
        },
        x: { type: 'integer', description: 'Screen x for action "cursor".' },
        y: { type: 'integer', description: 'Screen y for action "cursor".' },
        pressed: { type: 'boolean', description: 'Draw the pointer pressed.' },
        pulse: { type: 'boolean', description: 'Draw a click ripple.' },
        text: {
          type: 'string',
          description: 'Status bar text for action "pill". Omit to hide the bar.',
        },
      },
      required: ['action'],
      additionalProperties: false,
    },
    traits: { effect: 'write', parallel: false, timeout: 20_000 },
    permission: { name: 'tool:computer_overlay' },
    async handler(args) {
      const action = args.action
      if (action === 'start') {
        const result = await service.startOverlay()
        const b = result.bounds
        return {
          type: 'text',
          text: `Overlay started (pid ${result.pid}) over ${b.width}x${b.height} at (${b.x}, ${b.y}).`,
        }
      }
      if (action === 'stop') {
        await service.stopOverlay()
        return { type: 'text', text: 'Overlay stopped.' }
      }
      if (action === 'cursor') {
        const point = readPoint(args)
        if (!point) {
          // 没给坐标时只报告状态，不猜位置。
          return { type: 'text', text: 'Overlay cursor not moved: x and y are required.' }
        }
        const result = await service.overlayCursor({
          x: point.x,
          y: point.y,
          pressed: args.pressed === true,
          pulse: args.pulse === true,
        })
        return {
          type: 'text',
          text: result.overlay
            ? `Overlay cursor at (${result.x}, ${result.y}).`
            : 'Overlay is not running.',
        }
      }
      if (action === 'pill') {
        const text = typeof args.text === 'string' ? args.text : undefined
        const result = await service.overlayPill({ text })
        return {
          type: 'text',
          text: result.overlay
            ? result.visible
              ? `Status bar: ${text}`
              : 'Status bar hidden.'
            : 'Overlay is not running.',
        }
      }
      throw new Error('"action" must be one of: start, stop, cursor, pill')
    },
  }
}

// ------------------------------------------------------------------ 8. done

function doneTool(service: ComputerUseService): ToolDefinition {
  return {
    name: 'computer_done',
    description:
      'Finish this computer-use task. Releases any mouse button left pressed and cancels an ' +
      'in-progress drag. Call it when the task is complete.',
    parameters: { type: 'object', properties: {}, additionalProperties: false },
    traits: { effect: 'write', parallel: false },
    permission: { name: 'tool:computer_done' },
    async handler() {
      // 先关覆盖层、复原系统光标，再释放按钮：拖拽中途退出时，
      // 用户要先看到真光标。
      await service.stopOverlay().catch(() => undefined)
      await service.restoreSystemCursor().catch(() => undefined)
      await service.release()
      return { type: 'text', text: 'Computer-use session released.' }
    },
  }
}

// ------------------------------------------------------------------ helpers

function pointSchema(description: string): Record<string, unknown> {
  return {
    type: 'object',
    properties: {
      x: { type: 'integer', minimum: 0 },
      y: { type: 'integer', minimum: 0 },
    },
    required: ['x', 'y'],
    description,
  }
}

function requireString(args: Record<string, unknown>, key: string): string {
  const value = args[key]
  if (typeof value !== 'string') throw new Error(`"${key}" must be a string`)
  return value
}

function requireAction(args: Record<string, unknown>): ActionName {
  const value = args.action
  if (typeof value !== 'string' || !(ACTION_VALUES as readonly string[]).includes(value)) {
    throw new Error(`"action" must be one of: ${ACTION_VALUES.join(', ')}`)
  }
  return value as ActionName
}

function requireDirection(args: Record<string, unknown>): 'up' | 'down' | 'left' | 'right' {
  const value = args.direction
  if (value !== 'up' && value !== 'down' && value !== 'left' && value !== 'right') {
    throw new Error('"direction" must be one of: up, down, left, right')
  }
  return value
}

function readPoint(value: unknown): { x: number; y: number } | undefined {
  if (value === undefined || value === null) return undefined
  if (typeof value !== 'object') throw new Error('point must be an object with x and y')
  const { x, y } = value as { x?: unknown; y?: unknown }
  if (typeof x !== 'number' || typeof y !== 'number') {
    throw new Error('point must have numeric x and y')
  }
  return { x, y }
}

function readScreenshotId(args: Record<string, unknown>): string | undefined {
  const value = args.screenshotId
  if (value === undefined) return undefined
  if (typeof value !== 'string') throw new Error('"screenshotId" must be a string')
  return value
}

function readButton(value: unknown): MouseButton {
  if (value === undefined) return 'left'
  if (
    value === 'left' || value === 'right' || value === 'middle' ||
    value === 'l' || value === 'r' || value === 'm'
  ) {
    return value
  }
  throw new Error('"button" must be one of: left, right, middle, l, r, m')
}

/** `path: [{x, y}, ...]`。少于两个点的拖拽没有意义，在这里就拒绝。 */
function readPointPath(value: unknown): Array<{ x: number; y: number }> | undefined {
  if (value === undefined || value === null) return undefined
  if (!Array.isArray(value)) throw new Error('"path" must be an array of {x, y}')
  const points = value.map((entry) => {
    const point = readPoint(entry)
    if (!point) throw new Error('each "path" entry must have numeric x and y')
    return point
  })
  if (points.length < 2) throw new Error('"path" requires at least two points')
  return points
}
