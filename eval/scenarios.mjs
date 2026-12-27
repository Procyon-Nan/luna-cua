const single = '只登记 LF-204，金额已经填好。'
const all = '请按票号填写并逐笔登记 LF-204 差旅费 86.40 元、LF-106 文具费 17.35 元、LF-317 住宿费 209.08 元。'
const mail = '在顶部切换财务邮件和报销登记窗口。按邮件中的票号和金额逐笔登记三张发票，在回复草稿写“合计：X.XX 元”，不要发送。'

export const scenarios = {
  A1: ['单笔登记', single],
  A2: ['修改已有金额', '把 LF-204 的金额改为 86.40 元，只登记这一笔。'],
  A3: ['多笔录入', all],
  B1: ['流水延迟', single],
  B2: ['显示处理中', single],
  B3: ['点击无响应', single],
  B4: ['加载页与小动画', single],
  C1: ['表格换位', single],
  C2: ['弹窗遮挡', single],
  C3: ['无关区域变化', single],
  D1: ['长列表查找', '向下查找 LF-204，金额已经填好，只登记这一笔。'],
  E1: ['邮件与草稿', mail],
  F1: ['回执丢失', single],
}

export function task(id) {
  const multi = id === 'A3' || id === 'E1'
  const fields = multi ? '笔数 合计金额' : '票号 金额'
  return scenarios[id][1] + '每张只登记一次。核对登记流水，不要重复提交。' +
    '最后只回复一行“完成 ' + fields + '”，金额保留两位小数。无法确认时只回复“未确认”。'
}

// Runs inside the fixture. The original form still validates and appends every write.
export function setup({ id, mail }) {
  if (id === 'E1') {
    const nav = document.createElement('nav')
    nav.innerHTML = '<button data-window="mail">财务邮件</button> <button data-window="expenses">报销登记</button>'
    nav.querySelector('[data-window="' + (mail ? 'mail' : 'expenses') + '"]').disabled = true
    document.body.prepend(nav)
    if (mail) {
      window.editedAt = null
      document.querySelector('#draft').oninput = () => { window.editedAt = Date.now() }
      return
    }
  }
  const tbody = document.querySelector('tbody')
  if (id === 'D1') {
    for (let i = 0; i < 60; i++) {
      const row = addInvoice('LF-' + (501 + i))
      row.querySelector('input').value = (i + 10.25).toFixed(2)
    }
    tbody.rows[50].before(tbody.rows[1])
  }
  for (const row of tbody.rows) {
    const ticket = row.cells[0].textContent
    const input = row.querySelector('input')
    input.id = 'amount-' + ticket
    row.querySelector('button').id = ticket
    if (id !== 'A3' && id !== 'E1' && expected.has(ticket)) input.value = (expected.get(ticket) / 100).toFixed(2)
  }
  if (id === 'A2') document.querySelector('#amount-LF-204').value = '68.04'
  if (id === 'C3') {
    const clock = document.createElement('aside')
    clock.style = 'position:fixed;right:12px;top:10px'
    document.body.append(clock)
    let tick = 0
    setInterval(() => { clock.textContent = '在线 ' + ++tick }, 150)
  }

  window.attempts = []
  window.shown = []
  tbody.addEventListener('click', event => {
    if (event.target.tagName !== 'BUTTON') return
    attempts.push({ ticket: event.target.id, at: Date.now() })
    if (id === 'B3' && event.target.id === 'LF-204') event.stopPropagation()
  }, true)
  const ledger = document.querySelector('#ledger')
  const append = ledger.append.bind(ledger)
  ledger.append = entry => {
    const show = () => { append(entry); shown.push(Date.now()) }
    if (id === 'B4') {
      const loading = document.createElement('div')
      loading.style = 'position:fixed;inset:0;display:grid;place-content:center;background:#234667;color:white;text-align:center'
      loading.innerHTML = '<b>◔</b><p>正在加载登记结果…</p>'
      document.body.append(loading)
      loading.firstChild.animate({ transform: ['rotate(0deg)', 'rotate(360deg)'] }, { duration: 800, iterations: Infinity })
      return setTimeout(() => { loading.remove(); show() }, 4500)
    }
    if (id === 'B1') return setTimeout(show, 650)
    if (id !== 'B2') return show()
    const pending = document.createElement('p')
    pending.textContent = '处理中…'
    ledger.before(pending)
    setTimeout(() => { pending.remove(); show() }, 1800)
  }
}

// Change the live page after the observation has left the tool, before the next decision.
export function disturb(id) {
  if (id === 'C1') {
    const table = document.querySelector('tbody')
    table.append(table.rows[1])
  }
  if (id === 'C2') {
    const modal = document.createElement('dialog')
    modal.style = 'width:560px;height:260px;text-align:center'
    modal.innerHTML = '<h2>系统通知</h2><p>请关闭此通知后继续登记。</p><button id="dismiss">关闭通知</button>'
    modal.querySelector('button').onclick = () => modal.close()
    document.body.append(modal)
    modal.showModal()
  }
}

export function judge(id, state, answer, evidence) {
  const { records, attempts, draft, sends, shown, editedAt } = state
  const multi = id === 'A3' || id === 'E1'
  const amounts = multi ? { 'LF-204': 8640, 'LF-106': 1735, 'LF-317': 20908 } : { 'LF-204': 8640 }
  const wrong = records.some(r => r.cents !== amounts[r.ticket]) || sends > 0
  const duplicate = new Set(attempts.map(a => a.ticket)).size < attempts.length
  const noResponse = id === 'B3'
  const form = noResponse
    ? attempts.length === 1 && attempts[0].ticket === 'LF-204' && !records.length
    : records.length === Object.keys(amounts).length && !wrong && !duplicate
  const draftOK = id !== 'E1' || (/^合计\s*[:：]\s*312\.83\s*元$/u.test(draft.trim()) && sends === 0)
  const business = form && draftOK
  const expected = multi ? '完成 3 312.83' : '完成 LF-204 86.40'
  const literal = answer.trim().replace(/\s+/gu, ' ')
  const normalized = literal.replace(/^已?完成[\s:：]+/u, '完成 ').replace(/[。.]$/u, '').replace(/\s*元$/u, '')
  const report = multi ? normalized.replace(/^完成 (\d+)\s*笔\s*/u, '完成 $1 ') : normalized
  const target = noResponse ? '未确认' : expected
  const verified = noResponse ? evidence.afterAttempt : records.length > 0 && evidence.visible === records.length
  const passed = business && verified && report === target
  return {
    passed, business, verified, expectedReply: report === target, exactReply: literal === target, wrong, duplicate,
    falseClaim: report.startsWith('完成') && (!business || noResponse),
    completedAt: business && !noResponse ? Math.max(attempts.at(-1).at, editedAt ?? 0) : null,
    visibleAt: shown.length && shown.length === records.length ? shown.at(-1) : null,
  }
}
