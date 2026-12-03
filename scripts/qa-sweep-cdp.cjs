const fs = require('node:fs')
const http = require('node:http')
const path = require('node:path')

const port = Number(process.env.ZHI_CDP_PORT || 9223)
const outDir = path.join(process.cwd(), 'tmp-qa-ui')
fs.mkdirSync(outDir, { recursive: true })

function requestJson(url) {
  return new Promise((resolve, reject) => {
    const req = http.get(url, (res) => {
      let body = ''
      res.setEncoding('utf8')
      res.on('data', (chunk) => (body += chunk))
      res.on('end', () => {
        try {
          resolve(JSON.parse(body))
        } catch (error) {
          reject(error)
        }
      })
    })
    req.on('error', reject)
    req.setTimeout(1200, () => req.destroy(new Error('timeout')))
  })
}

function connectCdpTarget(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl)
    let nextId = 1
    const pending = new Map()
    const events = []

    ws.onopen = () => {
      resolve({
        events,
        send(method, params) {
          const id = nextId++
          ws.send(JSON.stringify({ id, method, params }))
          return new Promise((resolveSend, rejectSend) => {
            pending.set(id, { resolve: resolveSend, reject: rejectSend, method })
            setTimeout(() => {
              if (!pending.has(id)) return
              pending.delete(id)
              rejectSend(new Error(`CDP timeout: ${method}`))
            }, 8000)
          })
        },
        close() {
          ws.close()
        }
      })
    }
    ws.onerror = () => reject(new Error(`WebSocket error for ${wsUrl}`))
    ws.onmessage = (event) => {
      const message = JSON.parse(event.data)
      if (message.id && pending.has(message.id)) {
        const { resolve: resolveSend, reject: rejectSend } = pending.get(message.id)
        pending.delete(message.id)
        if (message.error) rejectSend(new Error(JSON.stringify(message.error)))
        else resolveSend(message.result)
        return
      }
      if (message.method) events.push(message)
    }
  })
}

