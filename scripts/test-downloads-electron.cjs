// Run against a built app using a disposable profile, real Chromium transport, and localhost only.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { once } = require('node:events')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-dl-qa-'))
const profile = path.join(tmp, 'profile')
const dest = path.join(tmp, 'output')
fs.mkdirSync(profile)
fs.mkdirSync(dest)
const source = Buffer.alloc(1024 * 1024 + 137)
for (let i = 0; i < source.length; i++) source[i] = i % 239
const oldBytes = Buffer.from('Existing file must survive a cancelled or failed transfer.')
const requests = new Map()
const responses = new Set()
const held = new Map()
const results = []
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))
async function until(fn, description, ms = 8000) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    const result = await fn()
    if (result) return result
    await sleep(35)
  }
  throw new Error('Timed out: ' + description)
}
const server = http.createServer((req, res) => {
  const route = req.url.split('?')[0]
  responses.add(res)
  res.on('close', () => responses.delete(res))
  res.setHeader('Cache-Control', 'no-store')
  res.setHeader('Content-Type', 'application/octet-stream')
  if (route === '/sniffer-page' || route === '/plain-page') {
    res.setHeader('Content-Type', 'text/html')
    res.end(route === '/plain-page' ? '<title>Empty fixture</title>' :
      '<title>Resource fixture</title><script>Promise.all(["/doc.pdf","/doc.pdf","/missing.mp4"].map(u => fetch(u).then(r=>r.text()))).then(()=>document.title="done")</script>')
    return
  }
  if (route === '/doc.pdf') { res.end('Synthetic document fixture'); return }
  if (route === '/missing.mp4') { res.writeHead(404); res.end('missing'); return }
  if (req.method === 'HEAD') {
    if (route === '/nohead') { res.writeHead(405); res.end(); return }
    if (route !== '/unknown') res.setHeader('Content-Length', String(source.length))
    if (['/range', '/ignore-range', '/bad-range', '/pause-range'].includes(route)) {
      res.setHeader('Accept-Ranges', 'bytes')
      res.setHeader('ETag', '"sample-v1"')
    }
    res.end()
    return
  }
  requests.set(route, (requests.get(route) || 0) + 1)
  if (route === '/held' || route === '/native') {
    res.setHeader('Content-Length', source.length)
    res.setHeader('Content-Disposition', 'attachment; filename="simultaneous.bin"')
    res.write(source.subarray(0, 64))
    const items = held.get(route) || []
    items.push(res)
    held.set(route, items)
    return
  }
  if (route === '/error') { res.writeHead(502); res.end('offline'); return }
  if (route === '/stall') { res.writeHead(200); res.write(source.subarray(0, 64)); return }
  if (route === '/cut') {
    res.writeHead(200, { 'Content-Length': source.length })
    res.write(source.subarray(0, 128))
    setTimeout(() => res.destroy(), 80)
    return
  }
  if (req.headers.range && ['/range', '/bad-range', '/pause-range'].includes(route)) {
    const [, lo, hi] = /^bytes=(\d+)-(\d+)$/.exec(req.headers.range)
    const start = Number(lo), end = Number(hi)
    const bytes = source.subarray(start, end + 1)
    res.writeHead(206, { 'Accept-Ranges': 'bytes', 'ETag': '"sample-v1"',
      'Content-Length': bytes.length,
      'Content-Range': 'bytes ' + (route === '/bad-range' ? Number(lo) + 1 : lo) + '-' + hi + '/' + source.length })
    if (route === '/pause-range') { res.write(bytes.subarray(0, 4096)); return }
    res.end(bytes)
    return
  }
  if (route === '/unknown') { res.write(source.subarray(0, 256)); res.end(source.subarray(256)); return }
  res.setHeader('Content-Length', source.length)
  res.end(source)
})

