const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { fixture, until } = require('./qa/harness.cjs')
const h = fixture('periods')
async function main() {
  const at = new Date()
  const start = (days = 0) =>
    new Date(at.getFullYear(), at.getMonth(), at.getDate() - days).getTime()
  const stamps = [
    start(),
    ...Array.from({ length: 61 }, (_, i) => start() - 1 - i * 200),
    start(1),
    start(1) - 1,
    start(6),
    start(7),
    start(29),
    start(30)
  ]
  const items = stamps.map((visitedAt, i) => ({
    id: String(i),
    visitedAt,
    title: 'Winter Station ' + i,
    url: 'https://example.org/' + i
  }))
  fs.writeFileSync(path.join(h.data, 'history.json'), JSON.stringify(items))
  await h.start()
  await h.launch()
  await h.size(1024, 790)
  await h.api('openUrl', 'zhi://history', true)
  const period = h.ui.getByLabel('历史时间范围')
  const rows = h.ui.locator('.library-row')
  const count = async (n) =>
    until(
      async () => (await h.ui.locator('.library-total').textContent()) === n + ' 条',
      'count ' + n
    )
  const select = async (value, n) => {
    await period.selectOption(value)
    await count(n)
  }
  await period.waitFor()
  await count(68)
  await select('1', 1)
  assert.equal(await h.ui.locator('.library-day').innerText(), '今天')
  assert.equal(await h.ui.locator('.library-footer .library-danger').count(), 0)
  await select('yesterday', 62)
  assert.equal(await h.ui.locator('.library-day').innerText(), '昨天')
  assert.equal(await rows.count(), 60)
  await h.ui.getByLabel('下一页').click()
  await until(async () => (await rows.count()) === 2)
  assert.match(await rows.last().innerText(), /Winter Station 62/)
  h.mark('Local day boundaries include midnight once and preserve pagination')
  const field = h.ui.getByRole('searchbox', { name: '搜索历史记录' })
  await field.fill('EXAMPLE.ORG')
  await until(async () => (await rows.count()) === 60)
  await field.fill('station 6')
  await count(4)
  assert.equal(await rows.count(), 4)
  await h.ui.locator('.library-select').click()
  await h.ui.getByLabel('全选本页').check()
  await h.ui.getByRole('button', { name: '删除选中' }).click()
  await h.ui.getByRole('button', { name: '取消', exact: true }).click()
  assert.equal((await h.api('historyGetAll')).total, 68)
  await h.ui.getByRole('button', { name: '删除选中' }).click()
  await h.ui.getByRole('button', { name: '确认删除' }).click()
  await h.ui.locator('.library-empty').filter({ hasText: '没有匹配' }).waitFor()
  await field.fill('')
  await count(58)
  await select('7', 61)
  await select('30', 63)
  await select('all', 64)
  h.mark(
    'Search and date predicates combine before pagination, cancellation and scoped deletion leave other days intact'
  )
  await h.stop()
  await h.launch()
  const entries = await h.api('historyGetAll', { limit: 100 })
  assert.equal(entries.total, 64)
  assert.ok(entries.items.every((t) => !['6', '60', '61', '62'].includes(t.id)))
  assert.ok(entries.items.some((t) => t.id === '63'))
  const recent = await h.api('historyGetAll', {
    since: start(1),
    before: start(),
    search: 'station 6'
  })
  assert.equal(recent.total, 0)
  h.mark('Deleted visits stay absent across worker restart and all-time lookup')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish())
