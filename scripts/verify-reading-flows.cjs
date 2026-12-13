// Real Electron and a loopback article / AI fixture. Requires npm run build.
const assert = require('node:assert/strict')
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const http = require('node:http')
const { _electron } = require('playwright')

const root = path.resolve(__dirname, '..')
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-reading-audit-'))
const out = path.join(
  root,
  'tmp-qa-ui',
  'audit-reading',
  process.argv.includes('--baseline')
    ? 'before'
    : process.env.ZHI_READING_QA_APP
      ? 'clean-runtime'
      : 'after'
)
fs.mkdirSync(out, { recursive: true })
const checks = []
const requests = []
let held,
  holdNext = false,
  port,
  application,
  ui
const paragraph =
  'A local water survey recorded thirty water samples in April. The researchers compared two rivers and published their results in an appendix. '
const article =
  '<!doctype html><meta charset="utf-8"><title>River survey QA</title><article><h1>River survey QA</h1>' +
  Array.from(
    { length: 7 },
    (_, i) => '<p>Section ' + (i + 1) + '. ' + paragraph.repeat(2) + '</p>'
  ).join('') +
  '<p>Further reading about the river survey: <a id="qa-link" href="/linked">river data</a></p></article><input id="draft"><button id="advance">Count</button><output id="count">0</output>' +
  '<script>document.querySelector("#advance").addEventListener("click",()=>document.querySelector("#count").textContent="1")</script>'

