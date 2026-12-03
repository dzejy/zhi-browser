// Measure real panel text against adjacent screenshot pixels, without using a personal profile.
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const assert = require('node:assert/strict')
const { _electron } = require('playwright')
const { PNG } = require('playwright-core/lib/utilsBundle')
const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-panel-contrast-'))
const output = path.join(root, 'tmp-qa-ui', 'settings-contrast')
const stage = process.argv.includes('--baseline') ? 'before' : 'after'
const samples = []
let app
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

function luminance(rgb) {
  const linear = rgb.map((channel) => {
    const value = channel / 255
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
}

function contrast(a, b) {
  const first = luminance(a),
    second = luminance(b)
  return +((Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05)).toFixed(2)
}

async function pageFor(selector) {
  for (let n = 0; n < 100; n++) {
    for (const page of app.context().pages()) {
      if (!page.isClosed() && (await page.locator(selector).count())) return page
    }
    await sleep(100)
  }
  throw new Error('Missing ' + selector)
}

async function measure(panel, variant, mode, skin, section, selectors) {
  const positions = await panel.evaluate((selectors) => {
    return selectors.map((selector) => {
      const node = document.querySelector(selector)
      const range = document.createRange()
      range.selectNodeContents(node)
      const rect = range.getClientRects()[0]
      const computed = getComputedStyle(node)
      const canvas = document.createElement('canvas').getContext('2d')
      const rgb = (color) => {
        canvas.clearRect(0, 0, 1, 1)
        canvas.fillStyle = color
        canvas.fillRect(0, 0, 1, 1)
        return [...canvas.getImageData(0, 0, 1, 1).data].slice(0, 3)
      }
      const probe = document.createElement('span')
      probe.style.cssText = 'position:absolute;visibility:hidden'
      node.appendChild(probe)
      const tokens = {}
      for (const token of [
        '--text-secondary',
        '--text-primary',
        '--fg-muted',
        '--fg-2',
        '--t-normal'
      ]) {
        if (!computed.getPropertyValue(token).trim()) continue
        probe.style.color = 'var(' + token + ')'
        tokens[token] = rgb(getComputedStyle(probe).color)
      }
      probe.remove()
      return {
        selector,
        text: node.textContent,
        font: computed.fontSize,
        color: rgb(computed.color),
        tokens,
        x: rect.left >= 4 ? rect.left - 3 : rect.right + 3,
        y: rect.top + rect.height / 2,
        width: innerWidth,
        height: innerHeight
      }
    })
  }, selectors)
  const encoded = await app.evaluate(async ({ webContents }, url) => {
    const view = webContents.getAllWebContents().find((item) => item.getURL() === url)
    return (await view.capturePage()).toPNG().toString('base64')
  }, panel.url())
  const bytes = Buffer.from(encoded, 'base64')
  fs.writeFileSync(
    path.join(output, [stage, variant, mode, skin, section].join('-') + '.png'),
    bytes
  )
  const png = PNG.sync.read(bytes)
  for (const { selector, text, font, color, tokens, x, y, width, height } of positions) {
    assert.ok(x > 0 && x < width && y > 0 && y < height, 'sample outside panel: ' + selector)
    const px = Math.floor((x * png.width) / width),
      py = Math.floor((y * png.height) / height)
    const colors = [-1, 0, 1].map((offset) => {
      const start = ((py + offset) * png.width + px) * 4
      return [...png.data.subarray(start, start + 3)]
    })
    const background = colors[1].map(
      (_, channel) => colors.map((c) => c[channel]).sort((a, b) => a - b)[1]
    )
    const tokenContrast = Object.fromEntries(
      Object.entries(tokens).map(([key, value]) => [key, contrast(value, background)])
    )
    if (skin === 'light-palette')
      assert.ok(luminance(background) > 0.7, 'expected a light panel surface')
    samples.push({
      variant,
      mode,
      skin,
      section,
      selector,
      text,
      font,
      color,
      background,
      contrast: contrast(color, background),
      tokenContrast
    })
  }
}

async function main() {
  fs.mkdirSync(output, { recursive: true })
  const globalDefaults = fs.readFileSync(path.join(root, 'src/main/shortcuts/defaults.ts'), 'utf8')
  const shortcuts = [...globalDefaults.matchAll(/entry\('([^']+)',[^\n]+, 'global'\)/g)].map(
    (m) => ({ id: m[1], enabled: false })
  )
  assert.ok(shortcuts.length >= 10)
  fs.writeFileSync(path.join(profile, 'shortcuts.json'), JSON.stringify({ shortcuts }))
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RENDERER_URL
  delete env.ELECTRON_RUN_AS_NODE
  const launch = async () => {
    app = await _electron.launch({
      args: ['--user-data-dir=' + profile, process.env.ZHI_NOTES_QA_ENTRY || '.'],
      cwd: root,
      env
    })
    return pageFor('.browser-shell')
  }
  let shell = await launch()
  assert.equal(
    path.dirname((await shell.evaluate(() => window.api.getAboutInfo())).userDataPath),
    profile
  )
  const nativeId = (await shell.evaluate(() => window.api.themesGetActive())).id
  const brightId = (
    await shell.evaluate(() =>
      window.api.themesCreateCustom({
        name: 'QA Light Panel',
        colors: {
          frame: '#f2f4f7',
          toolbar: '#f5f7fa',
          tab_text: '#202631',
          tab_background_text: '#485767'
        }
      })
    )
  ).id
  for (const variant of ['lumen', 'elegant']) {
    if ((await shell.locator('html').getAttribute('data-ui-variant')) !== variant) {
      await shell.locator('.ui-visual-mode-btn').click()
      await shell.waitForFunction(
        (variant) => localStorage.getItem('zhi.ui.visualMode') === variant,
        variant
      )
      await app.close()
      shell = await launch()
    }
    for (const [mode, skin] of [
      ['dark', 'builtin'],
      ['light', 'builtin'],
      ['light', 'light-palette']
    ]) {
      const theme = skin === 'builtin' ? nativeId : brightId
      await shell.evaluate((id) => window.api.themesActivate(id), theme)
      await shell.evaluate(
        (mode) => window.api.updateSettings({ appearance: { themeMode: mode } }),
        mode
      )
      await shell.evaluate(() => window.api.showPanel('settings'))
      const panel = await pageFor('.panel-only-shell .settings-list .settings-copy p')
      await panel
        .locator(
          'html[data-ui-variant="' +
            variant +
            '"][data-theme="' +
            mode +
            '"] .settings-list .settings-copy p'
        )
        .first()
        .waitFor()
      await sleep(650)
      await measure(panel, variant, mode, skin, 'general', [
        '.settings-list .settings-copy p',
        '.settings-list .settings-group-title'
      ])
      await shell.evaluate(() => window.api.showPanel('ai'))
      const ai = await pageFor('.ai-settings-icon')
      await ai.locator('.ai-settings-icon').waitFor()
      if (!(await ai.locator('.settings-desc').count()))
        await ai.locator('.ai-settings-icon').click()
      await ai
        .locator(
          'html[data-ui-variant="' + variant + '"][data-theme="' + mode + '"] .settings-desc'
        )
        .first()
        .waitFor()
      await sleep(400)
      await measure(ai, variant, mode, skin, 'ai', ['.ai-settings-section .settings-desc'])
      await ai.locator('.panel-close').first().click()
    }
  }
}
main()
  .catch((error) => {
    console.error(error)
    process.exitCode = 1
  })
  .finally(async () => {
    if (app) await app.close()
    const failed = samples.filter((row) => row.contrast < 4.5).length
    fs.writeFileSync(
      path.join(output, stage + '.json'),
      JSON.stringify({ passed: samples.length - failed, failed, samples }, null, 2)
    )
    console.table(
      samples.map(({ variant, mode, skin, selector, contrast, tokenContrast }) => ({
        variant,
        mode,
        skin,
        selector,
        contrast,
        secondary: tokenContrast['--text-secondary'],
        primary: tokenContrast['--text-primary']
      }))
    )
    if (failed || samples.length !== 18) process.exitCode = 1
    if (
      path.dirname(profile) === path.resolve(os.tmpdir()) &&
      path.basename(profile).startsWith('zhi-panel-contrast-')
    )
      fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  })
