const fs = require('node:fs')
const path = require('node:path')
const net = require('node:net')
const http = require('node:http')
const { once } = require('node:events')
const { spawn } = require('node:child_process')
const assert = require('node:assert/strict')
const root = path.resolve(__dirname, '..')
const copy = fs.mkdtempSync(path.join(root, 'tmp', 'dev-audit-'))
const profile = path.join(copy, 'qa-profile')
const evidence = path.join(root, 'tmp-qa-ui', 'dev-entry')
const report = {
  launch: 'electron-vite dev, independent source copy, loopback Chromium DevTools Protocol',
  checks: [],
  errors: []
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const until = async (fn, label, timeout = 15000) => {
  const end = Date.now() + timeout
  let last
  while (Date.now() < end) {
    try {
      const v = await fn()
      if (v) return v
    } catch (e) {
      last = e
    }
    await sleep(90)
  }
  throw new Error('Timeout ' + label + (last ? ' ' + last.message : ''))
}
const port = async () => {
  const s = net.createServer()
  s.listen(0, '127.0.0.1')
  await once(s, 'listening')
  const v = s.address().port
  await new Promise((r) => s.close(r))
  return v
}
const clients = []
async function client(url) {
  const ws = new WebSocket(url)
  const requests = new Map()
  let id = 0
  await new Promise((resolve, reject) => {
    ws.onopen = resolve
    ws.onerror = reject
  })
  ws.onmessage = (event) => {
    const m = JSON.parse(event.data)
    if (m.id) {
      const pending = requests.get(m.id)
      if (pending) {
        requests.delete(m.id)
        m.error ? pending.reject(new Error(m.error.message)) : pending.resolve(m.result)
      }
    } else if (m.method === 'Runtime.exceptionThrown') {
      const e = m.params.exceptionDetails
      report.errors.push(e.exception?.description || e.text)
    } else if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error')
      report.errors.push(m.params.entry.text.slice(0, 350))
  }
  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      requests.set(++id, { resolve, reject })
      ws.send(JSON.stringify({ id, method, params }))
    })
  const evaluate = async (expression) => {
    const r = await send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true
    })
    if (r.exceptionDetails)
      throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text)
    return r.result.value
  }
  const c = { send, evaluate, ws }
  clients.push(c)
  return c
}
async function click(page, css) {
  await until(
    () =>
      page.evaluate(
        '(()=>{const e=Array.from(document.querySelectorAll(' +
          JSON.stringify(css) +
          ')).find(e=>e.getBoundingClientRect().width>0);if(!e)return false;e.focus();e.click();return true})()'
      ),
    css,
    7000
  )
}
let runner,
  browser,
  output = '',
  fixture
