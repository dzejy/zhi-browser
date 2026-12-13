// This entry must stay independent of Electron. All SQL, JSON conversion and fsyncs run here.
import { parentPort, workerData } from 'node:worker_threads'
import { DatabaseSync } from 'node:sqlite'
import {
  copyFileSync,
  constants,
  mkdirSync,
  readFileSync,
  readdirSync,
  unlinkSync,
  existsSync,
  renameSync,
  rmSync
} from 'node:fs'
import { createHash, randomUUID } from 'node:crypto'
import { join } from 'node:path'
import type { HistoryItem } from '../../shared/types'
import { writeJsonFileAtomic } from '../atomic'
import { normalizeHistory } from './legacy'
import type { HistoryMessage, HistoryQuery, HistoryPage } from './protocol'

const dir: string = workerData.directory
const legacy = join(dir, 'history.json')
const file = join(dir, 'history.sqlite')
let database: DatabaseSync | undefined
let recovery: HistoryPage['recovery']
class DamagedDatabase extends Error {}
const fingerprint = (raw: string): string => createHash('sha256').update(raw).digest('hex')
function transaction<T>(db: DatabaseSync, work: () => T): T {
  db.exec('BEGIN IMMEDIATE')
  try {
    const result = work()
    db.exec('COMMIT')
    return result
  } catch (error) {
    db.exec('ROLLBACK')
    throw error
  }
}

const allRows = 'SELECT id,url,title,visitedAt,favicon FROM visits ORDER BY seq DESC'
function snapshot(db: DatabaseSync): void {
  const rows = db.prepare(allRows).all()
  writeJsonFileAtomic(legacy, rows)
  db.prepare("INSERT OR REPLACE INTO meta VALUES('export',?)").run(
    fingerprint(JSON.stringify(rows, null, 2))
  )
}

function readLegacy(): string | undefined {
  try {
    return readFileSync(legacy, 'utf8')
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
    throw error
  }
}

function openDatabase(target: string): DatabaseSync {
  const db = new DatabaseSync(target)
  try {
    db.exec('PRAGMA busy_timeout=3000; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON')
    if (db.prepare('PRAGMA quick_check').get()?.quick_check !== 'ok')
      throw new DamagedDatabase('历史库完整性检查失败')
    const version = Number(db.prepare('PRAGMA user_version').get()?.user_version)
    if (version > 1) throw new Error('历史库需要更新的浏览器版本')
    db.exec('PRAGMA journal_mode=WAL')
    transaction(db, () => {
      db.exec(`CREATE TABLE IF NOT EXISTS visits(
        seq INTEGER PRIMARY KEY, id TEXT UNIQUE NOT NULL, url TEXT NOT NULL,
        title TEXT NOT NULL, visitedAt INTEGER NOT NULL, favicon TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS by_url ON visits(url);
        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);`)
      const raw = readLegacy()
      const hash = raw === undefined ? '' : fingerprint(raw)
      const previous = db.prepare("SELECT value FROM meta WHERE key='export'").get()?.value
      // A changed compatibility file after a clean downgrade can contain visits made in 3.x.
      // When 4.0 crashed, SQLite is always authoritative.
      const clean = db.prepare("SELECT value FROM meta WHERE key='clean'").get()?.value === 'yes'
      if (!version || (clean && raw !== undefined && hash !== previous)) {
        let input: unknown = []
        if (raw !== undefined) {
          try {
            input = JSON.parse(raw)
          } catch {
            input = null
          }
        }
        const rows = normalizeHistory(input)
        const damaged = !Array.isArray(input) || input.length !== rows.length
        if (damaged) {
          copyFileSync(legacy, legacy + '.recovery-' + randomUUID(), constants.COPYFILE_EXCL)
          recovery = 'legacy'
        }
        if (!version || !damaged) {
          db.exec('DELETE FROM visits')
          const insert = db.prepare(
            'INSERT INTO visits(id,url,title,visitedAt,favicon) VALUES (?,?,?,?,?)'
          )
          for (let i = rows.length - 1; i >= 0; i--) {
            const row = rows[i]
            insert.run(row.id!, row.url, row.title, row.visitedAt, row.favicon || '')
          }
          if (JSON.stringify(db.prepare(allRows).all()) !== JSON.stringify(rows))
            throw new Error('历史导入校验失败')
        }
        if (raw === undefined) writeJsonFileAtomic(legacy, [])
        db.exec('PRAGMA user_version=1')
        db.prepare("INSERT OR REPLACE INTO meta VALUES('export',?)").run(hash)
      }
      db.exec("INSERT OR REPLACE INTO meta VALUES('clean','no')")
    })
    return db
  } catch (error) {
    db.close()
    throw error
  }
}

