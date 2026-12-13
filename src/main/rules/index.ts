import { dialog } from 'electron'
import { readFile, stat } from 'node:fs/promises'
import { writeJsonFileAtomic } from '../atomic'
import { registerUIHandler } from '../trusted-renderer'
import { validateRuleBook, type RuleBook, type RuleState } from '../../shared/rules'
import { clearRuleLogs, ruleState } from './store'

export function registerRuleHandlers(
  save: (build: (current: RuleBook) => unknown) => Promise<RuleState>
): void {
  registerUIHandler('rules:list', ruleState)
  registerUIHandler('rules:clear-log', clearRuleLogs)
  registerUIHandler('rules:save', (book: unknown) => save(() => book))
  registerUIHandler('rules:export', async () => {
    const chosen = await dialog.showSaveDialog({
      title: '导出个人规则',
      defaultPath: 'Zhi-rules.json',
      filters: [{ name: 'Zhi 规则', extensions: ['json'] }]
    })
    if (chosen.canceled || !chosen.filePath) return false
    writeJsonFileAtomic(chosen.filePath, ruleState().book)
    return true
  })
  registerUIHandler('rules:import', async () => {
    const chosen = await dialog.showOpenDialog({
      title: '导入个人规则',
      properties: ['openFile'],
      filters: [{ name: 'Zhi 规则', extensions: ['json'] }]
    })
    const file = chosen.filePaths[0]
    if (chosen.canceled || !file) return null
    const info = await stat(file)
    if (!info.isFile() || info.size > 1024 * 1024) throw new Error('请使用 1 MB 以内的 JSON 文件')
    const imported = validateRuleBook(
      JSON.parse((await readFile(file, 'utf8')).replace(/^\uFEFF/, ''))
    )
    // Merge without overwriting user changes or granting new actions on import.
    return save((current) => {
      const seen = new Set(current.items.map((item) => item.id))
      const additions = imported.items
        .filter((item) => !seen.has(item.id))
        .map((item) => ({ ...item, enabled: false }))
      return { ...current, items: [...current.items, ...additions] }
    })
  })
}
