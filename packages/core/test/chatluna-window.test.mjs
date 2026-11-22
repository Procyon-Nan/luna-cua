import assert from 'node:assert/strict'
import test from 'node:test'
import { createTools } from '../lib/tools.js'
import { createChatlunaTools } from '../lib/chatluna/tools.js'

test('ChatLuna args and rendering preserve an element-only click and its screenshot reference', async () => {
  let sent
  const tools = createChatlunaTools(createTools({
    async click(args) {
      sent = args
      return { dispatched: 'sent', route: 'send_input', elapsedMs: 1 }
    },
    async observe() {
      return { observationId: 'v', window: { title: 'fixture' }, tree: 'entry Button', elements: {},
        screenshots: [{ id: 'frame', width: 10, height: 5, mediaType: 'image/jpeg', data: 'fixture' }] }
    },
  }), {})
  const act = tools.find(tool => tool.name === 'computer_act')
  const observe = tools.find(tool => tool.name === 'computer_observe')
  const input = { observationId: 'v', action: 'click', elementId: 'entry' }
  await act.run(act.args(input), {})
  assert.equal(sent.elementId, 'entry')
  assert.equal(sent.point, undefined)
  assert.throws(() => act.args({ ...input, point: { x: 1 } }), /missing required value/)
  const policy = tools.find(tool => tool.name === 'computer_policy')
  assert.equal(policy.args({ action: 'set' }).policy, undefined)
  const args = observe.args({ windowId: 'sheet', screenshot: true })
  const result = await observe.run(args, {})
  const { content } = observe.render.result(args, result)
  assert.match(content[0].text, /screenshotId: frame \(10 × 5 image pixels\)/)
  assert.equal(content[1].type, 'file')
})
