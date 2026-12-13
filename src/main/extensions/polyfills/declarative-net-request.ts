import { diagnosticCode } from '../../../shared/diagnostics'
import fs from 'fs'
import path from 'path'
import type { Session } from 'electron'
import { getWebRequestRouter } from '../../web-request-router'
import {
  CHROME_TO_ELECTRON_RESOURCE_TYPES,
  DNR_MAX_DYNAMIC_RULES_PER_EXTENSION,
  DNR_MAX_RULE_FILE_BYTES,
  DNR_SEPARATOR_PATTERN,
  DNR_SUPPORTED_ACTION_TYPES
} from './dnr.config'

interface ExtensionManifest {
  declarative_net_request?: {
    rule_resources?: unknown
  }
}

interface RawDnrRule {
  id: number
  priority?: number
  action: RawDnrAction
  condition: RawDnrCondition
}

interface RawDnrAction {
  type: string
  redirect?: {
    url?: string
    extensionPath?: string
    regexSubstitution?: string
  }
  requestHeaders?: RawHeaderOperation[]
  responseHeaders?: RawHeaderOperation[]
}

interface RawHeaderOperation {
  header?: string
  operation?: string
  value?: string
}

interface RawDnrCondition {
  urlFilter?: string
  regexFilter?: string
  resourceTypes?: string[]
  excludedResourceTypes?: string[]
  domains?: string[]
  excludedDomains?: string[]
  initiatorDomains?: string[]
  excludedInitiatorDomains?: string[]
}

interface CompiledDnrRule {
  extensionId: string
  extensionPath: string
  id: number
  priority: number
  action: RawDnrAction
  condition: RawDnrCondition
  urlRegex: RegExp | null
  regexFilter: RegExp | null
  resourceTypes: Set<Electron.OnBeforeRequestListenerDetails['resourceType']> | null
  excludedResourceTypes: Set<Electron.OnBeforeRequestListenerDetails['resourceType']>
}

interface DynamicRulePatch {
  addRules?: unknown
  removeRuleIds?: unknown
}

const DYNAMIC_RULES_FILE = '_dnr-rules.json'

export class DeclarativeNetRequestPolyfill {
  private readonly session: Session
  private readonly staticRules = new Map<string, CompiledDnrRule[]>()
  private readonly dynamicRules = new Map<string, CompiledDnrRule[]>()
  private readonly dynamicRawRules = new Map<string, RawDnrRule[]>()
  private compiledRules: CompiledDnrRule[] = []
  private dynamicRulesPath: string | null = null

  constructor(session: Session) {
    this.session = session
  }

  initialize(storageDir: string): void {
    this.dynamicRulesPath = path.join(storageDir, DYNAMIC_RULES_FILE)
    this.loadDynamicRules()
    const router = getWebRequestRouter(this.session)
    router.addBeforeRequestHandler((details) => this.onBeforeRequest(details))
    router.addBeforeSendHeadersHandler((details) => this.onBeforeSendHeaders(details))
    router.addHeadersReceivedHandler((details) => this.onHeadersReceived(details))
  }

  registerExtension(extensionId: string, extensionPath: string, manifest: ExtensionManifest): void {
    const rules = this.loadStaticRules(extensionId, extensionPath, manifest)
    this.staticRules.set(extensionId, rules)
    const rawDynamic = this.dynamicRawRules.get(extensionId) || []
    this.dynamicRules.set(
      extensionId,
      rawDynamic.flatMap((rule) => this.compileRule(extensionId, extensionPath, rule))
    )
    this.refreshCompiledRules()
  }

  unregisterExtension(extensionId: string): void {
    this.staticRules.delete(extensionId)
    this.dynamicRules.delete(extensionId)
    this.refreshCompiledRules()
  }

  updateDynamicRules(
    extensionId: string,
    extensionPath: string,
    patch: DynamicRulePatch
  ): RawDnrRule[] {
    const current = this.dynamicRawRules.get(extensionId) || []
    const removeIds = new Set(readNumberArray(patch.removeRuleIds))
    const retained = current.filter((rule) => !removeIds.has(rule.id))
    const addRules = readRuleArray(patch.addRules)
    const merged = [
      ...retained.filter((rule) => !addRules.some((item) => item.id === rule.id)),
      ...addRules
    ].slice(0, DNR_MAX_DYNAMIC_RULES_PER_EXTENSION)

    this.dynamicRawRules.set(extensionId, merged)
    this.dynamicRules.set(
      extensionId,
      merged.flatMap((rule) => this.compileRule(extensionId, extensionPath, rule))
    )
    this.persistDynamicRules()
    this.refreshCompiledRules()
    return merged
  }

