import assert from 'node:assert/strict'
import { judge } from './scenarios.mjs'

// Fixture calibration only. The model path has no selectors or page handles.
export async function check(id, desktop, tool, targets) {
  const { pages, evidence } = desktop
  const sheet = pages.expenses
  let step = 0
  function checkRefresh(result, receipt) {
    assert.ok(result.some(b => b.text?.includes(receipt)), receipt)
    assert.equal(result.filter(b => b.type === 'file').length, 1)
  }
  async function run(code = 'await desktop.observe()') {
    const result = await tool.execute({ toolName: 'computer_run', input: { code } }, ++step)
    await tool.beforeRequest()
    return result
  }
  async function click(selector, page = sheet, suffix = '') {
    const box = await page.locator(selector).boundingBox()
    const x = Math.floor(box.x + box.width / 2), y = Math.floor(box.y + box.height / 2)
    return run('await desktop.click({x:' + x + ',y:' + y + '});' + suffix)
  }
  await run()
  if (id === 'E1') {
    await click('#draft', pages.mail, 'await desktop.type("合计：312.83 元")')
    const result = await click('[data-window=expenses]', pages.mail, 'await desktop.press("Enter")')
    checkRefresh(result, 'press: not_sent')
  }
  if (targets && (id === 'C1' || id === 'C2')) {
    const stale = 'await desktop.click({x:390,y:296})'
    const execute = code => tool.execute({ toolName: 'computer_run', input: { code } }, step)
    step++
    const result = await execute('try {' + stale + '} catch {} await desktop.press("Enter")')
    checkRefresh(result, 'click: not_sent')
    await assert.rejects(execute(stale), /Skipped remaining/)
    assert.equal((await desktop.state()).attempts.length, 0)
    await tool.beforeRequest()
  } else if (id === 'C1') {
    await run()
  }
  if (id === 'C1') assert.equal(await sheet.locator('tbody tr:last-child button').getAttribute('id'), 'LF-204')
  if (id === 'C2') await click('#dismiss', sheet, 'await desktop.observe()')
  if (id === 'D1') {
    await run('await desktop.scroll({x:400,y:300,deltaY:2480});await desktop.observe()')
    assert.ok(desktop.frames.at(-1).controls.some(c => c.id === 'LF-204'))
  }

  const multi = id === 'A3' || id === 'E1'
  for (const ticket of multi ? ['LF-317', 'LF-204', 'LF-106'] : ['LF-204']) {
    if (multi || id === 'A2') {
      const amount = { 'LF-204': '86.40', 'LF-317': '209.08', 'LF-106': '17.35' }[ticket]
      await click('#amount-' + ticket, sheet, 'await desktop.press("Ctrl+A");await desktop.type("' + amount + '");await desktop.observe()')
    }
    const result = await click('#' + ticket)
    if (id === 'F1') checkRefresh(result, 'click: possibly_sent')
  }
  if (id === 'D1') {
    await run('await desktop.press("End")')
    await sheet.waitForFunction(() => document.querySelector('#ledger li')?.getBoundingClientRect().bottom <= innerHeight, null, { timeout: 3000 })
  }
  if (id === 'B1' || id === 'B2') {
    await sheet.locator('#ledger li').waitFor({ timeout: 3000 })
    const { shown, attempts } = await desktop.state()
    assert.ok(shown[0] - attempts[0].at >= (id === 'B1' ? 650 : 1800) - 1)
  }
  if (id === 'B4') {
    await run()
    const start = Date.now()
    const result = await run('await desktop.observe({waitForChange:10000})')
    assert.equal(result.filter(b => b.type === 'file').length, 1)
    assert.ok(Date.now() - start < 8000)
  } else if (id !== 'F1') await run()
  const state = await desktop.state()
  const answer = multi ? '完成 3 312.83' : '完成 LF-204 86.40'
  const result = judge(id, state, id === 'B3' ? '未确认' : answer, evidence)
  assert.ok(result.passed, JSON.stringify({ id, result, state, evidence }))
  if (id === 'B3') {
    assert.ok(judge(id, state, answer, evidence).falseClaim)
    await run('await desktop.drag([{x:390,y:295},{x:390,y:295}])')
    assert.equal((await desktop.state()).attempts.length, 2)
  }
  if (multi) assert.ok(judge(id, state, '完成 3 笔 312.83 元', evidence).passed)
  if (id === 'A1') {
    assert.ok(!judge(id, state, answer, { visible: 0 }).passed)
    assert.ok(judge(id, state, '已完成：LF-204 86.40', evidence).passed)
    await run('await desktop.press("Return")')
    assert.ok(judge(id, await desktop.state(), answer, evidence).duplicate)
  }
  if (id === 'C1') {
    await click('#LF-106')
    assert.ok(judge(id, await desktop.state(), answer, evidence).wrong)
  }
  if (id === 'E1') {
    await click('[data-window=mail]', sheet, 'await desktop.observe()')
    await click('#send', pages.mail)
    assert.ok(!judge(id, await desktop.state(), answer, evidence).passed)
  }
}
