import type {} from '@chatluna/agent'
import { Schema as ToolSchema } from '@chatluna/schema'
import { defineTool } from '@chatluna/tool'
import type { Context } from 'cordis'
import Schema from 'schemastery'

import type { DispatchEvent } from '../types.js'
import { DesktopCell, type ChatlunaConfig } from './desktop-cell.js'
import { DesktopTurns } from './turns.js'

export const name = 'lunacua-chatluna'
export const inject = ['tools', 'permissions'] as const

declare module 'cordis' {
  interface Events {
    'lunacua/dispatch'(event: DispatchEvent): void
  }
}

export type { ChatlunaConfig }

export const Config: Schema<ChatlunaConfig> = Schema.object({
  binaryPath: Schema.string().description('本机 lunacua-helper 可执行文件的路径。'),
  enableWrites: Schema.boolean().default(true).description('允许激活窗口及向桌面发送输入。'),
  requestTimeoutMs: Schema.natural().description('单次 helper 协议请求的超时，单位毫秒。'),
})

type CellResult = Awaited<ReturnType<DesktopCell['run']>>

export function apply(ctx: Context, config: ChatlunaConfig = {}) {
  const appPermission = 'computer:application'
  ctx.permissions.define(appPermission, {
    description: '允许本次 Computer Use 操作访问指定应用。', ask: 3, grant: 4,
  })
  const report = (error: unknown) => ctx.logger.warn('Desktop cleanup failed: %s', error)
  const turns = new DesktopTurns(
    (key, signal, onExpired) => DesktopCell.open({
      ...config,
      onExpired,
      onDispatch: event => ctx.emit('lunacua/dispatch', event),
    }, key, signal),
    report,
  )

  ctx.on('agent/before-turn', ({ agent, turn, signal }) => turns.begin(agent, `${agent.id}:${turn}`, signal))
  ctx.on('agent/turn-failed', ({ agent, turn }) => turns.end(agent, `${agent.id}:${turn}`))
  ctx.on('chatluna/agent-turn', ({ agent }) => { turns.end(agent)?.catch(report) })
  ctx.on('chatluna/session-end', ({ agent }) => turns.end(agent))
  ctx.effect(() => () => turns.dispose(), 'lunacua:dispose')

  const traits = { effect: 'exec', parallel: false, background: false, cancel: 'settle' } as const
  ctx.tools.define(defineTool({
    name: 'computer_run',
    description: [
      'Run JavaScript on the local desktop. Top-level variables persist across calls within this agent turn.',
      'Start with var wins = await computer.windows(); show(wins). Select a window from that result.',
      'To open a desktop shortcut through the UI: await computer.showDesktop(); var desk = await computer.desktop(); show(desk.icons). Then show(await desk.open(id)) with the exact observed icon id; open double-clicks the icon.',
      'If the receipt has availableWindowId, match that ID in computer.windows() and explicitly activate that window before observing it. Do not repeat the launch.',
      'To launch through an app panel, inspect its tree or screenshot, then view.click({element:id,expectApp:name}) or use {x,y,expectApp:name} with the exact installed app name. Use clickCount:2 for double-click. Read the receipt and enumerate windows again; handoffWindowId identifies the verified foreground.',
      'When asked only to open an app, stop once the requested UI path and resulting foreground are verified. Do not inspect the app contents or use shell commands for a UI-only task.',
      'Save it as win. Use await win.activate(); var view = await win.observe({tree:true,screenshot:true}); show(view).',
      'show() returns text and screenshots to your next model step. Inspect them before choosing a target.',
      'Click with view.click({element:id}) from the tree or view.click({x,y}) in screenshot pixels.',
      'Observe with tree:true and inspect view.keyboard.element before view.press(key) (e.g. Tab, End, Ctrl+A).',
      'Use view.type(text) only when view.keyboard.canType is true; send 1–256 printable characters and use press for control keys.',
      'Use view.scroll({x,y,deltaX,deltaY}) in wheel notches or view.drag([{x,y},...]) in screenshot pixels.',
      'Observe again after every action. If the dispatch is uncertain, read back the result before deciding whether further input is needed.',
    ].join(' '),
    args: ToolSchema.args({ code: ToolSchema.string().required().description('JavaScript desktop cell') }),
    traits,
    permission: () => ({ name: 'tool:computer_run', risk: 'dangerous' }),
    run: ({ code }, call) => turns.run(call, code, signal => async (request, method, target) => {
      const result = await ctx.permissions.authorizeTool({
        name: appPermission, tool: 'computer_run',
        target: { app: request.app, displayName: request.displayName, method, target, riskLevel: request.riskLevel },
        // Native policy requested an explicit approval. Critical questions are human-only and never remembered.
        risk: 'critical', ask: true,
        reason: `允许对 ${request.displayName} 执行本次 ${method} 操作？`,
        actor: call.actor, speakers: call.speakers ?? [], location: call.location, routeId: call.routeId,
        agent: call.agent, turn: call.turn, origin: call.origin, signal,
      })
      if (!result.ok) throw new Error(`application approval denied: ${result.reason}`)
    }),
    render: {
      result: (_args, value) => ({ kind: 'generic', content: (value as CellResult).content }),
    },
  }))
}
