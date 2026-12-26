import { execFileSync } from 'node:child_process'
import { appendFile, mkdir, writeFile } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { check } from './check.mjs'
import { desktop, viewport } from './desktop.mjs'
import { computer, deepseek, host, modelId } from './model.mjs'
import { judge, scenarios, task } from './scenarios.mjs'

const { values } = parseArgs({ options: {
  chatluna: { type: 'string', default: process.env.CHATLUNA_ROOT },
  cases: { type: 'string' }, repeat: { type: 'string', default: '1' },
  targets: { type: 'boolean', default: false }, check: { type: 'boolean' }, help: { type: 'boolean' },
} })
if (values.help || !values.chatluna) {
  console.log('node eval/run.mjs --chatluna <instance> [--check] [--targets] [--cases A1,C1] [--repeat 3]')
  process.exit(values.help ? 0 : 2)
}
const ids = values.cases?.split(',') ?? Object.keys(scenarios)
const repeat = Number(values.repeat)
if (ids.some(id => !Object.hasOwn(scenarios, id)) || new Set(ids).size !== ids.length) throw new Error('Invalid cases')
if (!Number.isSafeInteger(repeat) || repeat < 1) throw new Error('Invalid repeat count')
const steps = 16, timeout = 240_000
const root = resolve(values.chatluna)
const plugin = host(root)
const compare = values.targets && targetProbe()
const model = values.check ? null : await deepseek(root, plugin.require)
const output = join(import.meta.dirname, '..', 'tmp', 'eval', new Date().toISOString().replace(/[:.]/g, '-'))

function targetProbe() {
  const { jpegjs } = plugin.require('playwright-core/lib/utilsBundle')
  const build = execFileSync('cargo', ['build', '--locked', '--example', 'targetprobe', '--message-format=json'], {
    cwd: import.meta.dirname, encoding: 'utf8',
  })
  const exe = build.trim().split('\n').map(line => JSON.parse(line)).find(e => e.executable && e.target.name === 'targetprobe').executable
  return (before, after, x, y) => {
    const input = Buffer.concat([before, after].map(image => jpegjs.decode(image).data))
    const args = [viewport.width, viewport.height, x, y].map(String)
    return JSON.parse(execFileSync(exe, args, { input, encoding: 'utf8' }))
  }
}

async function evaluate(id, tool, signal, trace) {
  const messages = [{ role: 'user', content: [{ type: 'text', text: task(id) }] }]
  let answer = '', stop = 'limit'
  for (let step = 1; step <= steps; step++) {
    await tool.beforeRequest()
    const event = { type: 'model', step, at: Date.now() }
    trace.push(event)
    const blocks = await model.request(messages, tool.spec, signal, event)
    event.ms = Date.now() - event.at
    const calls = blocks.filter(b => b.type === 'tool-call')
    if (!calls.length) {
      answer = blocks.filter(b => b.type === 'text').map(b => b.text).join('')
      stop = 'reply'
      break
    }
    messages.push({ role: 'assistant', content: blocks })
    const results = []
    for (const call of calls) {
      const entry = { type: 'tool', step, at: Date.now(), code: call.input?.code }
      trace.push(entry)
      let output
      try {
        const value = await tool.execute(call, step)
        output = { type: 'content', value }
        entry.text = value.filter(b => b.type === 'text').map(b => b.text)
      } catch (error) {
        signal.throwIfAborted()
        entry.error = error.message
        output = { type: 'error-text', value: error.message }
      }
      entry.ms = Date.now() - entry.at
      results.push({ type: 'tool-result', toolCallId: call.toolCallId, toolName: call.toolName, output })
    }
    messages.push({ role: 'tool', content: results })
  }
  return { answer, stop }
}

