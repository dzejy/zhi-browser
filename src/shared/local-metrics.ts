export const actions = {
  newTab: '新建标签',
  switchTab: '切换标签',
  closeTab: '关闭标签',
  back: '后退',
  forward: '前进',
  reload: '刷新',
  bookmarks: '书签',
  history: '历史',
  downloads: '下载',
  settings: '设置',
  ai: 'AI 面板',
  scripts: '脚本',
  sniffer: '资源嗅探',
  proxy: '代理',
  webpanel: '网页面板',
  about: '关于'
} as const
export type MetricAction = keyof typeof actions
export interface LocalMetrics {
  clicks: number
  use: Partial<Record<MetricAction, number>>
  starts: number
  startupMs: number
  loads: number
  loadTotalMs: number
  loadMaxMs: number
  failures: number
  crashes: number
  peakMemoryMiB: number
  lastMemoryMiB: number
}
