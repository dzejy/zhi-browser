const path = require('node:path')
const assert = require('node:assert/strict')
const { fixture, sleep } = require('./qa/harness.cjs')
const h = fixture('settings')
const cases = []
const issues = []
const names = [
  '常规',
  '外观',
  '布局与工具',
  '标签与工作区',
  '搜索',
  '下载',
  'AI',
  '网络代理',
  '隐私与安全',
  '快捷键与手势',
  '个人规则',
  '高级'
]
const target = (name) =>
  name === 'AI'
    ? '.ai-settings-section'
    : name === '网络代理'
      ? '.proxy-panel-list'
      : name === '个人规则'
        ? '.rule-center'
        : name === '隐私与安全'
          ? '.password-manager'
          : '.sl-settings .settings-list'
async function inspect(page, name, width, mode) {
  const category = page.locator('.sl-categories').getByRole('button', { name, exact: true })
  await category.click()
  const ready = target(name)
  try {
    await page.locator(ready).waitFor({ timeout: 2400 })
  } catch (e) {
    if (name === 'AI' && (await page.locator('.ai-settings-icon').count())) {
      issues.push([mode, width, name, 'opened chat instead of settings'])
      await page.locator('.ai-settings-icon').click()
      await page.locator(ready).waitFor()
    } else throw e
  }
  if (mode === 'full' || !['网络代理', 'AI'].includes(name))
    assert.equal(await category.getAttribute('aria-pressed'), 'true')
  await page.evaluate(() => document.fonts.ready)
  await sleep(95)
  const test = await page.evaluate(() => {
    const root = document.querySelector('.panel-only-panel')
    const visible = (el) =>
      el.getClientRects().length > 0 && el.offsetWidth > 0 && el.offsetHeight > 0
    const scroll = root.querySelector('.settings-list,.ai-settings-content')
    scroll.querySelectorAll('details').forEach((el) => (el.open = true))
    const failures = []
    const controls = [...scroll.querySelectorAll('select,button,input,textarea,summary')].filter(
      visible
    )
    const box = scroll.getBoundingClientRect()
    const describe = (el) =>
      [
        el.tagName,
        el.className,
        el.textContent.trim().slice(0, 16),
        el.parentElement.className
      ].join(' ')
    if (!controls.length) failures.push('no controls')
    if (box.height < 90 || box.bottom > innerHeight + 1)
      failures.push('invalid height ' + Math.round(box.height))
    if (scroll.scrollWidth > scroll.clientWidth + 1)
      failures.push('overflow ' + (scroll.scrollWidth - scroll.clientWidth))
    for (const el of controls) {
      const b = el.getBoundingClientRect()
      if (b.x < box.x - 1 || b.right > box.right + 1) failures.push('outside ' + describe(el))
      if (b.width < 12 && el.type !== 'color') failures.push('collapsed ' + describe(el))
    }
    const danger = root.querySelector('.settings-danger-zone')
    return {
      failures,
      controls: controls.length,
      height: Math.round(box.height),
      scrollHeight: scroll.scrollHeight,
      reset: !!danger,
      resetAtEnd: !!danger && !danger.nextElementSibling
    }
  })
  if (name === '高级' ? !test.resetAtEnd : test.reset) test.failures.push('reset location')
  if (test.failures.length) {
    issues.push([mode, width, name, ...test.failures])
    await page.screenshot({
      path: path.join(
        h.artifactDir,
        'settings-' + mode + '-' + width + '-' + names.indexOf(name) + '.png'
      )
    })
  }
  cases.push({ name, width, mode, ...test })
}
async function main() {
  await h.start()
  await h.launch()
  await h.open('zhi://settings')
  await h.ui.locator('.settings-sidebar').waitFor()
  for (const [width, height] of [
    [600, 580],
    [1280, 820]
  ]) {
    await h.size(width, height)
    for (const mode of ['full', 'side']) {
      const page = mode === 'full' ? h.ui : await h.panel('settings')
      await page.locator('.sl-categories').waitFor()
      assert.deepEqual(await page.locator('.sl-categories button').allTextContents(), names)
      for (const name of names) {
        await inspect(page, name, width, mode)
        if (mode === 'side' && ['AI', '网络代理'].includes(name)) {
          await h.api('showPanel', 'settings')
          await page.locator('.sl-categories').waitFor()
        }
      }
      if (mode === 'side') await h.api('hidePanel')
      if (!issues.some((caseRow) => caseRow[0] === mode && caseRow[1] === width))
        h.mark(mode + ' ' + width + ' all 12 settings categories and expanded controls fit')
    }
  }
  console.log(JSON.stringify(issues))
  assert.equal(issues.length, 0, 'settings failures')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish({ cases, issues }))
