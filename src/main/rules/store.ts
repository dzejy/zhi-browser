import { app } from 'electron'
import { join } from 'node:path'
import { readJsonFile, writeJSON } from '../storage'
import {
  matchesRule,
  validateRuleBook,
  type Rule,
  type RuleBook,
  type RuleKind,
  type RuleLog,
  type RuleState
} from '../../shared/rules'

let active: RuleBook | undefined
let recovery: string | undefined
let error: string | undefined
const logs: RuleLog[] = []
const filename = 'personal-rules.json'
function rules(): RuleBook {
  if (active) return active
  const file = join(app.getPath('userData'), 'browser-data', filename)
  try {
    const raw = readJsonFile(file)
    if (raw !== undefined) return (active = validateRuleBook(raw))
  } catch {
    recovery = file + '.recovery-' + Date.now()
    error = '规则文件损坏或版本过新。规则和用户脚本已暂停，保存新规则时会保留原文件。'
  }
  return (active = { version: 1, paused: !!recovery, items: [] })
}
export function ruleState(): RuleState {
  return { book: rules(), logs, error }
}
export function updateRules(value: unknown): RuleState {
  const book = validateRuleBook(value)
  if (!writeJSON(filename, book, recovery)) throw new Error('规则保存失败，仍在使用上一次的配置')
  active = book
  recovery = error = undefined
  return ruleState()
}
export function recordRule(rule: Rule, message = '已应用', ok = true): void {
  logs.unshift({ id: rule.id, kind: rule.kind, message, ok, time: Date.now() })
  logs.length = Math.min(logs.length, 100)
}
export function clearRuleLogs(): RuleState {
  logs.length = 0
  return ruleState()
}
export function enabledRules(kind?: RuleKind): Rule[] {
  const book = rules()
  if (book.paused) return []
  return book.items.filter((item) => item.enabled && (!kind || item.kind === kind))
}
export function getRule(kind: RuleKind, key: string): Rule | undefined {
  const book = rules()
  if (!book.paused)
    return book.items.find((item) => item.enabled && item.kind === kind && matchesRule(item, key))
  return
}
export function hostname(url: string): string {
  try {
    const parsed = new URL(url)
    return /^https?:$/.test(parsed.protocol) ? parsed.hostname.replace(/\.$/, '') : ''
  } catch {
    return ''
  }
}