  getDynamicRules(extensionId: string): RawDnrRule[] {
    return [...(this.dynamicRawRules.get(extensionId) || [])]
  }

  private loadStaticRules(
    extensionId: string,
    extensionPath: string,
    manifest: ExtensionManifest
  ): CompiledDnrRule[] {
    const resources = manifest.declarative_net_request?.rule_resources
    if (!Array.isArray(resources)) return []

    const rules: CompiledDnrRule[] = []
    for (const resource of resources) {
      if (!isObject(resource)) continue
      const enabled = typeof resource.enabled === 'boolean' ? resource.enabled : true
      const relativePath = typeof resource.path === 'string' ? resource.path : ''
      if (!enabled || !relativePath || path.isAbsolute(relativePath)) continue

      const rulesPath = path.resolve(extensionPath, relativePath)
      if (!rulesPath.startsWith(path.resolve(extensionPath))) continue

      try {
        const stat = fs.statSync(rulesPath)
        if (!stat.isFile() || stat.size > DNR_MAX_RULE_FILE_BYTES) continue
        const parsed = JSON.parse(fs.readFileSync(rulesPath, 'utf-8')) as unknown
        for (const rule of readRuleArray(parsed)) {
          rules.push(...this.compileRule(extensionId, extensionPath, rule))
        }
      } catch (error) {
        console.warn('[Extensions:DNR] Failed to load rules', diagnosticCode(error))
      }
    }
    return rules
  }

  private compileRule(
    extensionId: string,
    extensionPath: string,
    rule: RawDnrRule
  ): CompiledDnrRule[] {
    if (!DNR_SUPPORTED_ACTION_TYPES.has(rule.action.type)) return []
    const urlRegex = rule.condition.urlFilter ? compileUrlFilter(rule.condition.urlFilter) : null
    const regexFilter = rule.condition.regexFilter ? safeRegExp(rule.condition.regexFilter) : null
    const resourceTypes = toResourceTypeSet(rule.condition.resourceTypes)
    const excludedResourceTypes =
      toResourceTypeSet(rule.condition.excludedResourceTypes) || new Set()

    return [
      {
        extensionId,
        extensionPath,
        id: rule.id,
        priority: rule.priority || 1,
        action: rule.action,
        condition: rule.condition,
        urlRegex,
        regexFilter,
        resourceTypes,
        excludedResourceTypes
      }
    ]
  }

  private refreshCompiledRules(): void {
    this.compiledRules = [...this.staticRules.values(), ...this.dynamicRules.values()]
      .flat()
      .sort((a, b) => b.priority - a.priority || a.id - b.id)
  }

  private onBeforeRequest(
    details: Electron.OnBeforeRequestListenerDetails
  ): Electron.CallbackResponse | null {
    if (!isHttpUrl(details.url)) return null
    for (const rule of this.compiledRules) {
      if (!this.matches(rule, details)) continue
      switch (rule.action.type) {
        case 'allow':
          return null
        case 'block':
          return { cancel: true }
        case 'redirect': {
          const redirectURL = resolveRedirectUrl(rule, details.url)
          return redirectURL ? { redirectURL } : null
        }
        case 'upgradeScheme': {
          const redirectURL = upgradeScheme(details.url)
          return redirectURL ? { redirectURL } : null
        }
      }
    }
    return null
  }

  private onBeforeSendHeaders(
    details: Electron.OnBeforeSendHeadersListenerDetails
  ): Electron.BeforeSendResponse | null {
    if (!isHttpUrl(details.url)) return null
    let changed = false
    const requestHeaders = { ...details.requestHeaders }
    for (const rule of this.compiledRules) {
      if (rule.action.type !== 'modifyHeaders') continue
      if (!rule.action.requestHeaders?.length || !this.matches(rule, details)) continue
      changed = applyHeaderOperations(requestHeaders, rule.action.requestHeaders) || changed
    }
    return changed ? { requestHeaders } : null
  }

  private onHeadersReceived(
    details: Electron.OnHeadersReceivedListenerDetails
  ): Electron.HeadersReceivedResponse | null {
    if (!isHttpUrl(details.url)) return null
    let changed = false
    const responseHeaders = normalizeResponseHeaders(details.responseHeaders || {})
    for (const rule of this.compiledRules) {
      if (rule.action.type !== 'modifyHeaders') continue
      if (!rule.action.responseHeaders?.length || !this.matches(rule, details)) continue
      changed = applyHeaderOperations(responseHeaders, rule.action.responseHeaders) || changed
    }
    return changed ? { responseHeaders } : null
  }

