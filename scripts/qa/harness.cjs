const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const http = require('node:http')
const path = require('node:path')
const { _electron } = require('playwright')
const root = path.resolve(__dirname, '../..')
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const until = async (fn, label = 'condition', timeout = 10000) => {
  const start = Date.now()
  do {
    const hit = await fn()
    if (hit) return hit
    await sleep(45)
  } while (Date.now() - start < timeout)
  throw new Error('Timeout waiting for ' + label)
}
const artifactDir = path.resolve(process.env.ZHI_QA_OUTPUT || path.join(root, 'tmp/v4/acceptance'))
fs.mkdirSync(artifactDir, { recursive: true })
function fixture(name, handleRequest) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-e2e-'))
  const data = path.join(dir, 'browser-data')
  fs.mkdirSync(data)
  const checks = []
  const errors = []
  const server = http.createServer(
    handleRequest ||
      ((req, res) => {
        res.writeHead(200, {
          'Content-Type': 'text/html;charset=utf-8',
          'Cache-Control': 'no-store'
        })
        res.end(
          '<html><head><title>' +
            req.url +
            '</title><link rel="icon" href="data:,"></head><body><main>Fixture page</main></body></html>'
        )
      })
  )
  server.on('clientError', (_, s) => s.destroy())
  const h = {
    dir,
    data,
    server,
    checks,
    errors,
    artifactDir,
    until,
    sleep,
    mark(check) {
      checks.push(check)
      console.log('PASS', check)
    },
    async start() {
      await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
      h.base = 'http://127.0.0.1:' + server.address().port
    },
    async launch({
      args = [],
      targets = [],
      executablePath = process.env.ZHI_QA_BINARY,
      cwd = root,
      spy,
      scale = true,
      direct = false
    } = {}) {
      const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
      delete env.ELECTRON_RUN_AS_NODE
      delete env.ELECTRON_RENDERER_URL
      const time = performance.now()
      const driver = executablePath
        ? require('./packaged.cjs').packaged
        : (options) => _electron.launch(options)
      h.app = await driver({
        executablePath,
        cwd,
        env,
        ...(executablePath ? { direct } : {}),
        timeout: 30000,
        args: [
          '--user-data-dir=' + dir,
          '--no-proxy-server',
          '--no-first-run',
          '--no-default-browser-check',
          '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1, EXCLUDE localhost',
          ...(scale ? ['--force-device-scale-factor=1'] : []),
          ...args,
          ...(executablePath ? [] : ['.']),
          ...targets
        ]
      })
      if (h.app.shellEvaluate) {
        h.ui = { evaluate: h.app.shellEvaluate }
      } else {
        const context = h.app.context()
        const watch = (page) => {
          page.setDefaultTimeout(8000)
          page.on('pageerror', (e) => {
            if (page.url().includes('/renderer/index.html')) errors.push(e.message)
          })
        }
        context.pages().forEach(watch)
        context.on('page', watch)
        if (spy) await spy(h)
        h.ui = await until(
          async () => {
            for (const page of context.pages())
              if (
                !page.isClosed() &&
                page.url().includes('/renderer/index.html') &&
                (await page.locator('.browser-shell').count())
              )
                return page
          },
          'shell',
          24000
        )
      }
      h.startup = Math.round(performance.now() - time)
      const info = await h.api('getAboutInfo')
      h.currentData = args.includes('--public-profile')
        ? path.join(dir, 'public-profile', 'browser-data')
        : data
      assert.equal(path.resolve(info.userDataPath), h.currentData)
      h.versions = await h.app.evaluate(({ app }) => ({
        packaged: app.isPackaged,
        app: app.getVersion(),
        electron: process.versions.electron,
        chrome: process.versions.chrome,
        node: process.versions.node
      }))
      return h
    },
    api: (name, ...args) => h.ui.evaluate(([key, args]) => window.api[key](...args), [name, args]),
    state: () => h.api('getBrowserState'),
    async open(url, front = true) {
      const before = new Set((await h.state()).tabs.map((t) => t.id))
      await h.api('createTab', url, front)
      return until(
        async () =>
          (await h.state()).tabs.find((t) => !before.has(t.id) && t.url === url && !t.isLoading),
        'open ' + url
      )
    },
    find: (predicate) =>
      until(
        () =>
          h.app
            .context()
            .pages()
            .find((p) => !p.isClosed() && predicate(p)),
        'page'
      ),
    async panel(type) {
      await h.api('showPanel', type)
      return h.find((p) => p.url().includes('panel=true'))
    },
    async size(width, height) {
      const actual = await h.app.evaluate(
        ({ BaseWindow }, [w, h]) => {
          const win = BaseWindow.getAllWindows().find((x) => x.contentView.children.length >= 2)
          if (win.isMaximized()) win.unmaximize()
          win.setContentSize(w, h)
          return win.getContentSize()
        },
        [width, height]
      )
      await sleep(180)
      return actual
    },
    async stop() {
      if (h.app) {
        const app = h.app
        h.app = null
        const proc = app.process()
        let timer
        try {
          await Promise.race([
            app.close(),
            new Promise((_, fail) => {
              timer = setTimeout(() => fail(Error('close timeout')), 20000)
            })
          ])
        } catch (e) {
          if (proc.exitCode === null && !proc.killed) proc.kill()
          throw e
        } finally {
          clearTimeout(timer)
        }
      }
    },
    async finish(result = {}) {
      try {
        await h.stop()
      } finally {
        server.closeAllConnections()
        server.close()
        if (
          path.dirname(dir) === path.resolve(os.tmpdir()) &&
          path.basename(dir).startsWith('zhi-e2e-') &&
          !process.env.ZHI_QA_KEEP_PROFILE
        ) {
          fs.rmSync(dir, { force: true, recursive: true, maxRetries: 8, retryDelay: 180 })
        }
      }
      fs.writeFileSync(
        path.join(artifactDir, name + '.json'),
        JSON.stringify({ versions: h.versions, checks, errors, ...result }, null, 2)
      )
      assert.deepEqual(errors, [], 'uncaught renderer exceptions')
    }
  }
  return h
}
module.exports = { fixture, until, sleep, artifactDir }
