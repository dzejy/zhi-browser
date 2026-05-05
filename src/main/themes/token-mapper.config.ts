export const CHROME_THEME_TOKEN_MAP = {
  frame: ['--theme-bg-chrome', '--bg-chrome', '--bg-tabbar'],
  toolbar: ['--theme-bg-toolbar', '--bg-toolbar'],
  tabText: ['--theme-tab-text'],
  tabBackgroundText: ['--theme-tab-background-text'],
  bookmarkText: ['--theme-bookmark-text'],
  ntpBackground: ['--theme-bg-newtab', '--bg-newtab'],
  ntpText: ['--theme-fg-newtab-1', '--fg-newtab-1'],
  ntpLink: ['--theme-accent', '--color-accent', '--accent'],
  buttonBackground: ['--theme-bg-button-overlay']
} as const

export const DEFAULT_THEME_COLORS = {
  frame: '#1f2127',
  toolbar: '#1f2127',
  tabText: '#f3f6ff',
  tabBackgroundText: '#9498a3',
  bookmarkText: '#d8dae0',
  ntpBackground: '#191b20',
  ntpText: '#f3f6ff',
  ntpLink: '#dc2626',
  buttonBackground: '#282b33'
} as const
