import type {} from '@chatluna/agent'
import { Schema as ToolSchema } from '@chatluna/schema'
import { defineTool } from '@chatluna/tool'
import type { Context } from 'cordis'
import Schema from 'schemastery'

import type { DispatchEvent } from '../types.js'
import { DesktopCell, type ChatlunaConfig } from './desktop-cell.js'
import { DesktopTurns } from './turns.js'

export const name = 'lunacua-chatluna'
export const inject = ['tools'] as const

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
    run: ({ code }, call) => turns.run(call, code),
    render: {
      result: (_args, value) => ({ kind: 'generic', content: (value as CellResult).content }),
    },
  }))
}
