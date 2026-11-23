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
  const report = (error: unknown) => ctx.logger.warn('Desktop cleanup failed: %s', error)
  const turns = new DesktopTurns(
    (key, signal, onStop) => DesktopCell.open({
      ...config,
      onStop,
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
      'Run JavaScript for local computer interaction. Bindings persist across calls in this turn. Use nodeRepl.write(value) for text output.',
      'Windows full desktop (desktop): use screenshots, keyboard and pointer input. The host provides the client; reuse it across calls. Before acting, inspect the current desktop: var screen=async()=>{const [s]=await desktop.get_screenshot();await nodeRepl.emitImage(s.data_url)}; await screen().',
      'Coordinates are pixels relative to the latest screenshot, which combines the visible monitors. Take a new screenshot after a display layout change. Input goes to the current focus. If the application is still updating, inspect the visible result before continuing.',
      'Use desktop.click({x,y,click_count:2}) for a double-click (omit click_count for a single click), desktop.move({x,y}) for hover, and desktop.scroll({x,y,delta_x,delta_y}) to scroll (120 per notch). The cursor stays where you move it. Await each action.',
      'Use desktop.drag({path}) for a stroke through screenshot pixels. To inspect during a drag, use var h=desktop.drag_handle(); await h.start({x,y}); await h.move_to({x,y}); await h.end() when finished.',
      'Use desktop.press_key({key}) for a key or a plus-separated chord, desktop.type_text({text}) to type, and desktop.paste({text}) to paste via the clipboard. Close the desktop client with await desktop.close() when finished. On physical Escape, a closed session or failed cleanup, stop and report it.',
      'Window mode (computer.windows): for window-specific interaction, select a window from await computer.windows(). Activate a background target with await win.activate(). Inspect it with var view=await win.observe(); show(view). Use {tree:true,screenshot:false} for tree only.',
      'Act on a pixel from the displayed window screenshot or an element ID from its tree. For example: await view.click({x,y}); view=await win.observe(); show(view). Refresh the view after actions that change the UI. Use view.scroll({x,y,deltaX,deltaY}) in wheel notches or view.drag([{x,y},...]) in window screenshot pixels.',
      'For window keyboard input, observe with {tree:true} and inspect view.keyboard.element before view.press(key). Use view.type(text) when view.keyboard.canType is true (1–256 printable characters; use press for control keys).',
      'To launch from a window, use var r=await view.click({x,y,clickCount:2,expectApp:name}); expectApp is the destination app, optional if unknown. A verified handoff confirms a launch. To continue, find the focused window matching r.handoffWindowId in await computer.windows() and observe it. If the handoff is unconfirmed, inspect the window list; activate a background candidate explicitly before input. Read back uncertain input instead of repeating it.',
    ].join('\n'),
    args: ToolSchema.args({ code: ToolSchema.string().required().description('JavaScript desktop cell') }),
    traits,
    permission: () => ({ name: 'tool:computer_run', risk: 'dangerous' }),
    run: ({ code }, call) => turns.run(call, code),
    render: {
      result: (_args, value) => ({ kind: 'generic', content: (value as CellResult).content }),
    },
  }))
}
