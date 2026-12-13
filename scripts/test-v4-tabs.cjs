const assert = require('node:assert/strict')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const h = fixture('tabs')
const { api } = h
const active = async (id) =>
  until(async () => (await h.state()).activeTabId === id, 'active tab ' + id)
const order = async () => (await h.state()).tabs.map((t) => t.id)
const info = async (id) => (await h.state()).tabs.find((t) => t.id === id)
async function main() {
  await h.start()
  await h.launch()
  await h.size(1280, 830)
  const original = (await h.state()).activeTabId
  const a = await h.open(h.base + '/fixed')
  const b = await h.open(h.base + '/work')
  const c = await h.open(h.base + '/other')
  await api('closeTab', original)
  await api('togglePin', a.id)
  await until(async () => (await info(a.id))?.isPinned, 'pin')
  await api('moveTab', a.id, 99)
  await api('moveTab', c.id, -1)
  await until(async () => (await order()).join() === [a.id, c.id, b.id].join(), 'pinned boundary')
  h.mark('Out-of-range reorder requests preserve the fixed group')
  await api('workspaceSetAutoCollapse', false)
  await api('workspaceSetSidebarWidth', 218)
  await api('workspaceSetSidebarCollapsed', false)
  await api('updateSettings', { personal: { doubleClose: true, hoverPreview: true } })
  for (const [index, mode] of ['horizontal', 'vertical'].entries()) {
    await api('workspaceSetLayout', mode)
    const root = h.ui.locator(mode === 'horizontal' ? '.tabs-container' : '.vsidebar-tabs-area')
    await root.waitFor()
    const row = (id) => root.locator('[data-tab-id="' + id + '"]')
    const first = index ? b : c,
      second = index ? c : b
    await row(first.id).press('ArrowRight')
    await active(second.id)
    await row(second.id).press('Home')
    await active(a.id)
    await row(first.id).click()
    await active(first.id)
    await api('toggleMuteTab', first.id)
    await row(first.id).getByTitle('取消静音').click()
    await until(async () => !(await info(first.id)).isMuted, 'unmute')
    await row(first.id).dragTo(row(second.id))
    await until(
      async () => (await order()).join() === [a.id, second.id, first.id].join(),
      'real ' + mode + ' drag'
    )
    await row(first.id).click({ modifiers: ['Control'] })
    await row(second.id).click({ modifiers: ['Control'] })
    await h.ui.locator('.tab-batch').getByText('已选 2 项').waitFor()
    await row(first.id).click()
    h.mark(mode + ' tab keyboard navigation, unmute, native drag order and multiple selection')
  }
  await h.ui.mouse.move(440, 25)
  await api('switchTab', b.id)
  await active(b.id)
  await sleep(180)
  const image = await api('tabPreviewCapture', b.webContentsId)
  assert.ok(image?.startsWith('data:image/png;base64,'))
  await api('tabPreviewShow', { x: 0, y: 0, kind: 'image', image })
  await api('tabPreviewShow', { x: 1, y: 1, kind: 'newtab' })
  const preview = await h.app.evaluate(async ({ BrowserWindow, screen }) => {
    const win = BrowserWindow.getAllWindows().find((w) =>
      w.webContents.getURL().startsWith('data:text/html')
    )
    if (!win) return null
    const wc = win.webContents
    const area = screen.getDisplayMatching(win.getBounds()).workArea
    return {
      bounds: win.getBounds(),
      area,
      entries: wc.navigationHistory.length(),
      temporary: !wc.session.isPersistent(),
      hasImage: await wc.executeJavaScript(
        "!!document.querySelector('.bg') && getComputedStyle(document.querySelector('.bg')).backgroundImage.includes('data:image/jpeg')"
      )
    }
  })
  assert.ok(preview?.temporary)
  assert.equal(preview.entries, 1)
  assert.equal(preview.hasImage, true)
  const { bounds, area } = preview
  assert.ok(
    bounds.x >= area.x &&
      bounds.y >= area.y &&
      bounds.x + bounds.width <= area.x + area.width &&
      bounds.y + bounds.height <= area.y + area.height
  )
  await api('tabPreviewHide')
  await api('updateSettings', { personal: { hoverPreview: false } })
  assert.equal(await api('tabPreviewCapture', b.webContentsId), null)
  h.mark(
    'Preview fits in work area, uses bundled snow image, retains only current frame and honors opt-out even for cached captures'
  )
}
main()
  .finally(() => h.finish())
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
