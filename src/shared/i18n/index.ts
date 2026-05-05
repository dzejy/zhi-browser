import { en } from './en'
import { zh } from './zh'

export type DisplayLanguage = 'system' | 'zh' | 'en'
export type UiLanguage = 'zh' | 'en'
export type I18nMessages = {
  themes: Record<keyof typeof zh.themes, string>
  cws: Record<keyof typeof zh.cws, string>
}

export const I18N_TABLE: Record<UiLanguage, I18nMessages> = { zh, en }

export function getUiLanguage(
  preference: DisplayLanguage | undefined,
  systemLanguage = ''
): UiLanguage {
  if (preference === 'zh' || preference === 'en') return preference
  return systemLanguage.toLowerCase().startsWith('zh') ? 'zh' : 'en'
}

export function t(language: UiLanguage): I18nMessages {
  return language === 'en' ? en : zh
}
