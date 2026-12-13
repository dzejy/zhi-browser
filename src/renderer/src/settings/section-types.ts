import type { BrowserSettings } from '../../../shared/types'
import type { ToastTone } from '../shell/surfaces'

export type DeepPartial<T> = T extends readonly unknown[]
  ? T
  : T extends object
    ? { [K in keyof T]?: DeepPartial<T[K]> }
    : T

export interface SettingsActions {
  settings: BrowserSettings
  setSettings: React.Dispatch<React.SetStateAction<BrowserSettings | null>>
  showToast: (text: string, tone?: ToastTone, duration?: number) => void
  requestConfirm: (
    title: string,
    message: string,
    confirmLabel: string,
    onConfirm: () => void | Promise<void>,
    cancelLabel?: string,
    danger?: boolean
  ) => void
  handleUpdateSettings: (partial: DeepPartial<BrowserSettings>) => void
}
