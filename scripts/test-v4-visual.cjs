// Measure the production styles in actual Electron views. A "case" involves a
// real resize, a real preferences update and a rendered home, document or tool.
const { fixture, sleep } = require('./qa/harness.cjs')
const fs = require('node:fs')
const path = require('node:path')
const assert = require('node:assert/strict')
const fast = process.argv.includes('--probe')
const name = fast ? 'visual-probe' : 'visual'
const h = fixture(name, (req, res) => {
  if (req.method === 'POST') {
    res.setHeader('Content-Type', 'application/json')
    return res.end(
      JSON.stringify({
        choices: [
          {
            message: {
              content:
                '## 三个观测点\n\n研究小组在山脚、冰舌和积雪区各布设了一个观测站。\n\n- 山脚记录降水量\n- 冰舌记录消融速率\n- 积雪区记录雪层厚度'
            }
          }
        ]
      })
    )
  }
  res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8' })
  res.end(
    '<title>雪线之上，冰川如何变化</title><link rel="icon" href="data:,"><style>body{margin:auto;background:#f7f6f1;color:#182c3b;font:17px/1.9 sans-serif}article{max-width:650px;margin:8% auto;padding:0 6%}h1{font-size:2em;line-height:1.35}h2{font-size:1.3em}small{color:#3b7483;letter-spacing:2px}blockquote{margin:28px 0;border-left:3px solid #418193;padding:0 16px;color:#305b68}</style><article><small>野外笔记　 /　 冰川观测</small><h1>雪线之上，冰川如何变化</h1><p>清晨六点，山谷仍然浸在暮蓝色的阴影里。太阳从东边山脊露头，积雪区的光线开始变得明亮。</p><h2>三个观测点</h2><p>为了记录冰川的变化，我们沿海拔布设了三个观测点。山脚站负责记录降水量，冰舌站关注消融速率，积雪区则逐日测量雪层厚度。</p><blockquote>同一个海拔，冬季积累的降雪在不同坡向上会呈现不同的变化。</blockquote><p>每一个站点都保持相同的观测间隔。返程时，我们会带回记录本，按采样日期整理这些数据。</p></article>'
  )
})
const folder = path.join(h.artifactDir, name)
fs.mkdirSync(folder, { recursive: true })
const scenes = {
  home: '.card-link',
  history: '.library-row',
  downloads: '.dl-item',
  settings: '.sl-settings .settings-row',
  reading: '.ai-message-assistant .ai-message-copy'
}
const palettes = fast
  ? ['ocean', 'apple']
  : ['ocean', 'void', 'nebula', 'forest', 'charcoal', 'light', 'apple']
const modes = ['dark', 'light'],
  variants = ['lumen', 'elegant'],
  widths = [1280, 600]
const densities = fast ? ['normal'] : ['compact', 'normal', 'spacious']
const results = [],
  issues = [],
  gallery = [],
  fonts = [],
  accents = []
