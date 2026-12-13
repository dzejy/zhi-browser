import { useState, useEffect } from 'react'
import { applyChanges, emptyState } from '../../../shared/browser-delta'
import type { BrowserState } from '../../../shared/types'

// Subscribe before requesting the initial snapshot. A WebContents reload or
// dropped IPC cannot strand the shell on a partially applied tab order.
export function useBrowserState(): [
  BrowserState,
  React.Dispatch<React.SetStateAction<BrowserState>>
] {
  const [state, setState] = useState(emptyState)
  useEffect(() => {
    let disposed = false
    let pending = false
    let last = -1
    let required = 0
    let timer: number | undefined
    async function sync(): Promise<void> {
      if (disposed || pending) return
      pending = true
      try {
        const value = await window.api.getBrowserState()
        if (disposed || !value) return
        if ((value.revision ?? 0) >= last) {
          last = value.revision ?? 0
          setState(value)
        }
      } catch {
        /* Retry until the shell has the requested revision. */
      } finally {
        pending = false
        if (!disposed && required > last) timer = window.setTimeout(() => void sync(), 100)
      }
    }
    const off = window.api.onBrowserDelta((delta) => {
      if (disposed || delta.revision <= last) return
      required = delta.revision
      if (pending || last + 1 !== delta.revision) {
        void sync()
        return
      }
      last = delta.revision
      setState((before) => applyChanges(before, delta))
    })
    void sync()
    return () => {
      disposed = true
      window.clearTimeout(timer)
      off()
    }
  }, [])
  return [state, setState]
}
