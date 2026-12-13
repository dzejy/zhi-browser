// The Playwright Electron launcher normally preloads its own ready-event shim.
// An installed app starts without that shim. Attach to our isolated child's two
// loopback endpoints directly and leave its packaged code and startup path intact.
const { spawn } = require('node:child_process')
const { once } = require('node:events')
const { chromium } = require('playwright')
const assert = require('node:assert/strict')
async function packaged({ executablePath, cwd, env, args, direct }) {
  assert(args.some((a) => a.startsWith('--user-data-dir=') && a.includes('zhi-e2e-')))
  const proc = spawn(
    executablePath,
    ['--inspect=127.0.0.1:0', '--remote-debugging-port=0', ...args],
    {
      cwd,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true
    }
  )
  const ended = once(proc, 'exit')
  let output = ''
  const collect = (data) => {
    output = (output + String(data)).slice(-64000)
  }
  proc.stdout.on('data', collect)
  proc.stderr.on('data', collect)
  let socket
  try {
    const start = Date.now()
    let node, dev
    while (!node || !dev) {
      if (proc.exitCode !== null || Date.now() - start > 15000)
        throw Error('Packaged app debug endpoints unavailable')
      node = output.match(/Debugger listening on (ws:\/\/127\.0\.0\.1:\d+\/[a-f0-9-]+)/)?.[1]
      dev = output.match(
        /DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[a-f0-9-]+)/
      )?.[1]
      await new Promise((r) => setTimeout(r, 20))
    }
    socket = new WebSocket(node)
    await once(socket, 'open')
    const pending = new Map()
    let id = 0
    socket.onmessage = (message) => {
      const event = JSON.parse(message.data)
      if (pending.has(event.id)) pending.get(event.id)(event)
    }
    const evaluate = (fn, arg) =>
      new Promise((resolve, reject) => {
        const key = ++id
        const timer = setTimeout(() => {
          pending.delete(key)
          reject(Error('Packaged evaluation timed out'))
        }, 15000)
        pending.set(key, (event) => {
          clearTimeout(timer)
          pending.delete(key)
          if (event.error || event.result?.exceptionDetails)
            reject(
              Error(
                event.result?.exceptionDetails?.exception?.description ||
                  event.error?.message ||
                  'Electron evaluation failed'
              )
            )
          else resolve(event.result.result.value)
        })
        const expression =
          '(' + fn.toString() + ')(require("electron"),' + JSON.stringify(arg) + ')'
        socket.send(
          JSON.stringify({
            id: key,
            method: 'Runtime.evaluate',
            params: {
              expression,
              includeCommandLineAPI: true,
              awaitPromise: true,
              returnByValue: true
            }
          })
        )
      })
    // Electron keeps a blank, unattached WebContents for the new tab; Playwright
    // would wait for a main document that is intentionally never navigated.
    const ready = Date.now()
    let shell
    do {
      shell = await evaluate(
        ({ webContents }) =>
          webContents
            .getAllWebContents()
            .find((w) => w.getURL().endsWith('/renderer/index.html') && !w.isLoadingMainFrame())?.id
      )
      if (shell) break
      await new Promise((r) => setTimeout(r, 60))
    } while (Date.now() - ready < 12000)
    assert(shell, 'No app shell')
    const close = async () => {
      if (proc.exitCode === null)
        await evaluate(({ app }) => {
          setImmediate(() => app.quit())
          return true
        })
      socket.close()
      await ended
    }
    if (direct) {
      const shellEvaluate = (fn, arg) =>
        evaluate(
          ({ webContents }, [id, script]) => webContents.fromId(id).executeJavaScript(script),
          [shell, '(' + fn.toString() + ')(' + JSON.stringify(arg) + ')']
        )
      const begin = Date.now()
      while (
        !(await shellEvaluate(
          () => !!document.querySelector('.browser-shell') && !!window.api?.getAboutInfo
        ))
      ) {
        if (Date.now() - begin > 9000) throw Error('Main window unavailable')
        await new Promise((r) => setTimeout(r, 40))
      }
      proc.on('exit', () => socket.close())
      return { process: () => proc, evaluate, close, shellEvaluate }
    }
    // Initialize only the empty, hidden native backing of a new tab. Its visible
    // UI is the shell, and no web document is replaced. There is no history visit.
    await evaluate(async ({ webContents }, id) => {
      const ui = webContents.fromId(id)
      const state = await ui.executeJavaScript('window.api.getBrowserState()')
      for (const tab of state.tabs) {
        if (!tab.isNewTab || tab.webContentsId < 0) continue
        const empty = webContents.fromId(tab.webContentsId)
        if (empty && empty.getURL() === '') await empty.loadURL('about:blank')
      }
    }, shell)
    const awaitPanel = Date.now()
    while (
      !(await evaluate(({ webContents }) =>
        webContents
          .getAllWebContents()
          .some((w) => w.getURL().includes('panel=true') && !w.isLoadingMainFrame())
      ))
    ) {
      if (Date.now() - awaitPanel > 9000) throw Error('Panel not initialized')
      await new Promise((r) => setTimeout(r, 50))
    }
    const browser = await chromium.connectOverCDP(dev, { timeout: 9000 })
    const context = browser.contexts()[0]
    proc.on('exit', () => {
      socket.close()
      void browser.close().catch(() => {})
    })
    return {
      process: () => proc,
      evaluate,
      context: () => context,
      async close() {
        await close()
        await browser.close().catch(() => {})
      }
    }
  } catch (e) {
    socket?.close()
    if (proc.exitCode === null) proc.kill()
    await ended.catch(() => {})
    throw e
  }
}
module.exports = { packaged }
