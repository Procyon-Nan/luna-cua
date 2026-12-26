import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { mock } from 'node:test'
import { DesktopCell } from '../packages/core/lib/runtime/index.js'

export const modelId = 'deepseek-v4.1-flash-1214'

function routes(entries) {
  return entries.flatMap(entry => {
    if (entry.disabled) return []
    if (entry.name === '@cordisjs/plugin-group') return routes(entry.config)
    return entry.name === '@chatluna/provider-composite' ? entry.config.routes : []
  })
}

export function host(root) {
  const require = createRequire(join(root, 'package.json'))
  const plugin = join(root, 'external/livingfairy/lib/computer/index.js')
  if (createRequire(plugin)('@lunacua/core/runtime').DesktopCell !== DesktopCell) {
    throw new Error('Link LivingFairy to this checkout of @lunacua/core before evaluating')
  }
  const { registerComputer } = require(plugin)
  const { schemasteryToJsonSchema } = require('@chatluna/schema')
  return { require, registerComputer, schemasteryToJsonSchema, chromium: require('playwright').chromium }
}

export async function deepseek(root, require) {
  const read = file => readFileSync(join(root, file), 'utf8')
  const config = require('js-yaml').load(read('chatluna.yml'))
  const matches = routes(config).filter(route => route.models?.some(m => m.id === modelId))
  if (matches.length !== 1) throw new Error('Expected one active composite route for ' + modelId)
  const route = matches[0]
  if (route.apiKey?.$credential) {
    const ref = JSON.parse(read('data/chatluna/credentials.json')).credentials[route.apiKey.$credential]
    if (!ref?.value || ref.revokedAt) throw new Error('ChatLuna credential missing or revoked')
    route.apiKey = ref.value
  }

  // Mount only the selected provider. The live instance, chat history and tools stay offline.
  let provider, wire
  await require('@chatluna/provider-composite').apply({
    get() {}, effect() {}, bail() {}, emit() {}, events: { _hooks: {} },
    ai: { providers: () => [], provide: (_, value) => { provider = value } },
    http(url, { headers, method, data, signal }) {
      const body = JSON.parse(data)
      if (body.model !== modelId) throw new Error('Unexpected model')
      const images = body.messages.flatMap(m => Array.isArray(m.content) ? m.content : [])
        .filter(b => b.type === 'image_url')
      wire = { images: images.length, requestBytes: Buffer.byteLength(data) }
      return fetch(url, { method, headers, body: data, signal, redirect: 'error' })
    },
  }, { routes: [route] })
  const model = provider.chat(modelId)
  return {
    route: route.id,
    async request(messages, spec, signal, event) {
      const content = []
      const params = { messages, tools: [spec] }
      for await (const part of model.stream({ params, signal })) {
        if (part.type === 'block-end') content.push(part.block)
        if (part.type === 'usage') event.usage = part.usage
        if (part.type === 'finish') event.finish = part.reason
      }
      const expected = messages.filter(m => m.role === 'tool').flatMap(m => m.content)
        .filter(b => b.output.type === 'content').flatMap(b => b.output.value).filter(b => b.type === 'file').length
      if (wire.images !== expected) throw new Error('Unexpected screenshot count on the model request')
      Object.assign(event, wire)
      return content
    },
  }
}

// Each trial owns one LivingFairy turn. Only the native session and image storage are substituted.
export async function computer(host, desktop, signal) {
  const { registerComputer, schemasteryToJsonSchema } = host
  const hooks = new Map(), images = new Map()
  const agent = { id: 'eval' }
  let run, dispose, index
  registerComputer({
    logger: console,
    on: (name, hook) => hooks.set(name, hook),
    tools: { define(tool) { if (tool.name === 'computer_run') run = tool }, filter() {} },
    routing: { get: () => ({ computerUse: true, mode: 'desktop', cursorStyle: 'hidden' }) },
    chatluna_storage: {
      async createTempFile(bytes) {
        const id = String(++index)
        images.set('storage://' + id, bytes.toString('base64'))
        return { id, size: bytes.length }
      },
    },
    effect: setup => { dispose = setup() },
  })
  await hooks.get('agent/before-turn')({ agent, turn: 1, signal })
  const spec = { name: run.name, description: run.describe(agent), parameters: schemasteryToJsonSchema(run.args) }
  mock.method(DesktopCell, 'open', ({ helper, ...options }, turn, abort) =>
    DesktopCell.start(desktop.session, options, turn, abort))
  const pending = []
  return {
    spec,
    async beforeRequest() {
      hooks.get('agent/before-request')({ agent })
      await desktop.deliver(pending.splice(0))
    },
    async execute(call, step) {
      if (call.toolName !== run.name) throw new Error('Unknown tool ' + call.toolName)
      index = desktop.frames.length
      const ctx = { agent, signal, turn: 'eval:1', modelSpanId: String(step) }
      const result = await run.run(run.args(call.input), ctx)
      return result.content.map(block => {
        if (block.type !== 'file') return block
        const key = block.data.reference
        pending.push(Number(key.slice('storage://'.length)))
        return { ...block, data: { type: 'data', data: images.get(key) } }
      })
    },
    async close() {
      mock.reset()
      await dispose()
    },
  }
}
