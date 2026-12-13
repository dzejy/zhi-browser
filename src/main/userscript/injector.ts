import { ruleState, hostname, recordRule } from '../rules/store'
import { matchesRule } from '../../shared/rules'
import { randomUUID } from 'node:crypto'
import type { IpcMainInvokeEvent, WebContents, WebFrameMain } from 'electron'
import type { UserScript } from './metadata-parser'
import { getAllScripts, getScript, getCachedRequireCode, getCachedResources } from './store'
import { shouldInjectScript } from './url-match'
import { generateGMApiScript } from './gm-api-bridge'
import { hasGrant } from './grants'
import { browserTabMainFrame } from '../trusted-renderer'

type Caller = Pick<IpcMainInvokeEvent, 'sender' | 'senderFrame'>

interface ScriptContext {
  script: UserScript
  requests: Map<string, AbortController>
}

interface ScriptDocument {
  frame: WebFrameMain
  scripts: Map<string, ScriptContext>
}

const documents = new Map<WebContents, ScriptDocument>()

function releaseDocument(contents: WebContents): void {
  const document = documents.get(contents)
  if (!document) return
  for (const context of document.scripts.values()) {
    for (const request of context.requests.values()) request.abort()
  }
  documents.delete(contents)
}

export function setupScriptInjection(contents: WebContents): void {
  contents.on('did-start-navigation', (_event, _url, inPlace, main) => {
    if (main && !inPlace) releaseDocument(contents)
  })
  contents.on('render-process-gone', () => releaseDocument(contents))
  contents.once('destroyed', () => releaseDocument(contents))
}

export function revokeScriptContexts(id: string): void {
  for (const document of documents.values()) {
    for (const [token, context] of document.scripts) {
      if (context.script.id !== id) continue
      for (const request of context.requests.values()) request.abort()
      document.scripts.delete(token)
    }
  }
}

function mainTabFrame(event: Caller): WebFrameMain | null {
  const frame = browserTabMainFrame(event)
  return frame && /^https?:\/\//i.test(frame.url) ? frame : null
}

export function prepareScripts(event: Caller): {
  worldId: number
  token: string
  runAt: UserScript['meta']['runAt']
  source: Electron.WebSource
}[] {
  const frame = mainTabFrame(event)
  if (
    !frame ||
    event.sender.session?.isPersistent?.() === false ||
    documents.get(event.sender)?.frame === frame
  )
    return []
  releaseDocument(event.sender)
  const scripts = getMatchingScripts(frame.url).filter((script) =>
    scriptInScope(script.id, frame.url, true)
  )
  if (!scripts.length) return []
  const contexts = new Map<string, ScriptContext>()
  documents.set(event.sender, { frame, scripts: contexts })
  return scripts.map((script, index) => {
    const token =
      script.meta.grant.length && !script.meta.grant.includes('none') ? randomUUID() : ''
    if (token) contexts.set(token, { script, requests: new Map() })
    const gmApi = generateGMApiScript(script.id, script.meta, getCachedResources(script))
    const libraries = getCachedRequireCode(script).join('\n;\n')
    const code =
      gmApi +
      '\n;(function(){\n"use strict";\ntry {\n' +
      libraries +
      '\n;\n' +
      script.code +
      '\n} catch (error) { console.error("[Zhi UserScript] 执行失败") }\n})();'
    // Electron reserves world 999 for its isolated preload. Each installed script gets its own world.
    return {
      worldId: 1000 + index,
      token,
      runAt: script.meta.runAt,
      source: { code, url: 'zhi-userscript://' + script.id + '/script.user.js' }
    }
  })
}

export function authorizeGM(
  event: IpcMainInvokeEvent,
  token: unknown,
  method: unknown
): ScriptContext {
  const frame = mainTabFrame(event)
  const document = documents.get(event.sender)
  const context = typeof token === 'string' ? document?.scripts.get(token) : undefined
  if (!frame || frame !== document?.frame || !context || typeof method !== 'string') {
    throw new Error('用户脚本上下文已失效')
  }
  const current = getScript(context.script.id)
  if (
    !current?.enabled ||
    !scriptInScope(current.id, frame.url, false) ||
    current.code !== context.script.code ||
    !shouldInjectScript(current.meta, frame.url) ||
    !hasGrant(current.meta.grant, method)
  )
    throw new Error('用户脚本未获该权限')
  return context
}

export function getMatchingScripts(url: string): UserScript[] {
  return getAllScripts().filter((script) => script.enabled && shouldInjectScript(script.meta, url))
}

// A rule may narrow the matches of an enabled script. It cannot grant a disabled
// script new origins or bypass @match, exclusions or the installed GM permissions.
function scriptInScope(id: string, url: string, log: boolean): boolean {
  const { book, error } = ruleState()
  // Pausing automation must not turn a site restriction into a global grant.
  if (error) return false
  const scope = book.items.filter(
    (rule) => rule.enabled && rule.kind === 'script' && rule.value === id
  )
  if (!scope.length) return true
  if (book.paused) return false
  const hit = scope.find((rule) => matchesRule(rule, hostname(url)))
  if (hit && log) recordRule(hit)
  return !!hit
}
