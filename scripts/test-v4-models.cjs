const { fixture, until } = require('./qa/harness.cjs')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const posted = []
const key = 'QA-key-testing-local-ONLY'
const h = fixture('models', async (req, res) => {
  if (req.method !== 'POST') {
    res.setHeader('Content-Type', 'text/html;charset=utf-8')
    return res.end(
      '<title>Model tests</title><link rel=icon href="data:,"><main>Never submit without permission</main>'
    )
  }
  let input = ''
  for await (const data of req) input += data
  const body = JSON.parse(input)
  posted.push({ body, auth: req.headers.authorization, url: req.url })
  res.setHeader('Content-Type', 'application/json')
  if (input.includes('switch-while-running')) return
  res.end(JSON.stringify({ choices: [{ message: { content: 'fixture response' } }] }))
})
const api = h.api
const prefs = () => api('getSettings')
const file = path.join(h.data, 'ai-profiles.json')
const profile = async (name) => api('aiSaveProfile', name)
async function main() {
  await h.start()
  await h.launch()
  await h.size(1060, 800)
  await api('updateSettings', {
    ai: {
      baseUrl: h.base + '/text',
      apiKey: key,
      providerName: 'provider-a',
      model: 'text-only-model',
      enabled: false,
      temperature: 0.7,
      searchMode: 'none'
    },
    personal: { aiStream: false, aiImages: false }
  })
  assert.deepEqual(await api('aiProfiles'), [])
  const ui = h.ui
  await h.open('zhi://settings')
  await ui.locator('.sl-categories').getByText('AI', { exact: true }).click()
  await ui.locator('.ai-profiles summary').click()
  await ui.getByLabel('模型配置名称').fill('个人文本模型')
  await ui.getByText('保存当前配置', { exact: true }).click()
  await ui.getByRole('button', { name: '使用个人文本模型' }).waitFor()
  const [first] = await api('aiProfiles')
  assert.deepEqual(Object.keys(first).sort(), ['id', 'name'])
  assert.equal(first.name, '个人文本模型')
  await assert.rejects(() => profile(' 个人文本模型 '))
  await assert.rejects(() => profile(key))
  await assert.rejects(() => profile(' '))
  const disk = fs.readFileSync(file, 'utf8')
  for (const token of [key, 'text-only-model', 'provider-a', '个人文本模型', h.base])
    assert(!disk.includes(token))
  assert(!JSON.stringify(await prefs()).includes(key))
  h.mark('Named profiles are opt-in, encrypted in full and return just names and IDs')
  const preset = ui.getByLabel('服务地址模板')
  for (const name of ['Gemini', 'DeepSeek', 'Ollama · 本地', 'OpenAI']) {
    await preset.selectOption({ label: name })
    const url = (await prefs()).ai.baseUrl
    assert.equal(url, h.base + '/text')
  }
  await preset.selectOption({ label: 'Ollama · 本地' })
  await ui.getByText('应用模板', { exact: true }).click()
  await until(async () => (await prefs()).ai.baseUrl === 'http://localhost:11434/v1')
  let saved = await prefs()
  assert.equal(saved.ai.model, '')
  assert.equal(saved.credentials.ai, false)
  assert.equal(saved.ai.enabled, false)
  assert.equal(posted.length, 0)
  h.mark(
    'Previewing a service template does not change settings, applying resets credentials without connecting'
  )
  await api('updateSettings', {
    ai: {
      providerName: 'local',
      baseUrl: h.base + '/vision/v1',
      model: 'visual-model',
      enabled: false
    },
    personal: { aiStream: true, aiImages: true, projectNote: 'project-not-duplicated' }
  })
  const [a, b] = await Promise.all([profile('本地模型'), profile('另一份设置')])
  assert.deepEqual([a.length, b.length].sort(), [2, 3])
  const rows = await api('aiProfiles')
  const second = rows.find((row) => row.name === '本地模型')
  assert(second)
  await h.stop()
  await h.launch()
  assert.deepEqual(await api('aiProfiles'), rows)
  assert(await api('aiUseProfile', first.id))
  saved = await prefs()
  assert.equal(saved.ai.enabled, false)
  assert.equal(saved.credentials.ai, true)
  assert.equal(saved.ai.model, 'text-only-model')
  assert.equal(saved.personal.projectNote, 'project-not-duplicated')
  assert(!saved.personal.aiImages && !saved.personal.aiStream)
  h.mark(
    'Parallel saves and restart preserve all profiles, switching keeps disabled state and current note permission'
  )
  await api('updateSettings', { ai: { enabled: true } })
  const tab = await h.open(h.base + '/source')
  const ref = { id: tab.id, webContentsId: tab.webContentsId, url: tab.url }
  assert.equal(await api('aiPreviewImage', ref), null)
  const chat = await api('chatWithAI', 'first profile')
  assert.ok(chat.success, chat.error)
  assert.equal(posted[0].auth, 'Bearer ' + key)
  assert.equal(posted[0].url, '/text/chat/completions')
  assert(!posted[0].body.stream)
  const waiting = api('chatWithAI', 'switch-while-running')
  await until(() => posted.length === 2, 'in flight')
  await api('aiUseProfile', second.id)
  assert(!(await waiting).success)
  assert(!(await prefs()).credentials.ai)
  const answer = await api('chatWithAI', 'second profile')
  assert.ok(answer.success, answer.error)
  assert.equal(posted.at(-1).url, '/vision/v1/chat/completions')
  assert.equal(posted.at(-1).auth, undefined)
  assert.equal(posted.at(-1).body.stream, true)
  const draft = await api('aiPreviewImage', ref)
  assert(draft?.id)
  await api('aiDiscardImage', draft.id)
  h.mark(
    'Provider switch stops pending requests, applies image and stream settings and never passes the first key to the second provider'
  )
  const valid = fs.readFileSync(file, 'utf8')
  const broken = JSON.parse(valid)
  broken.items[0].sealed = Buffer.from('bad test credential').toString('base64')
  fs.writeFileSync(file, JSON.stringify(broken))
  try {
    await assert.rejects(() => api('aiProfiles'))
    await assert.rejects(() => api('aiUseProfile', first.id))
    await assert.rejects(() => profile('no overwrite'))
    assert.equal((await prefs()).ai.model, 'visual-model')
    assert.deepEqual(JSON.parse(fs.readFileSync(file, 'utf8')), broken)
  } finally {
    fs.writeFileSync(file, valid)
  }
  await api('aiDeleteProfile', first.id)
  await assert.rejects(() => api('aiUseProfile', first.id))
  assert.equal((await api('aiProfiles')).length, 2)
  h.mark('Corrupt credential data is preserved, deleted entries cannot be reapplied')
}
main()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(() => h.finish())
