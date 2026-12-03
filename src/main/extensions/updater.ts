import { net } from 'electron'
import type { RegistryEntry } from './types'

export interface ExtensionUpdateCandidate {
  id: string
  currentVersion: string
  availableVersion: string
  codebase: string
}

const UPDATE_RESPONSE_MAX_BYTES = 1024 * 1024

export async function checkWebStoreUpdate(
  entry: RegistryEntry,
  currentVersion: string,
  storeId = entry.id
): Promise<ExtensionUpdateCandidate | null> {
  if (entry.source !== 'webstore') return null
  try {
    const prodVersion = process.versions.chrome || '120.0'
    const url =
      'https://clients2.google.com/service/update2/crx?response=updatecheck' +
      `&prodversion=${encodeURIComponent(prodVersion)}` +
      `&x=id%3D${encodeURIComponent(storeId)}%26v%3D${encodeURIComponent(currentVersion)}%26uc`
    const response = await net.fetch(url, { signal: AbortSignal.timeout(15_000) })
    if (!response.ok) return null
    const text = await readLimitedText(response)
    const update = parseUpdateCheck(text)
    if (!update || !isVersionNewer(update.version, currentVersion)) return null
    return {
      id: entry.id,
      currentVersion,
      availableVersion: update.version,
      codebase: update.codebase
    }
  } catch {
    return null
  }
}

export function isVersionNewer(next: string, current: string): boolean {
  const nextParts = next.split('.').map(toVersionNumber)
  const currentParts = current.split('.').map(toVersionNumber)
  const length = Math.max(nextParts.length, currentParts.length)
  for (let index = 0; index < length; index++) {
    const a = nextParts[index] || 0
    const b = currentParts[index] || 0
    if (a > b) return true
    if (a < b) return false
  }
  return false
}

export function diffPermissions(
  oldPermissions: string[],
  oldHostPermissions: string[],
  newPermissions: string[],
  newHostPermissions: string[]
): { permissions: string[]; hostPermissions: string[] } {
  return {
    permissions: newPermissions.filter((permission) => !oldPermissions.includes(permission)),
    hostPermissions: newHostPermissions.filter((permission) => !oldHostPermissions.includes(permission))
  }
}

async function readLimitedText(response: Response): Promise<string> {
  const reader = response.body?.getReader()
  if (!reader) return ''
  const chunks: Uint8Array[] = []
  let received = 0
  while (true) {
    const result = await reader.read()
    if (result.done) break
    received += result.value.length
    if (received > UPDATE_RESPONSE_MAX_BYTES) {
      await reader.cancel()
      throw new Error('更新响应过大')
    }
    chunks.push(result.value)
  }
  return Buffer.concat(chunks).toString('utf-8')
}

function parseUpdateCheck(xml: string): { version: string; codebase: string } | null {
  const match = xml.match(/<updatecheck\b[^>]*\bstatus=["']ok["'][^>]*>/i)
  if (!match) return null
  const tag = match[0]
  const version = readXmlAttr(tag, 'version')
  const codebase = readXmlAttr(tag, 'codebase')
  if (!version || !codebase) return null
  return { version, codebase }
}

function readXmlAttr(tag: string, attr: string): string {
  const match = tag.match(new RegExp(`\\b${attr}=["']([^"']+)["']`, 'i'))
  return match?.[1] || ''
}

function toVersionNumber(value: string): number {
  const parsed = Number.parseInt(value.replace(/\D.*/, ''), 10)
  return Number.isFinite(parsed) ? parsed : 0
}
