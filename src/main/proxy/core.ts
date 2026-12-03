import { ChildProcess, execFile, spawn } from 'child_process'
import { app } from 'electron'
import path from 'path'
import fs from 'fs'

let coreProcess: ChildProcess | null = null
let logs: string[] = []
let stopping: Promise<void> | null = null
let unexpectedExit: (() => void) | null = null

export function setUnexpectedExitHandler(handler: () => void): void {
  unexpectedExit = handler
}

function pushLog(line: string): void {
  logs.push(line)
  if (logs.length > 100) {
    logs = logs.slice(-100)
  }
}

function getCorePath(): string {
  if (app.isPackaged) {
    return path.join(process.resourcesPath, 'mihomo.exe')
  }
  return path.join(app.getAppPath(), 'resources', 'mihomo.exe')
}

export function validateCoreConfig(configPath: string): Promise<void> {
  return new Promise((resolve, reject) => {
    execFile(getCorePath(), ['-t', '-d', path.dirname(configPath), '-f', configPath],
      { windowsHide: true, timeout: 15_000, maxBuffer: 128 * 1024 }, error => {
        if (error) reject(new Error('代理内核无法验证新订阅，旧配置已保留'))
        else resolve()
      })
  })
}

export function startCore(configPath: string): boolean {
  const corePath = getCorePath()

  if (!fs.existsSync(corePath)) {
    pushLog(`[ERROR] 内核文件不存在: ${corePath}`)
    return false
  }

  if (!fs.existsSync(configPath)) {
    pushLog(`[ERROR] 配置文件不存在: ${configPath}`)
    return false
  }

  if (stopping) return false
  if (coreProcess) return true

  try {
    const child = spawn(corePath, ['-d', path.dirname(configPath), '-f', configPath], {
      windowsHide: true,
      stdio: ['ignore', 'pipe', 'pipe']
    })
    coreProcess = child

    child.stdout?.on('data', (data: Buffer) => {
      const lines = data
        .toString()
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
      lines.forEach(pushLog)
    })

    child.stderr?.on('data', (data: Buffer) => {
      const lines = data
        .toString()
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
      lines.forEach((line) => pushLog(`[STDERR] ${line}`))
    })

    const onEnd = (): void => {
      if (coreProcess !== child) return
      coreProcess = null
      if (!stopping && !child.killed) unexpectedExit?.()
    }
    child.once('exit', (code) => {
      pushLog(`[INFO] 内核退出，code: ${code}`)
      onEnd()
    })

    child.once('error', (error) => {
      pushLog(`[ERROR] 内核错误: ${error.message}`)
      if (!child.pid) onEnd()
    })

    pushLog('[INFO] 内核已启动')
    return true
  } catch (error) {
    pushLog(`[ERROR] 启动内核失败: ${String(error)}`)
    coreProcess = null
    return false
  }
}

export function stopCore(): Promise<void> {
  if (stopping) return stopping
  const child = coreProcess
  if (!child) return Promise.resolve()
  stopping = new Promise<void>((resolve, reject) => {
    const killTimer = setTimeout(() => { try { child.kill('SIGKILL') } catch { /* deadline below */ } }, 1000)
    const deadline = setTimeout(() => finish(new Error('代理内核未能及时退出')), 4000)
    killTimer.unref()
    deadline.unref()
    const finish = (error?: Error): void => {
      clearTimeout(killTimer)
      clearTimeout(deadline)
      child.off('close', onClose)
      if (error) reject(error)
      else resolve()
    }
    const onClose = (): void => finish()
    child.once('close', onClose)
    try { child.kill() } catch (error) { finish(error as Error) }
  }).finally(() => { stopping = null })
  return stopping
}

export function isCoreRunning(): boolean {
  return coreProcess !== null && !stopping
}

export function getCoreOutput(): string[] {
  return [...logs]
}
