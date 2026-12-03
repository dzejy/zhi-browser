const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { spawn } = require('node:child_process')

const port = Number(process.env.ZHI_CDP_PORT || 9350)
const rendererUrl = process.env.ZHI_QA_RENDERER_URL || ''
const outDir = path.join(process.cwd(), 'tmp-qa-ui')
fs.mkdirSync(outDir, { recursive: true })

function requestJson(url) {
  return new Promise((resolve, reject) => {
    const req = http.get(url, (res) => {
      let body = ''
      res.setEncoding('utf8')
      res.on('data', (chunk) => {
        body += chunk
      })
      res.on('end', () => {
        try {
          resolve(JSON.parse(body))
        } catch (error) {
          reject(error)
        }
      })
    })
    req.on('error', reject)
    req.setTimeout(1000, () => req.destroy(new Error('timeout')))
  })
}

async function waitForCdp() {
  const deadline = Date.now() + 15000
  while (Date.now() < deadline) {
    try {
      return await requestJson(`http://127.0.0.1:${port}/json/version`)
    } catch {
      await new Promise((resolve) => setTimeout(resolve, 250))
    }
  }
  throw new Error('CDP endpoint did not become available')
}

function connectCdpTarget(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl)
    let nextId = 1
    const pending = new Map()

    ws.onopen = () => {
      resolve({
        send(method, params) {
          const id = nextId++
          ws.send(JSON.stringify({ id, method, params }))
          return new Promise((resolveSend, rejectSend) => {
            pending.set(id, { resolve: resolveSend, reject: rejectSend })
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
      if (!message.id || !pending.has(message.id)) return
      const { resolve, reject } = pending.get(message.id)
      pending.delete(message.id)
      if (message.error) reject(new Error(JSON.stringify(message.error)))
      else resolve(message.result)
    }
  })
}

async function main() {
  const userDataDir =
    process.env.ZHI_QA_USER_DATA_DIR || fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-qa-user-data-'))
  const child = spawn(
    require('electron'),
    [`--remote-debugging-port=${port}`, `--user-data-dir=${userDataDir}`, '.'],
    {
      cwd: process.cwd(),
      env: {
        ...process.env,
        ...(rendererUrl
          ? { NODE_ENV: 'development', ELECTRON_RENDERER_URL: rendererUrl }
          : { NODE_ENV: 'production' }),
        ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1'
      },
      stdio: ['ignore', 'pipe', 'pipe']
    }
  )

  const stdout = []
  const stderr = []
  child.stdout.on('data', (data) => stdout.push(data.toString()))
  child.stderr.on('data', (data) => stderr.push(data.toString()))

  try {
    await waitForCdp()
    await new Promise((resolve) => setTimeout(resolve, 3000))
    const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
    const mainTarget = targets.find((target) => target.url && !target.url.includes('panel=true'))
    if (!mainTarget?.webSocketDebuggerUrl) throw new Error('Main renderer target not found')

    const client = await connectCdpTarget(mainTarget.webSocketDebuggerUrl)
    await client.send('Runtime.enable')
    await client.send('Page.enable').catch(() => {})
    await client.send('Runtime.evaluate', {
      expression: `window.api.openUrl('zhi://extensions', false)`,
      awaitPromise: true
    })

    const inputInfo = await waitForInput(client)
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
    await client.send('Input.insertText', { text: 'chromewebstoretest123456789012' })
    await new Promise((resolve) => setTimeout(resolve, 300))

    const evaluated = await client.send('Runtime.evaluate', {
      expression: `(() => {
        const input = document.querySelector('.ext-search input')
        const active = document.activeElement
        const button = document.querySelector('.ext-icon-small-btn')
        return {
          url: location.href,
          inputFound: Boolean(input),
          value: input?.value || '',
          activeTag: active?.tagName || '',
          activeClass: active?.className || '',
          activeIsInput: active === input,
          installButtonDisabled: document.querySelector('.ext-install-actions button')?.disabled ?? null,
          webStoreButtonFound: Boolean(button),
          pageText: document.body.innerText.slice(0, 300)
        }
      })()`,
      returnByValue: true,
      awaitPromise: true
    })
    const result = evaluated.result?.value || {}
    const shotPath = path.join(outDir, 'extensions-input-verify.png')
    const screenshot = await client.send('Page.captureScreenshot', {
      format: 'png',
      captureBeyondViewport: true
    })
    fs.writeFileSync(shotPath, Buffer.from(screenshot.data, 'base64'))
    client.close()

    const pass =
      result.activeIsInput &&
      result.value === 'chromewebstoretest123456789012' &&
      result.webStoreButtonFound &&
      result.installButtonDisabled === false
    const payload = {
      pass,
      ...result,
      screenshot: shotPath,
      stdout: stdout.join(''),
      stderr: stderr.join('')
    }
    const resultPath = path.join(outDir, 'extensions-input-result.json')
    fs.writeFileSync(resultPath, JSON.stringify(payload, null, 2), 'utf8')
    console.log(JSON.stringify({ resultPath, pass }, null, 2))
    if (!pass) process.exit(2)
  } finally {
    child.kill()
  }
}

async function waitForInput(client) {
  const deadline = Date.now() + 10000
  while (Date.now() < deadline) {
    const evaluated = await client.send('Runtime.evaluate', {
      expression: `(() => {
        const input = document.querySelector('.ext-search input')
        if (!input) return null
        const rect = input.getBoundingClientRect()
        if (rect.width <= 0 || rect.height <= 0) return null
        return {
          x: rect.left + Math.min(rect.width / 2, 240),
          y: rect.top + rect.height / 2,
          width: rect.width,
          height: rect.height
        }
      })()`,
      returnByValue: true,
      awaitPromise: true
    })
    if (evaluated.result?.value) return evaluated.result.value
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error('Extension input did not become visible')
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
