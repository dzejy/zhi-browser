import { useEffect } from 'react'

export function useLocalClicks(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return
    const click = (event: MouseEvent): void => {
      if (event.isTrusted) void window.api.countInterfaceClick().catch(() => {})
    }
    document.addEventListener('click', click, true)
    return () => document.removeEventListener('click', click, true)
  }, [enabled])
}
