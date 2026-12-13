const fs = require('node:fs')
const path = require('node:path')

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
function range(values) {
  const sorted = [...values].sort((a, b) => a - b)
  const at = (p) => +sorted[Math.ceil(p * sorted.length) - 1]?.toFixed(2)
  return sorted.length ? { n: sorted.length, median: at(0.5), p95: at(0.95), max: at(1) } : null
}
function memory(h) {
  return h.app.evaluate(({ app, webContents }) => {
    const metrics = app.getAppMetrics()
    return {
      processes: metrics.length,
      views: webContents.getAllWebContents().filter((w) => !w.isDestroyed()).length,
      privateMiB: Math.round(metrics.reduce((a, m) => a + (m.memory.privateBytes || 0), 0) / 1024),
      workingSetMiB: Math.round(metrics.reduce((a, m) => a + m.memory.workingSetSize, 0) / 1024),
      cpuPct: +metrics.reduce((a, m) => a + m.cpu.percentCPUUsage, 0).toFixed(2),
      mainHeapMiB: Math.round(process.memoryUsage().heapUsed / 1048576),
      seconds: Math.round(process.uptime())
    }
  })
}
function seed(h, n, active = n - 1) {
  const rows = Array.from({ length: n }, (_, i) => ({
    id: 'fixture' + i,
    url: h.base + '/item/' + i,
    title: '页面 ' + i,
    isPinned: false
  }))
  fs.writeFileSync(
    path.join(h.data, 'session.json'),
    JSON.stringify({ version: 4, tabs: rows, activeIndex: active })
  )
  fs.writeFileSync(
    path.join(h.data, 'preferences.json'),
    JSON.stringify({
      _schemaVersion: 2,
      startup: { behavior: 'restoreSession' },
      personal: { keepPinned: true, protectPinned: true },
      hibernation: { enabled: false }
    })
  )
  return rows
}
function switchTime(h, id, waitForLoad) {
  return h.ui.evaluate(
    ([id, waitForLoad]) =>
      new Promise((resolve, reject) => {
        const root = document.querySelector('.browser-shell')
        const step = performance.now()
        const timer = setTimeout(() => {
          observer.disconnect()
          reject(
            Error(
              'no active tab ' +
                id +
                ' / ' +
                document.querySelector('.tab.active')?.dataset.lifecycle
            )
          )
        }, 12000)
        const check = () => {
          const tab = root.querySelector('.tab.active')
          if (tab?.dataset.tabId !== id) return
          if (waitForLoad && tab.dataset.lifecycle !== 'active') return
          clearTimeout(timer)
          observer.disconnect()
          resolve(performance.now() - step)
        }
        const observer = new MutationObserver(check)
        observer.observe(root, {
          subtree: true,
          attributes: true,
          attributeFilter: ['class', 'data-lifecycle', 'data-tab-id']
        })
        window.api.switchTab(id)
        check()
      }),
    [id, waitForLoad]
  )
}
module.exports = { memory, range, seed, switchTime, sleep }
