import { lazy, Suspense } from 'react'

const BrowserWindow = lazy(() => import('./shell/BrowserWindow'))
const PanelHost = lazy(() => import('./panels/PanelHost'))

export default function App(): React.ReactElement {
  const panel = new URLSearchParams(window.location.search).get('panel') === 'true'
  return <Suspense fallback={null}>{panel ? <PanelHost /> : <BrowserWindow />}</Suspense>
}
