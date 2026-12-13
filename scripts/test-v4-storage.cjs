const assert = require('node:assert/strict')
const { Worker } = require('node:worker_threads')
const { DatabaseSync } = require('node:sqlite')
const path = require('node:path')
const os = require('node:os')
const fs = require('node:fs')
const { artifactDir } = require('./qa/harness.cjs')
const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'zhi-storage4-'))
const file = (name) => path.join(directory, name)
const output = path.resolve(__dirname, '../out/main')
const atomic = require(
  path.join(
    output,
    fs.readdirSync(output).find((f) => /^atomic-.*\.js$/.test(f))
  )
)
const { writeJsonFileAtomic } = atomic
const legacy = file('history.json')
const dbFile = file('history.sqlite')
const checks = []
const metrics = {}
const pass = (s) => {
  checks.push(s)
  console.log('PASS', s)
}
let worker,
  seq = 0
function start() {
  worker = new Worker(path.join(output, 'history-worker.js'), {
    workerData: { directory },
    execArgv: ['--no-warnings']
  })
  const pending = new Map()
  worker.on('message', (reply) => pending.get(reply.seq)?.(reply))
  worker.on('error', (e) => {
    console.error('worker', e)
    for (const [key, cb] of pending) cb({ seq: key, failed: true })
  })
  return (query) =>
    new Promise((resolve, reject) => {
      const n = ++seq
      const timeout = setTimeout(() => {
        pending.delete(n)
        reject(Error('worker timeout'))
      }, 15000)
      pending.set(n, (reply) => {
        clearTimeout(timeout)
        pending.delete(n)
        if (reply.failed) reject(Error('storage refused'))
        else resolve(reply.result)
      })
      worker.postMessage({ seq: n, query })
    })
}
const close = async (q) => {
  assert.equal(await q({ action: 'close' }), 1)
  await worker.terminate()
}
const sample = (id, n) => ({
  id,
  url: 'https://example.test/item/' + encodeURIComponent(id),
  title: '第 ' + id + ' 个历史记录',
  visitedAt: 1700000000000 - n,
  favicon: ''
})
const p = (data, n) =>
  Number([...data].sort((a, b) => a - b)[Math.ceil(data.length * n) - 1].toFixed(3))