async function main() {
  fs.mkdirSync(evidence, { recursive: true })
  fs.cpSync(path.join(root, 'src'), path.join(copy, 'src'), { recursive: true })
  for (const name of [
    'package.json',
    'electron.vite.config.ts',
    'tsconfig.node.json',
    'tsconfig.web.json',
    'tsconfig.json'
  ])
    fs.copyFileSync(path.join(root, name), path.join(copy, name))
  fs.mkdirSync(path.join(copy, 'resources'))
  fs.copyFileSync(path.join(root, 'resources/icon.png'), path.join(copy, 'resources/icon.png'))
  const vitePort = await port(),
    debugPort = await port()
  fs.writeFileSync(
    path.join(copy, 'qa.vite.config.ts'),
    [
      "import config from './electron.vite.config'",
      "import { resolve } from 'node:path'",
      "config.renderer = {...config.renderer,cacheDir:resolve('.vite-cache'),server:{host:'127.0.0.1',port:" +
        vitePort +
        ',strictPort:true,fs:{allow:[' +
        JSON.stringify(copy) +
        ',' +
        JSON.stringify(path.join(root, 'node_modules')) +
        ']}}}',
      'export default config'
    ].join('\n')
  )
  fixture = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'text/html;charset=utf-8' })
    res.end('<title>Local dev fixture</title><h1>开发模式导航成功</h1>')
  })
  fixture.listen(0, '127.0.0.1')
  await once(fixture, 'listening')
  const origin = 'http://127.0.0.1:' + vitePort
  const fixtureUrl = 'http://127.0.0.1:' + fixture.address().port + '/fixture'
  const env = {
    ...process.env,
    ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1',
    ELECTRON_MAJOR_VER: require('electron/package.json').version.split('.')[0],
    ELECTRON_EXEC_PATH: require('electron'),
    APPDATA: path.join(copy, 'roaming'),
    LOCALAPPDATA: path.join(copy, 'local')
  }
  for (const key of ['ELECTRON_RUN_AS_NODE', 'ELECTRON_RENDERER_URL', 'NODE_ENV']) delete env[key]
  fs.mkdirSync(profile)
  fs.mkdirSync(env.APPDATA)
  fs.mkdirSync(env.LOCALAPPDATA)
  runner = spawn(
    process.execPath,
    [
      path.join(root, 'node_modules/electron-vite/bin/electron-vite.js'),
      'dev',
      '-c',
      'qa.vite.config.ts',
      '--remoteDebuggingPort',
      String(debugPort),
      '--',
      '--user-data-dir=' + profile,
      '--disable-background-networking',
      '--disable-component-update',
      '--no-proxy-server',
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1'
    ],
    { cwd: copy, env, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] }
  )
  for (const s of [runner.stdout, runner.stderr])
    s.on('data', (chunk) => {
      output += chunk
    })
  await until(
    async () => {
      if (runner.exitCode !== null) throw new Error(output.slice(-1100))
      const r = await fetch('http://127.0.0.1:' + debugPort + '/json/version')
      return r.ok
    },
    'electron debug connection',
    23000
  )
  const version = await fetch('http://127.0.0.1:' + debugPort + '/json/version').then((r) =>
    r.json()
  )
  browser = await client(version.webSocketDebuggerUrl)
  const list = () => fetch('http://127.0.0.1:' + debugPort + '/json/list').then((r) => r.json())
  const page = async (url) => {
    const target = await until(
      async () => (await list()).find((x) => x.url === url && x.type === 'page'),
      'target ' + url
    )
    const c = await client(target.webSocketDebuggerUrl)
    await c.send('Runtime.enable')
    await c.send('Log.enable')
    return c
  }
  const shell = await page(origin + '/')
  await until(() => shell.evaluate('!!window.api?.getAboutInfo'), 'shell preload')
  const about = await shell.evaluate('window.api.getAboutInfo()')
  assert.equal(path.dirname(about.userDataPath), profile)
  report.developmentOrigin = origin
  report.dataInsideFixture = true
  report.electron = about.electronVersion
  await until(
    () => shell.evaluate('!!document.querySelector(\'input[aria-label="地址栏"]\')'),
    'app shell mount',
    7000
  )
  const shellState = () => shell.evaluate('window.api.getBrowserState()')
  assert.ok((await shellState()).tabs.length)
  report.checks.push(
    'UI at exact loopback Vite origin shows the address bar and its trusted state IPC succeeds'
  )
  // The toolbar moves lower-priority actions into More when space is limited.
  const clickTool = async (label) => {
    const selector = 'button[aria-label="' + label + '"]'
    const toolbar = '.toolbar ' + selector
    if (await shell.evaluate('document.querySelector(' + JSON.stringify(toolbar) + ')?.offsetWidth > 0')) {
      await click(shell, toolbar)
    } else {
      await click(shell, '.toolbar .tools-trigger')
      await click(shell, '.tools-drawer ' + selector)
    }
  }
  await clickTool('AI 助手')
  const panel = await page(origin + '/?panel=true')
  await until(
    () =>
      panel.evaluate(
        "document.readyState==='complete'&&document.querySelector('#root')?.childElementCount"
      ),
    'panel renderer ready'
  )
  await sleep(250)
  report.afterClick = {
    pressed: await shell.evaluate(
      "document.querySelector('.toolbar-ai-btn')?.getAttribute('aria-pressed')"
    ),
    panel: await panel.evaluate('document.body.innerText.slice(0,120)')
  }
  const aiOpen = () =>
    panel.evaluate("Array.from(document.querySelectorAll('h3')).some(e=>e.innerText==='AI 助手')")
  try {
    await until(aiOpen, 'AI on first open', 3500)
  } catch (e) {
    report.firstOpenFailure = e.message
    await clickTool('AI 助手')
    await sleep(150)
    await clickTool('AI 助手')
    await until(aiOpen, 'AI on reopen')
  }
  const settings = await panel.evaluate('window.api.getSettings()')
  assert.equal(typeof settings.ai.enabled, 'boolean')
  report.checks.push('AI toolbar opens the panel query route and its trusted settings IPC succeeds')
  for (const item of [panel, shell]) {
    await item.evaluate('window.__qaReloadMarker=true')
    await item.send('Page.reload')
    await until(
      () =>
        item.evaluate(
          '!window.__qaReloadMarker && document.readyState==="complete" && !!window.api?.getSettings'
        ),
      'document refreshed'
    )
    if (item === panel) {
      try {
        await until(aiOpen, 'AI after panel refresh', 3500)
        report.checks.push('Refreshing the visible AI panel preserves its AI heading')
        const shot = await panel.send('Page.captureScreenshot', { format: 'png' })
        fs.writeFileSync(
          path.join(evidence, 'after-panel-refresh.png'),
          Buffer.from(shot.data, 'base64')
        )
      } catch (e) {
        report.refreshFailure = {
          error: e.message,
          actual: await panel.evaluate('document.body.innerText.slice(0,100)')
        }
      }
      await panel.evaluate('window.__qaReloadMarker=true')
      await panel.send('Page.reload')
      await clickTool('下载')
      await clickTool('历史')
      await until(
        () =>
          panel.evaluate(
            "!window.__qaReloadMarker && document.querySelector('.history-page .library-header h3')?.innerText==='历史记录'"
          ),
        'latest selection after overlapping refresh',
        4000
      )
      report.checks.push(
        'A panel refresh overlapping Downloads then History keeps the final visible History selection'
      )
    }
  }
  assert.ok((await shellState()).tabs.length)
  assert.equal(
    await panel.evaluate('(async()=>typeof (await window.api.getSettings()).ai.enabled)()'),
    'boolean'
  )
  report.checks.push('Both Vite documents refresh and their trusted IPC remains available')
  const before = (await shellState()).tabs.length
  await click(shell, 'button[title="新标签页 (Ctrl+T)"]')
  await until(async () => (await shellState()).tabs.length === before + 1, 'new tab UI')
  await click(shell, 'input[aria-label="地址栏"]')
  const current = await shellState()
  await shell.evaluate(
    'window.api.loadUrl(' +
      JSON.stringify(current.activeTabId) +
      ',' +
      JSON.stringify(fixtureUrl) +
      ')'
  )
  const website = await page(fixtureUrl)
  await until(
    () => website.evaluate("document.querySelector('h1')?.innerText === '开发模式导航成功'"),
    'local fixture document rendered'
  )
  await until(async () => {
    const s = await shellState()
    return s.tabs.find((t) => t.id === s.activeTabId)?.url === fixtureUrl
  }, 'active managed tab matches fixture')
  report.checks.push(
    'New-tab button creates a tab, then the shell navigation API loads the local fixture in the active managed tab'
  )
  if (report.firstOpenFailure || report.refreshFailure)
    throw Error('Selected panel was not restored')
}
main()
  .catch((e) => {
    report.failure = String(e)
    process.exitCode = 1
  })
  .finally(async () => {
    if (browser) {
      await Promise.race([browser.send('Browser.close').catch(() => {}), sleep(1000)])
      for (const c of clients) c.ws.close()
    }
    if (runner && runner.exitCode === null) {
      await Promise.race([once(runner, 'exit'), sleep(4000)])
      if (runner.exitCode === null) runner.kill()
    }
    if (fixture) {
      fixture.close()
      fixture.closeAllConnections()
    }
    report.finished = new Date().toISOString()
    report.copy = path.basename(copy)
    report.errors = [...new Set(report.errors)].slice(0, 10)
    fs.writeFileSync(
      path.join(evidence, 'dev-entry-' + path.basename(copy) + '.json'),
      JSON.stringify(report, null, 2)
    )
    fs.writeFileSync(path.join(evidence, 'dev-entry-' + path.basename(copy) + '.log'), output)
    if (
      path.dirname(copy) === path.join(root, 'tmp') &&
      path.basename(copy).startsWith('dev-audit-')
    )
      fs.rmSync(copy, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
    console.log(JSON.stringify(report, null, 2))
  })
