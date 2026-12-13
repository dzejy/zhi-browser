const { fixture, until, sleep } = require('./qa/harness.cjs')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { pathToFileURL } = require('node:url')
const hits = []
const h = fixture('privacy', (req, res) => {
  hits.push(req.url)
  res.setHeader('Content-Type', 'text/html;charset=utf-8')
  res.end('<title>' + req.url + '</title><link rel=icon href="data:,"><textarea></textarea>')
})
const api = h.api
const split = () => api('splitViewGetState')
async function main() {
  await h.start()
  await h.launch()
  await h.size(1230, 810)
  const regular = await h.open(h.base + '/regular')
  const closed = await h.open(h.base + '/closed')
  await api('closeTab', closed.id)
  await until(async () => (await h.state()).recentlyClosed.some((row) => row.id === closed.id))
  const right = h.base + '/right'
  assert.ok((await api('splitViewOpen', right)).success)
  await h.ui.locator('.split-view-bar').waitFor()
  const rightInfo = async () =>
    h.app.evaluate(({ BaseWindow }, url) => {
      const view = BaseWindow.getAllWindows()
        .flatMap((w) => w.contentView.children)
        .find((v) => v.webContents?.getURL() === url)
      return (
        view && {
          id: view.webContents.id,
          visible: view.getVisible(),
          muted: view.webContents.isAudioMuted()
        }
      )
    }, right)
  const original = await rightInfo()
  assert.ok(original.visible && !original.muted)
  const rightPage = await h.find((p) => p.url() === right)
  await rightPage.locator('textarea').fill('preserved right draft')
  const privateUrl = h.base + '/incog-unique'
  assert.ok((await api('incognitoNewTab', privateUrl)).success)
  const priv = await until(async () =>
    (await h.state()).tabs.find((t) => t.isIncognito && t.url === privateUrl && !t.isLoading)
  )
  await until(
    async () => !(await split()).active && (await h.ui.locator('.split-view-bar').count()) === 0,
    'hidden split'
  )
  assert.deepEqual(await rightInfo(), { id: original.id, visible: false, muted: true })
  assert.deepEqual(await split(), { active: false, rightUrl: null })
  assert.deepEqual((await h.state()).recentlyClosed, [])
  await api('restoreClosed', closed.id)
  assert.equal(await api('splitViewNavigate', h.base + '/never-leave-private'), false)
  assert.equal(await api('splitViewReload'), false)
  assert.equal(await api('splitViewSwap'), false)
  await sleep(140)
  assert.equal(hits.filter((p) => p === '/closed').length, 1)
  assert(!hits.includes('/never-leave-private'))
  assert.equal((await h.state()).activeTabId, priv.id)
  h.mark(
    'A private tab hides and mutes the existing regular split, blocks split navigation and omits regular closed tabs'
  )
  assert.equal(await api('tabPreviewCapture', priv.webContentsId), null)
  assert.equal(await api('tabPreviewCapture', regular.webContentsId), null)
  h.mark(
    'The preview service rejects both private screenshots and requests across the privacy boundary'
  )
  const uniqueFile = path.join(h.dir, 'incognito-file-071.html')
  fs.writeFileSync(uniqueFile, '<title>Private-only file</title>')
  await h.app.evaluate(({ Menu, dialog }, file) => {
    const visit = (menu) => menu?.items.flatMap((i) => [i, ...(visit(i.submenu) || [])])
    const item = visit(Menu.getApplicationMenu()).find((i) => i.label === '打开文件')
    if (!item) throw Error('missing file menu')
    const original = dialog.showOpenDialog
    dialog.showOpenDialog = async () => ({ canceled: false, filePaths: [file] })
    try {
      item.click()
    } finally {
      dialog.showOpenDialog = original
    }
  }, uniqueFile)
  const local = await until(
    async () =>
      (await h.state()).tabs.find((t) => t.url === pathToFileURL(uniqueFile).href && !t.isLoading),
    'private local file'
  )
  assert(local.isIncognito)
  const partition = await h.app.evaluate(
    ({ webContents }, ids) => ids.map((id) => webContents.fromId(id).session.isPersistent()),
    [priv.webContentsId, local.webContentsId]
  )
  assert.deepEqual(partition, [false, false])
  h.mark('Open File menu inherits the initiating temporary session')
  await api('switchTab', regular.id)
  await until(
    async () => (await split()).active && (await h.ui.locator('.split-view-bar').count()) === 1,
    'resume prior split'
  )
  assert.deepEqual(await rightInfo(), original)
  assert.equal(await rightPage.locator('textarea').inputValue(), 'preserved right draft')
  assert.equal(hits.filter((p) => p === '/right').length, 1)
  assert((await h.state()).recentlyClosed.some((row) => row.id === closed.id))
  await api('splitViewClose')
  h.mark('Switch back restores the same view, audio and unsent draft with no reload')
  await h.stop()
  for (const file of ['session.json', 'history.json', 'history.sqlite']) {
    const content = fs.readFileSync(path.join(h.data, file))
    for (const tag of ['incognito-file-071', 'incog-unique', 'Private-only file'])
      assert(!content.includes(tag), file + ' contains a private marker')
  }
  h.mark('No private file or page in session, history database or downgrade copy')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish())
