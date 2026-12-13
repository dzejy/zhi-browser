const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const { fixture, until, sleep } = require('./qa/harness.cjs')
const posted = []
const token = 'qa-private-chunk-value'
const h = fixture('research', async (req, res) => {
  if (req.method !== 'POST') {
    const title =
      { '/one': '山脉调查', '/two': '冰川年鉴', '/three': '临时草稿', '/private': 'Private' }[
        req.url.split('?')[0]
      ] || 'Local'
    res.setHeader('Content-Type', 'text/html; charset=utf-8')
    res.setHeader('Set-Cookie', 'siteprivate=cookie; Path=/')
    return res.end(
      '<title>' +
        title +
        '</title><link rel="icon" href="data:,"><style>body{font:18px/1.7 sans-serif;margin:60px;color:#20384b}table{border-collapse:collapse}th,td{padding:12px;border:1px solid #ccc}</style>' +
        '<article><h1>' +
        title +
        '</h1><p>Visible record ' +
        title +
        ' in 2026.</p><p>这项调查于冬季进行，研究者标记了三个观测站，分别位于山脚、冰舌和积雪区。</p>' +
        '<div contenteditable="true">UNSENT-DRAFT</div><p style="display:none">HIDDEN-SECRET</p><form><textarea>NOT-FOR-AI</textarea></form>' +
        '<table><tr><th>站点</th><th>海拔</th></tr><tr><td>甲</td><td>3280 米</td></tr><tr hidden><td>HIDDEN-CELL</td></tr></table></article>'
    )
  }
  let body = ''
  for await (const data of req) body += data
  const input = JSON.parse(body)
  posted.push({ input, headers: req.headers })
  if (input.stream) {
    res.setHeader('Content-Type', 'text/event-stream; charset=utf-8')
    const pieces = body.includes('redaction-fixture')
      ? ['公开文字。' + token + token + token + token + 'qa-private-', 'chunk-value，完毕']
      : ['冬季观测。', '海拔 3280 米。']
    for (const content of pieces) {
      const b = Buffer.from(
        'data: ' + JSON.stringify({ choices: [{ delta: { content } }] }) + '\r\n\r\n'
      )
      const at = b.indexOf(Buffer.from(content)) + 1
      res.write(b.subarray(0, at))
      await sleep(35)
      res.write(b.subarray(at))
      await sleep(110)
    }
    if (body.includes('interrupt-fixture')) return res.end()
    if (body.includes('wait-for-cancel')) return
    return res.end('data: [DONE]\n\n')
  }
  res.setHeader('Content-Type', 'application/json')
  res.end(
    JSON.stringify({
      choices: [{ message: { content: '## 调查摘录\n\n观测站记录了海拔与积雪数据。' } }]
    })
  )
})
const api = h.api
const ref = ({ id, webContentsId, url }) => ({ id, webContentsId, url })
const research = (action, tabs, extra = {}) =>
  api('aiResearch', { action, pages: tabs.map(ref), ...extra })
const latest = () => JSON.stringify(posted.at(-1).input)
const noPrivate = () =>
  assert.doesNotMatch(
    latest(),
    /UNSENT-DRAFT|NOT-FOR-AI|HIDDEN-SECRET|HIDDEN-CELL|unselected-project|PRIVATE-PARAM|临时草稿/i
  )