// Only repair positively identified corruption. Never treat a lock, disk-full
// error, future schema or inaccessible directory as an empty database.
function recoverDatabase(): DatabaseSync {
  const raw = readLegacy()
  if (raw === undefined) throw new Error('缺少历史快照')
  const parsed: unknown = JSON.parse(raw)
  if (!Array.isArray(parsed) || parsed.length !== normalizeHistory(parsed).length)
    throw new Error('无法完整校验历史快照')

  const candidate = file + '.repair-' + randomUUID()
  const backup = file + '.recovery-' + randomUUID()
  const moved: string[] = []
  try {
    const restored = openDatabase(candidate)
    try {
      const n = Number(restored.prepare('SELECT COUNT(*) AS n FROM visits').get()?.n)
      if (
        n !== parsed.length ||
        restored.prepare('PRAGMA integrity_check').get()?.integrity_check !== 'ok'
      )
        throw new Error('无法校验恢复后的历史库')
      restored.exec('PRAGMA wal_checkpoint(TRUNCATE)')
    } finally {
      restored.close()
    }
    // Keep the damaged originals byte-for-byte; only switch after full validation.
    for (const suffix of ['-wal', '-shm', '-journal', '']) {
      if (existsSync(file + suffix)) {
        renameSync(file + suffix, backup + suffix)
        moved.push(suffix)
      }
    }
    renameSync(candidate, file)
  } catch (err) {
    for (const suffix of moved.reverse()) {
      if (!existsSync(file + suffix)) renameSync(backup + suffix, file + suffix)
    }
    throw err
  } finally {
    for (const suffix of ['', '-wal', '-shm', '-journal']) {
      try {
        rmSync(candidate + suffix, { force: true })
      } catch {
        /* keep original failure */
      }
    }
  }
  recovery = 'sqlite'
  return openDatabase(file)
}

function initialize(): DatabaseSync {
  if (database) return database
  mkdirSync(dir, { recursive: true })
  try {
    database = openDatabase(file)
  } catch (error) {
    const code = Number((error as { errcode?: number })?.errcode) & 255
    if (!(error instanceof DamagedDatabase) && code !== 11 && code !== 26) throw error
    database = recoverDatabase()
  }
  return database
}

function page(db: DatabaseSync, query: Extract<HistoryQuery, { action: 'page' }>): HistoryPage {
  const search = typeof query.search === 'string' ? query.search.slice(0, 4096) : ''
  const clauses: string[] = []
  const params: (string | number)[] = []
  if (search) {
    clauses.push('(instr(lower(url),lower(?)) OR instr(lower(title),lower(?)))')
    params.push(search, search)
  }
  if (typeof query.since === 'number' && Number.isSafeInteger(query.since)) {
    clauses.push('visitedAt >= ?')
    params.push(query.since)
  }
  if (typeof query.before === 'number' && Number.isSafeInteger(query.before)) {
    clauses.push('visitedAt < ?')
    params.push(query.before)
  }
  const where = clauses.length ? ' WHERE ' + clauses.join(' AND ') : ''
  const limit =
    Number.isSafeInteger(query.limit) && query.limit! > 0 ? Math.min(100000, query.limit!) : -1
  const offset = Number.isSafeInteger(query.offset) ? Math.max(0, query.offset!) : 0
  const items = db
    .prepare(
      'SELECT id,url,title,visitedAt,favicon FROM visits' +
        where +
        ' ORDER BY seq DESC LIMIT ? OFFSET ?'
    )
    .all(...params, limit, offset) as unknown as HistoryItem[]
  const total = Number(db.prepare('SELECT COUNT(*) AS n FROM visits' + where).get(...params)?.n)
  return { items, total, ...(recovery ? { recovery } : {}) }
}

