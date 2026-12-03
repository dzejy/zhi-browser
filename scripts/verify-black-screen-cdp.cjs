const fs = require('node:fs')
const http = require('node:http')
const os = require('node:os')
const path = require('node:path')
const { spawn } = require('node:child_process')

const port = Number(process.env.ZHI_CDP_PORT || 9333)
const attachOnly = process.env.ZHI_ATTACH_CDP === '1'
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
    req.setTimeout(1000, () => {
      req.destroy(new Error('timeout'))
    })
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

async function main() {
  const userDataDir =
    process.env.ZHI_QA_USER_DATA_DIR || fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-qa-user-data-'))
  const electronPath = require('electron')
  const child = attachOnly
    ? null
    : spawn(
        electronPath,
        [`--remote-debugging-port=${port}`, `--user-data-dir=${userDataDir}`, '.'],
        {
          cwd: process.cwd(),
          env: {
            ...process.env,
            ...(rendererUrl
              ? {
                  NODE_ENV: 'development',
                  ELECTRON_RENDERER_URL: rendererUrl
                }
              : {
                  NODE_ENV: 'production'
                }),
            ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1'
          },
          stdio: ['ignore', 'pipe', 'pipe']
        }
      )

  const stdout = []
  const stderr = []
  child?.stdout.on('data', (data) => stdout.push(data.toString()))
  child?.stderr.on('data', (data) => stderr.push(data.toString()))

  try {
    await waitForCdp()
    await new Promise((resolve) => setTimeout(resolve, 3500))

    const targets = await requestJson(`http://127.0.0.1:${port}/json/list`)
    const pageSummaries = []

    const pageTargets = targets.filter((target) => target.webSocketDebuggerUrl)
    for (let i = 0; i < pageTargets.length; i++) {
      const target = pageTargets[i]
      try {
        const client = await connectCdpTarget(target.webSocketDebuggerUrl)
        await client.send('Runtime.enable')
        await client.send('Page.enable').catch(() => {})
        const expression = `(() => {
          const root = document.querySelector('#root')
          const rootRect = root?.getBoundingClientRect()
          const bodyStyle = getComputedStyle(document.body)
          return {
            url: location.href,
            title: document.title,
            bodyText: document.body.innerText.slice(0, 500),
            rootChildren: root?.children.length ?? null,
            rootHtmlStart: root?.innerHTML.slice(0, 500) ?? null,
            rootRect: rootRect
              ? {
                  width: rootRect.width,
                  height: rootRect.height,
                  x: rootRect.x,
                  y: rootRect.y
                }
              : null,
            bodyBackground: bodyStyle.backgroundColor,
            bodyColor: bodyStyle.color
          }
        })()`
        const evaluated = await client.send('Runtime.evaluate', {
          expression,
          returnByValue: true,
          awaitPromise: true
        })
        const summary = evaluated.result?.value || { evaluationResult: evaluated }
        const shotPath = path.join(outDir, `black-screen-cdp-page-${i}.png`)
        const screenshot = await client
          .send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true })
          .catch(() => null)
        if (screenshot?.data) fs.writeFileSync(shotPath, Buffer.from(screenshot.data, 'base64'))
        client.close()
        pageSummaries.push({ target, ...summary, screenshot: screenshot?.data ? shotPath : null })
      } catch (error) {
        pageSummaries.push({ target, error: String(error) })
      }
    }

    const result = {
      userDataDir,
      rendererUrl,
      spawnedPid: child?.pid || null,
      windowScreenshots: child?.pid ? await captureWindowScreenshots(child.pid) : [],
      targets,
      pages: pageSummaries,
      stdout: stdout.join(''),
      stderr: stderr.join('')
    }
    const resultPath = path.join(outDir, 'black-screen-cdp-result.json')
    fs.writeFileSync(resultPath, JSON.stringify(result, null, 2), 'utf8')
    console.log(JSON.stringify({ resultPath, pages: pageSummaries.length }, null, 2))
  } finally {
    child?.kill()
  }
}

function captureWindowScreenshots(rootPid) {
  const scriptPath = path.join(outDir, `capture-window-${rootPid}.ps1`)
  const jsonPath = path.join(outDir, `black-screen-window-${rootPid}.json`)
  const escapedOutDir = outDir.replace(/'/g, "''")
  const script = `
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class Win32Capture {
  public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
  public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
}
"@
$root = ${rootPid}
$all = Get-CimInstance Win32_Process
$ids = New-Object 'System.Collections.Generic.HashSet[uint32]'
[void]$ids.Add([uint32]$root)
$changed = $true
while ($changed) {
  $changed = $false
  foreach ($p in $all) {
    if ($ids.Contains([uint32]$p.ParentProcessId) -and -not $ids.Contains([uint32]$p.ProcessId)) {
      [void]$ids.Add([uint32]$p.ProcessId)
      $changed = $true
    }
  }
}
$outDir = '${escapedOutDir}'
$captures = New-Object System.Collections.Generic.List[object]
$callback = [Win32Capture+EnumWindowsProc]{
  param([IntPtr]$hWnd, [IntPtr]$lParam)
  if (-not [Win32Capture]::IsWindowVisible($hWnd)) { return $true }
  [uint32]$pid = 0
  [void][Win32Capture]::GetWindowThreadProcessId($hWnd, [ref]$pid)
  if (-not $ids.Contains($pid)) { return $true }
  $rect = New-Object Win32Capture+RECT
  if (-not [Win32Capture]::GetWindowRect($hWnd, [ref]$rect)) { return $true }
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  if ($width -lt 80 -or $height -lt 80) { return $true }
  $file = Join-Path $outDir ("black-screen-window-{0}-{1}.png" -f $root, $captures.Count)
  $bitmap = New-Object System.Drawing.Bitmap($width, $height)
  $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
  $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
  $bitmap.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
  $graphics.Dispose()
  $bitmap.Dispose()
  $captures.Add([pscustomobject]@{ pid = $pid; hwnd = $hWnd.ToInt64(); x = $rect.Left; y = $rect.Top; width = $width; height = $height; path = $file })
  return $true
}
[void][Win32Capture]::EnumWindows($callback, [IntPtr]::Zero)
$captures | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath '${jsonPath.replace(/'/g, "''")}' -Encoding UTF8
`
  fs.writeFileSync(scriptPath, script, 'utf8')
  return new Promise((resolve) => {
    const ps = spawn('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', scriptPath], {
      stdio: ['ignore', 'ignore', 'ignore']
    })
    ps.on('exit', () => {
      try {
        const raw = fs.readFileSync(jsonPath, 'utf8').trim()
        resolve(raw ? JSON.parse(raw) : [])
      } catch {
        resolve([])
      }
    })
  })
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

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