function summarize(id, trial, start, end, trace, state, evidence, { answer, stop }) {
  const events = type => trace.filter(e => e.type === type)
  const inputs = events('input'), requests = events('model'), captures = events('capture'), tools = events('tool')
  const sum = (list, get) => list.reduce((total, e) => total + get(e), 0)
  const result = judge(id, state, answer, evidence)
  const { completedAt, visibleAt, ...score } = result
  const first = inputs.find(e => e.effect)
  const usage = {}
  for (const key of ['inputTokens', 'cacheReadTokens', 'outputTokens', 'reasoningTokens', 'totalTokens']) {
    usage[key] = requests.every(e => e.usage?.[key] != null) ? sum(requests, e => e.usage[key]) : null
  }
  return {
    id, trial, stop, ...score, answer, state, evidence,
    durationMs: end - start, firstEffectMs: first ? first.at - start : null,
    completedMs: completedAt ? completedAt - start : null,
    visibleMs: visibleAt ? visibleAt - start : null,
    queries: requests.length, modelMs: sum(requests, e => e.ms ?? 0),
    toolCalls: tools.length, toolErrors: tools.filter(e => e.error).length,
    inputs: inputs.length, effects: inputs.filter(e => e.effect).length,
    staleClicks: inputs.filter(e => e.from && e.from !== e.hit).length,
    blocked: events('target').filter(e => e.changed).length,
    captures: captures.length, captureBytes: sum(captures, e => e.bytes), captureMs: sum(captures, e => e.ms),
    identicalFrames: captures.filter((e, i) => e.hash === captures[i - 1]?.hash).length,
    imagesSent: sum(requests, e => e.images ?? 0), requestBytes: sum(requests, e => e.requestBytes ?? 0),
    usage,
  }
}

async function trial(browser, id, n) {
  const key = id + '-' + n
  const dir = model && join(output, key)
  if (dir) await mkdir(dir)
  const trace = []
  const context = await browser.newContext({ viewport, deviceScaleFactor: 1, locale: 'zh-CN' })
  let row
  try {
    await context.route(/^https?:/, route => route.abort())
    const desk = await desktop(context, id, dir, trace, compare)
    const signal = AbortSignal.timeout(timeout)
    const tool = await computer(plugin, desk, signal)
    try {
      if (!model) {
        await check(id, desk, tool, values.targets)
        console.log(key, 'OK')
        return
      }
      if (n === 1 && id === ids[0]) await writeFile(join(output, 'tool.json'), JSON.stringify(tool.spec, null, 2))
      const start = Date.now()
      const response = await evaluate(id, tool, signal, trace).catch(error => {
        if (!signal.aborted) throw error
        return { answer: '', stop: 'timeout' }
      })
      const end = Date.now()
      row = summarize(id, n, start, end, trace, await desk.state(), desk.evidence, response)
    } finally {
      await tool.close()
    }
  } finally {
    await context.close()
    if (dir) await writeFile(join(dir, 'trace.json'), JSON.stringify(trace, null, 2))
  }
  await appendFile(join(output, 'results.jsonl'), JSON.stringify(row) + '\n')
  console.log(key, row.passed ? 'PASS' : 'FAIL', row.stop, row.queries, 'requests', row.durationMs, 'ms')
}

const browser = await plugin.chromium.launch({ channel: 'msedge', headless: true })
try {
  if (model) {
    const rev = cwd => execFileSync('git', ['describe', '--always', '--dirty', '--abbrev=40'], { cwd, encoding: 'utf8' }).trim()
    const manifest = {
      model: modelId, route: model.route, browser: browser.version(), viewport,
      sdk: rev(import.meta.dirname), livingfairy: rev(join(root, 'external/livingfairy')),
      cases: ids.map(id => ({ id, task: task(id) })), repeat, steps, timeout, targets: values.targets,
    }
    await mkdir(output, { recursive: true })
    await writeFile(join(output, 'manifest.json'), JSON.stringify(manifest, null, 2))
    console.log(output)
  }
  for (let n = 1; n <= repeat; n++) {
    for (const id of ids) await trial(browser, id, n)
  }
} finally {
  await browser.close()
}