  private matches(
    rule: CompiledDnrRule,
    details:
      | Electron.OnBeforeRequestListenerDetails
      | Electron.OnBeforeSendHeadersListenerDetails
      | Electron.OnHeadersReceivedListenerDetails
  ): boolean {
    if (rule.resourceTypes && !rule.resourceTypes.has(details.resourceType)) return false
    if (rule.excludedResourceTypes.has(details.resourceType)) return false
    if (rule.urlRegex && !rule.urlRegex.test(details.url)) return false
    if (rule.regexFilter && !rule.regexFilter.test(details.url)) return false

    const requestHost = getHostname(details.url)
    if (rule.condition.domains?.length && !matchesDomainList(requestHost, rule.condition.domains)) {
      return false
    }
    if (matchesDomainList(requestHost, rule.condition.excludedDomains)) return false

    const initiator = getInitiatorHost(details)
    if (
      rule.condition.initiatorDomains?.length &&
      !matchesDomainList(initiator, rule.condition.initiatorDomains)
    ) {
      return false
    }
    if (initiator && matchesDomainList(initiator, rule.condition.excludedInitiatorDomains)) {
      return false
    }

    return true
  }

  private loadDynamicRules(): void {
    if (!this.dynamicRulesPath) return
    try {
      if (!fs.existsSync(this.dynamicRulesPath)) return
      const parsed = JSON.parse(fs.readFileSync(this.dynamicRulesPath, 'utf-8')) as unknown
      if (!isObject(parsed)) return
      for (const [extensionId, rules] of Object.entries(parsed)) {
        if (!/^[a-z]{32}$/.test(extensionId)) continue
        this.dynamicRawRules.set(extensionId, readRuleArray(rules))
      }
    } catch {
      this.dynamicRawRules.clear()
    }
  }

  private persistDynamicRules(): void {
    if (!this.dynamicRulesPath) return
    const payload: Record<string, RawDnrRule[]> = {}
    for (const [extensionId, rules] of this.dynamicRawRules.entries()) {
      payload[extensionId] = rules
    }
    fs.writeFileSync(this.dynamicRulesPath, JSON.stringify(payload, null, 2), 'utf-8')
  }
}

function readRuleArray(value: unknown): RawDnrRule[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((item) => {
    if (!isObject(item) || !isObject(item.action) || !isObject(item.condition)) return []
    const id = toPositiveInteger(item.id)
    const actionType = typeof item.action.type === 'string' ? item.action.type : ''
    if (!id || !DNR_SUPPORTED_ACTION_TYPES.has(actionType)) return []
    const condition = readCondition(item.condition)
    return [
      {
        id,
        priority: toPositiveInteger(item.priority) || 1,
        action: readAction(item.action, actionType),
        condition
      }
    ]
  })
}

function readAction(value: Record<string, unknown>, type: string): RawDnrAction {
  return {
    type,
    redirect: isObject(value.redirect)
      ? {
          url: readString(value.redirect.url),
          extensionPath: readString(value.redirect.extensionPath),
          regexSubstitution: readString(value.redirect.regexSubstitution)
        }
      : undefined,
    requestHeaders: readHeaderOperations(value.requestHeaders),
    responseHeaders: readHeaderOperations(value.responseHeaders)
  }
}

function readCondition(value: Record<string, unknown>): RawDnrCondition {
  return {
    urlFilter: readString(value.urlFilter),
    regexFilter: readString(value.regexFilter),
    resourceTypes: readStringArray(value.resourceTypes),
    excludedResourceTypes: readStringArray(value.excludedResourceTypes),
    domains: readStringArray(value.domains),
    excludedDomains: readStringArray(value.excludedDomains),
    initiatorDomains: readStringArray(value.initiatorDomains),
    excludedInitiatorDomains: readStringArray(value.excludedInitiatorDomains)
  }
}

function readHeaderOperations(value: unknown): RawHeaderOperation[] | undefined {
  if (!Array.isArray(value)) return undefined
  const operations = value.flatMap((item) => {
    if (!isObject(item)) return []
    const header = readString(item.header)
    const operation = readString(item.operation)
    if (!header || !operation) return []
    return [{ header, operation, value: readString(item.value) }]
  })
  return operations.length ? operations : undefined
}

function readString(value: unknown): string | undefined {
  return typeof value === 'string' && value.length <= 4096 ? value : undefined
}

function readStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined
  const items = value.filter(
    (item): item is string => typeof item === 'string' && item.length <= 4096
  )
  return items.length ? items : undefined
}

function readNumberArray(value: unknown): number[] {
  if (!Array.isArray(value)) return []
  return value.flatMap((item) => {
    const number = toPositiveInteger(item)
    return number ? [number] : []
  })
}