async function main() {
  await h.start()
  await h.launch()
  await h.size(1240, 860)
  const one = await h.open(h.base + '/one?key=PRIVATE-PARAM')
  const two = await h.open(h.base + '/two')
  const spare = await h.open(h.base + '/three')
  await api('switchTab', one.id)
  await until(async () => (await h.state()).activeTabId === one.id)
  const local = await research('markdown', [one], { localOnly: true })
  assert.equal(local.success, true, local.error)
  assert.ok(local.text.includes('# 山脉调查') && local.text.includes('3280 米'), local.text)
  assert.doesNotMatch(local.text, /HIDDEN-|DRAFT|NOT-FOR-AI/)
  const table = await research('tables', [one], { localOnly: true })
  assert.equal(table.text, '| 站点 | 海拔 |\n| --- | --- |\n| 甲 | 3280 米 |')
  assert.equal(posted.length, 0)
  h.mark(
    'Offline table and Markdown extraction has zero requests, hidden and editable content excluded'
  )
  await api('updateSettings', {
    ai: {
      baseUrl: h.base + '/v1',
      enabled: true,
      model: 'fixture-vision',
      apiKey: '',
      maxInputChars: 9000
    }
  })
  const q = await research('compare', [one, two])
  assert.ok(q.success, q.error)
  assert.equal(q.sources.length, 2)
  assert.ok(latest().includes('冰川年鉴') && latest().includes('山脉调查'))
  assert.ok(!posted.at(-1).headers.cookie && !posted.at(-1).headers.authorization)
  noPrivate()
  assert.equal((await research('compare', [one, one])).success, false)
  assert.equal((await research('compare', [one, { ...two, url: spare.url }])).success, false)
  assert.equal(posted.length, 1)
  h.mark(
    'Only selected tabs go to local compatible service, stale and duplicate references fail closed'
  )
  const meta = { id: 'note-a', title: '项目 A', content: 'ALLOWED-NOTE' }
  await api('quickNoteSave', meta)
  await api('quickNoteSave', { ...meta, id: 'note-b', content: 'unselected-project' })
  const list = await api('aiNoteList')
  assert.ok(!JSON.stringify(list).includes('ALLOWED-NOTE'))
  const note = list.find((n) => n.id === 'note-a')
  assert.ok((await research('context', [one], { note, question: '仅引用所选笔记' })).success)
  assert.ok(latest().includes('ALLOWED-NOTE'))
  noPrivate()
  await api('quickNoteSave', { ...meta, content: 'revised' })
  assert.equal((await research('context', [one], { note, question: 'old version' })).success, false)
  const firstPage = await h.find((p) => p.url() === one.url)
  await firstPage.evaluate(() =>
    getSelection().selectAllChildren(document.querySelector('article p'))
  )
  const selection = await api('extractSelection')
  assert.ok((await research('selection', [one], { selection, question: 'Meaning?' })).success)
  assert.ok(latest().includes('Visible record') && !latest().includes('研究者'))
  await firstPage.evaluate(() => getSelection().removeAllRanges())
  assert.ok(!(await research('selection', [one], { selection, question: 'Stale?' })).success)
  h.mark('Selected note version and exact selected text rechecked before send')
  const before = posted.length
  const draft = await api('aiPreviewImage', ref(one))
  assert.ok(draft.preview.startsWith('data:image/jpeg;base64,'))
  assert.equal(posted.length, before)
  assert.ok(
    (await research('screenshot', [one], { imageId: draft.id, question: '截图里是什么？' })).success
  )
  assert.equal(posted.at(-1).input.messages.at(-1).content[1].image_url.url, draft.preview)
  assert.ok(
    !(await research('screenshot', [one], { imageId: draft.id, question: 'again' })).success
  )
  h.mark('Preview sends nothing, confirmed image is the exact bounded draft, reuse rejected')
  await api('updateSettings', { personal: { layout: { aiDock: true } } })
  await h.ui.locator('.toolbar-ai-btn').click()
  const panel = await h.find((p) => p.url().includes('panel=true'))
  const visible = async () =>
    await until(
      () =>
        h.app.evaluate(({ BaseWindow }) =>
          BaseWindow.getAllWindows().some((win) =>
            win.contentView.children.some(
              (v) => v.webContents?.getURL().includes('panel=true') && v.getBounds().width >= 340
            )
          )
        ),
      'assistant visible'
    )
  await visible()
  await panel.locator('.research-quick').getByText('提取要点').click()
  await panel.locator('.ai-message-note').last().waitFor()
  noPrivate()
  await panel.locator('.ai-message-note').last().click()
  await until(
    async () =>
      (await api('quickNoteGetAll')).some(
        (n) => n.content.includes('调查摘录') && n.content.includes('资料来源')
      ),
    'saved response with sources'
  )
  await panel.screenshot({ path: path.join(h.artifactDir, 'research.png') })
  await api('aiPrepareCompare', [one.id, two.id])
  await panel.locator('.research-picker').waitFor()
  assert.equal(await panel.locator('.research-pages input:checked').count(), 2)
  await panel.getByText('发送并对比').click()
  await until(
    async () => (await panel.locator('.ai-message-note').count()) === 2,
    'comparison result'
  )
  noPrivate()
  h.mark('UI extraction, answer sources, save note and two-tab preview and comparison')
  await api('updateSettings', { personal: { aiStream: true } })
  await h.ui.evaluate(() => {
    window.chunks = []
    window.api.onAIPartial((text) => window.chunks.push(text))
  })
  const streamed = await api('chatWithAI', 'stream')
  assert.equal(streamed.text, '冬季观测。海拔 3280 米。', streamed.error)
  const chunks = await h.ui.evaluate(() => window.chunks)
  assert.ok(chunks.includes('冬季观测。'))
  const partial = await api('chatWithAI', 'interrupt-fixture')
  assert.ok(!partial.success && partial.error.includes('中断'))
  const waiting = api('chatWithAI', 'wait-for-cancel')
  await until(() => latest().includes('wait-for-cancel'))
  await api('cancelAIRequest')
  assert.equal((await waiting).success, false)
  h.mark('Split UTF-8 SSE delivery, partial updates, cancelled and incomplete streams')
  await api('updateSettings', { ai: { apiKey: token } })
  await h.ui.evaluate(() => {
    window.chunks = []
  })
  const redacted = await api('chatWithAI', 'redaction-fixture')
  assert.ok(redacted.success, redacted.error)
  assert.equal(redacted.text, '公开文字。' + '***'.repeat(5) + '，完毕')
  const fragments = await h.ui.evaluate(() => window.chunks)
  assert.ok(fragments.length > 0)
  for (const fragment of fragments) assert.doesNotMatch(fragment, /qa-private|chunk-value/)
  await api('updateSettings', { ai: { apiKey: '' } })
  h.mark(
    'Stream redaction holds back a secret split across chunks even after repeated complete copies'
  )
  await api('addBookmark', 'file:///C:/LOCAL-PRIVATE-PATH.doc', 'v4-check local', '')
  const web = 'https://public.example.org/v4-check?private-test-term=qa#hash-sensitive'
  await api('addBookmark', web, web, '')
  const found = await api('aiSearchLibrary', 'v4-check')
  assert.ok(found.success, found.error)
  assert.match(latest(), /public\.example\.org\/v4-check/)
  assert.doesNotMatch(
    latest(),
    /LOCAL-PRIVATE-PATH|v4-check local|private-test-term|hash-sensitive/
  )
  h.mark(
    'Library context excludes local files and strips query strings and fragments from fallback titles'
  )
  await panel.locator('.ai-input').fill('regular-draft')
  const normalMessages = await panel.locator('.ai-message-list').innerText()
  await api('incognitoNewTab', h.base + '/private')
  const secret = await until(
    async () => (await h.state()).tabs.find((t) => t.isIncognito && !t.isLoading),
    'private'
  )
  const prior = posted.length
  assert.equal(await api('aiPreviewImage', ref(secret)), null)
  assert.equal((await research('compare', [secret, two])).success, false)
  assert.ok(!(await api('summarizeCurrentPage')).success)
  assert.ok(!(await api('aiSearchLibrary', 'history')).success)
  assert.equal(posted.length, prior)
  h.mark('No image, page, comparison or library requests from a private tab')
  await visible()
  await panel.locator('.research-private').waitFor()
  assert.equal(await panel.locator('.ai-message').count(), 0)
  assert.equal(await panel.locator('.ai-input').inputValue(), '')
  await panel.locator('.ai-input').fill('private-note-314159')
  await panel.locator('.ai-send-button').click()
  await panel.locator('.ai-message-copy').waitFor()
  assert.match(latest(), /private-note-314159/)
  assert.doesNotMatch(latest(), /山脉调查|regular-draft|调查摘录/)
  assert.equal(await panel.locator('.ai-message-note').count(), 0)
  await api('switchTab', one.id)
  await visible()
  await until(
    async () => (await panel.locator('.ai-input').inputValue()) === 'regular-draft',
    'regular draft restored'
  )
  assert.equal(await panel.locator('.ai-message-list').innerText(), normalMessages)
  await panel.locator('.ai-send-button').click()
  await until(() => latest().includes('regular-draft'), 'normal chat')
  assert.doesNotMatch(latest(), /private-note-314159/)
  await api('switchTab', secret.id)
  await visible()
  await panel.locator('.research-private').waitFor()
  assert.equal(await panel.locator('.ai-message').count(), 0)
  await api('updateSettings', { ai: { baseUrl: h.base + '/different-provider' } })
  await sleep(200)
  await api('switchTab', one.id)
  await visible()
  await panel.locator('.research-quick').waitFor()
  assert.equal(await panel.locator('.ai-message').count(), 0)
  h.mark('Draft, streaming, note saving, conversation and provider switching stay isolated')
}
main()
  .catch((error) => {
    console.error(error)
    process.exitCode = 1
  })
  .finally(() => h.finish())