const backups = () => fs.readdirSync(directory).filter((n) => n.includes('.recovery-'))
async function run() {
  const seed = Array.from({ length: 10000 }, (_, i) => sample('qa' + i, i))
  writeJsonFileAtomic(legacy, seed)
  let q = start()
  let begin = performance.now()
  const first = await q({ action: 'page', limit: 50 })
  metrics.migrationMs = Math.round(performance.now() - begin)
  assert.equal(first.total, 10000)
  assert.deepEqual(first.items, seed.slice(0, 50))
  assert.equal((await q({ action: 'page', offset: 9999, limit: 20 })).items[0].id, 'qa9999')
  assert.equal((await q({ action: 'page', search: 'QA99' })).total, 111)
  assert.equal(await q({ action: 'check' }), 1)
  pass('10,000-row migration, recency order, pagination, case-insensitive search, integrity')
  const json = [],
    sqlite = []
  for (let i = 0; i < 130; i++) {
    const index = (17 * i) % seed.length
    const row = seed[index]
    row.title = '更新 ' + i
    const dbWrite = async () => {
      begin = performance.now()
      assert.equal(await q({ action: 'update', id: row.id, title: row.title }), 1)
      if (i >= 10) sqlite.push(performance.now() - begin)
    }
    const legacyWrite = () => {
      begin = performance.now()
      writeJsonFileAtomic(file('json-control.json'), seed)
      if (i >= 10) json.push(performance.now() - begin)
    }
    if (i % 2 === 0) {
      await dbWrite()
      legacyWrite()
    } else {
      legacyWrite()
      await dbWrite()
    }
  }
  for (const [name, values] of Object.entries({ jsonControl: json, sqliteWorker: sqlite }))
    metrics[name] = {
      n: values.length,
      medianMs: p(values, 0.5),
      p95Ms: p(values, 0.95),
      maxMs: p(values, 1)
    }
  console.log(JSON.stringify(metrics))
  assert.deepEqual((await q({ action: 'page', limit: 10000 })).items, seed)
  await close(q)
  assert.deepEqual(JSON.parse(fs.readFileSync(legacy, 'utf8')), seed)
  pass(
    'Alternating single-title writes with durable JSON control and real production SQLite worker'
  )
  q = start()
  const found = await q({ action: 'page', limit: 5000 })
  assert.equal(found.total, 10000)
  assert.deepEqual(found.items, seed.slice(0, 5000))
  const id = seed[30].id
  const operations = [
    q({ action: 'delete', ids: [id, id] }),
    ...Array.from({ length: 256 }, (_, n) => q({ action: 'update', id, title: 'stale-' + n }))
  ]
  const changes = await Promise.all(operations)
  assert.equal(changes[0], 1)
  assert(changes.slice(1).every((n) => n === 0))
  assert.equal((await q({ action: 'page', limit: 1 })).total, 9999)
  const row = sample('wal-restart', 0)
  await q({ action: 'visit', item: row })
  await worker.terminate()
  q = start()
  assert.deepEqual((await q({ action: 'page', limit: 1 })).items[0], row)
  assert.equal(await q({ action: 'check' }), 1)
  pass(
    '256 stale metadata messages do not recreate deleted visits; abrupt termination retains WAL writes'
  )
  fs.renameSync(legacy, legacy + '.valid')
  fs.mkdirSync(legacy)
  await assert.rejects(q({ action: 'delete', ids: [row.id] }), /storage refused/)
  assert.deepEqual((await q({ action: 'page', limit: 1 })).items[0], row)
  fs.rmdirSync(legacy)
  fs.renameSync(legacy + '.valid', legacy)
  await close(q)
  pass('Unwritable compatibility path rolls back deletion and keeps the prior row')
  let db = new DatabaseSync(dbFile)
  db.exec('BEGIN IMMEDIATE')
  q = start()
  await assert.rejects(q({ action: 'page' }), /storage refused/)
  assert.equal(backups().length, 0)
  db.exec('ROLLBACK')
  db.close()
  assert.equal((await q({ action: 'page', limit: 1 })).total, 10000)
  await close(q)
  pass('Busy SQLite writer cannot trigger a destructive repair and retry succeeds')
  db = new DatabaseSync(dbFile)
  db.exec('PRAGMA user_version=7')
  db.close()
  q = start()
  await assert.rejects(q({ action: 'page' }), /storage refused/)
  await worker.terminate()
  assert.equal(backups().length, 0)
  db = new DatabaseSync(dbFile)
  assert.equal(db.prepare('PRAGMA user_version').get().user_version, 7)
  db.close()
  pass('A future database schema stays untouched and is never rewritten as an empty library')
  const damaged = Buffer.from('broken header, must be saved byte for byte')
  const snapshot = fs.readFileSync(legacy)
  fs.writeFileSync(dbFile, damaged)
  fs.writeFileSync(legacy, '[{"broken":true}]')
  q = start()
  await assert.rejects(q({ action: 'visit', item: row }), /storage refused/)
  assert.deepEqual(fs.readFileSync(dbFile), damaged)
  assert.equal(fs.readFileSync(legacy, 'utf8'), '[{"broken":true}]')
  fs.writeFileSync(legacy, snapshot)
  const repaired = await q({ action: 'page', limit: 1 })
  assert.equal(repaired.total, 10000)
  assert.equal(repaired.recovery, 'sqlite')
  assert.deepEqual(repaired.items[0], row)
  assert.equal(await q({ action: 'check' }), 1)
  assert.deepEqual(
    fs.readFileSync(file(backups().find((name) => name.startsWith('history.sqlite.recovery-')))),
    damaged
  )
  pass(
    'Invalid database plus invalid snapshot fails closed; a complete verified snapshot repairs the database and preserves the original'
  )
  assert.equal(await q({ action: 'clear' }), 10000)
  assert.equal(backups().length, 0)
  assert.equal((await q({ action: 'page', limit: 1 })).total, 0)
  await close(q)
  const header = fs.readFileSync(dbFile)
  assert(!header.includes(Buffer.from(row.url)))
  assert.deepEqual(JSON.parse(fs.readFileSync(legacy, 'utf8')), [])
  assert(fs.readdirSync(directory).every((n) => !n.includes('.repair-') && !n.includes('.tmp')))
  pass('Explicit clear truncates WAL and removes compatibility, page remnants and recovery records')
}
run()
  .catch((e) => {
    console.error(e)
    process.exitCode = 1
  })
  .finally(async () => {
    if (worker) await worker.terminate()
    fs.writeFileSync(
      path.join(artifactDir, 'storage.json'),
      JSON.stringify(
        { checks, metrics, node: process.versions.node, sqlite: process.versions.sqlite },
        null,
        2
      )
    )
    if (
      path.dirname(directory) === path.resolve(os.tmpdir()) &&
      path.basename(directory).startsWith('zhi-storage4-')
    )
      fs.rmSync(directory, { recursive: true, force: true, maxRetries: 8, retryDelay: 100 })
  })
