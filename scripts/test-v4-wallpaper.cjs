const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const h = fixture('wallpaper')
const samples = []
const picker = () => h.ui.locator('input[aria-label="选择本地背景"]')
const current = () =>
  h.ui.locator('.newtab-page .bg-layer').evaluate((el) => el.style.backgroundImage)
const show = async () => {
  await h.ui.locator('.settings-btn').click()
  await h.ui.locator('.settings-drawer').waitFor()
}
const close = async () => {
  await h.ui.keyboard.press('Escape')
  await h.ui.locator('.settings-drawer').waitFor({ state: 'detached' })
}
const layout = async (changes) => h.api('updateSettings', { personal: { layout: changes } })
async function contrast(home, width, background) {
  await layout({ home, wallpaper: background })
  await h.ui
    .locator('.newtab-page[data-home=' + home + '][data-background=' + background + ']')
    .waitFor()
  await h.size(width, width === 600 ? 610 : 800)
  await sleep(180)
  const areas = await h.ui.evaluate(async (white) => {
    await document.fonts.ready
    const stage = document.querySelector('.newtab-page')
    const style = document.createElement('style')
    style.id = 'contrastMask'
    style.textContent =
      '.newtab-page .snow-canvas{display:none!important}' +
      (white ? '.newtab-page .bg-layer{background:white!important}' : '')
    document.head.append(style)
    const group = stage.querySelector('.datetime-display')
    const walker = document.createTreeWalker(group, NodeFilter.SHOW_TEXT)
    const boxes = []
    let text
    while ((text = walker.nextNode())) {
      if (!text.data.trim()) continue
      const range = document.createRange()
      range.selectNodeContents(text)
      for (const { x, y, width, height } of range.getClientRects()) {
        if (width > 0 && height > 0)
          boxes.push({
            x,
            y,
            width,
            height,
            font: parseFloat(getComputedStyle(text.parentElement).fontSize)
          })
      }
    }
    style.textContent +=
      '.datetime-display,.datetime-display *{color:transparent!important;border-color:transparent!important;text-shadow:none!important}'
    return boxes
  }, background === 'custom')
  const png = await h.ui.screenshot({ type: 'png' })
  const pixels = await h.ui.evaluate(
    async ({ data, areas }) => {
      const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0))
      const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }))
      const ctx = new OffscreenCanvas(bitmap.width, bitmap.height).getContext('2d', {
        willReadFrequently: true
      })
      ctx.drawImage(bitmap, 0, 0)
      const k = bitmap.width / innerWidth
      bitmap.close()
      const linear = (v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
      const result = areas.map(({ x, y, width, height, font }) => {
        const { data } = ctx.getImageData(x * k, y * k, width * k, height * k)
        let brightest = 0
        for (let i = 0; i < data.length; i += 4) {
          const value =
            0.2126 * linear(data[i] / 255) +
            0.7152 * linear(data[i + 1] / 255) +
            0.0722 * linear(data[i + 2] / 255)
          brightest = Math.max(brightest, value)
        }
        return { size: Math.round(font), contrast: +(1.05 / (0.05 + brightest)).toFixed(3) }
      })
      document.querySelector('#contrastMask').remove()
      return result
    },
    { data: png.toString('base64'), areas }
  )
  assert(pixels.length >= 3)
  samples.push({ home, width, background, pixels })
  console.log('MEASURED', home, width, background, pixels.map((p) => p.contrast).join(' '))
  if (background === 'default' && width === 1280)
    await h.ui.screenshot({ path: path.join(h.artifactDir, home + '-home.png') })
}
async function main() {
  await h.start()
  await h.launch()
  await show()
  const pause = h.ui.getByRole('switch', { name: '暂停雪花' })
  if (!(await pause.isChecked())) await pause.check()
  await picker().setInputFiles({
    name: 'not-a-real-image.png',
    mimeType: 'image/png',
    buffer: Buffer.from('not an image')
  })
  await h.ui.getByText(/未能保存，请使用/).waitFor()
  assert.equal((await h.api('getSettings')).personal.layout.wallpaper, 'default')
  await picker().setInputFiles({
    name: 'private-fixture-001.png',
    mimeType: 'image/png',
    buffer: fs.readFileSync(path.join(__dirname, '../resources/icon.png'))
  })
  await until(async () => (await current()).includes('blob:'), 'custom photo loaded')
  await close()
  assert.doesNotMatch(
    fs.readFileSync(path.join(h.data, 'preferences.json'), 'utf8'),
    /private-fixture-001|data:image\/|blob:/
  )
  const metadata = () =>
    h.ui.evaluate(async () => {
      const db = await new Promise((resolve, reject) => {
        const op = indexedDB.open('zhi-home')
        op.onsuccess = () => resolve(op.result)
        op.onerror = reject
      })
      const file = await new Promise((resolve, reject) => {
        const op = db.transaction('images').objectStore('images').get('home')
        op.onsuccess = () => resolve(op.result)
        op.onerror = reject
      })
      db.close()
      if (!file) return null
      const decoded = await createImageBitmap(file)
      const hash = Array.from(
        new Uint8Array(await crypto.subtle.digest('SHA-256', await file.arrayBuffer()))
      )
      const info = { width: decoded.width, height: decoded.height, type: file.type, hash }
      decoded.close()
      return info
    })
  const first = await metadata()
  assert.equal(first.type, 'image/webp')
  assert(Math.max(first.width, first.height) <= 2880)
  await h.stop()
  await h.launch()
  await until(async () => (await current()).includes('blob:'), 'photo survived restart')
  assert.deepEqual(await metadata(), first)
  h.mark(
    'Invalid pictures rejected, WebP loaded after restart with no file path or image data in preferences'
  )
  await show()
  const prefs = path.join(h.data, 'preferences.json')
  fs.renameSync(prefs, prefs + '.saved')
  fs.mkdirSync(prefs)
  try {
    await h.ui.getByRole('button', { name: '移除本地图片' }).click()
    await h.ui.getByText(/未能保存/).waitFor()
    assert.deepEqual(await metadata(), first)
    assert.equal((await h.api('getSettings')).personal.layout.wallpaper, 'custom')
  } finally {
    fs.rmdirSync(prefs)
    fs.renameSync(prefs + '.saved', prefs)
  }
  await close()
  h.mark('Failed preference commit retains the prior image hash and the previous active wallpaper')
  for (const width of [600, 1280])
    for (const home of ['classic', 'snowline'])
      for (const bg of ['default', 'solid', 'custom']) {
        await contrast(home, width, bg)
      }
  await show()
  await h.ui.getByRole('button', { name: '移除本地图片' }).click()
  await until(async () => (await current()) === '' && (await metadata()) === null, 'clear photo')
  await close()
  assert.equal((await h.api('getSettings')).personal.layout.wallpaper, 'default')
  h.mark('Removing the wallpaper clears the IndexedDB object and restores the bundled background')
  const low = samples.filter((s) => s.pixels.some((p) => p.contrast < (p.size >= 24 ? 3 : 4.5)))
  assert.equal(low.length, 0, 'clock over low-contrast areas')
  h.mark(
    'Lightest background pixel below each time and date glyph box meets 3.0 large and 4.5 normal text contrast'
  )
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish({ samples }))
