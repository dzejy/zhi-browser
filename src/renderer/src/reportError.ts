import { diagnosticCode } from '../../shared/diagnostics'

export function reportUIError(error: unknown): void {
  console.warn('[UI] 操作未完成', diagnosticCode(error))
}
