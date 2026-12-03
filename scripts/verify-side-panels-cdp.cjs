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

function connect(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl)
    let nextId = 1
    const pending = new Map()
    ws.onopen = () => {
      resolve({
        send(method, params) {
          const id = nextId++
          ws.send(JSON.stringify({ id, method, params }))
          return new Promise((res, rej) => {
            pending.set(id, { res, rej })
            setTimeout(() => {
              if (!pending.has(id)) return
              pending.delete(id)
              rej(new Error(`CDP timeout: ${method}`))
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
        const pendingCall = pending.get(message.id)
        pending.delete(message.id)
        message.error ? pendingCall.rej(new Error(JSON.stringify(message.error))) : pendingCall.res(message.result)
      }
    }
  })
}

async function getShellClient() {
  const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
  const target = targets.find(
    (item) =>
      item.url &&
      !item.url.includes('panel=true') &&
      !item.url.includes('#/') &&
      (/^https?:\/\/(localhost|127\.0\.0\.1):\d+\//.test(item.url) ||
        /\/out\/renderer\/index\.html/i.test(item.url))
  )
  if (!target?.webSocketDebuggerUrl) throw new Error('Shell target not found')
  const client = await connect(target.webSocketDebuggerUrl)
  await client.send('Runtime.enable')
  return client
}

async function getPanelClient() {
  const deadline = Date.now() + 8000
  while (Date.now() < deadline) {
    const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
    const target = targets.find((item) => String(item.url || '').includes('panel=true'))
    if (target?.webSocketDebuggerUrl) {
      const client = await connect(target.webSocketDebuggerUrl)
      await client.send('Runtime.enable')
      await client.send('Page.enable').catch(() => {})
      return client
    }
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error('Panel target not found')
}

async function main() {
  const shell = await getShellClient()
  const panels = ['bookmarks', 'history', 'downloads', 'settings', 'scripts', 'sniffer', 'webpanel', 'ai']
  const results = []
  try {
    for (const panel of panels) {
      await shell.send('Runtime.evaluate', {
        expression: `window.api.showPanel(${JSON.stringify(panel)})`,
        awaitPromise: true
      })
      await new Promise((resolve) => setTimeout(resolve, 800))
      const panelClient = await getPanelClient()
      try {
        const expected = {
          bookmarks: '书签',
          history: '历史',
          downloads: '下载',
          settings: '设置',
          scripts: '用户脚本',
          sniffer: '资源嗅探',
          webpanel: '网页面板',
          ai: 'AI 助手'
        }[panel]
        await waitFor(panelClient, `(() => document.querySelector('.panel-header')?.innerText.includes(${JSON.stringify(expected)}))()`)
        const evaluated = await panelClient.send('Runtime.evaluate', {
          expression: `(() => {
            const shell = document.querySelector('.panel-only-shell')
            const panelEl = document.querySelector('.panel-only-panel')
            const header = document.querySelector('.panel-header')
            const shellRect = shell?.getBoundingClientRect()
            const panelRect = panelEl?.getBoundingClientRect()
            const headerRect = header?.getBoundingClientRect()
            return {
              panel: ${JSON.stringify(panel)},
              ok: Boolean(shell && panelEl && header && header.innerText.includes(${JSON.stringify(expected)}) && Math.abs((headerRect?.top || 0) - (panelRect?.top || 0)) <= 2),
              title: document.body.innerText.slice(0, 80),
              shellTop: shellRect?.top ?? null,
              panelTop: panelRect?.top ?? null,
              headerTop: headerRect?.top ?? null,
              headerText: header?.innerText || '',
              cssPosition: panelEl ? getComputedStyle(panelEl).position : '',
              cssTop: panelEl ? getComputedStyle(panelEl).top : '',
              bodyTextLength: document.body.innerText.trim().length
            }
          })()`,
          awaitPromise: true,
          returnByValue: true
        })
        results.push(evaluated.result?.value || { panel, ok: false, missing: true })
      } finally {
        panelClient.close()
      }
    }
    await shell.send('Runtime.evaluate', { expression: `window.api.hidePanel()`, awaitPromise: true }).catch(() => {})

    const payload = {
      ok: results.every((item) => item.ok),
      results
    }
    const resultPath = path.join(outDir, 'side-panels-result.json')
    fs.writeFileSync(resultPath, JSON.stringify(payload, null, 2), 'utf8')
    console.log(JSON.stringify({ resultPath, ok: payload.ok }, null, 2))
    if (!payload.ok) process.exitCode = 2
  } finally {
    shell.close()
  }
}

async function waitFor(client, expression) {
  const deadline = Date.now() + 8000
  while (Date.now() < deadline) {
    const evaluated = await client.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true
    })
    if (evaluated.result?.value) return evaluated.result.value
    await new Promise((resolve) => setTimeout(resolve, 200))
  }
  throw new Error(`waitFor timed out: ${expression}`)
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