const check = (yes, issue) => {
  if (!yes) {
    issues.push(issue)
    if (issues.length <= 8) console.log('WARN', JSON.stringify(issue))
  }
}
const save = (file, rows) => fs.writeFileSync(path.join(h.data, file), JSON.stringify(rows))
function seed() {
  const items = [
    '雪线之上，冰川如何变化',
    '中国科学院 · 青藏高原研究所',
    '野外工作手册与气象数据记录',
    '本地数据库的事务隔离',
    '理解网页的无障碍设计',
    '观测站资料与工作计划',
    '天山冰川图集',
    '雪层厚度变化图',
    '高海拔站点的风速测量'
  ]
  save(
    'history.json',
    items.map((title, i) => ({
      id: String(i),
      title,
      url: 'https://' + ['journal', 'library', 'science'][i % 3] + '.example.org/note/' + i,
      visitedAt: Date.now() - i * 650000 - Math.floor(i / 4) * 86400000
    }))
  )
  save(
    'downloads.json',
    ['冬季观测记录.pdf', '遥感数据.zip', '样本统计.xlsx', '观测站照片.jpg', '测量方法说明.md'].map(
      (filename, i) => ({
        id: 'saved-' + i,
        filename,
        url: 'https://' + ['docs', 'archive', 'data'][i % 3] + '.example.org/' + filename,
        state: i === 1 ? 'interrupted' : 'completed',
        startedAt: Date.now() - i * 3800000,
        totalBytes: (i + 1) * 1638400,
        receivedBytes: (i + 1) * (i === 1 ? 830000 : 1638400),
        savePath: path.join(h.dir, filename)
      })
    )
  )
}
function probe(label) {
  const root = document.documentElement
  const $ = (s) => document.querySelector(s)
  const all = (s) => Array.from(document.querySelectorAll(s))
  const visible = (el) =>
    el?.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0
  const rect = (el) => {
    const r = el.getBoundingClientRect()
    return [r.x, r.y, r.width, r.height].map((x) => Math.round(x))
  }
  const failures = []
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
  const cache = {}
  function rgb(color) {
    if (cache[color]) return cache[color]
    ctx.clearRect(0, 0, 1, 1)
    ctx.fillStyle = color
    ctx.fillRect(0, 0, 1, 1)
    return (cache[color] = [...ctx.getImageData(0, 0, 1, 1).data])
  }
  function lum(color) {
    const [r, g, b] = color
      .map((x) => x / 255)
      .map((x) => (x < 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4)))
    return r * 0.2126 + g * 0.7152 + b * 0.0722
  }
  function contrast(a, b) {
    const x = lum(a),
      y = lum(b)
    return +((Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)).toFixed(3)
  }
  const style = getComputedStyle(root)
  const token = (name) => rgb(style.getPropertyValue('--' + name).trim())
  const colors = {}
  for (const fg of ['text-primary', 'text-secondary', 'color-accent']) {
    for (const bg of ['bg-panel', 'bg-input', 'bg-toolbar']) {
      const key = fg + '/' + bg
      colors[key] = contrast(token(fg), token(bg))
      if (colors[key] < 4.5) failures.push(key + ' ' + colors[key])
    }
  }
  const composite = (fg, bg, alpha = fg[3] / 255) => [
    ...fg.slice(0, 3).map((v, i) => v * alpha + bg[i] * (1 - alpha)),
    255
  ]
  const selectors =
    {
      home: ['.card-title', '.card-link'],
      history: ['.library-info strong', '.library-info span', '.library-meta', '.library-day'],
      settings: [
        '.settings-group-title',
        '.sl-settings .settings-row span',
        '.sl-settings .settings-row p',
        '.sl-categories button'
      ],
      downloads: ['.dl-title strong', '.dl-source', '.dl-status', '.dl-filters button'],
      reading: [
        '.ai-message-assistant .ai-message-label',
        '.ai-message-user .ai-message-label',
        '.ai-page-url',
        '.ai-page-title',
        '.ai-answer-sources',
        '.ai-message-assistant .ai-message-content',
        '.ai-modes button'
      ]
    }[label] || []
  const concrete = {}
  for (const s of selectors) {
    const el = all(s).find(visible)
    if (!el) continue
    const ancestry = []
    for (let p = el; p; p = p.parentElement) ancestry.push(p)
    let bg = token('bg-panel')
    let opacity = 1
    for (const p of ancestry.reverse()) {
      const css = getComputedStyle(p)
      bg = composite(rgb(css.backgroundColor), bg)
      opacity *= Number(css.opacity)
    }
    const fg = rgb(getComputedStyle(el).color)
    const ratio = contrast(composite(fg, bg, (opacity * fg[3]) / 255), bg)
    concrete[s] = ratio
    if (ratio < 4.5) failures.push(s + ' ' + ratio)
  }
  if (root.scrollWidth > innerWidth + 1) failures.push('document horizontal overflow')
  for (const selector of [
    '.settings-list',
    '.dl-list',
    '.library-scroll',
    '.ai-message-list',
    '.ai-input-area',
    '.sl-categories',
    '.newtab-page',
    '.toolbar'
  ]) {
    const el = $(selector)
    if (visible(el) && el.scrollWidth > el.clientWidth + 2)
      failures.push(selector + ' overflow ' + (el.scrollWidth - el.clientWidth))
  }
  for (const btn of all('.all-menu-sidebar button').filter(visible)) {
    const icon = btn.querySelector('svg')
    const name = btn.querySelector('span')
    if (
      btn.scrollWidth > btn.clientWidth + 1 ||
      btn.scrollHeight > btn.clientHeight + 1 ||
      (icon && name && Math.abs(rect(icon)[1] - rect(name)[1]) > 6)
    )
      failures.push('navigation ' + btn.textContent)
  }
  const side = $('.all-menu-sidebar')
  if (side && side.clientHeight + 2 < side.parentElement.clientHeight)
    failures.push('truncated navigation')
  const box = {}
  for (const s of [
    '.tab-bar',
    '.toolbar',
    '.url-input',
    '.bookmark-bar',
    '.ai-modes',
    '.ai-input',
    '.ai-message-list',
    '.sl-categories',
    '.sl-settings .settings-list',
    '.library-scroll',
    '.dl-list',
    '.newtab-page .search-bar-wrapper',
    '.newtab-page .nav-area'
  ]) {
    const el = $(s)
    if (visible(el)) box[s] = rect(el)
  }
  if ($('.browser-shell')) {
    if (!box['.url-input'] || box['.url-input'][2] < 120) failures.push('short address')
    for (const t of all('.toolbar button').filter(visible)) {
      const r = t.getBoundingClientRect()
      const point = document.elementFromPoint(r.right - 3, r.y + r.height / 2)
      if (!t.disabled && !t.contains(point))
        failures.push('covered toolbar ' + (t.title || t.className))
    }
    if (!matchMedia('(prefers-reduced-motion:reduce)').matches) failures.push('motion preference')
    if (
      all('.toolbar .action-btn').some(
        (el) => parseFloat(getComputedStyle(el).transitionDuration) > 0
      )
    )
      failures.push('motion')
    if (label === 'home' && all('.card-link').length !== 54) failures.push('shortcuts')
    if (label === 'settings' && all('.sl-categories button').length !== 12)
      failures.push('categories ' + all('.sl-categories button').length)
  }
  if (
    label === 'reading' &&
    (!box['.ai-input'] ||
      box['.ai-input'][1] + box['.ai-input'][3] > innerHeight ||
      box['.ai-message-list'][3] < 75)
  )
    failures.push('clipped reading')
  return {
    size: [innerWidth, innerHeight],
    skin: [root.dataset.appTheme, root.dataset.theme, root.dataset.uiVariant, root.dataset.density],
    box,
    palette: token('bg-panel').slice(0, 3).join(','),
    accent: token('color-accent').slice(0, 3).join(','),
    colors,
    concrete,
    failures
  }
}

