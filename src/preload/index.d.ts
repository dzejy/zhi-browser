import type { PreloadAPI } from '../shared/preload-api'
export type { PreloadAPI }

declare global {
  interface Window {
    api: PreloadAPI
    __closePanel?: () => void
  }
}
