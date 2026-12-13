import { useCallback, useEffect, useRef } from 'react'
import type { TabState } from '../../../shared/types'

export function useTabPreview(enabled: boolean): {
  enter: (tab: TabState, event: React.MouseEvent) => void
  leave: () => void
} {
  const previewTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const previewRequestRef = useRef(0)
  const previewAutoHideTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const handleTabMouseEnter = useCallback(
    (tab: TabState, event: React.MouseEvent) => {
      if (!enabled || tab.isIncognito || tab.isHibernated) return
      const request = ++previewRequestRef.current
      if (previewTimerRef.current) clearTimeout(previewTimerRef.current)
      if (previewAutoHideTimerRef.current) clearTimeout(previewAutoHideTimerRef.current)
      const schedulePreviewAutoHide = (): void => {
        if (previewAutoHideTimerRef.current) {
          clearTimeout(previewAutoHideTimerRef.current)
        }
        previewAutoHideTimerRef.current = setTimeout(() => {
          window.api.tabPreviewHide().catch(() => {})
        }, 500)
      }

      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
      const x = window.screenX + rect.left + rect.width / 2
      const y = window.screenY + rect.bottom + 8

      if (tab.isNewTab || tab.url === 'zhi://newtab') {
        window.api.tabPreviewClear(tab.webContentsId).catch(() => {})
        window.api.tabPreviewShow({ x, y, kind: 'newtab' }).catch(() => {})
        schedulePreviewAutoHide()
        return
      }

      previewTimerRef.current = setTimeout(async () => {
        const image = await window.api.tabPreviewCapture(tab.webContentsId).catch(() => null)
        if (request === previewRequestRef.current && image) {
          window.api.tabPreviewShow({ x, y, image, kind: 'image' }).catch(() => {})
          schedulePreviewAutoHide()
        }
      }, 400)
    },
    [enabled]
  )

  const cancelTabPreview = useCallback(() => {
    previewRequestRef.current++
    if (previewTimerRef.current) {
      clearTimeout(previewTimerRef.current)
      previewTimerRef.current = null
    }
    if (previewAutoHideTimerRef.current) {
      clearTimeout(previewAutoHideTimerRef.current)
      previewAutoHideTimerRef.current = null
    }
    window.api.tabPreviewHide().catch(() => {})
  }, [])

  useEffect(() => cancelTabPreview, [cancelTabPreview, enabled])
  return { enter: handleTabMouseEnter, leave: cancelTabPreview }
}
