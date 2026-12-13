const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { until, sleep } = require('./qa/harness.cjs')
const h = require('./qa/interaction.cjs')('gestures')
const save = path.join(h.dir, 'drag')
const api = h.api
const source = async () => (await h.state()).tabs.find((t) => t.url === h.base + '/source')
const active = async () => (await h.state()).activeTabId
const changed = (key, value) =>
  until(async () => (await source())[key] === value, key + ' ' + value)
async function main() {
  fs.mkdirSync(save)
  await h.start()
  await h.launch()
  await h.size(1260, 820)
  await api('updateSettings', {
    downloadPath: save,
    askWhereToSaveBeforeDownloading: false,
    search: {
      defaultEngine: 'custom',
      customEngine: { name: 'Test', urlTemplate: h.base + '/search?q=%s' }
    },
    personal: {
      wheel: true,
      gestures: { X1: 'mute', X2: 'pin', blank: 'mute', R: 'mute' },
      superDrag: true
    }
  })
  const tab = await h.open(h.base + '/source')
  const p = await h.find((t) => t.url() === tab.url)
  await p.locator('#photo').waitFor()
  await p.evaluate(() => {
    window.dragEvents = []
    for (const key of ['dragstart', 'drop', 'dragend', 'dragover'])
      document.addEventListener(
        key,
        (e) => {
          if (window.dragEvents.length < 16)
            window.dragEvents.push([
              key,
              e.target.id,
              e.altKey,
              e.isTrusted,
              window.getSelection()?.toString(),
              e.defaultPrevented
            ])
        },
        true
      )
    const drop = document.querySelector('#drop')
    drop.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    document
      .querySelector('#link')
      .dispatchEvent(new DragEvent('dragstart', { bubbles: true, altKey: true }))
    drop.dispatchEvent(new DragEvent('drop', { bubbles: true, altKey: true, clientX: 500 }))
  })
  await p.locator('#field').dblclick()
  await sleep(220)
  assert.ok(!(await source()).isMuted)
  assert.ok(!(await h.state()).tabs.some((t) => t.url.endsWith('/dropped')))
  await p.locator('#drop').dblclick()
  await changed('isMuted', true)
  h.mark(
    'Only trusted double clicks on a blank area trigger the selected action, editable fields are left alone'
  )
  const sendSide = async (command) =>
    assert.equal(
      await h.app.evaluate(({ BaseWindow }, cmd) => {
        let prevented = false
        const w = BaseWindow.getAllWindows().find((w) => w.contentView.children.length >= 2)
        w.emit(
          'app-command',
          {
            preventDefault() {
              prevented = true
            }
          },
          cmd
        )
        return prevented
      }, command),
      true
    )
  await sendSide('browser-backward')
  await changed('isMuted', false)
  await sendSide('browser-forward')
  await changed('isPinned', true)
  await sendSide('browser-forward')
  await changed('isPinned', false)
  h.mark('Both Windows mouse side command mappings update the active tab')
  const rect = await p.locator('#drop').boundingBox()
  await p.mouse.move(rect.x + 50, rect.y + 50)
  await p.mouse.down({ button: 'right' })
  await p.mouse.move(rect.x + 220, rect.y + 50, { steps: 8 })
  await p.mouse.up({ button: 'right' })
  await changed('isMuted', true)
  assert.equal(await p.locator('#zhi-gesture-trail').count(), 0)
  h.mark('Right button direction gestures execute once and clean up the trail')
  async function drag(selector, check, label) {
    await p.evaluate(() => {
      window.dragEvents = []
    })
    const src = await p.locator(selector).boundingBox()
    const x = src.x + Math.min(30, src.width / 2)
    const y = src.y + src.height / 2
    await p.mouse.move(x, y)
    await p.mouse.down()
    if (selector === '#text') await sleep(350)
    await p.mouse.move(x + 35, y, { steps: 3 })
    await p.keyboard.down('Alt')
    try {
      await p.mouse.move(rect.x + 80, rect.y + 52, { steps: 4 })
      await p.mouse.up()
      await until(check, label, 4200)
    } catch (e) {
      console.log(
        'drag diagnostics',
        await p.evaluate(() => window.dragEvents),
        await p.evaluate(() => window.getSelection()?.toString())
      )
      throw e
    } finally {
      await p.keyboard.up('Alt')
    }
    assert.equal(await active(), tab.id)
  }
  const exists = (url) => async () =>
    (await h.state()).tabs.some((t) => t.url === url && !t.isLoading && !t.error)
  await drag('#link', exists(h.base + '/dropped'), 'background link')
  await p.locator('#text').evaluate((el) => {
    const range = document.createRange()
    range.selectNodeContents(el)
    const sel = window.getSelection()
    sel.removeAllRanges()
    sel.addRange(range)
  })
  await drag('#text', exists(h.base + '/search?q=Zhi%20selected%2045'), 'selection search')
  await p.evaluate(() => window.getSelection().removeAllRanges())
  await drag('#photo', () => fs.existsSync(path.join(save, 'sun.png')), 'natural image download')
  assert.deepEqual(
    fs.readFileSync(path.join(save, 'sun.png')),
    fs.readFileSync(path.join(__dirname, '../resources/icon.png'))
  )
  h.mark(
    'Alt dragging a link or selection opens a background page and dragging an image saves the exact bytes'
  )
  const tabBar = h.ui.locator('.tabs-container')
  await tabBar.hover()
  await h.ui.mouse.wheel(0, 120)
  await until(async () => (await active()) !== tab.id, 'wheel to next tab')
  await sleep(180)
  await h.ui.mouse.wheel(0, -120)
  await until(async () => (await active()) === tab.id, 'wheel to previous tab')
  await api('updateSettings', { personal: { wheel: false, superDrag: false, gestures: {} } })
  await sleep(250)
  await h.ui.mouse.wheel(0, 120)
  await sleep(200)
  assert.equal(await active(), tab.id)
  await p.locator('#drop').dblclick()
  await sleep(170)
  assert.ok((await source()).isMuted)
  h.mark('Tab wheel cycles forward and back, disabling wheel and gestures takes effect live')
}
main()
  .catch((err) => {
    console.error(err)
    process.exitCode = 1
  })
  .finally(() => h.finish())
