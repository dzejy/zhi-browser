import { DEFAULT_CATEGORIES, type Category, type Link } from './defaultLinks'
import { DEFAULT_ENGINES, type Engine } from './defaultEngines'

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value))
}

function isLink(value: unknown): value is Link {
  return isRecord(value) && typeof value.name === 'string' && Boolean(value.name.trim()) &&
    typeof value.url === 'string' && Boolean(value.url.trim())
}

export function normalizeCategories(value: unknown): Category[] {
  const categories = Array.isArray(value) ? value.flatMap((item) => {
    if (!isRecord(item) || typeof item.name !== 'string' || !item.name.trim() || !Array.isArray(item.links)) return []
    return [{ name: item.name, links: item.links.filter(isLink).map((link) => ({ ...link })) }]
  }) : []
  return categories.length ? categories : structuredClone(DEFAULT_CATEGORIES)
}

export function normalizeEngines(value: unknown): Engine[] {
  const engines = Array.isArray(value) ? value.filter(isLink).map((item) => ({ ...item })) : []
  return engines.length ? engines : structuredClone(DEFAULT_ENGINES)
}

export function readStoredValue(key: string): string | null {
  try { return localStorage.getItem(key) } catch { return null }
}

export function readStoredJSON(key: string): unknown {
  try { return JSON.parse(readStoredValue(key) || 'null') } catch { return null }
}
