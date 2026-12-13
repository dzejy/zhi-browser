const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const hits = {}
const images = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/azsAAAAASUVORK5CYII=',
  'base64'
)
const samples = {
  '/pixel.png': ['image/png', images],
  '/report.docx': [
    'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    Buffer.alloc(120000, 53)
  ],
  '/note.pdf': ['application/pdf', Buffer.alloc(31, 8)],
  '/stream.mp4': ['video/mp4', Buffer.from('video')],
  '/radio.mp3': ['audio/mpeg', Buffer.from('audio')],
  '/data.zip': ['application/zip', Buffer.from('zip')]
}
const h = fixture('sniffer', (req, res) => {
  const url = req.url
  res.setHeader('Cache-Control', 'no-store')
  hits[url] = (hits[url] || 0) + 1
  if (samples[url]) {
    const [type, body] = samples[url]
    res.setHeader('Content-Type', type)
    res.setHeader('Content-Length', body.length)
    return res.end(body)
  }
  if (url != '/page' && url != '/another') {
    res.statusCode = 404
    return res.end()
  }
  const urls =
    url === '/page' ? [...Object.keys(samples), '/pixel.png', '/missing.jpg'] : ['/stream.mp4']
  res.setHeader('Content-Type', 'text/html')
  res.end(
    '<title>Local</title><link rel="icon" href="data:,"><script>Promise.all(' +
      JSON.stringify(urls) +
      '.map(u=>fetch(u).then(r=>r.arrayBuffer()))).then(()=>document.title="Ready")</script>'
  )
})
async function main() {
  await h.start()
  await h.launch()
  await h.api('updateSettings', {
    downloadPath: path.join(h.dir, 'inbox'),
    askWhereToSaveBeforeDownloading: false
  })
  const tab = await h.open(h.base + '/page')
  await until(async () => (await h.api('snifferGetResources')).length === 6, 'six unique resources')
  const panel = await h.panel('sniffer')
  const list = panel.locator('.resource-list')
  const rows = list.locator('article')
  await until(async () => (await rows.count()) === 6, 'six rows in panel')
  const resourceKinds = (await h.api('snifferGetResources')).map((x) => x.resourceType).sort()
  assert.deepEqual(resourceKinds, ['archive', 'audio', 'document', 'document', 'image', 'video'])
  assert.equal(hits['/pixel.png'], 2)
  await panel.getByLabel('资源类型').selectOption('image')
  assert.equal(await rows.count(), 1)
  await rows.getByText('预览', { exact: true }).click()
  await until(
    () => rows.locator('img').evaluate((el) => el.complete && el.naturalWidth === 1),
    'actual image preview'
  )
  assert.equal(hits['/pixel.png'], 3)
  assert.equal((await h.api('snifferGetResources')).length, 6)
  await panel.getByLabel('资源类型').selectOption('document')
  await panel.getByLabel('资源大小').selectOption('102400')
  assert.equal(await rows.count(), 1)
  await panel.getByLabel('资源大小').selectOption('0')
  await panel.getByRole('searchbox').fill('note')
  assert.equal(await rows.count(), 1)
  await panel.getByRole('searchbox').fill('')
  await panel.getByLabel('全选结果').check()
  await panel.screenshot({ path: path.join(h.artifactDir, 'sniffer.png') })
  await panel.getByText('下载所选 · 2').click()
  await until(
    async () => (await h.api('getDownloads')).filter((t) => t.state === 'completed').length === 2,
    'two files'
  )
  for (const name of ['note.pdf', 'report.docx'])
    assert.deepEqual(fs.readFileSync(path.join(h.dir, 'inbox', name)), samples['/' + name][1])
  h.mark(
    'Classify five categories, de-duplicate requests, preview one image, filter and batch-save exact files'
  )
  await h.api('hidePanel')
  const other = await h.open(h.base + '/another')
  await until(async () => (await h.api('snifferGetResources')).length === 1, 'only the second tab')
  await h.panel('sniffer')
  await until(async () => (await rows.count()) === 1, 'second tab only')
  assert.equal((await h.api('snifferGetResourcesForTab', tab.webContentsId)).length, 6)
  await panel.locator('.resource-filters').getByText('清空', { exact: true }).click()
  await until(async () => (await rows.count()) === 0, 'clear tab')
  assert.equal((await h.api('snifferGetResourcesForTab', tab.webContentsId)).length, 6)
  await h.api('hidePanel')
  await h.api('closeTab', other.id)
  await h.api('incognitoNewTab', h.base + '/page')
  await until(
    async () => (await h.state()).tabs.some((t) => t.isIncognito && t.title === 'Ready'),
    'private fixture'
  )
  assert.deepEqual(await h.api('snifferGetResources'), [])
  await sleep(100)
  h.mark('Isolated tab routing, scoped clear, no collection on private pages')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish())
