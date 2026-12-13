import { useEffect, useRef, useState } from 'react'
import { readStoredValue } from './stored-data'

export function PublicWelcome({ customize }: { customize: () => void }): React.JSX.Element | null {
  const [visible, show] = useState(() => readStoredValue('zhi.public.welcomed') !== '4')
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const node = dialog.current
    if (!visible || !node) return
    node.showModal()
    return () => node.close()
  }, [visible])
  function finish(): void {
    try {
      localStorage.setItem('zhi.public.welcomed', '4')
    } catch {
      /* storage may be read-only */
    }
    show(false)
  }
  if (!visible) return null
  return (
    <dialog ref={dialog} className="sl-welcome" aria-labelledby="zhi-welcome" onCancel={finish}>
      <small>ZHI BROWSER / 4.0</small>
      <h2 id="zhi-welcome">欢迎使用 Zhi 浏览器</h2>
      <p>在地址栏输入网址或搜索词。按 Ctrl + T 新建标签，按 Ctrl + Shift + T 恢复刚关闭的页面。</p>
      <p>这是独立的公共配置。AI 和代理默认关闭，你可以从设置中添加常用工具。</p>
      <div>
        <button
          onClick={() => {
            finish()
            customize()
          }}
        >
          自定义首页
        </button>
        <button className="welcome-start" onClick={finish} autoFocus>
          开始浏览
        </button>
      </div>
    </dialog>
  )
}
