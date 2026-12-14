/** Seed a fresh, disposable 4.0 profile via the existing packaged QA driver.
 * No Chromium profile, site, password file or workspace outside this fixture is inspected.
 */
'use strict'
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const { createHash } = require('node:crypto')
const root = path.resolve(__dirname, '../../..')
const exe = path.join(root, 'dist/2026-12-13-classic/win-unpacked/zhi-browser.exe')
const sha256 = (filename) => createHash('sha256').update(fs.readFileSync(filename)).digest('hex')
const files = [exe, path.join(path.dirname(exe), 'resources/app.asar')].map(sha256)
assert.deepEqual(files, [
  'e82630d4fee623d1ef5cc9baaec678d78e9841854fe0e6a417ab3ab9373d7fc3',
  'b832145cdea5cf9b043b0b80c0593c609bb0e9a0b701ff947223cb0ae4b21465'
])
const dir = fs.mkdtempSync(path.resolve(root, 'tmp/v5/data/fixture-'))
Object.assign(process.env, {
  TEMP: dir, TMP: dir, ZHI_QA_OUTPUT: dir, ZHI_QA_BINARY: exe, ZHI_QA_KEEP_PROFILE: '1'
})
const { fixture } = require('../../../scripts/qa/harness.cjs')
const h = fixture('legacy')

async function run() {
  console.log(h.dir)
  assert.equal(path.dirname(h.dir), dir)
  await h.start()
  try {
    await h.launch({ direct: true })
    assert.equal(h.versions.packaged, true)
    assert.equal(h.versions.app, '4.0.0')
    assert.equal(h.currentData, path.join(h.dir, 'browser-data'))
    h.mark('isolated stock 4.0.0 profile')
    const page = h.base + '/research-2026'
    await h.open(page)
    const bookmark = await h.api('addBookmark', page, '本地书签', '')
    assert.equal(bookmark.title, '本地书签')
    const note = await h.api('quickNoteCreate')
    const saved = await h.api('quickNoteSave', {
      id: note.id, title: '调研', content: '需要核对的旧版笔记 🏔️'
    })
    assert.equal(saved.success, true)
    h.mark('local history, bookmark and note saved')
    const settings = await h.api('updateSettings', {
      showBookmarkBar: true, personal: { layout: { name: '资料工作台', panelSide: 'right' } }
    })
    assert.equal(settings.showBookmarkBar, true)
    await h.ui.evaluate(() => {
      const values = {
        'zhi-nav-links': [{name: '研究',links: [{name: '甲站',url: 'https://example.test/topic'}]}],
        'zhi-nav-engines': [{name:'文献',url:'https://example.test/search?q=%s'}],
        'zhi-nav-selected-engine': '文献',
        'zhi.ui.visualMode': 'elegant',
        'zhi.theme.current': 'blue',
        'zhi-snow-mode': 'normal',
        'zhi-snow-paused': 'true',
        'zhi-commands': {builtins: {}, custom: [{name: '查询',type: 'search',target:'https://example.test/?q=%s'}]}
      }
      for (const [key, value] of Object.entries(values)) {
        localStorage.setItem(key, typeof value === 'string' ? value : JSON.stringify(value))
      }
    })
    h.mark('4.0 shell new-tab and command storage written')
    await h.sleep(1000)
  } finally {
    await h.finish({ files, profile: path.basename(h.dir) })
  }
  for (const file of ['history.sqlite','bookmarks.json','preferences.json']) {
    assert.ok(fs.statSync(path.join(h.data, file)).size > 0, file)
  }
}
run().catch(e => {
  console.error(e)
  process.exitCode = 1
})