async function test(name, fn) {
  try { await fn(); results.push({ name, ok: true }) }
  catch (error) { results.push({ name, ok: false, error: error.message }); process.exitCode = 1 }
}
async function main() {
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const base = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1', NODE_ENV: 'production' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  const app = await _electron.launch({ args: ['--user-data-dir=' + profile, process.env.ZHI_QA_MAIN || '.'], env, cwd: root })
  let closed = false
  try {
    const page = await app.firstWindow()
    await page.waitForFunction(() => !!window.api?.builtinDownloadStart)
    assert.equal(path.dirname((await page.evaluate(() => window.api.getAboutInfo())).userDataPath), profile)
    const api = (method, arg) => page.evaluate(([name, value]) => window.api[name](value), [method, arg])
    const start = async (route, name, threads = 1) => {
      const r = await api('builtinDownloadStart', { url: base + route, savePath: path.join(dest, name), threads })
      if (!r.success) throw new Error(r.error)
      return r.id
    }
    const terminal = id => until(async () => {
      const task = await api('builtinDownloadGetTask', id)
      return ['completed', 'error'].includes(task?.status) && task
    }, 'transfer completion')
    function checkBytes(filename) {
      const bytes = fs.readFileSync(path.join(dest, filename))
      // Compare lengths before content so assertion messages never dump a large fixture.
      assert.equal(bytes.length, source.length)
      assert.ok(bytes.equals(source), 'byte-for-byte output mismatch')
    }
    await test('sniffer classifies and deduplicates a document, skips a 404, then clears the previous page', async () => {
      await api('createTab', base + '/sniffer-page')
      const wcId = await until(() => app.evaluate(({webContents}, url) =>
        webContents.getAllWebContents().find(w => w.getURL() === url && w.getTitle() === 'done')?.id,
        base + '/sniffer-page'), 'resource fixture completion')
      const resources = await api('snifferGetResourcesForTab', wcId)
      assert.deepEqual(resources.map(r => [r.filename, r.resourceType]), [['doc.pdf', 'document']])
      if (process.argv.includes('--capture')) {
        await api('showPanel', 'sniffer')
        const screenshot = await until(() => app.evaluate(async ({webContents}) => {
          const panel = webContents.getAllWebContents().find(w => w.getURL().includes('panel=true'))
          if (!panel || !await panel.executeJavaScript("document.querySelector('.sniffer-panel')?.textContent.includes('doc.pdf')")) return null
          return (await panel.capturePage()).toPNG().toString('base64')
        }), 'rendered sniffer panel')
        const evidence = path.join(root, 'tmp-qa-ui', 'robustness')
        fs.mkdirSync(evidence, {recursive: true})
        fs.writeFileSync(path.join(evidence, 'sniffer-electron.png'), Buffer.from(screenshot, 'base64'))
        await api('hidePanel')
      }
      await api('openUrl', base + '/plain-page')
      await until(() => app.evaluate(({webContents}, [id,url]) => webContents.fromId(id)?.getURL() === url,
        [wcId, base + '/plain-page']), 'same tab committed another document')
      assert.deepEqual(await api('snifferGetResourcesForTab', wcId), [])
    })
    if (process.argv.includes('--sniffer')) return
    await test('cancel stalled transfer preserves existing file and closes the request', async () => {
      const name = 'preserve.txt'
      fs.writeFileSync(path.join(dest, name), oldBytes)
      const id = await start('/stall', name)
      await until(() => requests.has('/stall'), 'server received stalled request')
      assert.ok((await api('builtinDownloadCancel', id)).success)
      assert.ok(fs.existsSync(path.join(dest, name)), 'prior file was removed')
      assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes), 'prior file was overwritten')
      await until(() => !responses.size, 'network closed after cancellation')
      assert.equal((await api('builtinDownloadGetTask', id)).status, 'error')
    })
    await test('HTTP error keeps old destination and retry produces original bytes', async () => {
      const name = 'retry.bin'
      fs.writeFileSync(path.join(dest, name), oldBytes)
      assert.equal((await terminal(await start('/error', name))).status, 'error')
      assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes))
      assert.equal((await terminal(await start('/ok', name))).status, 'completed')
      checkBytes(name)
    })
    await test('interrupted body preserves old destination', async () => {
      const name = 'cut.bin'
      fs.writeFileSync(path.join(dest, name), oldBytes)
      assert.equal((await terminal(await start('/cut', name))).status, 'error')
      assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes))
    })
    for (const route of ['/unknown', '/nohead', '/range', '/ignore-range']) {
      await test('download produces exact bytes for ' + route, async () => {
        const name = route.slice(1) + '.bin'
        const task = await terminal(await start(route, name, 4))
        assert.equal(task.status, 'completed', task.error || task.status)
        checkBytes(name)
        assert.equal(task.totalSize, source.length)
      })
    }
    await test('mismatched Content-Range cannot replace destination', async () => {
      const name = 'bad.bin'
      fs.writeFileSync(path.join(dest, name), oldBytes)
      assert.equal((await terminal(await start('/bad-range', name, 4))).status, 'error')
      assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes))
    })
    await test('pause aborts stalled body and one rapid resume owns the task', async () => {
      const name = 'paused.bin'
      const id = await start('/held', name)
      await until(() => held.get('/held')?.length === 1, 'first body')
      assert.ok((await api('builtinDownloadPause', id)).success)
      await until(() => (held.get('/held')[0].destroyed), 'paused connection closed')
      const attempts = await Promise.all([api('builtinDownloadResume', id), api('builtinDownloadResume', id)])
      assert.equal(attempts.filter(x => x.success).length, 1)
      await until(() => held.get('/held').length === 2, 'resumed body')
      held.get('/held')[1].end(source.subarray(64))
      assert.equal((await terminal(id)).status, 'completed')
      checkBytes(name)
    })
    await test('another writer changing the destination wins and is not overwritten', async () => {
      const name = 'changed.bin'
      const before = held.get('/held')?.length || 0
      const id = await start('/held', name)
      await until(() => held.get('/held').length > before, 'held body')
      fs.writeFileSync(path.join(dest, name), oldBytes)
      held.get('/held')[before].end(source.subarray(64))
      assert.equal((await terminal(id)).status, 'error')
      assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes))
    })
    await test('native simultaneous filenames stay distinct and removed activity stays out of history', async () => {
      await api('updateSettings', { downloadPath: dest, askWhereToSaveBeforeDownloading: false, saveDownloadsHistory: true })
      await app.evaluate(({ session }, url) => {
        session.defaultSession.downloadURL(url + '?a')
        session.defaultSession.downloadURL(url + '?b')
      }, base + '/native')
      const native = await until(async () => {
        const items = (await api('getDownloads')).filter(item => item.url.startsWith(base + '/native'))
        return items.length === 2 && items
      }, 'two native pending downloads')
      assert.equal(new Set(native.map(d => d.savePath)).size, 2)
      await api('removeDownload', native[0].id)
      held.get('/native').forEach(res => res.end(source.subarray(64)))
      await until(async () => (await api('getDownloads')).some(d => d.id === native[1].id && d.state === 'completed'), 'native download completed')
      for (const task of native) checkBytes(path.basename(task.savePath))
      assert.ok(!(await api('getDownloads')).some(d => d.id === native[0].id))
    })
    await test('generated blob downloads stay native and unavailable external downloaders fall back', async () => {
      await api('updateSettings', { downloadPath: dest, askWhereToSaveBeforeDownloading: false,
        downloader: { enabled: true, type: 'builtin', useExternalDownloader: false } })
      await api('createTab', base + '/plain-page?blob')
      const id = await until(() => app.evaluate(({webContents}, url) =>
        webContents.getAllWebContents().find(w => w.getURL() === url && w.getTitle() === 'Empty fixture')?.id,
        base + '/plain-page?blob'), 'generated download page')
      await app.evaluate(({webContents}, id) => webContents.fromId(id).executeJavaScript(
        "const a=document.createElement('a'); a.href=URL.createObjectURL(new Blob(['saved blob'])); a.download='fixture-blob.txt'; a.click();"
      ), id)
      const blob = await until(async () => (await api('getDownloads')).find(d =>
        d.filename === 'fixture-blob.txt' && d.state === 'completed'), 'native generated file')
      assert.equal(fs.readFileSync(blob.savePath, 'utf8'), 'saved blob')
      await api('updateSettings', { downloader: { enabled: true, type: 'custom', path: path.join(tmp, 'absent.exe') } })
      await app.evaluate(({session}, url) => session.defaultSession.downloadURL(url), base + '/ok?fallback')
      const fallback = await until(async () => (await api('getDownloads')).find(d =>
        d.url.endsWith('/ok?fallback') && d.state === 'completed'), 'native fallback')
      assert.ok(fs.readFileSync(fallback.savePath).equals(source))
    })
    await test('normal quit removes only paused, non-resumable private chunks', async () => {
      const createPartial = async (name, pause = true) => {
        fs.writeFileSync(path.join(dest, name), oldBytes)
        const id = await start('/pause-range', name, 2)
        const dir = path.join(profile, 'download_temp', id)
        const chunks = [0, 1].map(i => path.join(dir, 'chunk_' + i + '.tmp'))
        await until(() => chunks.every(file => fs.statSync(file, { throwIfNoEntry: false })?.size === 4096),
          'two partial chunks for ' + name)
        if (pause) assert.ok((await api('builtinDownloadPause', id)).success)
        return { id, dir, chunks }
      }
      await api('updateSettings', { saveDownloadsHistory: true })
      const kept = await createPartial('resumable.bin')
      await api('updateSettings', { saveDownloadsHistory: false })
      const paused = await createPartial('private-paused.bin')
      const extra = await createPartial('private-extra.bin')
      const marker = path.join(extra.dir, 'keep.txt')
      fs.writeFileSync(marker, oldBytes)
      const live = await createPartial('private-active.bin', false)
      await app.close()
      closed = true
      const ids = JSON.parse(fs.readFileSync(path.join(profile, 'downloads.json'), 'utf8')).map(t => t.id)
      assert.ok(ids.includes(kept.id) && !ids.includes(paused.id) && !ids.includes(live.id))
      for (const file of [...kept.chunks, ...live.chunks]) assert.equal(fs.statSync(file).size, 4096)
      for (const name of ['resumable.bin', 'private-paused.bin', 'private-extra.bin', 'private-active.bin']) {
        assert.ok(fs.readFileSync(path.join(dest, name)).equals(oldBytes))
      }
      assert.ok(fs.readFileSync(marker).equals(oldBytes))
      assert.ok(!fs.existsSync(paused.dir), 'paused private chunks survived a normal quit')
      assert.ok(extra.chunks.every(file => !fs.existsSync(file)))
    })
  } finally {
    for (const response of responses) response.destroy()
    if (!closed) await app.close()
  }
}
main().catch(error => { results.push({ name: 'test setup', ok: false, error: String(error) }); process.exitCode = 1 }).finally(() => {
  server.close()
  server.closeAllConnections()
  if (path.dirname(tmp) === path.resolve(os.tmpdir()) && path.basename(tmp).startsWith('zhi-dl-qa-')) {
    fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 4, retryDelay: 150 })
  }
  console.log(JSON.stringify(results, null, 2))
})