async function ready(page, skin) {
  await page.waitForFunction(
    ([appTheme, theme, uiVariant, density]) => {
      const d = document.documentElement.dataset
      return (
        d.appTheme === appTheme &&
        d.theme === theme &&
        d.uiVariant === uiVariant &&
        d.density === density
      )
    },
    skin,
    { timeout: 4000, polling: 12 }
  )
}
async function setSkin(palette, variant) {
  await h.ui.evaluate(
    ([palette, variant]) => {
      localStorage.setItem('zhi.theme.current', palette)
      localStorage.setItem('zhi.ui.visualMode', variant)
      window.dispatchEvent(
        new StorageEvent('storage', { key: 'zhi.theme.current', newValue: palette })
      )
    },
    [palette, variant]
  )
}
async function lens(page, scene) {
  return page.evaluate(probe, scene)
}
async function capture(page, key) {
  await page.screenshot({
    path: path.join(folder, key + '.png'),
    timeout: 10000,
    scale: 'css',
    animations: 'disabled'
  })
  gallery.push(key)
}
async function open(scene) {
  if (scene === 'reading') {
    const tab = await h.open(h.base + '/journal')
    await h.ui.locator('.toolbar-ai-btn').click()
    const panel = await h.find((p) => p.url().includes('panel=true'))
    await panel.emulateMedia({ reducedMotion: 'reduce' })
    await panel.locator('.research-quick').getByText('提取要点').click()
    await panel.locator(scenes.reading).first().waitFor()
    const article = await h.find((p) => p.url() === tab.url)
    return { panel, article }
  }
  if (scene !== 'home') await h.api('openUrl', 'zhi://' + scene, true)
  await h.ui.locator(scenes[scene]).first().waitFor()
  return {}
}
async function matrix(scene, targets) {
  const { panel, article } = targets
  const featured = {
    home: 'ocean',
    history: 'void',
    downloads: 'forest',
    settings: 'nebula',
    reading: 'ocean'
  }
  for (const width of widths) {
    const actual = await h.size(width, 800)
    assert.equal(actual[0], width)
    for (const theme of modes)
      for (const density of densities) {
        await h.api('updateSettings', { appearance: { themeMode: theme, density } })
        await h.ui
          .locator('html[data-density=' + density + '][data-theme=' + theme + ']')
          .waitFor({ state: 'attached' })
        await h.ui.evaluate(() => document.fonts.ready)
        await sleep(85)
        for (const palette of palettes) {
          let previous
          for (const variant of variants) {
            const skin = [palette, theme, variant, density],
              id = [scene, width, ...skin].join('-')
            await setSkin(palette, variant)
            if (panel) await ready(panel, skin)
            const [shell, more] = await Promise.all([
              lens(h.ui, panel ? 'chrome' : scene),
              panel ? lens(panel, 'reading') : null
            ])
            const main = more || shell
            const failures = [...new Set([...shell.failures, ...(more?.failures || [])])]
            const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
            if (!same(shell.skin, skin) || !same(main.skin, skin)) failures.push('skin sync')
            if (shell.size[0] !== width) failures.push('viewport width')
            const dims = { compact: [36, 42, 32], normal: [42, 48, 36], spacious: [48, 54, 40] }[
              density
            ]
            for (const [i, k] of ['.tab-bar', '.toolbar', '.url-input'].entries()) {
              const actual = shell.box[k]?.[3]
              if (Math.abs(dims[i] - actual) > 1 || !actual)
                failures.push('height ' + k + ' ' + actual + ' vs ' + dims[i])
            }
            const box = { ...shell.box, ...more?.box }
            if (previous && !same(previous, box)) failures.push('variant layout shift')
            previous = box
            const row = {
              id,
              box,
              colors: shell.colors,
              concrete: main.concrete,
              palette: shell.palette,
              min: Math.min(...Object.values(shell.colors), ...Object.values(main.concrete)),
              failures
            }
            check(!failures.length, { id, failures })
            results.push(row)
            const select = fast ? 'ocean' : featured[scene]
            if (
              density === 'normal' &&
              palette === select &&
              ((variant === 'lumen' && theme === 'dark') ||
                (variant === 'elegant' && theme === 'light'))
            ) {
              await sleep(100)
              await capture(panel || h.ui, id)
              if (panel && width === 1280) {
                await capture(article, 'article-' + variant)
                await capture(h.ui, 'reading-chrome-' + variant)
              }
            }
          }
        }
      }
    console.log('MEASURED', scene, width, results.length, 'issues', issues.length)
  }
}
async function typography() {
  const fontsFound = await h.ui.evaluate(async () => {
    const rows = []
    for (const face of document.fonts) {
      try {
        await face.load()
      } catch {}
      rows.push({ family: face.family, weight: face.weight, status: face.status })
    }
    return rows
  })
  fonts.push(...fontsFound)
  assert.ok(fonts.length >= 9 && fonts.every((f) => f.status === 'loaded'), JSON.stringify(fonts))
  h.mark('Bundled font faces decoded in Chromium (' + fonts.length + ')')
  for (const theme of modes)
    for (const color of [
      'indigo',
      'violet',
      'rose',
      'teal',
      'amber',
      'emerald',
      'sky',
      'crimson'
    ]) {
      await h.api('updateSettings', { themeColor: color, appearance: { themeMode: theme } })
      await h.ui.waitForFunction(
        ([theme, color]) =>
          document.documentElement.dataset.theme === theme &&
          document.documentElement.dataset.themeColor === color,
        [theme, color]
      )
      for (const palette of palettes) {
        await setSkin(palette, 'lumen')
        const res = await lens(h.ui, 'chrome')
        const ratios = Object.entries(res.colors)
          .filter(([k]) => k.includes('accent'))
          .map(([, v]) => v)
        const min = Math.min(...ratios)
        accents.push({ theme, palette, color, accent: res.accent, min })
        check(min >= 4.5, { theme, palette, color, min })
      }
    }
  await h.api('updateSettings', {
    themeColor: 'sky',
    appearance: { themeMode: 'dark' },
    personal: { layout: { aiDock: true } }
  })
  await setSkin('ocean', 'lumen')
}
async function main() {
  seed()
  await h.start()
  await h.launch()
  await h.ui.emulateMedia({ reducedMotion: 'reduce' })
  await h.api('updateSettings', {
    ai: { enabled: true, baseUrl: h.base + '/v1', model: 'local-test' }
  })
  await h.ui.locator('.card-link').first().waitFor()
  await h.size(1280, 800)
  await typography()
  for (const scene of Object.keys(scenes)) {
    await h.size(1280, 800)
    await matrix(scene, await open(scene))
  }
  assert.equal(
    results.length,
    Object.keys(scenes).length *
      palettes.length *
      modes.length *
      variants.length *
      densities.length *
      widths.length
  )
  const lowest = results.reduce((a, b) => (a.min < b.min ? a : b))
  console.log('LOWEST', lowest.id, lowest.min)
  assert.equal(issues.length, 0, 'visual measurements out of range')
  h.mark(
    results.length +
      ' rendered cases across five screens, two widths, both finishes and color modes'
  )
  h.mark(
    'Color tokens and sampled text contrast >= 4.5, reduced motion, no clipped tool buttons or shifted frame'
  )
  h.mark(accents.length + ' palette × emphasis color × lightness combinations')
}
main()
  .catch((err) => {
    console.error(err)
    process.exitCode = 1
  })
  .finally(() => h.finish({ fast, results, issues, gallery, fonts, accents }))