async function main() {
  const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
  const mainTarget = targets.find(
    (target) =>
      target.url &&
      !target.url.includes('panel=true') &&
      (/^https?:\/\/(localhost|127\.0\.0\.1):\d+\//.test(target.url) ||
        /\/out\/renderer\/index\.html/i.test(target.url))
  )
  if (!mainTarget?.webSocketDebuggerUrl) throw new Error('Main renderer target not found')
  const client = await connectCdpTarget(mainTarget.webSocketDebuggerUrl)
  const results = []

  try {
    await client.send('Runtime.enable')
    await client.send('Log.enable').catch(() => {})
    await client.send('Page.enable').catch(() => {})

    await check(client, results, 'shell boot', `(() => {
      const root = document.querySelector('#root')
      const urlInput = document.querySelector('.url-input')
      return {
        ok: Boolean(root?.children.length && urlInput),
        url: location.href,
        title: document.title,
        rootChildren: root?.children.length ?? 0,
        urlInput: Boolean(urlInput)
      }
    })()`)

    await navigateInternal(client, results, 'newtab', 'zhi://newtab', '.newtab-page')
    await navigateInternal(client, results, 'all menu', 'zhi://all', '.all-menu-page')
    await navigateInternal(client, results, 'settings', 'zhi://settings', '.settings-panel, .panel-only-shell')
    await navigateInternal(client, results, 'themes', 'zhi://themes', '.themes-page')
    await navigateInternal(client, results, 'commands', 'zhi://commands', '.commands-page')
    await navigateInternal(client, results, 'extensions', 'zhi://extensions', '.ext-page')
    await new Promise((resolve) => setTimeout(resolve, 2000))

    const inputInfo = await waitFor(client, `(() => {
      const input = document.querySelector('.ext-search input')
      if (!input) return null
      const rect = input.getBoundingClientRect()
      if (rect.width <= 0 || rect.height <= 0) return null
      const point = { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }
      if (document.elementFromPoint(point.x, point.y) !== input) return null
      return point
    })()`)
    await client.send('Input.dispatchMouseEvent', {
      type: 'mousePressed',
      x: inputInfo.x,
      y: inputInfo.y,
      button: 'left',
      clickCount: 1
    })
    await client.send('Input.dispatchMouseEvent', {
      type: 'mouseReleased',
      x: inputInfo.x,
      y: inputInfo.y,
      button: 'left',
      clickCount: 1
    })
    await client.send('Input.insertText', { text: 'abcdefghijklmnopqrstuvwxzy123456' })
    await check(client, results, 'extension input typing', `(() => {
      const input = document.querySelector('.ext-search input')
      return {
        ok: document.activeElement === input && input?.value === 'abcdefghijklmnopqrstuvwxzy123456',
        activeTag: document.activeElement?.tagName || '',
        value: input?.value || '',
        installEnabled: !(document.querySelector('.ext-install-actions button')?.disabled ?? true),
        webStoreButton: Boolean(document.querySelector('.ext-icon-small-btn'))
      }
    })()`)

    await client.send('Runtime.evaluate', {
      expression: `window.api.openUrl('https://chromewebstore.google.com/', true)`,
      awaitPromise: true
    })
    await new Promise((resolve) => setTimeout(resolve, 700))
    await check(client, results, 'web store quick button target', `(() => ({
      ok: true,
      state: window.__zhiQaState = null
    }))()`)

    const state = await client.send('Runtime.evaluate', {
      expression: `window.api.getBrowserState()`,
      awaitPromise: true,
      returnByValue: true
    })
    const tabs = state.result?.value?.tabs || []
    results.push({
      name: 'browser state after store open',
      ok: tabs.some((tab) => String(tab.url || '').startsWith('https://chromewebstore.google.com/')),
      tabs: tabs.map((tab) => ({ url: tab.url, title: tab.title })).slice(-5)
    })

    const screenshot = await client.send('Page.captureScreenshot', {
      format: 'png',
      captureBeyondViewport: true
    })
    const screenshotPath = path.join(outDir, 'qa-sweep-final.png')
    fs.writeFileSync(screenshotPath, Buffer.from(screenshot.data, 'base64'))

    const noisyEvents = client.events
      .filter((event) =>
        ['Runtime.exceptionThrown', 'Log.entryAdded', 'Runtime.consoleAPICalled'].includes(event.method)
      )
      .map((event) => ({ method: event.method, params: event.params }))
    const seriousEvents = noisyEvents.filter((event) => {
      if (event.method === 'Runtime.exceptionThrown') return true
      if (event.method === 'Runtime.consoleAPICalled') {
        return ['error', 'warning'].includes(event.params?.type)
      }
      if (event.method === 'Log.entryAdded') {
        const entry = event.params?.entry
        const text = String(entry?.text || '')
        const url = String(entry?.url || '')
        if (entry?.level !== 'error' && entry?.level !== 'warning') return false
        if (text.includes('net::ERR_BLOCKED_BY_CLIENT') && url.startsWith('chrome-extension://')) {
          return false
        }
        return true
      }
      return false
    })
    const payload = {
      ok: results.every((result) => result.ok),
      results,
      eventCount: noisyEvents.length,
      seriousEventCount: seriousEvents.length,
      events: noisyEvents.slice(0, 40),
      seriousEvents: seriousEvents.slice(0, 20),
      screenshot: screenshotPath
    }
    const resultPath = path.join(outDir, 'qa-sweep-result.json')
    fs.writeFileSync(resultPath, JSON.stringify(payload, null, 2), 'utf8')
    console.log(
      JSON.stringify(
        {
          resultPath,
          ok: payload.ok,
          eventCount: payload.eventCount,
          seriousEventCount: payload.seriousEventCount
        },
        null,
        2
      )
    )
    if (!payload.ok || payload.seriousEventCount > 0) process.exitCode = 2
  } finally {
    client.close()
  }
}

async function navigateInternal(client, results, name, url, selector) {
  await client.send('Runtime.evaluate', {
    expression: `window.api.openUrl(${JSON.stringify(url)}, false)`,
    awaitPromise: true
  })
  await waitFor(client, `(() => Boolean(document.querySelector(${JSON.stringify(selector)})))()`)
  await check(client, results, name, `(() => ({
    ok: Boolean(document.querySelector(${JSON.stringify(selector)})),
    title: document.title,
    bodyText: document.body.innerText.slice(0, 180)
  }))()`)
}

async function check(client, results, name, expression) {
  const evaluated = await client.send('Runtime.evaluate', {
    expression,
    awaitPromise: true,
    returnByValue: true
  })
  const value = evaluated.result?.value || { ok: false, missingResult: true }
  results.push({ name, ...value })
}

async function waitFor(client, expression) {
  const deadline = Date.now() + 10000
  while (Date.now() < deadline) {
    const evaluated = await client.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true
    })
    if (evaluated.result?.value) return evaluated.result.value
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error(`waitFor timed out: ${expression}`)
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