const server = http.createServer(async (req, res) => {
  if (req.url === '/pending-navigation') {
    res.on('close', () => {})
    return
  }
  if (req.method !== 'POST') {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
    res.end(article)
    return
  }
  const chunks = []
  for await (const chunk of req) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString())
  requests.push(body.messages)
  const last = body.messages.at(-1).content
  if (last === 'hold-qa' || holdNext) {
    holdNext = false
    held = res
    return
  }
  if (last === 'verbose-error-qa') {
    res.writeHead(429, { 'content-type': 'application/json' })
    res.end(JSON.stringify({ error: { message: 'quota denied qa-fictional-token '.repeat(1000) } }))
    return
  }
  if (last === 'fail-qa') {
    res.writeHead(429)
    res.end('quota denied qa-fictional-token')
    return
  }
  res.setHeader('content-type', 'application/json')
  res.end(
    JSON.stringify({
      choices: [
        {
          message: {
            content: last.includes('[1]')
              ? Array.from(last.matchAll(/^\[(\d+)\]/gm), (m) => '[' + m[1] + '] 水样记录').join(
                  '\n'
                )
              : 'QA reply'
          }
        }
      ]
    })
  )
})
async function until(probe, message, timeout = 6000) {
  const end = Date.now() + timeout
  while (Date.now() < end) {
    if (await probe()) return
    await new Promise((resolve) => setTimeout(resolve, 60))
  }
  throw new Error(message)
}
async function check(name, run) {
  try {
    await run()
    checks.push({ name, ok: true })
  } catch (error) {
    checks.push({ name, ok: false, error: String(error.message).slice(0, 450) })
  }
  console.log(checks.at(-1).ok ? 'PASS' : 'FAIL', name, checks.at(-1).error || '')
}
async function boot() {
  const env = { ...process.env, NODE_ENV: 'production', ZHI_ALLOW_MULTI_INSTANCE_FOR_QA: '1' }
  delete env.ELECTRON_RUN_AS_NODE
  delete env.ELECTRON_RENDERER_URL
  application = await _electron.launch({
    cwd: process.env.ZHI_READING_QA_APP || root,
    args: ['--user-data-dir=' + profile, process.env.ZHI_READING_QA_APP || '.'],
    env,
    timeout: 25000
  })
  await application.firstWindow()
  await until(
    async () => {
      for (const page of application.context().pages()) {
        if (!page.url().includes('/out/renderer/index.html') || page.url().includes('panel=true'))
          continue
        if (await page.evaluate(() => !!window.api?.getAboutInfo).catch(() => false)) {
          ui = page
          return true
        }
      }
      return false
    },
    'main shell not ready',
    15000
  )
  const info = await ui.evaluate(() => window.api.getAboutInfo())
  assert.equal(path.dirname(info.userDataPath), profile, 'wrong test profile')
}
// Evaluate only in our test article or the application's own panel.
async function surface(which, script) {
  return application.evaluate(
    async ({ webContents }, { which, script, articleUrl }) => {
      const wc = webContents
        .getAllWebContents()
        .find((wc) =>
          which === 'article' ? wc.getURL() === articleUrl : wc.getURL().includes('panel=true')
        )
      if (!wc) return null
      return wc.executeJavaScript(script)
    },
    { which, script, articleUrl: 'http://127.0.0.1:' + port + '/article' }
  )
}
const articleJS = (script) => surface('article', script)
const panelJS = (script) => surface('panel', script)
async function enterText(value, event) {
  await panelJS(
    '(()=>{const el=document.querySelector(".ai-input");Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(el,' +
      JSON.stringify(value) +
      ');el.dispatchEvent(new Event("input",{bubbles:true}));})()'
  )
  if (event) await panelJS(event)
}
async function main() {
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  port = server.address().port
  await boot()
  const url = 'http://127.0.0.1:' + port + '/article'
  await ui.evaluate(
    async ({ url, port }) => {
      await window.api.updateSettings({
        ai: {
          enabled: true,
          baseUrl: 'http://127.0.0.1:' + port + '/v1',
          apiKey: 'qa-fictional-token',
          model: 'qa'
        }
      })
      const s = await window.api.getBrowserState()
      await window.api.loadUrl(s.activeTabId, url)
    },
    { url, port }
  )
  await until(
    () => articleJS('document.readyState==="complete" && !!document.querySelector("#draft")'),
    'article did not load'
  )
  if (process.argv.includes('--long-article')) {
    await check(
      'Long article extraction leaves the desktop main event loop responsive',
      async () => {
        const paragraphs = 2400
        await articleJS(
          `document.querySelector('article').insertAdjacentHTML('beforeend', ('<p>Field record. '+ 'A river monitoring station recorded temperature and water levels. '.repeat(3)+'</p>').repeat(${paragraphs}))`
        )
        await application.evaluate(async () => {
          globalThis.readQaDelays = []
          let last = performance.now()
          globalThis.readQaTimer = setInterval(() => {
            const now = performance.now()
            globalThis.readQaDelays.push(now - last)
            last = now
          }, 20)
          await new Promise((resolve) => setTimeout(resolve, 60))
        })
        const start = Date.now()
        const result = await ui.evaluate(() => window.api.readerEnter())
        const maxGapMs = await application.evaluate(async () => {
          await new Promise((resolve) => setTimeout(resolve, 60))
          clearInterval(globalThis.readQaTimer)
          return Math.round(Math.max(...globalThis.readQaDelays))
        })
        const sample = {
          paragraphs,
          elapsedMs: Date.now() - start,
          maxGapMs,
          articleChars: result?.article?.length
        }
        fs.writeFileSync(
          path.join(out, 'long-article-timing.json'),
          JSON.stringify(sample, null, 2)
        )
        console.log(JSON.stringify(sample))
        assert.ok(result.success && result.article.content.includes('Field record.'))
        assert.ok(maxGapMs < 450, 'desktop main event loop stalled ' + maxGapMs + ' ms')
        await ui.evaluate(() => window.api.readerExit())
      }
    )
    return
  }
  if (!process.argv.includes('--baseline'))
    await check('Windows system storage protects the configured test AI key on disk', async () => {
      const prefs = fs.readFileSync(path.join(profile, 'browser-data', 'preferences.json'), 'utf8')
      assert.ok(!prefs.includes('qa-fictional-token') && JSON.parse(prefs)._encryptedAiKey)
      assert.equal(
        await ui.evaluate(async () => {
          const settings = await window.api.getSettings()
          return settings.credentials.ai && settings.ai.apiKey === '' && !JSON.stringify(settings).includes('qa-fictional-token')
        }),
        true
      )
    })
  await check('Reader exit preserves unsaved input and original page event listeners', async () => {
    await articleJS('document.querySelector("#draft").value="retained draft"')
    const result = await ui.evaluate(() => window.api.readerEnter())
    assert.equal(result.success, true, result.error)
    assert.equal(await ui.evaluate(() => window.api.readerExit()), true)
    assert.deepEqual(
      await articleJS(
        '(()=>{document.querySelector("#advance").click();return [document.querySelector("#draft").value,document.querySelector("#count").textContent]})()'
      ),
      ['retained draft', '1']
    )
  })
  await check('AI summary and selection are sent from the local article', async () => {
    const summary = await ui.evaluate(() => window.api.summarizeCurrentPage())
    assert.ok(summary.success, summary.error)
    assert.match(requests.at(-1).at(-1).content, /thirty water samples/)
    await articleJS(
      '(()=>{const r=document.createRange();r.selectNodeContents(document.querySelector("article p"));const s=getSelection();s.removeAllRanges();s.addRange(r)})()'
    )
    const selected = await ui.evaluate(() => window.api.explainSelection())
    assert.ok(selected.success, selected.error)
    assert.match(requests.at(-1).at(-1).content, /Section 1/)
  })
  await check('Nested article and main send the article only once', async () => {
    try {
      await articleJS(`(() => {
        const article = document.querySelector('article')
        const main = document.createElement('main')
        article.before(main)
        main.append(article)
      })()`)
      const page = await ui.evaluate(() => window.api.extractCurrentPage())
      assert.equal(
        page.text.split('Section 1.').length - 1,
        1,
        'the same article was included twice'
      )
    } finally {
      await articleJS(
        "document.querySelector('main')?.replaceWith(document.querySelector('article'))"
      )
    }
  })
  await check('AI selected-text requests respect the configured page input limit', async () => {
    const prior = await ui.evaluate(() => window.api.getSettings())
    try {
      await ui.evaluate(() => window.api.updateSettings({ ai: { maxInputChars: 1000 } }))
      await articleJS(`(() => {
        const r = document.createRange()
        r.selectNodeContents(document.querySelector('article'))
        const selection = getSelection()
        selection.removeAllRanges()
        selection.addRange(r)
      })()`)
      const result = await ui.evaluate(() => window.api.explainSelection())
      assert.ok(result.success, result.error)
      const selected = requests.at(-1).at(-1).content
      assert.match(selected, /Section 1/)
      assert.ok(!selected.includes('Section 7') && selected.endsWith('[内容已截断]'))
      assert.ok(selected.length <= 1000 + '\n\n[内容已截断]'.length)
    } finally {
      await ui.evaluate(
        (maxInputChars) => window.api.updateSettings({ ai: { maxInputChars } }),
        prior.ai.maxInputChars
      )
      await articleJS('getSelection().removeAllRanges()')
    }
  })
  await check('AI HTTP failure redacts secret and next request succeeds', async () => {
    const { failed, recovered } = await ui.evaluate(async () => ({
      failed: await window.api.chatWithAI('fail-qa'),
      recovered: await window.api.chatWithAI('retry-qa')
    }))
    assert.ok(
      !failed.success &&
        failed.error.includes('quota denied') &&
        !failed.error.includes('qa-fictional-token')
    )
    assert.equal(recovered.text, 'QA reply')
  })
  await check('Article translation inserts actual text and can be removed', async () => {
    await ui.evaluate(() => window.api.translatePage(true))
    assert.ok(
      await articleJS(
        'Array.from(document.querySelectorAll(".zhi-translate-inline")).some(e=>e.textContent==="水样记录")'
      )
    )
    await ui.evaluate(() => window.api.translatePage(false))
    assert.equal(await articleJS('document.querySelectorAll(".zhi-translate-block").length'), 0)
  })
  if (!process.argv.includes('--baseline')) {
    await check(
      'Reader selection, visible-frame translation and toolbar follow the current tab',
      async () => {
        const first = (await ui.evaluate(() => window.api.getBrowserState())).activeTabId
        // Snowline starts with eight daily tools. Verify the default overflow
        // path before pinning these two controls for the active-state checks.
        if(!await ui.locator('.toolbar button[title="阅读模式"]').count()){
          await ui.locator('.tools-trigger').click()
          await ui.locator('button[title="阅读模式"]').waitFor()
          await ui.locator('button[title="沉浸式翻译"]').waitFor()
          await ui.locator('.tools-trigger').click()
        }
        await ui.evaluate(()=>window.api.updateSettings({personal:{layout:{pins:['reader','translate','ai']}}}))
        await ui.locator('.toolbar button[title="阅读模式"]').click()
        await until(
          () =>
            articleJS(
              '!!document.querySelector("#zhi-reader-dialog iframe")?.contentDocument?.querySelector("main p")'
            ),
          'reader text missing'
        )
        await articleJS(
          '(()=>{const d=document.querySelector("#zhi-reader-dialog iframe").contentDocument; const r=d.createRange(); r.selectNodeContents(d.querySelector("main p")); const sel=d.getSelection(); sel.removeAllRanges();sel.addRange(r)})()'
        )
        assert.ok((await ui.evaluate(() => window.api.explainSelection())).success)
        assert.match(requests.at(-1).at(-1).content, /Section 1/)
        await ui.evaluate(() => window.api.translatePage(true))
        assert.ok(
          await articleJS(
            '!!document.querySelector("#zhi-reader-dialog iframe").contentDocument.querySelector(".zhi-translate-inline")'
          )
        )
        assert.equal(await articleJS('document.querySelectorAll(".zhi-translate-block").length'), 0)
        const screenshot = await application.evaluate(async ({ webContents }, url) => {
          const wc = webContents.getAllWebContents().find((w) => w.getURL() === url)
          return (await wc.capturePage()).toPNG().toString('base64')
        }, url)
        fs.writeFileSync(path.join(out, 'reader-translated.png'), Buffer.from(screenshot, 'base64'))
        await ui.evaluate(() => window.api.createTab('zhi://newtab', true))
        await until(
          async () => !(await ui.evaluate(() => window.api.readerState())).reader,
          'new tab reused reader state'
        )
        assert.equal(
          await ui.locator('button[title="沉浸式翻译"]').getAttribute('aria-pressed'),
          'false'
        )
        await ui.evaluate((id) => window.api.switchTab(id), first)
        await until(
          async () =>
            (await ui.locator('button[title="退出阅读模式"][aria-pressed="true"]').count()) === 1,
          'restored reader toolbar missing'
        )
        assert.equal(
          await ui.locator('button[title="沉浸式翻译"]').getAttribute('aria-pressed'),
          'true'
        )
        await articleJS('document.querySelector("#zhi-reader-dialog button").click()')
        await until(
          async () =>
            (await ui.locator('button[title="阅读模式"][aria-pressed="false"]').count()) === 1,
          'page exit did not update toolbar'
        )
        assert.equal(
          await ui.locator('button[title="沉浸式翻译"]').getAttribute('aria-pressed'),
          'false'
        )
      }
    )
    await check('Reader article links stay legible and wrap inside a narrow viewport', async () => {
      assert.ok((await ui.evaluate(() => window.api.readerEnter())).success)
      try {
        await until(
          () =>
            articleJS(
              '!!document.querySelector("#zhi-reader-dialog iframe")?.contentDocument?.querySelector("a[href]")'
            ),
          'reader link unavailable'
        )
        const metrics = await articleJS(`(() => {
          const frame = document.querySelector('#zhi-reader-dialog iframe')
          frame.style.width = '340px'
          const doc = frame.contentDocument
          const anchor = doc.querySelector('a[href]')
          anchor.textContent = 'https://example.test/'+'longaddress'.repeat(18)
          anchor.focus()
          anchor.scrollIntoView({block:'center'})
          const style = doc.defaultView.getComputedStyle(anchor)
          return {color:style.color, background:doc.defaultView.getComputedStyle(doc.body).backgroundColor,
            underline:style.textDecorationLine, fits:doc.documentElement.scrollWidth <= frame.clientWidth + 1}
        })()`)
        const luminance = (color) =>
          color
            .match(/[0-9.]+/g)
            .slice(0, 3)
            .map((n) => {
              const v = Number(n) / 255
              return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
            })
            .reduce((total, v, i) => total + v * [0.2126, 0.7152, 0.0722][i], 0)
        const [low, high] = [luminance(metrics.color), luminance(metrics.background)].sort(
          (a, b) => a - b
        )
        const contrast = (high + 0.05) / (low + 0.05)
        const guest = application
          .context()
          .pages()
          .find((page) => page.url() === url)
        const link = guest.frameLocator('#zhi-reader-dialog iframe').locator('a[href]').first()
        await link.screenshot({ path: path.join(out, 'reader-link-narrow.png') })
        fs.writeFileSync(
          path.join(out, 'reader-link-metrics.json'),
          JSON.stringify({ ...metrics, contrast }, null, 2)
        )
        assert.ok(contrast >= 4.5, 'link contrast ' + contrast)
        assert.equal(metrics.underline, 'underline')
        assert.equal(metrics.fits, true)
      } finally {
        await ui.evaluate(() => window.api.readerExit())
      }
    })
    await check(
      'Following an article link in reader navigates the actual browser tab',
      async () => {
        const state = await ui.evaluate(() => window.api.getBrowserState())
        assert.ok((await ui.evaluate(() => window.api.readerEnter())).success)
        await until(
          () =>
            articleJS(
              '!!document.querySelector("#zhi-reader-dialog iframe")?.contentDocument?.querySelector("a[href]")'
            ),
          'reader link unavailable'
        )
        await articleJS(
          'document.querySelector("#zhi-reader-dialog iframe").contentDocument.querySelector("a[href]").click()'
        )
        await until(async () => {
          const s = await ui.evaluate(() => window.api.getBrowserState())
          return s.tabs.find((t) => t.id === state.activeTabId)?.url.endsWith('/linked')
        }, 'reader link stayed inside its iframe')
        await ui.evaluate(({ id, url }) => window.api.loadUrl(id, url), {
          id: state.activeTabId,
          url
        })
        await until(() => articleJS('!!document.querySelector("#draft")'), 'article did not return')
      }
    )
    await check(
      'A slow reader extraction cannot display an older article over a same-URL reload',
      async () => {
        const first = (await ui.evaluate(() => window.api.getBrowserState())).activeTabId
        // Hold delivery of the real extraction result while Chromium reloads the same fixture URL.
        await application.evaluate(({ webContents }, url) => {
          const page = webContents.getAllWebContents().find((w) => w.getURL() === url)
          const extract = page.executeJavaScriptInIsolatedWorld.bind(page)
          page.executeJavaScriptInIsolatedWorld = async (...args) => {
            page.executeJavaScriptInIsolatedWorld = extract
            const result = await extract(...args)
            await new Promise((resolve) => {
              globalThis.releaseReaderQa = resolve
            })
            return result
          }
        }, url)
        const pending = ui.evaluate(() => window.api.readerEnter())
        try {
          await until(
            () => application.evaluate(() => Boolean(globalThis.releaseReaderQa)),
            'reader did not extract'
          )
          const originalTime = await articleJS('performance.timeOrigin')
          await ui.evaluate((id) => window.api.reload(id), first)
          await until(async () => {
            const time = await articleJS('performance.timeOrigin')
            return time && time !== originalTime
          }, 'same-URL article did not reload')
          await application.evaluate(() => globalThis.releaseReaderQa())
          const reply = await pending
          assert.equal(reply.success, false)
          assert.equal(
            await articleJS('!!document.querySelector("#zhi-reader-dialog[open]")'),
            false
          )
        } finally {
          await application.evaluate(() => {
            globalThis.releaseReaderQa?.()
            delete globalThis.releaseReaderQa
          })
          await pending.catch(() => {})
          await ui.evaluate(() => window.api.readerExit())
        }
      }
    )
    await check('Changing tabs during a page AI request discards the old page reply', async () => {
      const first = (await ui.evaluate(() => window.api.getBrowserState())).activeTabId
      held = null
      holdNext = true
      const request = ui.evaluate(() => window.api.summarizeCurrentPage())
      await until(() => !!held, 'page request did not start')
      await ui.evaluate(() => window.api.createTab('zhi://newtab', true))
      await until(
        async () => (await ui.evaluate(() => window.api.getBrowserState())).activeTabId !== first,
        'new tab not active'
      )
      held.end(JSON.stringify({ choices: [{ message: { content: 'reply to old page' } }] }))
      const result = await request
      assert.ok(!result.success && !result.text)
      assert.equal((await ui.evaluate(() => window.api.summarizeCurrentPage())).success, false)
      await ui.evaluate((id) => window.api.switchTab(id), first)
      held = null
    })
    await check('Reloading the same URL cancels the previous document AI request', async () => {
      held = null
      holdNext = true
      const request = ui.evaluate(() => window.api.summarizeCurrentPage())
      await until(() => !!held, 'request did not reach provider')
      await articleJS('location.reload()')
      await until(() => held.destroyed, 'reload did not cancel previous document')
      const result = await request
      assert.ok(!result.success && !result.text)
      await until(
        () => articleJS('document.readyState==="complete" && !!document.querySelector("#draft")'),
        'reload did not settle'
      )
      held = null
    })
    await check('Long JSON provider errors are bounded and redact repeated API keys', async () => {
      const result = await ui.evaluate(() => window.api.chatWithAI('verbose-error-qa'))
      assert.ok(
        !result.success && result.error.includes('quota denied') && result.error.length < 2100
      )
      assert.ok(!result.error.includes('qa-fictional-token'))
    })
    await check(
      'Stopped navigation clears old translation placeholders in the original document',
      async () => {
        held = null
        holdNext = true
        const job = ui.evaluate(() => window.api.translatePage(true))
        await until(() => !!held, 'translation not pending')
        const state = await ui.evaluate(() => window.api.getBrowserState())
        const wcId = state.tabs.find((t) => t.id === state.activeTabId).webContentsId
        await application.evaluate(
          ({ webContents }, { wcId, pendingUrl }) => {
            const wc = webContents.fromId(wcId)
            void wc.loadURL(pendingUrl).catch(() => {})
            setTimeout(() => {
              if (!wc.isDestroyed()) wc.stop()
            }, 150)
          },
          { wcId, pendingUrl: 'http://127.0.0.1:' + port + '/pending-navigation' }
        )
        await job
        await until(
          () =>
            articleJS(
              'document.querySelectorAll(".zhi-translate-block").length===0 && !window.__zhiTranslateActive'
            ),
          'old page remained in a loading state'
        )
        held = null
      }
    )
    await check(
      'Turning off translation aborts HTTP and removes pending placeholders',
      async () => {
        held = null
        holdNext = true
        const job = ui.evaluate(() => window.api.translatePage(true))
        await until(() => !!held, 'translation did not reach HTTP fixture')
        await ui.evaluate(() => window.api.translatePage(false))
        await until(() => held.destroyed, 'translation HTTP connection not cancelled')
        await job
        assert.equal(await articleJS('document.querySelectorAll(".zhi-translate-block").length'), 0)
        held = null
      }
    )
  }
  await ui.evaluate(() => window.api.showPanel('ai'))
  await until(
    () => panelJS('!!document.querySelector(".ai-input:not(:disabled)")'),
    'AI panel not ready'
  )
  const submit = 'document.querySelector(".ai-send-button").click()'
  const clear = 'document.querySelector(".ai-clear-button").click()'
  await check('Chinese composition confirmation does not submit AI draft', async () => {
    const before = requests.length
    await enterText(
      '输入法确认',
      'document.querySelector(".ai-input").dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",isComposing:true,bubbles:true}))'
    )
    await new Promise((r) => setTimeout(r, 200))
    assert.equal(requests.length, before)
    assert.equal(await panelJS('document.querySelector(".ai-input").value'), '输入法确认')
  })
  await panelJS(clear)
  await check('Second chat turn includes prior question and answer', async () => {
    await enterText('first-qa', submit)
    await until(
      () => panelJS('!!document.querySelector(".ai-message-assistant .ai-message-copy")'),
      'first response not visible'
    )
    await enterText('follow-qa', submit)
    await until(() => requests.at(-1).at(-1).content === 'follow-qa', 'follow-up not sent')
    assert.deepEqual(
      requests
        .at(-1)
        .slice(-3)
        .map((m) => [m.role, m.content]),
      [
        ['user', 'first-qa'],
        ['assistant', 'QA reply'],
        ['user', 'follow-qa']
      ]
    )
  })
  await until(() => panelJS('!document.querySelector(".ai-loading")'), 'AI request did not finish')
  await panelJS(clear)
  await check('Page questions include the active article and stay out of ordinary chat', async () => {
    await panelJS('document.querySelectorAll(".ai-modes button")[1].click()')
    await enterText('article-qa', submit)
    await until(() => panelJS('!!document.querySelector(".ai-message-copy")'), 'page answer missing')
    const pagePrompt = requests.at(-1).at(-1).content
    assert.match(pagePrompt, /thirty water samples/)
    assert.match(pagePrompt, /article-qa/)
    await panelJS('document.querySelectorAll(".ai-modes button")[0].click()')
    await enterText('ordinary-qa', submit)
    await until(() => requests.at(-1).at(-1).content === 'ordinary-qa', 'ordinary conversation missing')
    assert.ok(!JSON.stringify(requests.at(-1)).includes('article-qa'))
    await until(() => panelJS('!document.querySelector(".ai-loading")'), 'chat did not settle')
  })
  await check('Stop and retry preserve previous answers and a new unsent draft', async () => {
    const previous = await panelJS('document.querySelectorAll(".ai-message-copy").length')
    holdNext = true
    await enterText('retry-qa', submit)
    await until(() => !!held && !held.destroyed, 'pending response missing')
    await enterText('next-draft', submit)
    await until(() => held.destroyed, 'stop did not cancel the request')
    await until(() => panelJS('!!document.querySelector(".ai-error button")'), 'no retry after stop')
    await panelJS('document.querySelector(".ai-error button").click()')
    await until(() => panelJS('document.querySelectorAll(".ai-message-copy").length===' + (previous + 1)), 'retry answer missing')
    assert.equal(await panelJS('document.querySelector(".ai-input").value'), 'next-draft')
    assert.equal(await panelJS('Array.from(document.querySelectorAll(".ai-message-user")).filter(el=>el.textContent.includes("retry-qa")).length'), 1)
  })
  await panelJS(clear)
  await check('Failed chat retries once without duplicating the user message', async () => {
    const count = requests.length
    await enterText('fail-qa', submit)
    await until(() => panelJS('!!document.querySelector(".ai-error button")'), 'retry missing after 429')
    await panelJS('document.querySelector(".ai-error button").click()')
    await until(() => requests.length===count+2, 'retry request missing')
    await until(() => panelJS('!!document.querySelector(".ai-error button")'), 'second 429 missing')
    assert.equal(await panelJS('document.querySelectorAll(".ai-message-user").length'), 1)
  })
  await panelJS(clear)
  held = undefined
  await check('Clearing a pending chat prevents a late answer from reappearing', async () => {
    await enterText('hold-qa', submit)
    await until(() => !!held, 'slow request did not start')
    await panelJS(clear)
    if (!process.argv.includes('--baseline'))
      await until(() => held.destroyed, 'cancel did not close the pending HTTP response')
    if (!held.destroyed)
      held.end(JSON.stringify({ choices: [{ message: { content: 'stale reply' } }] }))
    await until(() => panelJS('!document.querySelector(".ai-loading")'), 'clear did not settle')
    await new Promise((r) => setTimeout(r, 120))
    assert.equal(await panelJS('document.querySelectorAll(".ai-message").length'), 0)
  })
  await ui.evaluate(() => window.api.hidePanel())
  await check(
    'History clear failure preserves list, reports failure and allows retry',
    async () => {
      const saved = path.join(profile, 'browser-data', 'history.json')
      assert.ok((await ui.evaluate(() => window.api.getHistory())).some((x) => x.url === url))
      fs.renameSync(saved, saved + '.original')
      fs.mkdirSync(saved)
      try {
        const result = await ui.evaluate(() => window.api.clearHistory())
        assert.equal(result.success, false)
        assert.ok((await ui.evaluate(() => window.api.getHistory())).some((x) => x.url === url))
      } finally {
        fs.rmdirSync(saved)
        fs.renameSync(saved + '.original', saved)
      }
      assert.equal((await ui.evaluate(() => window.api.clearHistory())).success, true)
      assert.deepEqual(JSON.parse(fs.readFileSync(saved, 'utf8')), [])
    }
  )
  const theme = await ui.evaluate(() =>
    window.api.themesCreateCustom({ name: 'Audit theme', colors: { frame: '#324a61' } })
  )
  await application.close()
  application = null
  const registryPath = path.join(profile, 'themes', '_registry.json')
  const registry = JSON.parse(fs.readFileSync(registryPath, 'utf8'))
  registry.themes.unshift(null)
  fs.writeFileSync(registryPath, JSON.stringify(registry))
  await boot()
  if (!process.argv.includes('--baseline'))
    await check('AI credential decrypts after a full app restart', async () => {
      assert.equal(
        await ui.evaluate(async () => {
          const settings = await window.api.getSettings()
          return settings.credentials.ai && settings.ai.apiKey === '' && !JSON.stringify(settings).includes('qa-fictional-token')
        }),
        true
      )
      assert.equal((await ui.evaluate(() => window.api.chatWithAI('retry-qa'))).success, true)
    })
  await check('Restart retains valid active theme alongside damaged registry row', async () => {
    const state = await ui.evaluate(async () => ({
      list: await window.api.themesList(),
      active: await window.api.themesGetActive()
    }))
    assert.ok(state.list.some((x) => x.id === theme.id && x.active))
    assert.equal(state.active.id, theme.id)
  })
}
main()
  .catch((error) => checks.push({ name: 'runner', ok: false, error: String(error) }))
  .finally(async () => {
    try {
      held?.destroy()
      if (application) await application.close()
      server.closeAllConnections()
      server.close()
      const filename = process.argv.includes('--long-article')
        ? 'long-article-result.json'
        : 'result.json'
      fs.writeFileSync(path.join(out, filename), JSON.stringify(checks, null, 2))
      if (
        path.dirname(profile) === path.resolve(os.tmpdir()) &&
        path.basename(profile).startsWith('zhi-reading-audit-')
      )
        fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
    } finally {
      console.log(
        JSON.stringify({
          passed: checks.filter((x) => x.ok).length,
          failures: checks.filter((x) => !x.ok)
        })
      )
      if (checks.some((x) => !x.ok)) process.exitCode = 1
    }
  })
