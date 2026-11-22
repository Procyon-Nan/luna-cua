/**
 * Cordis 插件入口：把 luna-cua 的 computer use 能力注册成 ChatLuna 工具。
 *
 * 形态与 `@lunacua/core` 分开：这里只有「定义哪 10 个工具、给它们什么生命周期」
 * 这一层，进程管理与协议都在 core 里。宿主（LivingFairy）可以用这个入口直接
 * `ctx.plugin(...)`，也可以按自己的配置读法手工 `ctx.tools.define`。
 */

import type { Context } from 'cordis'
import Schema from 'schemastery'

import type { DispatchEvent } from '../types.js'
import { ComputerUseService, type ComputerUseServiceOptions } from '../service.js'
import { createTools, type ToolContext } from '../tools.js'
import { createChatlunaTools } from './tools.js'

export const name = 'lunacua-chatluna'

declare module 'cordis' {
  interface Events {
    /** 每次向桌面派发输入时触发。桌宠据此渲染光标动作。 */
    'lunacua/dispatch'(event: DispatchEvent): void
  }
}

/**
 * 注册工具需要 ChatLuna 的工具服务。声明成 `inject` 而不是直接读 `ctx.tools`：
 * Cordis 在服务缺失时会把插件挂起，等 `tools` 出现再执行；直接读会在服务未就绪
 * 时立刻抛错。
 */
export const inject = ['tools'] as const

export interface ChatlunaConfig extends ComputerUseServiceOptions {
  /** 关掉时不注册向桌面派发输入的工具，只留列举、观察与策略这一组。 */
  enableWrites?: boolean
}

export const Config: Schema<ChatlunaConfig> = Schema.object({
  binaryPath: Schema.string().description('lunacua-helper.exe 的路径；省略时按内置规则查找。'),
  enableWrites: Schema.boolean()
    .default(true)
    .description('是否注册会向桌面派发输入的工具（点击、输入、拖拽、录屏等）。'),
  requestTimeoutMs: Schema.natural()
    .description('单个协议请求的超时，单位毫秒。'),
})

/**
 * 不向桌面派发输入的一组：列出窗口与应用、观察界面、读写访问策略。
 * 它们是决定「做什么」和「能不能做」的工具，不产生输入，因此在
 * `enableWrites: false` 时保留。
 */
const NON_INPUT = new Set(['computer_windows', 'computer_observe', 'computer_policy'])

export function apply(ctx: Context, config: ChatlunaConfig = {}) {
  const service = new ComputerUseService({
    binaryPath: config.binaryPath,
    requestTimeoutMs: config.requestTimeoutMs,
    onDispatch: (event) => {
      // 桌宠可以在这里接；不接时只是一个空回调。
      ctx.emit('lunacua/dispatch', event)
    },
  })

  const context: ToolContext = {}
  const tools = createTools(service).filter(
    (tool) => config.enableWrites !== false || NON_INPUT.has(tool.name),
  )

  for (const definition of createChatlunaTools(tools, context)) {
    ctx.tools.define(definition)
  }

  // helper 是独立进程。插件卸载时必须回收，否则孤儿 helper 会继续持有输入能力。
  ctx.effect(() => () => {
    void service.dispose()
  }, 'lunacua:dispose')
}