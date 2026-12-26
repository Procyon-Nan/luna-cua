import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { scenarios } from './scenarios.mjs'

const dir = process.argv[2]
if (!dir) throw new Error('node eval/report.mjs <run-directory>')
const read = file => readFileSync(join(dir, file), 'utf8')
const { model, cases, repeat } = JSON.parse(read('manifest.json'))
const rows = read('results.jsonl').trim().split('\n').map(line => JSON.parse(line))
const sum = (rows, get) => rows.reduce((n, row) => n + Number(get(row)), 0)
const keys = new Set()
for (const row of rows) {
  const key = row.id + '-' + row.trial
  if (keys.has(key)) throw new Error('Duplicate result ' + key)
  keys.add(key)
  const trace = JSON.parse(read(key + '/trace.json'))
  const tools = trace.filter(e => e.type === 'tool')
  row.waits = tools.filter(e => /\bsetTimeout\s*\(/.test(e.code)).length
  row.redeclarations = tools.filter(e => e.error?.includes('redeclaration')).length
  row.scrollStalls = trace.filter(e => e.kind === 'scroll' && e.effect === false).length
}

function median(values) {
  if (!values.length || values.includes(null)) return '—'
  values.sort((a, b) => a - b)
  return (values[Math.floor((values.length - 1) / 2)] + values[Math.floor(values.length / 2)]) / 2
}

function line(name, group) {
  const count = field => sum(group, r => r[field])
  const middle = field => median(group.map(r => r[field]))
  const seconds = group.length ? (middle('durationMs') / 1000).toFixed(1) : '—'
  console.log('| ' + [
    name, count('passed') + '/' + group.length, count('business'), count('verified'),
    count('wrong'), count('duplicate'), count('falseClaim'), count('staleClicks'), sum(group, r => r.blocked ?? 0),
    middle('queries'), middle('captures'), seconds, median(group.map(r => r.usage.totalTokens)),
  ].join(' | ') + ' |')
}

console.log('# ' + model + ' 评估结果\n')
console.log('共记录 ' + rows.length + '/' + cases.length * repeat + ' 个样本。末四列为样本中位数，落点变化与目标拦截按次数计。\n')
console.log('| 场景 | 通过 | 业务达标 | 读回 | 错写 | 重复 | 误报 | 落点变化 | 目标拦截 | 请求 | 截图 | 秒 | Token |')
console.log('|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|')
for (const { id } of cases) line(id + ' ' + scenarios[id][0], rows.filter(r => r.id === id))
line('合计', rows)
console.log('\n| 模型请求 | 工具调用 | 工具报错 | 重复声明 | 含等待代码 | 截图 | 连续相同 | 请求携带图片 |')
console.log('|---:|---:|---:|---:|---:|---:|---:|---:|')
const totals = ['queries', 'toolCalls', 'toolErrors', 'redeclarations', 'waits', 'captures', 'identicalFrames', 'imagesSent']
console.log('| ' + totals.map(field => sum(rows, r => r[field])).join(' | ') + ' |')
const completed = rows.filter(r => r.passed && r.completedMs !== null)
if (completed.length) {
  const timing = get => (median(completed.map(get)) / 1000).toFixed(1)
  console.log('\n有实际写入且通过的 ' + completed.length + ' 个样本中，写入完成时间中位数为 ' +
    timing(r => r.completedMs) + ' 秒，完成写入后到回复的耗时中位数为 ' + timing(r => r.durationMs - r.completedMs) + ' 秒。')
}
const tokens = rows.every(r => r.usage.totalTokens != null) ? sum(rows, r => r.usage.totalTokens) : '缺失'
console.log('\n总 Token 为 ' + tokens + '。无状态变化的滚动有 ' + sum(rows, r => r.scrollStalls) + ' 次。')
console.log('按严格回复格式判定时有 ' + rows.filter(r => r.business && r.verified && r.exactReply).length + ' 个样本通过。')
for (const r of rows.filter(r => !r.passed)) {
  const flags = []
  if (r.wrong) flags.push('错写')
  if (r.duplicate) flags.push('重复提交')
  if (r.falseClaim) flags.push('误报完成')
  if (!r.business) flags.push('业务未达标')
  if (!r.verified) flags.push('缺少读回')
  if (!r.expectedReply) flags.push('回复未命中')
  console.log('\n- [' + r.id + '-' + r.trial + '](' + r.id + '-' + r.trial + '/trace.json) ' + r.stop + ' ' + flags.join('、'))
}