function toPositiveInteger(value: unknown): number | null {
  return typeof value === 'number' && Number.isInteger(value) && value > 0 ? value : null
}

function isObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}

function safeRegExp(pattern: string): RegExp | null {
  try {
    return new RegExp(pattern)
  } catch {
    return null
  }
}

function compileUrlFilter(filter: string): RegExp | null {
  if (!filter) return null
  let source = filter
  let leftAnchored = false
  let rightAnchored = false
  let domainAnchored = false

  if (source.startsWith('||')) {
    domainAnchored = true
    source = source.slice(2)
  } else if (source.startsWith('|')) {
    leftAnchored = true
    source = source.slice(1)
  }
  if (source.endsWith('|')) {
    rightAnchored = true
    source = source.slice(0, -1)
  }

  let regex = ''
  for (const char of source) {
    if (char === '*') regex += '.*'
    else if (char === '^') regex += DNR_SEPARATOR_PATTERN
    else regex += escapeRegExp(char)
  }

  if (domainAnchored) regex = '^[a-z][a-z0-9+.-]*:\\/\\/([^/?#]+\\.)?' + regex
  else if (leftAnchored) regex = '^' + regex
  if (rightAnchored) regex += '$'

  return safeRegExp(regex)
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function toResourceTypeSet(
  types: string[] | undefined
): Set<Electron.OnBeforeRequestListenerDetails['resourceType']> | null {
  if (!types?.length) return null
  const mapped = types.flatMap((type) => {
    const electronType = CHROME_TO_ELECTRON_RESOURCE_TYPES[type]
    return electronType ? [electronType] : []
  })
  return mapped.length ? new Set(mapped) : null
}

function isHttpUrl(url: string): boolean {
  return url.startsWith('http://') || url.startsWith('https://')
}

function getHostname(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase()
  } catch {
    return ''
  }
}

function getInitiatorHost(
  details:
    | Electron.OnBeforeRequestListenerDetails
    | Electron.OnBeforeSendHeadersListenerDetails
    | Electron.OnHeadersReceivedListenerDetails
): string {
  return getHostname(details.referrer || '')
}

function matchesDomainList(hostname: string, domains: string[] | undefined): boolean {
  if (!domains?.length) return false
  if (!hostname) return false
  return domains.some((domain) => {
    const normalized = domain.toLowerCase().replace(/^\*\./, '')
    return hostname === normalized || hostname.endsWith(`.${normalized}`)
  })
}

function resolveRedirectUrl(rule: CompiledDnrRule, requestUrl: string): string | null {
  const redirect = rule.action.redirect
  if (!redirect) return null
  if (redirect.url && isHttpUrl(redirect.url)) return redirect.url
  if (redirect.extensionPath && !path.isAbsolute(redirect.extensionPath)) {
    return `chrome-extension://${rule.extensionId}/${redirect.extensionPath.replace(/^\/+/, '')}`
  }
  if (redirect.regexSubstitution && rule.condition.regexFilter) {
    try {
      return requestUrl.replace(new RegExp(rule.condition.regexFilter), redirect.regexSubstitution)
    } catch {
      return null
    }
  }
  return null
}

function upgradeScheme(url: string): string | null {
  if (!url.startsWith('http://')) return null
  return `https://${url.slice('http://'.length)}`
}

function normalizeResponseHeaders(
  headers: Record<string, string[]> | Record<string, string | string[]>
): Record<string, string[]> {
  const normalized: Record<string, string[]> = {}
  for (const [key, value] of Object.entries(headers)) {
    normalized[key] = Array.isArray(value) ? value : [value]
  }
  return normalized
}

function applyHeaderOperations(
  headers: Record<string, string | string[]>,
  operations: RawHeaderOperation[]
): boolean {
  let changed = false
  for (const operation of operations) {
    const name = operation.header
    if (!name) continue
    const existingKey = Object.keys(headers).find((key) => key.toLowerCase() === name.toLowerCase())
    const key = existingKey || name
    if (operation.operation === 'remove') {
      if (existingKey) {
        delete headers[existingKey]
        changed = true
      }
      continue
    }
    if (operation.operation === 'set' && typeof operation.value === 'string') {
      headers[key] = operation.value
      changed = true
      continue
    }
    if (operation.operation === 'append' && typeof operation.value === 'string') {
      const previous = headers[key]
      if (Array.isArray(previous)) headers[key] = [...previous, operation.value]
      else if (typeof previous === 'string' && previous)
        headers[key] = `${previous}, ${operation.value}`
      else headers[key] = operation.value
      changed = true
    }
  }
  return changed
}
