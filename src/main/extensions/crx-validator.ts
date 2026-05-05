import fs from 'fs'
import path from 'path'

export interface InstallManifest {
  manifestVersion: number
  name: string
  version: string
  description: string
  permissions: string[]
  hostPermissions: string[]
  optionalPermissions: string[]
  optionalHostPermissions: string[]
  hasTheme: boolean
}

export interface PermissionRisk {
  level: 'low' | 'medium' | 'high'
  score: number
  warnings: string[]
}

export interface PermissionDetails extends InstallManifest {
  risk: PermissionRisk
}

const MANIFEST_MAX_BYTES = 2 * 1024 * 1024
const HIGH_RISK_PERMISSIONS = new Set([
  'tabs',
  'webRequest',
  'webRequestBlocking',
  'debugger',
  'nativeMessaging',
  'downloads',
  'cookies',
  'history',
  'bookmarks',
  'proxy',
  'privacy'
])

export function readInstallManifest(extensionPath: string): InstallManifest {
  const manifestPath = path.join(extensionPath, 'manifest.json')
  try {
    const stat = fs.statSync(manifestPath)
    if (!stat.isFile() || stat.size > MANIFEST_MAX_BYTES) {
      throw new Error('manifest.json 过大或不可读')
    }
    const parsed = JSON.parse(fs.readFileSync(manifestPath, 'utf-8')) as unknown
    if (!isRecord(parsed)) throw new Error('manifest.json 格式无效')
    return sanitizeManifest(parsed)
  } catch (error) {
    throw new Error(`读取扩展 manifest 失败：${String(error)}`)
  }
}

export function getPermissionDetails(extensionPath: string): PermissionDetails {
  const manifest = readInstallManifest(extensionPath)
  return { ...manifest, risk: scorePermissionRisk(manifest) }
}

export function scorePermissionRisk(manifest: InstallManifest): PermissionRisk {
  let score = 0
  const warnings: string[] = []
  const allPermissions = [...manifest.permissions, ...manifest.optionalPermissions]
  const allHosts = [...manifest.hostPermissions, ...manifest.optionalHostPermissions]

  for (const permission of allPermissions) {
    if (HIGH_RISK_PERMISSIONS.has(permission)) {
      score += 3
      warnings.push(`高敏权限：${permission}`)
    } else {
      score += 1
    }
  }

  for (const host of allHosts) {
    if (host === '<all_urls>' || host.includes('://*/*') || host.includes('://*/')) {
      score += 5
      warnings.push(`可访问所有网站：${host}`)
    } else if (host.includes('*')) {
      score += 3
      warnings.push(`通配主机权限：${host}`)
    } else {
      score += 1
    }
  }

  if (manifest.hasTheme && score === 0) {
    warnings.push('主题包仅包含 Chrome theme 字段')
  }

  const level = score >= 8 ? 'high' : score >= 3 ? 'medium' : 'low'
  return { level, score, warnings }
}

function sanitizeManifest(manifest: Record<string, unknown>): InstallManifest {
  return {
    manifestVersion: typeof manifest.manifest_version === 'number' ? manifest.manifest_version : 2,
    name: readString(manifest.name) || '未知扩展',
    version: readString(manifest.version) || '0.0.0',
    description: readString(manifest.description),
    permissions: readStringArray(manifest.permissions),
    hostPermissions: readStringArray(manifest.host_permissions),
    optionalPermissions: readStringArray(manifest.optional_permissions),
    optionalHostPermissions: readStringArray(manifest.optional_host_permissions),
    hasTheme: isRecord(manifest.theme)
  }
}

function readString(value: unknown): string {
  return typeof value === 'string' && value.length <= 4096 ? value : ''
}

function readStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return []
  return value.filter((item): item is string => typeof item === 'string' && item.length <= 4096)
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}