function run(query: HistoryQuery): number | HistoryPage {
  const db = initialize()
  switch (query.action) {
    case 'page':
      return page(db, query)
    case 'visit':
      return transaction(db, () => {
        const row = query.item
        const previous = db
          .prepare('SELECT title,favicon FROM visits WHERE url=? ORDER BY seq DESC LIMIT 1')
          .get(row.url)
        db.prepare('DELETE FROM visits WHERE url=?').run(row.url)
        db.prepare('INSERT INTO visits(id,url,title,visitedAt,favicon) VALUES (?,?,?,?,?)').run(
          row.id!,
          row.url,
          row.title || previous?.title || row.url,
          row.visitedAt,
          row.favicon || previous?.favicon || ''
        )
        // Trim only when the table reaches the cap, without walking 10k rows on every visit.
        if (Number(db.prepare('SELECT COUNT(*) AS n FROM visits').get()?.n) > 10000) {
          db.exec('DELETE FROM visits WHERE seq=(SELECT min(seq) FROM visits)')
        }
        return 1
      })
    case 'update':
      return Number(
        db
          .prepare(
            "UPDATE visits SET title=coalesce(nullif(?,''),title),favicon=coalesce(nullif(?,''),favicon) WHERE id=?"
          )
          .run(query.title || '', query.favicon || '', query.id).changes
      )
    case 'clear':
    case 'delete': {
      const changed = transaction(db, () => {
        let count = 0
        if (query.action === 'clear') count = Number(db.prepare('DELETE FROM visits').run().changes)
        else {
          const exact = db.prepare('SELECT 1 FROM visits WHERE id=?')
          const byId = db.prepare('DELETE FROM visits WHERE id=?')
          const byUrl = db.prepare('DELETE FROM visits WHERE url=?')
          const targets = [...new Set(query.ids)].map((id) => ({
            id,
            stmt: exact.get(id) ? byId : byUrl
          }))
          for (const { id, stmt } of targets) count += Number(stmt.run(id).changes)
        }
        if (count || query.action === 'clear') {
          // Never leave a stale 3.x copy or a damaged legacy backup after an explicit clear.
          if (query.action === 'clear') {
            for (const name of readdirSync(dir)) {
              if (
                /^history\.(json|sqlite)\.recovery-[0-9a-f-]{36}(?:-wal|-shm|-journal)?$/.test(name)
              )
                unlinkSync(join(dir, name))
            }
          }
          snapshot(db)
        }
        return count
      })
      db.exec('PRAGMA wal_checkpoint(TRUNCATE)')
      if (query.action === 'clear') recovery = undefined
      return changed
    }
    case 'check':
      return db.prepare('PRAGMA integrity_check').get()?.integrity_check === 'ok' ? 1 : 0
    case 'close':
      try {
        transaction(db, () => {
          snapshot(db)
          db.exec("INSERT OR REPLACE INTO meta VALUES('clean','yes')")
        })
        db.exec('PRAGMA wal_checkpoint(TRUNCATE)')
        return 1
      } finally {
        db.close()
        database = undefined
      }
  }
}

parentPort!.on('message', ({ seq, query }: HistoryMessage) => {
  try {
    parentPort!.postMessage({ seq, result: run(query) })
  } catch {
    parentPort!.postMessage({ seq, failed: true })
  }
})
