const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const bytes = Buffer.alloc(128 * 1024, 83)
const big = Buffer.alloc(1350 * 1024, 19)
const calls = {},
  ranges = []
const h = fixture('queue', (req, res) => {
  const url = req.url
  const body = url.startsWith('/range') ? big : bytes
  res.setHeader('Content-Type', 'application/octet-stream')
  res.setHeader('Content-length', body.length)
  res.setHeader('ETag', '"v4-fixture"')
  if (body === big) res.setHeader('Accept-Ranges', 'bytes')
  if (req.method === 'HEAD') return res.end()
  calls[url] = (calls[url] || 0) + 1
  if ((url === '/retry.pdf' && calls[url] <= 2) || url === '/gone.pdf') {
    res.writeHead(url === '/gone.pdf' ? 404 : 503, { 'Content-Length': 0 })
    return res.end()
  }
  if (url === '/hold.pdf') {
    res.write(body.subarray(0, 4096))
    return
  }
  const range = /bytes=(\d+)-(\d+)/.exec(req.headers.range)
  if (range) {
    const start = +range[1],
      end = +range[2]
    ranges.push({ url, start, end, tag: req.headers['if-range'] })
    res.writeHead(206, {
      'Content-Length': end - start + 1,
      'Content-Range': 'bytes ' + start + '-' + end + '/' + body.length
    })
    const part = body.subarray(start, end + 1)
    if (url === '/range-resume.zip' && calls[url] <= 2) {
      res.write(part.subarray(0, 16384))
      return
    }
    return res.end(part)
  }
  res.end(body)
})
const saveDir = path.join(h.dir, 'files')
const api = h.api
const task = (id) => api('builtinDownloadGetTask', id)
async function start(url, filename, threads = 1) {
  const result = await api('builtinDownloadStart', { url: h.base + url, filename, threads })
  assert.ok(result.success, result.error)
  return result.id
}
async function terminal(id) {
  return until(
    async () => {
      const current = await task(id)
      return ['completed', 'error'].includes(current?.status) && current
    },
    'terminal',
    14000
  )
}
async function main() {
  await h.start()
  await h.launch()
  await api('updateSettings', {
    downloadPath: saveDir,
    askWhereToSaveBeforeDownloading: false,
    downloader: { maxConcurrent: 1 },
    personal: { organize: 'type', retries: 2, bandwidth: 0 }
  })
  const a = await start('/hold.pdf', 'same.pdf')
  await until(() => calls['/hold.pdf'] === 1)
  const b = await start('/b.pdf', 'same.pdf'),
    c = await start('/c.pdf', 'same.pdf')
  assert.equal((await task(b)).status, 'pending')
  assert.equal((await task(c)).status, 'pending')
  assert.equal(calls['/b.pdf'], undefined)
  assert.ok((await api('builtinDownloadPause', b)).success)
  assert.equal((await task(b)).status, 'paused')
  assert.ok((await api('builtinDownloadCancel', a)).success)
  assert.equal((await terminal(c)).status, 'completed')
  assert.ok((await api('builtinDownloadResume', b)).success)
  assert.equal((await terminal(b)).status, 'completed')
  const paths = await Promise.all([a, b, c].map(async (id) => (await task(id)).savePath))
  assert.equal(new Set(paths).size, 3)
  assert.equal(path.dirname(paths[1]), path.join(saveDir, '文档'))
  assert.ok(!fs.existsSync(paths[0]))
  paths.slice(1).forEach((file) => assert.deepEqual(fs.readFileSync(file), bytes))
  h.mark('Queue holds requests, pause before start, cancel, resume, classify and reserve names')
  const retry = await terminal(await start('/retry.pdf'))
  assert.equal(retry.status, 'completed')
  assert.equal(calls['/retry.pdf'], 3)
  assert.equal((await terminal(await start('/gone.pdf'))).status, 'error')
  assert.equal(calls['/gone.pdf'], 1)
  h.mark('Two transient failures recover, permanent HTTP errors do not loop')
  await api('updateSettings', { personal: { bandwidth: 900, organize: 'site' } })
  const before = Date.now()
  const limited = await terminal(await start('/range.zip', undefined, 4))
  const elapsed = Date.now() - before
  assert.equal(limited.status, 'completed', limited.error)
  assert.ok(elapsed >= 1360, 'rate limit ineffective: ' + elapsed)
  assert.equal(limited.threads, 4)
  assert.equal(path.basename(path.dirname(limited.savePath)), '127.0.0.1')
  assert.deepEqual(fs.readFileSync(limited.savePath), big)
  h.mark('Four streams share the 900 KiB/s limit, 1350 KiB in ' + elapsed + ' ms')
  await api('updateSettings', { personal: { bandwidth: 0 } })
  const id = await start('/range-resume.zip', undefined, 2)
  await until(async () => (await task(id)).downloadedSize >= 32768, 'range progress')
  await sleep(150)
  await api('builtinDownloadPause', id)
  await h.stop()
  await h.launch()
  assert.equal((await task(id)).status, 'paused')
  assert.ok((await api('builtinDownloadResume', id)).success)
  const resumed = await terminal(id)
  assert.equal(resumed.status, 'completed', resumed.error)
  assert.deepEqual(fs.readFileSync(resumed.savePath), big)
  const resumedRanges = ranges.filter((hit) => hit.url === '/range-resume.zip')
  assert.equal(resumedRanges.length, 4)
  assert.ok(resumedRanges.every((r) => r.tag === '"v4-fixture"'))
  assert.deepEqual(
    resumedRanges
      .slice(2)
      .map((r) => r.start)
      .sort((a, b) => a - b),
    [16384, big.length / 2 + 16384]
  )
  h.mark('Restart reuses exactly the verified bytes of both parts and merges the expected file')
  const folder = path.join(saveDir, 'Rule')
  await api('rulesSave', {
    version: 1,
    paused: false,
    items: [{ id: 'pdf', enabled: true, kind: 'folder', match: 'doc,pdf', value: folder }]
  })
  const ruled = await terminal(await start('/byrule.pdf'))
  assert.equal(path.dirname(ruled.savePath), folder)
  assert.ok((await api('rulesList')).logs.some((r) => r.id === 'pdf'))
  await api('updateSettings', {
    askWhereToSaveBeforeDownloading: true,
    personal: { rememberPaths: true }
  })
  const picked = path.join(saveDir, 'picked')
  fs.mkdirSync(picked)
  await h.app.evaluate(
    ({ dialog }, file) => {
      dialog.showSaveDialog = async () => ({ filePath: file, canceled: false })
    },
    path.join(picked, 'chosen.bin')
  )
  await terminal(await start('/choose.bin'))
  await api('updateSettings', { askWhereToSaveBeforeDownloading: false })
  assert.equal(path.dirname((await terminal(await start('/remember.bin'))).savePath), picked)
  h.mark('User-selected directory is remembered only on the matching site')
  h.mark('Extension rule takes priority over site classification')
}
main()
  .catch((error) => {
    console.error(error)
    process.exitCode = 1
  })
  .finally(() => h.finish())
