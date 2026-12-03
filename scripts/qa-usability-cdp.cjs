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
    req.setTimeout(1500, () => req.destroy(new Error('timeout')))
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
            pending.set(id, { resolve: resolveSend, reject: rejectSend })
            setTimeout(() => {
              if (!pending.has(id)) return
              pending.delete(id)
              rejectSend(new Error(`CDP timeout: ${method}`))
            }, 10000)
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
      !target.url.includes('#/') &&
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

    await check(client, results, 'shell visible and not blank', `(() => {
      const root = document.querySelector('#root')
      const chrome = document.querySelector('.browser-chrome')
      const rootRect = root?.getBoundingClientRect()
      return {
        ok: Boolean(root?.children.length && chrome && rootRect.width > 900 && rootRect.height > 500),
        rootChildren: root?.children.length ?? 0,
        bodyTextLength: document.body.innerText.trim().length,
        background: getComputedStyle(document.body).backgroundColor
      }
    })()`)

    await check(client, results, 'primary controls visible', `(() => {
      const selectors = [
        '.url-input',
        '.quick-search-input',
        '.new-tab-btn',
        '.command-palette-btn',
        '.quick-note-btn',
        '.bookmark-btn',
        '.tabbar-settings-btn',
        '.extensions-manage-btn'
      ]
      const items = selectors.map((selector) => {
        const element = document.querySelector(selector)
        const rect = element?.getBoundingClientRect()
        return { selector, visible: Boolean(rect && rect.width > 8 && rect.height > 8) }
      })
      return { ok: items.every((item) => item.visible), items }
    })()`)

    await check(client, results, 'visible controls are not covered', `(() => {
      const controls = Array.from(document.querySelectorAll('button,input,[role="button"]')).filter((element) => {
        const rect = element.getBoundingClientRect()
        return rect.width > 8 && rect.height > 8 && rect.right > 0 && rect.bottom > 0 && rect.left < window.innerWidth && rect.top < window.innerHeight
      })
      const covered = controls.map((element) => {
        const rect = element.getBoundingClientRect()
        const x = rect.left + rect.width / 2
        const y = rect.top + rect.height / 2
        const top = document.elementFromPoint(x, y)
        const label = element.closest('label')
        const ok =
          top === element ||
          element.contains(top) ||
          top?.contains(element) ||
          ((element.type === 'checkbox' || element.type === 'radio') && Boolean(label?.contains(top)))
        return {
          ok,
          tag: element.tagName,
          text: (element.innerText || element.value || element.placeholder || element.title || '').slice(0, 40),
          className: String(element.className || '').slice(0, 80),
          covering: top ? String(top.className || top.tagName).slice(0, 80) : ''
        }
      }).filter((item) => !item.ok)
      return { ok: covered.length === 0, covered: covered.slice(0, 12), checked: controls.length }
    })()`)

    const pages = [
      ['newtab', 'zhi://newtab', '.newtab-page', ['百度', '生活']],
      ['all menu', 'zhi://all', '.all-menu-page', ['超级菜单', '设置']],
      ['settings', 'zhi://settings', '.settings-panel, .panel-only-shell', ['设置']],
      ['bookmarks', 'zhi://bookmarks', '.bookmarks-page, .bookmarks-panel, .panel-only-shell', ['书签']],
      ['history', 'zhi://history', '.history-page, .history-panel, .panel-only-shell', ['历史']],
      ['downloads', 'zhi://downloads', '.downloads-page, .downloads-panel, .panel-only-shell', ['下载']],
      ['shortcuts', 'zhi://shortcuts', '.shortcuts-page, .panel-only-shell', ['快捷']],
      ['commands', 'zhi://commands', '.commands-page', ['命令']],
      ['themes', 'zhi://themes', '.themes-page', ['主题']],
      ['extensions', 'zhi://extensions', '.ext-page', ['扩展程序']]
    ]
    for (const [name, url, selector, words] of pages) {
      await navigateInternal(client, results, name, url, selector, words)
    }

    await new Promise((resolve) => setTimeout(resolve, 1600))
    await clickAndType(client, results, 'extension web-store input usable', '.ext-search input', 'abcdefghijklmnopqrstuvwxzy123456')
    await clickAndType(client, results, 'address bar input focus usable', '.url-input', 'zhi://newtab')
    await clickAndType(client, results, 'quick search input focus usable', '.quick-search-input', 'test query')

    await clickAndCheckTarget(client, results, 'command palette opens', '.command-palette-btn', '#/command-palette')
    await client.send('Runtime.evaluate', {
      expression: `window.api.commandPaletteClose()`,
      awaitPromise: true
    }).catch(() => {})
    await clickAndCheck(client, results, 'settings button opens panel/page', '.tabbar-settings-btn', '.settings-panel, .panel-only-shell')
    await clickAndCheck(client, results, 'extensions manage button opens extensions', '.extensions-manage-btn', '.ext-page')

    await check(client, results, 'no horizontal overflow in shell', `(() => ({
      ok: document.documentElement.scrollWidth <= window.innerWidth + 2,
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth
    }))()`)

    const screenshot = await client.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true })
    const screenshotPath = path.join(outDir, 'qa-usability-final.png')
    fs.writeFileSync(screenshotPath, Buffer.from(screenshot.data, 'base64'))

    const noisyEvents = client.events
      .filter((event) => ['Runtime.exceptionThrown', 'Log.entryAdded', 'Runtime.consoleAPICalled'].includes(event.method))
      .map((event) => ({ method: event.method, params: event.params }))
    const seriousEvents = noisyEvents.filter((event) => {
      if (event.method === 'Runtime.exceptionThrown') return true
      if (event.method === 'Runtime.consoleAPICalled') return ['error', 'warning'].includes(event.params?.type)
      if (event.method === 'Log.entryAdded') {
        const entry = event.params?.entry
        const text = String(entry?.text || '')
        const url = String(entry?.url || '')
        if (entry?.level !== 'error' && entry?.level !== 'warning') return false
        if (text.includes('net::ERR_BLOCKED_BY_CLIENT') && url.startsWith('chrome-extension://')) return false
        return true
      }
      return false
    })

    const payload = {
      ok: results.every((result) => result.ok),
      results,
      eventCount: noisyEvents.length,
      seriousEventCount: seriousEvents.length,
      events: noisyEvents.slice(0, 60),
      seriousEvents: seriousEvents.slice(0, 20),
      screenshot: screenshotPath
    }
    const resultPath = path.join(outDir, 'qa-usability-result.json')
    fs.writeFileSync(resultPath, JSON.stringify(payload, null, 2), 'utf8')
    console.log(JSON.stringify({ resultPath, ok: payload.ok, eventCount: payload.eventCount, seriousEventCount: payload.seriousEventCount }, null, 2))
    if (!payload.ok || payload.seriousEventCount > 0) process.exitCode = 2
  } finally {
    client.close()
  }
}

