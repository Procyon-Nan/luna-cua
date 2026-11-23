// Native Windows acceptance. All writes pass through the computer_run cell; the fixture
// driver has no browser debugging connection and reads the invoice values from the UI.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { Session, resolveHelperPath } from '../packages/core/lib/index.js'
import { DesktopCell } from '../packages/core/lib/chatluna/desktop-cell.js'

if (process.argv[2] !== '--interactive') {
  console.log('Windows: node scripts/probe-cross-window.mjs --interactive [path-to-chrome.exe]')
  process.exit(process.argv.includes('--help') ? 0 : 2)
}
assert.equal(process.platform, 'win32')
const browser = process.argv[3] ?? join(process.env.ProgramFiles, 'Google', 'Chrome', 'Application', 'chrome.exe')
const session = new Session({ binaryPath: resolveHelperPath(), parentPid: process.pid })
const temp = resolve(tmpdir())
const dir = await mkdtemp(join(temp, 'lunacua-invoices-'))
const browsers = []
const signal = AbortSignal.timeout(120_000)
let cell
try {
  const windows = []
  for (const [page, title] of [['mail', '财务邮件'], ['expenses', '报销登记']]) {
    const url = new URL('../doc/05-operations/fixtures/' + page + '.html', import.meta.url)
    const child = spawn(browser, ['--app=' + url.href, '--user-data-dir=' + join(dir, page),
      '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
      '--force-renderer-accessibility=complete', '--window-size=900,820'], { stdio: 'ignore' })
    browsers.push({ child, closed: new Promise(done => child.once('close', done)) })
    await once(child, 'spawn')
    const deadline = Date.now() + 15_000
    let target
    while (!target && Date.now() < deadline && child.exitCode === null) {
      const matches = (await session.listWindows()).filter(w => w.windowId.endsWith('@' + child.pid) &&
        w.title.includes(title + ' · CUA 验收'))
      assert.ok(matches.length <= 1, 'ambiguous fixture window')
      target = matches[0]
      if (!target) await delay(150)
    }
    assert.ok(target, 'fixture window did not appear: ' + page)
    windows.push(target)
  }
  const [mail, sheet] = windows.map(w => w.windowId)
  await session.setPolicy({ defaultAppAccess: 'deny', aumids: { allow: [windows[0].app] } })
  cell = await DesktopCell.start(session, {}, 'cross-window-invoices', signal)
  const run = async code => {
    const result = await cell.run(code, signal)
    return result.content.filter(b => b.type === 'text').map(b => b.text)
  }
  await run(`var wins = await computer.windows(), mail = wins.find(w => w.windowId === ${JSON.stringify(mail)}),
    sheet = wins.find(w => w.windowId === ${JSON.stringify(sheet)});
    if (!mail || !sheet || !(mail.focused || sheet.focused)) throw Error('fixture window replaced or desktop focus lost');
    var observe = w => w.observe({tree:true,screenshot:false});
    var names = async w => Object.values((await observe(w)).elements).map(e=>e.name).filter(Boolean);
    var one = (v, name, role) => {
      const entries = Object.entries(v.elements).filter(([,e]) => e.name === name && e.role === role);
      if (entries.length !== 1) throw Error('expected one '+role+' named '+name+'; matches: '+entries.length);
      return entries[0][0];
    };
    var click = async (w,name,role) => {
      const v = await observe(w), r = await v.click({element:one(v,name,role)});
      if (r.dispatched !== 'sent') throw Error('uncertain click: '+name);
    };
    var fill = async (w,name,value) => {
      await click(w,name,'edit');
      const v = await observe(w), id = one(v,name,'edit');
      if (v.keyboard?.element !== id || !v.keyboard.canType || v.elements[id].value)
        throw Error('empty writable fixture field not focused: '+name);
      try {
        if ((await v.type(value)).dispatched !== 'sent') throw Error('uncertain text: '+name);
      } catch (error) {
        const current = await observe(w);
        throw Error(String(error)+'; fixture readback '+name+': '+JSON.stringify(current.elements[one(current,name,'edit')].value));
      }
      const after = await observe(w);
      if (after.elements[one(after,name,'edit')].value !== value) throw Error('text readback failed: '+name);
    };`)
  await run('await mail.activate()')
  const [mailText] = await run('show((await names(mail)).join("\\n"))')
  const invoices = new Map()
  for (const m of mailText.matchAll(/\b(LF-\d+)\s+[^\s]+\s+(\d+\.\d{2})\s*元/gu)) {
    if (invoices.has(m[1])) assert.equal(invoices.get(m[1]), m[2])
    invoices.set(m[1], m[2])
  }
  assert.equal(invoices.size, 3, 'expected three invoices in observed mail')
  console.log('Mail UI:', [...invoices])
  await run('await sheet.activate()')
  for (const [ticket, amount] of invoices) {
    await run(`await fill(sheet,${JSON.stringify(ticket + ' 金额')},${JSON.stringify(amount)})`)
    await run(`await click(sheet,${JSON.stringify('登记 ' + ticket)},'button')`)
    const [ledger] = await run('show(await names(sheet))')
    assert.ok(JSON.parse(ledger).some(s => s.replace(/\s+/gu, ' ').trim() === ticket + ' ' + amount + ' 元'), 'missing ledger entry: ' + ticket)
    console.log('Ledger UI:', ticket, amount)
  }
  const cents = [...invoices.values()].reduce((total, amount) => total + Number(amount.replace('.', '')), 0)
  const draft = '合计：' + (cents / 100).toFixed(2) + ' 元'
  await run('await mail.activate()')
  await run(`await fill(mail,'正文',${JSON.stringify(draft)})`)
  for (const [w, name, expected] of [['mail', '核验邮件结果', '通过；草稿合计正确；模拟发送 0 次。'],
                                      ['sheet', '核验登记结果', '通过；三笔票号和金额逐项一致，各登记一次。']]) {
    if (w === 'sheet') await run('await sheet.activate()')
    await run(`await click(${w},${JSON.stringify(name)},'button')`)
    const [labels] = await run(`show(await names(${w}))`)
    assert.ok(JSON.parse(labels).includes(expected), 'fixture rejected final state: ' + name)
    console.log(expected)
  }
  console.log('PASS: Windows cross-window cell; draft:', draft)
} finally {
  try { if (cell) await cell.close(); else await session.dispose() }
  finally {
    for (const { child } of browsers) if (child.pid && child.exitCode === null && child.signalCode === null) child.kill()
    await Promise.all(browsers.map(b => b.closed))
    assert.ok(dirname(dir) === temp && /^lunacua-invoices-[a-z0-9]{6}$/i.test(basename(dir)))
    await rm(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 150 })
  }
}