async function navigateInternal(client, results, name, url, selector, words) {
  await client.send('Runtime.evaluate', {
    expression: `window.api.openUrl(${JSON.stringify(url)}, false)`,
    awaitPromise: true
  })
  await waitFor(client, `(() => Boolean(document.querySelector(${JSON.stringify(selector)})))()`)
  await check(client, results, name, `(() => {
    const text = document.body.innerText
    const visible = Boolean(document.querySelector(${JSON.stringify(selector)}))
    const hasWords = ${JSON.stringify(words)}.every((word) => text.includes(word))
    return {
      ok: visible && hasWords && text.trim().length > 20,
      title: document.title,
      hasWords,
      bodyTextLength: text.trim().length,
      bodyText: text.slice(0, 160)
    }
  })()`)
}

async function clickAndType(client, results, name, selector, text) {
  const point = await waitFor(client, `(() => {
    const element = document.querySelector(${JSON.stringify(selector)})
    if (!element) return null
    const rect = element.getBoundingClientRect()
    if (rect.width <= 8 || rect.height <= 8) return null
    const x = rect.left + rect.width / 2
    const y = rect.top + rect.height / 2
    if (document.elementFromPoint(x, y) !== element) return null
    return { x, y }
  })()`)
  await client.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  await client.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  await client.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, modifiers: 2 })
  await client.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'a', code: 'KeyA', windowsVirtualKeyCode: 65, modifiers: 2 })
  await client.send('Input.insertText', { text })
  await check(client, results, name, `(() => {
    const element = document.querySelector(${JSON.stringify(selector)})
    return {
      ok: document.activeElement === element && element?.value === ${JSON.stringify(text)},
      activeTag: document.activeElement?.tagName || '',
      value: element?.value || ''
    }
  })()`)
}

async function clickAndCheck(client, results, name, clickSelector, checkSelector) {
  const point = await waitFor(client, `(() => {
    const element = document.querySelector(${JSON.stringify(clickSelector)})
    if (!element) return null
    const rect = element.getBoundingClientRect()
    if (rect.width <= 8 || rect.height <= 8) return null
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }
  })()`)
  await client.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  await client.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  await waitFor(client, `(() => Boolean(document.querySelector(${JSON.stringify(checkSelector)})))()`)
  await check(client, results, name, `(() => ({
    ok: Boolean(document.querySelector(${JSON.stringify(checkSelector)})),
    bodyText: document.body.innerText.slice(0, 120)
  }))()`)
}

async function clickAndCheckTarget(client, results, name, clickSelector, targetUrlPart) {
  const point = await waitFor(client, `(() => {
    const element = document.querySelector(${JSON.stringify(clickSelector)})
    if (!element) return null
    const rect = element.getBoundingClientRect()
    if (rect.width <= 8 || rect.height <= 8) return null
    return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }
  })()`)
  await client.send('Input.dispatchMouseEvent', { type: 'mousePressed', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  await client.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: point.x, y: point.y, button: 'left', clickCount: 1 })
  const deadline = Date.now() + 8000
  let matched = null
  while (Date.now() < deadline) {
    const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
    matched = targets.find((target) => String(target.url || '').includes(targetUrlPart))
    if (matched) break
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  results.push({ name, ok: Boolean(matched), target: matched ? { title: matched.title, url: matched.url } : null })
}

async function check(client, results, name, expression) {
  const evaluated = await client.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
  const value = evaluated.result?.value || { ok: false, missingResult: true }
  results.push({ name, ...value })
}

async function waitFor(client, expression) {
  const deadline = Date.now() + 12000
  while (Date.now() < deadline) {
    const evaluated = await client.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
    if (evaluated.result?.value) return evaluated.result.value
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error(`waitFor timed out: ${expression}`)
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
